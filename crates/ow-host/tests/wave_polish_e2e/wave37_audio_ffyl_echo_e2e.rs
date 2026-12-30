//! Wave 37: Non-blocking `FfylHeartbeat` background pre-warm & deduped ECHO `StatusMenu`
//! open/close audio edge helper tests.
//!
//! AI-assisted (Antigravity / Gemini Helium). Lane `lane/swarm-w37-audio-ffyl-echo`.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ow_assets::wwise::{HIRC_ACTION, HIRC_ACTION_PLAY, HIRC_EVENT, HIRC_SOUND, fnv1_32};
use ow_core::install::cooked_or_join;
use ow_host::audio::cues::{
    EchoMenuAudioEdgeTracker, FfylPrewarmState, PlayAudioBridge, PlayAudioCue, cue_switches,
};
use ow_host::audio::MAX_CACHED_CLIP_BYTES;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempPckDir(PathBuf);

impl TempPckDir {
    fn new(tag: &str, entries: &[(&str, &[i16])]) -> Result<Self, String> {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "ow-host-w37-audio-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).map_err(|e| format!("create_dir_all failed: {e}"))?;
        let pck = build_synthetic_audio_banks_pck(entries);
        fs::write(dir.join("Audio_Banks.pck"), pck)
            .map_err(|e| format!("write Audio_Banks.pck failed: {e}"))?;
        Ok(Self(dir))
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempPckDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn synth_pcm16_wav(samples_i16: &[i16]) -> Vec<u8> {
    let rate = 48_000u32;
    let mut fmt_body = Vec::with_capacity(16);
    fmt_body.extend_from_slice(&1u16.to_le_bytes()); // PCM
    fmt_body.extend_from_slice(&1u16.to_le_bytes()); // mono
    fmt_body.extend_from_slice(&rate.to_le_bytes());
    fmt_body.extend_from_slice(&(rate * 2).to_le_bytes());
    fmt_body.extend_from_slice(&2u16.to_le_bytes());
    fmt_body.extend_from_slice(&16u16.to_le_bytes());

    let mut data_body = Vec::with_capacity(samples_i16.len() * 2);
    for &s in samples_i16 {
        data_body.extend_from_slice(&s.to_le_bytes());
    }

    let mut wave = Vec::with_capacity(4 + 8 + fmt_body.len() + 8 + data_body.len());
    wave.extend_from_slice(b"WAVE");
    wave.extend_from_slice(b"fmt ");
    wave.extend_from_slice(&(fmt_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&fmt_body);
    wave.extend_from_slice(b"data");
    wave.extend_from_slice(&(data_body.len() as u32).to_le_bytes());
    wave.extend_from_slice(&data_body);

    let mut riff = Vec::with_capacity(8 + wave.len());
    riff.extend_from_slice(b"RIFF");
    riff.extend_from_slice(&(wave.len() as u32).to_le_bytes());
    riff.extend_from_slice(&wave);
    riff
}

fn build_synthetic_audio_banks_pck(entries: &[(&str, &[i16])]) -> Vec<u8> {
    let bank_id = fnv1_32("Synth_W37_Audio_Bank");
    let chunk = |tag: &[u8; 4], payload: &[u8]| {
        let mut c = Vec::with_capacity(8 + payload.len());
        c.extend_from_slice(tag);
        c.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        c.extend_from_slice(payload);
        c
    };

    let mut bkhd = Vec::new();
    bkhd.extend_from_slice(&62u32.to_le_bytes());
    bkhd.extend_from_slice(&bank_id.to_le_bytes());

    let mut didx = Vec::new();
    let mut data = Vec::new();
    let mut hirc_bodies = Vec::new();
    let mut hirc_count = 0u32;

    for (idx, &(ev_name, pcm)) in entries.iter().enumerate() {
        let source_id = 37_100u32 + idx as u32;
        let sound_id = 371_000u32 + idx as u32;
        let action_id = 372_000u32 + idx as u32;
        let wav = synth_pcm16_wav(pcm);
        let offset = data.len() as u32;
        data.extend_from_slice(&wav);
        didx.extend_from_slice(&source_id.to_le_bytes());
        didx.extend_from_slice(&offset.to_le_bytes());
        didx.extend_from_slice(&(wav.len() as u32).to_le_bytes());

        hirc_bodies.push(HIRC_SOUND);
        hirc_bodies.extend_from_slice(&16u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&0x0001_0001u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&0u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&source_id.to_le_bytes());

        hirc_bodies.push(HIRC_ACTION);
        hirc_bodies.extend_from_slice(&17u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&HIRC_ACTION_PLAY.to_le_bytes());
        hirc_bodies.extend_from_slice(&sound_id.to_le_bytes());
        hirc_bodies.extend_from_slice(&[0, 0, 4]);
        hirc_bodies.extend_from_slice(&bank_id.to_le_bytes());

        hirc_bodies.push(HIRC_EVENT);
        hirc_bodies.extend_from_slice(&12u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&fnv1_32(ev_name).to_le_bytes());
        hirc_bodies.extend_from_slice(&1u32.to_le_bytes());
        hirc_bodies.extend_from_slice(&action_id.to_le_bytes());
        hirc_count += 3;
    }

    let mut hirc = Vec::with_capacity(4 + hirc_bodies.len());
    hirc.extend_from_slice(&hirc_count.to_le_bytes());
    hirc.extend_from_slice(&hirc_bodies);

    let mut bnk = Vec::new();
    bnk.extend_from_slice(&chunk(b"BKHD", &bkhd));
    bnk.extend_from_slice(&chunk(b"DIDX", &didx));
    bnk.extend_from_slice(&chunk(b"DATA", &data));
    bnk.extend_from_slice(&chunk(b"HIRC", &hirc));

    let header_size = 20 + 4 + 24 + 4 + 4u32;
    let data_offset = 8 + header_size;
    let mut pck = Vec::new();
    pck.extend_from_slice(b"AKPK");
    pck.extend_from_slice(&header_size.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&24u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&4u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&bank_id.to_le_bytes());
    pck.extend_from_slice(&1u32.to_le_bytes());
    pck.extend_from_slice(&(bnk.len() as u32).to_le_bytes());
    pck.extend_from_slice(&data_offset.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&0u32.to_le_bytes());
    pck.extend_from_slice(&bnk);
    pck
}

#[test]
fn echo_menu_audio_edge_tracker_dedups_tabs_and_resets() {
    let mut tracker = EchoMenuAudioEdgeTracker::new();
    assert!(!tracker.is_open());
    assert_eq!(tracker.update(false), None);
    assert_eq!(tracker.sync_open(false), None);

    // First open edge (`false -> true`).
    assert_eq!(tracker.update(true), Some(PlayAudioCue::EchoOpen));
    assert!(tracker.is_open());

    // Cycling ECHO tabs (`Tab` / `I` / `K` / `M` / `L` / `B`) keeps `is_open == true` -> no duplicate open.
    for _ in 0..6 {
        assert_eq!(tracker.update(true), None);
        assert!(tracker.is_open());
    }

    // Close edge (`true -> false`).
    assert_eq!(tracker.update(false), Some(PlayAudioCue::EchoClose));
    assert!(!tracker.is_open());

    // Double close (`false -> false`) is a no-op.
    assert_eq!(tracker.update(false), None);
    assert_eq!(tracker.sync_open(false), None);

    // Re-open, then reset on map travel/reload (must NOT emit a close sound).
    assert_eq!(tracker.sync_open(true), Some(PlayAudioCue::EchoOpen));
    assert!(tracker.is_open());
    tracker.reset();
    assert!(!tracker.is_open());
    assert_eq!(tracker.update(false), None);
    assert_eq!(tracker.update(true), Some(PlayAudioCue::EchoOpen));
}

#[test]
fn play_audio_bridge_echo_status_menu_transition_triggers_and_dedups() -> Result<(), String> {
    let dir = TempPckDir::new(
        "echo-edge",
        &[
            ("Play_UI_BackMenu_Open_Main", &[12_000, -12_000, 12_000, -12_000]),
            ("Play_UI_BackMenu_Close_Main", &[9_000, -9_000, 9_000, -9_000]),
        ],
    )?;
    let mut bridge = PlayAudioBridge::new_headless(Some(dir.path()), 48_000, "Glacial_P");
    assert!(!bridge.echo_menu_edge_tracker().is_open());
    assert_eq!(bridge.play_echo_status_menu_transition(false), None);
    assert_eq!(bridge.stats().total_triggered, 0);

    // Open fires once.
    assert_eq!(
        bridge.play_echo_status_menu_transition(true),
        Some(PlayAudioCue::EchoOpen)
    );
    assert!(bridge.echo_menu_edge_tracker().is_open());
    assert_eq!(
        bridge.last_triggered_event(),
        Some("Ak_Play_UI_BackMenu_Open_Main")
    );
    assert_eq!(bridge.stats().total_triggered, 1);

    // Staying open across tab switches emits nothing and triggers no extra voices.
    for _ in 0..6 {
        assert_eq!(bridge.play_echo_status_menu_transition(true), None);
    }
    assert_eq!(bridge.stats().total_triggered, 1);

    // Close fires once.
    assert_eq!(
        bridge.play_echo_status_menu_transition(false),
        Some(PlayAudioCue::EchoClose)
    );
    assert!(!bridge.echo_menu_edge_tracker().is_open());
    assert_eq!(
        bridge.last_triggered_event(),
        Some("Ak_Play_UI_BackMenu_Close_Main")
    );
    assert_eq!(bridge.stats().total_triggered, 2);

    // Double close is a no-op.
    assert_eq!(bridge.play_echo_status_menu_transition(false), None);
    assert_eq!(bridge.stats().total_triggered, 2);

    // Map travel reset clears open state silently.
    assert_eq!(
        bridge.play_echo_status_menu_transition(true),
        Some(PlayAudioCue::EchoOpen)
    );
    assert_eq!(bridge.stats().total_triggered, 3);
    bridge.reset_echo_status_menu_audio_state();
    assert!(!bridge.echo_menu_edge_tracker().is_open());
    assert_eq!(bridge.play_echo_status_menu_transition(false), None);
    assert_eq!(bridge.stats().total_triggered, 3);
    assert_eq!(bridge.sync_echo_status_menu_open(true), Some(PlayAudioCue::EchoOpen));
    Ok(())
}

#[test]
fn ffyl_heartbeat_async_prewarm_noop_without_store() {
    let mut bridge = PlayAudioBridge::new_headless(None, 48_000, "Glacial_P");
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);
    assert!(bridge.is_ffyl_heartbeat_prewarm_worker_finished());
    assert!(!bridge.prewarm_ffyl_heartbeat_async());
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);
    assert_eq!(bridge.drain_ffyl_heartbeat_prewarm(), FfylPrewarmState::Idle);
}

#[test]
fn ffyl_heartbeat_async_prewarm_non_blocking_idempotent_and_fallback() -> Result<(), String> {
    let synth_pcm = [14_000i16, -14_000, 10_000, -10_000, 6_000, -6_000, 2_000, -2_000];
    let dir = TempPckDir::new("ffyl-prewarm", &[("Play_FX_Player_Down_State", &synth_pcm)])?;
    let mut bridge = PlayAudioBridge::new_headless(Some(dir.path()), 48_000, "Glacial_P");
    let switches = cue_switches(PlayAudioCue::FfylHeartbeat);

    assert_eq!(bridge.engine().cached_clip_count(), 0);
    assert_eq!(bridge.ffyl_heartbeat_prewarm_state(), FfylPrewarmState::Idle);

    // Kick off non-blocking background pre-warm.
    let t0 = Instant::now();
    assert!(bridge.prewarm_ffyl_heartbeat_async());
    let spawn_elapsed = t0.elapsed();
    assert!(
        spawn_elapsed < Duration::from_millis(500),
        "prewarm_ffyl_heartbeat_async took too long to return: {spawn_elapsed:?}"
    );

    // Idempotent: repeat call while in flight must NOT spawn a duplicate thread.
    assert!(!bridge.prewarm_ffyl_heartbeat_async());

    // Triggering FFYL immediately (whether still InFlight fallback or already decoded) never blocks or panics.
    assert!(bridge.trigger(PlayAudioCue::FfylHeartbeat));

    // Wait boundedly for background worker to settle and drain into `AudioEngine`'s bounded clip cache.
    let deadline = Instant::now() + Duration::from_secs(10);
    while bridge.ffyl_heartbeat_prewarm_state() == FfylPrewarmState::InFlight
        && Instant::now() < deadline
    {
        let _ = bridge.poll_async_decodes();
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(
        bridge.ffyl_heartbeat_prewarm_state(),
        FfylPrewarmState::Ready,
        "expected FfylHeartbeat background pre-warm to settle Ready within 10 s"
    );
    assert!(bridge.is_ffyl_heartbeat_prewarm_worker_finished());
    assert_eq!(bridge.engine().cached_clip_count(), 1);
    assert!(bridge.engine().cached_clip_bytes() > 0);
    assert!(bridge.engine().cached_clip_bytes() <= MAX_CACHED_CLIP_BYTES);
    assert!(
        bridge
            .engine()
            .is_event_prewarmed("Ak_Play_FX_Player_Down_State", switches)
    );
    assert_eq!(
        bridge.resolved_event_name(PlayAudioCue::FfylHeartbeat),
        Some("Ak_Play_FX_Player_Down_State")
    );

    // Idempotent after reaching Ready.
    assert!(!bridge.prewarm_ffyl_heartbeat_async());

    // Repeat trigger hits the real cached Wwise clip with zero pending async decodes.
    bridge.reset_cue_cooldowns();
    assert!(bridge.trigger(PlayAudioCue::FfylHeartbeat));
    assert_eq!(
        bridge.last_triggered_event(),
        Some("Ak_Play_FX_Player_Down_State")
    );
    assert_eq!(bridge.engine().pending_async_decode_count(), 0);
    Ok(())
}

#[test]
fn ffyl_heartbeat_async_prewarm_unavailable_when_event_missing() -> Result<(), String> {
    let dir = TempPckDir::new("ffyl-missing", &[("Play_UI_Click", &[8_000, -8_000])])?;
    let mut bridge = PlayAudioBridge::new_headless(Some(dir.path()), 48_000, "Glacial_P");
    assert!(bridge.prewarm_ffyl_heartbeat_async());
    assert!(!bridge.prewarm_ffyl_heartbeat_async());

    let deadline = Instant::now() + Duration::from_secs(10);
    while bridge.ffyl_heartbeat_prewarm_state() == FfylPrewarmState::InFlight
        && Instant::now() < deadline
    {
        let _ = bridge.poll_async_decodes();
        std::thread::sleep(Duration::from_millis(5));
    }

    assert_eq!(
        bridge.ffyl_heartbeat_prewarm_state(),
        FfylPrewarmState::Unavailable
    );
    assert!(bridge.is_ffyl_heartbeat_prewarm_worker_finished());
    assert!(!bridge.prewarm_ffyl_heartbeat_async());
    Ok(())
}

#[test]
fn ffyl_heartbeat_async_prewarm_drop_while_in_flight_is_clean() -> Result<(), String> {
    let synth_pcm = [10_000i16; 256];
    let dir = TempPckDir::new("ffyl-drop", &[("Play_FX_Player_Down_State", &synth_pcm)])?;
    let mut bridge = PlayAudioBridge::new_headless(Some(dir.path()), 48_000, "Glacial_P");
    assert!(bridge.prewarm_ffyl_heartbeat_async());
    drop(bridge);
    Ok(())
}

#[test]
#[ignore = "requires local BL2 install"]
fn real_bl2_ffyl_heartbeat_async_prewarm_non_blocking() -> Result<(), String> {
    let root = std::env::var_os("OPENWILLOW_BL2")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let cooked = cooked_or_join(&root)
        .map_err(|e| format!("BL2 cooked dir lookup failed under {}: {e}", root.display()))?;
    if !cooked.is_dir() {
        return Err(format!("BL2 cooked dir missing: {}", cooked.display()));
    }

    let mut bridge = PlayAudioBridge::new_headless(Some(&cooked), 48_000, "Glacial_P");
    let switches = cue_switches(PlayAudioCue::FfylHeartbeat);
    assert!(
        !bridge
            .engine()
            .is_event_prewarmed("Ak_Play_FX_Player_Down_State", switches),
        "FfylHeartbeat must remain excluded from synchronous startup pre-warm"
    );

    let spawn_t0 = Instant::now();
    assert!(bridge.prewarm_ffyl_heartbeat_async());
    let spawn_ms = spawn_t0.elapsed().as_secs_f64() * 1_000.0;
    assert!(
        spawn_ms < 500.0,
        "prewarm_ffyl_heartbeat_async blocked main thread for {} ms",
        ow_core::fmt::fmt_f(spawn_ms, 2)
    );
    assert!(!bridge.prewarm_ffyl_heartbeat_async());

    // Exercise graceful non-blocking fallback if FFYL fires immediately before decode settles.
    let trig_t0 = Instant::now();
    let triggered_immediately = bridge.trigger(PlayAudioCue::FfylHeartbeat);
    let trig_ms = trig_t0.elapsed().as_secs_f64() * 1_000.0;
    assert!(triggered_immediately);
    assert!(
        trig_ms < 200.0,
        "first FfylHeartbeat trigger blocked main thread for {} ms",
        ow_core::fmt::fmt_f(trig_ms, 2)
    );
    let first_event = bridge.last_triggered_event();

    let deadline = Instant::now() + Duration::from_secs(30);
    while bridge.ffyl_heartbeat_prewarm_state() == FfylPrewarmState::InFlight
        && Instant::now() < deadline
    {
        let _ = bridge.poll_async_decodes();
        std::thread::sleep(Duration::from_millis(10));
    }
    let total_ms = spawn_t0.elapsed().as_secs_f64() * 1_000.0;

    assert_eq!(
        bridge.ffyl_heartbeat_prewarm_state(),
        FfylPrewarmState::Ready,
        "expected real BL2 FfylHeartbeat pre-warm Ready within 30 s"
    );
    assert!(bridge.is_ffyl_heartbeat_prewarm_worker_finished());
    assert!(
        bridge
            .engine()
            .is_event_prewarmed("Ak_Play_FX_Player_Down_State", switches)
    );
    assert_eq!(
        bridge.resolved_event_name(PlayAudioCue::FfylHeartbeat),
        Some("Ak_Play_FX_Player_Down_State")
    );
    assert!(bridge.engine().cached_clip_bytes() <= MAX_CACHED_CLIP_BYTES);

    bridge.reset_cue_cooldowns();
    assert!(bridge.trigger(PlayAudioCue::FfylHeartbeat));
    assert_eq!(
        bridge.last_triggered_event(),
        Some("Ak_Play_FX_Player_Down_State")
    );
    assert_eq!(bridge.engine().pending_async_decode_count(), 0);

    eprintln!(
        "W37-FFYL-PREWARM-OK | spawn={}ms | first_trig={}ms ({first_event:?}) | total={}ms | cached_clips={} | cached_bytes={}",
        ow_core::fmt::fmt_f(spawn_ms, 2),
        ow_core::fmt::fmt_f(trig_ms, 2),
        ow_core::fmt::fmt_f(total_ms, 1),
        bridge.engine().cached_clip_count(),
        bridge.engine().cached_clip_bytes()
    );
    Ok(())
}
