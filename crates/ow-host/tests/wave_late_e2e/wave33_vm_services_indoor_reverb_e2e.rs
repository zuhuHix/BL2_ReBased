//! Wave 33 pure-CPU end-to-end tests:
//! 1. Live wiring of all 5 `#1485` opt-in `ParityMode::Off` VM/world services
//!    (`UnboundDelegateNoOp`, `DeferredReattachQueue`, `CollisionFilterUpdateQueue`,
//!    `CollisionSizeTouchStub`, `RenderHookNoOpState`) into `play/world_sync.rs`
//!    (total 41 opt-in `Off` services live; 100% `ParityMode::Reference` clean-slate preservation)
//!    plus bounded per-tick drain/telemetry counters in `GameplayStepReply::off_service_telemetry`.
//! 2. First-Hour indoor acoustic reverb & room occlusion zone presets (`OutdoorBlizzard`,
//!    `IndoorCaveMetal`, `IndoorShackShip`, `IndoorSanctuaryInterior`) and `dt`-clamped
//!    `apply_acoustic_zone_transition` smooth crossfades + bounded DSP output under extreme
//!    impulses and `dt` spikes (`audio.rs`).
//!
//! Synthetic fixtures only (`AGENTS.md` rule 9). Zero GPU (`wgpu`) dependency.
//! All `ParityMode::Off` fallback rules and host acoustic/reverb tunings exercised here are
//! **UNVERIFIED** in the running game.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::rc::Rc;
use std::sync::Arc;

use ow_attr::AttributeSystem;
use ow_balance::types::{
    AwesomeLevel, BalanceSnapshot, ExpLevel, GameStage, LevelCapUpgrades, OpLevel, PlayerCount,
    Playthrough,
};
use ow_core::{NotYet, ParityMode};
use ow_defs::DefStore;
use ow_host::audio::{
    AudioEngine, AudioMixer, AudioReverbPreset, DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC,
    DEFAULT_HEADLESS_SAMPLE_RATE, FirstHourAcousticZone, IndoorAcousticParams,
    IndoorReverbProcessor, MAX_ACOUSTIC_TRANSITION_DT_SEC, PcmClip,
    apply_acoustic_zone_transition,
};
use ow_host::movement::collide::CollisionWorld;
use ow_host::nav::NavMap;
use ow_host::play::world_sync::{
    DEFAULT_COLLISION_FILTER_RECORDS, DEFAULT_COLLISION_SIZE_TOUCH_RECORDS,
    DEFAULT_DEFERRED_REATTACH_RECORDS, DEFAULT_UNBOUND_DELEGATE_RECORDS, GameplayStep,
    GameplayStepRequest, GameplayWorld, GameplayWorldLink, OffServiceDrainTelemetry,
    drain_off_service_telemetry, install_first_hour_off_mode_services,
};
use ow_host::weapon::Gun;
use ow_host::world::LoadSummary;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ClassId;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_vm::api::{StubPolicy, Vm};
use ow_world::world::{BalanceState, World};

fn synthetic_vm(parity: ParityMode) -> Vm {
    Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        parity,
    )
    .with_stub_policy(StubPolicy::refuse_all())
}

fn synthetic_balance() -> BalanceSnapshot {
    BalanceSnapshot::new(
        Playthrough::NORMAL,
        OpLevel::NONE,
        PlayerCount::SINGLE,
        ExpLevel::new(1),
        GameStage(1),
        AwesomeLevel::new(0),
        LevelCapUpgrades::NONE,
    )
    .expect("valid synthetic balance snapshot")
}

fn def_class(
    vm: &mut Vm,
    path: &str,
    base: Option<ClassId>,
    props: &[(&str, PropKind)],
) -> ClassId {
    let decls: Vec<PropertyDecl> = props
        .iter()
        .map(|(name, kind)| PropertyDecl::new(vm.space.names.intern(name), kind.clone()))
        .collect();
    vm.space
        .classes
        .define(path, base, decls)
        .expect("define synthetic class")
}

fn synthetic_world(parity: ParityMode) -> World {
    let mut vm = synthetic_vm(parity);
    let obj_cls = def_class(&mut vm, "Core.Object", None, &[]);
    let _actor_cls = def_class(&mut vm, "Engine.Actor", Some(obj_cls), &[]);
    World::new(vm, BalanceState::new(synthetic_balance()), &[])
        .expect("synthetic world builds")
}

fn synthetic_gun() -> Gun {
    Gun::new(Err(NotYet::not_read(
        "synthetic wave33 test gun",
        "wave33_vm_services_indoor_reverb_e2e.rs",
    )))
}

fn step_req(step: u64) -> GameplayStepRequest {
    let mut req = GameplayStepRequest::default();
    req.step = step;
    req.dt = 0.0;
    req
}

#[test]
fn all_41_off_services_install_cleanly_and_reference_stays_clean_slate() {
    // 1. ParityMode::Reference must stay 100% clean-slate: zero installs, zero log writes, zero telemetry.
    let mut ref_vm = synthetic_vm(ParityMode::Reference);
    let ref_report = install_first_hour_off_mode_services(&mut ref_vm, 3);
    assert_eq!(ref_report.installed_count, 0);
    assert_eq!(ref_report.already_installed_count, 0);
    assert_eq!(ref_report.total_services, 0);
    assert!(ref_report.installed.is_empty());
    assert!(ref_report.errors.is_empty());
    assert!(ref_vm.log.is_empty());
    assert!(ref_vm.service::<ow_vm::interp::UnboundDelegateNoOp>().is_none());
    assert!(
        ref_vm
            .service::<ow_world::world::component_setters::DeferredReattachQueue>()
            .is_none()
    );
    assert!(
        ref_vm
            .service::<ow_world::world::collision_setters::CollisionFilterUpdateQueue>()
            .is_none()
    );
    assert!(
        ref_vm
            .service::<ow_world::world::proxy_natives::CollisionSizeTouchStub>()
            .is_none()
    );
    assert!(
        ref_vm
            .service::<ow_world::world::render_hooks::RenderHookNoOpState>()
            .is_none()
    );
    assert_eq!(
        drain_off_service_telemetry(&ref_vm),
        OffServiceDrainTelemetry::default()
    );

    // 2. ParityMode::Off installs all 41 opt-in services cleanly with zero errors.
    let mut off_vm = synthetic_vm(ParityMode::Off);
    let first = install_first_hour_off_mode_services(&mut off_vm, 2);
    assert!(first.errors.is_empty(), "unexpected errors: {:?}", first.errors);
    assert_eq!(first.total_services, 41, "expected exactly 41 opt-in Off services");
    assert_eq!(first.installed_count, 41);
    assert_eq!(first.already_installed_count, 0);

    // Verify all 5 new #1485 services are present with expected bounded capacities.
    assert_eq!(
        off_vm
            .service::<ow_vm::interp::UnboundDelegateNoOp>()
            .expect("UnboundDelegateNoOp installed")
            .borrow()
            .max_records(),
        DEFAULT_UNBOUND_DELEGATE_RECORDS
    );
    assert_eq!(
        off_vm
            .service::<ow_world::world::component_setters::DeferredReattachQueue>()
            .expect("DeferredReattachQueue installed")
            .borrow()
            .max_records(),
        DEFAULT_DEFERRED_REATTACH_RECORDS
    );
    assert_eq!(
        off_vm
            .service::<ow_world::world::collision_setters::CollisionFilterUpdateQueue>()
            .expect("CollisionFilterUpdateQueue installed")
            .borrow()
            .max_records(),
        DEFAULT_COLLISION_FILTER_RECORDS
    );
    assert_eq!(
        off_vm
            .service::<ow_world::world::proxy_natives::CollisionSizeTouchStub>()
            .expect("CollisionSizeTouchStub installed")
            .borrow()
            .max_records(),
        DEFAULT_COLLISION_SIZE_TOUCH_RECORDS
    );
    assert!(
        off_vm
            .service::<ow_world::world::render_hooks::RenderHookNoOpState>()
            .is_some()
    );

    // 3. Repeat installation is 100% idempotent.
    let second = install_first_hour_off_mode_services(&mut off_vm, 99);
    assert!(second.errors.is_empty());
    assert_eq!(second.total_services, 41);
    assert_eq!(second.installed_count, 0);
    assert_eq!(second.already_installed_count, 41);

    // 4. GameplayWorld::new refuses ParityMode::Reference cleanly.
    let ref_world = synthetic_world(ParityMode::Reference);
    let ref_gw = GameplayWorld::new(
        ref_world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        synthetic_gun(),
        true,
    );
    assert!(ref_gw.is_err(), "GameplayWorld::new must refuse ParityMode::Reference");
}

#[test]
fn gameplay_world_drains_bounded_off_service_telemetry_per_tick() {
    let world = synthetic_world(ParityMode::Off);
    let mut gw = GameplayWorld::new(
        world,
        CollisionWorld::new(Vec::new()),
        NavMap::new(Vec::new()),
        synthetic_gun(),
        true,
    )
    .expect("Off GameplayWorld builds");

    // Seed bounded records into the #1485 world queues, overflowing DeferredReattachQueue by 3 to test drops.
    let actor_cls = gw
        .world()
        .vm
        .space
        .classes
        .by_path("Engine.Actor")
        .expect("Engine.Actor defined");
    let dummy_obj = gw
        .world_mut()
        .vm
        .space
        .alloc(actor_cls, "SyntheticActor_0", None, Origin::Runtime)
        .expect("alloc synthetic actor");
    {
        let reattach = gw
            .world()
            .vm
            .service::<ow_world::world::component_setters::DeferredReattachQueue>()
            .expect("DeferredReattachQueue present");
        let mut q = reattach.borrow_mut();
        for _ in 0..(DEFAULT_DEFERRED_REATTACH_RECORDS + 3) {
            q.record(
                dummy_obj,
                None,
                ow_world::world::component_setters::DeferredReattachReason::UnownedComponent,
                "Actor.SetOwner",
            );
        }
    }
    {
        let filter = gw
            .world()
            .vm
            .service::<ow_world::world::collision_setters::CollisionFilterUpdateQueue>()
            .expect("CollisionFilterUpdateQueue present");
        let mut q = filter.borrow_mut();
        q.record(
            dummy_obj,
            None,
            ow_world::world::collision_setters::CollisionFilterUpdateKind::RbChannel(2),
        );
        q.record(
            dummy_obj,
            None,
            ow_world::world::collision_setters::CollisionFilterUpdateKind::BlockRigidBody(true),
        );
    }
    {
        let touch = gw
            .world()
            .vm
            .service::<ow_world::world::proxy_natives::CollisionSizeTouchStub>()
            .expect("CollisionSizeTouchStub present");
        let mut q = touch.borrow_mut();
        q.record(dummy_obj, 42.0, 82.0);
    }

    // Tick 1 drains all queued records and surfaces bounded counts + drop counters.
    let r1 = gw.step_gameplay(&step_req(1));
    assert_eq!(
        r1.off_service_telemetry.deferred_reattach_drained,
        DEFAULT_DEFERRED_REATTACH_RECORDS as u64
    );
    assert_eq!(r1.off_service_telemetry.deferred_reattach_dropped, 3);
    assert_eq!(r1.off_service_telemetry.collision_filter_drained, 2);
    assert_eq!(r1.off_service_telemetry.collision_filter_dropped, 0);
    assert_eq!(r1.off_service_telemetry.collision_size_touch_drained, 1);
    assert_eq!(r1.off_service_telemetry.collision_size_touch_dropped, 0);
    assert!(r1.off_service_telemetry.render_hook_noop_installed);

    // Tick 2 has zero newly drained records while retaining cumulative drop count & installed flag.
    let r2 = gw.step_gameplay(&step_req(2));
    assert_eq!(r2.off_service_telemetry.deferred_reattach_drained, 0);
    assert_eq!(r2.off_service_telemetry.deferred_reattach_dropped, 3);
    assert_eq!(r2.off_service_telemetry.collision_filter_drained, 0);
    assert_eq!(r2.off_service_telemetry.collision_size_touch_drained, 0);
    assert!(r2.off_service_telemetry.render_hook_noop_installed);

    // Cross-thread GameplayWorldLink also surfaces live off_service_telemetry cleanly.
    let (mut link, _) = GameplayWorldLink::spawn(Box::new(|| {
        let w = synthetic_world(ParityMode::Off);
        let gw = GameplayWorld::new(
            w,
            CollisionWorld::new(Vec::new()),
            NavMap::new(Vec::new()),
            synthetic_gun(),
            true,
        )
        .map_err(|e| e.to_string())?;
        Ok((gw, LoadSummary::default()))
    }))
    .expect("GameplayWorldLink spawns");
    let link_reply = link.step_gameplay(&step_req(1));
    assert!(link_reply.off_service_telemetry.render_hook_noop_installed);
    assert_eq!(link_reply.off_service_telemetry.unbound_delegate_drained, 0);
}

#[test]
fn first_hour_acoustic_zone_presets_and_zone_hint_classifier() {
    let zones = [
        FirstHourAcousticZone::OutdoorBlizzard,
        FirstHourAcousticZone::IndoorCaveMetal,
        FirstHourAcousticZone::IndoorShackShip,
        FirstHourAcousticZone::IndoorSanctuaryInterior,
    ];
    for zone in zones {
        let p = zone.acoustic_params();
        assert_eq!(p, p.sanitized(), "preset {:?} must already be sanitized", zone);
        assert!(p.wet.is_finite() && (0.0..=0.85).contains(&p.wet));
        assert!(p.feedback.is_finite() && (0.0..=0.92).contains(&p.feedback));
        assert!(p.damping.is_finite() && (0.0..=0.95).contains(&p.damping));
        assert!(p.lpf_cutoff_hz.is_finite() && (400.0..=20_000.0).contains(&p.lpf_cutoff_hz));
        assert!(
            p.outdoor_ambient_muffle_hz.is_finite()
                && (400.0..=20_000.0).contains(&p.outdoor_ambient_muffle_hz)
        );
        assert!(!zone.label().is_empty());
    }

    assert_eq!(
        FirstHourAcousticZone::OutdoorBlizzard.reverb_preset(),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(FirstHourAcousticZone::OutdoorBlizzard.acoustic_params().wet, 0.0);
    assert!(FirstHourAcousticZone::IndoorCaveMetal.acoustic_params().wet > 0.25);
    assert!(
        FirstHourAcousticZone::IndoorCaveMetal
            .acoustic_params()
            .outdoor_ambient_muffle_hz
            < 2_000.0
    );

    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("Glacial_Claptrap_Place_Cave")),
        FirstHourAcousticZone::IndoorCaveMetal
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("SouthernShelf_Flynt_Ship_Hull")),
        FirstHourAcousticZone::IndoorShackShip
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("LiarBerg_Shack_01")),
        FirstHourAcousticZone::IndoorShackShip
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("Sanctuary_Moxxi_Bar")),
        FirstHourAcousticZone::IndoorSanctuaryInterior
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("Marcus_Shop_Interior")),
        FirstHourAcousticZone::IndoorSanctuaryInterior
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("Raiders_HQ")),
        FirstHourAcousticZone::IndoorSanctuaryInterior
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(Some("Windshear_Outdoor_Blizzard")),
        FirstHourAcousticZone::OutdoorBlizzard
    );
    assert_eq!(
        FirstHourAcousticZone::from_zone_hint(None),
        FirstHourAcousticZone::OutdoorBlizzard
    );
}

#[test]
fn smooth_dt_clamped_acoustic_zone_transitions_and_nan_spike_safety() {
    let mut cur = FirstHourAcousticZone::OutdoorBlizzard.acoustic_params();
    let target = FirstHourAcousticZone::IndoorCaveMetal;
    let target_params = target.acoustic_params();

    // Smooth monotonic transition at 60 Hz from OutdoorBlizzard -> IndoorCaveMetal.
    let mut prev_wet = cur.wet;
    let mut prev_muffle = cur.outdoor_ambient_muffle_hz;
    for _ in 0..180 {
        cur = apply_acoustic_zone_transition(
            cur,
            target,
            1.0 / 60.0,
            DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC,
        );
        assert!(cur.wet >= prev_wet - 1e-6 && cur.wet <= target_params.wet + 1e-6);
        assert!(
            cur.outdoor_ambient_muffle_hz <= prev_muffle + 1e-3
                && cur.outdoor_ambient_muffle_hz >= target_params.outdoor_ambient_muffle_hz - 1e-3
        );
        prev_wet = cur.wet;
        prev_muffle = cur.outdoor_ambient_muffle_hz;
    }
    assert!((cur.wet - target_params.wet).abs() < 1e-3);
    assert!((cur.outdoor_ambient_muffle_hz - target_params.outdoor_ambient_muffle_hz).abs() < 2.0);

    // Extreme dt spike (100.0 s) must be clamped to MAX_ACOUSTIC_TRANSITION_DT_SEC (not instant jump).
    let start = FirstHourAcousticZone::OutdoorBlizzard.acoustic_params();
    let spiked = apply_acoustic_zone_transition(
        start,
        FirstHourAcousticZone::IndoorCaveMetal,
        100.0,
        DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC,
    );
    let clamped = apply_acoustic_zone_transition(
        start,
        FirstHourAcousticZone::IndoorCaveMetal,
        MAX_ACOUSTIC_TRANSITION_DT_SEC,
        DEFAULT_ACOUSTIC_ZONE_TRANSITION_TAU_SEC,
    );
    assert_eq!(spiked, clamped, "dt spike must clamp identically to MAX_ACOUSTIC_TRANSITION_DT_SEC");
    assert!(spiked.wet > 0.0 && spiked.wet < target_params.wet);

    // Non-finite / negative dt, bad tau, and poisoned current params never panic or emit NaN/Inf.
    let poisoned = IndoorAcousticParams {
        preset: AudioReverbPreset::CaveIce,
        wet: f32::NAN,
        feedback: f32::INFINITY,
        damping: f32::NEG_INFINITY,
        lpf_cutoff_hz: f32::NAN,
        outdoor_ambient_muffle_hz: -999.0,
    };
    for &bad_dt in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 1e9] {
        for &bad_tau in &[f32::NAN, f32::INFINITY, f32::NEG_INFINITY, -1.0, 0.0, 0.25] {
            let out = apply_acoustic_zone_transition(
                poisoned,
                FirstHourAcousticZone::IndoorShackShip,
                bad_dt,
                bad_tau,
            );
            assert!(out.wet.is_finite() && (0.0..=0.85).contains(&out.wet));
            assert!(out.feedback.is_finite() && (0.0..=0.92).contains(&out.feedback));
            assert!(out.damping.is_finite() && (0.0..=0.95).contains(&out.damping));
            assert!(
                out.lpf_cutoff_hz.is_finite() && (400.0..=20_000.0).contains(&out.lpf_cutoff_hz)
            );
            assert!(
                out.outdoor_ambient_muffle_hz.is_finite()
                    && (400.0..=20_000.0).contains(&out.outdoor_ambient_muffle_hz)
            );
        }
    }

    // AudioEngine headless helper smoothly transitions and returns to OutdoorDry cleanly.
    let mut engine = AudioEngine::new_headless(None, DEFAULT_HEADLESS_SAMPLE_RATE);
    for _ in 0..60 {
        let p = engine.apply_acoustic_zone_transition(
            FirstHourAcousticZone::IndoorSanctuaryInterior,
            1.0 / 60.0,
            0.15,
        );
        assert!(p.wet.is_finite());
    }
    assert!(engine.indoor_acoustic_params().wet > 0.15);
    for _ in 0..180 {
        let _ = engine.apply_acoustic_zone_transition(
            FirstHourAcousticZone::OutdoorBlizzard,
            1.0 / 60.0,
            0.1,
        );
    }
    assert_eq!(engine.active_reverb_preset(), AudioReverbPreset::OutdoorDry);
    assert!(engine.indoor_acoustic_params().wet <= 1e-4);
}

#[test]
fn indoor_reverb_dsp_bounded_under_extreme_impulses_and_zone_crossfades() {
    // 1. Direct IndoorReverbProcessor stress with extreme impulses, NaN/Inf, and live zone switches.
    let mut proc = IndoorReverbProcessor::new(DEFAULT_HEADLESS_SAMPLE_RATE);
    let zones = [
        FirstHourAcousticZone::IndoorCaveMetal,
        FirstHourAcousticZone::IndoorShackShip,
        FirstHourAcousticZone::IndoorSanctuaryInterior,
        FirstHourAcousticZone::OutdoorBlizzard,
    ];
    let mut params = FirstHourAcousticZone::OutdoorBlizzard.acoustic_params();
    for (idx, &zone) in zones.iter().enumerate() {
        for step in 0..64 {
            params = apply_acoustic_zone_transition(params, zone, 1.0 / 60.0, 0.08);
            proc.set_params(params);
            let (in_l, in_r, amb_l, amb_r) = match (idx + step) % 6 {
                0 => (1e6, -1e6, 5e5, -5e5),
                1 => (f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::NAN),
                2 => (f32::MAX, f32::MIN, 100.0, -100.0),
                3 => (0.75, -0.75, 0.5, -0.5),
                _ => (0.0, 0.0, 0.1, -0.1),
            };
            let (out_l, out_r) = proc.process_frame(in_l, in_r, amb_l, amb_r);
            assert!(
                out_l.is_finite() && out_r.is_finite(),
                "non-finite DSP output at zone={zone:?} step={step}: ({out_l}, {out_r})"
            );
            assert!(
                out_l.abs() <= 1.0 && out_r.abs() <= 1.0,
                "DSP clipping at zone={zone:?} step={step}: ({out_l}, {out_r})"
            );
        }
    }

    // 2. Full AudioMixer stereo mix across indoor/outdoor crossfade stays bounded & click-free.
    let mut mixer = AudioMixer::new(DEFAULT_HEADLESS_SAMPLE_RATE);
    let clip = Arc::new(PcmClip {
        sample_rate: DEFAULT_HEADLESS_SAMPLE_RATE,
        channels: 2,
        samples: (0..2048)
            .map(|i| (ow_core::num::sin_f64((i as f64) * 0.07) * 0.6) as f32)
            .collect(),
    });
    mixer.push_oneshot(Arc::clone(&clip), 0.8, 0.0);
    mixer.set_loop("amb_blizzard_wind", clip, 0.5, 0.0);

    let mut buf = vec![0.0_f32; 512 * 2];
    for block in 0..12 {
        let target_zone = if block < 6 {
            FirstHourAcousticZone::IndoorCaveMetal
        } else {
            FirstHourAcousticZone::OutdoorBlizzard
        };
        mixer.apply_acoustic_zone_transition(target_zone, 0.05, 0.15);
        mixer.mix_into_stereo(&mut buf);
        for &s in &buf {
            assert!(s.is_finite(), "AudioMixer emitted non-finite sample: {s}");
            assert!(s.abs() <= 1.0, "AudioMixer emitted clipped sample: {s}");
        }
    }
}
