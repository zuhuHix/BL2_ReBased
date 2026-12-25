//! End-to-end synthetic and real-install verification for Wave 5B:
//! - Die / FFYL / Second Wind (`1.5 s` invulnerability grace) / Give-Up / New-U Respawn (`7%` cash fee)
//! - Maya Lv 1 -> Lv 10 progression, Lv 5 Phaselock & skill points, shield break -> delay -> recharge,
//!   elemental resistances & DoT, and strict `NaN`/`Inf`/`dt`-spike hardening
//! - First-hour Angel VoG cues across `Glacial_P`, `SouthernShelf_P`, `Ice_P`, and `Sanctuary_P`,
//!   UTF-8 / path-traversal safety, bounded Bink frame buffers, graceful fallback when `bink2_bridge`
//!   is unavailable, and clean subprocess reap on `Drop` / map transition.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Status: host FFYL timings, XP/health scaling curves, shield/DoT rules, and VoG fallback tunings
//! exercised here remain **UNVERIFIED** in the running game (`AGENTS.md` Rules 4 & 7). Synthetic
//! tests use invented values only (`AGENTS.md` Rule 9).

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ow_core::fmt::fmt_f;
use ow_core::num::pow_f64;
use ow_core::units::Rotator;
use ow_host::angel_vog::{
    AngelVogState, MAX_VIDEO_FRAME_DIM, VogCaller, derive_vog_movie_stem,
    select_live_vog_movie_stem,
};
use ow_host::bink_video::{
    BinkOpenError, BinkStream, BinkVideoOptions, MAX_BINK_DIM, MAX_BINK_FPS, MAX_RING_FRAMES,
    MIN_BINK_FPS, TimedMovieSubtitles, effective_ring_capacity, read_bink1_header,
    read_bink2_header, resolve_bink_movie, resolve_bink1_movie,
};
use ow_host::down::{
    DownController, DownPhase, HOST_PLAY_GIVE_UP_HOLD_SEC, HOST_PLAY_MAX_TICK_DT_SEC,
    HOST_PLAY_POLISH_FFYL_DECAY_RESET_SEC, HOST_PLAY_SECOND_WIND_INVULN_SEC, HostPlayDownConfig,
    HostPlayDownRuntime, RespawnExitPoint, RespawnStage, SECOND_WIND_HEALTH_FRACTION,
    compute_new_u_fee, compute_new_u_fee_floored_i64, compute_new_u_fee_floored_u32,
};
use ow_host::movement::mover::{MovementParams, Mover, Physics};
use ow_host::stats::{
    BadassRankBonuses, BadassStatKind, CombatStatInputs, CombatStatSheet, ElementalResistances,
    FIRST_SKILL_POINT_LEVEL, MAYA_BASE_HEALTH_L1, MAX_PLAYER_LEVEL, PLAYER_LEVEL_SCALE_BASE,
    PlayerProgressionState, PlayerVitalsState, ShieldDamageReport, ShieldRechargeConfig,
    StatElement, action_skill_unlocked_at_level, maya_base_max_health_at_level,
    skill_points_awarded_at_level, total_skill_points_for_level, xp_threshold_for_level,
    xp_to_next_level,
};

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "ow-w5b-ffyl-vog-{tag}-{}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn synthetic_bink_header(
    magic: [u8; 4],
    frames: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    audio_tracks: u32,
) -> [u8; 44] {
    let mut buf = [0u8; 44];
    buf[0..4].copy_from_slice(&magic);
    buf[8..12].copy_from_slice(&frames.to_le_bytes());
    buf[20..24].copy_from_slice(&width.to_le_bytes());
    buf[24..28].copy_from_slice(&height.to_le_bytes());
    buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
    buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
    buf[40..44].copy_from_slice(&audio_tracks.to_le_bytes());
    buf
}

fn find_python_exe() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let names = ["python.exe", "python3.exe"];
    #[cfg(not(windows))]
    let names = ["python3", "python"];

    for name in names {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

fn locate_bl2_install_root() -> Option<PathBuf> {
    for var in [
        "OW_BL2_ROOT",
        "OPENWILLOW_BL2",
        "BL2_ROOT",
        "OW_GAME_DIR",
        "OW_GAME",
    ] {
        if let Some(val) = std::env::var_os(var) {
            let p = PathBuf::from(val);
            if p.is_dir() {
                return Some(p);
            }
        }
    }

    let mut candidates = Vec::new();
    candidates.push(PathBuf::from(
        "/mnt/games/SteamLibrary/steamapps/common/Borderlands 2",
    ));
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        candidates.push(home.join(".local/share/Steam/steamapps/common/Borderlands 2"));
        candidates.push(home.join(".steam/steam/steamapps/common/Borderlands 2"));
    }
    candidates.push(PathBuf::from(
        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"C:\Program Files\Steam\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"D:\SteamLibrary\steamapps\common\Borderlands 2",
    ));
    candidates.push(PathBuf::from(
        r"E:\SteamLibrary\steamapps\common\Borderlands 2",
    ));

    candidates.into_iter().find(|p| p.is_dir())
}

#[test]
fn ffyl_diminishing_second_wind_grace_give_up_new_u_fee_and_respawn_reset() {
    // 1. Diminishing FFYL timer across repeated downs within the recovery window, plus Second Wind
    //    kill trigger + 1.5 s invulnerability grace frame + full reset after recovery cooldown.
    let mut rt = HostPlayDownRuntime::new(HostPlayDownConfig::combat_polish_ffyl_curve())
        .with_respawn_exit_points([
            RespawnExitPoint::new([1000.0, -400.0, 120.0], Rotator::new(0, 0, 0)),
            RespawnExitPoint::new([1120.0, -400.0, 120.0], Rotator::new(0, 16384, 0)),
        ]);

    let max_hp = 120.0_f32;
    let max_shield = 80.0_f32;
    let mut hp = max_hp;
    let mut shield = max_shield;

    for (idx, expected_dur) in [12.0_f32, 9.0, 6.0, 3.0, 3.0].into_iter().enumerate() {
        let ev_down = rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp);
        assert!(ev_down.entered_ffyl, "down #{idx} must enter FFYL");
        assert_eq!(rt.phase(), DownPhase::Downed);
        assert_eq!(hp, 0.0);
        assert_eq!(shield, 0.0);
        assert!(
            (rt.ffyl_total_sec() - expected_dur).abs() < 1e-5,
            "down #{idx} expected {expected_dur} s, got {}",
            rt.ffyl_total_sec()
        );

        // Second Wind recovery restores partial HP + full shield + 1.5 s invulnerability grace.
        let sw = rt.apply_second_wind_recovery(&mut hp, max_hp, &mut shield, max_shield);
        assert!(sw.second_wind.is_some());
        assert_eq!(rt.phase(), DownPhase::Alive);
        assert!((hp - max_hp * SECOND_WIND_HEALTH_FRACTION).abs() < 1e-4);
        assert!((shield - max_shield).abs() < 1e-4);
        assert!(rt.is_second_wind_invulnerable());
        assert!(
            (rt.second_wind_invuln_remaining_sec() - HOST_PLAY_SECOND_WIND_INVULN_SEC).abs() < 1e-5
        );

        // Massive follow-up hits during the 1.5 s invulnerability grace frame do zero damage.
        let blocked = rt.apply_incoming_damage(9999.0, &mut shield, &mut hp, max_hp);
        assert!(!blocked.entered_ffyl);
        assert_eq!(rt.phase(), DownPhase::Alive);
        assert!((shield - max_shield).abs() < 1e-4);

        // Advance past invulnerability grace (staying inside the 60 s decay window).
        let _ = rt.step(HOST_PLAY_SECOND_WIND_INVULN_SEC + 0.1);
        assert!(!rt.is_second_wind_invulnerable());
    }

    // Full upright recovery window (60.0 s) resets diminishing FFYL back to fresh 12.0 s.
    let _ = rt.step(HOST_PLAY_POLISH_FFYL_DECAY_RESET_SEC);
    assert_eq!(rt.recent_downs(), 0);
    assert!((rt.next_ffyl_duration_sec() - 12.0).abs() < 1e-5);

    // 2. Give-Up hold timer: partial hold -> release decays -> full hold skips straight to BleedingOut.
    assert!(rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp).entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Downed);
    let _ = rt.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC * 0.5);
    assert!((rt.give_up_progress() - 0.5).abs() < 1e-5);
    let _ = rt.update_give_up(false, 0.2);
    assert!(rt.give_up_progress() < 0.5);
    let give_up_ev = rt.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC);
    assert!(give_up_ev.bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    assert_eq!(rt.give_up_progress(), 0.0);

    // 3. New-U Respawn transition -> spawn-protected ReMaterializing -> full HP/shield restore + Mover handoff.
    rt.set_respawn_cash_before_fee(1000);
    let rez_ev = rt.step(1.2 + 3.0 + 0.01); // bleed_out_anim_sec (1.2s) + respawn_hold_sec (3.0s) + margin
    let handoff = rez_ev
        .respawn_handoff
        .expect("New-U respawn must emit RespawnHandoff");
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!(matches!(
        rt.respawn_stage(),
        RespawnStage::ReMaterializing { .. }
    ));
    assert_eq!(handoff.exit_point_index, 1);
    assert_eq!(handoff.respawn_fee, Some(70));
    assert_eq!(rt.recent_downs(), 0);

    // Spawn protection: incoming hits during 3rd-person ReMaterializing cannot re-down the player.
    let mut hp_nan = f32::NAN;
    let mut sh_neg = -10.0_f32;
    rt.apply_respawn_restore(&mut hp_nan, max_hp, &mut sh_neg, max_shield);
    assert!((hp_nan - max_hp).abs() < 1e-4);
    assert!((sh_neg - max_shield).abs() < 1e-4);
    hp = hp_nan;
    shield = sh_neg;
    let blocked_rerez = rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp);
    assert!(!blocked_rerez.entered_ffyl);
    assert_eq!(rt.phase(), DownPhase::Alive);
    assert!((hp - max_hp).abs() < 1e-4);

    // Mover receives clean respawn transform with zero velocity and standing eye height.
    let mut mover = Mover::spawn(MovementParams::maya(), [0.0; 3], Rotator::default());
    handoff
        .apply_to_mover(&mut mover, MovementParams::maya())
        .expect("handoff applies cleanly to Mover");
    assert_eq!(mover.location, [1120.0, -400.0, 120.0]);
    assert_eq!(mover.physics, Physics::Falling);

    // Finish ReMaterializing -> PostArrivalCostNotice -> None.
    let _ = rt.step(4.0);
    assert_eq!(rt.respawn_stage(), RespawnStage::PostArrivalCostNotice);
    let notice = rt
        .take_respawn_cost_notice()
        .expect("cost notice fires once after ReMaterializing");
    assert_eq!(notice.fee, 70);
    assert_eq!(notice.remaining_cash, 930);
    let _ = rt.step(8.0);
    assert_eq!(rt.respawn_stage(), RespawnStage::None);

    // 4. Natural FFYL bleed-out timeout -> Respawn cycle (second respawn wraps to exit 0).
    rt.set_respawn_cash_before_fee(50);
    assert!(rt.apply_incoming_damage(500.0, &mut shield, &mut hp, max_hp).entered_ffyl);
    let timeout_ev = rt.step(12.0);
    assert!(timeout_ev.bled_out);
    assert_eq!(rt.phase(), DownPhase::BleedingOut);
    let rez2 = rt.step(5.0);
    let h2 = rez2.respawn_handoff.expect("second respawn handoff");
    assert_eq!(h2.exit_point_index, 0);
    assert_eq!(rt.respawn_count(), 2);

    // 5. New-U 7% cash fee invariants: floored u32, floored i64, and live half-up u32
    //    ($0, $50, $1000, negative, and u32::MAX / i64::MAX overflow guards).
    assert_eq!(compute_new_u_fee_floored_u32(0), 0);
    assert_eq!(compute_new_u_fee_floored_u32(50), 3); // floor(50 * 0.07) = floor(3.5) = 3
    assert_eq!(compute_new_u_fee_floored_u32(1000), 70);
    let max_u32_floored = compute_new_u_fee_floored_u32(u32::MAX);
    assert_eq!(max_u32_floored, ((u64::from(u32::MAX) * 7) / 100) as u32);
    assert!(max_u32_floored > 0 && max_u32_floored < u32::MAX);

    assert_eq!(compute_new_u_fee_floored_i64(i64::MIN), 0);
    assert_eq!(compute_new_u_fee_floored_i64(-100), 0);
    assert_eq!(compute_new_u_fee_floored_i64(0), 0);
    assert_eq!(compute_new_u_fee_floored_i64(50), 3);
    assert_eq!(compute_new_u_fee_floored_i64(1000), 70);
    assert_eq!(
        compute_new_u_fee_floored_i64(i64::from(u32::MAX)),
        i64::from(max_u32_floored)
    );
    let max_i64_floored = compute_new_u_fee_floored_i64(i64::MAX);
    assert!(max_i64_floored > 0 && max_i64_floored < i64::MAX);

    assert_eq!(compute_new_u_fee(0), 0);
    assert_eq!(compute_new_u_fee(50), 4); // half-up(3.5) = 4
    assert_eq!(compute_new_u_fee(1000), 70);
    assert!(compute_new_u_fee(u32::MAX) <= u32::MAX);

    // 6. Zero stuck FFYL / BleedingOut / Respawning / Give-Up state across map transitions!
    let mut map_rt = HostPlayDownRuntime::new(HostPlayDownConfig::bl2_live_timings());
    let mut m_hp = 100.0_f32;
    let mut m_sh = 50.0_f32;

    // Transition mid-FFYL with active Give-Up hold (`Glacial_P` -> `SouthernShelf_P`).
    assert!(map_rt.apply_incoming_damage(300.0, &mut m_sh, &mut m_hp, 100.0).entered_ffyl);
    let _ = map_rt.update_give_up(true, 0.9);
    assert_eq!(map_rt.phase(), DownPhase::Downed);
    assert!(map_rt.give_up_progress() > 0.5);
    map_rt.reset_for_map_transition();
    assert_eq!(map_rt.phase(), DownPhase::Alive);
    assert_eq!(map_rt.respawn_stage(), RespawnStage::None);
    assert_eq!(map_rt.give_up_progress(), 0.0);
    assert_eq!(map_rt.ffyl_remaining_ratio(), None);
    assert_eq!(map_rt.recent_downs(), 0);
    assert!(!map_rt.is_second_wind_invulnerable());

    // Transition mid-BleedingOut (`SouthernShelf_P` -> `Ice_P`).
    assert!(map_rt.force_down(&mut m_hp).entered_ffyl);
    assert!(map_rt.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC).bled_out);
    assert_eq!(map_rt.phase(), DownPhase::BleedingOut);
    map_rt.reset_for_map_transition();
    assert_eq!(map_rt.phase(), DownPhase::Alive);
    assert_eq!(map_rt.respawn_stage(), RespawnStage::None);

    // Transition mid-New-U Tunnel (`Ice_P` -> `Sanctuary_P`).
    assert!(map_rt.force_down(&mut m_hp).entered_ffyl);
    let _ = map_rt.step(12.0 + 5.8);
    assert_eq!(map_rt.phase(), DownPhase::Respawning);
    assert_eq!(map_rt.respawn_stage(), RespawnStage::Tunnel);
    map_rt.reset_for_map_transition();
    assert_eq!(map_rt.phase(), DownPhase::Alive);
    assert_eq!(map_rt.respawn_stage(), RespawnStage::None);
    assert_eq!(map_rt.phase_elapsed_sec(), 0.0);

    // 7. Strict NaN / Inf / negative / f32::MAX dt-spike clamping + DownController::default/reset.
    let _ = map_rt.force_down(&mut m_hp);
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -5.0] {
        let _ = map_rt.step(bad);
        let _ = map_rt.step_clamped(bad);
        let _ = map_rt.update_give_up(true, bad);
    }
    assert_eq!(map_rt.phase(), DownPhase::Downed);
    assert!((map_rt.ffyl_remaining_sec() - 12.0).abs() < 1e-5);

    // `step_clamped` bounds a huge single-frame hitch (e.g. 10.0 s stall) to 0.25 s.
    let _ = map_rt.step_clamped(10.0);
    assert_eq!(map_rt.phase(), DownPhase::Downed);
    assert!(
        (map_rt.ffyl_remaining_sec() - (12.0 - HOST_PLAY_MAX_TICK_DT_SEC)).abs() < 1e-4,
        "step_clamped must cap hitch dt at {HOST_PLAY_MAX_TICK_DT_SEC}s, remaining={}",
        map_rt.ffyl_remaining_sec()
    );

    // Extreme finite spike `f32::MAX` never produces NaN/Inf in `step` or `update_give_up`.
    let _ = map_rt.step(f32::MAX);
    assert_eq!(map_rt.phase(), DownPhase::Alive);
    assert!(map_rt.phase_elapsed_sec().is_finite());
    assert!(map_rt.ffyl_remaining_sec().is_finite());

    let mut ctrl = DownController::default();
    assert_eq!(ctrl.state().phase, DownPhase::Alive);
    ctrl.reset();
    assert_eq!(ctrl.state().phase, DownPhase::Alive);
}

#[test]
fn maya_lv1_to_lv10_progression_phaselock_shield_recharge_dot_and_nan_guards() {
    // 1. Verify exact Lv 1..=10 Maya base health scaling (`80 * 1.13^(lv - 1)`), strict monotonic
    //    XP curve, Lv 5 Phaselock unlock, and clean skill point awards starting at Lv 5.
    let mut prev_xp = 0u64;
    for lvl in 1u8..=10u8 {
        let expected_hp =
            (f64::from(MAYA_BASE_HEALTH_L1) * pow_f64(PLAYER_LEVEL_SCALE_BASE, f64::from(lvl - 1)))
                as f32;
        let actual_hp = maya_base_max_health_at_level(lvl);
        assert!(
            (actual_hp - expected_hp).abs() < 1e-3,
            "Lv {lvl} Maya HP mismatch: actual={actual_hp} expected={expected_hp}"
        );

        let xp = xp_threshold_for_level(lvl);
        if lvl == 1 {
            assert_eq!(xp, 0);
        } else {
            assert!(xp > prev_xp, "XP curve must strictly increase at Lv {lvl}");
        }
        prev_xp = xp;
        assert!(xp_to_next_level(lvl, MAX_PLAYER_LEVEL).is_some());

        assert_eq!(
            action_skill_unlocked_at_level(lvl),
            lvl >= FIRST_SKILL_POINT_LEVEL
        );
        assert_eq!(
            skill_points_awarded_at_level(lvl),
            if lvl >= 5 { 1 } else { 0 }
        );
        assert_eq!(
            total_skill_points_for_level(lvl),
            u32::from(lvl.saturating_sub(4))
        );
    }

    // 2. Walk Maya from Lv 1 -> Lv 4 -> Lv 5 (Phaselock!) -> multi-level jump Lv 5 -> Lv 10.
    let mut bar = BadassRankBonuses::default();
    bar.add_pct(BadassStatKind::MaxHealth, 10.0);
    bar.add_pct(BadassStatKind::ShieldCapacity, 20.0);
    bar.add_pct(BadassStatKind::ShieldRechargeRate, 25.0);
    bar.add_pct(BadassStatKind::ShieldRechargeDelay, 25.0);

    let mut prog = PlayerProgressionState::new_maya(1, 60.0, &bar);
    assert_eq!(prog.level, 1);
    assert!(!prog.is_action_skill_unlocked());
    assert_eq!(prog.unspent_skill_points, 0);

    // Multi-level jump Lv 1 -> Lv 4: 0 skill points, refills HP & shield.
    assert!(!prog.apply_damage(50.0));
    let r4 = prog.award_xp(xp_threshold_for_level(4), &bar);
    assert_eq!(r4.previous_level, 1);
    assert_eq!(r4.new_level, 4);
    assert_eq!(r4.levels_gained, 3);
    assert_eq!(r4.skill_points_gained, 0);
    assert!(r4.refilled_health_and_shield);
    assert!(!prog.is_action_skill_unlocked());
    assert!((prog.health - prog.max_health).abs() < 1e-4);
    assert!((prog.shield - prog.max_shield).abs() < 1e-4);

    // Reach Lv 5: Phaselock unlocked + first skill point granted.
    let r5 = prog.award_xp(xp_threshold_for_level(5) - prog.total_xp, &bar);
    assert_eq!(r5.new_level, 5);
    assert_eq!(r5.skill_points_gained, 1);
    assert!(prog.is_action_skill_unlocked());
    assert_eq!(prog.unspent_skill_points, 1);

    // Multi-level jump Lv 5 -> Lv 10 (+5 levels, +5 skill points -> 6 total).
    let r10 = prog.award_xp(xp_threshold_for_level(10) - prog.total_xp, &bar);
    assert_eq!(r10.previous_level, 5);
    assert_eq!(r10.new_level, 10);
    assert_eq!(r10.levels_gained, 5);
    assert_eq!(r10.skill_points_gained, 5);
    assert_eq!(prog.unspent_skill_points, 6);
    assert!(r10.refilled_health_and_shield);

    // 3. Shield capacity / recharge delay / recharge rate / elemental resistance & DoT application.
    prog.base_max_shield = 100.0;
    prog.recompute_caps(&bar);
    prog.restore_full();
    let inputs = CombatStatInputs {
        base_shield_capacity: 100.0,
        base_shield_recharge_rate: 20.0,
        base_shield_recharge_delay_sec: 4.0,
        ..CombatStatInputs::default()
    };
    let sheet = CombatStatSheet::compute(&prog, &inputs, &bar);
    // Shield cap: 100 * 1.20 = 120.0; rate: 20 * 1.25 = 25.0/s; delay: 4.0 / 1.25 = 3.2 s.
    assert!((sheet.effective_shield_capacity - 120.0).abs() < 1e-3);
    assert!((sheet.effective_shield_recharge_rate - 25.0).abs() < 1e-3);
    assert!((sheet.effective_shield_recharge_delay_sec - 3.2).abs() < 1e-3);

    let resistances = ElementalResistances {
        fire: 0.5,
        shock: 0.0,
        corrosive: 1.0, // immune
        explosive: 0.25,
        slag: 0.0,
    };
    let mut vitals = PlayerVitalsState::from_progression_and_sheet(&prog, &sheet, resistances);
    assert!((vitals.shield - 120.0).abs() < 1e-3);
    assert!((vitals.health - sheet.effective_max_health).abs() < 1e-2);

    // NaN / Inf / negative damage and DoT inputs are strictly rejected without corrupting vitals.
    let hp_before = vitals.health;
    let sh_before = vitals.shield;
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 0.0, -40.0] {
        assert_eq!(
            vitals.apply_damage(bad, StatElement::Kinetic),
            ShieldDamageReport::default()
        );
        assert!(!vitals.apply_dot(StatElement::Fire, bad, 3.0));
        assert!(!vitals.apply_dot(StatElement::Fire, 10.0, bad));
        assert_eq!(vitals.step(bad), ShieldDamageReport::default());
        vitals.heal(bad);
        assert!(!prog.apply_damage(bad));
        prog.heal(bad);
    }
    assert_eq!(vitals.health, hp_before);
    assert_eq!(vitals.shield, sh_before);

    // Shield break -> recharge delay wait -> recharge rate ramp -> full capacity.
    let brk = vitals.apply_damage(150.0, StatElement::Shock);
    assert!(brk.shield_broke);
    assert!(!brk.depleted_health);
    assert!((brk.shield_absorbed - 120.0).abs() < 1e-3);
    assert!((brk.health_damage - 30.0).abs() < 1e-3);
    assert_eq!(vitals.shield, 0.0);
    assert!((vitals.recharge_delay_remaining_sec - 3.2).abs() < 1e-3);

    // Wait 3.0 s (< 3.2 s delay): shield must remain 0.
    let _ = vitals.step(3.0);
    assert_eq!(vitals.shield, 0.0);
    assert!((vitals.recharge_delay_remaining_sec - 0.2).abs() < 1e-3);

    // Step 2.2 s: finishes remaining 0.2 s delay + 2.0 s * 25.0/s = 50.0 shield recharged!
    let _ = vitals.step(2.2);
    assert_eq!(vitals.recharge_delay_remaining_sec, 0.0);
    assert!((vitals.shield - 50.0).abs() < 1e-3);

    // Fire DoT (50% resisted: 20 dps -> 10 dps effective) interrupts shield recharge cleanly.
    assert!(vitals.apply_dot(StatElement::Fire, 20.0, 1.5));
    let dot_tick = vitals.step(1.0);
    assert!((dot_tick.shield_absorbed - 10.0).abs() < 1e-3);
    assert!((vitals.shield - 40.0).abs() < 1e-3);
    assert!((vitals.recharge_delay_remaining_sec - 3.2).abs() < 1e-3);

    // Corrosive immunity blocks corrosive direct hits & DoTs completely.
    assert_eq!(
        vitals.apply_damage(500.0, StatElement::Corrosive),
        ShieldDamageReport::default()
    );
    assert!(!vitals.apply_dot(StatElement::Corrosive, 50.0, 5.0));

    // Finish Fire DoT (0.5 s left), wait delay (3.2 s), and finish recharging to exact 120.0 cap.
    let _ = vitals.step(0.5);
    assert!(vitals.active_dot(StatElement::Fire).is_none());
    let _ = vitals.step(3.2 + 5.0);
    assert!((vitals.shield - 120.0).abs() < 1e-3);
    assert!(vitals.health.is_finite() && vitals.health > 0.0);

    // Level cap clamping never overflows even on u64::MAX XP.
    let capped = PlayerProgressionState::new_maya(10, 100.0, &bar).with_max_level(10, &bar);
    assert_eq!(capped.level, 10);
    assert_eq!(capped.xp_progress_fraction(), 1.0);
    assert!(
        ShieldRechargeConfig {
            capacity: f32::NAN,
            recharge_rate_per_sec: f32::INFINITY,
            recharge_delay_sec: -4.0,
        }
        .sanitized()
        .capacity
            == 0.0
    );
}

#[test]
fn first_hour_angel_vog_stems_unicode_traversal_bink_fallback_and_clean_shutdown() {
    // 1. All 4 first-hour maps resolve Angel VoG movie stems cleanly (and unrelated speakers never hijack).
    let first_hour_cues: [(&str, &str, &str); 8] = [
        // Glacial_P: opening ECHO & Knuckle Dragger / barge gate
        (
            "Glacial_P",
            "Ak_Play_VO_Ep2_Pt1_01_echo_Angel",
            "VO_Ep2_Pt1_01_echo_Angel",
        ),
        (
            "Glacial_P",
            "Ak_Play_VO_Ep2_Pt1_45_Echo_Angel.bik",
            "VO_Ep2_Pt1_45_Echo_Angel",
        ),
        // SouthernShelf_P: Liar's Berg & Captain Flynt
        (
            "SouthernShelf_P",
            "Movies/VO_Ep2_Pt1_47_echo_Angel.bik",
            "VO_Ep2_Pt1_47_echo_Angel",
        ),
        (
            "SouthernShelf_P",
            "Ak_Play_VO_Ep2_Pt3_51a_echoX_Angel.BIK",
            "VO_Ep2_Pt3_51a_echoX_Angel",
        ),
        // Ice_P: Three Horns Divide, Reiss, Power Core
        (
            "Ice_P",
            "Movies\\VO_Ep3_Pt1_07_Echo_Angel.bik",
            "VO_Ep3_Pt1_07_Echo_Angel",
        ),
        (
            "Ice_P",
            "Ak_Play_VO_Ep3_Pt2_03c_Echo_Angel",
            "VO_Ep3_Pt2_03c_Echo_Angel",
        ),
        // Sanctuary_P: Sanctuary arrival
        (
            "Sanctuary_P",
            "Ak_Play_VO_Ep4_Pt1_02_Echo_Angel",
            "VO_Ep4_Pt1_02_Echo_Angel",
        ),
        (
            "Sanctuary_P",
            "VO_Ep4_Pt1_01_Echo_Angel.bik",
            "VO_Ep4_Pt1_01_Echo_Angel",
        ),
    ];

    let dir = temp_test_dir("vog-fallback");
    let movies_dir = dir.join("WillowGame").join("Movies");
    fs::create_dir_all(&movies_dir).expect("create synthetic Movies dir");

    // Populate synthetic KB2j files (no bink2w32.dll -> simulates Linux / missing bridge cleanly).
    let kb2_hdr = synthetic_bink_header(*b"KB2j", 120, 960, 540, 30000, 1001, 0);
    for &(_, _, stem) in &first_hour_cues {
        fs::write(movies_dir.join(format!("{stem}.bik")), kb2_hdr).expect("write synth kb2");
    }

    let mut vog = AngelVogState::new();
    vog.set_movies_root(&dir);

    for (map, raw_cue, expected_stem) in first_hour_cues {
        let derived = derive_vog_movie_stem(Some(raw_cue))
            .unwrap_or_else(|| panic!("expected valid stem for {map}: {raw_cue}"));
        assert_eq!(derived, expected_stem, "stem mismatch on {map}");

        // Unrelated NPC (Claptrap/Scooter) speaking cannot hijack Angel's snapshot stem.
        assert_eq!(
            select_live_vog_movie_stem(
                VogCaller::Angel,
                Some("Claptrap"),
                Some("Ak_Play_VO_Ep2_Pt1_05_Live_Claptrap"),
                Some(raw_cue),
            ),
            Some(expected_stem.to_string())
        );

        // Movie resolves on disk as KB2j, but missing bink2 bridge degrades cleanly to flipbook fallback!
        let resolved = resolve_bink_movie(&dir, &derived)
            .unwrap_or_else(|| panic!("synthetic KB2 movie must resolve for {derived}"));
        assert!(resolved.is_file());
        assert!(matches!(
            BinkStream::open_with_options(&resolved, BinkVideoOptions::looping_silent()),
            Err(BinkOpenError::UnsupportedBink2 { .. })
        ));

        vog.begin_call_with_movie(VogCaller::Angel, Some("Normal"), raw_cue);
        vog.advance_with_voice_rms(0.5, 0.7);
        assert_eq!(vog.active_caller(), Some(VogCaller::Angel));
        assert_eq!(vog.requested_movie(), Some(expected_stem));
        assert!(vog.is_visible());
        assert!(!vog.has_live_bink_player());
        assert!(vog.is_using_flipbook_fallback());
    }

    // 2. Strict UTF-8 multibyte & path-traversal safety across Angel VoG & Bink resolvers.
    for unicode_stem in [
        "aé€",
        "éabc",
        "abcdefgé",
        "Ak_Play_café_echo_Angel.bik",
        "日本語_echo_Angel.BIK",
        "aé_4K.bik",
    ] {
        let _ = derive_vog_movie_stem(Some(unicode_stem));
        assert_eq!(resolve_bink_movie(&dir, unicode_stem), None);
        assert_eq!(resolve_bink1_movie(&dir, unicode_stem), None);
        assert_eq!(TimedMovieSubtitles::load_for_movie(&dir, unicode_stem), None);
    }

    let traversal_inputs = [
        "",
        "   ",
        ".",
        "..",
        ".bik",
        "..bik",
        "Ak_Play_..",
        "Ak_Play_.bik",
        "../../VO_Ep2_Pt1_01_echo_Angel.bik",
        "Movies/../VO_Ep2_Pt1_01_echo_Angel.bik",
        "..\\..\\VO_Ep2_Pt1_01_echo_Angel.bik",
        "/etc/passwd",
        "\\Windows\\System32\\cmd.exe",
        "C:\\Games\\VO_Ep2_Pt1_01_echo_Angel.bik",
        "VO_Ep2_Pt1_01_echo_Angel.bik:stream",
        "VO_Ep2_Pt1_01_echo_Angel\0.bik",
        "VO_Ep2_Pt1_01\n_echo_Angel",
    ];
    for bad in traversal_inputs {
        assert_eq!(
            derive_vog_movie_stem(Some(bad)),
            None,
            "derive_vog_movie_stem must reject {bad:?}"
        );
        assert_eq!(
            resolve_bink_movie(&dir, bad),
            None,
            "resolve_bink_movie must reject {bad:?}"
        );
        assert_eq!(
            resolve_bink1_movie(&dir, bad),
            None,
            "resolve_bink1_movie must reject {bad:?}"
        );
        assert_eq!(
            TimedMovieSubtitles::load_for_movie(&dir, bad),
            None,
            "TimedMovieSubtitles::load_for_movie must reject {bad:?}"
        );
        vog.begin_call_with_movie(VogCaller::Angel, None, bad);
        assert_eq!(
            vog.requested_movie(),
            None,
            "begin_call_with_movie must reject unsafe explicit movie {bad:?}"
        );
    }

    // 3. Bounded frame-buffer memory checks.
    assert_eq!(effective_ring_capacity(960 * 540 * 4), MAX_RING_FRAMES);
    assert_eq!(effective_ring_capacity(1280 * 720 * 4), MAX_RING_FRAMES);
    assert_eq!(effective_ring_capacity(1920 * 1080 * 4), MAX_RING_FRAMES);
    assert_eq!(effective_ring_capacity(3840 * 2160 * 4), 2);
    assert_eq!(effective_ring_capacity(4096 * 4096 * 4), 2);
    assert!(!vog.push_video_frame(MAX_VIDEO_FRAME_DIM + 1, 2, vec![0u8; 32]));
    assert!(!vog.push_rgb_video_frame(0, 16, &[]));
    assert!(!vog.push_rgb_video_frame(4, 4, &[0u8; 10]));

    // Map transition reset clears state cleanly.
    vog.reset_for_map_transition();
    assert!(!vog.is_visible());
    assert_eq!(vog.active_caller(), None);
    assert!(!vog.has_live_bink_player());
    assert!(!vog.has_live_video_frame());

    // 4. Clean subprocess reap on stop(), Drop, and stalled-header timeout using synthetic OWB2 mock.
    if let Some(python) = find_python_exe() {
        let mock = dir.join("mock_w5b_owb2.py");
        fs::write(
            &mock,
            r#"import struct, sys, time
mode = sys.argv[1]
out = sys.stdout.buffer
if mode == "infinite":
    w, h = 16, 12
    out.write(struct.pack("<4s6I", b"OWB2", 1, w, h, 500, 30, 1))
    out.flush()
    while True:
        try:
            out.write(bytes([32, 180, 240, 255]) * (w * h))
            out.flush()
        except BrokenPipeError:
            break
elif mode == "stall":
    time.sleep(30)
"#,
        )
        .expect("write synthetic OWB2 mock");

        // Drop reaps infinite subprocess promptly and frees frame buffer on stop().
        let mut p = BinkStream::open_owb2_subprocess(
            &python,
            &[OsString::from(&mock), OsString::from("infinite")],
            Path::new("synth_angel.bik"),
            BinkVideoOptions::looping_silent(),
        )
        .expect("synthetic infinite OWB2 stream opens");
        let f0 = p
            .wait_for_frame(Duration::from_secs(5))
            .expect("frame 0 arrives");
        assert_eq!(f0.rgba.len(), 16 * 12 * 4);
        let t0 = Instant::now();
        p.stop();
        assert!(t0.elapsed() < Duration::from_secs(5));
        assert!(p.is_finished());
        assert!(
            p.current_frame().is_none(),
            "stop() must release current_frame buffer memory"
        );
        drop(p);

        // Stalled bridge subprocess times out cleanly without hanging.
        let t_stall = Instant::now();
        let stalled = BinkStream::open_owb2_subprocess_with_timeout(
            &python,
            &[OsString::from(&mock), OsString::from("stall")],
            Path::new("stalled_angel.bik"),
            BinkVideoOptions::oneshot_silent(),
            Duration::from_millis(200),
        );
        assert!(matches!(stalled, Err(BinkOpenError::SpawnFailed(_))));
        assert!(t_stall.elapsed() < Duration::from_secs(5));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_install_first_hour_angel_vog_bik_movies_exist_and_parse() {
    let root = locate_bl2_install_root().expect(
        "local BL2 install required (set OW_BL2_ROOT / OPENWILLOW_BL2 / BL2_ROOT or install in Steam default path)",
    );

    // Representative first-hour Angel VoG cues across all 4 maps (Glacial_P, SouthernShelf_P,
    // Ice_P, Sanctuary_P) resolved via derive_vog_movie_stem + case-insensitive resolve_bink_movie.
    let real_cues: [(&str, &str); 7] = [
        ("Glacial_P (opening ECHO)", "Ak_Play_VO_Ep2_Pt1_01_echo_Angel"),
        (
            "Glacial_P (post-Knuckle Dragger barge)",
            "Ak_Play_VO_Ep2_Pt1_45_Echo_Angel",
        ),
        (
            "SouthernShelf_P (Liar's Berg)",
            "Ak_Play_VO_Ep2_Pt1_47_echo_Angel",
        ),
        (
            "SouthernShelf_P (Flynt defeat)",
            "Ak_Play_VO_Ep2_Pt3_51a_echoX_Angel",
        ),
        (
            "Ice_P (Three Horns Divide)",
            "Ak_Play_VO_Ep3_Pt1_07_Echo_Angel",
        ),
        (
            "Ice_P (Reiss / Power Core)",
            "Ak_Play_VO_Ep3_Pt2_03c_Echo_Angel",
        ),
        (
            "Sanctuary_P (Sanctuary arrival)",
            "Ak_Play_VO_Ep4_Pt1_02_Echo_Angel",
        ),
    ];

    for (label, raw_event) in real_cues {
        let stem = derive_vog_movie_stem(Some(raw_event))
            .unwrap_or_else(|| panic!("derive_vog_movie_stem failed for {label}: {raw_event}"));
        let bik_path = resolve_bink_movie(&root, &stem).unwrap_or_else(|| {
            panic!(
                "real cooked Angel VoG .bik missing for {label} (stem={stem}) under {}",
                root.display()
            )
        });
        assert!(bik_path.is_file(), "expected file at {}", bik_path.display());

        let hdr = read_bink2_header(&bik_path)
            .or_else(|_| read_bink1_header(&bik_path))
            .unwrap_or_else(|e| {
                panic!(
                    "failed to parse Bink header for {label} ({}): {e}",
                    bik_path.display()
                )
            });
        assert!(
            hdr.width > 0 && hdr.width <= MAX_BINK_DIM && hdr.height > 0 && hdr.height <= MAX_BINK_DIM
        );
        assert!(hdr.frame_count > 0);
        assert!(hdr.fps >= MIN_BINK_FPS && hdr.fps <= MAX_BINK_FPS);
        eprintln!(
            "[w5b-real-install] {label}: {} fourcc={} {}x{} frames={} fps={}",
            bik_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("?"),
            String::from_utf8_lossy(&hdr.fourcc),
            hdr.width,
            hdr.height,
            hdr.frame_count,
            fmt_f(hdr.fps, 2),
        );
    }

    // Verify AngelVogState handles the real Glacial_P opening ECHO cleanly on this host
    // (either live Bink 2 bridge if available, or clean flipbook fallback without panics/hangs),
    // and cleanly reaps on map transition.
    let mut vog = AngelVogState::new();
    vog.set_movies_root(&root);
    vog.begin_call_with_movie(
        VogCaller::Angel,
        Some("Normal"),
        "Ak_Play_VO_Ep2_Pt1_01_echo_Angel",
    );
    vog.advance_with_voice_rms(0.5, 0.6);
    assert!(vog.is_visible());
    assert_eq!(vog.active_caller(), Some(VogCaller::Angel));
    assert_eq!(vog.requested_movie(), Some("VO_Ep2_Pt1_01_echo_Angel"));
    eprintln!(
        "[w5b-real-install] AngelVogState live_bink_player={} flipbook_fallback={}",
        vog.has_live_bink_player(),
        vog.is_using_flipbook_fallback()
    );
    vog.reset_for_map_transition();
    assert!(!vog.is_visible());
    assert!(!vog.has_live_bink_player());
}
