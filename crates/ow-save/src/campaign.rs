//! Owner: lane STORY-D1 (Full Campaign Save/Load Persistence for Early-Game Story Progression).
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! Clean-room, engine-agnostic campaign progression persistence model (`CampaignSaveState`) and
//! deterministic key-value section codec (`encode_campaign_kv` / `decode_campaign_kv`) for the
//! OpenWillow host.
//!
//! ## Verification Status
//!
//! - **`UNVERIFIED` host stand-in**: `CampaignSaveState`, `CampaignChapter`, `MissionSaveRecord`,
//!   and the `[campaign]` KV text codec are OpenWillow host extensions designed to persist
//!   early-game story continuity across `SAVE & QUIT` / `CONTINUE` and cross-zone transitions.
//!   They are NOT the native Borderlands 2 `.sav` binary format (which waits on maintainer
//!   decision D9) and have not been verified against live `Borderlands2.exe` save serialization.

use std::error::Error;
use std::fmt;

use ow_core::DetMap;

/// Schema version written into and accepted by the `[campaign]` KV section codec (`UNVERIFIED`).
pub const CAMPAIGN_KV_VERSION: u32 = 1;

/// Section header line introducing a serialized campaign KV block (`UNVERIFIED`).
pub const CAMPAIGN_KV_HEADER: &str = "[campaign]";

/// Maximum UTF-8 byte length of a serialized `[campaign]` KV section (2 MiB, sized so even a
/// maximally populated worst-case 2x-escaped sanitized [`CampaignSaveState`] fits cleanly inside
/// both `MAX_CAMPAIGN_KV_BYTES` and `MAX_SESSION_BYTES`).
pub const MAX_CAMPAIGN_KV_BYTES: usize = 2 * 1024 * 1024;

/// Maximum number of lines accepted by [`decode_campaign_kv`] (comfortably above the 4,872-line
/// maximum of a maximally populated sanitized [`CampaignSaveState`]).
pub const MAX_CAMPAIGN_KV_LINES: usize = 8_192;

/// Maximum UTF-8 byte length of any single string identifier inside [`CampaignSaveState`].
pub const MAX_CAMPAIGN_STR_LEN: usize = 96;

/// Maximum number of tracked mission records inside [`CampaignSaveState`].
pub const MAX_CAMPAIGN_MISSIONS: usize = 128;

/// Maximum number of objective counters or completed objective IDs per mission record.
pub const MAX_OBJECTIVES_PER_CAMPAIGN_MISSION: usize = 16;

/// Maximum number of deduplicated story flags stored in [`CampaignSaveState`].
pub const MAX_STORY_FLAGS: usize = 256;

/// Maximum number of discovered zone names stored in [`CampaignSaveState`].
pub const MAX_DISCOVERED_ZONES: usize = 128;

/// Maximum number of unlocked Fast Travel station identifiers stored in [`CampaignSaveState`].
pub const MAX_FAST_TRAVEL_STATIONS: usize = 128;

/// Maximum number of defeated boss identifiers stored in [`CampaignSaveState`].
pub const MAX_DEFEATED_BOSSES: usize = 64;

/// Maximum number of shown boss intro identifiers stored in [`CampaignSaveState`].
pub const MAX_SHOWN_BOSS_INTROS: usize = 64;

/// Default opening map stem for a fresh new-game campaign (`UNVERIFIED` host stand-in).
pub const OPENING_MAP_STEM: &str = "GlacialIntro_P";

/// Default opening mission identifier (*My First Gun*) for a fresh new-game campaign
/// (`UNVERIFIED` host stand-in).
pub const OPENING_MISSION_ID: &str = "my_first_gun";

/// Canonical early-game story milestone flag constants (`UNVERIFIED` host stand-in).
pub const FLAG_HUD_BOOTED: &str = "story_hud_booted";
pub const FLAG_FIRST_GUN_LOOTED: &str = "story_first_gun_looted";
pub const FLAG_KNUCKLE_DRAGGER_DEFEATED: &str = "story_knuckle_dragger_defeated";
pub const FLAG_CLAPTRAP_EYE_RETURNED: &str = "story_claptrap_eye_returned";
pub const FLAG_LIARS_BERG_POWER_ON: &str = "story_liars_berg_power_on";
pub const FLAG_BOOM_BEWM_DEFEATED: &str = "story_boom_bewm_defeated";
pub const FLAG_CAPTAIN_FLYNT_DEFEATED: &str = "story_captain_flynt_defeated";
pub const FLAG_CATCH_A_RIDE_ACTIVATED: &str = "catch_a_ride_activated";
pub const FLAG_POWER_CORE_COLLECTED: &str = "power_core_collected";
pub const FLAG_SANCTUARY_GATE_POWERED: &str = "sanctuary_gate_powered";
pub const FLAG_SANCTUARY_POWER_CORE_INSTALLED: &str = "story_sanctuary_power_core_installed";
pub const FLAG_ICE_SANCTUARY_GATE_UNLOCKED: &str = "ice_sanctuary_gate_unlocked";

fn strip_upk_extension_ascii(s: &str) -> &str {
    if s.len() >= 4 && s.as_bytes()[s.len() - 4..].eq_ignore_ascii_case(b".upk") {
        &s[..s.len() - 4]
    } else {
        s
    }
}

/// Normalize exact first-hour persistent map package stems (case-insensitive, stripping optional
/// surrounding whitespace and trailing `.upk` extension) to their canonical mixed-case UE3 stem
/// (`Glacial_P`, `GlacialIntro_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`).
///
/// Unknown or synthetic map names (e.g. `"Synth_Hub_P"`) are returned trimmed and unchanged;
/// UE3's `"None"` sentinel clears to an empty string (`UNVERIFIED` host stand-in).
pub fn normalize_first_hour_map_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return String::new();
    }
    let without_ext = strip_upk_extension_ascii(trimmed);
    match without_ext.to_ascii_lowercase().as_str() {
        "glacial_p" => "Glacial_P".to_owned(),
        "glacialintro_p" => "GlacialIntro_P".to_owned(),
        "southernshelf_p" => "SouthernShelf_P".to_owned(),
        "ice_p" => "Ice_P".to_owned(),
        "sanctuary_p" => "Sanctuary_P".to_owned(),
        _ => trimmed.to_owned(),
    }
}

/// Resolve a Borderlands 2 first-hour persistent map stem or Fast Travel station / outpost token
/// (case-insensitive, ignoring surrounding whitespace and optional `.upk` suffix) to its canonical
/// base-game persistent map package stem: `"Glacial_P"`, `"SouthernShelf_P"`, `"Ice_P"`, or
/// `"Sanctuary_P"`.
///
/// Returns `None` for empty inputs, UE3 `"None"` sentinels, or unknown/synthetic tokens
/// (`UNVERIFIED` host stand-in).
pub fn resolve_first_hour_map_from_station_or_map(raw: &str) -> Option<&'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
        return None;
    }
    let stem = strip_upk_extension_ascii(trimmed);
    match stem.to_ascii_lowercase().as_str() {
        "glacial_p"
        | "glacialintro_p"
        | "glacial"
        | "glacialigloo"
        | "glacialintro"
        | "windshearwaste"
        | "claptrapsplace"
        | "station_windshearwaste"
        | "station_claptrapsplace" => Some("Glacial_P"),
        "southernshelf_p"
        | "southernshelf"
        | "southernshelftown"
        | "liarsberg"
        | "station_liarsberg"
        | "station_southernshelf" => Some("SouthernShelf_P"),
        "ice_p"
        | "ice"
        | "iceeast"
        | "threehornsdivide"
        | "station_threehornsdivide" => Some("Ice_P"),
        "sanctuary_p" | "sanctuary" | "station_sanctuary" => Some("Sanctuary_P"),
        _ => None,
    }
}

/// Coarse early-game campaign chapter milestone (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum CampaignChapter {
    #[default]
    WindshearWaste,
    SouthernShelf,
    ThreeHornsDivide,
    Sanctuary,
    OpenWorld,
}

impl CampaignChapter {
    /// Canonical stable string token used in the `[campaign]` KV codec.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::WindshearWaste => "WindshearWaste",
            Self::SouthernShelf => "SouthernShelf",
            Self::ThreeHornsDivide => "ThreeHornsDivide",
            Self::Sanctuary => "Sanctuary",
            Self::OpenWorld => "OpenWorld",
        }
    }

    /// Parse a canonical chapter token produced by [`Self::as_str`].
    pub fn from_str_token(token: &str) -> Option<Self> {
        match token {
            "WindshearWaste" => Some(Self::WindshearWaste),
            "SouthernShelf" => Some(Self::SouthernShelf),
            "ThreeHornsDivide" => Some(Self::ThreeHornsDivide),
            "Sanctuary" => Some(Self::Sanctuary),
            "OpenWorld" => Some(Self::OpenWorld),
            _ => None,
        }
    }

    /// Primary map stem associated with this chapter (`UNVERIFIED` host stand-in).
    pub const fn default_map_stem(self) -> &'static str {
        match self {
            Self::WindshearWaste => "GlacialIntro_P",
            Self::SouthernShelf => "SouthernShelf_P",
            Self::ThreeHornsDivide => "Ice_P",
            Self::Sanctuary | Self::OpenWorld => "Sanctuary_P",
        }
    }

    /// Infer the canonical first-hour [`CampaignChapter`] from a persistent map stem or Fast
    /// Travel station identifier (`UNVERIFIED` host stand-in).
    pub fn from_first_hour_map_or_station(raw: &str) -> Option<Self> {
        match resolve_first_hour_map_from_station_or_map(raw)? {
            "Glacial_P" => Some(Self::WindshearWaste),
            "SouthernShelf_P" => Some(Self::SouthernShelf),
            "Ice_P" => Some(Self::ThreeHornsDivide),
            "Sanctuary_P" => Some(Self::Sanctuary),
            _ => None,
        }
    }
}

/// Lifecycle state of one mission persisted in [`CampaignSaveState`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionSaveStatus {
    #[default]
    NotStarted,
    Active,
    ReadyToTurnIn,
    Completed,
    Failed,
}

impl MissionSaveStatus {
    /// Canonical stable string token used in the `[campaign]` KV codec.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotStarted => "NotStarted",
            Self::Active => "Active",
            Self::ReadyToTurnIn => "ReadyToTurnIn",
            Self::Completed => "Completed",
            Self::Failed => "Failed",
        }
    }

    /// Parse a canonical status token produced by [`Self::as_str`].
    pub fn from_str_token(token: &str) -> Option<Self> {
        match token {
            "NotStarted" => Some(Self::NotStarted),
            "Active" => Some(Self::Active),
            "ReadyToTurnIn" => Some(Self::ReadyToTurnIn),
            "Completed" => Some(Self::Completed),
            "Failed" => Some(Self::Failed),
            _ => None,
        }
    }

    const fn merge_rank(self) -> u8 {
        match self {
            Self::NotStarted => 0,
            Self::Failed => 1,
            Self::Active => 2,
            Self::ReadyToTurnIn => 3,
            Self::Completed => 4,
        }
    }
}

/// Persisted progress of a single campaign mission (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionSaveRecord {
    pub status: MissionSaveStatus,
    pub objective_counts: DetMap<String, u32>,
    pub completed_objectives: Vec<String>,
}

/// Complete early-game campaign progression state persisted alongside a host save
/// (`UNVERIFIED` host stand-in).
///
/// All list fields (`story_flags`, `discovered_zones`, `unlocked_fast_travel_stations`,
/// `defeated_bosses`, `shown_boss_intros`, and per-mission `completed_objectives`) are kept
/// deterministically deduplicated and sorted by the helper methods and [`Self::sanitize`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CampaignSaveState {
    pub chapter: CampaignChapter,
    pub current_map: String,
    pub last_spawn_tag: Option<String>,
    pub active_mission_id: Option<String>,
    pub mission_progress: DetMap<String, MissionSaveRecord>,
    pub story_flags: Vec<String>,
    pub discovered_zones: Vec<String>,
    pub unlocked_fast_travel_stations: Vec<String>,
    pub defeated_bosses: Vec<String>,
    pub shown_boss_intros: Vec<String>,
    pub new_game_intro_completed: bool,
}

impl CampaignSaveState {
    /// Construct the fresh opening campaign state at Chapter 1 (`GlacialIntro_P`) with
    /// *My First Gun* (`my_first_gun`) active and `new_game_intro_completed = false`
    /// (`UNVERIFIED` host stand-in).
    pub fn new_game_opening() -> Self {
        let mut mission_progress = DetMap::new();
        mission_progress.insert(
            OPENING_MISSION_ID.to_owned(),
            MissionSaveRecord {
                status: MissionSaveStatus::Active,
                objective_counts: DetMap::new(),
                completed_objectives: Vec::new(),
            },
        );
        Self {
            chapter: CampaignChapter::WindshearWaste,
            current_map: OPENING_MAP_STEM.to_owned(),
            last_spawn_tag: None,
            active_mission_id: Some(OPENING_MISSION_ID.to_owned()),
            mission_progress,
            story_flags: Vec::new(),
            discovered_zones: Vec::new(),
            unlocked_fast_travel_stations: Vec::new(),
            defeated_bosses: Vec::new(),
            shown_boss_intros: Vec::new(),
            new_game_intro_completed: false,
        }
    }

    /// Returns `true` when this state equals [`CampaignSaveState::default`], used by the `OWSV`
    /// host-session encoder to omit the optional campaign section when unused.
    pub fn is_default_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Update current chapter, map stem, and optional spawn marker tag (sanitized in place).
    pub fn set_chapter_and_map(
        &mut self,
        chapter: CampaignChapter,
        map_name: &str,
        spawn_tag: Option<&str>,
    ) {
        self.chapter = chapter;
        self.current_map =
            normalize_first_hour_map_stem(&sanitize_token(map_name, MAX_CAMPAIGN_STR_LEN));
        self.last_spawn_tag = spawn_tag.and_then(|tag| {
            let clean = sanitize_token(tag, MAX_CAMPAIGN_STR_LEN);
            if clean.is_empty() { None } else { Some(clean) }
        });
    }

    /// Record a story milestone flag. Returns `true` if the flag was newly inserted, `false` if
    /// it was already set, empty after sanitization, or at [`MAX_STORY_FLAGS`].
    pub fn mark_story_flag(&mut self, flag: &str) -> bool {
        insert_sorted_unique(&mut self.story_flags, flag, MAX_STORY_FLAGS)
    }

    /// Check whether a story milestone flag is currently set.
    pub fn has_story_flag(&self, flag: &str) -> bool {
        contains_cleaned(&self.story_flags, flag)
    }

    /// Record entry into a named world zone.
    ///
    /// Returns `true` on **first discovery** (feed `true` into
    /// `WorldDiscoveryHudState::is_first_discovery` / `"go"`) and `false` on **revisit**
    /// (`"revisit"`), empty input, or if [`MAX_DISCOVERED_ZONES`] has been reached.
    pub fn record_zone_visit(&mut self, zone_name: &str) -> bool {
        insert_sorted_unique(&mut self.discovered_zones, zone_name, MAX_DISCOVERED_ZONES)
    }

    /// Check whether a world zone has already been discovered.
    pub fn has_discovered_zone(&self, zone_name: &str) -> bool {
        contains_cleaned(&self.discovered_zones, zone_name)
    }

    /// Unlock a Fast Travel station identifier. Returns `true` if newly unlocked, `false` if
    /// already unlocked (matched case-insensitively), empty/`"None"` after sanitization, or at
    /// [`MAX_FAST_TRAVEL_STATIONS`].
    pub fn unlock_fast_travel(&mut self, station_id: &str) -> bool {
        let clean = sanitize_token(station_id, MAX_CAMPAIGN_STR_LEN);
        if clean.is_empty() || clean.eq_ignore_ascii_case("none") {
            return false;
        }
        if self
            .unlocked_fast_travel_stations
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&clean))
        {
            return false;
        }
        if self.unlocked_fast_travel_stations.len() >= MAX_FAST_TRAVEL_STATIONS {
            return false;
        }
        self.unlocked_fast_travel_stations.push(clean);
        self.unlocked_fast_travel_stations.sort();
        self.unlocked_fast_travel_stations.dedup();
        true
    }

    /// Check whether a Fast Travel station identifier is unlocked (matched case-insensitively).
    pub fn is_fast_travel_unlocked(&self, station_id: &str) -> bool {
        let clean = sanitize_token(station_id, MAX_CAMPAIGN_STR_LEN);
        if clean.is_empty() || clean.eq_ignore_ascii_case("none") {
            return false;
        }
        self.unlocked_fast_travel_stations
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(&clean))
    }

    /// Record that a one-shot boss intro title card has been shown.
    ///
    /// Returns `true` the **first** time for `boss_id` and `false` on subsequent calls, empty
    /// input, or if [`MAX_SHOWN_BOSS_INTROS`] has been reached.
    pub fn record_boss_intro_shown(&mut self, boss_id: &str) -> bool {
        insert_sorted_unique(&mut self.shown_boss_intros, boss_id, MAX_SHOWN_BOSS_INTROS)
    }

    /// Check whether a boss intro card has already been shown.
    pub fn has_shown_boss_intro(&self, boss_id: &str) -> bool {
        contains_cleaned(&self.shown_boss_intros, boss_id)
    }

    /// Record that a boss has been defeated. Returns `true` the first time for `boss_id`.
    pub fn record_boss_defeated(&mut self, boss_id: &str) -> bool {
        insert_sorted_unique(&mut self.defeated_bosses, boss_id, MAX_DEFEATED_BOSSES)
    }

    /// Check whether a boss has been recorded as defeated.
    pub fn is_boss_defeated(&self, boss_id: &str) -> bool {
        contains_cleaned(&self.defeated_bosses, boss_id)
    }

    /// Start or activate a mission if it is not already completed.
    ///
    /// Returns `true` if the mission is now active (or ready to turn in), `false` if empty,
    /// already completed, or [`MAX_CAMPAIGN_MISSIONS`] prevented adding a new mission.
    pub fn start_mission(&mut self, mission_id: &str, set_active: bool) -> bool {
        let clean_mission = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        if clean_mission.is_empty() {
            return false;
        }
        if !self.mission_progress.contains_key(&clean_mission)
            && self.mission_progress.len() >= MAX_CAMPAIGN_MISSIONS
        {
            return false;
        }
        let record = self
            .mission_progress
            .entry(clean_mission.clone())
            .or_default();
        if record.status == MissionSaveStatus::Completed {
            return false;
        }
        if matches!(
            record.status,
            MissionSaveStatus::NotStarted | MissionSaveStatus::Failed
        ) {
            record.status = MissionSaveStatus::Active;
        }
        if set_active {
            self.active_mission_id = Some(clean_mission);
        }
        true
    }

    /// Mark an existing or new mission as ready to turn in (unless already completed).
    pub fn mark_mission_ready_to_turn_in(&mut self, mission_id: &str) -> bool {
        let clean_mission = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        if clean_mission.is_empty() {
            return false;
        }
        if !self.mission_progress.contains_key(&clean_mission)
            && self.mission_progress.len() >= MAX_CAMPAIGN_MISSIONS
        {
            return false;
        }
        let record = self.mission_progress.entry(clean_mission).or_default();
        if record.status == MissionSaveStatus::Completed {
            return false;
        }
        record.status = MissionSaveStatus::ReadyToTurnIn;
        true
    }

    /// Advance a mission objective counter by `delta` towards `required`.
    ///
    /// - Automatically transitions a `NotStarted` mission to `Active`.
    /// - Does not mutate missions that are already `Completed` or `Failed`.
    /// - Clamps the stored counter to `required` when `required > 0` (saturating arithmetic).
    /// - Inserts `objective_id` into `completed_objectives` once the counter reaches `required`.
    /// - Returns `true` iff this call **newly completed** the objective (so callers can trigger
    ///   one-shot HUD fanfare or VO cues without duplicating on repeat calls).
    pub fn advance_mission_objective(
        &mut self,
        mission_id: &str,
        objective_id: &str,
        delta: u32,
        required: u32,
    ) -> bool {
        let clean_mission = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        let clean_objective = sanitize_token(objective_id, MAX_CAMPAIGN_STR_LEN);
        if clean_mission.is_empty() || clean_objective.is_empty() {
            return false;
        }
        if !self.mission_progress.contains_key(&clean_mission)
            && self.mission_progress.len() >= MAX_CAMPAIGN_MISSIONS
        {
            return false;
        }
        let record = self.mission_progress.entry(clean_mission).or_default();
        if matches!(
            record.status,
            MissionSaveStatus::Completed | MissionSaveStatus::Failed
        ) {
            return false;
        }
        if record.status == MissionSaveStatus::NotStarted {
            record.status = MissionSaveStatus::Active;
        }
        if !record.objective_counts.contains_key(&clean_objective)
            && record.objective_counts.len() >= MAX_OBJECTIVES_PER_CAMPAIGN_MISSION
        {
            return false;
        }

        let current = record
            .objective_counts
            .entry(clean_objective.clone())
            .or_insert(0);
        let updated = if required > 0 {
            current.saturating_add(delta).min(required)
        } else {
            current.saturating_add(delta)
        };
        *current = updated;

        if updated >= required {
            insert_sorted_unique(
                &mut record.completed_objectives,
                &clean_objective,
                MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
            )
        } else {
            false
        }
    }

    /// Mark `mission_id` as [`MissionSaveStatus::Completed`].
    ///
    /// If `mission_id` is currently the `active_mission_id`, clears `active_mission_id`.
    pub fn complete_mission(&mut self, mission_id: &str) {
        let clean_mission = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        if clean_mission.is_empty() {
            return;
        }
        if !self.mission_progress.contains_key(&clean_mission)
            && self.mission_progress.len() >= MAX_CAMPAIGN_MISSIONS
        {
            return;
        }
        let record = self
            .mission_progress
            .entry(clean_mission.clone())
            .or_default();
        record.status = MissionSaveStatus::Completed;
        if self.active_mission_id.as_deref() == Some(clean_mission.as_str()) {
            self.active_mission_id = None;
        }
    }

    /// Mark `mission_id` as [`MissionSaveStatus::Failed`] (unless already completed).
    ///
    /// If `mission_id` is currently the `active_mission_id`, clears `active_mission_id`.
    pub fn fail_mission(&mut self, mission_id: &str) -> bool {
        let clean_mission = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        if clean_mission.is_empty() {
            return false;
        }
        if !self.mission_progress.contains_key(&clean_mission)
            && self.mission_progress.len() >= MAX_CAMPAIGN_MISSIONS
        {
            return false;
        }
        let record = self
            .mission_progress
            .entry(clean_mission.clone())
            .or_default();
        if record.status == MissionSaveStatus::Completed {
            return false;
        }
        record.status = MissionSaveStatus::Failed;
        if self.active_mission_id.as_deref() == Some(clean_mission.as_str()) {
            self.active_mission_id = None;
        }
        true
    }

    /// Query the persisted status of `mission_id` (`NotStarted` when absent).
    pub fn mission_status(&self, mission_id: &str) -> MissionSaveStatus {
        let clean = sanitize_token(mission_id, MAX_CAMPAIGN_STR_LEN);
        self.mission_progress
            .get(&clean)
            .map_or(MissionSaveStatus::NotStarted, |r| r.status)
    }

    /// Enforce all hard bounds, control-character, and string-length invariants in place without
    /// panicking:
    ///
    /// - Strips control characters (including NUL, CR, LF, TAB) and trims surrounding whitespace.
    /// - Truncates strings safely at UTF-8 char boundaries to [`MAX_CAMPAIGN_STR_LEN`].
    /// - Drops empty identifiers, sorts deterministically, deduplicates, and caps every list.
    /// - Rebuilds `mission_progress` into deterministic key order, merging colliding dirty keys
    ///   and capping both missions and per-mission objectives.
    pub fn sanitize(&mut self) {
        self.current_map =
            normalize_first_hour_map_stem(&sanitize_token(&self.current_map, MAX_CAMPAIGN_STR_LEN));
        sanitize_optional_token(&mut self.last_spawn_tag, MAX_CAMPAIGN_STR_LEN);
        sanitize_optional_token(&mut self.active_mission_id, MAX_CAMPAIGN_STR_LEN);

        sanitize_sorted_vec(&mut self.story_flags, MAX_STORY_FLAGS, MAX_CAMPAIGN_STR_LEN);
        sanitize_sorted_vec(
            &mut self.discovered_zones,
            MAX_DISCOVERED_ZONES,
            MAX_CAMPAIGN_STR_LEN,
        );
        sanitize_station_vec(
            &mut self.unlocked_fast_travel_stations,
            MAX_FAST_TRAVEL_STATIONS,
            MAX_CAMPAIGN_STR_LEN,
        );
        sanitize_sorted_vec(
            &mut self.defeated_bosses,
            MAX_DEFEATED_BOSSES,
            MAX_CAMPAIGN_STR_LEN,
        );
        sanitize_sorted_vec(
            &mut self.shown_boss_intros,
            MAX_SHOWN_BOSS_INTROS,
            MAX_CAMPAIGN_STR_LEN,
        );

        let old_missions = std::mem::take(&mut self.mission_progress);
        let mut clean_missions: DetMap<String, MissionSaveRecord> = DetMap::new();
        for (raw_mission_id, mut record) in old_missions {
            let mission_id = sanitize_token(&raw_mission_id, MAX_CAMPAIGN_STR_LEN);
            if mission_id.is_empty() {
                continue;
            }
            if !clean_missions.contains_key(&mission_id)
                && clean_missions.len() >= MAX_CAMPAIGN_MISSIONS
            {
                continue;
            }

            let mut clean_counts: DetMap<String, u32> = DetMap::new();
            for (raw_obj, count) in record.objective_counts {
                let obj = sanitize_token(&raw_obj, MAX_CAMPAIGN_STR_LEN);
                if obj.is_empty() {
                    continue;
                }
                if !clean_counts.contains_key(&obj)
                    && clean_counts.len() >= MAX_OBJECTIVES_PER_CAMPAIGN_MISSION
                {
                    continue;
                }
                clean_counts
                    .entry(obj)
                    .and_modify(|existing| *existing = (*existing).max(count))
                    .or_insert(count);
            }
            sanitize_sorted_vec(
                &mut record.completed_objectives,
                MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
                MAX_CAMPAIGN_STR_LEN,
            );

            match clean_missions.get_mut(&mission_id) {
                Some(existing) => {
                    if record.status.merge_rank() > existing.status.merge_rank() {
                        existing.status = record.status;
                    }
                    for (obj, count) in clean_counts {
                        if !existing.objective_counts.contains_key(&obj)
                            && existing.objective_counts.len()
                                >= MAX_OBJECTIVES_PER_CAMPAIGN_MISSION
                        {
                            continue;
                        }
                        existing
                            .objective_counts
                            .entry(obj)
                            .and_modify(|cur| *cur = (*cur).max(count))
                            .or_insert(count);
                    }
                    existing
                        .completed_objectives
                        .extend(record.completed_objectives);
                    sanitize_sorted_vec(
                        &mut existing.completed_objectives,
                        MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
                        MAX_CAMPAIGN_STR_LEN,
                    );
                }
                None => {
                    clean_missions.insert(
                        mission_id,
                        MissionSaveRecord {
                            status: record.status,
                            objective_counts: clean_counts,
                            completed_objectives: record.completed_objectives,
                        },
                    );
                }
            }
        }
        self.mission_progress = clean_missions;
    }

    /// Strictly validate every invariant on this [`CampaignSaveState`] without mutating it.
    pub fn validate(&self) -> Result<(), CampaignCodecError> {
        validate_str("current_map", &self.current_map, true)?;
        if let Some(tag) = &self.last_spawn_tag {
            validate_str("last_spawn_tag", tag, false)?;
        }
        if let Some(id) = &self.active_mission_id {
            validate_str("active_mission_id", id, false)?;
        }

        validate_list("story_flags", &self.story_flags, MAX_STORY_FLAGS)?;
        validate_list(
            "discovered_zones",
            &self.discovered_zones,
            MAX_DISCOVERED_ZONES,
        )?;
        validate_list(
            "unlocked_fast_travel_stations",
            &self.unlocked_fast_travel_stations,
            MAX_FAST_TRAVEL_STATIONS,
        )?;
        validate_list(
            "defeated_bosses",
            &self.defeated_bosses,
            MAX_DEFEATED_BOSSES,
        )?;
        validate_list(
            "shown_boss_intros",
            &self.shown_boss_intros,
            MAX_SHOWN_BOSS_INTROS,
        )?;

        if self.mission_progress.len() > MAX_CAMPAIGN_MISSIONS {
            return Err(CampaignCodecError::CollectionTooLarge {
                field: "mission_progress",
                count: self.mission_progress.len(),
                max: MAX_CAMPAIGN_MISSIONS,
            });
        }
        for (mission_id, record) in &self.mission_progress {
            validate_str("mission_progress.key", mission_id, false)?;
            if record.objective_counts.len() > MAX_OBJECTIVES_PER_CAMPAIGN_MISSION {
                return Err(CampaignCodecError::CollectionTooLarge {
                    field: "mission_progress[].objective_counts",
                    count: record.objective_counts.len(),
                    max: MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
                });
            }
            for obj_id in record.objective_counts.keys() {
                validate_str("mission_progress[].objective_counts.key", obj_id, false)?;
            }
            validate_list(
                "mission_progress[].completed_objectives",
                &record.completed_objectives,
                MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
            )?;
        }

        Ok(())
    }
}

/// Errors raised by [`decode_campaign_kv`] or [`CampaignSaveState::validate`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CampaignCodecError {
    /// Serialized KV payload exceeds [`MAX_CAMPAIGN_KV_BYTES`].
    PayloadTooLarge { size: usize, max: usize },
    /// Serialized KV payload exceeds [`MAX_CAMPAIGN_KV_LINES`].
    TooManyLines { count: usize, max: usize },
    /// Input contains a NUL byte or disallowed control character.
    ControlCharacter { line: usize },
    /// Input is missing the leading `[campaign]` section header.
    MissingHeader,
    /// Input is missing the required `version=` entry.
    MissingVersion,
    /// Encoded `version=` is not supported by this build.
    UnsupportedVersion { found: u32, expected: u32 },
    /// Line syntax or escape sequence is malformed.
    MalformedLine { line: usize, reason: &'static str },
    /// Unrecognized key inside the `[campaign]` section.
    UnknownKey { line: usize, key: String },
    /// Value could not be parsed for the named field.
    InvalidValue {
        line: usize,
        field: &'static str,
        reason: &'static str,
    },
    /// A string field exceeded [`MAX_CAMPAIGN_STR_LEN`] UTF-8 bytes or was unexpectedly empty.
    InvalidString {
        field: &'static str,
        len: usize,
        max: usize,
    },
    /// A collection exceeded its strict element cap.
    CollectionTooLarge {
        field: &'static str,
        count: usize,
        max: usize,
    },
}

impl fmt::Display for CampaignCodecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::PayloadTooLarge { size, max } => {
                write!(f, "campaign KV payload too large: {size} bytes (max {max})")
            }
            Self::TooManyLines { count, max } => {
                write!(f, "campaign KV payload has {count} lines (max {max})")
            }
            Self::ControlCharacter { line } => {
                write!(f, "disallowed control character in campaign KV at line {line}")
            }
            Self::MissingHeader => {
                write!(f, "missing '{CAMPAIGN_KV_HEADER}' section header in campaign KV")
            }
            Self::MissingVersion => write!(f, "missing 'version=' entry in campaign KV"),
            Self::UnsupportedVersion { found, expected } => {
                write!(
                    f,
                    "unsupported campaign KV version {found} (expected {expected})"
                )
            }
            Self::MalformedLine { line, reason } => {
                write!(f, "malformed campaign KV line {line}: {reason}")
            }
            Self::UnknownKey { line, key } => {
                write!(f, "unknown campaign KV key '{key}' at line {line}")
            }
            Self::InvalidValue {
                line,
                field,
                reason,
            } => {
                write!(
                    f,
                    "invalid value for campaign KV field '{field}' at line {line}: {reason}"
                )
            }
            Self::InvalidString { field, len, max } => {
                write!(
                    f,
                    "invalid string for campaign field '{field}': {len} bytes (max {max})"
                )
            }
            Self::CollectionTooLarge { field, count, max } => {
                write!(
                    f,
                    "campaign collection '{field}' has {count} entries (max {max})"
                )
            }
        }
    }
}

impl Error for CampaignCodecError {}

/// Deterministically encode `state` into the clean-room `[campaign]` key-value text section
/// (`UNVERIFIED` host stand-in).
///
/// Sanitizes a cloned copy first so the emitted text is always sorted, deduplicated, bounded,
/// and free of control characters or NUL bytes.
pub fn encode_campaign_kv(state: &CampaignSaveState) -> String {
    let mut clean = state.clone();
    clean.sanitize();

    let mut out = String::with_capacity(256);
    out.push_str(CAMPAIGN_KV_HEADER);
    out.push('\n');
    push_kv_raw(&mut out, "version", &CAMPAIGN_KV_VERSION.to_string());
    push_kv_raw(&mut out, "chapter", clean.chapter.as_str());
    push_kv_escaped(&mut out, "current_map", &clean.current_map);
    if let Some(tag) = &clean.last_spawn_tag {
        push_kv_escaped(&mut out, "last_spawn_tag", tag);
    }
    if let Some(mission_id) = &clean.active_mission_id {
        push_kv_escaped(&mut out, "active_mission_id", mission_id);
    }
    push_kv_raw(
        &mut out,
        "new_game_intro_completed",
        if clean.new_game_intro_completed { "1" } else { "0" },
    );

    for flag in &clean.story_flags {
        push_kv_escaped(&mut out, "flag", flag);
    }
    for zone in &clean.discovered_zones {
        push_kv_escaped(&mut out, "zone", zone);
    }
    for station in &clean.unlocked_fast_travel_stations {
        push_kv_escaped(&mut out, "fast_travel", station);
    }
    for boss in &clean.defeated_bosses {
        push_kv_escaped(&mut out, "defeated_boss", boss);
    }
    for boss in &clean.shown_boss_intros {
        push_kv_escaped(&mut out, "shown_boss_intro", boss);
    }

    for (mission_id, record) in &clean.mission_progress {
        out.push_str("mission=");
        push_escaped(&mut out, mission_id);
        out.push('|');
        out.push_str(record.status.as_str());
        out.push('\n');

        for (obj_id, count) in &record.objective_counts {
            out.push_str("mission_obj=");
            push_escaped(&mut out, mission_id);
            out.push('|');
            push_escaped(&mut out, obj_id);
            out.push('|');
            out.push_str(&count.to_string());
            out.push('\n');
        }

        for obj_id in &record.completed_objectives {
            out.push_str("mission_done=");
            push_escaped(&mut out, mission_id);
            out.push('|');
            push_escaped(&mut out, obj_id);
            out.push('\n');
        }
    }

    out
}

/// Strictly decode a `[campaign]` key-value text section into a sanitized [`CampaignSaveState`]
/// (`UNVERIFIED` host stand-in).
///
/// Enforces [`MAX_CAMPAIGN_KV_BYTES`], [`MAX_CAMPAIGN_KV_LINES`], NUL/control-character rejection,
/// strict schema version matching, per-field string length caps, and per-collection element caps
/// before allocation.
pub fn decode_campaign_kv(input: &str) -> Result<CampaignSaveState, CampaignCodecError> {
    if input.len() > MAX_CAMPAIGN_KV_BYTES {
        return Err(CampaignCodecError::PayloadTooLarge {
            size: input.len(),
            max: MAX_CAMPAIGN_KV_BYTES,
        });
    }

    // Reject NUL bytes and disallowed control characters anywhere in the buffer before parsing;
    // `\r` is accepted strictly as part of a `\r\n` CRLF pair (never bare `\r`).
    let mut scan_line: usize = 1;
    let mut scan_chars = input.chars().peekable();
    while let Some(ch) = scan_chars.next() {
        if ch == '\n' {
            scan_line = scan_line.saturating_add(1);
        } else if ch == '\r' {
            if scan_chars.peek() != Some(&'\n') {
                return Err(CampaignCodecError::ControlCharacter { line: scan_line });
            }
        } else if ch == '\0' || ch.is_control() {
            return Err(CampaignCodecError::ControlCharacter { line: scan_line });
        }
    }

    let mut state = CampaignSaveState::default();
    let mut saw_header = false;
    let mut saw_version = false;
    let mut line_count: usize = 0;

    let trimmed_trailing_nl = input.strip_suffix('\n').unwrap_or(input);
    for raw_line in trimmed_trailing_nl.split('\n') {
        line_count = line_count.saturating_add(1);
        if line_count > MAX_CAMPAIGN_KV_LINES {
            return Err(CampaignCodecError::TooManyLines {
                count: line_count,
                max: MAX_CAMPAIGN_KV_LINES,
            });
        }
        let line = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }

        if !saw_header {
            if trimmed == CAMPAIGN_KV_HEADER {
                saw_header = true;
                continue;
            }
            return Err(CampaignCodecError::MissingHeader);
        }

        if trimmed == CAMPAIGN_KV_HEADER {
            return Err(CampaignCodecError::MalformedLine {
                line: line_count,
                reason: "duplicate [campaign] section header",
            });
        }

        let Some((key, raw_val)) = line.split_once('=') else {
            return Err(CampaignCodecError::MalformedLine {
                line: line_count,
                reason: "expected 'key=value'",
            });
        };

        match key {
            "version" => {
                if saw_version {
                    return Err(CampaignCodecError::MalformedLine {
                        line: line_count,
                        reason: "duplicate version entry",
                    });
                }
                let ver: u32 = raw_val
                    .trim()
                    .parse()
                    .map_err(|_| CampaignCodecError::InvalidValue {
                        line: line_count,
                        field: "version",
                        reason: "expected unsigned integer",
                    })?;
                if ver != CAMPAIGN_KV_VERSION {
                    return Err(CampaignCodecError::UnsupportedVersion {
                        found: ver,
                        expected: CAMPAIGN_KV_VERSION,
                    });
                }
                saw_version = true;
            }
            "chapter" => {
                state.chapter = CampaignChapter::from_str_token(raw_val.trim()).ok_or(
                    CampaignCodecError::InvalidValue {
                        line: line_count,
                        field: "chapter",
                        reason: "unknown chapter token",
                    },
                )?;
            }
            "current_map" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("current_map", &val, true)?;
                state.current_map = val;
            }
            "last_spawn_tag" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("last_spawn_tag", &val, false)?;
                state.last_spawn_tag = Some(val);
            }
            "active_mission_id" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("active_mission_id", &val, false)?;
                state.active_mission_id = Some(val);
            }
            "new_game_intro_completed" => {
                state.new_game_intro_completed = match raw_val.trim() {
                    "0" | "false" => false,
                    "1" | "true" => true,
                    _ => {
                        return Err(CampaignCodecError::InvalidValue {
                            line: line_count,
                            field: "new_game_intro_completed",
                            reason: "expected 0/1 or false/true",
                        });
                    }
                };
            }
            "flag" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("story_flags[]", &val, false)?;
                if state.story_flags.len() >= MAX_STORY_FLAGS {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "story_flags",
                        count: state.story_flags.len() + 1,
                        max: MAX_STORY_FLAGS,
                    });
                }
                state.story_flags.push(val);
            }
            "zone" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("discovered_zones[]", &val, false)?;
                if state.discovered_zones.len() >= MAX_DISCOVERED_ZONES {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "discovered_zones",
                        count: state.discovered_zones.len() + 1,
                        max: MAX_DISCOVERED_ZONES,
                    });
                }
                state.discovered_zones.push(val);
            }
            "fast_travel" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("unlocked_fast_travel_stations[]", &val, false)?;
                if state.unlocked_fast_travel_stations.len() >= MAX_FAST_TRAVEL_STATIONS {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "unlocked_fast_travel_stations",
                        count: state.unlocked_fast_travel_stations.len() + 1,
                        max: MAX_FAST_TRAVEL_STATIONS,
                    });
                }
                state.unlocked_fast_travel_stations.push(val);
            }
            "defeated_boss" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("defeated_bosses[]", &val, false)?;
                if state.defeated_bosses.len() >= MAX_DEFEATED_BOSSES {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "defeated_bosses",
                        count: state.defeated_bosses.len() + 1,
                        max: MAX_DEFEATED_BOSSES,
                    });
                }
                state.defeated_bosses.push(val);
            }
            "shown_boss_intro" => {
                let val = unescape_field(raw_val, line_count)?;
                validate_str("shown_boss_intros[]", &val, false)?;
                if state.shown_boss_intros.len() >= MAX_SHOWN_BOSS_INTROS {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "shown_boss_intros",
                        count: state.shown_boss_intros.len() + 1,
                        max: MAX_SHOWN_BOSS_INTROS,
                    });
                }
                state.shown_boss_intros.push(val);
            }
            "mission" => {
                let parts = split_escaped_pipes(raw_val, line_count)?;
                if parts.len() != 2 {
                    return Err(CampaignCodecError::MalformedLine {
                        line: line_count,
                        reason: "expected 'mission=<id>|<status>'",
                    });
                }
                let mission_id = &parts[0];
                validate_str("mission_progress.key", mission_id, false)?;
                let status = MissionSaveStatus::from_str_token(parts[1].trim()).ok_or(
                    CampaignCodecError::InvalidValue {
                        line: line_count,
                        field: "mission.status",
                        reason: "unknown MissionSaveStatus token",
                    },
                )?;
                let record = get_or_insert_mission(&mut state.mission_progress, mission_id)?;
                record.status = status;
            }
            "mission_obj" => {
                let parts = split_escaped_pipes(raw_val, line_count)?;
                if parts.len() != 3 {
                    return Err(CampaignCodecError::MalformedLine {
                        line: line_count,
                        reason: "expected 'mission_obj=<mission_id>|<objective_id>|<count>'",
                    });
                }
                let mission_id = &parts[0];
                let obj_id = &parts[1];
                validate_str("mission_progress.key", mission_id, false)?;
                validate_str("mission_progress[].objective_counts.key", obj_id, false)?;
                let count: u32 =
                    parts[2]
                        .trim()
                        .parse()
                        .map_err(|_| CampaignCodecError::InvalidValue {
                            line: line_count,
                            field: "mission_obj.count",
                            reason: "expected unsigned integer",
                        })?;
                let record = get_or_insert_mission(&mut state.mission_progress, mission_id)?;
                if !record.objective_counts.contains_key(obj_id)
                    && record.objective_counts.len() >= MAX_OBJECTIVES_PER_CAMPAIGN_MISSION
                {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "mission_progress[].objective_counts",
                        count: record.objective_counts.len() + 1,
                        max: MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
                    });
                }
                record.objective_counts.insert(obj_id.clone(), count);
            }
            "mission_done" => {
                let parts = split_escaped_pipes(raw_val, line_count)?;
                if parts.len() != 2 {
                    return Err(CampaignCodecError::MalformedLine {
                        line: line_count,
                        reason: "expected 'mission_done=<mission_id>|<objective_id>'",
                    });
                }
                let mission_id = &parts[0];
                let obj_id = &parts[1];
                validate_str("mission_progress.key", mission_id, false)?;
                validate_str("mission_progress[].completed_objectives[]", obj_id, false)?;
                let record = get_or_insert_mission(&mut state.mission_progress, mission_id)?;
                if record.completed_objectives.len() >= MAX_OBJECTIVES_PER_CAMPAIGN_MISSION {
                    return Err(CampaignCodecError::CollectionTooLarge {
                        field: "mission_progress[].completed_objectives",
                        count: record.completed_objectives.len() + 1,
                        max: MAX_OBJECTIVES_PER_CAMPAIGN_MISSION,
                    });
                }
                record.completed_objectives.push(obj_id.clone());
            }
            other => {
                return Err(CampaignCodecError::UnknownKey {
                    line: line_count,
                    key: truncate_utf8(other, 64),
                });
            }
        }
    }

    if !saw_header {
        return Err(CampaignCodecError::MissingHeader);
    }
    if !saw_version {
        return Err(CampaignCodecError::MissingVersion);
    }

    state.sanitize();
    state.validate()?;
    Ok(state)
}

fn get_or_insert_mission<'a>(
    map: &'a mut DetMap<String, MissionSaveRecord>,
    mission_id: &str,
) -> Result<&'a mut MissionSaveRecord, CampaignCodecError> {
    if !map.contains_key(mission_id) && map.len() >= MAX_CAMPAIGN_MISSIONS {
        return Err(CampaignCodecError::CollectionTooLarge {
            field: "mission_progress",
            count: map.len() + 1,
            max: MAX_CAMPAIGN_MISSIONS,
        });
    }
    Ok(map.entry(mission_id.to_owned()).or_default())
}

fn push_kv_raw(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push('=');
    out.push_str(val);
    out.push('\n');
}

fn push_kv_escaped(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push('=');
    push_escaped(out, val);
    out.push('\n');
}

fn push_escaped(out: &mut String, raw: &str) {
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '=' => out.push_str("\\="),
            other => out.push(other),
        }
    }
}

fn unescape_field(raw: &str, line: usize) -> Result<String, CampaignCodecError> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => out.push('\\'),
                Some('|') => out.push('|'),
                Some('=') => out.push('='),
                _ => {
                    return Err(CampaignCodecError::MalformedLine {
                        line,
                        reason: "invalid escape sequence",
                    });
                }
            }
        } else {
            out.push(ch);
        }
    }
    Ok(out)
}

fn split_escaped_pipes(raw: &str, line: usize) -> Result<Vec<String>, CampaignCodecError> {
    const MAX_PIPE_PARTS: usize = 4;
    let mut parts = Vec::with_capacity(3);
    let mut cur = String::new();
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next() {
                Some('\\') => cur.push('\\'),
                Some('|') => cur.push('|'),
                Some('=') => cur.push('='),
                _ => {
                    return Err(CampaignCodecError::MalformedLine {
                        line,
                        reason: "invalid escape sequence",
                    });
                }
            }
        } else if ch == '|' {
            if parts.len().saturating_add(1) >= MAX_PIPE_PARTS {
                return Err(CampaignCodecError::MalformedLine {
                    line,
                    reason: "too many pipe-delimited fields",
                });
            }
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    Ok(parts)
}

fn sanitize_token(raw: &str, max_bytes: usize) -> String {
    let stripped: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = stripped.trim();
    truncate_utf8(trimmed, max_bytes).trim_end().to_owned()
}

fn sanitize_optional_token(slot: &mut Option<String>, max_bytes: usize) {
    if let Some(raw) = slot.as_deref() {
        let clean = sanitize_token(raw, max_bytes);
        if clean.is_empty() {
            *slot = None;
        } else {
            *slot = Some(clean);
        }
    }
}

fn sanitize_sorted_vec(list: &mut Vec<String>, max_items: usize, max_str_bytes: usize) {
    let mut cleaned = Vec::with_capacity(list.len().min(max_items));
    for item in list.drain(..) {
        let clean = sanitize_token(&item, max_str_bytes);
        if !clean.is_empty() {
            cleaned.push(clean);
        }
    }
    cleaned.sort();
    cleaned.dedup();
    cleaned.truncate(max_items);
    *list = cleaned;
}

fn sanitize_station_vec(list: &mut Vec<String>, max_items: usize, max_str_bytes: usize) {
    let mut cleaned = Vec::with_capacity(list.len().min(max_items));
    for item in list.drain(..) {
        let clean = sanitize_token(&item, max_str_bytes);
        if !clean.is_empty() && !clean.eq_ignore_ascii_case("none") {
            cleaned.push(clean);
        }
    }
    cleaned.sort();
    let mut deduped = Vec::with_capacity(cleaned.len().min(max_items));
    for station in cleaned {
        if !deduped
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(&station))
        {
            deduped.push(station);
            if deduped.len() >= max_items {
                break;
            }
        }
    }
    *list = deduped;
}

fn insert_sorted_unique(list: &mut Vec<String>, raw: &str, max_items: usize) -> bool {
    let clean = sanitize_token(raw, MAX_CAMPAIGN_STR_LEN);
    if clean.is_empty() {
        return false;
    }
    if list.iter().any(|existing| existing == &clean) {
        return false;
    }
    if list.len() >= max_items {
        return false;
    }
    list.push(clean);
    list.sort();
    list.dedup();
    true
}

fn contains_cleaned(list: &[String], raw: &str) -> bool {
    let clean = sanitize_token(raw, MAX_CAMPAIGN_STR_LEN);
    if clean.is_empty() {
        return false;
    }
    list.iter().any(|existing| existing == &clean)
}

fn validate_str(
    field: &'static str,
    value: &str,
    allow_empty: bool,
) -> Result<(), CampaignCodecError> {
    if (!allow_empty && value.trim().is_empty()) || value.len() > MAX_CAMPAIGN_STR_LEN {
        return Err(CampaignCodecError::InvalidString {
            field,
            len: value.len(),
            max: MAX_CAMPAIGN_STR_LEN,
        });
    }
    if value.chars().any(char::is_control) {
        return Err(CampaignCodecError::ControlCharacter { line: 0 });
    }
    Ok(())
}

fn validate_list(
    field: &'static str,
    list: &[String],
    max_items: usize,
) -> Result<(), CampaignCodecError> {
    if list.len() > max_items {
        return Err(CampaignCodecError::CollectionTooLarge {
            field,
            count: list.len(),
            max: max_items,
        });
    }
    for item in list {
        validate_str(field, item, false)?;
    }
    Ok(())
}

fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn campaign_types_are_send_sync_clone_eq_default() {
        fn assert_traits<T: Send + Sync + Clone + PartialEq + Eq + Default + fmt::Debug>() {}
        assert_traits::<CampaignChapter>();
        assert_traits::<MissionSaveStatus>();
        assert_traits::<MissionSaveRecord>();
        assert_traits::<CampaignSaveState>();
    }

    #[test]
    fn new_game_opening_through_sanctuary_progression() {
        let mut state = CampaignSaveState::new_game_opening();
        assert_eq!(state.chapter, CampaignChapter::WindshearWaste);
        assert_eq!(state.current_map, "GlacialIntro_P");
        assert_eq!(state.active_mission_id.as_deref(), Some("my_first_gun"));
        assert!(!state.new_game_intro_completed);
        assert_eq!(
            state.mission_status("my_first_gun"),
            MissionSaveStatus::Active
        );

        // Chapter 1: Windshear Waste intro, zone discovery, HUD boot, first gun, boss intro + kill.
        assert!(state.record_zone_visit("Synth_Windshear_Waste"));
        assert!(
            !state.record_zone_visit("Synth_Windshear_Waste"),
            "second visit must report revisit (false)"
        );
        assert!(state.has_discovered_zone("Synth_Windshear_Waste"));

        assert!(state.mark_story_flag(FLAG_HUD_BOOTED));
        assert!(!state.mark_story_flag(FLAG_HUD_BOOTED));
        assert!(state.has_story_flag(FLAG_HUD_BOOTED));
        state.new_game_intro_completed = true;

        assert!(state.advance_mission_objective("my_first_gun", "open_cabinet", 1, 1));
        assert!(
            !state.advance_mission_objective("my_first_gun", "open_cabinet", 1, 1),
            "already-completed objective must not trigger completion twice"
        );
        assert!(state.mark_story_flag(FLAG_FIRST_GUN_LOOTED));

        assert!(state.record_boss_intro_shown("knuckle_dragger"));
        assert!(
            !state.record_boss_intro_shown("knuckle_dragger"),
            "one-shot boss intro must deduplicate"
        );
        assert!(state.record_boss_defeated("knuckle_dragger"));
        assert!(!state.record_boss_defeated("knuckle_dragger"));
        assert!(state.mark_story_flag(FLAG_KNUCKLE_DRAGGER_DEFEATED));
        assert!(state.mark_story_flag(FLAG_CLAPTRAP_EYE_RETURNED));
        state.complete_mission("my_first_gun");
        assert_eq!(
            state.mission_status("my_first_gun"),
            MissionSaveStatus::Completed
        );
        assert_eq!(state.active_mission_id, None);

        // Chapter 2: Southern Shelf travel, multi-step objective, power switch, Boom Bewm & Flynt.
        state.set_chapter_and_map(
            CampaignChapter::SouthernShelf,
            "SouthernShelf_P",
            Some("Spawn_LiarsBerg_Gate"),
        );
        assert!(state.record_zone_visit("Synth_Southern_Shelf"));
        assert!(state.unlock_fast_travel("Station_LiarsBerg"));
        assert!(!state.unlock_fast_travel("Station_LiarsBerg"));
        assert!(state.is_fast_travel_unlocked("Station_LiarsBerg"));

        assert!(state.start_mission("cleaning_up_the_berg", true));
        assert!(!state.advance_mission_objective("cleaning_up_the_berg", "clear_raiders", 1, 3));
        assert!(!state.advance_mission_objective("cleaning_up_the_berg", "clear_raiders", 1, 3));
        assert!(state.advance_mission_objective("cleaning_up_the_berg", "clear_raiders", 2, 3));
        assert_eq!(
            state.mission_progress["cleaning_up_the_berg"].objective_counts["clear_raiders"],
            3,
            "objective count must clamp to required"
        );
        assert!(state.mark_story_flag(FLAG_LIARS_BERG_POWER_ON));
        assert!(state.record_boss_intro_shown("boom_bewm"));
        assert!(state.record_boss_defeated("boom_bewm"));
        assert!(state.mark_story_flag(FLAG_BOOM_BEWM_DEFEATED));
        assert!(state.record_boss_intro_shown("captain_flynt"));
        assert!(state.record_boss_defeated("captain_flynt"));
        assert!(state.mark_story_flag(FLAG_CAPTAIN_FLYNT_DEFEATED));
        state.complete_mission("cleaning_up_the_berg");

        // Chapter 3: Three Horns Divide -> Sanctuary arrival & power core installation.
        state.set_chapter_and_map(
            CampaignChapter::ThreeHornsDivide,
            "Ice_P",
            Some("Spawn_ThreeHorns_Dock"),
        );
        assert!(state.record_zone_visit("Synth_Three_Horns_Divide"));
        assert!(state.unlock_fast_travel("Station_ThreeHornsDivide"));

        state.set_chapter_and_map(
            CampaignChapter::Sanctuary,
            "Sanctuary_P",
            Some("Spawn_Sanctuary_Gate"),
        );
        assert!(state.record_zone_visit("Synth_Sanctuary"));
        assert!(state.unlock_fast_travel("Station_Sanctuary"));
        assert!(state.start_mission("plan_b", true));
        assert!(state.mark_mission_ready_to_turn_in("plan_b"));
        assert_eq!(
            state.mission_status("plan_b"),
            MissionSaveStatus::ReadyToTurnIn
        );
        assert!(state.mark_story_flag(FLAG_SANCTUARY_POWER_CORE_INSTALLED));
        state.complete_mission("plan_b");

        // Verify Failed and OpenWorld states also round-trip losslessly.
        assert!(state.start_mission("synth_timed_side", true));
        assert!(state.fail_mission("synth_timed_side"));
        assert_eq!(
            state.mission_status("synth_timed_side"),
            MissionSaveStatus::Failed
        );
        assert_eq!(state.active_mission_id, None);
        assert!(
            !state.advance_mission_objective("synth_timed_side", "obj_1", 1, 1),
            "failed mission must not advance objectives"
        );
        state.set_chapter_and_map(CampaignChapter::OpenWorld, "Sanctuary_P", None);

        // Verify KV round-trip preserves every field identically and deterministically.
        let kv_a = encode_campaign_kv(&state);
        let kv_b = encode_campaign_kv(&state);
        assert_eq!(kv_a, kv_b, "KV encoding must be deterministic");
        let decoded = decode_campaign_kv(&kv_a).expect("decode campaign kv");
        assert_eq!(decoded, state);
    }

    #[test]
    fn kv_codec_escapes_special_characters_losslessly() {
        let mut state = CampaignSaveState::new_game_opening();
        state.current_map = "Synth_Map=1|Beta\\Test".to_owned();
        state.last_spawn_tag = Some("Tag=A|B\\C".to_owned());
        state.mark_story_flag("flag=one|two\\three");
        state.record_zone_visit("Zone | Alpha = 1 \\ East");
        state.advance_mission_objective("mission=a|b\\c", "obj=1|2\\3", 2, 5);
        state.advance_mission_objective("mission=a|b\\c", "obj_done|x=y", 1, 1);

        let encoded = encode_campaign_kv(&state);
        let decoded = decode_campaign_kv(&encoded).expect("decode escaped kv");
        assert_eq!(decoded, state);
    }

    #[test]
    fn sanitize_strips_controls_dedups_sorts_and_caps() {
        let mut state = CampaignSaveState {
            current_map: "  Synth\0Map\r\nName\t ".to_owned(),
            last_spawn_tag: Some("\0\r\n   ".to_owned()),
            active_mission_id: Some("  mission_alpha\x07 ".to_owned()),
            story_flags: vec![
                "flag_z".to_owned(),
                "  flag_a\0 ".to_owned(),
                "flag_z".to_owned(),
                "\r\n".to_owned(),
            ],
            discovered_zones: (0..(MAX_DISCOVERED_ZONES + 20))
                .map(|i| format!("Synth_Zone_{i:04}"))
                .collect(),
            ..CampaignSaveState::default()
        };
        state.mission_progress.insert(
            "m_dup\n".to_owned(),
            MissionSaveRecord {
                status: MissionSaveStatus::Active,
                objective_counts: [("obj_1".to_owned(), 1)].into_iter().collect(),
                completed_objectives: vec!["obj_b".to_owned()],
            },
        );
        state.mission_progress.insert(
            "m_dup".to_owned(),
            MissionSaveRecord {
                status: MissionSaveStatus::Completed,
                objective_counts: [("obj_1".to_owned(), 4)].into_iter().collect(),
                completed_objectives: vec!["obj_a".to_owned(), "obj_b".to_owned()],
            },
        );

        state.sanitize();
        assert!(state.validate().is_ok());
        assert_eq!(state.current_map, "SynthMapName");
        assert_eq!(state.last_spawn_tag, None);
        assert_eq!(state.active_mission_id.as_deref(), Some("mission_alpha"));
        assert_eq!(state.story_flags, vec!["flag_a", "flag_z"]);
        assert_eq!(state.discovered_zones.len(), MAX_DISCOVERED_ZONES);
        let merged = &state.mission_progress["m_dup"];
        assert_eq!(merged.status, MissionSaveStatus::Completed);
        assert_eq!(merged.objective_counts["obj_1"], 4);
        assert_eq!(merged.completed_objectives, vec!["obj_a", "obj_b"]);
    }

    #[test]
    fn kv_decoder_rejects_malformed_oversized_and_nul_inputs_without_panicking() {
        // Missing header / empty text.
        assert_eq!(decode_campaign_kv(""), Err(CampaignCodecError::MissingHeader));
        assert_eq!(
            decode_campaign_kv("version=1\nchapter=Sanctuary\n"),
            Err(CampaignCodecError::MissingHeader)
        );

        // Missing version.
        assert_eq!(
            decode_campaign_kv("[campaign]\nchapter=Sanctuary\n"),
            Err(CampaignCodecError::MissingVersion)
        );

        // Unsupported version.
        assert_eq!(
            decode_campaign_kv("[campaign]\nversion=99\n"),
            Err(CampaignCodecError::UnsupportedVersion {
                found: 99,
                expected: CAMPAIGN_KV_VERSION,
            })
        );

        // NUL byte & control character rejection.
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nflag=bad\0flag\n"),
            Err(CampaignCodecError::ControlCharacter { line: 3 })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nflag=bad\x1bflag\n"),
            Err(CampaignCodecError::ControlCharacter { line: 3 })
        ));

        // Oversized byte payload rejection.
        let huge = "a".repeat(MAX_CAMPAIGN_KV_BYTES + 1);
        assert!(matches!(
            decode_campaign_kv(&huge),
            Err(CampaignCodecError::PayloadTooLarge { .. })
        ));

        // Too many lines rejection.
        let mut many_lines = String::from("[campaign]\nversion=1\n");
        for _ in 0..(MAX_CAMPAIGN_KV_LINES + 5) {
            many_lines.push('\n');
        }
        assert!(matches!(
            decode_campaign_kv(&many_lines),
            Err(CampaignCodecError::TooManyLines { .. })
        ));

        // Unknown key, invalid chapter, bad escape, bad mission line, oversized collection.
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nunknown_field=1\n"),
            Err(CampaignCodecError::UnknownKey { line: 3, .. })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nchapter=NotAChapter\n"),
            Err(CampaignCodecError::InvalidValue {
                line: 3,
                field: "chapter",
                ..
            })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nflag=bad\\xescape\n"),
            Err(CampaignCodecError::MalformedLine { line: 3, .. })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nmission=only_one_part\n"),
            Err(CampaignCodecError::MalformedLine { line: 3, .. })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nflag=   \n"),
            Err(CampaignCodecError::InvalidString {
                field: "story_flags[]",
                ..
            })
        ));

        let mut too_many_flags = String::from("[campaign]\nversion=1\n");
        for i in 0..=MAX_STORY_FLAGS {
            too_many_flags.push_str(&format!("flag=f_{i}\n"));
        }
        assert!(matches!(
            decode_campaign_kv(&too_many_flags),
            Err(CampaignCodecError::CollectionTooLarge {
                field: "story_flags",
                ..
            })
        ));

        // Bare '\r' (not followed by '\n') is rejected with exact line number.
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=\r1\n"),
            Err(CampaignCodecError::ControlCharacter { line: 2 })
        ));
        assert!(matches!(
            decode_campaign_kv("[campaign]\nversion=1\nflag=foo\rbar\n"),
            Err(CampaignCodecError::ControlCharacter { line: 3 })
        ));

        // Sanitize token truncation inside internal whitespace stays strictly idempotent.
        let mut ws_state = CampaignSaveState::default();
        ws_state.current_map = format!("{}   b", "a".repeat(MAX_CAMPAIGN_STR_LEN - 2));
        ws_state.sanitize();
        let once = ws_state.clone();
        ws_state.sanitize();
        assert_eq!(ws_state, once);
        let decoded_ws = decode_campaign_kv(&encode_campaign_kv(&once)).unwrap();
        assert_eq!(decoded_ws, once);

        // Maximally populated worst-case sanitized state fits inside KV byte/line caps and round-trips.
        let mut full = CampaignSaveState::new_game_opening();
        let pad_id = |prefix: &str, idx: usize| -> String {
            let head = format!("{prefix}_{idx:03}_");
            let rem = MAX_CAMPAIGN_STR_LEN.saturating_sub(head.len());
            format!("{head}{}", "x".repeat(rem))
        };
        for m in 0..MAX_CAMPAIGN_MISSIONS {
            let mid = pad_id("m", m);
            full.start_mission(&mid, false);
            for o in 0..MAX_OBJECTIVES_PER_CAMPAIGN_MISSION {
                let oid = pad_id("obj", o);
                full.advance_mission_objective(&mid, &oid, 1, 1);
            }
        }
        for i in 0..MAX_STORY_FLAGS {
            full.mark_story_flag(&pad_id("flag", i));
        }
        for i in 0..MAX_DISCOVERED_ZONES {
            full.record_zone_visit(&pad_id("zone", i));
        }
        for i in 0..MAX_FAST_TRAVEL_STATIONS {
            full.unlock_fast_travel(&pad_id("ft", i));
        }
        for i in 0..MAX_DEFEATED_BOSSES {
            full.record_boss_defeated(&pad_id("boss", i));
        }
        for i in 0..MAX_SHOWN_BOSS_INTROS {
            full.record_boss_intro_shown(&pad_id("intro", i));
        }
        full.sanitize();
        assert!(full.validate().is_ok());
        let encoded_full = encode_campaign_kv(&full);
        assert!(encoded_full.len() <= MAX_CAMPAIGN_KV_BYTES);
        let decoded_full = decode_campaign_kv(&encoded_full).expect("max sanitized state must decode");
        assert_eq!(decoded_full, full);
    }

    #[test]
    fn first_hour_map_normalization_station_resolution_and_fast_travel_hardening() {
        // Exact first-hour map stem normalization (Linux lowercase, uppercase, whitespace, `.upk`).
        assert_eq!(normalize_first_hour_map_stem("glacial_p"), "Glacial_P");
        assert_eq!(normalize_first_hour_map_stem("  GLACIAL_P.UPK "), "Glacial_P");
        assert_eq!(normalize_first_hour_map_stem("glacialintro_p.upk"), "GlacialIntro_P");
        assert_eq!(normalize_first_hour_map_stem("southernshelf_p"), "SouthernShelf_P");
        assert_eq!(normalize_first_hour_map_stem("SouthernShelf_P.upk"), "SouthernShelf_P");
        assert_eq!(normalize_first_hour_map_stem("ice_p"), "Ice_P");
        assert_eq!(normalize_first_hour_map_stem("ICE_P.UPK"), "Ice_P");
        assert_eq!(normalize_first_hour_map_stem("sanctuary_p"), "Sanctuary_P");
        assert_eq!(normalize_first_hour_map_stem("None"), "");
        assert_eq!(normalize_first_hour_map_stem("Synth_Custom_P"), "Synth_Custom_P");

        // Station & map alias resolution across the entire first-hour arc.
        for (token, expected_map, expected_chapter) in [
            ("Glacial_P", "Glacial_P", CampaignChapter::WindshearWaste),
            ("GlacialIntro_P", "Glacial_P", CampaignChapter::WindshearWaste),
            ("GlacialIgloo", "Glacial_P", CampaignChapter::WindshearWaste),
            ("WindshearWaste", "Glacial_P", CampaignChapter::WindshearWaste),
            ("ClaptrapsPlace", "Glacial_P", CampaignChapter::WindshearWaste),
            ("SouthernShelf", "SouthernShelf_P", CampaignChapter::SouthernShelf),
            ("SouthernShelfTown", "SouthernShelf_P", CampaignChapter::SouthernShelf),
            ("LiarsBerg", "SouthernShelf_P", CampaignChapter::SouthernShelf),
            ("Station_LiarsBerg", "SouthernShelf_P", CampaignChapter::SouthernShelf),
            ("IceEast", "Ice_P", CampaignChapter::ThreeHornsDivide),
            ("ThreeHornsDivide", "Ice_P", CampaignChapter::ThreeHornsDivide),
            ("Station_ThreeHornsDivide", "Ice_P", CampaignChapter::ThreeHornsDivide),
            ("Sanctuary", "Sanctuary_P", CampaignChapter::Sanctuary),
            ("Station_Sanctuary", "Sanctuary_P", CampaignChapter::Sanctuary),
        ] {
            assert_eq!(
                resolve_first_hour_map_from_station_or_map(token),
                Some(expected_map),
                "token={token}"
            );
            assert_eq!(
                CampaignChapter::from_first_hour_map_or_station(token),
                Some(expected_chapter),
                "token={token}"
            );
        }
        assert_eq!(resolve_first_hour_map_from_station_or_map("None"), None);
        assert_eq!(resolve_first_hour_map_from_station_or_map("Synth_Unknown"), None);

        // Fast Travel unlock hardening: ignores "None", deduplicates case-insensitively, and
        // preserves Catch-A-Ride & Power Core flags through KV round-trip.
        let mut state = CampaignSaveState::new_game_opening();
        state.set_chapter_and_map(
            CampaignChapter::ThreeHornsDivide,
            "  ice_p.upk ",
            Some("Spawn_ThreeHorns_CatchARide"),
        );
        assert_eq!(state.current_map, "Ice_P");
        assert!(!state.unlock_fast_travel("None"));
        assert!(!state.unlock_fast_travel("   "));
        assert!(state.unlock_fast_travel("Station_LiarsBerg"));
        assert!(!state.unlock_fast_travel("station_liarsberg"));
        assert!(state.is_fast_travel_unlocked("STATION_LIARSBERG"));
        assert!(state.mark_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
        assert!(state.mark_story_flag(FLAG_POWER_CORE_COLLECTED));
        assert!(state.mark_story_flag(FLAG_SANCTUARY_GATE_POWERED));
        assert!(state.mark_story_flag(FLAG_ICE_SANCTUARY_GATE_UNLOCKED));

        let kv = encode_campaign_kv(&state);
        let decoded = decode_campaign_kv(&kv).expect("decode first-hour kv");
        assert_eq!(decoded, state);
        assert_eq!(decoded.current_map, "Ice_P");
        assert_eq!(decoded.unlocked_fast_travel_stations, vec!["Station_LiarsBerg"]);
        assert!(decoded.has_story_flag(FLAG_CATCH_A_RIDE_ACTIVATED));
        assert!(decoded.has_story_flag(FLAG_POWER_CORE_COLLECTED));
    }

    #[test]
    fn strip_upk_extension_ascii_handles_multibyte_utf8_without_panic() {
        for input in ["\u{1F600}a", "ééa", "éé.UPK", "a\u{1F600}"] {
            assert_eq!(normalize_first_hour_map_stem(input), input);
            assert_eq!(resolve_first_hour_map_from_station_or_map(input), None);
        }
        assert_eq!(strip_upk_extension_ascii("\u{1F600}a"), "\u{1F600}a");
        assert_eq!(strip_upk_extension_ascii("ééa"), "ééa");
        assert_eq!(strip_upk_extension_ascii("éé.UPK"), "éé");
    }
}
