//! Saves: the `PlayerSaveGame` model, load order, save triggers (lane W7-SAVE), PC `.sav`
//! importer (`bl2_sav`, lane PHASE-C2), and early-game campaign progression persistence
//! (`campaign`, lane STORY-D1). The native BL2 `.sav` writer format waits on maintainer decision
//! D9. Nothing in `src/` to port.
//!
//! Engine-agnostic gameplay rules. Each rule keeps the evidence label it has in `docs/verification/` (verified
//! how, or UNVERIFIED); porting a rule does not change what is known about it.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon) for lane STORY-D1 additions (`campaign` export,
//! backwards-compatible `PlayerSaveGame.campaign` extension, and integration tests).

pub mod bl2_sav;
pub mod campaign;
pub mod model;
pub mod profile;

pub use campaign::{
    CampaignChapter, CampaignCodecError, CampaignSaveState, MissionSaveRecord, MissionSaveStatus,
    decode_campaign_kv, encode_campaign_kv, normalize_first_hour_map_stem,
    resolve_first_hour_map_from_station_or_map,
};
pub use model::{
    LoadRecovery, PlayerSaveGame, SaveError, backup_path, decode_host_session,
    load_with_backup_fallback, read_host_session_file,
    read_host_session_file_with_backup_fallback, write_host_session_file,
};
pub use profile::{
    MAX_COSMETIC_ID_LEN, MAX_GOLDEN_KEYS, MAX_PROFILE_BYTES, MAX_PROFILE_OPTION_ENTRIES,
    MAX_PROFILE_OPTION_KEY_LEN, MAX_PROFILE_OPTION_VAL_LEN, MAX_UNLOCKED_COSMETICS,
    PROFILE_BADASS_STAT_COUNT, PROFILE_MAGIC, PROFILE_OPTIONS_SECTION_MAGIC,
    PROFILE_OPTIONS_SECTION_VERSION, PROFILE_VERSION, PlayerProfile, ProfileMigrationReport,
    ProfileSyncReport, SECRET_STASH_SLOTS, decode_profile, decode_profile_with_migration,
    encode_profile, read_profile_file, read_profile_file_with_backup_fallback,
    reconcile_profile_and_save, validate_profile_sync, write_profile_file,
};

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use crate::campaign::{
        CampaignChapter, CampaignCodecError, CampaignSaveState, FLAG_BOOM_BEWM_DEFEATED,
        FLAG_CAPTAIN_FLYNT_DEFEATED, FLAG_CLAPTRAP_EYE_RETURNED, FLAG_FIRST_GUN_LOOTED,
        FLAG_HUD_BOOTED, FLAG_KNUCKLE_DRAGGER_DEFEATED, FLAG_LIARS_BERG_POWER_ON,
        FLAG_SANCTUARY_POWER_CORE_INSTALLED, MAX_CAMPAIGN_KV_BYTES, MissionSaveStatus,
        decode_campaign_kv, encode_campaign_kv,
    };
    use crate::model::{
        CAMPAIGN_SECTION_MAGIC, HOST_SESSION_MAGIC, HOST_SESSION_VERSION, PlayerSaveGame,
        SaveError, crc32_ieee, decode_host_session, read_host_session_file,
        write_host_session_file,
    };

    static LIB_TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn resign_owsv_with_payload(payload: &[u8]) -> Vec<u8> {
        let mut buf = Vec::with_capacity(8 + payload.len() + 4);
        buf.extend_from_slice(&HOST_SESSION_MAGIC);
        buf.extend_from_slice(&HOST_SESSION_VERSION.to_le_bytes());
        buf.extend_from_slice(payload);
        let crc = crc32_ieee(&buf);
        buf.extend_from_slice(&crc.to_le_bytes());
        buf
    }

    #[test]
    fn host_save_campaign_full_round_trip_memory_and_disk() {
        let mut save = PlayerSaveGame::new(4);
        save.character.character_class = "Synth_Class_Siren".to_owned();
        save.character.character_name = "Synth_Maya".to_owned();
        save.character.level = 8;
        save.character.experience = 9_400;
        save.wallet.money = 1_250;
        save.world.last_map_name = "Sanctuary_P".to_owned();

        let mut campaign = CampaignSaveState::new_game_opening();
        campaign.new_game_intro_completed = true;
        campaign.mark_story_flag(FLAG_HUD_BOOTED);
        campaign.mark_story_flag(FLAG_FIRST_GUN_LOOTED);
        campaign.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED);
        campaign.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED);
        campaign.mark_story_flag(FLAG_LIARS_BERG_POWER_ON);
        campaign.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED);
        campaign.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED);
        campaign.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED);

        campaign.record_zone_visit("Synth_Windshear_Waste");
        campaign.record_zone_visit("Synth_Southern_Shelf");
        campaign.record_zone_visit("Synth_Three_Horns_Divide");
        campaign.record_zone_visit("Synth_Sanctuary");

        campaign.unlock_fast_travel("Station_LiarsBerg");
        campaign.unlock_fast_travel("Station_ThreeHornsDivide");
        campaign.unlock_fast_travel("Station_Sanctuary");

        campaign.record_boss_intro_shown("knuckle_dragger");
        campaign.record_boss_defeated("knuckle_dragger");
        campaign.record_boss_intro_shown("boom_bewm");
        campaign.record_boss_defeated("boom_bewm");
        campaign.record_boss_intro_shown("captain_flynt");
        campaign.record_boss_defeated("captain_flynt");

        campaign.advance_mission_objective("my_first_gun", "open_cabinet", 1, 1);
        campaign.complete_mission("my_first_gun");
        campaign.start_mission("road_to_sanctuary", true);
        campaign.advance_mission_objective("road_to_sanctuary", "install_power_core", 1, 1);
        campaign.mark_mission_ready_to_turn_in("road_to_sanctuary");
        campaign.set_chapter_and_map(
            CampaignChapter::Sanctuary,
            "Sanctuary_P",
            Some("Spawn_Sanctuary_Entry"),
        );

        save.campaign = campaign;

        // In-memory encode/decode round-trip.
        let bytes_a = save.encode_host_session().expect("encode host save");
        let bytes_b = save.encode_host_session().expect("encode deterministically");
        assert_eq!(bytes_a, bytes_b);

        let mut decoded = decode_host_session(&bytes_a).expect("decode host save");
        assert_eq!(decoded, save);
        assert_eq!(decoded.campaign.chapter, CampaignChapter::Sanctuary);
        assert_eq!(
            decoded.campaign.mission_status("road_to_sanctuary"),
            MissionSaveStatus::ReadyToTurnIn
        );
        assert_eq!(
            decoded.campaign.mission_status("my_first_gun"),
            MissionSaveStatus::Completed
        );
        assert!(!decoded.campaign.record_zone_visit("Synth_Sanctuary"));
        assert!(!decoded.campaign.record_boss_intro_shown("captain_flynt"));

        // On-disk atomic write/read round-trip.
        let dir = std::env::temp_dir().join(format!(
            "ow_save_campaign_test_{}_{}",
            std::process::id(),
            LIB_TEST_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let path = dir.join("slot_04.owsv");
        write_host_session_file(&path, &save).expect("write save file");
        let loaded = read_host_session_file(&path).expect("read save file");
        assert_eq!(loaded, save);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_host_save_without_campaign_section_decodes_with_default() {
        let mut legacy_save = PlayerSaveGame::new(2);
        legacy_save.character.character_name = "Synth_Legacy".to_owned();
        legacy_save.world.last_map_name = "Sanctuary_P".to_owned();
        assert!(legacy_save.campaign.is_default_empty());

        let encoded = legacy_save.encode_host_session().expect("encode legacy");
        assert!(
            !encoded
                .windows(CAMPAIGN_SECTION_MAGIC.len())
                .any(|w| w == CAMPAIGN_SECTION_MAGIC),
            "default campaign must omit OWCM section for legacy v1 compatibility"
        );

        let decoded = decode_host_session(&encoded).expect("decode legacy");
        assert_eq!(decoded.campaign, CampaignSaveState::default());
        assert_eq!(decoded, legacy_save);

        // Also confirm default CampaignSaveState itself round-trips cleanly via KV codec.
        let kv = encode_campaign_kv(&CampaignSaveState::default());
        let decoded_kv = decode_campaign_kv(&kv).expect("decode default kv");
        assert_eq!(decoded_kv, CampaignSaveState::default());
    }

    #[test]
    fn host_save_rejects_corrupted_oversized_nul_and_trailing_campaign_sections() {
        let base = PlayerSaveGame::new(1);
        let base_bytes = base.encode_host_session().expect("encode base");
        let base_payload = &base_bytes[8..base_bytes.len() - 4];

        // 1. Campaign section declaring > MAX_CAMPAIGN_KV_BYTES is rejected before allocation.
        let mut oversized_payload = base_payload.to_vec();
        oversized_payload.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        let too_big = (MAX_CAMPAIGN_KV_BYTES as u32) + 1;
        oversized_payload.extend_from_slice(&too_big.to_le_bytes());
        let framed_oversized = resign_owsv_with_payload(&oversized_payload);
        assert!(matches!(
            decode_host_session(&framed_oversized),
            Err(SaveError::InvalidCampaign(
                CampaignCodecError::PayloadTooLarge { .. }
            ))
        ));

        // 2. Campaign section containing embedded NUL byte is rejected cleanly.
        let bad_kv = b"[campaign]\nversion=1\nflag=bad\0val\n";
        let mut nul_payload = base_payload.to_vec();
        nul_payload.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        nul_payload.extend_from_slice(&(bad_kv.len() as u32).to_le_bytes());
        nul_payload.extend_from_slice(bad_kv);
        let framed_nul = resign_owsv_with_payload(&nul_payload);
        assert!(matches!(
            decode_host_session(&framed_nul),
            Err(SaveError::InvalidCampaign(
                CampaignCodecError::ControlCharacter { .. }
            ))
        ));

        // 3. Campaign section with invalid UTF-8 bytes is rejected cleanly.
        let bad_utf8: &[u8] = &[0xFF, 0xFE, 0xFD];
        let mut utf8_payload = base_payload.to_vec();
        utf8_payload.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        utf8_payload.extend_from_slice(&(bad_utf8.len() as u32).to_le_bytes());
        utf8_payload.extend_from_slice(bad_utf8);
        let framed_utf8 = resign_owsv_with_payload(&utf8_payload);
        assert!(matches!(
            decode_host_session(&framed_utf8),
            Err(SaveError::InvalidUtf8 {
                field: "campaign.kv"
            })
        ));

        // 4. Truncated campaign section is rejected cleanly without panicking.
        let mut trunc_payload = base_payload.to_vec();
        trunc_payload.extend_from_slice(&CAMPAIGN_SECTION_MAGIC);
        trunc_payload.extend_from_slice(&64u32.to_le_bytes());
        trunc_payload.extend_from_slice(b"[campaign]");
        let framed_trunc = resign_owsv_with_payload(&trunc_payload);
        assert!(matches!(
            decode_host_session(&framed_trunc),
            Err(SaveError::UnexpectedEof {
                context: "campaign.kv"
            })
        ));

        // 5. Trailing garbage after a valid OWCM section is rejected cleanly.
        let mut valid_with_campaign = PlayerSaveGame::new(1);
        valid_with_campaign.campaign = CampaignSaveState::new_game_opening();
        let valid_bytes = valid_with_campaign.encode_host_session().expect("encode");
        let mut trailing_payload = valid_bytes[8..valid_bytes.len() - 4].to_vec();
        trailing_payload.extend_from_slice(&[0xAA, 0xBB]);
        let framed_trailing = resign_owsv_with_payload(&trailing_payload);
        assert!(matches!(
            decode_host_session(&framed_trailing),
            Err(SaveError::TrailingBytes { remaining: 2 })
        ));

        // 6. Direct in-memory control character fails validate()/encode_host_session().
        let mut dirty = PlayerSaveGame::new(1);
        dirty.campaign.story_flags.push("dirty\0flag".to_owned());
        assert!(matches!(
            dirty.encode_host_session(),
            Err(SaveError::InvalidCampaign(
                CampaignCodecError::ControlCharacter { .. }
            ))
        ));
        // After normalize_for_load(), dirty control characters are sanitized and encode succeeds.
        dirty.normalize_for_load();
        assert_eq!(dirty.campaign.story_flags, vec!["dirtyflag"]);
        assert!(dirty.encode_host_session().is_ok());
    }
}
