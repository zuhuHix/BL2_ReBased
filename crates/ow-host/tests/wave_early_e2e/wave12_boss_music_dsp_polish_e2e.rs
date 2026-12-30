//! Synthetic unit & integration tests for Wave 12 dynamic boss/combat music transitions
//! (`PlayAudioBridge::sync_snapshot` -> `PlayAudioCue::CombatMusic` + `ZoneMusicTrack::Combat`)
//! and 3 reviewer audio DSP polish fixes in `crates/ow-host/src/audio.rs` (unit-magnitude
//! Schroeder allpass, stale-tail clearing on entering `OutdoorDry` bypass, and explicit outdoor
//! reverb preset precedence).
//!
//! AI-assisted (Antigravity / Gemini Neon). Lane `lane/swarm-w12-boss-music`.

use ow_assets::sound_volumes::MapSoundscapeExtraction;
use ow_host::audio::cues::{
    COMBAT_MUSIC_COOLDOWN_SEC, PlayAudioBridge, PlayAudioCue, ZoneMusicTrack,
};
use ow_host::audio::{AudioReverbPreset, IndoorAcousticParams, IndoorReverbProcessor};
use ow_host::down::DownPhase;
use ow_host::hud_movie::BossEnemyHudState;
use ow_host::overlay::{DirectionalDamageArc, FloatingDamageView, OverheadEnemyBarView};
use ow_host::pause_movie::{FrontEndMenuState, PauseMenuState};
use ow_host::sim::{HudSnapshot, Snapshot};

fn snapshot_with_boss(name: &str, health_frac: f32) -> Snapshot {
    let mut snap = Snapshot::default();
    snap.down_phase = DownPhase::Alive;
    let mut hud = HudSnapshot::default();
    hud.health = Some(100.0);
    hud.max_health = Some(100.0);
    hud.down_phase = DownPhase::Alive;
    hud.boss_enemy_hud = Some(BossEnemyHudState {
        display_name: name.to_string(),
        level: 2,
        health_frac,
        shield_frac: 0.0,
        has_shield: false,
    });
    snap.hud = Some(hud);
    snap
}

fn snapshot_alive_calm() -> Snapshot {
    let mut snap = Snapshot::default();
    snap.down_phase = DownPhase::Alive;
    let mut hud = HudSnapshot::default();
    hud.health = Some(100.0);
    hud.max_health = Some(100.0);
    hud.down_phase = DownPhase::Alive;
    snap.hud = Some(hud);
    snap
}

#[test]
fn boss_engagement_kicks_in_combat_music_once_holds_cooldown_and_restores_exploration() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    bridge.set_zone_music(ZoneMusicTrack::Glacial);
    bridge.update_zone_music(2.0);
    assert_eq!(bridge.active_zone_music(), ZoneMusicTrack::Glacial);
    assert!(!bridge.is_combat_music_engaged());

    // 1. Calm exploration emits zero CombatMusic cues.
    let calm = snapshot_alive_calm();
    bridge.sync_snapshot(&calm, 0.016);
    assert!(!bridge.is_combat_music_engaged());
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::CombatMusic));
    assert_eq!(bridge.zone_music_controller().desired_track(), ZoneMusicTrack::Glacial);

    // 2. Boss bar appears (Knuckle Dragger): CombatMusic triggers ONCE without per-frame spam.
    let boss_snap = snapshot_with_boss("Knuckle Dragger", 0.92);
    bridge.sync_snapshot(&boss_snap, 0.016);
    assert!(bridge.is_combat_music_engaged());
    assert_eq!(
        bridge
            .last_frame_cues()
            .iter()
            .filter(|&&c| c == PlayAudioCue::CombatMusic)
            .count(),
        1,
        "CombatMusic must fire once on boss engagement rising edge"
    );
    assert_eq!(bridge.zone_music_controller().desired_track(), ZoneMusicTrack::Combat);
    assert_eq!(bridge.engine().music_state().combat_target(), 1.0);
    assert!((bridge.combat_music_cooldown_remaining_sec() - COMBAT_MUSIC_COOLDOWN_SEC).abs() < 1e-4);

    // Subsequent frames during boss fight must NOT retrigger CombatMusic.
    for _ in 0..30 {
        bridge.sync_snapshot(&boss_snap, 0.016);
        assert!(
            !bridge.last_frame_cues().contains(&PlayAudioCue::CombatMusic),
            "CombatMusic must never spam per frame while boss is engaged"
        );
        assert!(bridge.is_combat_music_engaged());
    }

    // 3. Boss dies (health_frac == 0.0 / bar removed): holds for ~6.0 s cooldown before fading back.
    let dead_boss = snapshot_with_boss("Knuckle Dragger", 0.0);
    bridge.sync_snapshot(&dead_boss, 2.0);
    assert!(
        bridge.is_combat_music_engaged(),
        "CombatMusic should hold during post-boss cooldown"
    );
    assert_eq!(bridge.zone_music_controller().desired_track(), ZoneMusicTrack::Combat);
    assert!((bridge.combat_music_cooldown_remaining_sec() - (COMBAT_MUSIC_COOLDOWN_SEC - 2.0)).abs() < 1e-3);

    // Pause menu freezes cooldown without retriggering.
    let mut paused = calm.clone();
    paused.pause_menu = Some(PauseMenuState::default());
    bridge.sync_snapshot(&paused, 5.0);
    assert!(bridge.is_combat_music_engaged());
    assert!((bridge.combat_music_cooldown_remaining_sec() - (COMBAT_MUSIC_COOLDOWN_SEC - 2.0)).abs() < 1e-3);
    assert!(!bridge.last_frame_cues().contains(&PlayAudioCue::CombatMusic));

    // Unpause and finish remaining cooldown -> cleanly fades back to Glacial exploration music.
    bridge.sync_snapshot(&calm, 3.5);
    assert!(bridge.is_combat_music_engaged());
    bridge.sync_snapshot(&calm, 1.0);
    assert!(
        !bridge.is_combat_music_engaged(),
        "CombatMusic must disengage once 6.0 s cooldown expires"
    );
    assert_eq!(bridge.combat_music_cooldown_remaining_sec(), 0.0);
    assert_eq!(bridge.engine().music_state().combat_target(), 0.0);
    assert_eq!(
        bridge.zone_music_controller().desired_track(),
        ZoneMusicTrack::Glacial,
        "exploration music track must be restored after combat cooldown"
    );
}

#[test]
fn combat_music_stops_immediately_on_front_end_respawn_and_map_reset() {
    // 1. Front-end menu stops combat music immediately.
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "SouthernShelf_P");
    bridge.set_zone_music(ZoneMusicTrack::SouthernShelf);
    bridge.update_zone_music(2.0);

    let mut combat = snapshot_alive_calm();
    combat.floating_damage.push(FloatingDamageView::new(
        [100.0, 0.0, 0.0],
        42.0,
        [255, 255, 255, 255],
        false,
        false,
        0.05,
    ));
    bridge.sync_snapshot(&combat, 0.016);
    assert!(bridge.is_combat_music_engaged());
    assert!(bridge.last_frame_cues().contains(&PlayAudioCue::CombatMusic));

    let mut front_end = Snapshot::default();
    front_end.front_end_menu = Some(FrontEndMenuState::default());
    front_end.zone_music_track = ZoneMusicTrack::Menumap;
    bridge.sync_snapshot(&front_end, 0.016);
    assert!(!bridge.is_combat_music_engaged());
    assert_eq!(bridge.combat_music_cooldown_remaining_sec(), 0.0);
    assert_eq!(bridge.engine().music_state().combat_target(), 0.0);
    assert_ne!(bridge.active_zone_music(), ZoneMusicTrack::Combat);
    assert_eq!(bridge.zone_music_controller().desired_track(), ZoneMusicTrack::Menumap);

    // 2. Player respawn stops combat music immediately (even with incoming damage arcs before respawn).
    let mut incoming = snapshot_alive_calm();
    incoming.directional_damage.push(DirectionalDamageArc {
        relative_yaw_rad: 0.4,
        alpha: 0.85,
        is_shield_hit: true,
    });
    bridge.sync_snapshot(&incoming, 0.016);
    assert!(bridge.is_combat_music_engaged());

    let mut respawning = snapshot_alive_calm();
    respawning.down_phase = DownPhase::Respawning;
    if let Some(hud) = respawning.hud.as_mut() {
        hud.down_phase = DownPhase::Respawning;
    }
    bridge.sync_snapshot(&respawning, 0.016);
    assert!(!bridge.is_combat_music_engaged());
    assert_eq!(bridge.combat_music_cooldown_remaining_sec(), 0.0);
    assert_eq!(bridge.engine().music_state().combat_target(), 0.0);
    assert_ne!(bridge.active_zone_music(), ZoneMusicTrack::Combat);

    // 3. Map reset (`set_soundscape`) stops combat music immediately.
    let mut hurt_enemy = snapshot_alive_calm();
    hurt_enemy.enemy_health_bars.push(OverheadEnemyBarView::new(
        [200.0, 0.0, 80.0],
        "Bad Maw",
        5,
        0.65,
        0.0,
        false,
    ));
    bridge.sync_snapshot(&hurt_enemy, 0.016);
    assert!(bridge.is_combat_music_engaged());

    bridge.set_soundscape(MapSoundscapeExtraction::default());
    assert!(!bridge.is_combat_music_engaged());
    assert_eq!(bridge.combat_music_cooldown_remaining_sec(), 0.0);
    assert_eq!(bridge.engine().music_state().combat_target(), 0.0);
    assert_ne!(bridge.active_zone_music(), ZoneMusicTrack::Combat);
}

#[test]
fn schroeder_allpass_reverb_stays_bounded_on_nyquist_impulse_without_exceeding_one() {
    let sr = 48_000;
    let mut proc = IndoorReverbProcessor::new(sr);
    // Isolate pure wet Schroeder reverb path with high feedback and wide LPF so Nyquist energy
    // hits the two series allpass diffusers at full strength.
    proc.set_params(IndoorAcousticParams {
        preset: AudioReverbPreset::MetalShip,
        wet: 0.85,
        feedback: 0.72,
        damping: 0.0,
        lpf_cutoff_hz: 20_000.0,
        outdoor_ambient_muffle_hz: 20_000.0,
    });
    // Settle parameter ramps with silence.
    for _ in 0..24_000 {
        let _ = proc.process_frame(0.0, 0.0, 0.0, 0.0);
    }
    assert!(proc.current_wet() > 0.80);

    // Feed a Nyquist alternating impulse burst [+1, -1, +1, -1] followed by silence tail.
    let mut max_peak = 0.0_f32;
    for i in 0..12_000 {
        let x = match i {
            0 | 2 => 1.0,
            1 | 3 => -1.0,
            _ => 0.0,
        };
        let (l, r) = proc.process_frame(x, x, 0.0, 0.0);
        assert!(l.is_finite() && r.is_finite(), "non-finite output at sample {i}");
        max_peak = max_peak.max(l.abs()).max(r.abs());
    }
    assert!(
        max_peak <= 1.0,
        "Schroeder allpass reverb exceeded unit bound on Nyquist impulse: peak={max_peak}"
    );
}

#[test]
fn indoor_reverb_clears_stale_tail_on_entering_outdoor_bypass() {
    let sr = 48_000;
    let mut proc = IndoorReverbProcessor::new(sr);

    // 1. Walk into a long-tail CaveIce room, warm up the ramp, and inject a loud burst.
    proc.set_preset(AudioReverbPreset::CaveIce);
    for _ in 0..24_000 {
        let _ = proc.process_frame(0.0, 0.0, 0.0, 0.0);
    }
    for i in 0..2_048 {
        let s = if i % 2 == 0 { 0.8 } else { -0.8 };
        let _ = proc.process_frame(s, s, 0.0, 0.0);
    }

    // 2. Step outdoors (`OutdoorDry`) and process until bypass engages (delay/LPF buffers cleared).
    proc.set_preset(AudioReverbPreset::OutdoorDry);
    let mut entered_bypass = false;
    for _ in 0..64_000 {
        let _ = proc.process_frame(0.0, 0.0, 0.0, 0.0);
        if proc.is_bypassed() {
            entered_bypass = true;
            break;
        }
    }
    assert!(entered_bypass, "processor must settle into OutdoorDry bypass");
    // Process one bypass frame to ensure transition-into-bypass clear has executed.
    let (bp_l, bp_r) = proc.process_frame(0.0, 0.0, 0.0, 0.0);
    assert_eq!((bp_l, bp_r), (0.0, 0.0));

    // 3. Walk back indoors later with pure silence: must emit exact 0.0 (zero stale tail leak!).
    proc.set_preset(AudioReverbPreset::LargeHall);
    let mut max_leak = 0.0_f32;
    for i in 0..8_192 {
        let (l, r) = proc.process_frame(0.0, 0.0, 0.0, 0.0);
        assert!(l.is_finite() && r.is_finite(), "non-finite at {i}");
        max_leak = max_leak.max(l.abs()).max(r.abs());
    }
    assert_eq!(
        max_leak, 0.0,
        "re-entering an indoor room after OutdoorDry bypass leaked stale reverb tail: max={max_leak}"
    );
}

#[test]
fn explicit_outdoor_reverb_names_override_cave_ice_keywords() {
    // Explicit outdoor/exterior prefixes must classify as OutdoorDry even when combined with ice/glacier.
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("outdoor_glacier")),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("exterior_ice")),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Outdoor_Glacier_Wind")),
        AudioReverbPreset::OutdoorDry
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("Ext_Ice_Shelf")),
        AudioReverbPreset::OutdoorDry
    );

    // True indoor ice caves / igloos must still classify as CaveIce.
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("ice_cave")),
        AudioReverbPreset::CaveIce
    );
    assert_eq!(
        AudioReverbPreset::from_effect_name(Some("AkEnv_Glacial_Interior_Igloo")),
        AudioReverbPreset::CaveIce
    );
}
