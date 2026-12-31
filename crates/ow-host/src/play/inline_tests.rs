use super::*;

#[cfg(test)]
mod inspect_calibration_tests {
    use super::*;

    #[test]
    fn inspect_weapon_and_gear_framing_clears_main_card_and_preserves_zoom() {
        assert_eq!(INSPECT_WEAPON_CENTER_OFFSET_NDC, [0.24, 0.01]);
        assert!((INSPECT_WEAPON_BASE_ZOOM - 0.72).abs() < 1e-6);
        assert!((INSPECT_GEAR_BASE_ZOOM - 0.74).abs() < 1e-6);

        let w_params = inspect_view_params_for_item(12.0, -4.0, 1.0, true);
        assert!((w_params.zoom - 0.72).abs() < 1e-6);
        assert_eq!(w_params.center_offset_ndc, [0.24, 0.01]);

        let g_params = inspect_view_params_for_item(12.0, -4.0, 1.0, false);
        assert!((g_params.zoom - 0.74).abs() < 1e-6);
        assert_eq!(g_params.center_offset_ndc, [0.24, 0.01]);

        // User zoom multiplier (`Wheel` / `+/-`) scales linearly from the calibrated base zoom.
        let zoomed_weapon = inspect_view_params_for_item(0.0, 0.0, 1.5, true);
        assert!((zoomed_weapon.zoom - 1.5 * INSPECT_WEAPON_BASE_ZOOM).abs() < 1e-6);
        let zoomed_gear = inspect_view_params_for_item(0.0, 0.0, 1.5, false);
        assert!((zoomed_gear.zoom - 1.5 * INSPECT_GEAR_BASE_ZOOM).abs() < 1e-6);

        // At 1280x720 with Inspect's 14% viewport margin (`margin_px = 720 * 0.14 = 100.8`,
        // `fill_x = (1280 - 2 * 100.8) / 1280 = 0.8425`), a wide weapon at user zoom 1.0 frames
        // cleanly clear of `mainCard`'s right edge (`x = 362`) and the right screen edge (`1280`).
        let width = 1280.0f32;
        let height = 720.0f32;
        let margin_px = (width.min(height) * 0.14).max(24.0);
        let fill_x = (width - 2.0 * margin_px) / width;
        let half_ndc_x = fill_x * INSPECT_WEAPON_BASE_ZOOM;
        let left_px = (0.5 + 0.5 * (INSPECT_WEAPON_CENTER_OFFSET_NDC[0] - half_ndc_x)) * width;
        let right_px = (0.5 + 0.5 * (INSPECT_WEAPON_CENTER_OFFSET_NDC[0] + half_ndc_x)) * width;
        assert!(
            left_px > 362.0 + 30.0,
            "3D weapon left edge ({left_px}) must sit cleanly clear of mainCard right edge (362 px)"
        );
        assert!(
            right_px < width - 60.0,
            "3D weapon right edge ({right_px}) must sit cleanly clear of 1280 px viewport right edge"
        );
    }
}

#[cfg(test)]
mod projectile_play_tests {
    use super::*;
    use crate::loadout::GestaltParts;
    use crate::movement::collide::Brush;
    use crate::projectiles::EXPLOSIVE_FALLOFF;
    use crate::weapon_firing_data::{SplashSpec, SpinUpSpec, TedioreThrowSpec};
    use ow_package::testkit::{Export, PackageBuilder};

    pub(super) const FRAME_60: Duration = Duration::from_micros(16_667);

    pub(super) fn cuboid(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic brush")
    }

    fn test_arena() -> CollisionWorld {
        CollisionWorld::new(vec![
            cuboid([-2000.0, -2000.0, -50.0], [2000.0, 2000.0, 0.0], 0),
            cuboid([600.0, -500.0, 0.0], [660.0, 500.0, 400.0], 1),
        ])
    }

    fn facing_x_mover() -> Mover {
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 82.0], Rotator::default())
    }

    fn slot_with_profile(name: &str, mfr: &str, family: WeaponFamily, mut ws: WeaponStats, profile: WeaponFiringProfile) -> LoadoutSlot {
        ws.firing_profile = profile;
        LoadoutSlot::new(name, mfr, family, "Legendary", 8, ws, GestaltParts::default())
    }

    #[test]
    fn play_world_steps_light_bullet_hit_and_publishes_vfx_samples() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::LightBullet;
        profile.speed_uu_s = 3_000.0;
        profile.element = DamageElement::Fire;

        let mut ws = WeaponStats::new(30.0, 0.25, Some(1.0), Some(4000.0));
        ws.clip_size = Some(10);
        ws.initial_clip = Some(10);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Gyro",
                "Torgue",
                WeaponFamily::Pistol,
                ws,
                profile,
            )]));

        // Register a Flesh dummy directly downrange at x = 400 (eye z = 152, target center z = 110..190).
        let dummy = sim.register_projectile_target(
            "TargetDummy_0",
            [400.0, 0.0, 140.0],
            Shape::Cylinder { radius: 24.0, half_height: 60.0 },
            200.0,
            TargetSurface::Flesh,
        );

        // Fire one shot: projectile launches into ProjectileWorld and emits render samples over ActionBridge.
        let fire = PlayInput { fire: true, ..PlayInput::default() };
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();
        assert_eq!(sim.projectile_world().len(), 1, "light bullet must be in flight after launch step");
        assert_eq!(sim.last_projectile_samples().len(), 1);
        let pvf = bridge.take_projectile_visuals().expect("bridge must carry live projectile samples");
        assert_eq!(pvf.samples.len(), 1);
        let mut vfx = VfxState::new();
        render_projectile_visual_frame(&mut vfx, &pvf);
        assert!(vfx.tracer_count() >= 1, "in-flight light bullet must emit tracer VFX");

        // Advance simulation until bullet strikes target (~400 / 3000 = 0.133 s ~ 8 steps).
        for _ in 0..12 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        assert!(sim.projectile_world().is_empty(), "bullet should have impacted and been removed");
        // Fire vs Flesh = 1.5x -> 30.0 * 1.5 = 45.0 damage (or 90.0 if crit head zone).
        let hp_after = sim.target_health(dummy).unwrap();
        assert!(hp_after < 200.0, "target must take projectile damage, got hp={hp_after}");
        assert!(stats.borrow().combat_hits >= 1);
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == dummy && e.kind == ProjectileDamageKind::Direct && e.element == DamageElement::Fire)
        );
    }

    #[test]
    fn play_world_rocket_splash_explosion_and_elemental_dot_plus_slag_multiplier() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.fire_kind = WeaponFireKind::RocketProjectile;
        profile.speed_uu_s = 3_600.0;
        profile.element = DamageElement::Fire;
        profile.impact_splash = Some(SplashSpec {
            radius: 250.0,
            damage_scale: 1.0,
            full_damage: true,
            falloff: EXPLOSIVE_FALLOFF,
            momentum: 1_000.0,
            element: DamageElement::Fire,
        });
        profile.status = Some(StatusEffectSpec {
            element: DamageElement::Fire,
            dps: 60.0,
            duration_s: 2.0,
            base_chance: 1.0,
        });

        let mut ws = WeaponStats::new(50.0, 0.8, Some(1.0), Some(4000.0));
        ws.clip_size = Some(4);
        ws.initial_clip = Some(4);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Launcher",
                "Maliwan",
                WeaponFamily::Launcher,
                ws,
                profile,
            )]));

        // Place target beside the wall at x=590, y=80 so rocket hits wall at x=600 and splashes target!
        let bystander = sim.register_projectile_target(
            "SplashTarget_0",
            [590.0, 80.0, 140.0],
            Shape::Cylinder { radius: 20.0, half_height: 60.0 },
            500.0,
            TargetSurface::Flesh,
        );
        // Pre-apply Slag to verify 2.0x multiplier on both splash and subsequent Fire DOT ticks!
        sim.status_tracker.apply(
            bystander,
            StatusEffectSpec {
                element: DamageElement::Slag,
                dps: 0.0,
                duration_s: 8.0,
                base_chance: 1.0,
            },
            Some(1),
        );
        assert!(sim.status_tracker().is_slagged(bystander));

        let fire = PlayInput { fire: true, ..PlayInput::default() };
        sim.step(&[HostCommand::Play(fire)], FRAME_60).unwrap();

        let mut saw_explosion = false;
        let mut vfx = VfxState::new();
        for _ in 0..20 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
            if !sim.last_projectile_explosions().is_empty() {
                saw_explosion = true;
            }
            if let Some(pvf) = bridge.take_projectile_visuals() {
                render_projectile_visual_frame(&mut vfx, &pvf);
            }
        }
        assert!(saw_explosion, "rocket wall impact must emit ExplosionVfxEvent");
        assert!(vfx.muzzle_flash_count() > 0 && vfx.spark_count() > 0, "explosion must spawn flash + sparks in VfxState");

        // Splash damage = 50.0 * 1.5 (Fire vs Flesh) * 2.0 (Slag) = 150.0 -> HP <= 350.0.
        let hp_after_splash = sim.target_health(bystander).unwrap();
        assert!(
            hp_after_splash <= 350.0 + 1e-3,
            "slagged flesh splash should deal >= 150 dmg, remaining HP={hp_after_splash}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == bystander && e.kind == ProjectileDamageKind::Splash)
        );

        // Advance another 0.5 s (> 0.33 s DOT clock) -> Fire DOT tick must fire and further reduce HP!
        for _ in 0..30 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let hp_after_dot = sim.target_health(bystander).unwrap();
        assert!(
            hp_after_dot < hp_after_splash,
            "0.33 s Fire DOT tick must reduce HP further: {hp_after_splash} -> {hp_after_dot}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.target == bystander && e.kind == ProjectileDamageKind::StatusDot)
        );
    }

    #[test]
    fn play_world_tediore_reload_spawns_parabolic_spinning_throw_and_damages_target() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();

        let mut ws = WeaponStats::new(25.0, 0.1, Some(1.0), Some(3000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(10);
        ws.initial_total_ammo = Some(60);
        ws.reload_time = Some(1.0);

        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Tediore",
                "Tediore",
                WeaponFamily::Smg,
                ws,
                profile,
            )]));

        let target = sim.register_projectile_target(
            "TedioreVictim",
            [240.0, 0.0, 120.0],
            Shape::Cylinder { radius: 28.0, half_height: 70.0 },
            500.0,
            TargetSurface::Flesh,
        );

        // Press R -> throws weapon with 10 rounds left (total 250 dmg: 125 direct + 125 splash).
        sim.step(
            &[HostCommand::PlayActions(PlayActions::new(false, true, false))],
            FRAME_60,
        )
        .unwrap();
        assert_eq!(sim.projectile_world().len(), 1);
        assert_eq!(sim.projectile_world().active()[0].kind, ProjectileKind::ThrownWeapon);
        assert!(sim.gun().is_reloading());

        let pvf = bridge.take_projectile_visuals().expect("thrown weapon visual sample");
        let mut vfx = VfxState::new();
        render_projectile_visual_frame(&mut vfx, &pvf);
        assert!(vfx.tracer_count() >= 3, "spinning Tediore throw renders trail + cross-beams");

        // Step forward until the thrown gun hits the target.
        for _ in 0..25 {
            sim.step(&[], FRAME_60).unwrap();
        }
        let hp_after = sim.target_health(target).unwrap();
        assert!(
            hp_after < 300.0,
            "Tediore throw direct + splash must deal ~250 dmg (HP 500 -> ~250), got {hp_after}"
        );
    }

    #[test]
    fn play_world_dahl_ads_burst_via_right_mouse_action_bridge_and_spinup() {
        let mut profile = WeaponFiringProfile::default_hitscan();
        profile.quirks.dahl_ads_burst_count = 3;

        let mut ws = WeaponStats::new(15.0, 0.1, Some(1.0), Some(3000.0));
        ws.burst_interval = 0.3;

        let bridge = ActionBridge::default();
        let mut input = InputCollector::new(true).with_action_bridge(bridge.clone());
        input.set_look(true);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Dahl",
                "Dahl",
                WeaponFamily::Smg,
                ws,
                profile,
            )]));

        // Engage right mouse ADS while grabbed -> ActionBridge sets ads_held = true.
        input.right_button(true);
        assert!(input.is_ads_held());
        assert!(bridge.is_ads_held());
        input.left_button(true);
        let first_in = input.take();
        sim.step(&[HostCommand::Play(first_in)], FRAME_60).unwrap();
        assert!(sim.ads_held());
        assert_eq!(sim.gun().effective_burst_count(), 3);

        // Release LMB immediately (single tap) while holding RMB ADS -> completes all 3 burst rounds!
        input.left_button(false);
        for _ in 0..30 {
            let next_in = input.take();
            sim.step(&[HostCommand::Play(next_in)], FRAME_60).unwrap();
        }
        assert_eq!(stats.borrow().shots.len(), 3, "Dahl ADS single tap must fire exactly 3-round burst");

        // Release RMB ADS -> hip-fire reverts to full-auto (burst count 0).
        input.right_button(false);
        let rel_in = input.take();
        sim.step(&[HostCommand::Play(rel_in)], FRAME_60).unwrap();
        assert!(!sim.ads_held());
        assert_eq!(sim.gun().effective_burst_count(), 0);

        // Spin-up profile sanity check inside PlayWorld.
        let mut spin_prof = WeaponFiringProfile::default_hitscan();
        spin_prof.spin_up = SpinUpSpec {
            spins_up_to_full_rate: true,
            start_multiplier: 3.0,
            spin_up_duration: 0.5,
            spin_down_duration: 0.5,
        };
        let spin_stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut spin_sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&spin_stats))
            .with_loadout(PlayLoadout::new(vec![slot_with_profile(
                "Synth Vladof",
                "Vladof",
                WeaponFamily::AssaultRifle,
                WeaponStats::new(12.0, 0.1, Some(1.0), Some(3000.0)),
                spin_prof,
            )]));
        let hold_fire = PlayInput { fire: true, ..PlayInput::default() };
        for _ in 0..45 {
            spin_sim.step(&[HostCommand::Play(hold_fire)], FRAME_60).unwrap();
        }
        assert!(spin_sim.gun().spin_percent() > 0.9, "Vladof barrel must spin up while trigger is held");
        assert!(spin_stats.borrow().shots.len() >= 4);
    }

    #[test]
    fn extract_slot_firing_profile_resolves_unique_barrel_from_balance_collection() {
        let mut b = PackageBuilder::new_empty();
        let cls_wt = b.add_import("Core", "Class", 0, "WeaponTypeDefinition");
        let cls_part = b.add_import("Core", "Class", 0, "WeaponPartDefinition");
        let cls_fm = b.add_import("Core", "Class", 0, "FiringModeDefinition");
        let cls_coll = b.add_import("Core", "Class", 0, "WeaponPartListCollectionDefinition");
        let cls_bal = b.add_import("Core", "Class", 0, "WeaponBalanceDefinition");

        let export_payload = |b: &mut PackageBuilder, tags: &[u8]| {
            let mut p = vec![0u8; 4];
            p.extend_from_slice(tags);
            p.extend_from_slice(&b.none());
            p
        };
        let tagged_struct = |b: &mut PackageBuilder, fields: &[u8]| {
            let mut out = fields.to_vec();
            out.extend_from_slice(&b.none());
            out
        };

        let mut fm_tags = Vec::new();
        fm_tags.extend_from_slice(&b.enum_tag("FireType", "EWillowWeaponFireType", "EWWFT_Bullet"));
        fm_tags.extend_from_slice(&b.float_tag("Speed", 950.0));
        fm_tags.extend_from_slice(&b.float_tag("AirFriction", -10.0));
        let fm_payload = export_payload(&mut b, &fm_tags);
        let fm_ref = b.add_export_with(Export::new(cls_fm, "SynthUniqueGyroMode", fm_payload));

        let mut barrel_tags = Vec::new();
        barrel_tags.extend_from_slice(&b.object_tag("CustomFiringModeDefinition", fm_ref));
        let barrel_payload = export_payload(&mut b, &barrel_tags);
        let barrel_ref = b.add_export_with(Export::new(cls_part, "SynthUniqueBarrel", barrel_payload));

        let wt_tags = b.float_tag("Range", 9000.0);
        let wt_payload = export_payload(&mut b, &wt_tags);
        b.add_export_with(Export::new(cls_wt, "SynthPistolType", wt_payload));

        // Build WeaponPartListCollectionDefinition -> BarrelPartData -> WeightedParts[0].Part = barrel_ref.
        let wp_inner = b.object_tag("Part", barrel_ref);
        let wp_body = tagged_struct(&mut b, &wp_inner);
        let bpd_inner = b.array_tag("WeightedParts", 1, &wp_body);
        let bpd_body = tagged_struct(&mut b, &bpd_inner);
        let coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &bpd_body);
        let coll_payload = export_payload(&mut b, &coll_tags);
        let coll_ref = b.add_export_with(Export::new(cls_coll, "SynthPartColl", coll_payload));

        let bal_tags = b.object_tag("WeaponPartListCollection", coll_ref);
        let bal_payload = export_payload(&mut b, &bal_tags);
        b.add_export_with(Export::new(cls_bal, "SynthUniqueBalance", bal_payload));

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthUniq.upk"), "SynthUniq".to_string(), &raw).unwrap();

        let mut slot = LoadoutSlot::new(
            "Synth Unique",
            "Torgue",
            WeaponFamily::Pistol,
            "Legendary",
            8,
            WeaponStats::new(40.0, 0.25, Some(1.0), None),
            GestaltParts::default(),
        );
        slot.weapon_type_path = Some("SynthUniq.SynthPistolType".to_string());
        slot.balance_path = Some("SynthUniq.SynthUniqueBalance".to_string());

        let (resolved_barrel, _) = resolve_slot_parts_from_package(&pkg, &slot);
        assert_eq!(resolved_barrel.as_deref(), Some("SynthUniqueBarrel"));

        let prof = extract_slot_firing_profile_from_packages(&slot, &pkg, Some(&pkg), None);
        assert_eq!(prof.fire_kind, WeaponFireKind::LightBullet);
        assert!((prof.speed_uu_s - 950.0).abs() < 1e-6);
        assert!((prof.air_friction - (-10.0)).abs() < 1e-6);
        assert!((prof.max_range_uu - 9000.0).abs() < 1e-6);

        // Fallback profile works cleanly with no packages present.
        let mut elem_slot = LoadoutSlot::new(
            "Synth Slag",
            "Dahl",
            WeaponFamily::Smg,
            "Rare",
            8,
            WeaponStats::new(20.0, 0.1, Some(1.0), None),
            GestaltParts::default(),
        );
        elem_slot.card_element = Some("slag".to_string());
        elem_slot.card_status_chance = Some(25.0);
        let fb = fallback_firing_profile_for_slot(&elem_slot);
        assert_eq!(fb.quirks.dahl_ads_burst_count, crate::weapon_firing_data::DEFAULT_DAHL_ADS_BURST_COUNT);
        assert_eq!(fb.element, DamageElement::Slag);
        let st = fb.status.expect("slag status spec");
        assert!((st.base_chance - 0.25).abs() < 1e-6);
        assert!((st.duration_s - SLAG_DEFAULT_DURATION_S).abs() < 1e-6);
    }

    #[test]
    fn resolve_slot_parts_base_inheritance_and_non_elemental_safety() {
        let mut b = PackageBuilder::new_empty();
        let willow = b.add_import("Core", "Package", 0, "WillowGame");
        let cls_part = b.add_import("Core", "Class", willow, "WeaponPartDefinition");
        let cls_coll = b.add_import("Core", "Class", willow, "WeaponPartListCollectionDefinition");
        let cls_bal = b.add_import("Core", "Class", willow, "WeaponBalanceDefinition");

        let export_payload = |b: &mut PackageBuilder, tags: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(4 + tags.len() + 8);
            out.extend_from_slice(&0i32.to_le_bytes());
            out.extend_from_slice(tags);
            out.extend_from_slice(&b.none());
            out
        };
        let tagged_struct = |b: &mut PackageBuilder, inner: &[u8]| -> Vec<u8> {
            let mut out = Vec::with_capacity(inner.len() + 8);
            out.extend_from_slice(inner);
            out.extend_from_slice(&b.none());
            out
        };

        let uniq_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_UniqueBarrel");
        let uniq_payload = export_payload(&mut b, &uniq_tag);
        let uniq_barrel = b.add_export_with(Export::new(cls_part, "Barrel_UniqueChild", uniq_payload));

        let gen_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_GenericBarrel");
        let gen_payload = export_payload(&mut b, &gen_tag);
        let generic_barrel = b.add_export_with(Export::new(cls_part, "Barrel_BaseGeneric", gen_payload));

        let fire_tag = b.name_tag("GestaltModeSkeletalMeshName", "Frag_ElemFire");
        let fire_payload = export_payload(&mut b, &fire_tag);
        let fire_elem = b.add_export_with(Export::new(cls_part, "Elemental_Fire", fire_payload));

        let none_payload = export_payload(&mut b, &[]);
        let none_elem = b.add_export_with(Export::new(cls_part, "Elemental_None", none_payload));

        // Base balance has generic barrel + [Elemental_None, Elemental_Fire].
        let make_wp = |b: &mut PackageBuilder, part_ref: i32| {
            let inner = b.object_tag("Part", part_ref);
            tagged_struct(b, &inner)
        };
        let base_b_wp = make_wp(&mut b, generic_barrel);
        let base_b_arr = b.array_tag("WeightedParts", 1, &base_b_wp);
        let mut base_e_items = make_wp(&mut b, none_elem);
        base_e_items.extend_from_slice(&make_wp(&mut b, fire_elem));
        let base_e_arr = b.array_tag("WeightedParts", 2, &base_e_items);
        let base_b_body = tagged_struct(&mut b, &base_b_arr);
        let base_e_body = tagged_struct(&mut b, &base_e_arr);
        let mut base_coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &base_b_body);
        base_coll_tags.extend_from_slice(&b.struct_tag("ElementalPartData", "WeaponPartListData", &base_e_body));
        let base_coll_payload = export_payload(&mut b, &base_coll_tags);
        let base_coll = b.add_export_with(Export::new(cls_coll, "BaseColl", base_coll_payload));
        let base_bal_tag = b.object_tag("WeaponPartListCollection", base_coll);
        let base_bal_payload = export_payload(&mut b, &base_bal_tag);
        let base_bal = b.add_export_with(Export::new(cls_bal, "BaseBalance", base_bal_payload));

        // Child unique balance overrides ONLY BarrelPartData with Barrel_UniqueChild and inherits BaseDefinition.
        let child_b_wp = make_wp(&mut b, uniq_barrel);
        let child_b_arr = b.array_tag("WeightedParts", 1, &child_b_wp);
        let child_b_body = tagged_struct(&mut b, &child_b_arr);
        let child_coll_tags = b.struct_tag("BarrelPartData", "WeaponPartListData", &child_b_body);
        let child_coll_payload = export_payload(&mut b, &child_coll_tags);
        let child_coll = b.add_export_with(Export::new(cls_coll, "ChildColl", child_coll_payload));
        let mut child_bal_tags = b.object_tag("WeaponPartListCollection", child_coll);
        child_bal_tags.extend_from_slice(&b.object_tag("BaseDefinition", base_bal));
        let child_bal_payload = export_payload(&mut b, &child_bal_tags);
        b.add_export_with(Export::new(cls_bal, "ChildUniqueBalance", child_bal_payload));

        let raw = b.build();
        let pkg = Package::from_bytes(PathBuf::from("SynthInherit.upk"), "SynthInherit".to_string(), &raw).unwrap();

        // Non-elemental roll (`card_element = None`): must keep Barrel_UniqueChild (not clobbered by BaseBalance)
        // AND must NOT falsely pick Elemental_Fire just because Elemental_None was stripped.
        let mut non_elem_slot = LoadoutSlot::new(
            "NonElem Unique",
            "Jakobs",
            WeaponFamily::Pistol,
            "Legendary",
            8,
            WeaponStats::new(50.0, 0.2, Some(1.0), None),
            GestaltParts::default(),
        );
        non_elem_slot.balance_path = Some("SynthInherit.ChildUniqueBalance".to_string());
        let (b1, e1) = resolve_slot_parts_from_package(&pkg, &non_elem_slot);
        assert_eq!(b1.as_deref(), Some("Barrel_UniqueChild"), "BaseDefinition must not clobber child BarrelPartData");
        assert_eq!(e1, None, "non-elemental weapon must not be falsely assigned Elemental_Fire");

        // Elemental roll (`card_element = Some("fire")`): keeps Barrel_UniqueChild AND inherits Elemental_Fire.
        let mut fire_slot = non_elem_slot.clone();
        fire_slot.card_element = Some("fire".to_string());
        let (b2, e2) = resolve_slot_parts_from_package(&pkg, &fire_slot);
        assert_eq!(b2.as_deref(), Some("Barrel_UniqueChild"));
        assert_eq!(e2.as_deref(), Some("Elemental_Fire"));
    }

    #[test]
    fn host_target_registry_preserves_local_deaths_and_prunes_despawned_enemies() {
        let mut reg = HostTargetRegistry::new();
        let make_snap = |path: &str, x: f32, pose: PawnPoseState, visible: bool| WorldPawnSnapshot {
            actor: crate::world::PawnActor {
                path: path.to_string(),
                class: "WillowAIPawn".to_string(),
                location: [x, 0.0, 0.0],
                rotation: Rotator::default(),
                archetype: Some("Bandit_Marauder".to_string()),
            },
            role: PawnRole::Enemy,
            visible: Some(visible),
            pose_state: pose,
        };

        let mut snaps = vec![
            make_snap("EnemyA", 200.0, PawnPoseState::Alive, true),
            make_snap("EnemyB", 400.0, PawnPoseState::Alive, true),
        ];
        reg.sync_from_pawn_snapshots(&mut snaps);
        let live = reg.collect_pawn_targets();
        assert_eq!(live.len(), 2);

        // Kill EnemyA locally via projectile damage.
        let enemy_a_obj = reg.targets.iter().find(|t| t.name == "EnemyA").unwrap().obj;
        let (_, _, _, killed) = reg.apply_damage(enemy_a_obj, 150.0).unwrap();
        assert!(killed);

        // Next GameplayWorld tick reports EnemyA still Alive and EnemyB despawned (absent).
        let mut next_snaps = vec![make_snap("EnemyA", 200.0, PawnPoseState::Alive, true)];
        reg.sync_from_pawn_snapshots(&mut next_snaps);
        assert_eq!(
            next_snaps[0].pose_state,
            PawnPoseState::Dead,
            "locally killed enemy must remain Dead across GameplayWorld snapshot refreshes"
        );
        assert!(
            reg.collect_pawn_targets().is_empty(),
            "killed EnemyA and despawned EnemyB must both be excluded from active hitboxes"
        );
    }

    #[test]
    fn action_bridge_projectile_visuals_caps_queues_and_clears_stale_samples() {
        let bridge = ActionBridge::default();
        for i in 0..300usize {
            let mut f = ProjectileVisualFrame::default();
            f.samples.push(crate::projectiles::ProjectileRenderSample {
                id: i as u64,
                kind: ProjectileKind::LightBullet,
                pos: [i as f64, 0.0, 0.0],
                prev_pos: [0.0, 0.0, 0.0],
                vel: [1000.0, 0.0, 0.0],
                element: DamageElement::Fire,
                age_s: 0.05,
                trace_extent_uu: 4.0,
            });
            f.impacts.push(([i as f32, 0.0, 0.0], [0.0, 0.0, 1.0], DamageElement::Fire));
            f.elemental_tracers.push(([0.0, 0.0, 0.0], [i as f32, 0.0, 0.0], DamageElement::Shock));
            bridge.push_projectile_visuals(f);
        }
        // Pushing an empty frame clears stale active samples while retaining capped transient events.
        bridge.push_projectile_visuals(ProjectileVisualFrame::default());
        let drained = bridge.take_projectile_visuals().expect("capped events retained");
        assert!(drained.samples.is_empty(), "empty push must clear stale samples");
        assert_eq!(drained.impacts.len(), 256, "impacts queue must be bounded");
        assert_eq!(drained.elemental_tracers.len(), 256, "elemental tracers queue must be bounded");
    }

    #[test]
    fn slot_switch_and_ads_modal_suppression_work_cleanly() {
        // Slot 0: fast LightBullet; Slot 1: Dahl ADS burst hitscan.
        let mut p0 = WeaponFiringProfile::default_hitscan();
        p0.fire_kind = WeaponFireKind::LightBullet;
        p0.speed_uu_s = 1200.0;
        let s0 = slot_with_profile(
            "Gyro",
            "Torgue",
            WeaponFamily::Pistol,
            WeaponStats::new(30.0, 0.15, Some(1.0), Some(3000.0)),
            p0,
        );

        let mut p1 = WeaponFiringProfile::default_hitscan();
        p1.quirks.dahl_ads_burst_count = 3;
        let s1 = slot_with_profile(
            "Burst",
            "Dahl",
            WeaponFamily::Smg,
            WeaponStats::new(15.0, 0.10, Some(1.0), Some(3000.0)),
            p1,
        );

        let loadout = PlayLoadout::new(vec![s0, s1]);
        let bridge = ActionBridge::default();
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_action_bridge(bridge.clone())
            .with_loadout(loadout);

        // Fire slot 0 to spawn an in-flight LightBullet, then swap to slot 1:
        // in-flight projectile must keep stepping while active profile switches to Dahl.
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60).unwrap();
        assert_eq!(sim.projectile_world().len(), 1);

        bridge.push(PlayActions { slot_select: Some(2), ..PlayActions::default() });
        bridge.set_ads_held(true);
        sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        assert_eq!(sim.loadout.as_ref().unwrap().active_index(), 1);
        assert_eq!(sim.projectile_world().len(), 1, "in-flight projectile must survive weapon swap");
        assert!(sim.ads_held, "ADS should stay active during normal play");

        // Opening Inventory modal must immediately clear ads_held.
        bridge.push(PlayActions { ui_inventory_toggle: true, ..PlayActions::default() });
        sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        assert!(!sim.ads_held, "ADS must be suppressed when Inventory modal opens");

        // While Inventory modal is open (`bridge.is_modal_open()`), RMB must NOT engage ADS.
        let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());
        collector.set_look(true);
        collector.right_button(true);
        assert!(!bridge.is_ads_held(), "RMB while Inventory modal is open must not engage ADS");
        collector.right_button(false);

        // Close modal and verify ungrabbed RMB drag-look (`!look`) vs grabbed RMB ADS (`look`).
        bridge.set_modal_open(false);
        collector.set_look(false);
        bridge.set_ads_held(false);
        collector.right_button(true);
        assert!(!bridge.is_ads_held(), "ungrabbed RMB drag-look must not engage ADS");
        collector.right_button(false);
        collector.set_look(true);
        collector.right_button(true);
        assert!(bridge.is_ads_held(), "grabbed RMB must engage ADS");
        collector.focus_lost();
        assert!(!bridge.is_ads_held(), "focus loss must clear ADS");
    }

    #[test]
    fn projectile_direct_splash_tediore_and_dot_bridge_into_gameplay_step() {
        use crate::anim::pawns::{PawnPoseState, PawnRole, WorldPawnSnapshot};
        use crate::down::{DownConfig, DownConstraints, DownPhase};
        use crate::play::world_sync::{GameplayStep, GameplayStepReply, GameplayStepRequest, HostProjectileDamage};
        use crate::sim::{HudSnapshot, UiSnapshot};
        use crate::world::{PawnActor, WorldFrame};

        struct RecordingGameplayStep {
            enemy_hp: f32,
            enemy_max_hp: f32,
            received_hits: Rc<RefCell<Vec<HostProjectileDamage>>>,
        }

        impl RecordingGameplayStep {
            fn enemy_snapshot(&self) -> WorldPawnSnapshot {
                let pose = if self.enemy_hp <= 0.0 {
                    PawnPoseState::Dead
                } else {
                    PawnPoseState::Alive
                };
                WorldPawnSnapshot::from_actor(PawnActor {
                    path: "TestMap.Bandit_Bridge_0".to_string(),
                    class: "WillowGame.WillowAIPawn".to_string(),
                    archetype: None,
                    location: [220.0, 0.0, 82.0],
                    rotation: Rotator::new(0, 0, 0),
                })
                .with_role(PawnRole::Enemy)
                .with_pose_state(pose)
            }
        }

        impl GameplayStep for RecordingGameplayStep {
            fn step_gameplay(&mut self, req: &GameplayStepRequest) -> GameplayStepReply {
                let mut hits = 0u64;
                let mut kills = 0u64;
                for h in &req.host_projectile_hits {
                    if h.target_path == "TestMap.Bandit_Bridge_0" && self.enemy_hp > 0.0 {
                        self.received_hits.borrow_mut().push(h.clone());
                        let before = self.enemy_hp;
                        self.enemy_hp = (self.enemy_hp - h.damage as f32).max(0.0);
                        hits += 1;
                        if before > 0.0 && self.enemy_hp <= 0.0 {
                            kills += 1;
                        }
                    }
                }
                GameplayStepReply {
                    pawn_snapshots: vec![self.enemy_snapshot()],
                    pawn_health: vec![(
                        "TestMap.Bandit_Bridge_0".to_string(),
                        self.enemy_hp,
                        self.enemy_max_hp,
                    )],
                    combat_hits: hits,
                    combat_kills: kills,
                    ..GameplayStepReply::default()
                }
            }
            fn initial_frame(&self) -> WorldFrame {
                WorldFrame::default()
            }
            fn initial_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
                vec![self.enemy_snapshot()]
            }
            fn initial_down_constraints(&self) -> DownConstraints {
                DownConstraints::for_phase(DownPhase::Alive, &DownConfig::default(), false)
            }
            fn initial_hud(&self) -> HudSnapshot {
                HudSnapshot::default()
            }
            fn initial_ui(&self) -> Option<UiSnapshot> {
                None
            }
        }

        // Slot 0: Fire LightBullet with 100% Burn DOT.
        let mut p_fire = WeaponFiringProfile::default_hitscan();
        p_fire.fire_kind = WeaponFireKind::LightBullet;
        p_fire.speed_uu_s = 2400.0;
        p_fire.element = DamageElement::Fire;
        p_fire.status = Some(StatusEffectSpec {
            element: DamageElement::Fire,
            base_chance: 1.0,
            dps: 30.0,
            duration_s: 3.0,
        });
        let s_fire = slot_with_profile(
            "Burner",
            "Maliwan",
            WeaponFamily::Pistol,
            WeaponStats::new(20.0, 0.2, Some(1.0), Some(3000.0)),
            p_fire,
        );

        // Slot 1: Explosive Rocket with Splash.
        let mut p_rocket = WeaponFiringProfile::default_hitscan();
        p_rocket.fire_kind = WeaponFireKind::RocketProjectile;
        p_rocket.speed_uu_s = 2400.0;
        p_rocket.element = DamageElement::Explosive;
        p_rocket.impact_splash = Some(SplashSpec {
            radius: 200.0,
            damage_scale: 0.75,
            element: DamageElement::Explosive,
            full_damage: true,
            ..SplashSpec::default()
        });
        let s_rocket = slot_with_profile(
            "Boomer",
            "Torgue",
            WeaponFamily::Launcher,
            WeaponStats::new(40.0, 0.5, Some(1.0), Some(3000.0)),
            p_rocket,
        );

        // Slot 2: Tediore reload-throw Pistol (10 rounds * 30 dmg = 300 dmg -> finishes 400-HP Bandit!).
        let mut ws_tediore = WeaponStats::new(30.0, 0.2, Some(1.0), Some(3000.0));
        ws_tediore.clip_size = Some(12);
        ws_tediore.initial_clip = Some(10);
        ws_tediore.initial_total_ammo = Some(60);
        ws_tediore.reload_time = Some(1.0);
        let mut p_tediore = WeaponFiringProfile::default_hitscan();
        p_tediore.element = DamageElement::Shock;
        p_tediore.quirks.tediore_reload_throw = TedioreThrowSpec::default_enabled();
        let s_tediore = slot_with_profile(
            "Toss",
            "Tediore",
            WeaponFamily::Pistol,
            ws_tediore,
            p_tediore,
        );

        let received = Rc::new(RefCell::new(Vec::new()));
        let rec_step = RecordingGameplayStep {
            enemy_hp: 400.0,
            enemy_max_hp: 400.0,
            received_hits: Rc::clone(&received),
        };
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(test_arena(), facing_x_mover(), None, Rc::clone(&stats))
            .with_loadout(PlayLoadout::new(vec![s_fire, s_rocket, s_tediore]))
            .with_gameplay_world(Box::new(rec_step));

        // 1. Fire Slot 0 -> Direct Fire hit + Burn DOT tick delivered into GameplayStep!
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
            .unwrap();
        for _ in 0..32 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let fire_hits: Vec<_> = received
            .borrow()
            .iter()
            .filter(|h| h.element == DamageElement::Fire)
            .cloned()
            .collect();
        assert!(
            fire_hits.len() >= 2,
            "expected Fire direct hit + at least 1 Fire DOT tick in GameplayStep, got {fire_hits:?}"
        );

        // 2. Switch to Slot 1 (Rocket) & fire -> Direct + Splash Explosive hits delivered into GameplayStep!
        sim.step(
            &[HostCommand::PlayActions(PlayActions {
                slot_select: Some(2),
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
        sim.step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], FRAME_60)
            .unwrap();
        for _ in 0..15 {
            sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
        }
        let explosive_hits: Vec<_> = received
            .borrow()
            .iter()
            .filter(|h| h.element == DamageElement::Explosive)
            .cloned()
            .collect();
        assert!(
            !explosive_hits.is_empty() && (explosive_hits[0].damage - 30.0).abs() < 1e-6,
            "expected Explosive rocket splash hit (30.0 dmg) in GameplayStep, got {explosive_hits:?}"
        );
        assert!(
            sim.projectile_damage_log()
                .iter()
                .any(|e| e.kind == ProjectileDamageKind::Splash && e.element == DamageElement::Explosive),
            "expected Splash event in projectile_damage_log"
        );

        // 3. Switch to Slot 2 (Tediore) & reload -> Tediore throw delivered into GameplayStep and kills Bandit!
        sim.step(
            &[HostCommand::PlayActions(PlayActions {
                slot_select: Some(3),
                ..PlayActions::default()
            })],
            FRAME_60,
        )
        .unwrap();
        sim.step(
            &[HostCommand::PlayActions(PlayActions::new(false, true, false))],
            FRAME_60,
        )
        .unwrap();
        let mut last_snap = None;
        for _ in 0..35 {
            last_snap = Some(sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap());
        }
        assert!(
            received.borrow().iter().any(|h| h.element == DamageElement::Shock),
            "expected Shock Tediore throw hit delivered to GameplayStep"
        );
        assert_eq!(stats.borrow().combat_kills, 1, "Bandit must be killed exactly once");
        let final_snap = last_snap.unwrap();
        let bandit = final_snap
            .pawn_snapshots
            .as_ref()
            .and_then(|s| s.iter().find(|p| p.actor.path == "TestMap.Bandit_Bridge_0"))
            .expect("Bandit snapshot present");
        assert_eq!(bandit.pose_state, PawnPoseState::Dead, "Bandit must stay Dead after kill");

        // Subsequent ticks must not revive Bandit or deliver extra hits.
        let hits_at_death = received.borrow().len();
        for _ in 0..15 {
            let s = sim.step(&[HostCommand::Play(PlayInput::default())], FRAME_60).unwrap();
            let b = s
                .pawn_snapshots
                .as_ref()
                .and_then(|v| v.iter().find(|p| p.actor.path == "TestMap.Bandit_Bridge_0"))
                .unwrap();
            assert_eq!(b.pose_state, PawnPoseState::Dead);
        }
        assert_eq!(received.borrow().len(), hits_at_death, "no hits delivered to dead VM enemy");
    }

    #[test]
    fn we_polish_maya_podium_style_and_grounded_feet_separate_from_hologram() {
        let holo = maya_renderer_style(true);
        assert_eq!(holo.emissive_color, [0.0, 0.015, 0.045]);
        assert!((holo.rim_strength - 0.48).abs() < 1e-6);

        let natural = maya_renderer_style(false);
        assert_eq!(natural.emissive_color, [0.0, 0.0, 0.0]);
        assert!((natural.rim_strength - 0.42).abs() < 1e-6);
        assert!((natural.ink_strength - 0.72).abs() < 1e-6);
        assert!((natural.specular_intensity - 0.22).abs() < 1e-6);
        assert!((natural.metallic - 0.06).abs() < 1e-6);

        // UE3 Pawn capsule center sits +80 UU above boots; live `Menumap` `PlayerStandIn`
        // `SkeletalMeshComponent.Translation.Z` is confirmed at `-86.0 UU` (2026-12-13 real-game probe).
        let grounded = maya_grounded_feet_pos([1000.0, 2000.0, 3080.0]);
        assert_eq!(grounded, [1000.0, 2000.0, 3000.0]);
        let standin_grounded = maya_standin_feet_pos([1000.0, 2000.0, 3086.0]);
        assert_eq!(standin_grounded, [1000.0, 2000.0, 3000.0]);

        // ADS render projection must NOT clamp zoomed FOVs (< 60 deg) up to MIN_FOV_DEG, while still
        // clamping to `MIN_RENDER_FOV_DEG..=MAX_FOV_DEG` and rejecting non-finite / zero-size inputs.
        assert!(
            vertical_fov_deg_for_render(32.0) < vertical_fov_deg_for_render(60.0) - 10.0,
            "32 deg Sniper ADS must narrow vertical FOV well below 60 deg floor"
        );
        assert!(
            (vertical_fov_deg_for_render(1.0) - vertical_fov_deg_for_render(MIN_RENDER_FOV_DEG)).abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(175.0) - vertical_fov_deg_for_render(MAX_FOV_DEG)).abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(f64::NAN) - vertical_fov_deg_for_render(PLAY_DEFAULT_FOV_DEG))
                .abs()
                < 1e-12
        );
        assert!(
            (vertical_fov_deg_for_render(f64::INFINITY)
                - vertical_fov_deg_for_render(PLAY_DEFAULT_FOV_DEG))
            .abs()
                < 1e-12
        );
        let synth_view = ViewPose {
            eye: [0.0, 0.0, 100.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        assert!(view_projection_fov_render(&synth_view, 1280, 720, NEAR, 32.0).is_some());
        assert!(view_projection_fov_render(&synth_view, 0, 720, NEAR, 32.0).is_none());
        assert!(view_projection_fov_render(&synth_view, 1280, 720, NEAR, f64::NAN).is_none());

        let renderer = RerezMayaRenderer::new();
        assert!(!renderer.ready_to_draw);
    }
}

#[cfg(test)]
mod ui_parity_a_enemy_gating_tests {
    use super::*;
    use crate::ai::{WorldEnemyKind, WorldEnemySpawnPoint};
    use crate::movement::collide::Brush;

    fn synth_box(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic cuboid brush")
    }

    fn open_floor_world() -> CollisionWorld {
        CollisionWorld::new(vec![synth_box(
            [-5000.0, -5000.0, -100.0],
            [5000.0, 5000.0, 0.0],
            0,
        )])
    }

    fn walled_world() -> CollisionWorld {
        CollisionWorld::new(vec![
            synth_box([-5000.0, -5000.0, -100.0], [5000.0, 5000.0, 0.0], 0),
            // Solid opaque wall between player at x=0 and enemy at x=420.
            synth_box([200.0, -500.0, 0.0], [240.0, 500.0, 350.0], 1),
        ])
    }

    fn single_enemy_director(loc: [f64; 3], archetype: WorldEnemyKind, is_boss: bool, level: u32) -> WorldEncounterDirector {
        let spawn = WorldEnemySpawnPoint {
            id: "synth.den0".to_string(),
            level_name: "Synth_P".to_string(),
            location: loc,
            yaw_deg: 180.0,
            archetype,
            is_boss,
            den_radius_uu: 80.0,
            max_active: 1,
            respawn_delay_sec: 300.0,
            blueprint: None,
        };
        WorldEncounterDirector::new(vec![spawn], 0xABCD_1234).with_enemy_level(level)
    }

    #[test]
    fn looking_away_or_occluded_behind_wall_emits_zero_enemy_bars() {
        let dt = Duration::from_millis(20);

        // 1. Enemy at +X (420, 0, 44), player looking -X (yaw = 32768 = 180 deg): ZERO enemy bars!
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 32768, 0));
        let mut sim = PlayWorld::new(open_floor_world(), mover, None, stats)
            .with_world_encounters(single_enemy_director(
                [420.0, 0.0, 44.0],
                WorldEnemyKind::MarauderRanged,
                false,
                8,
            ));
        let snap = sim.step(&[], dt).unwrap();
        assert_eq!(sim.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            snap.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "looking away from an undamaged enemy must keep target_enemy_hud None"
        );
        assert!(
            snap.enemy_health_bars.is_empty(),
            "looking away must emit zero fallback enemy_health_bars"
        );

        // 2. Enemy at +X (420, 0, 44), player aiming straight +X, solid wall at x=200..240: ZERO enemy bars!
        let stats_wall = Rc::new(RefCell::new(PlayStats::default()));
        let mover_wall = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim_wall = PlayWorld::new(walled_world(), mover_wall, None, stats_wall)
            .with_world_encounters(single_enemy_director(
                [420.0, 0.0, 44.0],
                WorldEnemyKind::MarauderRanged,
                false,
                8,
            ));
        let snap_wall = sim_wall.step(&[], dt).unwrap();
        assert_eq!(sim_wall.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            snap_wall.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "enemy occluded behind a collision wall must NOT appear on target_enemy_hud"
        );
        assert!(
            snap_wall.enemy_health_bars.is_empty(),
            "occluded enemy must emit zero fallback enemy_health_bars"
        );
    }

    #[test]
    fn aiming_with_clear_los_picks_single_closest_angular_enemy_and_respects_3s_damage_linger() {
        let dt = Duration::from_millis(20);
        let spawns = vec![
            // Enemy A: directly on crosshair (+X, 0 deg offset, armored LoaderBot).
            WorldEnemySpawnPoint {
                id: "synth.center".to_string(),
                level_name: "Synth_P".to_string(),
                location: [500.0, 0.0, 44.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::LoaderBot,
                is_boss: false,
                den_radius_uu: 40.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            },
            // Enemy B: ~4 deg off crosshair inside the 6-deg cone.
            WorldEnemySpawnPoint {
                id: "synth.offaxis".to_string(),
                level_name: "Synth_P".to_string(),
                location: [500.0, 35.0, 44.0],
                yaw_deg: 180.0,
                archetype: WorldEnemyKind::PsychoMelee,
                is_boss: false,
                den_radius_uu: 40.0,
                max_active: 1,
                respawn_delay_sec: 300.0,
                blueprint: None,
            },
        ];
        let director = WorldEncounterDirector::new(spawns, 0x5555_1111).with_enemy_level(14);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim = PlayWorld::new(open_floor_world(), mover, None, stats)
            .with_world_encounters(director);

        let snap = sim.step(&[], dt).unwrap();
        let target = snap
            .hud
            .as_ref()
            .and_then(|h| h.target_enemy_hud.as_ref())
            .expect("aimed enemy with clear LOS must populate target_enemy_hud");
        assert_eq!(target.display_name, "Loader Bot");
        assert_eq!(target.health_kind, EnemyBarHealthKind::Armor);
        assert_eq!(target.threat, EnemyBarThreatKind::Deadly);
        assert_eq!(
            snap.enemy_health_bars.len(),
            1,
            "at most ONE targeted enemy may populate fallback enemy_health_bars"
        );
        assert_eq!(snap.enemy_health_bars[0].display_name, "Loader Bot");

        // Damage the LoaderBot, then turn 180 degrees away: bar must linger for ~3.0 s then clear!
        let loader_id = *sim
            .world_encounters()
            .unwrap()
            .enemies()
            .iter()
            .find(|(_, e)| e.archetype == WorldEnemyKind::LoaderBot)
            .unwrap()
            .0;
        let outcome = sim
            .damage_world_enemy(loader_id, 5.0, None, false, 0.0, 0.0, None)
            .expect("non-lethal hit must apply");
        assert!(!outcome.killed);

        // Turn 180 deg away (`yaw = 32768`).
        sim.mover.view = Rotator::new(0, 32768, 0);
        // Step ~1.5 s (90 ticks at 1/60 s): still lingering!
        let mut snap_mid = Snapshot::default();
        for _ in 0..90 {
            snap_mid = sim.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert_eq!(
            snap_mid
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .map(|t| t.display_name.as_str()),
            Some("Loader Bot"),
            "recently damaged enemy must linger on target_enemy_hud at 1.5s while looking away"
        );

        // Step another ~1.7 s (total > 3.0 s): linger must expire and clear to None!
        let mut snap_expired = Snapshot::default();
        for _ in 0..105 {
            snap_expired = sim.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert!(
            snap_expired
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "target_enemy_hud must clear after 3.0s linger expires"
        );
        assert!(snap_expired.enemy_health_bars.is_empty());

        // Killing a lingering enemy clears target_enemy_hud immediately.
        let _ = sim.damage_world_enemy(loader_id, 5.0, None, false, 0.0, 0.0, None);
        let kill_out = sim
            .damage_world_enemy(loader_id, 999_999.0, None, false, 0.0, 0.0, None)
            .unwrap();
        assert!(kill_out.killed);
        let snap_dead = sim.step(&[], dt).unwrap();
        assert!(
            snap_dead
                .hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "killed enemy must clear target_enemy_hud immediately"
        );
    }

    #[test]
    fn boss_enemy_hud_requires_range_and_los_or_recent_damage() {
        let dt = Duration::from_millis(20);

        // 1. Boss behind wall & undamaged: boss_enemy_hud must be None.
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0));
        let mut sim_wall = PlayWorld::new(walled_world(), mover, None, stats)
            .with_world_encounters(single_enemy_director(
                [600.0, 0.0, 44.0],
                WorldEnemyKind::BossKnuckleDragger,
                true,
                10,
            ));
        let s_hidden = sim_wall.step(&[], dt).unwrap();
        assert_eq!(sim_wall.world_encounters().unwrap().active_enemy_count(), 1);
        assert!(
            s_hidden.hud.as_ref().and_then(|h| h.boss_enemy_hud.as_ref()).is_none(),
            "undamaged boss occluded behind wall must NOT show boss_enemy_hud"
        );

        // 2. Damage the boss (now engaged): boss_enemy_hud turns ON even behind wall for 6.0 s!
        let boss_id = *sim_wall
            .world_encounters()
            .unwrap()
            .enemies()
            .keys()
            .next()
            .unwrap();
        let hit = sim_wall
            .damage_world_enemy(boss_id, 10.0, None, false, 0.0, 0.0, None)
            .unwrap();
        assert!(!hit.killed);
        let s_engaged = sim_wall.step(&[], dt).unwrap();
        let boss_hud = s_engaged
            .hud
            .as_ref()
            .and_then(|h| h.boss_enemy_hud.as_ref())
            .expect("recently damaged boss within 2800 uu must populate boss_enemy_hud");
        assert_eq!(boss_hud.display_name, "Knuckle Dragger");
        assert_eq!(boss_hud.level, 10);

        // After > 6.0 s behind wall without LOS, boss_enemy_hud clears.
        let mut s_after = Snapshot::default();
        for _ in 0..375 {
            s_after = sim_wall.step(&[], Duration::from_micros(16_667)).unwrap();
        }
        assert!(
            s_after.hud.as_ref().and_then(|h| h.boss_enemy_hud.as_ref()).is_none(),
            "occluded boss_enemy_hud must clear once 6.0s post-hit window expires"
        );

        // 3. Boss in clear LOS within 2800 uu turns ON even before damaging it (and even when looking away).
        let stats_los = Rc::new(RefCell::new(PlayStats::default()));
        let mover_los = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 32768, 0));
        let mut sim_los = PlayWorld::new(open_floor_world(), mover_los, None, stats_los)
            .with_world_encounters(single_enemy_director(
                [900.0, 0.0, 44.0],
                WorldEnemyKind::BossCaptainFlynt,
                true,
                11,
            ));
        let s_los = sim_los.step(&[], dt).unwrap();
        assert_eq!(
            s_los
                .hud
                .as_ref()
                .and_then(|h| h.boss_enemy_hud.as_ref())
                .map(|b| b.display_name.as_str()),
            Some("Captain Flynt"),
            "boss within 2800 uu with clear LOS must populate boss_enemy_hud"
        );
        assert!(
            s_los.hud.as_ref().and_then(|h| h.target_enemy_hud.as_ref()).is_none(),
            "looking away from boss must still keep target_enemy_hud None"
        );
    }

    #[test]
    fn story_c3_snap_story_actor_feet_z_handles_terrain_triangles_plate_seams_and_deep_voids() {
        // 1. Zero-thickness terrain triangle (`Brush::from_triangle`) at Z = 120.0 must be caught
        //    instead of tunneled through (a zero-half-height probe gives `enter == leave` in clip()).
        let tri = Brush::from_triangle(
            [-200.0, -200.0, 120.0],
            [200.0, -200.0, 120.0],
            [0.0, 200.0, 120.0],
            1,
        )
        .expect("synthetic terrain triangle");
        let sim_tri = PlayWorld::new(
            CollisionWorld::new(vec![tri]),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 200.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_tri = sim_tri.snap_story_actor_feet_z([0.0, 0.0, 150.0]);
        assert!(
            (z_tri - 120.0).abs() < 1.0,
            "expected terrain triangle snap near Z=120.0, got {z_tri}"
        );

        // 2. Narrow seam (10 uu) beside a discrete snow/ice plate at Z=100 over a buried canyon
        //    floor at Z=-175 (-275 uu below): Stage-2 footprint probe catches the upper plate
        //    at Z=100 and never drops the actor -275 uu into the canyon below.
        let seam_world = CollisionWorld::new(vec![
            synth_box([10.0, -100.0, 85.0], [200.0, 100.0, 100.0], 10),
            synth_box([-500.0, -500.0, -210.0], [500.0, 500.0, -175.0], 11),
        ]);
        let sim_seam = PlayWorld::new(
            seam_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 180.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_seam = sim_seam.snap_story_actor_feet_z([0.0, 0.0, 100.0]);
        assert!(
            (z_seam - 100.0).abs() < 1.0,
            "expected character-footprint fallback to catch plate at Z=100.0 across 10 uu seam, got {z_seam}"
        );

        // 3. Open gap above a deep floor (-275 uu below, outside the -140 uu downward bound):
        //    must keep input feet_z (100.0) instead of plunging to -175.0.
        let z_deep_void = sim_seam.snap_story_actor_feet_z([-200.0, 0.0, 100.0]);
        assert!(
            (z_deep_void - 100.0).abs() < 1e-3,
            "must not drop actor -275 uu past the -140 uu downward snap bound, got {z_deep_void}"
        );

        // 4. Overhead roof at Z=[140..180] above floor at Z=0: starting at feet_z + 90 + 8 = 98
        //    avoids `start_solid` inside the ceiling and snaps cleanly to Z=0.0.
        let roofed_world = CollisionWorld::new(vec![
            synth_box([-500.0, -500.0, -40.0], [500.0, 500.0, 0.0], 20),
            synth_box([-500.0, -500.0, 140.0], [500.0, 500.0, 180.0], 21),
        ]);
        let sim_roofed = PlayWorld::new(
            roofed_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_roofed = sim_roofed.snap_story_actor_feet_z([0.0, 0.0, 4.0]);
        assert!(
            z_roofed.abs() < 1.0,
            "expected roofed snap to clear ceiling at Z=140 and land on Z=0.0, got {z_roofed}"
        );

        // 5. Load-time perched-den grounding: an already-grounded anchor at Z=0 under a +140..180
        //    overhang must stay at Z=0.0 (never ratchet up onto the roof), while a perched den at
        //    Z=260 above an open floor at Z=0 snaps down cleanly to Z=0.0.
        let z_already_grounded = sim_roofed.snap_perched_den_to_floor([0.0, 0.0, 0.0]);
        assert!(
            z_already_grounded.abs() < 1.0,
            "already-grounded anchor under roof must stay at Z=0.0, got {z_already_grounded}"
        );
        let open_world = CollisionWorld::new(vec![synth_box(
            [-500.0, -500.0, -40.0],
            [500.0, 500.0, 0.0],
            22,
        )]);
        let sim_open = PlayWorld::new(
            open_world,
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        let z_perched = sim_open.snap_perched_den_to_floor([0.0, 0.0, 260.0]);
        assert!(
            z_perched.abs() < 1.0,
            "perched den at Z=260 must snap down onto open floor at Z=0.0, got {z_perched}"
        );
    }

    #[test]
    fn real_parity_glacial_unarmed_start_ignores_fire_ads_reload_and_equips_on_locker_loot() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_GOT_FIRST_GUN, INTERACTABLE_PISTOL_CABINET,
            STARTER_PISTOL_BALANCE_PATH,
        };
        use crate::loadout::{CampaignStartProfile, GestaltParts, LoadoutSlot, PlayLoadout};
        use crate::weapon::WeaponStats;

        let mut starter_stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(5000.0));
        starter_stats.clip_size = Some(12);
        starter_stats.initial_clip = Some(12);
        starter_stats.reload_time = Some(1.5);
        let mut pre_rolled = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            starter_stats,
            GestaltParts::default(),
        );
        pre_rolled.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

        let syn_cab = [420.0, 0.0, 20.0];
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([480.0, 80.0, 0.0]),
            pistol_cabinet: Some(syn_cab),
            power_switch: Some([620.0, -120.0, 44.0]),
            knuckle_dragger: Some([1400.0, 40.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };

        let profile = CampaignStartProfile::for_map("Glacial_P");
        assert!(profile.starts_unarmed);
        assert_eq!(profile.max_health, 90.0);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::clone(&stats),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled.clone()))
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&profile);

        assert!(sim.is_unarmed(), "fresh Glacial_P must start unarmed");
        assert_eq!(sim.host_health(), 90.0);

        let dt = Duration::from_micros(16_667);
        // Step 1: Fire, ADS, and Reload inputs are cleanly ignored while unarmed; melee still works.
        let unarmed_play = PlayInput {
            fire: true,
            ..PlayInput::default()
        };
        let unarmed_actions = PlayActions {
            ads_held: Some(true),
            reload: true,
            melee: true,
            ..PlayActions::default()
        };
        let s1 = sim
            .step(
                &[
                    HostCommand::Play(unarmed_play),
                    HostCommand::PlayActions(unarmed_actions),
                ],
                dt,
            )
            .expect("unarmed step");
        assert!(sim.is_unarmed());
        assert_eq!(s1.active_weapon_slot, None);
        assert!(!sim.ads_held(), "ADS must stay suppressed while unarmed");
        assert!(
            stats.borrow().shots.is_empty(),
            "firing while unarmed must emit zero shots"
        );
        assert!(
            !matches!(s1.arms_action, Some(ArmsAction::Fire | ArmsAction::Reload)),
            "unarmed step must not emit Fire/Reload arms action: {:?}",
            s1.arms_action
        );
        assert!(
            sim.melee_state.swing_t > 0.0,
            "melee (V) must remain available while unarmed (swing_t={})",
            sim.melee_state.swing_t
        );
        assert_eq!(
            sim.early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_PISTOL_CABINET)
                .unwrap()
                .position_uu,
            syn_cab,
            "pistol cabinet must be anchored to synthetic cooked anchor"
        );

        // Step 2: Walk to the anchored pistol cabinet and interact [E] twice (2-step BL2 flow:
        // Step 1 opens cabinet doors; Step 2 equips pre-rolled starter pistol, bumps
        // loadout_revision, sets active_weapon_slot = Some(0), and emits ArmsAction::Equip).
        sim.mover.location = [f64::from(syn_cab[0]) - 60.0, f64::from(syn_cab[1]), 78.0];
        sim.mover.view = Rotator::new(0, 0, 0);
        let rev_before = sim.loadout_revision();
        let loot_actions = PlayActions {
            interact: true,
            ..PlayActions::default()
        };
        let _s2_open = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(loot_actions),
                ],
                dt,
            )
            .expect("open pistol cabinet doors step 1");
        let s2 = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(loot_actions),
                ],
                dt,
            )
            .expect("loot pistol cabinet step 2");
        assert!(!sim.is_unarmed(), "looting pistol cabinet must exit unarmed state");
        assert_eq!(s2.active_weapon_slot, Some(0));
        assert_eq!(s2.arms_action, Some(ArmsAction::Equip));
        assert!(
            sim.loadout_revision() > rev_before,
            "loadout_revision must bump on pistol cabinet equip"
        );
        let synced = s2
            .loadout_slots_sync
            .as_ref()
            .expect("loadout_slots_sync must carry newly equipped starter pistol");
        assert_eq!(synced.len(), 1);
        assert_eq!(
            synced[0].balance_path.as_deref(),
            Some(STARTER_PISTOL_BALANCE_PATH)
        );
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN)
        );

        // Step 3: Continuing a Glacial_P save that ALREADY has FLAG_GOT_FIRST_GUN equips starter pistol
        // automatically instead of leaving the player unarmed.
        let mut resumed_save = CampaignSaveState::new_game_opening();
        resumed_save.mark_story_flag(FLAG_GOT_FIRST_GUN);
        let resumed = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled))
        .with_campaign_save(resumed_save);
        assert!(
            !resumed.is_unarmed(),
            "save with FLAG_GOT_FIRST_GUN must restore armed starter pistol"
        );
    }

    #[test]
    fn subtitle_queue_plays_fifo_and_gunfire_smashes_open_space_pile_without_campaign() {
        let mut ws = WeaponStats::new(40.0, 0.15, Some(1.0), Some(4200.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.2);
        let slot = LoadoutSlot::new(
            "Synthetic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let piles = LootContainerRegistry::from_placements(vec![crate::interact::LootContainerPlacement {
            object_path: "Test.BullymongPile_OpenAir".into(),
            kind: LootContainerKind::TrashPile,
            pos: [400.0, 0.0, 0.0],
            yaw_rad: 0.0,
        }]);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            // Aim slightly down (~-10 deg) so the open-air shot ray passes directly through the pile at X=400, Z=24
            // while continuing past it to the distant floor/max-range impact point.
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(-1800, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]))
        .with_loot_containers(piles);

        // Enqueue two subtitles back-to-back and verify FIFO handoff.
        sim.enqueue_dialog_subtitle("Speaker A", "First synthetic line", 0.5);
        sim.enqueue_dialog_subtitle("Speaker B", "Second synthetic line", 1.0);
        assert_eq!(
            sim.dialog_subtitle
                .as_ref()
                .map(|sub| (sub.speaker.as_str(), sub.line.as_str())),
            Some(("Speaker A", "First synthetic line"))
        );
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        for _ in 0..40 {
            let _ = sim.step(&[HostCommand::Play(PlayInput::default())], dt);
        }
        assert_eq!(
            sim.dialog_subtitle
                .as_ref()
                .map(|sub| (sub.speaker.as_str(), sub.line.as_str())),
            Some(("Speaker B", "Second synthetic line"))
        );

        // Flood queue with 40 lines -> active stays intact and queue stays strictly bounded at 32
        // retaining the newest 32 lines in exact FIFO order (oldest evicted).
        for i in 0..40usize {
            sim.enqueue_dialog_subtitle("Burst", format!("Burst line {i}"), 1.0);
        }
        assert_eq!(sim.dialog_subtitle_queue.len(), 32);
        assert_eq!(
            sim.dialog_subtitle_queue.front().map(|(_, ln, _)| ln.as_str()),
            Some("Burst line 8")
        );
        assert_eq!(
            sim.dialog_subtitle_queue.back().map(|(_, ln, _)| ln.as_str()),
            Some("Burst line 39")
        );
        // Map rebuild clears both active and queued headless subtitles cleanly.
        sim.rebuild_early_campaign_for_current_map();
        assert!(sim.dialog_subtitle.is_none());
        assert!(sim.dialog_subtitle_queue.is_empty());

        // Fire straight ahead in open space (shot.end_point lands ~4200 uu away, far behind the pile at X=400).
        let fire = PlayInput { fire: true, ..PlayInput::default() };
        let snap = sim
            .step(&[HostCommand::Play(fire)], dt)
            .expect("fire step");
        let pile = sim.loot_containers.containers().first().expect("pile");
        assert!(
            !pile.is_closed(),
            "gunfire along ray segment must smash pile even without early_campaign"
        );
        assert!(
            snap.story_world_sfx_events
                .iter()
                .any(|e| e.event_name == "Ak_Play_Obj_BullyMong_Pile_Open"),
            "smashing pile must emit Ak_Play_Obj_BullyMong_Pile_Open"
        );
    }

    #[test]
    fn weapon_fire_triggers_damped_camera_recoil_that_recovers_to_zero_without_mutating_mover_view() {
        let mut ws = WeaponStats::new(20.0, 0.25, Some(1.0), Some(4500.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.2);
        let slot = LoadoutSlot::new(
            "Synthetic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let initial_rot = Rotator::new(120, 4096, 0);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], initial_rot),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]));

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0));

        // Shot 1 (hip-fire): triggers positive upward pitch kick and positive first-shot yaw micro-kick
        // on Snapshot::view without mutating mover.view.
        let s_fire1 = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("shot 1");
        let (p1, y1) = sim.camera_recoil_rad();
        assert!(p1 > 0.005, "pistol shot must apply upward pitch kick, got {p1}");
        assert!(y1 > 0.0, "first shot must apply deterministic +yaw micro-kick, got {y1}");
        assert_eq!(sim.mover.view, initial_rot, "camera recoil must never mutate mover.view");
        let v1 = s_fire1.view.expect("view pose");
        assert!(
            v1.rotation.pitch > initial_rot.pitch,
            "Snapshot view pitch ({}) must kick above mover.view.pitch ({})",
            v1.rotation.pitch,
            initial_rot.pitch
        );

        // Idle frames smoothly decay recoil pitch and yaw back to exact zero (~0.7 s at 14/s).
        let mut last_snap = s_fire1;
        for _ in 0..50 {
            last_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("recover step");
        }
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0), "recoil must smoothly recover to zero");
        assert_eq!(
            last_snap.view.expect("recovered view").rotation,
            initial_rot,
            "recovered Snapshot view must match mover.view exactly"
        );

        // Shot 2: deterministic alternating horizontal yaw micro-kick flips sign (-yaw).
        let _ = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("shot 2");
        let (p2, y2) = sim.camera_recoil_rad();
        assert!(p2 > 0.005);
        assert!(y2 < 0.0, "second shot must alternate to -yaw micro-kick, got {y2}");
        assert_eq!(sim.mover.view, initial_rot);

        // Recover, engage ADS until blended in, then fire -> ADS recoil multiplier scales kick down.
        for _ in 0..50 {
            let _ = sim
                .step(
                    &[
                        HostCommand::Play(PlayInput::default()),
                        HostCommand::PlayActions(PlayActions {
                            ads_held: Some(true),
                            ..PlayActions::default()
                        }),
                    ],
                    dt,
                )
                .expect("ads settle");
        }
        assert!(sim.ads_state.recoil_multiplier() < 1.0);
        let _ = sim
            .step(
                &[
                    HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() }),
                    HostCommand::PlayActions(PlayActions {
                        ads_held: Some(true),
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("ads shot");
        let (p_ads, _) = sim.camera_recoil_rad();
        assert!(
            p_ads > 0.0 && p_ads < p1,
            "ADS pitch kick ({p_ads}) must be strictly smaller than hip pitch kick ({p1})"
        );
    }

    #[test]
    fn cabinet_perched_starter_pistol_and_snapshot_waypoint_world_uu_lifecycle() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_GOT_FIRST_GUN, STARTER_PISTOL_BALANCE_PATH,
        };
        use crate::loadout::{CampaignStartProfile, GestaltParts};

        let mut starter_stats = WeaponStats::new(15.0, 0.20, Some(1.0), Some(5000.0));
        starter_stats.clip_size = Some(12);
        starter_stats.initial_clip = Some(12);
        starter_stats.reload_time = Some(1.5);
        let mut pre_rolled = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            starter_stats,
            GestaltParts::default(),
        );
        pre_rolled.balance_path = Some(STARTER_PISTOL_BALANCE_PATH.to_string());

        let syn_cab = [420.0_f32, 0.0, 20.0];
        let syn_sock_pos = [432.5_f32, 11.25, 68.5];
        let syn_sock_rot = Rotator::new(4096, -2048, 0);
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some([480.0, 80.0, 0.0]),
            pistol_cabinet: Some(syn_cab),
            power_switch: Some([620.0, -120.0, 44.0]),
            knuckle_dragger: Some([1400.0, 40.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let profile = CampaignStartProfile::for_map("Glacial_P");
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled.clone()))
        .with_cooked_chapter1_anchors(anchors.clone())
        .with_cabinet_item1_socket(syn_sock_pos, syn_sock_rot)
        .with_campaign_start_profile(&profile);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let s0 = sim
            .step(&[HostCommand::Play(PlayInput::default())], dt)
            .expect("initial step");

        // 1. Perched 3D starter pistol spawns stationary at the cooked Item1 socket world transform,
        //    with beam and aim gated while doors remain closed.
        let pid = sim
            .cabinet_perched_pistol_id()
            .expect("perched starter pistol spawned inside cabinet");
        let perched = sim
            .loot()
            .pickups()
            .iter()
            .find(|p| p.id == pid)
            .expect("perched pickup in loot");
        assert!(perched.perched);
        assert!(!perched.is_airborne());
        assert_eq!(perched.position, syn_sock_pos);
        assert!(perched.suppress_beam);
        assert!(perched.non_interactive);
        assert!(s0.loot_beams.is_empty(), "closed cabinet must not leak a vertical loot beam");

        // 2. Waypoint helpers forward early_campaign's active_objective_waypoint() cleanly.
        let expected_wp = sim
            .early_campaign()
            .and_then(|ec| ec.active_objective_waypoint())
            .map(|(pos, _)| pos);
        assert!(expected_wp.is_some(), "active Chapter 1 objective must have a waypoint");
        assert_eq!(sim.active_waypoint_world_uu(), expected_wp);
        assert_eq!(snapshot_waypoint_world_uu(&s0), expected_wp);

        // 3. Two-step [E] interact at the pistol cabinet: Step 1 opens doors, Step 2 equips
        //    the starter pistol and clears the perched cabinet pickup cleanly.
        sim.mover.location = [f64::from(syn_cab[0]) - 60.0, f64::from(syn_cab[1]), 78.0];
        sim.mover.view = Rotator::new(0, 0, 0);
        let _s1_open = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("open cabinet step 1");
        let s1 = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("loot cabinet step 2");
        assert!(!sim.is_unarmed());
        assert_eq!(s1.active_weapon_slot, Some(0));
        assert_eq!(s1.arms_action, Some(ArmsAction::Equip));
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN)
        );
        assert_eq!(
            sim.cabinet_perched_pistol_id(),
            None,
            "perched starter pistol must clear once player equips it"
        );
        assert!(
            sim.loot().pickups().iter().all(|p| p.id != pid),
            "perched pickup must be removed from LootWorldState on equip"
        );

        // 4. Without a cooked socket table, fallback perches at cabinet anchor + [0, 0, 48].
        let mut fallback_sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(Vec::new()))
        .with_starter_pistol_slot(Some(pre_rolled))
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&profile);
        let _ = fallback_sim
            .step(&[HostCommand::Play(PlayInput::default())], dt)
            .expect("fallback step");
        let fb_pid = fallback_sim
            .cabinet_perched_pistol_id()
            .expect("fallback perched pistol");
        let fb_pickup = fallback_sim
            .loot()
            .pickups()
            .iter()
            .find(|p| p.id == fb_pid)
            .expect("fallback pickup");
        assert_eq!(fb_pickup.position, [syn_cab[0], syn_cab[1], syn_cab[2] + 48.0]);
    }

    #[test]
    fn playworld_wires_cooked_pistol_kick_and_viewmodel_sway_into_view_and_feel_offset() {
        let mut ws = WeaponStats::new(15.0, 0.20, Some(1.0), Some(4500.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.4);
        let slot = LoadoutSlot::new(
            "Basic Repeater",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );
        let initial_rot = Rotator::new(0, 0, 0);
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], initial_rot),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![slot]));

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));

        // 1. Verify cooked Pistol KickData on WeaponFeel & Gun, and pure view offset on PlayWorld::view.
        assert_eq!(*sim.weapon_feel().kick_data(), crate::weapon::COOKED_PISTOL_KICK_DATA);
        let s_fire = sim
            .step(&[HostCommand::Play(PlayInput { fire: true, ..PlayInput::default() })], dt)
            .expect("pistol fire");
        assert!(sim.weapon_feel().view_kick().current_pitch > 0.0);
        assert_eq!(sim.mover.view, initial_rot);
        let fired_view = s_fire.view.expect("view pose");
        assert!(fired_view.rotation.pitch > initial_rot.pitch);

        // Settle cleanly back to 0 kick & original aim.
        let mut settled = s_fire;
        for _ in 0..50 {
            settled = sim.step(&[HostCommand::Play(PlayInput::default())], dt).expect("settle");
        }
        assert_eq!(sim.camera_recoil_rad(), (0.0, 0.0));
        assert_eq!(settled.view.expect("settled view").rotation, initial_rot);

        // 2. Verify ViewModelSway clamps to 256 ru and drives Snapshot::weapon_feel_offset when turning.
        assert!(sim.viewmodel_sway().is_at_rest());
        let turn_snap = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    yaw: 4096,
                    pitch: 2048,
                    ..PlayInput::default()
                })],
                dt,
            )
            .expect("turn step");
        assert!(!sim.viewmodel_sway().is_at_rest());
        let (sway_pos, sway_rot) = turn_snap.weapon_feel_offset;
        assert!(sway_pos[1].abs() > 0.0 || sway_rot[1].abs() > 0.0);
        let max_lead_rad = crate::viewmodel::VIEW_MODEL_MAX_LEAD_RAD;
        assert!(sway_rot[0].abs() <= max_lead_rad + 1e-5);
        assert!(sway_rot[1].abs() <= max_lead_rad + 1e-5);
    }

    #[test]
    fn w3_integration_zone_music_shelf_dedup_black_market_and_respawn_exits() {
        use crate::ai::{WorldEnemyKind, WorldEnemySpawnPoint, WorldEncounterDirector};
        use crate::fast_travel_station::{
            FastTravelStationsState, PlacedTravelStation, StationExitPoint, TravelStationKind,
        };
        use crate::vendors::VendorMachine;
        use ow_mission::vendors::ShopKind;

        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 80.0], Rotator::default());
        let stats = Rc::new(RefCell::new(PlayStats::default()));

        // 1. SouthernShelf_P zone music resolves to SouthernShelf (not Glacial) and dedups story spawns.
        let mut shelf_sim =
            PlayWorld::new(CollisionWorld::new(Vec::new()), mover.clone(), None, Rc::clone(&stats))
                .with_map_name("SouthernShelf_P");
        assert_eq!(shelf_sim.compute_zone_music_track(), ZoneMusicTrack::SouthernShelf);

        let shelf_spawns = vec![
            WorldEnemySpawnPoint {
                id: "Shelf_Boss_Flynt".to_string(),
                level_name: "SouthernShelf_Combat".to_string(),
                location: [500.0, 0.0, 80.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::BossCaptainFlynt,
                is_boss: true,
                den_radius_uu: 300.0,
                max_active: 1,
                respawn_delay_sec: 999.0,
                blueprint: None,
            },
            WorldEnemySpawnPoint {
                id: "Shelf_Mid_BanditCamp".to_string(),
                level_name: "SouthernShelf_Combat".to_string(),
                location: [900.0, 0.0, 80.0],
                yaw_deg: 0.0,
                archetype: WorldEnemyKind::MarauderRanged,
                is_boss: false,
                den_radius_uu: 300.0,
                max_active: 2,
                respawn_delay_sec: 30.0,
                blueprint: None,
            },
        ];
        shelf_sim = shelf_sim.with_world_encounters(WorldEncounterDirector::new(shelf_spawns, 42));
        // Unified Phase 3 architecture: SouthernShelf_P keeps ALL spawns in ONE WorldEncounterDirector
        // and gates Captain Flynt via `set_encounter_enabled` instead of deleting dens!
        let remaining_ids: Vec<&str> = shelf_sim
            .world_encounters
            .as_ref()
            .unwrap()
            .spawns()
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert!(
            remaining_ids.contains(&"Shelf_Boss_Flynt"),
            "Captain Flynt den must stay unified in WorldEncounterDirector: {remaining_ids:?}"
        );
        assert!(
            remaining_ids.contains(&"Shelf_Mid_BanditCamp"),
            "Non-story bandit camp must remain active: {remaining_ids:?}"
        );

        // 2. FastTravelStationsState populates HostPlayDownRuntime round-robin respawn exit points.
        let station = PlacedTravelStation {
            level: "Synthetic".to_string(),
            path: "Synthetic.FastTravelStation_0".to_string(),
            kind: TravelStationKind::FastTravel,
            travel_definition: None,
            teleport_dest_path: None,
            location: [0.0, 0.0, 0.0],
            rotation: Rotator::default(),
            draw_scale: 1.0,
            draw_scale3d: [1.0; 3],
            world_affine: Affine::IDENTITY,
            world_aabb: crate::sanctuary_pillar::Aabb {
                min: [-50.0, -50.0, 0.0],
                max: [50.0, 50.0, 120.0],
            },
            can_resurrect: true,
            touch_radius: None,
            touch_height: None,
            exit_points: vec![
                StationExitPoint::new("Exit_0", [100.0, 0.0, 80.0], Rotator::default()),
                StationExitPoint::new("Exit_1", [200.0, 0.0, 80.0], Rotator::new(0, 16384, 0)),
            ],
        };
        let ft_state = FastTravelStationsState::from_stations(vec![station]);
        let mut sanc_sim = PlayWorld::new(CollisionWorld::new(Vec::new()), mover, None, stats)
            .with_map_name("Sanctuary_P")
            .with_fast_travel_stations(ft_state)
            .with_eridium(12);
        assert_eq!(sanc_sim.host_down.respawn_exit_points().len(), 2);
        assert_eq!(sanc_sim.host_down.next_respawn_exit_index(), 1);

        // 3. Crazy Earl's Black Market uses the 9-row Eridium SDU catalog and upgrades backpack capacity.
        let bm_machine = VendorMachine {
            id: "Synthetic_BlackMarket".to_string(),
            point: "Synthetic_BlackMarket_Point".to_string(),
            kind: ShopKind::BlackMarket,
            display_name: "Crazy Earl's Black Market".to_string(),
            location: [100.0, 0.0, 80.0],
            rotation: Rotator::default(),
            world_min: [60.0, -40.0, 0.0],
            world_max: [140.0, 40.0, 160.0],
            stock: Vec::new(),
            restock_count: 0,
        };
        sanc_sim = sanc_sim.with_vendors(VendorsState::from_machines(
            vec![bm_machine],
            20.0,
            8,
            Vec::new(),
        ));
        let mut cues = Vec::new();
        sanc_sim.open_nearest_vendor(&mut cues);
        assert!(sanc_sim.is_open_vendor_black_market());
        assert_eq!(sanc_sim.black_market().rows.len(), 9);
        let cap_before = sanc_sim.inventory.capacity();
        let eridium_before = sanc_sim.player_eridium();
        let mut arms_action = None;
        sanc_sim.confirm_open_vendor(&mut cues, &mut arms_action);
        assert!(sanc_sim.player_eridium() < eridium_before);
        assert!(sanc_sim.inventory.capacity() > cap_before);
        assert!(cues.contains(&WorldAudioCue::VendorBuy));
    }

    #[test]
    fn w6_4_light_bullet_hits_and_kills_early_campaign_boss_at_800_uu() {
        use crate::early_campaign::{
            CookedChapter1Anchors, EarlyCampaignController, FLAG_EYE_RIP_COMPLETED,
            FLAG_GLACIAL_GATE_UNLOCKED,
        };
        use crate::weapon_firing_data::WeaponFireKind;
        use ow_save::campaign::{FLAG_FIRST_GUN_LOOTED, FLAG_HUD_BOOTED};

        let mut ws = WeaponStats::new(700.0, 0.04, Some(1.0), Some(6000.0));
        ws.clip_size = Some(12);
        ws.initial_clip = Some(12);
        ws.initial_total_ammo = Some(120);
        ws.reload_time = Some(1.4);
        ws.spread_degrees = 0.0;
        ws.firing_profile.fire_kind = WeaponFireKind::LightBullet;
        ws.firing_profile.speed_uu_s = 21_500.0;
        let slot = LoadoutSlot::new(
            "Test LightBullet Pistol",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            ws,
            crate::loadout::GestaltParts::default(),
        );

        let mut save = CampaignSaveState::new_game_opening();
        save.mark_story_flag(FLAG_HUD_BOOTED);
        save.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        save.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        save.mark_story_flag(FLAG_GLACIAL_GATE_UNLOCKED);

        let anchors = CookedChapter1Anchors {
            knuckle_dragger: Some([800.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let ec = EarlyCampaignController::for_map(
            "Glacial_P",
            [0.0, 0.0, 0.0],
            save,
            LevelTravelPortalSet::default(),
        )
        .with_cooked_chapter1_anchors(anchors);

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::clone(&stats),
        )
        .with_map_name("Glacial_P")
        .with_loadout(PlayLoadout::new(vec![slot]));
        sim.early_campaign = Some(ec);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Step past initial boss-intro freeze so Knuckle Dragger is live & combat-active inside
        // the ONE unified `WorldEncounterDirector`.
        for _ in 0..320 {
            let _ = sim.step(&[HostCommand::Play(PlayInput::default())], dt).expect("warmup");
            let kd_ready = sim
                .world_encounters()
                .is_some_and(|d| d.enemies_matching_boss_id("knuckle_dragger").iter().any(|e| e.is_alive()));
            if kd_ready && !sim.is_boss_intro_freeze_active() {
                break;
            }
        }
        assert!(
            !sim.is_boss_intro_freeze_active(),
            "boss intro freeze must finish before firing"
        );
        assert!(
            sim.last_early_campaign_actors.iter().all(|a| !a.hostile),
            "early_campaign must emit zero duplicate hostile actors when unified with WorldEncounterDirector"
        );
        // Position player exactly 800 uu in front of Knuckle Dragger aiming straight at his torso.
        let kd_inst = sim
            .world_encounters()
            .unwrap()
            .enemies_matching_boss_id("knuckle_dragger")
            .into_iter()
            .find(|e| e.is_alive())
            .expect("live hostile Knuckle Dragger in WorldEncounterDirector")
            .clone();
        let kd_id = kd_inst.entity_id;
        let hp_before = kd_inst.hp;
        assert!(hp_before > 0.0, "Knuckle Dragger must start with positive HP");
        sim.mover.location = [
            kd_inst.location[0] - 800.0,
            kd_inst.location[1],
            kd_inst.location[2],
        ];
        sim.mover.view = Rotator::new(0, 0, 0);
        sim.sync_world_encounters_snapshots_and_registry();

        let kd_target_name = combat::world_enemy_target_name(kd_id);
        let kd_obj = sim
            .target_registry
            .find_by_name(&kd_target_name)
            .expect("Knuckle Dragger must be registered in target_registry");
        assert!(
            sim.target_registry
                .collect_pawn_targets()
                .iter()
                .any(|pt| pt.pawn == kd_obj),
            "Knuckle Dragger must be present in pawn_targets for LightBullet sweeps"
        );

        // Fire first LightBullet shot: must NOT emit a fake 75 uu ShotVfxEvent stub!
        let fire_snap = sim
            .step(
                &[HostCommand::Play(PlayInput {
                    fire: true,
                    ..PlayInput::default()
                })],
                dt,
            )
            .expect("fire shot 1");
        assert!(
            fire_snap.shot_vfx.is_empty(),
            "LightBullet must not emit a fake 75 uu ShotVfxEvent tracer stub"
        );

        // Step for ~0.067 s (4 ticks at 60 Hz; 21,500 uu/s travels ~1,433 uu > 800 uu) and confirm hit.
        let mut saw_floating_dmg = !fire_snap.floating_damage.is_empty();
        for _ in 0..4 {
            let s = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("bullet flight");
            if !s.floating_damage.is_empty() {
                saw_floating_dmg = true;
            }
        }
        let hp_after_shot_1 = sim
            .world_encounters()
            .and_then(|d| d.enemy(kd_id))
            .map_or(0.0, |e| e.hp);
        assert!(
            hp_after_shot_1 < hp_before,
            "LightBullet at 800 uu must hit and reduce Knuckle Dragger HP (before={hp_before:?}, after={hp_after_shot_1:?})"
        );
        assert!(
            saw_floating_dmg,
            "LightBullet hit on Knuckle Dragger must emit floating damage numbers"
        );
        assert!(
            sim.projectile_damage_log
                .iter()
                .any(|ev| ev.target_name == kd_target_name && ev.damage > 0.0),
            "projectile_damage_log must record direct hit on Knuckle Dragger"
        );

        // Keep firing within 0.15 s total (9 ticks at 60 Hz) until Knuckle Dragger dies.
        for _ in 0..9 {
            let _ = sim
                .step(
                    &[HostCommand::Play(PlayInput {
                        fire: true,
                        ..PlayInput::default()
                    })],
                    dt,
                )
                .expect("follow-up fire");
            let alive = sim
                .world_encounters()
                .and_then(|d| d.enemy(kd_id))
                .is_some_and(|e| e.is_alive());
            if !alive {
                break;
            }
        }
        let kd_after = sim.world_encounters().and_then(|d| d.enemy(kd_id));
        assert!(
            kd_after.is_none_or(|e| !e.is_alive() && e.hp <= 0.0),
            "LightBullet shots must kill Knuckle Dragger within 0.15 s (state={kd_after:?})"
        );
        assert!(
            stats.borrow().combat_kills >= 1,
            "killing Knuckle Dragger with LightBullets must increment combat_kills"
        );
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .is_boss_defeated(crate::early_campaign::BOSS_ID_KNUCKLE_DRAGGER),
            "killing Knuckle Dragger in WorldEncounterDirector must advance EarlyCampaignController boss defeat"
        );
        assert!(
            !sim.target_registry
                .collect_pawn_targets()
                .iter()
                .any(|pt| pt.pawn == kd_obj),
            "defeated Knuckle Dragger must be removed from live pawn_targets"
        );
    }

    #[test]
    fn w6_4_eye_rip_cutscene_hides_knuckle_dragger_boss_bar_and_target_hitbox() {
        use crate::doors::{Door, DoorLockState, DoorMotion, DoorPhase, DoorsState};
        use crate::early_campaign::{CookedChapter1Anchors, EarlyCampaignController};
        use ow_assets::scene::ExportKey;

        let origin = [0.0_f32, 0.0, 0.0];
        let front_door_pos = [320.0_f32, 0.0, 0.0];
        let shelter_pos = [560.0_f32, 0.0, 0.0];
        let cab_pos = [640.0_f32, 40.0, 0.0];
        let kd_den = [2400.0_f32, 0.0, 0.0];
        let anchors = CookedChapter1Anchors {
            claptrap_hub: Some(shelter_pos),
            pistol_cabinet: Some(cab_pos),
            knuckle_dragger: Some(kd_den),
            ..CookedChapter1Anchors::default()
        };
        let min_b = [front_door_pos[0] - 20.0, -60.0, 0.0];
        let max_b = [front_door_pos[0] + 20.0, 60.0, 180.0];
        let front_door = Door {
            key: ExportKey { level: 0, export: 15 },
            path: "Glacial_P.InterpActor_15".to_string(),
            mesh: "BanditDoorVar2Door".to_string(),
            display_name: "BanditDoorVar2Door".to_string(),
            rest_affine: Affine::IDENTITY,
            local_min: min_b,
            local_max: max_b,
            motion: DoorMotion::Slide {
                delta_local: [0.0, 0.0, 180.0],
            },
            travel_seconds: 0.4,
            phase: DoorPhase::Closed,
            progress: 0.0,
            collision_source: Some(15),
            collision_enabled: true,
            world_min: min_b,
            world_max: max_b,
            rest_world_min: min_b,
            rest_world_max: max_b,
            lock_state: DoorLockState::Unlocked,
            story_tag: None,
            attachments: Vec::new(),
        };
        let doors = DoorsState::from_doors(vec![front_door]);

        let mut ec = EarlyCampaignController::for_map(
            "Glacial_P",
            origin,
            CampaignSaveState::new_game_opening(),
            LevelTravelPortalSet::default(),
        )
        .with_cooked_chapter1_anchors(anchors);
        ec.skip_opening_cinematic();

        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_map_name("Glacial_P");
        sim.doors = doors;
        sim.early_campaign = Some(ec);

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Escort Claptrap into the shelter until EyeRipAmbush cutscene becomes active.
        let mut cutscene_snap = None;
        for _ in 0..800 {
            if let Some(ct_pos) = sim
                .early_campaign
                .as_ref()
                .and_then(|c| c.actor_position("claptrap"))
            {
                sim.mover.location = [
                    f64::from(ct_pos[0]) - 120.0,
                    f64::from(ct_pos[1]),
                    f64::from(ct_pos[2]) + 44.0,
                ];
                sim.mover.view = Rotator::new(0, 0, 0);
            }
            let snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("escort step");
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some())
            {
                cutscene_snap = Some(snap);
                break;
            }
        }
        let snap = cutscene_snap.expect("EyeRipAmbush must trigger when Claptrap & player enter shelter");
        assert!(
            sim.early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some()),
            "EyeRipAmbush must remain active on inspection frame"
        );
        assert!(
            sim.last_early_campaign_actors.iter().any(|a| {
                a.id == "eye_rip_knuckle_dragger_prop"
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger
                    && a.anim_role == ow_assets::story_cast::StoryAnimRole::EyeRip
                    && a.suppress_boss_bar
                    && a.matinee_driven
            }),
            "Knuckle Dragger must be staged as non-combat EyeRip cutscene prop"
        );
        assert!(
            !sim.last_early_campaign_actors
                .iter()
                .any(|a| a.id == "knuckle_dragger"),
            "live combat boss knuckle_dragger must remain hidden during EyeRipAmbush"
        );
        assert!(
            snap.hud
                .as_ref()
                .and_then(|h| h.boss_enemy_hud.as_ref())
                .is_none(),
            "boss_enemy_hud (`02 Knuckle Dragger`) must be None during EyeRipAmbush cutscene"
        );
        assert!(
            snap.hud
                .as_ref()
                .and_then(|h| h.target_enemy_hud.as_ref())
                .is_none(),
            "target_enemy_hud must be None during EyeRipAmbush cutscene"
        );

        let kd_target_name = combat::early_campaign_actor_target_name("knuckle_dragger");
        let pawn_targets = sim.target_registry.collect_pawn_targets();
        let kd_in_pawn_targets = sim
            .target_registry
            .targets
            .iter()
            .filter(|t| t.name == kd_target_name)
            .any(|t| pawn_targets.iter().any(|pt| pt.pawn == t.obj));
        assert!(
            !kd_in_pawn_targets,
            "Knuckle Dragger must be excluded from pawn_targets during EyeRipAmbush cutscene"
        );
    }

    #[test]
    fn w6b_eye_rip_matinee_propagates_director_camera_bypasses_floor_snap_and_suppresses_boss_bar() {
        use crate::early_campaign::{
            CookedChapter1Anchors, CookedEyeRipMatinee, CookedMatineeActorGroup,
            CookedMatineeCameraGroup,
        };
        use crate::world::matinee::track::{
            AnimControlKey, AnimControlTrack, ColorScaleTrack, Curve, DirectorCut, DirectorTrack,
            EventKey, EventTrack, FadeTrack, FloatCurve, FloatKey, Key, Mode, MoveFrame, MoveTrack,
            RotMode, SlomoTrack, VisibilityAction, VisibilityCondition, VisibilityKey,
            VisibilityTrack,
        };

        let vec_key = |time: f32, value: [f32; 3]| Key {
            time,
            value,
            arrive: [0.0; 3],
            leave: [0.0; 3],
            mode: Mode::Linear,
        };
        let flt_key = |time: f32, value: f32| FloatKey {
            time,
            value,
            arrive: 0.0,
            leave: 0.0,
            mode: Mode::Linear,
        };
        // Synthetic elevated Matinee stage (Z = 320 uu above open_floor_world()'s Z = 0 floor)
        // so any unintended floor-snap immediately flattens Z to 0.0 and gets caught.
        let stage_pos = [560.0_f32, 0.0, 320.0];
        let leap_pos = [420.0_f32, 30.0, 1280.0];
        let cam1_pos = [100.0_f32, 200.0, 900.0];
        let cam2_pos = [300.0_f32, 400.0, 500.0];
        let matinee = CookedEyeRipMatinee {
            interp_length_sec: 12.0,
            director_group_name: "SynthDir".to_string(),
            director: DirectorTrack {
                cuts: vec![
                    DirectorCut {
                        time: 0.0,
                        transition_time: 0.0,
                        target_cam_group: "Camera".to_string(),
                    },
                    DirectorCut {
                        time: 3.5,
                        transition_time: 0.0,
                        target_cam_group: "Camera2".to_string(),
                    },
                ],
                simulate_camera_cuts_on_clients: false,
            },
            events: EventTrack {
                keys: vec![EventKey {
                    time: 8.2,
                    event_name: "ToggleEyeOff".to_string(),
                }],
                fire_forwards: true,
                fire_backwards: true,
                fire_jumping_forwards: false,
            },
            slomo: SlomoTrack {
                curve: FloatCurve {
                    keys: vec![flt_key(0.0, 1.0), flt_key(12.0, 1.0)],
                    broken: false,
                },
            },
            fade: FadeTrack {
                curve: FloatCurve {
                    keys: vec![flt_key(0.0, 0.8), flt_key(0.5, 0.0)],
                    broken: false,
                },
                persist_fade: false,
            },
            color_scale: ColorScaleTrack {
                curve: Curve::default(),
            },
            cameras: vec![
                CookedMatineeCameraGroup {
                    group_name: "Camera".to_string(),
                    move_track: MoveTrack {
                        position: Curve {
                            keys: vec![vec_key(0.0, cam1_pos)],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(0.0, [0.0, -70.0, -120.0])],
                            broken: false,
                        },
                        frame: MoveFrame::World,
                        rot_mode: RotMode::Keyframed,
                        disable_movement: false,
                        use_quat_interpolation: false,
                    },
                    fov_curve: FloatCurve {
                        keys: vec![flt_key(0.0, 70.0)],
                        broken: false,
                    },
                },
                CookedMatineeCameraGroup {
                    group_name: "Camera2".to_string(),
                    move_track: MoveTrack {
                        position: Curve {
                            keys: vec![vec_key(3.5, cam2_pos)],
                            broken: false,
                        },
                        euler: Curve {
                            keys: vec![vec_key(3.5, [0.0, 15.0, -45.0])],
                            broken: false,
                        },
                        frame: MoveFrame::World,
                        rot_mode: RotMode::Keyframed,
                        disable_movement: false,
                        use_quat_interpolation: false,
                    },
                    fov_curve: FloatCurve {
                        keys: vec![flt_key(3.5, 50.0)],
                        broken: false,
                    },
                },
            ],
            claptrap: CookedMatineeActorGroup {
                group_name: "ClapTrap".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![vec_key(0.0, stage_pos)],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![vec_key(0.0, [0.0, 0.0, 30.0])],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: false,
                },
                anim_track: Some(AnimControlTrack {
                    keys: vec![AnimControlKey {
                        start_time: 0.5,
                        seq_name: "Titlecard_Knuckledragger_Claptrap".to_string(),
                        start_offset: 0.0,
                        end_offset: 0.0,
                        play_rate: 1.0,
                        looping: false,
                        reverse: false,
                    }],
                    slot_name: String::new(),
                    enable_root_motion: false,
                }),
                visibility_track: Some(VisibilityTrack {
                    keys: vec![
                        VisibilityKey {
                            time: 0.0,
                            action: VisibilityAction::Show,
                            active_condition: VisibilityCondition::Always,
                        },
                        VisibilityKey {
                            time: 10.5,
                            action: VisibilityAction::Hide,
                            active_condition: VisibilityCondition::Always,
                        },
                    ],
                    fire_forwards: true,
                    fire_backwards: true,
                    fire_jumping_forwards: false,
                }),
                ak_events: Vec::new(),
            },
            bullymong: CookedMatineeActorGroup {
                group_name: "Bullymong".to_string(),
                move_track: MoveTrack {
                    position: Curve {
                        keys: vec![
                            vec_key(0.0, stage_pos),
                            vec_key(10.5, stage_pos),
                            vec_key(11.1, leap_pos),
                        ],
                        broken: false,
                    },
                    euler: Curve {
                        keys: vec![
                            vec_key(0.0, [0.0, 0.0, 30.0]),
                            vec_key(10.5, [0.0, 0.0, 30.0]),
                            vec_key(11.1, [0.0, 0.0, 30.0]),
                        ],
                        broken: false,
                    },
                    frame: MoveFrame::World,
                    rot_mode: RotMode::Keyframed,
                    disable_movement: false,
                    use_quat_interpolation: true,
                },
                anim_track: Some(AnimControlTrack {
                    keys: vec![AnimControlKey {
                        start_time: 0.5,
                        seq_name: "Titlecard_Knuckledragger".to_string(),
                        start_offset: 0.0,
                        end_offset: 0.0,
                        play_rate: 1.0,
                        looping: false,
                        reverse: false,
                    }],
                    slot_name: String::new(),
                    enable_root_motion: false,
                }),
                visibility_track: Some(VisibilityTrack {
                    keys: vec![
                        VisibilityKey {
                            time: 0.0,
                            action: VisibilityAction::Show,
                            active_condition: VisibilityCondition::Always,
                        },
                        VisibilityKey {
                            time: 11.5,
                            action: VisibilityAction::Hide,
                            active_condition: VisibilityCondition::Always,
                        },
                    ],
                    fire_forwards: true,
                    fire_backwards: true,
                    fire_jumping_forwards: false,
                }),
                ak_events: Vec::new(),
            },
        };

        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some([1200.0, 0.0, 0.0]),
            knuckle_dragger: Some([3500.0, 0.0, 0.0]),
            ..CookedChapter1Anchors::default()
        };
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_map_name("Glacial_P")
        .with_cooked_chapter1_anchors(anchors)
        .with_cooked_eye_rip_matinee(matinee);
        sim.rebuild_early_campaign_for_current_map();
        sim.early_campaign
            .as_mut()
            .expect("early_campaign")
            .skip_opening_cinematic();

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let mut first_cutscene_snap = None;
        for _ in 0..800 {
            if let Some(ct_pos) = sim
                .early_campaign
                .as_ref()
                .and_then(|c| c.actor_position("claptrap"))
            {
                sim.mover.location = [
                    f64::from(ct_pos[0]) - 80.0,
                    f64::from(ct_pos[1]),
                    f64::from(ct_pos[2]) + 44.0,
                ];
            }
            let snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("escort step");
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_some())
            {
                first_cutscene_snap = Some(snap);
                break;
            }
        }
        let snap0 = first_cutscene_snap.expect("EyeRipAmbush must trigger");
        let cam0 = snap0
            .matinee_director_camera
            .as_ref()
            .expect("Snapshot::matinee_director_camera must populate on EyeRipAmbush");
        assert_eq!(cam0.camera_group, "Camera");
        assert_eq!(cam0.location, cam1_pos);
        assert_eq!(cam0.fov_angle_deg, Some(70.0));
        assert!(
            cam0.fade_alpha.is_some_and(|a| a.is_finite() && a > 0.0),
            "expected active fade_alpha at cutscene start, got {:?}",
            cam0.fade_alpha
        );
        let ct_draw = snap0
            .story_actors
            .iter()
            .find(|a| a.id == "claptrap")
            .expect("matinee claptrap draw instance");
        assert!(ct_draw.matinee_driven, "claptrap draw must be matinee_driven");
        assert!(
            (ct_draw.feet_pos_uu[2] - stage_pos[2]).abs() < 1e-3,
            "matinee_driven claptrap must bypass floor-snap (expected {:?}, got {:?})",
            stage_pos[2],
            ct_draw.feet_pos_uu[2]
        );
        assert_eq!(ct_draw.effective_ground_offset_z_uu(-42.0), 0.0);
        let kd_draw = snap0
            .story_actors
            .iter()
            .find(|a| a.id == "eye_rip_knuckle_dragger_prop")
            .expect("matinee knuckle dragger prop draw instance");
        assert!(kd_draw.matinee_driven, "kd prop draw must be matinee_driven");
        assert!(
            (kd_draw.feet_pos_uu[2] - stage_pos[2]).abs() < 1e-3,
            "matinee_driven kd prop must bypass floor-snap (expected {:?}, got {:?})",
            stage_pos[2],
            kd_draw.feet_pos_uu[2]
        );

        // Advance through Camera2 cut and the t = 10.5..11.1 s roof-leap trajectory, then to completion.
        let mut saw_cam2 = false;
        let mut saw_roof_leap_verbatim = false;
        let mut cleared_after_end = false;
        for _ in 0..850 {
            let s = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("cutscene tick");
            if let Some(cam) = s.matinee_director_camera.as_ref() {
                if cam.camera_group == "Camera2" {
                    saw_cam2 = true;
                    assert_eq!(cam.location, cam2_pos);
                    assert_eq!(cam.fov_angle_deg, Some(50.0));
                }
            }
            if let Some(kd) = s
                .story_actors
                .iter()
                .find(|a| a.id == "eye_rip_knuckle_dragger_prop")
                && kd.feet_pos_uu[2] > 1000.0
            {
                assert!(kd.matinee_driven);
                saw_roof_leap_verbatim = true;
            }
            if sim
                .early_campaign
                .as_ref()
                .is_some_and(|c| c.active_eye_rip_cutscene().is_none())
            {
                assert!(
                    s.matinee_director_camera.is_none(),
                    "matinee_director_camera must clear once EyeRipAmbush completes"
                );
                cleared_after_end = true;
                break;
            }
        }
        assert!(saw_cam2, "must transition to Camera2 director cut");
        assert!(
            saw_roof_leap_verbatim,
            "matinee_driven KD prop must preserve Z > 1000 uu roof leap without floor-snapping"
        );
        assert!(
            cleared_after_end,
            "EyeRipAmbush must complete and clear Snapshot::matinee_director_camera"
        );

        // Defense-in-depth check: even outside an active EyeRip cutscene, an actor with
        // `suppress_boss_bar: true` must never surface in `boss_enemy_hud`.
        sim.last_early_campaign_actors.push(EarlyCampaignActorPose {
            id: "suppressed_boss_synth".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::BossKnuckleDragger,
            display_name: "Suppressed Boss".to_string(),
            feet_pos_uu: [200.0, 0.0, 0.0],
            yaw_rad: 0.0,
            anim_role: ow_assets::story_cast::StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            hostile: true,
            is_boss: true,
            level: 2,
            health: 100.0,
            max_health: 100.0,
            shield: 0.0,
            max_shield: 0.0,
            alive: true,
            mission_giver_marker: None,
            matinee_driven: false,
            suppress_boss_bar: true,
        });
        let view = ViewPose {
            eye: [0.0, 0.0, 120.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let (_, boss_hud) = sim.select_early_campaign_enemy_hud_bars(view);
        assert!(
            boss_hud.is_none(),
            "suppress_boss_bar actor must be excluded from boss_enemy_hud, got {boss_hud:?}"
        );
    }

    #[test]
    fn w6b_hyperion_ammo_container_spawns_socket_perched_pickups_and_tracks_open_fraction() {
        use crate::interact::{
            LootContainerKind, LootContainerPlacement, LootContainerRegistry,
        };

        let container_pos = [220.0_f32, 0.0, 0.0];
        let reg = LootContainerRegistry::from_placements([LootContainerPlacement {
            object_path: "Synth.HyperionAmmo_AlwaysHealth_0".to_string(),
            kind: LootContainerKind::AmmoCrate,
            pos: container_pos,
            yaw_rad: 0.25,
        }]);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_loot_containers(reg)
        .with_container_socket_poses(crate::loot_meshes::ContainerSocketPoseTable::new());

        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        // Press [E] while looking directly at the HyperionAmmo crate.
        let open_snap = sim
            .step(
                &[
                    HostCommand::Play(PlayInput::default()),
                    HostCommand::PlayActions(PlayActions {
                        interact: true,
                        ..PlayActions::default()
                    }),
                ],
                dt,
            )
            .expect("open HyperionAmmo crate");

        assert_eq!(
            sim.loot.pickups().len(),
            6,
            "HyperionAmmo_AlwaysHealth must spawn 6 perched socket pickups"
        );
        assert_eq!(
            open_snap.loot_pickups_3d.len(),
            6,
            "all 6 perched pickups must emit LootPickup3dVisual entries"
        );
        for p in sim.loot.pickups() {
            assert!(p.perched, "container drop must be perched");
            assert!(
                matches!(p.container_socket, Some((1, _))),
                "perched pickup must stay bound to container id 1 socket, got {:?}",
                p.container_socket
            );
            assert!(
                p.suppress_beam && p.non_interactive,
                "perched pickup must suppress beam and prompt at open_fraction=0.0"
            );
        }

        // Advance ~0.40 s (24 ticks at 60 Hz; open_fraction ~= 0.40 / 1.6333 ~= 0.245 < 0.45).
        let mut mid_snap = open_snap;
        for _ in 0..24 {
            mid_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("early open tick");
        }
        let frac_early = mid_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            frac_early > 0.15 && frac_early < crate::loot::PERCHED_CONTAINER_REVEAL_FRACTION,
            "expected early linear open fraction in (0.15, 0.45), got {frac_early:?}"
        );
        assert!(
            sim.loot
                .pickups()
                .iter()
                .all(|p| p.suppress_beam && p.non_interactive),
            "perched pickups must stay non-interactive & beam-suppressed below 0.45"
        );

        // Advance another ~0.50 s (30 ticks -> total ~0.90 s; open_fraction ~= 0.55 >= 0.45).
        for _ in 0..30 {
            mid_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("reveal open tick");
        }
        let frac_reveal = mid_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            frac_reveal >= crate::loot::PERCHED_CONTAINER_REVEAL_FRACTION && frac_reveal < 1.0,
            "expected reveal open fraction in [0.45, 1.0), got {frac_reveal:?}"
        );
        assert!(
            sim.loot
                .pickups()
                .iter()
                .all(|p| !p.suppress_beam && !p.non_interactive),
            "perched pickups must become interactive with beams once open_fraction >= 0.45"
        );

        // Advance past full 1.6333 s open duration (60 more ticks -> total ~1.90 s; open_fraction == 1.0).
        let mut end_snap = mid_snap;
        for _ in 0..60 {
            end_snap = sim
                .step(&[HostCommand::Play(PlayInput::default())], dt)
                .expect("fully open tick");
        }
        let frac_done = end_snap
            .loot_container_updates
            .first()
            .expect("container update")
            .lid_open_fraction;
        assert!(
            (frac_done - 1.0).abs() < 1e-4,
            "container must finish at linear open_fraction 1.0, got {frac_done:?}"
        );
        assert_eq!(end_snap.loot_pickups_3d.len(), 6);
        // Verify all 6 perched pickups rest cleanly spread above the unfolded trays (Z >= base + 50 uu).
        let positions: Vec<[f32; 3]> = end_snap.loot_pickups_3d.iter().map(|v| v.position).collect();
        for pos in &positions {
            assert!(
                pos[2] >= container_pos[2] + 50.0,
                "perched pickup must rest above open tray (Z >= 50 uu), got {pos:?}"
            );
        }
        let mut min_pair = f64::INFINITY;
        let mut max_pair = 0.0_f64;
        for i in 0..positions.len() {
            for j in (i + 1)..positions.len() {
                let dx = f64::from(positions[i][0]) - f64::from(positions[j][0]);
                let dy = f64::from(positions[i][1]) - f64::from(positions[j][1]);
                let dz = f64::from(positions[i][2]) - f64::from(positions[j][2]);
                let d = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if d < min_pair {
                    min_pair = d;
                }
                if d > max_pair {
                    max_pair = d;
                }
            }
        }
        assert!(
            min_pair >= 20.0 && max_pair >= 120.0,
            "6 perched HyperionAmmo drops must spread across unfolded trays (min={min_pair:?}, max={max_pair:?})"
        );
    }
}

#[cfg(test)]
mod tests_wave5_p5_19 {
    use super::*;
    use ow_ui::movie::MoviePlayer;
    use crate::angel_vog::VogCaller;
    use crate::audio::cues::PlayAudioBridge;
    use crate::hud_movie::{Bl2HudDriver, Bl2HudState, EchoCallerHudState};
    use crate::movement::collide::Brush;
    use crate::pause_movie::{
        FRONT_END_MENU_MAP_NAME, HostUserOptions, MenuCameraPose, MenuStageLayout,
        MenuStandInSlot, OptionsCategory, OptionsRow,
    };
    use crate::ui::RuffleMoviePlayer;
    use ow_ui::movie::{AsValue, MovieDescriptor};

    fn synth_box(lo: V3, hi: V3, source: u32) -> Brush {
        let mut pts = Vec::new();
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        Brush::from_hull(&pts, &[], source).expect("synthetic cuboid brush")
    }

    fn open_floor_world() -> CollisionWorld {
        CollisionWorld::new(vec![synth_box(
            [-5000.0, -5000.0, -100.0],
            [5000.0, 5000.0, 0.0],
            0,
        )])
    }

    fn build_minimal_p5_19_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct A(Vec<u8>);
        impl A {
            fn op(&mut self, b: u8) {
                self.0.push(b);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                self.push_i32(depth);
                self.push_str(name);
                self.push_i32(2);
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str("createEmptyMovieClip");
                self.op(OP_CALL_METHOD);
                self.op(OP_POP);
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                let mut b = A(Vec::new());
                b.push_str("this");
                b.op(OP_GET_VAR);
                b.push_str(field);
                b.push_str("arg");
                b.op(OP_GET_VAR);
                b.op(OP_SET_MEMBER);
                b.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method);
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&1u16.to_le_bytes());
                p.extend_from_slice(b"arg\0");
                p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(&b.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = A(Vec::new());
        a.create_mc(&[], "p1", 1);
        for clip in [
            "health",
            "shield",
            "bullets",
            "levelClassMod",
            "triggeredSkills",
            "character",
            "grenades",
            "MissionNotifications",
        ] {
            a.init_obj(&["p1"], clip);
        }
        a.init_obj(&["p1"], "crosshairs");
        a.init_obj(&["p1", "crosshairs"], "outer");
        a.init_obj(&["p1", "crosshairs", "outer"], "weapon");
        a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "stopFrame");

        a.init_obj(&["p1"], "minimapEcho");
        a.init_obj(&["p1", "minimapEcho"], "echo");
        a.init_obj(&["p1", "minimapEcho", "echo"], "name");
        a.init_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");

        a.op(OP_END);

        let mut tags = Vec::new();
        tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
        tags.extend_from_slice(&[0u8, 0, 0]);
        tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
        tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
        tags.extend_from_slice(&a.0);
        tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
        tags.extend_from_slice(&0u16.to_le_bytes());

        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&(24u16 << 8).to_le_bytes());
        body.extend_from_slice(&1u16.to_le_bytes());
        body.extend_from_slice(&tags);

        let total_len = (8 + body.len()) as u32;
        let mut out = Vec::with_capacity(total_len as usize);
        out.extend_from_slice(b"FWS");
        out.push(8);
        out.extend_from_slice(&total_len.to_le_bytes());
        out.extend_from_slice(&body);
        out
    }

    fn minimal_test_drawer() -> PlayDrawer {
        let plan = DrawPlan {
            meshes: Vec::new(),
            slots: Vec::new(),
            lightings: Vec::new(),
            batches: Vec::new(),
            dynamic_placements: DetMap::new(),
            stats: crate::draw::PlanStats::default(),
        };
        let dummy_tex: TextureSource = Box::new(|_| Err("unused".to_string()));
        PlayDrawer::new(
            plan,
            Lighting::viewer(),
            dummy_tex,
            None,
            None,
            None,
            Rc::new(RefCell::new(PlayDrawReport::default())),
        )
    }

    #[test]
    fn p5_19_angel_vog_activates_ticks_opacity_suppresses_minimap_echo_and_ends_cleanly() {
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        );
        let mut drawer = minimal_test_drawer();

        // Starts completely idle.
        assert!(!sim.angel_vog_state().is_visible());
        assert_eq!(sim.angel_vog_state().opacity(), 0.0);
        assert_eq!(sim.angel_vog_state().active_caller(), None);

        // Trigger synthetic Angel dialog lasting 1.0 s (well above the 0.5 s fade-in).
        sim.set_dialog_subtitle("Angel", "Synthetic guidance test line.", 1.0);

        // After 15 ticks (0.25 s): active and halfway through the 0.5 s fade-in.
        for _ in 0..15 {
            let snap = sim.step(&[], dt).expect("step");
            drawer.snapshot(&snap);
        }
        assert_eq!(sim.angel_vog_state().active_caller(), Some(VogCaller::Angel));
        assert!(sim.angel_vog_state().desired_visible());
        assert!(
            (sim.angel_vog_state().opacity() - 0.5).abs() < 0.05,
            "expected ~0.5 opacity at 0.25 s, got {:?}",
            sim.angel_vog_state().opacity()
        );
        assert_eq!(drawer.angel_vog_state().active_caller(), Some(VogCaller::Angel));
        assert!(drawer.angel_vog_state().opacity() > 0.35);

        // After 15 more ticks (0.50 s total): full opacity 1.0 reached cleanly.
        for _ in 0..15 {
            let snap = sim.step(&[], dt).expect("step");
            drawer.snapshot(&snap);
        }
        assert!(
            (sim.angel_vog_state().opacity() - 1.0).abs() < 1e-4,
            "expected full opacity 1.0 at 0.50 s, got {:?}",
            sim.angel_vog_state().opacity()
        );
        assert!(sim.angel_vog_state().is_visible());

        // Verify Bl2HudDriver with screen-space VoG enabled keeps `p1.minimapEcho.echo` idle.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_p5_19_vog.swf",
                build_minimal_p5_19_hud_swf(),
            ))
            .expect("load synth HUD");
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_use_screen_space_vog_overlay(true);
        let mut hud_state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &hud_state, 1.0 / 24.0).expect("boot tick"));
        hud_state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("angel tick"));
        assert_eq!(
            player.get_variable(handle, "p1.minimapEcho.echo.playFrame").expect("echo frame"),
            AsValue::Undefined,
            "p1.minimapEcho.echo must stay idle at Frame 1 when Angel speaks via Part_VoG_Echo"
        );

        // Switching speaker to non-VoG (Claptrap) calls `end_call()` and fades smoothly over 0.5 s.
        sim.set_dialog_subtitle("Claptrap", "Synthetic non-VoG line.", 2.0);
        let snap_switch = sim.step(&[], dt).expect("switch step");
        drawer.snapshot(&snap_switch);
        assert!(!sim.angel_vog_state().desired_visible());
        assert!(sim.angel_vog_state().opacity() < 1.0);
        for _ in 0..32 {
            let snap = sim.step(&[], dt).expect("fade out step");
            drawer.snapshot(&snap);
        }
        assert!(!sim.angel_vog_state().is_visible());
        assert_eq!(sim.angel_vog_state().opacity(), 0.0);
        assert_eq!(sim.angel_vog_state().active_caller(), None);
        assert!(!drawer.angel_vog_state().is_visible());
    }

    #[test]
    fn p5_19_host_user_options_propagates_to_4bus_audio_input_and_fov() {
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let bridge = ActionBridge::default();
        let mut collector = InputCollector::new(true).with_action_bridge(bridge.clone());
        collector.set_look(true);
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_action_bridge(bridge.clone());
        let audio = PlayAudioBridge::new_headless(None, 48_000, "Sanctuary_P");
        let mut drawer = minimal_test_drawer()
            .with_audio(audio)
            .with_action_bridge(bridge.clone());

        // Apply custom options via Pause -> Options controller so `take_options_changed` drains live.
        let custom = HostUserOptions {
            fov_deg: 104.0,
            mouse_sensitivity: 2.0,
            invert_y: true,
            toggle_crouch: true,
            toggle_ads: true,
            master_volume: 0.50,
            sfx_volume: 0.40,
            music_volume: 0.25,
            voice_volume: 0.75,
            ..HostUserOptions::default()
        };
        sim.open_pause_options();
        sim.apply_user_options(custom);
        sim.close_pause_options();
        sim.pause_menu.open = false;

        // Also test direct interactive Options adjustment draining on `PlayWorld::step`.
        sim.pause_options_menu_mut().set_category(OptionsCategory::Video);
        assert!(sim.pause_options_menu_mut().select_row(OptionsRow::Fov));
        assert!(sim.pause_options_menu_mut().handle_key_input(PauseMenuKey::Right).is_some()); // 104.0 -> 106.0
        let snap = sim.step(&[], dt).expect("step after options change");
        drawer.snapshot(&snap);

        // 1. Live horizontal FOV propagated to PlayWorld, Snapshot, and PlayDrawer!
        assert!((sim.fov_deg() - 106.0).abs() < 1e-4);
        assert!((snap.effective_fov_deg.expect("live FOV") - 106.0).abs() < 1e-3);
        assert!((drawer.fov_deg() - 106.0).abs() < 1e-4);

        // 2. ActionBridge -> InputCollector received sensitivity, Invert Y, Toggle Crouch, Toggle ADS!
        let _ = collector.take();
        assert!((collector.mouse_sensitivity() - 2.0).abs() < 1e-5);
        assert!(collector.invert_y());
        assert!(collector.is_toggle_crouch_mode());
        assert!(collector.is_toggle_ads_mode());
        collector.mouse_motion(2.0, 1.0);
        let looked = collector.take();
        assert_eq!((looked.yaw, looked.pitch), (80, 40));

        // 3. PlayDrawer propagated all 4 audio buses (Master/SFX/Music/Dialogue) to PlayAudioBridge!
        let vols = drawer.audio.as_ref().expect("audio").bus_volumes();
        assert!((vols.master - 0.50).abs() < 1e-4, "master={:?}", vols.master);
        assert!((vols.sfx - 0.40).abs() < 1e-4, "sfx={:?}", vols.sfx);
        assert!((vols.music - 0.25).abs() < 1e-4, "music={:?}", vols.music);
        assert!((vols.dialogue - 0.75).abs() < 1e-4, "dialogue={:?}", vols.dialogue);
    }

    #[test]
    fn p5_19_crosshair_outer_hides_on_ads_and_sprint_and_restores_on_hipfire() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_p5_19_xhair.swf",
                build_minimal_p5_19_hud_swf(),
            ))
            .expect("load synth HUD");
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut hud_state = Bl2HudState::default();
        hud_state.weapon_out = true;
        hud_state.hud_booted = true;

        // 1. Hipfire -> `p1.crosshairs._visible = true`, `p1.crosshairs.outer._visible = true`.
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.tick(&mut player, &hud_state, 1.0 / 24.0).expect("hipfire tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").expect("crosshairs"),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer"),
            AsValue::Bool(true)
        );

        // 2. Full ADS -> `p1.crosshairs.outer._visible = false` while `p1.crosshairs._visible` stays true.
        let mut ui = WindowedUiLayer::new();
        ui.set_ads_crosshair_state(0.95, false, false);
        assert!(ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("ads tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").expect("crosshairs"),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer ads"),
            AsValue::Bool(false)
        );

        // 3. Sprint -> `p1.crosshairs.outer._visible = false`.
        ui.set_ads_crosshair_state(0.0, false, true);
        assert!(ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("sprint tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer sprint"),
            AsValue::Bool(false)
        );

        // 4. Return to hipfire -> `p1.crosshairs.outer._visible = true` restores cleanly!
        ui.set_ads_crosshair_state(0.0, false, false);
        assert!(!ui.is_outer_crosshair_suppressed());
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &hud_state, 1.0 / 24.0).expect("restore tick"));
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs.outer._visible").expect("outer hipfire"),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn p5_19_reflex_optics_loot_beam_dedup_vfx_ambient_clear_zone_menumap_and_vehicle_seat_swap() {
        use crate::ambient_vfx::AmbientVfxState;
        use crate::loadout::{LoadoutSlot, PlayLoadout};
        use crate::loot::{
            LOOT_BEAM_COLOR_LEGENDARY, LOOT_BEAM_COLOR_RARE, LootBeamVisual, LootPickup3dKind,
            LootPickup3dVisual,
        };
        use crate::vehicles::{VehicleChassisKind, VehicleTurretKind};

        // 1. Reflex sight (`Pistol_Scope_Dahl`) keeps `WeaponOpticKind::ReflexSight` (`bScoped = false`).
        let mut reflex_slot = LoadoutSlot::new(
            "Synth Reflex Pistol",
            "Dahl",
            WeaponFamily::Pistol,
            "Common",
            1,
            WeaponStats::new(18.0, 0.2, Some(1.0), Some(3000.0)),
            crate::loadout::GestaltParts::default(),
        );
        reflex_slot.gestalt_fragments.push("Pistol_Scope_Dahl".to_string());
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let sim_reflex = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            stats,
        )
        .with_loadout(PlayLoadout::new(vec![reflex_slot.clone()]));
        assert_eq!(sim_reflex.active_weapon_optic_kind(), WeaponOpticKind::ReflexSight);

        // 2. Loot beam deduplication strips 3D pickup beams drawn by LootBeamFxRenderer while keeping beacons.
        let pickup_beam = LootBeamVisual {
            position: [120.0, 0.0, 40.0],
            color_rgb: LOOT_BEAM_COLOR_LEGENDARY,
            height: 150.0,
            radius: 3.0,
            rarity_label: "Legendary".to_string(),
        };
        let objective_beacon = LootBeamVisual {
            position: [480.0, 120.0, 20.0],
            color_rgb: LOOT_BEAM_COLOR_RARE,
            height: 120.0,
            radius: 2.5,
            rarity_label: "Objective".to_string(),
        };
        let pickup_3d = LootPickup3dVisual {
            id: 7,
            position: [120.0, 0.0, 40.0],
            yaw_deg: 0.0,
            pitch_deg: 0.0,
            orientation: None,
            scale: 1.0,
            kind: LootPickup3dKind::Weapon {
                slot: Box::new(reflex_slot),
            },
            beam: Some(pickup_beam.clone()),
        };
        let unmatched = filter_unmatched_legacy_loot_beams(
            &[pickup_beam, objective_beacon.clone()],
            &[pickup_3d],
        );
        assert_eq!(unmatched.len(), 1);
        assert_eq!(unmatched[0].rarity_label, objective_beacon.rarity_label);

        // 3. PlayDrawer propagates live `ads_blend` into `ambient_vfx` for `CameraViewFilter` clear-zone
        //    and starts multi-stage Phaselock timeline on `PhaselockCast`.
        let mut drawer = minimal_test_drawer().with_ambient_vfx(AmbientVfxState::arctic_blizzard(1.0));
        let mut snap = Snapshot::default();
        snap.active_ads_blend = 0.90;
        snap.maya_vfx_events.push(MayaVfxEvent::PhaselockCast {
            center: [220.0, 0.0, 90.0],
            radius_uu: 48.0,
        });
        drawer.snapshot(&snap);
        assert!(
            (drawer.ambient_vfx().expect("ambient").ads_blend() - 0.90).abs() < 1e-5,
            "ambient_vfx must receive live ads_blend for CameraViewFilter clear-zone"
        );
        assert!(
            drawer.vfx_state.phaselock_timeline_eval().is_some(),
            "PhaselockCast must start multi-stage Phaselock VFX timeline"
        );

        // 4. Vehicle `C` key seat-swap (`Driver -> Gunner`) & collision-safe exit in PlayWorld.
        let dt = Duration::from_secs_f64(f64::from(DEFAULT_STEP_SECONDS));
        let mut vehicles = VehicleWorldManager::for_map("Ice_P", true);
        let idx = vehicles
            .deploy_vehicle(0, VehicleChassisKind::LightRunner, VehicleTurretKind::MachineGun, 0, 8)
            .expect("deploy runner");
        let veh_pos = vehicles.vehicles[idx].position;
        assert!(matches!(
            vehicles.toggle_enter_exit(veh_pos),
            Some(VehicleSeatTransition::Entered(_))
        ));
        let mut sim_veh = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_vehicles(vehicles);
        assert_eq!(
            sim_veh.vehicles().active_vehicle().and_then(|v| v.active_seat()),
            Some(VehicleSeatRole::Driver)
        );
        let _ = sim_veh
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_compare: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("seat swap step");
        assert_eq!(
            sim_veh.vehicles().active_vehicle().and_then(|v| v.active_seat()),
            Some(VehicleSeatRole::Gunner),
            "C key (`ui_compare`) while driving must swap seats cleanly"
        );

        // 5. 4-slot Menumap stage uses MenumapCameraRig::from_stage (`+11.25 deg` / 2048 RU pitch, 90 deg FOV).
        let stage = MenuStageLayout {
            camera: MenuCameraPose {
                name: "CameraActor_2".to_string(),
                location: [100.0, 0.0, 90.0],
                rotation: Rotator::new(0, 0, 0),
                fov_deg: 52.0,
            },
            primary_stand_in: MenuStandInSlot {
                name: "PlayerStandIn_2".to_string(),
                is_primary: true,
                location: [220.0, 0.0, 86.0],
                rotation: Rotator::new(0, 32768, 0),
            },
            stand_ins: (0..4)
                .map(|i| MenuStandInSlot {
                    name: format!("PlayerStandIn_{i}"),
                    is_primary: i == 2,
                    location: [220.0 + (i as f64) * 40.0, 0.0, 86.0],
                    rotation: Rotator::new(0, 32768, 0),
                })
                .collect(),
        };
        let mut sim_menu = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 44.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_menu_stage(Some(stage))
        .with_front_end_open(true, false, 0, None);
        let snap_menu = sim_menu.step(&[], dt).expect("menumap step");
        let view_menu = snap_menu.view.expect("menumap view");
        assert!(
            (view_menu.rotation.pitch - 2048).abs() <= 40,
            "MenumapCameraRig must apply confirmed +11.25 deg (2048 RU) pitch, got {:?}",
            view_menu.rotation.pitch
        );
        assert!(
            (snap_menu.effective_fov_deg.expect("menumap fov") - 90.0).abs() < 1e-2,
            "MenumapCameraRig must apply confirmed 90.0 deg horizontal FOV, got {:?}",
            snap_menu.effective_fov_deg
        );
    }

    #[test]
    fn mission_turn_in_modal_two_page_flow_and_no_floating_kill_xp_on_plot_turnin() {
        use crate::early_campaign::{
            CookedChapter1Anchors, FLAG_EYE_RIP_COMPLETED, FLAG_GOT_FIRST_GUN,
            INTERACTABLE_PISTOL_CABINET,
        };
        use crate::missions_movie::MissionTurnInPhase;

        let cab_pos = [120.0, 0.0, 0.0];
        let anchors = CookedChapter1Anchors {
            pistol_cabinet: Some(cab_pos),
            ..CookedChapter1Anchors::default()
        };
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_cooked_chapter1_anchors(anchors)
        .with_campaign_start_profile(&crate::loadout::CampaignStartProfile::for_map("Glacial_P"))
        .with_mission_turn_in_modal(true);

        // Seed save state with Eye-Rip completed so Ep1_WeaponLocker is unlocked while still unarmed.
        let mut save = sim.export_host_save(0, "Glacial_P");
        save.campaign.mark_story_flag(FLAG_EYE_RIP_COMPLETED);
        sim.import_host_save(&save);

        let dt = Duration::from_millis(20);
        let _ = sim.step(&[], dt).expect("init step");
        sim.early_campaign
            .as_mut()
            .expect("early_campaign")
            .skip_opening_cinematic();
        let _ = sim.step(&[], dt).expect("post-skip step");
        assert!(sim.is_unarmed(), "fresh Glacial_P must start unarmed");
        assert!(
            sim.early_campaign()
                .unwrap()
                .interactables()
                .get_by_id(INTERACTABLE_PISTOL_CABINET)
                .is_some()
        );
        assert!(
            sim.early_campaign().unwrap().is_pistol_cabinet_unlocked(),
            "Ep1_WeaponLocker must be unlocked after FLAG_EYE_RIP_COMPLETED"
        );

        let handle = sim.mission_turn_in_handle();
        let xp_before = sim.player_experience;

        // 1. Press [E] near cabinet to open doors (Step 1), then [E] again to pick up Basic
        //    Repeater -> opens Page 1 (`ReviewTurnIn`) WITHOUT committing yet.
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("interact open cabinet doors step 1");
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("interact open turnin");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::ReviewTurnIn);
        assert!(sim.is_unarmed(), "weapon must not be granted until Page 2 Accept");

        // 2. Press [Escape] on Page 1 -> cancels cleanly with zero state committed.
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_cancel: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("cancel page 1");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::Closed);
        assert!(sim.is_unarmed());

        // 3. Re-open with [E] -> press [Enter] -> advances to Page 2 (`RewardsConfirm`).
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    interact: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("re-open turnin");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::ReviewTurnIn);

        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_confirm: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("advance to rewards");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::RewardsConfirm);

        // 4. Press [Escape] on Page 2 (`RewardsConfirm`) -> strictly no-op!
        let _ = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_cancel: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("escape noop on rewards");
        assert_eq!(
            handle.borrow().phase(),
            MissionTurnInPhase::RewardsConfirm,
            "Escape must be strictly ignored on RewardsConfirm"
        );

        // 5. Press [Enter] on Page 2 -> closes modal, equips reward weapon, triggers `"weapon"`
        //    HUD bootup, grants plot XP WITHOUT spawning a floating `p1.xp` kill popup!
        let snap_after = sim
            .step(
                &[HostCommand::PlayActions(PlayActions {
                    ui_confirm: true,
                    ..PlayActions::default()
                })],
                dt,
            )
            .expect("accept rewards");
        assert_eq!(handle.borrow().phase(), MissionTurnInPhase::Closed);
        assert!(!sim.is_unarmed(), "starter pistol must be equipped on Accept");
        assert!(
            sim.early_campaign()
                .unwrap()
                .save_state()
                .has_story_flag(FLAG_GOT_FIRST_GUN),
            "FLAG_GOT_FIRST_GUN must be set after turn-in accept"
        );
        assert!(
            snap_after.hud_bootup.is_some_and(|b| {
                b.active && b.module == crate::hud_movie::HudBootupModule::Weapon
            }),
            "My First Gun turn-in must trigger `weapon` HUD bootup"
        );
        assert!(
            sim.player_experience > xp_before || sim.player_level > 1,
            "plot mission turn-in must award XP"
        );
        assert!(
            snap_after.xp_popups.is_empty(),
            "plot mission turn-in must NOT spawn a floating p1.xp kill popup"
        );
    }

    #[test]
    fn w7_6_live_tune_params_to_all_override_structs_and_clear_to_defaults() {
        use crate::angel_vog::AngelVogLiveOverrides;
        use crate::hud_movie::{HudBootupHudState, HudBootupModule};
        use crate::live_tune::LiveTuneParams;
        use crate::postprocess::PostProcessLiveOverrides;
        use crate::render::LiveRenderOverrides;

        // 1. Default LiveTuneParams maps cleanly to empty/default overrides (no active overrides).
        let empty = LiveTuneParams::default();
        assert_eq!(live_render_overrides_from_params(&empty), LiveRenderOverrides::default());
        let empty_pp = post_process_live_overrides_from_params(&empty);
        assert_eq!(empty_pp, PostProcessLiveOverrides::default());
        assert!(empty_pp.is_empty());
        assert_eq!(angel_vog_live_overrides_from_params(&empty), AngelVogLiveOverrides::default());

        // 2. Populated LiveTuneParams maps every W7-1 / W7-2 / W7-4 field accurately.
        let full = LiveTuneParams {
            sun_elevation_deg: Some(45.0),
            sun_azimuth_deg: Some(90.0),
            sun_intensity_scale: Some(1.4),
            sun_color_rgb: Some([1.0, 0.9, 0.8]),
            shadow_strength: Some(0.65),
            shadow_bias: Some(0.002),
            time_of_day: Some(0.36),

            sky_tint_rgb: Some([0.7, 0.85, 1.0]),
            aurora_intensity: Some(1.6),
            star_visibility: Some(1.2),
            cloud_brightness: Some(0.95),
            fog_density_scale: Some(0.8),
            fog_color_rgb: Some([0.3, 0.4, 0.5]),

            ink_strength: Some(0.85),
            ink_depth_threshold_scale: Some(1.25),
            ink_normal_threshold_scale: Some(1.1),
            ink_far_fade_start_uu: Some(2200.0),
            ink_far_fade_end_uu: Some(7500.0),
            exposure_scale: Some(1.15),
            bloom_intensity: Some(0.55),
            bloom_threshold: Some(0.9),
            ssao_strength: Some(0.4),
            contrast: Some(1.1),
            saturation: Some(1.05),

            angel_brightness: Some(1.35),
            angel_dot_grid_cols: Some(96.0),
            angel_square_cell_fill: Some(0.72),
            angel_core_white_boost: Some(0.5),
            viewmodel_hfov_deg: Some(52.0),
            viewmodel_offset_xyz: Some([18.0, 3.0, 1.5]),

            teleport_camera: None,
            capture_now: false,
            capture_path: None,
            scene_wgsl_path: None,
            postprocess_wgsl_path: None,
        };

        let render_ov = live_render_overrides_from_params(&full);
        let sun_dir = render_ov.sun_direction.expect("sun_direction from elev+azim");
        let len = sqrt_f64(
            f64::from(sun_dir[0]) * f64::from(sun_dir[0])
                + f64::from(sun_dir[1]) * f64::from(sun_dir[1])
                + f64::from(sun_dir[2]) * f64::from(sun_dir[2]),
        );
        assert!((len - 1.0).abs() < 1e-4, "sun_direction must be unit length, got {len}");
        assert!(sun_dir[0].abs() < 1e-4, "azim=90 deg -> x ~ 0, got {}", sun_dir[0]);
        assert!((sun_dir[1] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert!((sun_dir[2] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
        assert_eq!(render_ov.sun_intensity_scale, Some(1.4));
        assert_eq!(render_ov.sun_color_rgb, Some([1.0, 0.9, 0.8]));
        assert_eq!(render_ov.shadow_strength, Some(0.65));
        assert_eq!(render_ov.shadow_bias, Some(0.002));
        assert_eq!(render_ov.fog_density_scale, Some(0.8));
        assert_eq!(render_ov.fog_color_rgb, Some([0.3, 0.4, 0.5]));
        assert_eq!(render_ov.sky_tint_rgb, Some([0.7, 0.85, 1.0]));
        assert_eq!(render_ov.aurora_intensity, Some(1.6));
        assert_eq!(render_ov.star_visibility, Some(1.2));
        assert_eq!(render_ov.cloud_brightness, Some(0.95));

        let pp_ov = post_process_live_overrides_from_params(&full);
        assert!(!pp_ov.is_empty());
        assert_eq!(pp_ov.exposure_scale, Some(1.15));
        assert_eq!(pp_ov.bloom_intensity, Some(0.55));
        assert_eq!(pp_ov.bloom_threshold, Some(0.9));
        assert_eq!(pp_ov.ssao_strength, Some(0.4));
        assert_eq!(pp_ov.contrast, Some(1.1));
        assert_eq!(pp_ov.saturation, Some(1.05));
        let ink_ov = pp_ov.ink_overrides.expect("nested InkLiveOverrides");
        assert_eq!(ink_ov.ink_strength, Some(0.85));
        assert_eq!(ink_ov.depth_threshold_scale, Some(1.25));
        assert_eq!(ink_ov.normal_threshold_scale, Some(1.1));
        assert_eq!(ink_ov.far_fade_start_uu, Some(2200.0));
        assert_eq!(ink_ov.far_fade_end_uu, Some(7500.0));

        let angel_ov = angel_vog_live_overrides_from_params(&full);
        assert_eq!(angel_ov.brightness, Some(1.35));
        assert_eq!(angel_ov.dot_grid_cols, Some(96.0));
        assert_eq!(angel_ov.square_cell_fill, Some(0.72));
        assert_eq!(angel_ov.core_white_boost, Some(0.5));
        assert_eq!(angel_ov.alpha_scale, None);

        // 3. Clearing fields back to None restores exact defaults cleanly.
        assert_eq!(
            live_render_overrides_from_params(&LiveTuneParams::default()),
            LiveRenderOverrides::default()
        );
        assert_eq!(
            post_process_live_overrides_from_params(&LiveTuneParams::default()),
            PostProcessLiveOverrides::default()
        );
        assert_eq!(
            angel_vog_live_overrides_from_params(&LiveTuneParams::default()),
            AngelVogLiveOverrides::default()
        );

        // 4. Companion camera telemetry path naming.
        assert_eq!(
            companion_camera_telemetry_path(Path::new("local/live_tune_snapshot.png")),
            PathBuf::from("local/live_tune_camera.json")
        );
        assert_eq!(
            companion_camera_telemetry_path(Path::new("local/scratch/shot_a.png")),
            PathBuf::from("local/scratch/shot_a_camera.json")
        );

        // 5. W7-4 pre-ECHO mission tracker gating helper.
        assert!(!mission_tracker_unlocked_for_hud(false, None));
        assert!(!mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Health,
                sequence_id: 1,
            })
        ));
        assert!(!mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Objective,
                sequence_id: 2,
            })
        ));
        assert!(mission_tracker_unlocked_for_hud(
            true,
            Some(HudBootupHudState {
                active: true,
                module: HudBootupModule::Weapon,
                sequence_id: 3,
            })
        ));
        assert!(mission_tracker_unlocked_for_hud(true, None));
    }

    #[test]
    fn w7_6_camera_pose_application_and_one_shot_live_tune_teleport_edge_behavior() {
        use crate::live_tune::LiveTuneSession;

        let bridge = ActionBridge::default();
        let initial_pose = [120.0_f32, -45.0, 148.0, -15.0, 90.0, 5.0];
        let mut sim = PlayWorld::new(
            open_floor_world(),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_action_bridge(bridge.clone())
        .with_camera_pose_deg(initial_pose);

        // Eye Z = 148.0 -> cylinder center Z = 148.0 - 70.0 = 78.0 (standing on open_floor_world).
        let snap0 = sim.step(&[], Duration::ZERO).expect("initial pose snapshot");
        let view0 = snap0.view.expect("initial pose view");
        assert!((view0.eye[0] - 120.0).abs() < 1e-3);
        assert!((view0.eye[1] - (-45.0)).abs() < 1e-3);
        assert!((view0.eye[2] - 148.0).abs() < 1e-3);
        let expected_rot = rotator_from_deg(-15.0, 90.0, 5.0);
        assert_eq!(view0.rotation.pitch, expected_rot.pitch);
        assert_eq!(view0.rotation.yaw, expected_rot.yaw);
        assert_eq!(view0.rotation.roll, expected_rot.roll);

        // Non-finite camera pose is safely rejected without corrupting state.
        assert!(!sim.apply_camera_pose_deg([f32::NAN, 0.0, 148.0, 0.0, 0.0, 0.0]));
        let snap_still = sim.step(&[], Duration::ZERO).expect("unchanged after NaN");
        assert!((snap_still.view.expect("unchanged view").eye[0] - 120.0).abs() < 1e-3);

        // Edge-triggered one-shot teleport via LiveTuneSession + ActionBridge:
        let tmp_dir = std::env::temp_dir().join(format!(
            "ow-host-w7-6-teleport-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp_dir);
        std::fs::create_dir_all(&tmp_dir).expect("create tmp dir");
        let tune_path = tmp_dir.join("live_tune.json");
        let mut session =
            LiveTuneSession::open(tune_path.clone()).with_poll_interval(Duration::ZERO);
        let _ = session.poll_now();

        // Revision 1: set teleport_camera -> fires once!
        std::fs::write(
            &tune_path,
            r#"{ "teleport_camera": [300.0, 200.0, 148.0, -5.0, 0.0, 0.0] }"#,
        )
        .expect("write teleport json");
        let upd1 = session.poll_now().expect("rev 1 update");
        let tp1 = upd1.teleport_triggered.expect("first teleport must trigger");
        push_live_tune_camera_teleport(&bridge, tp1);

        let snap_tp = sim
            .step(&[HostCommand::Play(PlayInput::default())], Duration::from_millis(16))
            .expect("step after teleport");
        let view_tp = snap_tp.view.expect("post-teleport view");
        assert!((view_tp.eye[0] - 300.0).abs() < 1e-2);
        assert!((view_tp.eye[1] - 200.0).abs() < 1e-2);

        // Walk forward + turn right across several frames; teleport must NOT re-trigger!
        let walk_input = PlayInput {
            forward: true,
            yaw: 1200,
            ..PlayInput::default()
        };
        for _ in 0..10 {
            let _ = sim
                .step(&[HostCommand::Play(walk_input)], Duration::from_millis(16))
                .expect("walk step");
        }
        let snap_walked = sim
            .step(&[HostCommand::Play(PlayInput::default())], Duration::from_millis(16))
            .expect("post-walk snapshot");
        let view_walked = snap_walked.view.expect("post-walk view");
        assert!(
            view_walked.eye[0] > 320.0,
            "player must walk freely after one-shot teleport, got eye x={}",
            view_walked.eye[0]
        );
        assert_ne!(
            view_walked.rotation.yaw, 0,
            "player must look freely after one-shot teleport"
        );

        // Revision 2: change an unrelated knob while keeping teleport_camera identical ->
        // teleport_triggered stays None and walked pose is preserved!
        std::fs::write(
            &tune_path,
            r#"{ "teleport_camera": [300.0, 200.0, 148.0, -5.0, 0.0, 0.0], "exposure_scale": 1.2 }"#,
        )
        .expect("write unrelated knob json");
        let upd2 = session.poll_now().expect("rev 2 update");
        assert_eq!(
            upd2.teleport_triggered, None,
            "unchanged teleport_camera must NOT re-trigger on unrelated JSON edits"
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn wave4_respawn_cost_notice_body_matches_floored_fee_exactly() {
        let floor = super::projectile_play_tests::cuboid(
            [-2000.0, -2000.0, -50.0],
            [2000.0, 2000.0, 0.0],
            1,
        );
        let world = CollisionWorld::new(vec![floor]);
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let parsed = super::script::parse_play_script("force_respawn_notice 0.1").expect("parse script");
        let mut sim = PlayWorld::new(world, mover, Some(parsed.segments), stats);
        sim.script_actions = parsed.actions;
        sim.player_money = 1250;
        sim.host_down.set_respawn_cash_before_fee(1250);

        for _ in 0..4 {
            let _ = sim
                .step(&[], super::projectile_play_tests::FRAME_60)
                .expect("step force_respawn_notice");
        }

        let notice = sim
            .last_respawn_cost_notice
            .as_ref()
            .expect("respawn cost notice emitted");
        assert_eq!(notice.fee, 87, "7% floored fee on $1250 must be $87");
        assert_eq!(notice.remaining_cash, 1163);
        assert!(
            notice.body.contains("$87"),
            "Reconstruction dialog body must display the exact charged $87 fee, got: {:?}",
            notice.body
        );
        assert!(
            !notice.body.contains("$88"),
            "Reconstruction dialog body must not show stale half-up $88 fee, got: {:?}",
            notice.body
        );
    }

    #[test]
    fn wave4_early_campaign_enemy_hud_bar_blocks_wallhack_through_solid_rock() {
        let floor = super::projectile_play_tests::cuboid(
            [-2000.0, -2000.0, -50.0],
            [2000.0, 2000.0, 0.0],
            1,
        );
        let mountain_wall = super::projectile_play_tests::cuboid(
            [300.0, -400.0, 0.0],
            [420.0, 400.0, 500.0],
            2,
        );
        let view = ViewPose {
            eye: [0.0, 0.0, 148.0],
            rotation: Rotator::new(0, 0, 0),
            fly: false,
        };
        let bandit = crate::early_campaign::EarlyCampaignActorPose {
            id: "shelf_bandit_1".to_string(),
            display_name: "Bandit Bruiser".to_string(),
            archetype: ow_assets::story_cast::StoryActorArchetype::BanditPsycho,
            feet_pos_uu: [800.0, 0.0, 0.0],
            yaw_rad: std::f32::consts::PI,
            anim_role: ow_assets::story_cast::StoryAnimRole::Idle,
            anim_time_sec: 0.0,
            hostile: true,
            is_boss: false,
            suppress_boss_bar: false,
            alive: true,
            level: 4,
            health: 120.0,
            max_health: 120.0,
            shield: 0.0,
            max_shield: 0.0,
            mission_giver_marker: None,
            matinee_driven: false,
        };

        // 1. Solid mountain wall between eye and bandit blocks the target HUD bar.
        let mut sim_occluded = PlayWorld::new(
            CollisionWorld::new(vec![floor.clone(), mountain_wall]),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        sim_occluded.last_early_campaign_actors = vec![bandit.clone()];
        let (target_occ, _) = sim_occluded.select_early_campaign_enemy_hud_bars(view);
        assert!(
            target_occ.is_none(),
            "occluded early_campaign enemy behind solid wall must not leak target HUD nameplate"
        );

        // 2. Without the wall, aiming directly at the bandit displays its target HUD bar.
        let mut sim_clear = PlayWorld::new(
            CollisionWorld::new(vec![floor]),
            Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0)),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        sim_clear.last_early_campaign_actors = vec![bandit];
        let (target_clear, _) = sim_clear.select_early_campaign_enemy_hud_bars(view);
        let hud = target_clear.expect("clear-LOS early_campaign enemy must show target HUD bar");
        assert_eq!(hud.display_name, "Bandit Bruiser");
        assert_eq!(hud.level, 4);
    }

    #[test]
    fn wave4_sanctuary_golden_chest_prompt_grammar_and_facing_cone() {
        let floor = super::projectile_play_tests::cuboid(
            [-2000.0, -2000.0, -50.0],
            [2000.0, 2000.0, 0.0],
            1,
        );
        let world = CollisionWorld::new(vec![floor]);
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 32768, 0));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(world, mover, None, stats).with_map_name("Sanctuary_P");
        sim.ensure_sanctuary_living_world_initialized();

        // Place Golden Chest 160 uu in front of +X while player initially faces -X (yaw = 32768).
        sim.with_wave14_state_mut(|entry| {
            entry.golden_chest_pos = [160.0, 0.0, 64.0];
            entry.moxxi_tip_jar_pos = [9000.0, 0.0, 64.0];
            entry.slot_machine_pos = [9200.0, 0.0, 64.0];
            entry.golden_keys = 1;
        });
        assert_eq!(
            sim.sanctuary_living_world_interact_prompt(),
            None,
            "facing away from the Golden Chest at 160 uu must not pop up its [E] prompt"
        );

        // Turn to face +X (yaw = 0) with 1 key -> singular "1 KEY".
        sim.mover.view = Rotator::new(0, 0, 0);
        assert_eq!(
            sim.sanctuary_living_world_interact_prompt().as_deref(),
            Some("[E] OPEN GOLDEN CHEST (1 KEY)")
        );

        // With 2 keys -> plural "2 KEYS".
        sim.with_wave14_state_mut(|entry| {
            entry.golden_keys = 2;
        });
        assert_eq!(
            sim.sanctuary_living_world_interact_prompt().as_deref(),
            Some("[E] OPEN GOLDEN CHEST (2 KEYS)")
        );
    }

    #[test]
    fn wave5_sanctuary_hub_mission_log_populates_available_fire_mission_when_not_started() {
        let floor = super::projectile_play_tests::cuboid(
            [-2000.0, -2000.0, -50.0],
            [2000.0, 2000.0, 0.0],
            1,
        );
        let world = CollisionWorld::new(vec![floor]);
        let mover = Mover::spawn(MovementParams::maya(), [0.0, 0.0, 78.0], Rotator::new(0, 0, 0));
        let stats = Rc::new(RefCell::new(PlayStats::default()));
        let mut sim = PlayWorld::new(world, mover, None, stats)
            .with_map_name("Sanctuary_P")
            .with_sanctuary_mission(
                crate::sanctuary_slice::SanctuaryFireMissionState::from_definition(None),
            );
        sim.early_campaign = Some(crate::early_campaign::EarlyCampaignController::for_map(
            "Sanctuary_P",
            [0.0, 0.0, 0.0],
            ow_save::campaign::CampaignSaveState::default(),
            crate::play::LevelTravelPortalSet::default(),
        ));

        let snap = sim
            .step(&[], super::projectile_play_tests::FRAME_60)
            .expect("step Sanctuary_P");
        let log = snap
            .mission_log_view
            .as_ref()
            .expect("Sanctuary_P hub must emit a populated MissionLogTabView instead of No Current Missions");
        assert!(
            !log.tracked_missions.is_empty(),
            "Sanctuary_P hub Mission Log must list the available Sanctuary mission"
        );
        assert!(
            log.objectives.iter().any(|o| o.label.contains("Marcus")),
            "available Sanctuary mission must guide player to Talk to Marcus, got {:?}",
            log.objectives
        );
    }
}
