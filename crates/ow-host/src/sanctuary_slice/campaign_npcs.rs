use super::encounters::normalize_map_name;
use super::*;

// ------------------------------------------------------------------------------------------------ Part 6: Generic Data-Driven Campaign Multi-Mission Runner (lane PHASE-B3-MULTI-MISSION)

/// Object path of Episode 01 opening mission in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP1_MY_FIRST_GUN_PATH: &str = "GD_Episode01.M_Ep1_Champion";

/// Object path of Episode 02 mission 1 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_BLINDSIDED_PATH: &str = "GD_Episode02.M_Ep2_Henchman";

/// Object path of Episode 02 mission 2 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_CLEANING_UP_THE_BERG_PATH: &str = "GD_Episode02.M_Ep2a_MoreGuns";

/// Object path of Episode 02 mission 3 in `Startup.upk` (object name only; `AGENTS.md` rule 1).
pub const CAMPAIGN_EP2_BEST_MINION_EVER_PATH: &str = "GD_Episode02.M_Ep2c_Henchman";

/// Maximum retained subtitle/dialog toasts buffered in [`CampaignMissionRunner`] (`UNVERIFIED` host guard).
const MAX_CAMPAIGN_DIALOG_TOASTS: usize = 64;

/// Generic objective predicate for a [`CampaignObjective`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CampaignObjectiveKind {
    Kill { target_tag: String, required: u32 },
    Collect { item_tag: String, required: u32 },
    Interact { target_tag: String, required: u32 },
    TravelToMap { map_name: String },
    TalkToNpc { npc_name: String },
}

impl CampaignObjectiveKind {
    /// Required completion count for this objective kind (always `>= 1`).
    pub const fn required_count(&self) -> u32 {
        match self {
            Self::Kill { required, .. }
            | Self::Collect { required, .. }
            | Self::Interact { required, .. } => {
                if *required == 0 {
                    1
                } else {
                    *required
                }
            }
            Self::TravelToMap { .. } | Self::TalkToNpc { .. } => 1,
        }
    }
}

/// One objective inside a [`CampaignMissionDef`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignObjective {
    pub id: String,
    pub label: String,
    pub kind: CampaignObjectiveKind,
    pub progress: u32,
    pub waypoint_uu: Option<[f64; 3]>,
    pub map_name: String,
}

impl CampaignObjective {
    /// Required progress target for this objective (always `>= 1`).
    pub const fn required(&self) -> u32 {
        self.kind.required_count()
    }

    /// True once `progress` has reached or exceeded [`Self::required`].
    pub const fn is_complete(&self) -> bool {
        self.progress >= self.required()
    }

    /// Formats a HUD tracker line with bracketed progress (e.g. `"Clear outpost raiders [2/4]"`).
    pub fn tracker_line(&self) -> String {
        let req = self.required();
        let cur = self.progress.min(req);
        format!("{} [{cur}/{req}]", self.label)
    }
}

/// Lifecycle state of a mission in [`CampaignMissionRunner`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CampaignMissionStatus {
    #[default]
    Locked,
    Available,
    Active,
    ReadyToTurnIn,
    Completed,
}

/// Overhead NPC mission marker glyph kind (`!` available vs `?` ready to turn in; `UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NpcMarkerKind {
    AvailableExclamation,
    TurnInQuestion,
}

impl NpcMarkerKind {
    /// Short overhead marker symbol (`"!"` or `"?"`).
    pub const fn symbol(self) -> &'static str {
        match self {
            Self::AvailableExclamation => "!",
            Self::TurnInQuestion => "?",
        }
    }

    /// Tactical map landmark kind label (`"eligible"` or `"turnin"`).
    pub const fn landmark_kind(self) -> &'static str {
        match self {
            Self::AvailableExclamation => "eligible",
            Self::TurnInQuestion => "turnin",
        }
    }
}

/// World-space NPC mission marker (`!` or `?`) projected above a mission giver/turn-in NPC
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct NpcWorldMarker {
    pub mission_id: String,
    pub npc_name: String,
    pub location_uu: [f64; 3],
    pub map_name: String,
    pub kind: NpcMarkerKind,
}

/// Payout record returned by [`CampaignMissionRunner::turn_in_mission`] when a mission transitions
/// `ReadyToTurnIn -> Completed` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionRewardPayout {
    pub mission_id: String,
    pub mission_title: String,
    pub xp: u32,
    pub money: u32,
    pub eridium: u32,
    pub reward_weapon_query: Option<String>,
    pub unlocked_missions: Vec<String>,
}

/// Data-driven mission definition executed by [`CampaignMissionRunner`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Neutral own-words fallback labels, coordinates,
/// toasts, and reward stand-ins are **UNVERIFIED** in the running game; real `MissionDefinition`
/// titles, summaries, levels, XP, and credits are hydrated at runtime from the player's installed
/// Borderlands 2 packages via [`CampaignMissionRunner::hydrate_from_cooked`] (`AGENTS.md` rules 1 & 7).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignMissionDef {
    pub id: String,
    /// Optional Borderlands 2 `MissionDefinition` object path hydrated at runtime from installed
    /// packages (e.g. `"GD_Episode01.M_Ep1_Champion"`).
    pub package_object_path: Option<String>,
    /// Optional extra package stems probed alongside `Startup.upk` / `Sanctuary_P.upk` during
    /// [`CampaignMissionRunner::hydrate_from_cooked`].
    pub source_packages: Vec<String>,
    pub title: String,
    pub summary: String,
    pub turn_in_summary: String,
    pub level: u32,
    pub is_plot: bool,
    pub status: CampaignMissionStatus,
    pub prerequisite_ids: Vec<String>,
    pub next_mission_ids: Vec<String>,
    pub giver_npc: String,
    pub giver_map: String,
    pub giver_location_uu: [f64; 3],
    pub turn_in_npc: String,
    pub turn_in_map: String,
    pub turn_in_location_uu: [f64; 3],
    /// Own-words subtitle/dialog toast emitted on mission accept (`UNVERIFIED` host stand-in).
    pub accept_dialog_toast: String,
    /// Own-words subtitle/dialog toast emitted when all objectives finish (`UNVERIFIED` host stand-in).
    pub ready_dialog_toast: String,
    /// Own-words subtitle/dialog toast emitted on turn-in (`UNVERIFIED` host stand-in).
    pub turn_in_dialog_toast: String,
    pub objectives: Vec<CampaignObjective>,
    pub reward_xp: u32,
    pub reward_money: u32,
    pub reward_eridium: u32,
    pub reward_weapon_query: Option<String>,
    /// True once hydrated from an installed `MissionDefinition` export via
    /// [`CampaignMissionRunner::hydrate_from_cooked`] or [`Self::apply_extracted_definition`].
    pub hydrated_from_game_data: bool,
}

impl CampaignMissionDef {
    /// Returns the first incomplete objective while this mission is [`CampaignMissionStatus::Active`].
    pub fn active_objective(&self) -> Option<&CampaignObjective> {
        if self.status != CampaignMissionStatus::Active {
            return None;
        }
        self.objectives.iter().find(|obj| !obj.is_complete())
    }

    /// True when every objective in this mission has reached its required count.
    pub fn all_objectives_complete(&self) -> bool {
        self.objectives.iter().all(CampaignObjective::is_complete)
    }

    /// Hydrates localized title, summaries, level, XP, credits, and matching objective labels from
    /// an [`ExtractedMissionDef`] read at runtime from installed Borderlands 2 packages, while
    /// preserving data-driven objective kinds, tags, map scopes, waypoints, and chain wiring.
    pub fn apply_extracted_definition(&mut self, extracted: &ExtractedMissionDef) {
        if !extracted.name.trim().is_empty() {
            self.title = extracted.name.clone();
        }
        if !extracted.summary.trim().is_empty() {
            self.summary = extracted.summary.clone();
        } else if !extracted.description.trim().is_empty() {
            self.summary = extracted.description.clone();
        }
        if let Some(turn_in) = extracted
            .turn_in_description
            .as_deref()
            .filter(|s| !s.trim().is_empty())
        {
            self.turn_in_summary = turn_in.to_string();
        }
        if extracted.level > 0 {
            self.level = extracted.level;
        }
        if extracted.xp > 0 {
            self.reward_xp = extracted.xp;
        }
        if extracted.credits > 0 {
            self.reward_money = extracted.credits;
        }
        for (dst, src) in self.objectives.iter_mut().zip(extracted.objectives.iter()) {
            let label = if !src.progress_message.trim().is_empty() {
                src.progress_message.trim()
            } else {
                src.name.trim()
            };
            if !label.is_empty() {
                dst.label = label.to_string();
            }
        }
        self.hydrated_from_game_data = true;
    }

    fn sanitized(mut self) -> Self {
        self.giver_location_uu = sanitize_v3(self.giver_location_uu, DEFAULT_GIVER_LOCATION);
        self.turn_in_location_uu = sanitize_v3(self.turn_in_location_uu, self.giver_location_uu);
        self.level = self.level.max(1);
        for obj in &mut self.objectives {
            if let Some(wp) = obj.waypoint_uu
                && !all_finite_v3(wp)
            {
                obj.waypoint_uu = None;
            }
            obj.progress = obj.progress.min(obj.required());
        }
        self
    }
}

fn canonical_campaign_map_name(map_name: &str) -> String {
    let mut base = normalize_map_name(map_name);
    if let Some(stripped) = base.strip_suffix(".umap") {
        base = stripped.to_string();
    }
    match base.as_str() {
        "glacialintro_p" | "glacialintro" | "glacial" | "glacialigloo" | "windshearwaste" => {
            "glacial_p".to_string()
        }
        "southernshelf" | "southernshelftown" => "southernshelf_p".to_string(),
        "sanctuary" => "sanctuary_p".to_string(),
        "threehornsdivide_p" | "threehornsdivide" | "threehorns" | "ice" => "ice_p".to_string(),
        _ => base,
    }
}

pub(super) fn campaign_map_matches(expected_map: &str, actual_map: &str) -> bool {
    let expected = canonical_campaign_map_name(expected_map);
    if expected.is_empty() {
        return true;
    }
    let actual = canonical_campaign_map_name(actual_map);
    !actual.is_empty() && expected == actual
}

fn campaign_tag_matches(expected_tag: &str, actual_tag: &str) -> bool {
    let expected = expected_tag.trim();
    let actual = actual_tag.trim();
    !expected.is_empty() && !actual.is_empty() && expected.eq_ignore_ascii_case(actual)
}

fn extracted_needs_int_expansion(def: &ExtractedMissionDef) -> bool {
    let has_token = |s: &str| s.contains("<Strings:") || s.contains("<StringAliasMap:");
    has_token(&def.name)
        || has_token(&def.summary)
        || has_token(&def.description)
        || def.turn_in_description.as_deref().is_some_and(has_token)
        || def
            .objectives
            .iter()
            .any(|o| has_token(&o.progress_message))
}

/// Builds the default opening campaign chain (`my_first_gun` -> `blindsided` ->
/// `cleaning_up_the_berg` -> `best_minion_ever`) alongside Sanctuary's Fire Mission
/// (`rock_paper_genocide_fire`) using neutral own-words `UNVERIFIED` host stand-ins ready for
/// runtime hydration via [`CampaignMissionRunner::hydrate_from_cooked`].
fn default_campaign_missions() -> Vec<CampaignMissionDef> {
    vec![
        CampaignMissionDef {
            id: "my_first_gun".to_string(),
            package_object_path: Some(CAMPAIGN_EP1_MY_FIRST_GUN_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "Glacial_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Opening Sidearm".to_string(),
            summary: "Recover a starter weapon from the glacier camp and clear the hostile beast."
                .to_string(),
            turn_in_summary: "Report back to Claptrap at the glacier camp.".to_string(),
            level: 1,
            is_plot: true,
            status: CampaignMissionStatus::Available,
            prerequisite_ids: Vec::new(),
            next_mission_ids: vec!["blindsided".to_string()],
            giver_npc: "Claptrap".to_string(),
            giver_map: "Glacial_P".to_string(),
            giver_location_uu: [0.0, 0.0, 120.0],
            turn_in_npc: "Claptrap".to_string(),
            turn_in_map: "Glacial_P".to_string(),
            turn_in_location_uu: [420.0, 180.0, 120.0],
            accept_dialog_toast: "Claptrap: Follow me to the supply locker for your first sidearm."
                .to_string(),
            ready_dialog_toast: "Claptrap: Threat cleared! Return to me to wrap up.".to_string(),
            turn_in_dialog_toast: "Claptrap: Well done! Next stop is the coastal settlement."
                .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "open_weapon_cabinet".to_string(),
                    label: "Open supply cabinet".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "claptrap_cabinet".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([360.0, 120.0, 120.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "collect_starter_pistol".to_string(),
                    label: "Take starter sidearm".to_string(),
                    kind: CampaignObjectiveKind::Collect {
                        item_tag: "starter_pistol".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([380.0, 120.0, 120.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_knuckle_dragger".to_string(),
                    label: "Defeat glacier beast leader".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "knuckle_dragger".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([1450.0, -240.0, 140.0]),
                    map_name: "Glacial_P".to_string(),
                },
            ],
            reward_xp: 150,
            reward_money: 45,
            reward_eridium: 0,
            reward_weapon_query: Some("Pistol".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "blindsided".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_BLINDSIDED_PATH.to_string()),
            source_packages: vec![
                "Startup".to_string(),
                "Glacial_P".to_string(),
                "SouthernShelf_P".to_string(),
            ],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Glacier Passage".to_string(),
            summary: "Cross from the glacier wastes to the coastal outpost and contact the guide."
                .to_string(),
            turn_in_summary: "Speak with Sir Hammerlock to complete the briefing.".to_string(),
            level: 2,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["my_first_gun".to_string()],
            next_mission_ids: vec!["cleaning_up_the_berg".to_string()],
            giver_npc: "Claptrap".to_string(),
            giver_map: "Glacial_P".to_string(),
            giver_location_uu: [420.0, 180.0, 120.0],
            turn_in_npc: "Sir Hammerlock".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [640.0, -320.0, 150.0],
            accept_dialog_toast: "Claptrap: Head through the gate to reach the coastal outpost."
                .to_string(),
            ready_dialog_toast:
                "Sir Hammerlock: Splendid, you made it. Turn in when you are ready.".to_string(),
            turn_in_dialog_toast:
                "Sir Hammerlock: Good timing; raiders have taken over the settlement.".to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "travel_southern_shelf".to_string(),
                    label: "Travel to coastal outpost".to_string(),
                    kind: CampaignObjectiveKind::TravelToMap {
                        map_name: "SouthernShelf_P".to_string(),
                    },
                    progress: 0,
                    waypoint_uu: Some([2200.0, 0.0, 140.0]),
                    map_name: "Glacial_P".to_string(),
                },
                CampaignObjective {
                    id: "talk_hammerlock".to_string(),
                    label: "Speak with Sir Hammerlock".to_string(),
                    kind: CampaignObjectiveKind::TalkToNpc {
                        npc_name: "Sir Hammerlock".to_string(),
                    },
                    progress: 0,
                    waypoint_uu: Some([640.0, -320.0, 150.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 220,
            reward_money: 65,
            reward_eridium: 0,
            reward_weapon_query: Some("Repeater".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "cleaning_up_the_berg".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_CLEANING_UP_THE_BERG_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "SouthernShelf_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Outpost Cleanup".to_string(),
            summary: "Clear the hostile raiders from the town perimeter and restore station power."
                .to_string(),
            turn_in_summary: "Report back to Sir Hammerlock in the coastal outpost.".to_string(),
            level: 3,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["blindsided".to_string()],
            next_mission_ids: vec!["best_minion_ever".to_string()],
            giver_npc: "Sir Hammerlock".to_string(),
            giver_map: "SouthernShelf_P".to_string(),
            giver_location_uu: [640.0, -320.0, 150.0],
            turn_in_npc: "Sir Hammerlock".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [640.0, -320.0, 150.0],
            accept_dialog_toast:
                "Sir Hammerlock: Drive the raiders out and restore the town power switch."
                    .to_string(),
            ready_dialog_toast:
                "Sir Hammerlock: Power is back online! Return to me for your reward.".to_string(),
            turn_in_dialog_toast:
                "Sir Hammerlock: The outpost is secure. Claptrap has your next route ready."
                    .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "clear_raiders".to_string(),
                    label: "Clear outpost raiders".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "bandit".to_string(),
                        required: 4,
                    },
                    progress: 0,
                    waypoint_uu: Some([1650.0, 420.0, 180.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
                CampaignObjective {
                    id: "restore_power".to_string(),
                    label: "Restore settlement power".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "town_power_switch".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([1920.0, 510.0, 180.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 360,
            reward_money: 110,
            reward_eridium: 1,
            reward_weapon_query: Some("Shotgun".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "best_minion_ever".to_string(),
            package_object_path: Some(CAMPAIGN_EP2_BEST_MINION_EVER_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "SouthernShelf_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: "Shipyard Assault".to_string(),
            summary: "Breach the coastal fortress gate and defeat the shipyard warlord."
                .to_string(),
            turn_in_summary: "Meet Claptrap at the shipyard dock to claim your reward.".to_string(),
            level: 4,
            is_plot: true,
            status: CampaignMissionStatus::Locked,
            prerequisite_ids: vec!["cleaning_up_the_berg".to_string()],
            next_mission_ids: Vec::new(),
            giver_npc: "Claptrap".to_string(),
            giver_map: "SouthernShelf_P".to_string(),
            giver_location_uu: [720.0, -280.0, 150.0],
            turn_in_npc: "Claptrap".to_string(),
            turn_in_map: "SouthernShelf_P".to_string(),
            turn_in_location_uu: [4800.0, 1200.0, 320.0],
            accept_dialog_toast:
                "Claptrap: Breach the fortress barrier and reclaim our vessel from the warlord."
                    .to_string(),
            ready_dialog_toast: "Claptrap: The warlord is down! Meet me at the dock.".to_string(),
            turn_in_dialog_toast: "Claptrap: The route toward Sanctuary is open!".to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "breach_shipyard_gate".to_string(),
                    label: "Breach shipyard barrier".to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "shipyard_cannon".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([3100.0, 820.0, 220.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_captain_flynt".to_string(),
                    label: "Defeat shipyard warlord".to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "captain_flynt".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some([4450.0, 1140.0, 320.0]),
                    map_name: "SouthernShelf_P".to_string(),
                },
            ],
            reward_xp: 640,
            reward_money: 240,
            reward_eridium: 2,
            reward_weapon_query: Some("SMG".to_string()),
            hydrated_from_game_data: false,
        },
        CampaignMissionDef {
            id: "rock_paper_genocide_fire".to_string(),
            package_object_path: Some(SANCTUARY_FIRE_MISSION_PATH.to_string()),
            source_packages: vec!["Startup".to_string(), "Sanctuary_P".to_string()],
            // UNVERIFIED own-words fallback (hydrated from installed Startup.upk at runtime).
            title: FALLBACK_MISSION_TITLE.to_string(),
            summary: FALLBACK_MISSION_SUMMARY.to_string(),
            turn_in_summary: FALLBACK_TURN_IN_DESCRIPTION.to_string(),
            level: 8,
            is_plot: false,
            status: CampaignMissionStatus::Available,
            prerequisite_ids: Vec::new(),
            next_mission_ids: Vec::new(),
            giver_npc: DEFAULT_GIVER_NAME.to_string(),
            giver_map: "Sanctuary_P".to_string(),
            giver_location_uu: DEFAULT_GIVER_LOCATION,
            turn_in_npc: DEFAULT_GIVER_NAME.to_string(),
            turn_in_map: "Sanctuary_P".to_string(),
            turn_in_location_uu: DEFAULT_GIVER_LOCATION,
            accept_dialog_toast:
                "Marcus: Step into the range and test incendiary rounds on the target.".to_string(),
            ready_dialog_toast: "Marcus: Target neutralized. Come back to collect your payout."
                .to_string(),
            turn_in_dialog_toast: "Marcus: Training complete. Keep that fire power handy."
                .to_string(),
            objectives: vec![
                CampaignObjective {
                    id: "enter_firing_range".to_string(),
                    label: FALLBACK_GO_TO_RANGE_LABEL.to_string(),
                    kind: CampaignObjectiveKind::Interact {
                        target_tag: "sanctuary_firing_range".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some(DEFAULT_RANGE_CENTER),
                    map_name: "Sanctuary_P".to_string(),
                },
                CampaignObjective {
                    id: "defeat_range_target".to_string(),
                    label: FALLBACK_KILL_TARGET_LABEL.to_string(),
                    kind: CampaignObjectiveKind::Kill {
                        target_tag: "range_target".to_string(),
                        required: 1,
                    },
                    progress: 0,
                    waypoint_uu: Some(DEFAULT_RANGE_CENTER),
                    map_name: "Sanctuary_P".to_string(),
                },
            ],
            reward_xp: 395,
            reward_money: 0,
            reward_eridium: 0,
            reward_weapon_query: Some("Fire Pistol".to_string()),
            hydrated_from_game_data: false,
        },
    ]
}

/// Reusable, data-driven campaign multi-mission engine driving Borderlands 2's opening campaign
/// chain (`my_first_gun` -> `blindsided` -> `cleaning_up_the_berg` -> `best_minion_ever`)
/// alongside Sanctuary's Fire Mission (`rock_paper_genocide_fire`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). All default coordinates, own-words fallback strings,
/// and objective tags are **UNVERIFIED** host stand-ins (`AGENTS.md` rule 7). Real
/// `MissionDefinition` titles, summaries, levels, XP, and credits are hydrated at runtime from the
/// player's installed `.upk`/`.int` files via [`Self::hydrate_from_cooked`] without embedding any
/// game prose in tracked source (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignMissionRunner {
    missions: Vec<CampaignMissionDef>,
    active_mission_id: Option<String>,
    dialog_toasts: Vec<String>,
    /// True while live VM-native `KismetRuntime` holds dialog authority on the active map,
    /// suppressing redundant stand-in dialog toasts (`Phase 4A`; **UNVERIFIED**).
    kismet_live_authority: bool,
    revision: u64,
}

impl Default for CampaignMissionRunner {
    fn default() -> Self {
        Self::new()
    }
}

impl CampaignMissionRunner {
    /// Creates a new runner loaded with the default opening campaign chain and Sanctuary Fire
    /// Mission definitions (`UNVERIFIED` host stand-ins until [`Self::hydrate_from_cooked`] runs).
    pub fn new() -> Self {
        Self::from_missions(default_campaign_missions())
    }

    /// Creates a data-driven runner from caller-supplied [`CampaignMissionDef`] definitions.
    pub fn from_missions(missions: Vec<CampaignMissionDef>) -> Self {
        let missions: Vec<CampaignMissionDef> = missions
            .into_iter()
            .map(CampaignMissionDef::sanitized)
            .collect();
        let active_mission_id = Self::pick_initial_tracked_id(&missions);
        Self {
            missions,
            active_mission_id,
            dialog_toasts: Vec::new(),
            kismet_live_authority: false,
            revision: 1,
        }
    }

    /// Enables or disables live VM-native Kismet dialog authority so redundant stand-in dialog
    /// toasts stay suppressed while real cooked Kismet drives map audio/subtitles (`Phase 4A`).
    pub fn set_kismet_live_authority(&mut self, active: bool) {
        self.kismet_live_authority = active;
    }

    /// Returns `true` when live VM-native Kismet owns dialog triggers (`Phase 4A`).
    pub const fn kismet_live_authority(&self) -> bool {
        self.kismet_live_authority
    }

    fn pick_initial_tracked_id(missions: &[CampaignMissionDef]) -> Option<String> {
        missions
            .iter()
            .find(|m| {
                matches!(
                    m.status,
                    CampaignMissionStatus::Active | CampaignMissionStatus::ReadyToTurnIn
                )
            })
            .or_else(|| {
                missions
                    .iter()
                    .find(|m| m.is_plot && m.status == CampaignMissionStatus::Available)
            })
            .or_else(|| {
                missions
                    .iter()
                    .find(|m| m.status == CampaignMissionStatus::Available)
            })
            .map(|m| m.id.clone())
    }

    /// Hydrates localized titles, summaries, levels, XP, credits, and objective labels for every
    /// mission with a `package_object_path` from the player's installed `CookedPCConsole` folder
    /// using [`PackageStore`] and [`ow_assets::mission_log`].
    ///
    /// Gracefully skips absent directories or missing packages, retaining clean own-words
    /// `UNVERIFIED` fallback labels when game data is unavailable. Returns the number of missions
    /// hydrated.
    pub fn hydrate_from_cooked(&mut self, cooked: &Path) -> usize {
        if !cooked.is_dir() {
            return 0;
        }
        let mut store = PackageStore::open(cooked.to_path_buf()).ok();
        let mut hydrated_count = 0usize;

        for mission in &mut self.missions {
            let Some(obj_path) = mission.package_object_path.clone() else {
                continue;
            };
            let mut extracted: Option<ExtractedMissionDef> = None;

            // Fast cached PackageStore path (avoids re-parsing Startup.upk per mission).
            if let Some(ref mut pkg_store) = store {
                let mut candidate_stems: Vec<String> = Vec::new();
                for stem in &mission.source_packages {
                    if !stem.trim().is_empty()
                        && !candidate_stems
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(stem))
                    {
                        candidate_stems.push(stem.clone());
                    }
                }
                for default_stem in ["Startup", "Sanctuary_P"] {
                    if !candidate_stems
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(default_stem))
                    {
                        candidate_stems.push(default_stem.to_string());
                    }
                }
                for map_stem in [&mission.giver_map, &mission.turn_in_map] {
                    if !map_stem.trim().is_empty()
                        && !candidate_stems
                            .iter()
                            .any(|s| s.eq_ignore_ascii_case(map_stem))
                    {
                        candidate_stems.push(map_stem.clone());
                    }
                }

                for stem in &candidate_stems {
                    let Ok(pkg_name) = PackageName::parse(stem) else {
                        continue;
                    };
                    let Ok(pkg_id) = pkg_store.load(&pkg_name) else {
                        continue;
                    };
                    let pkg = pkg_store.get(pkg_id);
                    if let Ok(Some(def)) = extract_mission_definition_from_package(pkg, &obj_path) {
                        extracted = Some(def);
                        break;
                    }
                }
            }

            // Fall back to `extract_mission_definition` when not found above OR when `.int`
            // `<Strings:...>` / `<StringAliasMap:...>` localization tokens need expansion.
            if extracted.is_none() || extracted.as_ref().is_some_and(extracted_needs_int_expansion)
            {
                if let Ok(Some(expanded)) = extract_mission_definition(cooked, &obj_path) {
                    extracted = Some(expanded);
                }
            }

            if let Some(def) = extracted {
                mission.apply_extracted_definition(&def);
                hydrated_count += 1;
            }
        }

        if hydrated_count > 0 {
            self.bump_revision();
        }
        hydrated_count
    }

    /// Monotonically increasing revision counter bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// All mission definitions managed by this runner in deterministic order.
    pub fn missions(&self) -> &[CampaignMissionDef] {
        &self.missions
    }

    /// Looks up a mission by ID (case-insensitive).
    pub fn mission(&self, mission_id: &str) -> Option<&CampaignMissionDef> {
        let needle = mission_id.trim();
        self.missions
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(needle))
    }

    /// Looks up a mutable mission by ID (case-insensitive).
    pub fn mission_mut(&mut self, mission_id: &str) -> Option<&mut CampaignMissionDef> {
        let needle = mission_id.trim();
        self.missions
            .iter_mut()
            .find(|m| m.id.eq_ignore_ascii_case(needle))
    }

    /// ID of the currently tracked HUD/waypoint mission, if any.
    pub fn active_mission_id(&self) -> Option<&str> {
        self.active_mission_id.as_deref()
    }

    /// Selects a non-`Locked`, non-`Completed` mission as the active tracked HUD mission.
    pub fn set_active_mission(&mut self, mission_id: &str) -> bool {
        let needle = mission_id.trim();
        let Some(found) = self.missions.iter().find(|m| {
            m.id.eq_ignore_ascii_case(needle)
                && matches!(
                    m.status,
                    CampaignMissionStatus::Available
                        | CampaignMissionStatus::Active
                        | CampaignMissionStatus::ReadyToTurnIn
                )
        }) else {
            return false;
        };
        let next_id = found.id.clone();
        if self.active_mission_id.as_deref() != Some(next_id.as_str()) {
            self.active_mission_id = Some(next_id);
            self.bump_revision();
        }
        true
    }

    /// Drains buffered subtitle/dialog toasts emitted across recent mission transitions.
    pub fn drain_dialog_toasts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.dialog_toasts)
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn push_dialog_toast(&mut self, toast: String) {
        if self.kismet_live_authority || toast.is_empty() {
            return;
        }
        if self.dialog_toasts.len() >= MAX_CAMPAIGN_DIALOG_TOASTS {
            self.dialog_toasts.remove(0);
        }
        self.dialog_toasts.push(toast);
    }

    /// Accepts an [`CampaignMissionStatus::Available`] mission (`Available -> Active`), tracks it
    /// on the HUD, and returns its accept subtitle/dialog toast.
    ///
    /// Returns `None` without mutating state if `mission_id` is unknown or not `Available`.
    pub fn accept_mission(&mut self, mission_id: &str) -> Option<String> {
        let needle = mission_id.trim();
        let idx = self
            .missions
            .iter()
            .position(|m| m.id.eq_ignore_ascii_case(needle))?;
        if self.missions[idx].status != CampaignMissionStatus::Available {
            return None;
        }
        for obj in &mut self.missions[idx].objectives {
            obj.progress = 0;
        }
        self.missions[idx].status = if self.missions[idx].objectives.is_empty() {
            CampaignMissionStatus::ReadyToTurnIn
        } else {
            CampaignMissionStatus::Active
        };
        let canonical_id = self.missions[idx].id.clone();
        let title = self.missions[idx].title.clone();
        let dialog = self.missions[idx].accept_dialog_toast.clone();
        self.active_mission_id = Some(canonical_id);

        let toast = if dialog.trim().is_empty() {
            format!("Mission Accepted: {title}")
        } else {
            format!("Mission Accepted: {title} - {dialog}")
        };
        self.push_dialog_toast(toast.clone());
        self.bump_revision();
        Some(toast)
    }

    /// Internal sequential objective advancement across all [`CampaignMissionStatus::Active`]
    /// missions. Only each active mission's **first incomplete objective** may advance, rejecting
    /// out-of-order and duplicate/excess progress deterministically.
    fn advance_active_objectives<F>(&mut self, mut try_advance: F) -> Vec<String>
    where
        F: FnMut(&CampaignObjective) -> Option<u32>,
    {
        let mut emitted = Vec::new();
        let mut mutated = false;

        for mission in &mut self.missions {
            if mission.status != CampaignMissionStatus::Active {
                continue;
            }
            let Some(obj_idx) = mission.objectives.iter().position(|o| !o.is_complete()) else {
                continue;
            };
            let delta = {
                let obj = &mission.objectives[obj_idx];
                match try_advance(obj) {
                    Some(d) if d > 0 => d,
                    _ => continue,
                }
            };
            let req = mission.objectives[obj_idx].required();
            let before = mission.objectives[obj_idx].progress;
            if before >= req {
                continue;
            }
            let after = before.saturating_add(delta).min(req);
            if after == before {
                continue;
            }
            mission.objectives[obj_idx].progress = after;
            mutated = true;

            let obj_line = mission.objectives[obj_idx].tracker_line();
            let progress_toast = if after >= req {
                format!("Objective Complete: {obj_line}")
            } else {
                format!("Objective Updated: {obj_line}")
            };
            emitted.push(progress_toast);

            if mission.all_objectives_complete() {
                mission.status = CampaignMissionStatus::ReadyToTurnIn;
                let ready_toast = if mission.ready_dialog_toast.trim().is_empty() {
                    format!(
                        "Mission Ready to Turn In: {} ({})",
                        mission.title, mission.turn_in_npc
                    )
                } else {
                    format!(
                        "Mission Ready to Turn In: {} - {}",
                        mission.title, mission.ready_dialog_toast
                    )
                };
                emitted.push(ready_toast);
            }
        }

        if mutated {
            for toast in &emitted {
                self.push_dialog_toast(toast.clone());
            }
            self.bump_revision();
        }
        emitted
    }

    /// Credits one enemy kill matching `target_tag` on `current_map` against active sequential
    /// [`CampaignObjectiveKind::Kill`] objectives, returning emitted subtitle/progress toasts.
    pub fn record_kill(&mut self, target_tag: &str, current_map: &str) -> Vec<String> {
        if target_tag.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Kill {
                target_tag: expected,
                ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, target_tag) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits `count` collected items matching `item_tag` on `current_map` against active
    /// sequential [`CampaignObjectiveKind::Collect`] objectives, returning emitted toasts.
    pub fn record_collect(
        &mut self,
        item_tag: &str,
        count: u32,
        current_map: &str,
    ) -> Vec<String> {
        if item_tag.trim().is_empty() || count == 0 {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Collect {
                item_tag: expected, ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, item_tag) =>
            {
                Some(count)
            }
            _ => None,
        })
    }

    /// Credits one world interaction matching `target_tag` on `current_map` against active
    /// sequential [`CampaignObjectiveKind::Interact`] (or matching [`CampaignObjectiveKind::TalkToNpc`])
    /// objectives, returning emitted toasts.
    pub fn record_interact(&mut self, target_tag: &str, current_map: &str) -> Vec<String> {
        if target_tag.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::Interact {
                target_tag: expected,
                ..
            } if campaign_map_matches(&obj.map_name, current_map)
                && campaign_tag_matches(expected, target_tag) =>
            {
                Some(1)
            }
            CampaignObjectiveKind::TalkToNpc { npc_name }
                if campaign_map_matches(&obj.map_name, current_map)
                    && campaign_tag_matches(npc_name, target_tag) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits speaking with `npc_name` on `current_map` against active sequential
    /// [`CampaignObjectiveKind::TalkToNpc`] objectives, returning emitted toasts.
    pub fn record_talk_to_npc(&mut self, npc_name: &str, current_map: &str) -> Vec<String> {
        if npc_name.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::TalkToNpc { npc_name: expected }
                if campaign_map_matches(&obj.map_name, current_map)
                    && campaign_tag_matches(expected, npc_name) =>
            {
                Some(1)
            }
            _ => None,
        })
    }

    /// Credits arriving on `map_name` against active sequential
    /// [`CampaignObjectiveKind::TravelToMap`] objectives, returning emitted toasts.
    pub fn record_map_arrival(&mut self, map_name: &str) -> Vec<String> {
        if map_name.trim().is_empty() {
            return Vec::new();
        }
        self.advance_active_objectives(|obj| match &obj.kind {
            CampaignObjectiveKind::TravelToMap {
                map_name: destination,
            } if campaign_map_matches(destination, map_name) => Some(1),
            _ => None,
        })
    }

    fn all_prerequisites_completed(&self, prereqs: &[String]) -> bool {
        prereqs.iter().all(|req_id| {
            self.missions.iter().any(|m| {
                m.id.eq_ignore_ascii_case(req_id) && m.status == CampaignMissionStatus::Completed
            })
        })
    }

    /// Turns in a [`CampaignMissionStatus::ReadyToTurnIn`] mission (`ReadyToTurnIn -> Completed`),
    /// unlocks any dependent next missions in the chain, automatically advances the tracked HUD
    /// mission, emits a turn-in subtitle toast, and returns the [`MissionRewardPayout`].
    ///
    /// Returns `None` without mutating state if `mission_id` is unknown or not `ReadyToTurnIn`.
    pub fn turn_in_mission(&mut self, mission_id: &str) -> Option<MissionRewardPayout> {
        let needle = mission_id.trim();
        let idx = self
            .missions
            .iter()
            .position(|m| m.id.eq_ignore_ascii_case(needle))?;
        if self.missions[idx].status != CampaignMissionStatus::ReadyToTurnIn {
            return None;
        }

        self.missions[idx].status = CampaignMissionStatus::Completed;
        for obj in &mut self.missions[idx].objectives {
            obj.progress = obj.required();
        }

        let canonical_id = self.missions[idx].id.clone();
        let mission_title = self.missions[idx].title.clone();
        let xp = self.missions[idx].reward_xp;
        let money = self.missions[idx].reward_money;
        let eridium = self.missions[idx].reward_eridium;
        let reward_weapon_query = self.missions[idx].reward_weapon_query.clone();
        let explicit_next = self.missions[idx].next_mission_ids.clone();
        let turn_in_dialog = self.missions[idx].turn_in_dialog_toast.clone();

        // Determine which locked missions now have all prerequisites satisfied or are explicitly chained.
        let mut to_unlock = Vec::new();
        for (i, candidate) in self.missions.iter().enumerate() {
            if candidate.status != CampaignMissionStatus::Locked {
                continue;
            }
            let explicitly_chained = explicit_next
                .iter()
                .any(|next_id| next_id.eq_ignore_ascii_case(&candidate.id));
            let prereqs_met = if candidate.prerequisite_ids.is_empty() {
                explicitly_chained
            } else {
                self.all_prerequisites_completed(&candidate.prerequisite_ids)
            };
            if prereqs_met {
                to_unlock.push(i);
            }
        }

        let mut unlocked_missions = Vec::with_capacity(to_unlock.len());
        for i in to_unlock {
            self.missions[i].status = CampaignMissionStatus::Available;
            unlocked_missions.push(self.missions[i].id.clone());
        }

        // Automatically advance the active tracked mission if the turned-in mission was tracked.
        let was_tracked = self
            .active_mission_id
            .as_deref()
            .is_none_or(|id| id.eq_ignore_ascii_case(&canonical_id));
        if was_tracked {
            self.active_mission_id = unlocked_missions
                .first()
                .cloned()
                .or_else(|| Self::pick_initial_tracked_id(&self.missions));
        }

        let mut payout_toast = format!("Mission Complete: {mission_title} (+{xp} XP");
        if money > 0 {
            payout_toast.push_str(&format!(", +${money}"));
        }
        if eridium > 0 {
            payout_toast.push_str(&format!(", +{eridium} Eridium"));
        }
        payout_toast.push(')');
        if !turn_in_dialog.trim().is_empty() {
            payout_toast.push_str(" - ");
            payout_toast.push_str(turn_in_dialog.trim());
        }
        self.push_dialog_toast(payout_toast);
        self.bump_revision();

        Some(MissionRewardPayout {
            mission_id: canonical_id,
            mission_title,
            xp,
            money,
            eridium,
            reward_weapon_query,
            unlocked_missions,
        })
    }

    fn mission_waypoint_for_map(
        mission: &CampaignMissionDef,
        map_name: &str,
    ) -> Option<([f64; 3], String)> {
        match mission.status {
            CampaignMissionStatus::Active => {
                let obj = mission.active_objective()?;
                if !campaign_map_matches(&obj.map_name, map_name) {
                    return None;
                }
                let wp = obj.waypoint_uu?;
                if all_finite_v3(wp) {
                    Some((wp, obj.label.clone()))
                } else {
                    None
                }
            }
            CampaignMissionStatus::ReadyToTurnIn => {
                if !campaign_map_matches(&mission.turn_in_map, map_name) {
                    return None;
                }
                if all_finite_v3(mission.turn_in_location_uu) {
                    Some((
                        mission.turn_in_location_uu,
                        format!("Turn In: {}", mission.turn_in_npc),
                    ))
                } else {
                    None
                }
            }
            CampaignMissionStatus::Locked
            | CampaignMissionStatus::Available
            | CampaignMissionStatus::Completed => None,
        }
    }

    fn active_waypoint_with_status_for_map(
        &self,
        map_name: &str,
    ) -> Option<([f64; 3], String, CampaignMissionStatus)> {
        if map_name.trim().is_empty() {
            return None;
        }
        if let Some(tracked_id) = self.active_mission_id.as_deref()
            && let Some(tracked) = self.mission(tracked_id)
            && matches!(
                tracked.status,
                CampaignMissionStatus::Active | CampaignMissionStatus::ReadyToTurnIn
            )
        {
            return Self::mission_waypoint_for_map(tracked, map_name)
                .map(|(pos, label)| (pos, label, tracked.status));
        }
        self.missions.iter().find_map(|m| {
            Self::mission_waypoint_for_map(m, map_name)
                .map(|(pos, label)| (pos, label, m.status))
        })
    }

    /// Returns the active HUD/minimap objective waypoint diamond `(location_uu, label)` for
    /// `map_name`, scoped to the tracked active/turn-in mission (or the first active/turn-in
    /// mission on `map_name` when no active mission is explicitly tracked).
    pub fn active_waypoint_for_map(&self, map_name: &str) -> Option<([f64; 3], String)> {
        self.active_waypoint_with_status_for_map(map_name)
            .map(|(pos, label, _)| (pos, label))
    }

    /// Returns all world-space NPC `!` (`Available`) and `?` (`ReadyToTurnIn`) markers for
    /// `map_name` in deterministic mission order.
    pub fn npc_markers_for_map(&self, map_name: &str) -> Vec<NpcWorldMarker> {
        if map_name.trim().is_empty() {
            return Vec::new();
        }
        let mut markers = Vec::new();
        for mission in &self.missions {
            match mission.status {
                CampaignMissionStatus::Available => {
                    if campaign_map_matches(&mission.giver_map, map_name)
                        && all_finite_v3(mission.giver_location_uu)
                    {
                        markers.push(NpcWorldMarker {
                            mission_id: mission.id.clone(),
                            npc_name: mission.giver_npc.clone(),
                            location_uu: mission.giver_location_uu,
                            map_name: mission.giver_map.clone(),
                            kind: NpcMarkerKind::AvailableExclamation,
                        });
                    }
                }
                CampaignMissionStatus::ReadyToTurnIn => {
                    if campaign_map_matches(&mission.turn_in_map, map_name)
                        && all_finite_v3(mission.turn_in_location_uu)
                    {
                        markers.push(NpcWorldMarker {
                            mission_id: mission.id.clone(),
                            npc_name: mission.turn_in_npc.clone(),
                            location_uu: mission.turn_in_location_uu,
                            map_name: mission.turn_in_map.clone(),
                            kind: NpcMarkerKind::TurnInQuestion,
                        });
                    }
                }
                CampaignMissionStatus::Locked
                | CampaignMissionStatus::Active
                | CampaignMissionStatus::Completed => {}
            }
        }
        markers
    }

    /// Projects [`Self::npc_markers_for_map`] and [`Self::active_waypoint_for_map`] into
    /// [`MapLandmark`] entries for `Bl2MapDriver` / `MapTabView`.
    pub fn map_landmarks_for_map(&self, map_name: &str) -> Vec<MapLandmark> {
        let mut landmarks: Vec<MapLandmark> = self
            .npc_markers_for_map(map_name)
            .into_iter()
            .map(|marker| MapLandmarkView {
                label: marker.npc_name,
                kind: marker.kind.landmark_kind().to_string(),
                position: v3_to_f32(marker.location_uu),
            })
            .collect();
        if let Some((pos, label, status)) = self.active_waypoint_with_status_for_map(map_name)
            && status == CampaignMissionStatus::Active
        {
            landmarks.push(MapLandmarkView {
                label,
                kind: "objective".to_string(),
                position: v3_to_f32(pos),
            });
        }
        landmarks
    }

    /// Returns `(mission_title, objective_progress_lines)` for the HUD mission tracker (e.g.
    /// `("Outpost Cleanup", vec!["Clear outpost raiders [2/4]", "Restore settlement power [0/1]"])`).
    pub fn hud_tracker_lines(&self) -> (String, Vec<String>) {
        let tracked = self
            .active_mission_id
            .as_deref()
            .and_then(|id| self.mission(id))
            .filter(|m| {
                matches!(
                    m.status,
                    CampaignMissionStatus::Available
                        | CampaignMissionStatus::Active
                        | CampaignMissionStatus::ReadyToTurnIn
                )
            })
            .or_else(|| {
                self.missions.iter().find(|m| {
                    matches!(
                        m.status,
                        CampaignMissionStatus::Active
                            | CampaignMissionStatus::ReadyToTurnIn
                            | CampaignMissionStatus::Available
                    )
                })
            });

        let Some(mission) = tracked else {
            return (String::new(), Vec::new());
        };

        match mission.status {
            CampaignMissionStatus::Available => (
                mission.title.clone(),
                vec![format!("Accept mission from {}", mission.giver_npc)],
            ),
            CampaignMissionStatus::Active => (
                mission.title.clone(),
                mission
                    .objectives
                    .iter()
                    .map(CampaignObjective::tracker_line)
                    .collect(),
            ),
            CampaignMissionStatus::ReadyToTurnIn => {
                let mut lines: Vec<String> = mission
                    .objectives
                    .iter()
                    .map(CampaignObjective::tracker_line)
                    .collect();
                lines.push(format!("Turn in to {}", mission.turn_in_npc));
                (mission.title.clone(), lines)
            }
            CampaignMissionStatus::Locked | CampaignMissionStatus::Completed => {
                (String::new(), Vec::new())
            }
        }
    }

    /// Builds a [`MissionTrackerState`] snapshot for `Bl2HudDriver` from the currently tracked
    /// mission while it is [`CampaignMissionStatus::Active`] or
    /// [`CampaignMissionStatus::ReadyToTurnIn`].
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        let mission = self
            .active_mission_id
            .as_deref()
            .and_then(|id| self.mission(id))?;
        match mission.status {
            CampaignMissionStatus::Active => {
                let lines = mission
                    .objectives
                    .iter()
                    .map(|obj| MissionTrackerLine::new(obj.tracker_line(), obj.is_complete(), false))
                    .collect();
                Some(MissionTrackerState::new(mission.title.clone(), lines))
            }
            CampaignMissionStatus::ReadyToTurnIn => {
                let lines = mission
                    .objectives
                    .iter()
                    .map(|obj| MissionTrackerLine::new(obj.tracker_line(), true, false))
                    .collect();
                let mut state = MissionTrackerState::new(mission.title.clone(), lines);
                state.turn_in = true;
                Some(state)
            }
            CampaignMissionStatus::Locked
            | CampaignMissionStatus::Available
            | CampaignMissionStatus::Completed => None,
        }
    }

    /// Exports completed mission IDs in deterministic definition order for save-slot persistence.
    pub fn export_completed_ids(&self) -> Vec<String> {
        self.missions
            .iter()
            .filter(|m| m.status == CampaignMissionStatus::Completed)
            .map(|m| m.id.clone())
            .collect()
    }

    /// Restores campaign completion state from a saved list of completed mission IDs, unlocking
    /// every mission whose prerequisites are satisfied and selecting the next tracked mission.
    pub fn import_completed_ids(&mut self, ids: &[String]) {
        let completed_set: BTreeSet<String> = ids
            .iter()
            .map(|id| id.trim().to_ascii_lowercase())
            .filter(|id| !id.is_empty())
            .collect();

        for mission in &mut self.missions {
            if completed_set.contains(&mission.id.to_ascii_lowercase()) {
                mission.status = CampaignMissionStatus::Completed;
                for obj in &mut mission.objectives {
                    obj.progress = obj.required();
                }
            } else {
                mission.status = CampaignMissionStatus::Locked;
                for obj in &mut mission.objectives {
                    obj.progress = 0;
                }
            }
        }

        let mut unlock_indices = Vec::new();
        for (idx, mission) in self.missions.iter().enumerate() {
            if mission.status == CampaignMissionStatus::Completed {
                continue;
            }
            let unlocked = mission.prerequisite_ids.is_empty()
                || self.all_prerequisites_completed(&mission.prerequisite_ids);
            if unlocked {
                unlock_indices.push(idx);
            }
        }
        for idx in unlock_indices {
            self.missions[idx].status = CampaignMissionStatus::Available;
        }

        self.active_mission_id = Self::pick_initial_tracked_id(&self.missions);
        self.dialog_toasts.clear();
        self.bump_revision();
    }
}

// ------------------------------------------------------------------------------------------------ Part 7: Sanctuary Hub Interaction Director (lane P5-18)

/// Canonical named NPCs placed in Sanctuary (`Sanctuary_Dynamic.upk` `WillowAIPawn` &
/// `AIClassDefinition` exports plus `InteractiveObj_CrazyEarl_BlackMarket`; object names only,
/// `AGENTS.md` rule 1; runtime hub interaction routing `UNVERIFIED` in live game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SanctuaryHubNpcKind {
    Roland,
    Lilith,
    Scooter,
    Marcus,
    Moxxi,
    DrZed,
    Tannis,
    Claptrap,
    CrazyEarl,
    SirHammerlock,
}

impl SanctuaryHubNpcKind {
    /// All canonical Sanctuary hub NPCs in deterministic order.
    pub const ALL: [SanctuaryHubNpcKind; 10] = [
        Self::Roland,
        Self::Lilith,
        Self::Scooter,
        Self::Marcus,
        Self::Moxxi,
        Self::DrZed,
        Self::Tannis,
        Self::Claptrap,
        Self::CrazyEarl,
        Self::SirHammerlock,
    ];

    /// Cooked `Sanctuary_Dynamic.upk` archetype or interactive-object path (object names only,
    /// `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn cooked_archetype_path(self) -> &'static str {
        match self {
            Self::Roland => "GD_RolandNPC.Character.Pawn_RolandNPC",
            Self::Lilith => "GD_LilithNPC.Character.Pawn_LilithNPC",
            Self::Scooter => "GD_Scooter.Character.Pawn_Scooter",
            Self::Marcus => "GD_Marcus.Character.Pawn_Marcus",
            Self::Moxxi => "GD_Moxxi.Character.Pawn_Moxxi",
            Self::DrZed => "GD_Zed.Character.Pawn_Zed",
            Self::Tannis => "GD_TannisNPC.Character.Pawn_TannisNPC",
            Self::Claptrap => "GD_ClapTrap.Character.Pawn_ClapTrap",
            Self::CrazyEarl => {
                "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
            }
            Self::SirHammerlock => "GD_Hammerlock.Character.Pawn_Hammerlock",
        }
    }

    /// Cooked `AIClassDefinition.DefaultDisplayName` from `Sanctuary_Dynamic.upk` (NPC name only,
    /// `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Roland => "Roland",
            Self::Lilith => "Lilith",
            Self::Scooter => "Scooter",
            Self::Marcus => "Marcus Kincaid",
            Self::Moxxi => "Moxxi",
            Self::DrZed => "Dr. Zed",
            Self::Tannis => "Dr. Patricia Tannis",
            Self::Claptrap => "Claptrap",
            Self::CrazyEarl => "Crazy Earl",
            Self::SirHammerlock => "Sir Hammerlock",
        }
    }

    /// Short mission-giver key matching `CampaignMissionDef::giver_npc` / `MissionDefinition.MissionGiver`.
    pub const fn mission_giver_key(self) -> &'static str {
        match self {
            Self::Roland => "Roland",
            Self::Lilith => "Lilith",
            Self::Scooter => "Scooter",
            Self::Marcus => "Marcus",
            Self::Moxxi => "Moxxi",
            Self::DrZed => "Dr. Zed",
            Self::Tannis => "Tannis",
            Self::Claptrap => "Claptrap",
            Self::CrazyEarl => "Crazy Earl",
            Self::SirHammerlock => "Sir Hammerlock",
        }
    }

    /// Cooked `AIClassDefinition.GroundSpeed` (uu/s) decoded from `Sanctuary_Dynamic.upk`
    /// (`0.0` for Crazy Earl's stationary blast-door market; `UNVERIFIED` in live game).
    pub const fn cooked_ground_speed_uu(self) -> f64 {
        match self {
            Self::Roland | Self::Scooter | Self::Marcus | Self::DrZed | Self::SirHammerlock => {
                294.0
            }
            Self::Lilith | Self::Tannis => 190.0,
            Self::Moxxi => 234.0,
            Self::Claptrap => 450.0,
            Self::CrazyEarl => 0.0,
        }
    }

    /// Neutral own-words hub role summary (`UNVERIFIED` host stand-in; zero verbatim game dialogue,
    /// `AGENTS.md` rule 1).
    pub const fn hub_role_summary(self) -> &'static str {
        match self {
            Self::Roland => "Crimson Raiders HQ commander and plot mission giver.",
            Self::Lilith => "Crimson Raiders Siren advisor and story mission giver.",
            Self::Scooter => "Sanctuary garage mechanic and Catch-A-Ride mission giver.",
            Self::Marcus => "Munitions dealer and elemental firing-range instructor.",
            Self::Moxxi => "Bar proprietor hosting the tip jar and slot machines.",
            Self::DrZed => "Sanctuary medical clinic operator and side mission giver.",
            Self::Tannis => "Eridian researcher stationed in Crimson Raiders HQ.",
            Self::Claptrap => "Caretaker of the cross-character transfer stash and town errands.",
            Self::CrazyEarl => "Black Market vendor trading SDU upgrades for Eridium.",
            Self::SirHammerlock => "Pandora naturalist and hunting side mission giver.",
        }
    }

    /// Neutral own-words ambient hub greeting emitted when no mission accept/turn-in is active
    /// (`UNVERIFIED` host stand-in; zero verbatim game dialogue, `AGENTS.md` rule 1).
    pub const fn neutral_greeting_toast(self) -> &'static str {
        match self {
            Self::Roland => "Roland: Sanctuary defenses are holding. Check the HQ board for orders.",
            Self::Lilith => "Lilith: Stay sharp out there, Vault Hunter.",
            Self::Scooter => "Scooter: Garage is open whenever you need vehicle work.",
            Self::Marcus => "Marcus: Browse munitions or step downstairs to test elemental weapons.",
            Self::Moxxi => "Moxxi: Welcome to the bar. Try the slot machines or leave a tip.",
            Self::DrZed => "Dr. Zed: Patch yourself up at the med vendor before heading out.",
            Self::Tannis => "Tannis: Bring back any Eridian readings you uncover outside town.",
            Self::Claptrap => "Claptrap: My transfer stash is ready whenever you want to trade gear.",
            Self::CrazyEarl => "Crazy Earl: Bring Eridium if you want SDU upgrades.",
            Self::SirHammerlock => "Sir Hammerlock: Let me know if you are up for a field expedition.",
        }
    }

    /// Matches a runtime actor object path, archetype path, or short display name to a
    /// [`SanctuaryHubNpcKind`] (case-insensitive).
    pub fn from_actor_hint(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if low.contains("roland") {
            Some(Self::Roland)
        } else if low.contains("lilith") {
            Some(Self::Lilith)
        } else if low.contains("scooter") {
            Some(Self::Scooter)
        } else if low.contains("marcus") {
            Some(Self::Marcus)
        } else if low.contains("moxxi") && !low.contains("tipjar") && !low.contains("radio") {
            Some(Self::Moxxi)
        } else if low.contains("zed") && !low.contains("surgerypatient") {
            Some(Self::DrZed)
        } else if low.contains("tannis") {
            Some(Self::Tannis)
        } else if low.contains("claptrap") && !low.contains("secretstash") {
            Some(Self::Claptrap)
        } else if low.contains("crazyearl") || low.contains("crazy earl") || low == "earl" {
            Some(Self::CrazyEarl)
        } else if low.contains("hammerlock") {
            Some(Self::SirHammerlock)
        } else {
            None
        }
    }
}

/// Canonical interactive hub stations placed in Sanctuary (`Sanctuary_P.upk` and
/// `Sanctuary_Dynamic.upk` `InteractiveObjectDefinition` / travel station exports; object names
/// only, `AGENTS.md` rule 1; live counts from `WAVE_DE_REALGAME_PARITY.md` §3).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum SanctuaryHubStationKind {
    GoldenChest,
    VaultBank,
    ClaptrapsSecretStash,
    SlotMachine,
    MoxxiTipJar,
    QuickChange,
    FastTravel,
    BountyBoard,
    CrazyEarlBlackMarket,
    SanctuaryGate,
    PowerCoreSlot,
}

impl SanctuaryHubStationKind {
    /// All canonical Sanctuary hub stations in deterministic order.
    pub const ALL: [SanctuaryHubStationKind; 11] = [
        Self::GoldenChest,
        Self::VaultBank,
        Self::ClaptrapsSecretStash,
        Self::SlotMachine,
        Self::MoxxiTipJar,
        Self::QuickChange,
        Self::FastTravel,
        Self::BountyBoard,
        Self::CrazyEarlBlackMarket,
        Self::SanctuaryGate,
        Self::PowerCoreSlot,
    ];

    /// Cooked `Sanctuary_P.upk` / `Sanctuary_Dynamic.upk` definition object path (object names
    /// only, `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn cooked_definition_path(self) -> &'static str {
        match self {
            Self::GoldenChest => {
                "GD_Balance_Treasure.InteractiveObjects.InteractiveObj_TreasureChest_Golden"
            }
            Self::VaultBank => "GD_GameSystemMachines.InteractiveObjects.Bank",
            Self::ClaptrapsSecretStash => {
                "GD_GameSystemMachines.InteractiveObjects.ClaptrapsSecretStash"
            }
            Self::SlotMachine => "gd_slotmachine.SlotMachine",
            Self::MoxxiTipJar => "GD_Episode05Data.BalanceDefs.MO_Ep5_MoxxiTipJar",
            Self::QuickChange => {
                "GD_GameSystemMachines.InteractiveObjects.CharacterCustomizationMachine"
            }
            Self::FastTravel => "GD_GameSystemMachines.InteractiveObjects.FastTravelMachine",
            Self::BountyBoard => "GD_GameSystemMachines.InteractiveObjects.BountyBoard",
            Self::CrazyEarlBlackMarket => {
                "GD_Balance_Shopping.VendingMachines.InteractiveObj_CrazyEarl_BlackMarket"
            }
            Self::SanctuaryGate => "GD_SanctuaryObjects.InteractiveObjects.SanctuaryGate",
            Self::PowerCoreSlot => "GD_Episode03Data.InteractiveObjects.MO_Ep3_PowerSupply",
        }
    }

    /// Human-readable neutral station display label (`UNVERIFIED`).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::GoldenChest => "Golden Chest",
            Self::VaultBank => "Crimson Raiders Bank",
            Self::ClaptrapsSecretStash => "Claptrap's Secret Stash",
            Self::SlotMachine => "Slot Machine",
            Self::MoxxiTipJar => "Moxxi's Tip Jar",
            Self::QuickChange => "Quick Change Station",
            Self::FastTravel => "Fast Travel Station",
            Self::BountyBoard => "Sanctuary Bounty Board",
            Self::CrazyEarlBlackMarket => "Crazy Earl's Black Market",
            Self::SanctuaryGate => "Sanctuary Gate",
            Self::PowerCoreSlot => "Sanctuary Power Core",
        }
    }

    /// Tactical map landmark frame kind for this station (`UNVERIFIED` host stand-in).
    pub const fn map_landmark_kind(self) -> &'static str {
        match self {
            Self::FastTravel => "fast_travel",
            Self::BountyBoard => "eligible",
            Self::QuickChange => "quick_change",
            Self::VaultBank | Self::ClaptrapsSecretStash => "storage",
            Self::GoldenChest | Self::SlotMachine | Self::MoxxiTipJar => "station",
            Self::CrazyEarlBlackMarket => "vendor",
            Self::SanctuaryGate | Self::PowerCoreSlot => "objective",
        }
    }

    /// Matches a runtime `InteractiveObjectDefinition` path or actor name to a
    /// [`SanctuaryHubStationKind`] (case-insensitive).
    pub fn from_actor_hint(hint: &str) -> Option<Self> {
        let low = hint.trim().to_ascii_lowercase();
        if low.is_empty() {
            return None;
        }
        if low.contains("treasurechest_golden") || low.contains("golden_chest") {
            Some(Self::GoldenChest)
        } else if low.contains("claptrapssecretstash") || low.contains("secret_stash") {
            Some(Self::ClaptrapsSecretStash)
        } else if low.ends_with(".bank") || low.contains("vault_bank") || low == "bank" {
            Some(Self::VaultBank)
        } else if low.contains("slotmachine") || low.contains("slot_machine") {
            Some(Self::SlotMachine)
        } else if low.contains("moxxitipjar") || low.contains("tip_jar") {
            Some(Self::MoxxiTipJar)
        } else if low.contains("charactercustomizationmachine") || low.contains("quick_change") {
            Some(Self::QuickChange)
        } else if low.contains("fasttravelmachine") || low.contains("fasttravelstation") {
            Some(Self::FastTravel)
        } else if low.contains("bountyboard") || low.contains("bounty_board") {
            Some(Self::BountyBoard)
        } else if low.contains("crazyearl_blackmarket") || low.contains("black_market") {
            Some(Self::CrazyEarlBlackMarket)
        } else if low.contains("sanctuarygate") || low.contains("sanctuary_gate") {
            Some(Self::SanctuaryGate)
        } else if low.contains("mo_ep3_powersupply")
            || low.contains("sanctuaryshieldpylon")
            || low.contains("power_core")
        {
            Some(Self::PowerCoreSlot)
        } else {
            None
        }
    }
}

/// Sanctuary gate and power-core progression phase mirroring cooked `SanctuaryGate`
/// (`Closed`/`Open`/`Hidden`) and `MO_Ep3_PowerSupply` (`Invisible`/`Ghost`/`Installed`/
/// `Ep8_ReplacePowerCore`/`Ep8_Installed`) sequences in `Sanctuary_Dynamic.upk` (`UNVERIFIED` in
/// live game).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SanctuaryPowerCorePhase {
    /// Before Episode 3 gate clearance (`SanctuaryGate = Closed`, `PowerSupply = Invisible`).
    GateLocked,
    /// Episode 4 power-core replacement active (`SanctuaryGate = Open`, `PowerSupply = Ghost`).
    PowerCoreNeeded,
    /// Standard Sanctuary hub state (`PowerSupply = Installed`, shield online, stations active).
    #[default]
    ShieldOnline,
    /// Episode 8 sabotage state (`Ep8_ReplacePowerCore` prompt active).
    ReplaceCoreSabotage,
    /// Post-liftoff airborne Sanctuary (`Ep8_Installed`).
    SanctuaryAirborne,
}

impl SanctuaryPowerCorePhase {
    /// Cooked `SanctuaryGate` behavior sequence name corresponding to this phase (`UNVERIFIED`).
    pub const fn gate_sequence_name(self) -> &'static str {
        match self {
            Self::GateLocked => "Closed",
            Self::PowerCoreNeeded | Self::ShieldOnline | Self::ReplaceCoreSabotage => "Open",
            Self::SanctuaryAirborne => "Hidden",
        }
    }

    /// Cooked `MO_Ep3_PowerSupply` behavior sequence name corresponding to this phase (`UNVERIFIED`).
    pub const fn power_supply_sequence_name(self) -> &'static str {
        match self {
            Self::GateLocked => "Invisible",
            Self::PowerCoreNeeded => "Ghost",
            Self::ShieldOnline => "Installed",
            Self::ReplaceCoreSabotage => "Ep8_ReplacePowerCore",
            Self::SanctuaryAirborne => "Ep8_Installed",
        }
    }

    /// True while Sanctuary's main entry gate is open to pass through.
    pub const fn gate_open(self) -> bool {
        !matches!(self, Self::GateLocked)
    }

    /// True while Sanctuary's protective shield pylons are powered online.
    pub const fn shield_powered(self) -> bool {
        matches!(self, Self::ShieldOnline | Self::SanctuaryAirborne)
    }
}

/// Runtime-discovered actor binding for registering Sanctuary NPCs and stations dynamically
/// without hardcoding any real Sanctuary coordinates in tracked code (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubActorBinding {
    /// Runtime actor identifier (e.g. `"WillowInteractiveObject_3"`).
    pub actor_id: String,
    /// Cooked class/archetype/definition path hint used to classify the actor.
    pub definition_hint: String,
    /// Runtime-decoded UE3 world location `[X, Y, Z]` (uu).
    pub location_uu: [f64; 3],
}

/// Registered world-space anchor for one Sanctuary hub NPC (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubNpcAnchor {
    pub kind: SanctuaryHubNpcKind,
    pub actor_id: String,
    pub location_uu: [f64; 3],
}

/// Registered world-space anchor for one Sanctuary hub interactive station (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubStationAnchor {
    pub kind: SanctuaryHubStationKind,
    pub actor_id: String,
    pub location_uu: [f64; 3],
}

/// Target identity returned by [`SanctuaryHubDirector::nearest_prompt`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SanctuaryHubTarget {
    Npc(SanctuaryHubNpcKind),
    Station {
        kind: SanctuaryHubStationKind,
        actor_id: String,
    },
}

/// Contextual ambient interaction prompt for the nearest aimed-at Sanctuary hub NPC or station
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubPrompt {
    pub target: SanctuaryHubTarget,
    pub display_name: String,
    pub primary_prompt: String,
    pub secondary_prompt: Option<String>,
    pub usable: bool,
    pub distance_uu: f64,
}

/// Result of tipping Moxxi's Sanctuary tip jar (`MO_Ep5_MoxxiTipJar`; `UNVERIFIED` in live game).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoxxiTipOutcome {
    pub accepted: bool,
    pub amount_paid: u32,
    pub cumulative_tipped: u32,
    /// True on the tip that first reaches [`MOXXI_TIP_MILESTONE_PRIMARY`] (`$10,000`).
    pub reached_primary_milestone: bool,
    /// True on the tip that first reaches [`MOXXI_TIP_MILESTONE_SECONDARY`] (`$12,000`).
    pub reached_secondary_milestone: bool,
    pub toast: String,
}

/// Deterministic Sanctuary slot-machine reel outcome (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotMachineReward {
    Miss,
    CashPayout(u32),
    EridiumBars(u32),
    WeaponDrop { rarity_tier: u8 },
    LiveGrenade,
}

/// Result of pulling a Sanctuary slot machine (`gd_slotmachine.SlotMachine`; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotMachineSpinOutcome {
    pub accepted: bool,
    pub cost_paid: u32,
    pub reward: SlotMachineReward,
    pub spin_count: u32,
    pub toast: String,
}

/// Unified outcome returned by [`SanctuaryHubDirector`] NPC and station interaction handlers
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum SanctuaryHubInteractionOutcome {
    NpcMissionAccepted {
        npc: SanctuaryHubNpcKind,
        mission_id: String,
        toast: String,
    },
    NpcMissionTurnedIn {
        npc: SanctuaryHubNpcKind,
        payout: MissionRewardPayout,
    },
    NpcGreeting {
        npc: SanctuaryHubNpcKind,
        toast: String,
        ammo_refill: Option<BorrowedWeaponAmmoRefill>,
    },
    GoldenChestOpened {
        keys_spent: u32,
        toast: String,
    },
    GoldenChestDenied {
        toast: String,
    },
    StationMenuRequested {
        station: SanctuaryHubStationKind,
        toast: String,
    },
    StationLocked {
        station: SanctuaryHubStationKind,
        toast: String,
    },
    PowerCoreUpdated {
        previous: SanctuaryPowerCorePhase,
        current: SanctuaryPowerCorePhase,
        toast: String,
    },
    MoxxiTipped(MoxxiTipOutcome),
    SlotMachineSpun(SlotMachineSpinOutcome),
}

/// Deterministic Sanctuary hub interaction director managing dynamically bound NPCs, hub stations,
/// gate/power-core state, Golden Chest key spending, Moxxi tip-jar milestones, slot-machine spins,
/// and NPC greeting / mission-giver routing (`UNVERIFIED` host stand-in; zero hardcoded real
/// Sanctuary coordinates or verbatim dialogue, `AGENTS.md` rules 1 & 7).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryHubDirector {
    npcs: BTreeMap<SanctuaryHubNpcKind, SanctuaryHubNpcAnchor>,
    stations: Vec<SanctuaryHubStationAnchor>,
    power_core_phase: SanctuaryPowerCorePhase,
    secret_stash_unlocked: bool,
    interact_distance_uu: f64,
    total_tipped_moxxi: u32,
    moxxi_primary_milestone_claimed: bool,
    moxxi_secondary_milestone_claimed: bool,
    golden_chest_opens: u32,
    slot_machine_spins: u32,
    slot_rng_state: u64,
    revision: u64,
}

impl Default for SanctuaryHubDirector {
    fn default() -> Self {
        Self::new()
    }
}

impl SanctuaryHubDirector {
    /// Creates an empty Sanctuary hub director in [`SanctuaryPowerCorePhase::ShieldOnline`] using
    /// [`GIVER_INTERACTION_DISTANCE_UU`] (`350 uu`; call [`Self::with_live_interact_distance`] to
    /// use the live-confirmed `512 uu` `WillowPlayerController.InteractDistance`).
    pub fn new() -> Self {
        Self {
            npcs: BTreeMap::new(),
            stations: Vec::new(),
            power_core_phase: SanctuaryPowerCorePhase::ShieldOnline,
            secret_stash_unlocked: false,
            interact_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            total_tipped_moxxi: 0,
            moxxi_primary_milestone_claimed: false,
            moxxi_secondary_milestone_claimed: false,
            golden_chest_opens: 0,
            slot_machine_spins: 0,
            slot_rng_state: 0x5A1C_70A1_5107_2026,
            revision: 1,
        }
    }

    /// Configures the interaction reach to the live-confirmed `512 uu`
    /// (`LIVE_PLAYER_INTERACT_DISTANCE_UU`, `WAVE_DE_REALGAME_PARITY.md` §3).
    pub fn with_live_interact_distance(mut self) -> Self {
        self.interact_distance_uu = LIVE_PLAYER_INTERACT_DISTANCE_UU;
        self
    }

    /// Current interaction distance (uu).
    pub const fn interact_distance_uu(&self) -> f64 {
        self.interact_distance_uu
    }

    /// Current Sanctuary gate / power-core progression phase.
    pub const fn power_core_phase(&self) -> SanctuaryPowerCorePhase {
        self.power_core_phase
    }

    /// Sets Sanctuary's gate and power-core progression phase (`UNVERIFIED`).
    pub fn set_power_core_phase(&mut self, phase: SanctuaryPowerCorePhase) -> &mut Self {
        if self.power_core_phase != phase {
            self.power_core_phase = phase;
            self.bump_revision();
        }
        self
    }

    /// Whether Claptrap's Secret Stash (`ClaptrapsSecretStash`) is unlocked.
    pub const fn secret_stash_unlocked(&self) -> bool {
        self.secret_stash_unlocked
    }

    /// Sets whether Claptrap's Secret Stash is unlocked (`Closed -> Unlocked`).
    pub fn set_secret_stash_unlocked(&mut self, unlocked: bool) -> &mut Self {
        if self.secret_stash_unlocked != unlocked {
            self.secret_stash_unlocked = unlocked;
            self.bump_revision();
        }
        self
    }

    /// Cumulative cash tipped into Moxxi's Sanctuary tip jar (`STAT_PLAYER_AMOUNT_TIPPED_MOXXI`).
    pub const fn total_tipped_moxxi(&self) -> u32 {
        self.total_tipped_moxxi
    }

    /// Number of times the Sanctuary Golden Chest has been opened in this session.
    pub const fn golden_chest_opens(&self) -> u32 {
        self.golden_chest_opens
    }

    /// Number of Sanctuary slot-machine pulls completed in this session.
    pub const fn slot_machine_spins(&self) -> u32 {
        self.slot_machine_spins
    }

    /// Monotonic revision bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Registers or updates one named Sanctuary NPC anchor at runtime. Ignores non-finite locations.
    pub fn register_npc_anchor(
        &mut self,
        kind: SanctuaryHubNpcKind,
        actor_id: impl Into<String>,
        location_uu: [f64; 3],
    ) -> bool {
        if !all_finite_v3(location_uu) {
            return false;
        }
        self.npcs.insert(
            kind,
            SanctuaryHubNpcAnchor {
                kind,
                actor_id: actor_id.into(),
                location_uu,
            },
        );
        self.bump_revision();
        true
    }

    /// Registers one interactive Sanctuary hub station anchor at runtime (supports multiple
    /// instances of the same station kind, such as the 2 Sanctuary Slot Machines).
    pub fn register_station_anchor(
        &mut self,
        kind: SanctuaryHubStationKind,
        actor_id: impl Into<String>,
        location_uu: [f64; 3],
    ) -> bool {
        if !all_finite_v3(location_uu) {
            return false;
        }
        let id = actor_id.into();
        if let Some(existing) = self
            .stations
            .iter_mut()
            .find(|s| s.kind == kind && s.actor_id == id)
        {
            existing.location_uu = location_uu;
        } else {
            self.stations.push(SanctuaryHubStationAnchor {
                kind,
                actor_id: id,
                location_uu,
            });
        }
        self.bump_revision();
        true
    }

    /// Dynamically classifies and binds runtime-loaded Sanctuary actors into NPC and station
    /// anchors, returning `(npcs_bound, stations_bound)`. Zero real coordinates are hardcoded
    /// (`AGENTS.md` rule 1).
    pub fn resolve_from_actors(&mut self, bindings: &[SanctuaryHubActorBinding]) -> (usize, usize) {
        let mut npc_count = 0usize;
        let mut station_count = 0usize;
        for b in bindings {
            if !all_finite_v3(b.location_uu) {
                continue;
            }
            if let Some(station) = SanctuaryHubStationKind::from_actor_hint(&b.definition_hint)
                .or_else(|| SanctuaryHubStationKind::from_actor_hint(&b.actor_id))
            {
                if self.register_station_anchor(station, b.actor_id.clone(), b.location_uu) {
                    station_count += 1;
                }
                // Crazy Earl's Black Market doubles as Earl's NPC anchor.
                if station == SanctuaryHubStationKind::CrazyEarlBlackMarket
                    && self.register_npc_anchor(
                        SanctuaryHubNpcKind::CrazyEarl,
                        b.actor_id.clone(),
                        b.location_uu,
                    )
                {
                    npc_count += 1;
                }
                continue;
            }
            if let Some(npc) = SanctuaryHubNpcKind::from_actor_hint(&b.definition_hint)
                .or_else(|| SanctuaryHubNpcKind::from_actor_hint(&b.actor_id))
                && self.register_npc_anchor(npc, b.actor_id.clone(), b.location_uu)
            {
                npc_count += 1;
            }
        }
        (npc_count, station_count)
    }

    /// Lookup for a dynamically registered Sanctuary NPC anchor.
    pub fn npc_anchor(&self, kind: SanctuaryHubNpcKind) -> Option<&SanctuaryHubNpcAnchor> {
        self.npcs.get(&kind)
    }

    /// All registered Sanctuary hub stations in deterministic registration order.
    pub fn stations(&self) -> &[SanctuaryHubStationAnchor] {
        &self.stations
    }

    /// True when `station` is currently usable under the active [`SanctuaryPowerCorePhase`] and
    /// unlock flags (`UNVERIFIED` host stand-in mirroring cooked `Sanctuary_Dynamic.upk` sequences).
    pub fn is_station_usable(&self, station: SanctuaryHubStationKind) -> bool {
        match station {
            SanctuaryHubStationKind::GoldenChest
            | SanctuaryHubStationKind::SlotMachine
            | SanctuaryHubStationKind::MoxxiTipJar
            | SanctuaryHubStationKind::QuickChange
            | SanctuaryHubStationKind::FastTravel
            | SanctuaryHubStationKind::BountyBoard => true,
            SanctuaryHubStationKind::VaultBank
            | SanctuaryHubStationKind::CrazyEarlBlackMarket => matches!(
                self.power_core_phase,
                SanctuaryPowerCorePhase::ShieldOnline
                    | SanctuaryPowerCorePhase::ReplaceCoreSabotage
                    | SanctuaryPowerCorePhase::SanctuaryAirborne
            ),
            SanctuaryHubStationKind::ClaptrapsSecretStash => self.secret_stash_unlocked,
            SanctuaryHubStationKind::SanctuaryGate => {
                self.power_core_phase == SanctuaryPowerCorePhase::GateLocked
            }
            SanctuaryHubStationKind::PowerCoreSlot => matches!(
                self.power_core_phase,
                SanctuaryPowerCorePhase::PowerCoreNeeded
                    | SanctuaryPowerCorePhase::ReplaceCoreSabotage
            ),
        }
    }

    /// Computes slot-machine pull cost for `region_level` anchored at cooked
    /// [`SLOT_MACHINE_BASE_COST`] (`$463` at level 8 Sanctuary stage; `1.13^(level - 8)` scaling is
    /// an `UNVERIFIED` host stand-in).
    pub fn slot_machine_cost_for_level(region_level: u32) -> u32 {
        let lvl = region_level.clamp(1, 80);
        if lvl == 8 {
            return SLOT_MACHINE_BASE_COST;
        }
        let exp = (lvl as f64) - 8.0;
        let scaled = (f64::from(SLOT_MACHINE_BASE_COST) * pow_f64(ENCOUNTER_LEVEL_SCALE_BASE, exp))
            .max(10.0);
        round_half_even(scaled).clamp(10.0, f64::from(u32::MAX)) as u32
    }

    fn is_aimed_at(&self, eye: [f64; 3], rot: Rotator, target: [f64; 3]) -> Option<f64> {
        let dist = distance_v3(eye, target)?;
        if dist > self.interact_distance_uu {
            return None;
        }
        if dist <= 1.0e-6 {
            return Some(0.0);
        }
        let fwd = rotator_axes(rot)[0];
        if !all_finite_v3(fwd) {
            return None;
        }
        let cos_angle = ((target[0] - eye[0]) * fwd[0]
            + (target[1] - eye[1]) * fwd[1]
            + (target[2] - eye[2]) * fwd[2])
            / dist;
        (cos_angle.is_finite() && cos_angle >= GIVER_AIM_CONE_COS).then_some(dist)
    }

    /// Returns the contextual prompt for the nearest aimed-at Sanctuary hub NPC or interactive
    /// station within [`Self::interact_distance_uu`] (`UNVERIFIED` host stand-in).
    pub fn nearest_prompt(
        &self,
        eye: [f64; 3],
        rot: Rotator,
        missions: Option<&CampaignMissionRunner>,
        rpg: Option<&RockPaperGenocideState>,
    ) -> Option<SanctuaryHubPrompt> {
        let mut best: Option<SanctuaryHubPrompt> = None;

        for anchor in self.npcs.values() {
            let Some(dist) = self.is_aimed_at(eye, rot, anchor.location_uu) else {
                continue;
            };
            let primary_prompt = self.npc_prompt_label(anchor.kind, missions, rpg);
            let candidate = SanctuaryHubPrompt {
                target: SanctuaryHubTarget::Npc(anchor.kind),
                display_name: anchor.kind.display_name().to_string(),
                primary_prompt,
                secondary_prompt: None,
                usable: true,
                distance_uu: dist,
            };
            if best.as_ref().is_none_or(|b| dist < b.distance_uu) {
                best = Some(candidate);
            }
        }

        for station in &self.stations {
            let Some(dist) = self.is_aimed_at(eye, rot, station.location_uu) else {
                continue;
            };
            let usable = self.is_station_usable(station.kind);
            let (primary_prompt, secondary_prompt) = self.station_prompt_labels(station.kind, usable);
            let candidate = SanctuaryHubPrompt {
                target: SanctuaryHubTarget::Station {
                    kind: station.kind,
                    actor_id: station.actor_id.clone(),
                },
                display_name: station.kind.display_name().to_string(),
                primary_prompt,
                secondary_prompt,
                usable,
                distance_uu: dist,
            };
            if best.as_ref().is_none_or(|b| dist < b.distance_uu) {
                best = Some(candidate);
            }
        }

        best
    }

    fn npc_prompt_label(
        &self,
        npc: SanctuaryHubNpcKind,
        missions: Option<&CampaignMissionRunner>,
        rpg: Option<&RockPaperGenocideState>,
    ) -> String {
        if npc == SanctuaryHubNpcKind::Marcus
            && let Some(rpg_state) = rpg
            && !rpg_state.all_trials_complete()
        {
            return match rpg_state.active_stage() {
                SanctuaryFireMissionStage::NotStarted => "Accept Mission".to_string(),
                SanctuaryFireMissionStage::ReadyToTurnIn => "Turn In Mission".to_string(),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => {
                    format!("Talk to {} (Refill Range Ammo)", npc.display_name())
                }
                SanctuaryFireMissionStage::Complete => {
                    format!("Talk to {}", npc.display_name())
                }
            };
        }
        if let Some(runner) = missions {
            let key = npc.mission_giver_key();
            if runner.missions().iter().any(|m| {
                m.status == CampaignMissionStatus::ReadyToTurnIn
                    && campaign_map_matches(&m.turn_in_map, "Sanctuary_P")
                    && campaign_tag_matches(&m.turn_in_npc, key)
            }) {
                return format!("Turn In Mission ({})", npc.display_name());
            }
            if runner.missions().iter().any(|m| {
                m.status == CampaignMissionStatus::Available
                    && campaign_map_matches(&m.giver_map, "Sanctuary_P")
                    && campaign_tag_matches(&m.giver_npc, key)
            }) {
                return format!("Accept Mission ({})", npc.display_name());
            }
        }
        format!("Talk to {}", npc.display_name())
    }

    fn station_prompt_labels(
        &self,
        station: SanctuaryHubStationKind,
        usable: bool,
    ) -> (String, Option<String>) {
        if !usable {
            return (format!("{} (Locked)", station.display_name()), None);
        }
        match station {
            SanctuaryHubStationKind::GoldenChest => (
                format!("Open {} ({GOLDEN_CHEST_KEY_COST} Golden Key)", station.display_name()),
                None,
            ),
            SanctuaryHubStationKind::MoxxiTipJar => (
                format!("Tip ${MOXXI_TIP_PRIMARY_AMOUNT}"),
                Some(format!("Tip ${MOXXI_TIP_SECONDARY_AMOUNT}")),
            ),
            SanctuaryHubStationKind::SlotMachine => (
                format!("Play {} (${SLOT_MACHINE_BASE_COST})", station.display_name()),
                None,
            ),
            SanctuaryHubStationKind::PowerCoreSlot => (
                match self.power_core_phase {
                    SanctuaryPowerCorePhase::ReplaceCoreSabotage => {
                        "Replace Sanctuary Power Core".to_string()
                    }
                    _ => "Install Sanctuary Power Core".to_string(),
                },
                None,
            ),
            SanctuaryHubStationKind::SanctuaryGate => ("Request Gate Clearance".to_string(), None),
            _ => (format!("Use {}", station.display_name()), None),
        }
    }

    /// Routes interaction with a named Sanctuary NPC:
    /// 1. Turns in any `ReadyToTurnIn` Sanctuary mission on `missions` matching `npc`.
    /// 2. Accepts any `Available` Sanctuary mission on `missions` matching `npc`.
    /// 3. For Marcus during active `RockPaperGenocideState`, tops up borrowed range pistol ammo.
    /// 4. Falls back to neutral own-words hub greeting (`UNVERIFIED`; zero verbatim game dialogue).
    pub fn interact_npc(
        &mut self,
        npc: SanctuaryHubNpcKind,
        missions: Option<&mut CampaignMissionRunner>,
        rpg: Option<&mut RockPaperGenocideState>,
    ) -> SanctuaryHubInteractionOutcome {
        if let Some(runner) = missions {
            let key = npc.mission_giver_key();
            if let Some(turn_in_id) = runner
                .missions()
                .iter()
                .find(|m| {
                    m.status == CampaignMissionStatus::ReadyToTurnIn
                        && campaign_map_matches(&m.turn_in_map, "Sanctuary_P")
                        && campaign_tag_matches(&m.turn_in_npc, key)
                })
                .map(|m| m.id.clone())
                && let Some(payout) = runner.turn_in_mission(&turn_in_id)
            {
                self.bump_revision();
                return SanctuaryHubInteractionOutcome::NpcMissionTurnedIn { npc, payout };
            }
            if let Some(accept_id) = runner
                .missions()
                .iter()
                .find(|m| {
                    m.status == CampaignMissionStatus::Available
                        && campaign_map_matches(&m.giver_map, "Sanctuary_P")
                        && campaign_tag_matches(&m.giver_npc, key)
                })
                .map(|m| m.id.clone())
                && let Some(toast) = runner.accept_mission(&accept_id)
            {
                self.bump_revision();
                return SanctuaryHubInteractionOutcome::NpcMissionAccepted {
                    npc,
                    mission_id: accept_id,
                    toast,
                };
            }
        }

        let ammo_refill = if npc == SanctuaryHubNpcKind::Marcus {
            rpg.and_then(RockPaperGenocideState::request_marcus_ammo_refill)
        } else {
            None
        };
        let toast = if ammo_refill.is_some() {
            "Marcus: Magazine topped off for the firing range.".to_string()
        } else {
            npc.neutral_greeting_toast().to_string()
        };
        SanctuaryHubInteractionOutcome::NpcGreeting {
            npc,
            toast,
            ammo_refill,
        }
    }

    /// Handles tipping Moxxi's Sanctuary tip jar (`$100` primary or `$1000` secondary from cooked
    /// `MO_Ep5_MoxxiTipJar`), updating `STAT_PLAYER_AMOUNT_TIPPED_MOXXI` and firing idempotent
    /// milestones at `$10,000` and `$12,000` (`UNVERIFIED` in live game).
    pub fn tip_moxxi(&mut self, secondary_large_tip: bool, player_cash: &mut u32) -> MoxxiTipOutcome {
        let cost = if secondary_large_tip {
            MOXXI_TIP_SECONDARY_AMOUNT
        } else {
            MOXXI_TIP_PRIMARY_AMOUNT
        };
        if *player_cash < cost {
            return MoxxiTipOutcome {
                accepted: false,
                amount_paid: 0,
                cumulative_tipped: self.total_tipped_moxxi,
                reached_primary_milestone: false,
                reached_secondary_milestone: false,
                toast: format!("Not enough cash to tip ${cost}."),
            };
        }
        *player_cash -= cost;
        self.total_tipped_moxxi = self.total_tipped_moxxi.saturating_add(cost);
        let reached_primary =
            !self.moxxi_primary_milestone_claimed && self.total_tipped_moxxi >= MOXXI_TIP_MILESTONE_PRIMARY;
        if reached_primary {
            self.moxxi_primary_milestone_claimed = true;
        }
        let reached_secondary = !self.moxxi_secondary_milestone_claimed
            && self.total_tipped_moxxi >= MOXXI_TIP_MILESTONE_SECONDARY;
        if reached_secondary {
            self.moxxi_secondary_milestone_claimed = true;
        }
        self.bump_revision();
        let toast = if reached_secondary {
            format!(
                "Tipped ${cost} (Total ${}) — Moxxi secondary reward milestone reached!",
                self.total_tipped_moxxi
            )
        } else if reached_primary {
            format!(
                "Tipped ${cost} (Total ${}) — Moxxi primary reward milestone reached!",
                self.total_tipped_moxxi
            )
        } else {
            format!("Tipped ${cost} to Moxxi (Total ${}).", self.total_tipped_moxxi)
        };
        MoxxiTipOutcome {
            accepted: true,
            amount_paid: cost,
            cumulative_tipped: self.total_tipped_moxxi,
            reached_primary_milestone: reached_primary,
            reached_secondary_milestone: reached_secondary,
            toast,
        }
    }

    /// Attempts to open the Sanctuary Golden Chest (`GOLDEN_CHEST_KEY_COST = 1` Golden Key from
    /// cooked `InteractiveObj_TreasureChest_Golden`; `UNVERIFIED` in live game).
    pub fn open_golden_chest(&mut self, player_golden_keys: &mut u32) -> SanctuaryHubInteractionOutcome {
        if *player_golden_keys < GOLDEN_CHEST_KEY_COST {
            return SanctuaryHubInteractionOutcome::GoldenChestDenied {
                toast: "Golden Chest requires 1 Golden Key.".to_string(),
            };
        }
        *player_golden_keys -= GOLDEN_CHEST_KEY_COST;
        self.golden_chest_opens = self.golden_chest_opens.saturating_add(1);
        self.bump_revision();
        SanctuaryHubInteractionOutcome::GoldenChestOpened {
            keys_spent: GOLDEN_CHEST_KEY_COST,
            toast: format!(
                "Opened Golden Chest (-{GOLDEN_CHEST_KEY_COST} Golden Key; {} remaining).",
                *player_golden_keys
            ),
        }
    }

    /// Spins a Sanctuary slot machine (`gd_slotmachine.SlotMachine`, cooked base cost `$463`),
    /// deducting cash and rolling a deterministic reward via xorshift64* (`UNVERIFIED` stand-in).
    pub fn spin_slot_machine(
        &mut self,
        player_cash: &mut u32,
        region_level: u32,
    ) -> SlotMachineSpinOutcome {
        let cost = Self::slot_machine_cost_for_level(region_level);
        if *player_cash < cost {
            return SlotMachineSpinOutcome {
                accepted: false,
                cost_paid: 0,
                reward: SlotMachineReward::Miss,
                spin_count: self.slot_machine_spins,
                toast: format!("Slot Machine requires ${cost}."),
            };
        }
        *player_cash -= cost;
        self.slot_machine_spins = self.slot_machine_spins.saturating_add(1);
        let roll = next_unit_f32(&mut self.slot_rng_state);
        let reward = if roll < 0.38 {
            SlotMachineReward::Miss
        } else if roll < 0.66 {
            let payout = cost.saturating_mul(2);
            *player_cash = player_cash.saturating_add(payout);
            SlotMachineReward::CashPayout(payout)
        } else if roll < 0.80 {
            SlotMachineReward::EridiumBars(4)
        } else if roll < 0.92 {
            let tier = if roll > 0.89 { 3 } else { 2 };
            SlotMachineReward::WeaponDrop { rarity_tier: tier }
        } else {
            SlotMachineReward::LiveGrenade
        };
        self.bump_revision();
        let toast = match reward {
            SlotMachineReward::Miss => "Slot Machine: No prize this pull.".to_string(),
            SlotMachineReward::CashPayout(amt) => format!("Slot Machine: Cash payout +${amt}!"),
            SlotMachineReward::EridiumBars(bars) => format!("Slot Machine: Won {bars} Eridium!"),
            SlotMachineReward::WeaponDrop { rarity_tier } => {
                format!("Slot Machine: Weapon dispensed (tier {rarity_tier})!")
            }
            SlotMachineReward::LiveGrenade => "Slot Machine: Watch out — live grenade!".to_string(),
        };
        SlotMachineSpinOutcome {
            accepted: true,
            cost_paid: cost,
            reward,
            spin_count: self.slot_machine_spins,
            toast,
        }
    }

    /// Advances Sanctuary's gate or power-core state when interacting with `SanctuaryGate` or
    /// `PowerCoreSlot` (`UNVERIFIED` host stand-in).
    pub fn interact_power_core_or_gate(
        &mut self,
        station: SanctuaryHubStationKind,
    ) -> SanctuaryHubInteractionOutcome {
        let prev = self.power_core_phase;
        let next = match (station, prev) {
            (SanctuaryHubStationKind::SanctuaryGate, SanctuaryPowerCorePhase::GateLocked) => {
                Some(SanctuaryPowerCorePhase::PowerCoreNeeded)
            }
            (SanctuaryHubStationKind::PowerCoreSlot, SanctuaryPowerCorePhase::PowerCoreNeeded) => {
                Some(SanctuaryPowerCorePhase::ShieldOnline)
            }
            (
                SanctuaryHubStationKind::PowerCoreSlot,
                SanctuaryPowerCorePhase::ReplaceCoreSabotage,
            ) => Some(SanctuaryPowerCorePhase::SanctuaryAirborne),
            _ => None,
        };
        if let Some(current) = next {
            self.power_core_phase = current;
            self.bump_revision();
            SanctuaryHubInteractionOutcome::PowerCoreUpdated {
                previous: prev,
                current,
                toast: format!(
                    "Sanctuary state updated: gate={}, power_core={}",
                    current.gate_sequence_name(),
                    current.power_supply_sequence_name()
                ),
            }
        } else {
            SanctuaryHubInteractionOutcome::StationLocked {
                station,
                toast: format!("{} cannot be operated right now.", station.display_name()),
            }
        }
    }

    /// Routes interaction with any Sanctuary hub station (`UNVERIFIED` host stand-in).
    pub fn interact_station(
        &mut self,
        station: SanctuaryHubStationKind,
        secondary_action: bool,
        player_cash: &mut u32,
        player_golden_keys: &mut u32,
        region_level: u32,
    ) -> SanctuaryHubInteractionOutcome {
        if !self.is_station_usable(station) {
            return SanctuaryHubInteractionOutcome::StationLocked {
                station,
                toast: format!("{} is currently locked.", station.display_name()),
            };
        }
        match station {
            SanctuaryHubStationKind::GoldenChest => self.open_golden_chest(player_golden_keys),
            SanctuaryHubStationKind::MoxxiTipJar => {
                SanctuaryHubInteractionOutcome::MoxxiTipped(self.tip_moxxi(secondary_action, player_cash))
            }
            SanctuaryHubStationKind::SlotMachine => SanctuaryHubInteractionOutcome::SlotMachineSpun(
                self.spin_slot_machine(player_cash, region_level),
            ),
            SanctuaryHubStationKind::SanctuaryGate | SanctuaryHubStationKind::PowerCoreSlot => {
                self.interact_power_core_or_gate(station)
            }
            SanctuaryHubStationKind::VaultBank
            | SanctuaryHubStationKind::ClaptrapsSecretStash
            | SanctuaryHubStationKind::QuickChange
            | SanctuaryHubStationKind::FastTravel
            | SanctuaryHubStationKind::BountyBoard
            | SanctuaryHubStationKind::CrazyEarlBlackMarket => {
                SanctuaryHubInteractionOutcome::StationMenuRequested {
                    station,
                    toast: format!("Opened {}.", station.display_name()),
                }
            }
        }
    }

    /// Emits tactical map landmarks for every dynamically registered, usable Sanctuary station.
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        self.stations
            .iter()
            .filter(|s| self.is_station_usable(s.kind))
            .map(|s| MapLandmarkView {
                label: s.kind.display_name().to_string(),
                kind: s.kind.map_landmark_kind().to_string(),
                position: v3_to_f32(s.location_uu),
            })
            .collect()
    }
}

