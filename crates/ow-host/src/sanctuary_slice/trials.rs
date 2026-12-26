use super::*;

// ------------------------------------------------------------------------------------------------ Part 2b: Multi-Elemental Rock, Paper, Genocide Firing-Range Trials (lanes W1-SANCTUARY-SLICE-FT & WD-8; UNVERIFIED)

/// Maximum queued [`BorrowedWeaponAction`] entries retained before dropping the oldest (`UNVERIFIED` host guard).
const MAX_PENDING_WEAPON_ACTIONS: usize = 32;

/// Maximum queued [`BorrowedWeaponAmmoRefill`] entries retained before dropping the oldest (`UNVERIFIED` host guard).
const MAX_PENDING_AMMO_REFILLS: usize = 32;

/// The four sequential elemental trials in Marcus's Sanctuary firing-range questline
/// (`GD_Z1_RockPaperGenocide`: Fire, Shock, Corrosive, Slag; `UNVERIFIED` host stand-in).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Uses neutral own-words fallback labels and object
/// paths only (`AGENTS.md` rule 1).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum RockPaperGenocideElement {
    #[default]
    Fire,
    Shock,
    Corrosive,
    Slag,
}

impl RockPaperGenocideElement {
    /// All four elemental firing-range trials in canonical Borderlands 2 progression order.
    pub const ALL: [RockPaperGenocideElement; 4] = [
        RockPaperGenocideElement::Fire,
        RockPaperGenocideElement::Shock,
        RockPaperGenocideElement::Corrosive,
        RockPaperGenocideElement::Slag,
    ];

    /// 0-based canonical index (`0..4`).
    pub const fn index(self) -> usize {
        match self {
            Self::Fire => 0,
            Self::Shock => 1,
            Self::Corrosive => 2,
            Self::Slag => 3,
        }
    }

    /// 1-based stage index (`1..=4`) used in HUD stage checklists (`1/4`..`4/4`).
    pub const fn stage_number(self) -> u8 {
        (self.index() as u8) + 1
    }

    /// Next elemental trial in sequence (`Fire -> Shock -> Corrosive -> Slag -> None`).
    pub const fn next(self) -> Option<Self> {
        match self {
            Self::Fire => Some(Self::Shock),
            Self::Shock => Some(Self::Corrosive),
            Self::Corrosive => Some(Self::Slag),
            Self::Slag => None,
        }
    }

    /// UE3 `MissionDefinition` object path in `Startup.upk` (`AGENTS.md` rule 1: object names only).
    pub const fn mission_path(self) -> &'static str {
        match self {
            Self::Fire => SANCTUARY_FIRE_MISSION_PATH,
            Self::Shock => SANCTUARY_SHOCK_MISSION_PATH,
            Self::Corrosive => SANCTUARY_CORROSIVE_MISSION_PATH,
            Self::Slag => SANCTUARY_SLAG_MISSION_PATH,
        }
    }

    /// Resolves a UE3 mission object path back to its [`RockPaperGenocideElement`], matching both
    /// [`SANCTUARY_SLAG_MISSION_PATH`] and [`SANCTUARY_SLAG_MISSION_AMP_ALIAS`] case-insensitively.
    pub fn from_mission_path(path: &str) -> Option<Self> {
        let trimmed = path.trim();
        if trimmed.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH) {
            Some(Self::Fire)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_SHOCK_MISSION_PATH) {
            Some(Self::Shock)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_CORROSIVE_MISSION_PATH) {
            Some(Self::Corrosive)
        } else if trimmed.eq_ignore_ascii_case(SANCTUARY_SLAG_MISSION_PATH)
            || trimmed.eq_ignore_ascii_case(SANCTUARY_SLAG_MISSION_AMP_ALIAS)
        {
            Some(Self::Slag)
        } else {
            None
        }
    }

    /// Required elemental damage type for this trial (`UNVERIFIED` host rule).
    pub const fn required_element(self) -> DamageElement {
        match self {
            Self::Fire => DamageElement::Fire,
            Self::Shock => DamageElement::Shock,
            Self::Corrosive => DamageElement::Corrosive,
            Self::Slag => DamageElement::Slag,
        }
    }

    /// Armor / defense surface of the firing-range dummy for this trial (`UNVERIFIED` host stand-in).
    pub const fn dummy_armor_kind(self) -> EnemyArmorKind {
        match self {
            Self::Fire | Self::Slag => EnemyArmorKind::Flesh,
            Self::Shock => EnemyArmorKind::Shielded,
            Self::Corrosive => EnemyArmorKind::Armored,
        }
    }

    /// Starting shield pool for the trial dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_shield_capacity(self) -> f64 {
        match self {
            Self::Shock => DEFAULT_SHOCK_DUMMY_SHIELD,
            Self::Fire | Self::Corrosive | Self::Slag => 0.0,
        }
    }

    /// Starting HP for the trial dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_hp(self) -> f64 {
        match self {
            Self::Fire => DEFAULT_RANGE_DUMMY_HP,
            Self::Shock => DEFAULT_RANGE_DUMMY_HP,
            Self::Corrosive => DEFAULT_ARMORED_DUMMY_HP,
            Self::Slag => DEFAULT_SLAG_DUMMY_HP,
        }
    }

    /// Stable actor path ID for this trial's firing-range dummy (`UNVERIFIED` host stand-in).
    pub const fn dummy_id(self) -> &'static str {
        match self {
            Self::Fire => RANGE_DUMMY_FIRE_ID,
            Self::Shock => RANGE_DUMMY_SHOCK_ID,
            Self::Corrosive => RANGE_DUMMY_CORROSIVE_ID,
            Self::Slag => RANGE_DUMMY_SLAG_ID,
        }
    }

    /// Returns `true` when `id` matches any of the four elemental trial firing-range dummy IDs.
    pub fn is_trial_dummy_id(id: &str) -> bool {
        matches!(
            id,
            RANGE_DUMMY_FIRE_ID
                | RANGE_DUMMY_SHOCK_ID
                | RANGE_DUMMY_CORROSIVE_ID
                | RANGE_DUMMY_SLAG_ID
        )
    }

    /// Neutral own-words display name for this trial's firing-range dummy (`UNVERIFIED`).
    pub const fn dummy_name(self) -> &'static str {
        match self {
            Self::Fire => "Fire Range Target Dummy",
            Self::Shock => "Shielded Range Target Dummy",
            Self::Corrosive => "Armored Range Target Dummy",
            Self::Slag => "Slag Range Target Dummy",
        }
    }

    /// Stable host item ID for Marcus's borrowed training pistol on this stage (`UNVERIFIED`).
    pub const fn borrowed_weapon_item_id(self) -> &'static str {
        match self {
            Self::Fire => BORROWED_WEAPON_FIRE_ID,
            Self::Shock => BORROWED_WEAPON_SHOCK_ID,
            Self::Corrosive => BORROWED_WEAPON_CORROSIVE_ID,
            Self::Slag => BORROWED_WEAPON_SLAG_ID,
        }
    }

    /// Borrowed elemental pistol descriptor lent by Marcus for this stage (cooked `Startup.upk`
    /// `MW_RockPaper_{Fire,Shock,Corrosive,Slag}` balance paths; damage/cadence/text stand-ins
    /// `UNVERIFIED` in live game; neutral own-words display names, `AGENTS.md` rules 1 & 7).
    pub const fn borrowed_weapon_spec(self) -> BorrowedMissionWeaponSpec {
        match self {
            Self::Fire => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_FIRE_ID,
                trial: Self::Fire,
                element: DamageElement::Fire,
                card_element_tag: "fire",
                display_name: "Borrowed Incendiary Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_FIRE_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 18.0,
                status_duration_sec: DEFAULT_BURN_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Fire at the flesh range target with this borrowed incendiary pistol.",
                requires_non_slag_swap: false,
            },
            Self::Shock => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_SHOCK_ID,
                trial: Self::Shock,
                element: DamageElement::Shock,
                card_element_tag: "shock",
                display_name: "Borrowed Shock Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_SHOCK_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 18.0,
                status_duration_sec: DEFAULT_ELECTROCUTE_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Strip the target's shield and defeat it with this borrowed shock pistol.",
                requires_non_slag_swap: false,
            },
            Self::Corrosive => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_CORROSIVE_ID,
                trial: Self::Corrosive,
                element: DamageElement::Corrosive,
                card_element_tag: "corrosive",
                display_name: "Borrowed Corrosive Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_CORROSIVE_MISSION_WEAPON_PATH),
                base_damage: 42.0,
                status_dps: 16.0,
                status_duration_sec: DEFAULT_CORRODE_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.25,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Melt the armored range target with this borrowed corrosive pistol.",
                requires_non_slag_swap: false,
            },
            Self::Slag => BorrowedMissionWeaponSpec {
                item_id: BORROWED_WEAPON_SLAG_ID,
                trial: Self::Slag,
                element: DamageElement::Slag,
                card_element_tag: "slag",
                display_name: "Borrowed Slag Pistol",
                manufacturer: "Maliwan",
                balance_path: Some(SANCTUARY_SLAG_MISSION_WEAPON_PATH),
                base_damage: 24.0,
                status_dps: 0.0,
                status_duration_sec: DEFAULT_SLAG_DURATION_SEC,
                status_chance: 1.0,
                fire_interval_sec: 0.28,
                clip_size: 12,
                reload_time_sec: 1.5,
                usage_instruction: "Coat the target with Slag, then swap to a non-Slag weapon for 2x amplified follow-up damage.",
                requires_non_slag_swap: true,
            },
        }
    }

    /// Cooked `Sanctuary_Dynamic.upk` `WillowAIPawn` archetype object path for this stage's
    /// firing-range target dummy (object names only, `AGENTS.md` rule 1; `UNVERIFIED` in live game).
    pub const fn dummy_archetype_path(self) -> &'static str {
        match self {
            Self::Fire | Self::Slag => "GD_TargetDummy.Character.Pawn_TargetDummy",
            Self::Shock => "GD_TargetDummy_Shield.Character.Pawn_TargetDummy_Shield",
            Self::Corrosive => "GD_TargetDummyBot.Character.Pawn_TargetDummyBot",
        }
    }

    /// Cooked `DamageTypeDefinition` object path compared by `Behavior_CompareObject` inside the
    /// target dummy's `OnTakeDamage` behavior sequence (`Sanctuary_Dynamic.upk`; object names only,
    /// `UNVERIFIED` in live game).
    pub const fn required_damage_type_path(self) -> &'static str {
        match self {
            Self::Fire => "GD_Incendiary.DamageType.DmgType_Incendiary_Impact",
            Self::Shock => "GD_Shock.DamageType.DmgType_Shock_Impact",
            Self::Corrosive => "GD_Corrosive.DamageType.DmgType_Corrosive_Impact",
            Self::Slag => "GD_Amp.DamageType.DmgType_Amp_Impact",
        }
    }

    /// Neutral own-words fallback title used only when no [`ExtractedMissionDef`] is supplied (`UNVERIFIED`).
    pub const fn fallback_title(self) -> &'static str {
        match self {
            Self::Fire => "Range Training: Fire",
            Self::Shock => "Range Training: Shock",
            Self::Corrosive => "Range Training: Corrosive",
            Self::Slag => "Range Training: Slag",
        }
    }

    /// Neutral own-words fallback objective label (`UNVERIFIED`).
    pub const fn fallback_objective_label(self) -> &'static str {
        match self {
            Self::Fire => "Ignite flesh range target with Fire",
            Self::Shock => "Strip shielded range target with Shock",
            Self::Corrosive => "Melt armored range target with Corrosive",
            Self::Slag => "Slag range target and deal amplified follow-up damage",
        }
    }

    /// Default fallback XP reward granted on Marcus turn-in when no [`ExtractedMissionDef`] is
    /// attached (`UNVERIFIED` host stand-in).
    pub const fn default_reward_xp(self) -> u32 {
        match self {
            Self::Fire => 225,
            Self::Shock => 250,
            Self::Corrosive => 275,
            Self::Slag => 300,
        }
    }

    /// Default fallback cash/credits reward granted on Marcus turn-in when no
    /// [`ExtractedMissionDef`] is attached (`UNVERIFIED` host stand-in).
    pub const fn default_reward_credits(self) -> u32 {
        match self {
            Self::Fire => 75,
            Self::Shock => 100,
            Self::Corrosive => 125,
            Self::Slag => 150,
        }
    }
}

/// World-space anchors for Marcus's Sanctuary firing-range mission (`UNVERIFIED` host stand-in).
///
/// Real Sanctuary coordinates are discovered at runtime from the loaded map / NPC / population
/// points and supplied via [`Self::discovered`] or [`Self::from_marcus_and_dummy`]. Synthetic
/// fallback coordinates exist solely for offline unit tests (`AGENTS.md` rule 1: zero hardcoded
/// real Sanctuary coordinates).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SanctuaryMissionAnchors {
    /// Marcus's shop counter / giver interaction anchor `[X, Y, Z]` (uu).
    pub marcus_counter: [f64; 3],
    /// Firing-range target dummy spawn anchor `[X, Y, Z]` (uu).
    pub target_dummy: [f64; 3],
    /// Firing-range trigger zone center `[X, Y, Z]` (uu) where Maya enters the firing booth.
    pub range_zone_center: [f64; 3],
    /// Firing-range trigger zone radius (uu).
    pub range_zone_radius: f64,
    /// True when populated from runtime-discovered Sanctuary world actors rather than synthetic
    /// test defaults.
    pub discovered: bool,
}

impl Default for SanctuaryMissionAnchors {
    fn default() -> Self {
        Self::synthetic_fallback()
    }
}

impl SanctuaryMissionAnchors {
    /// Constructs validated runtime-discovered Sanctuary anchors for Marcus's counter, the
    /// firing-range target dummy, and the firing-range entry trigger zone (`UNVERIFIED`).
    ///
    /// Returns `None` if any coordinate is non-finite or `range_zone_radius <= 0.0`.
    pub fn discovered(
        marcus_counter: [f64; 3],
        target_dummy: [f64; 3],
        range_zone_center: [f64; 3],
        range_zone_radius: f64,
    ) -> Option<Self> {
        if !all_finite_v3(marcus_counter)
            || !all_finite_v3(target_dummy)
            || !all_finite_v3(range_zone_center)
            || !range_zone_radius.is_finite()
            || range_zone_radius <= 0.0
        {
            return None;
        }
        Some(Self {
            marcus_counter,
            target_dummy,
            range_zone_center,
            range_zone_radius,
            discovered: true,
        })
    }

    /// Convenience constructor when runtime discovery provides Marcus's counter anchor and the
    /// firing-range target dummy anchor (setting `range_zone_center = target_dummy`).
    ///
    /// Returns `None` if either coordinate is non-finite or `range_zone_radius <= 0.0`.
    pub fn from_marcus_and_dummy(
        marcus_counter: [f64; 3],
        target_dummy: [f64; 3],
        range_zone_radius: f64,
    ) -> Option<Self> {
        Self::discovered(marcus_counter, target_dummy, target_dummy, range_zone_radius)
    }

    /// Neutral synthetic fallback anchors for offline unit tests only (zero real Sanctuary coords;
    /// `AGENTS.md` rule 1).
    pub const fn synthetic_fallback() -> Self {
        Self {
            marcus_counter: DEFAULT_GIVER_LOCATION,
            target_dummy: DEFAULT_RANGE_CENTER,
            range_zone_center: DEFAULT_RANGE_CENTER,
            range_zone_radius: DEFAULT_RANGE_RADIUS_UU,
            discovered: false,
        }
    }

    /// True when all coordinates are finite and `range_zone_radius` is finite and positive.
    pub fn is_valid(&self) -> bool {
        all_finite_v3(self.marcus_counter)
            && all_finite_v3(self.target_dummy)
            && all_finite_v3(self.range_zone_center)
            && self.range_zone_radius.is_finite()
            && self.range_zone_radius > 0.0
    }

    /// Dynamically resolves Marcus's shop counter, firing-range target dummy, and range waypoint
    /// anchors from runtime-loaded world actors without embedding any hardcoded map coordinates in
    /// tracked source (`AGENTS.md` rule 1; cooked object-name hints from `Sanctuary_Dynamic.upk`,
    /// `SLICE_WORLD_PLACEMENT.md` 1a–1c; `UNVERIFIED` in live game).
    ///
    /// Returns `None` unless at least Marcus and either a target-dummy or range-waypoint actor are
    /// present with finite coordinates.
    pub fn resolve_from_world_actors(candidates: &[SanctuaryAnchorCandidate]) -> Option<Self> {
        let mut marcus_pos: Option<[f64; 3]> = None;
        let mut dummy_pos: Option<[f64; 3]> = None;
        let mut range_pos: Option<[f64; 3]> = None;
        let mut range_radius: Option<f64> = None;

        for cand in candidates {
            if !all_finite_v3(cand.location_uu) {
                continue;
            }
            let key = cand.object_or_archetype.to_ascii_lowercase();
            if marcus_pos.is_none()
                && (key.contains("pawn_marcus")
                    || key.contains("charclass_marcus")
                    || key == "marcus")
            {
                marcus_pos = Some(cand.location_uu);
            } else if dummy_pos.is_none()
                && (key.contains("targetholder")
                    || key.contains("pawn_targetdummy")
                    || key.contains("targetdummy")
                    || key.contains("rockpapergenocide_target"))
            {
                dummy_pos = Some(cand.location_uu);
            } else if range_pos.is_none()
                && (key.contains("rockpaper_gotorange")
                    || key.contains("willowwaypoint_9")
                    || key.contains("firing_range")
                    || key.contains("range_trigger"))
            {
                range_pos = Some(cand.location_uu);
                if let Some(r) = cand.trigger_radius_uu
                    && r.is_finite()
                    && r > 0.0
                {
                    range_radius = Some(r);
                }
            }
        }

        let marcus = marcus_pos?;
        let dummy = dummy_pos.or(range_pos)?;
        let zone_center = range_pos.unwrap_or(dummy);
        let radius = range_radius.unwrap_or(COOKED_RANGE_TRIGGER_RADIUS_UU);
        Self::discovered(marcus, dummy, zone_center, radius)
    }
}

/// Runtime-discovered world actor candidate fed into [`SanctuaryMissionAnchors::resolve_from_world_actors`]
/// so no real Sanctuary coordinates are ever hardcoded in tracked source (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryAnchorCandidate {
    /// Object path, archetype path, or canonical short name (e.g. `"GD_Marcus.Character.Pawn_Marcus"`).
    pub object_or_archetype: String,
    /// Runtime-decoded UE3 world location `[X, Y, Z]` (uu).
    pub location_uu: [f64; 3],
    /// Optional cylinder/sphere trigger radius (uu) decoded from a waypoint component.
    pub trigger_radius_uu: Option<f64>,
}

/// Outcome of evaluating firing-range dummy elemental immunity rules against an incoming hit
/// (mirrors `Sanctuary_Dynamic.upk` `CharClass_TargetDummy*` `Behavior_CompareObject` checks;
/// `UNVERIFIED` in live game).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DummyElementalImmunityResult {
    /// Hit matches the active stage's required element and deals full elemental damage.
    MatchingElement,
    /// Stage 4 (`Slag`): Slag hit coats/primes the target without prematurely killing it.
    SlagCoatingPrime,
    /// Stage 4 (`Slag`): Non-Slag follow-up against an already-slagged dummy deals amplified damage.
    SlagAmplifiedFollowUp,
    /// Wrong element (or unslagged non-Slag hit in Stage 4): target resists / is immune (`0` damage).
    ImmuneWrongElement,
}

/// Automatic ammo refill top-up queued by Marcus during active Rock, Paper, Genocide firing-range
/// trials so Maya never softlocks out of pistol ammo (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BorrowedWeaponAmmoRefill {
    pub item_id: &'static str,
    pub trial: RockPaperGenocideElement,
    pub magazine_rounds: u32,
    pub reserve_rounds: u32,
    pub reason: &'static str,
}

/// Explicit turn-in precondition verdict returned by [`RockPaperGenocideState::evaluate_turn_in_gate`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum RockPaperGenocideTurnInGate {
    /// Objective complete, unclaimed, and Maya is within interact distance aiming at Marcus.
    Ready {
        element: RockPaperGenocideElement,
        pending_xp: u32,
        pending_credits: u32,
    },
    /// All four trials are already completed and persisted.
    AllTrialsComplete,
    /// Active trial was already turned in.
    AlreadyTurnedIn(RockPaperGenocideElement),
    /// Active trial's firing-range objective is not yet complete.
    ObjectiveIncomplete {
        element: RockPaperGenocideElement,
        stage: SanctuaryFireMissionStage,
    },
    /// Maya is outside Marcus's interaction distance.
    NotInRange {
        distance_uu: f64,
        max_distance_uu: f64,
    },
    /// Maya is within distance but not aiming within [`GIVER_AIM_CONE_COS`] of Marcus.
    NotAimingAtGiver,
}

/// Progression pacing mode for [`RockPaperGenocideState`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RockPaperGenocideProgressionMode {
    /// Canonical Borderlands 2 pacing: each of the four elemental trials (`Fire`, `Shock`,
    /// `Corrosive`, `Slag`) is accepted and turned in separately at Marcus.
    #[default]
    PerTrialTurnIn,
    /// Continuous 4-stage firing-range gauntlet: accept once at Marcus -> complete `Fire`, `Shock`,
    /// `Corrosive`, and `Slag` back-to-back with automatic dummy resets and borrowed-weapon swaps
    /// -> turn in once at Marcus for the combined XP/cash payout and weapon reclaim.
    ChainedFourStage,
}

/// Semantic target of the active Rock, Paper, Genocide waypoint (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RockPaperGenocideWaypointTarget {
    /// Point Maya to Marcus's counter to accept the active elemental trial.
    MarcusAccept,
    /// Point Maya to the firing range / target dummy for the active elemental stage.
    TargetDummy(RockPaperGenocideElement),
    /// Point Maya back to Marcus's counter to turn in the completed objective and reclaim gear.
    MarcusTurnIn,
}

/// World-space objective waypoint snapshot for HUD compass, minimap, and 3D markers (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideWaypoint {
    pub target: RockPaperGenocideWaypointTarget,
    pub world_pos: [f64; 3],
    pub label: String,
    pub landmark_kind: &'static str,
}

/// Descriptor for Marcus's borrowed elemental tutorial pistol on one stage of Rock, Paper, Genocide
/// (`UNVERIFIED` host stand-in; zero game prose, `AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct BorrowedMissionWeaponSpec {
    /// Stable host item identifier used by `play.rs` to grant, swap, and reclaim the borrowed gun.
    pub item_id: &'static str,
    /// Elemental trial that lends this pistol.
    pub trial: RockPaperGenocideElement,
    /// Elemental damage type fired by this pistol.
    pub element: DamageElement,
    /// BL2 Scaleform SWF elemental card frame tag (`"fire"`, `"shock"`, `"corrosive"`, `"slag"`).
    pub card_element_tag: &'static str,
    /// Neutral own-words display name (`UNVERIFIED`).
    pub display_name: &'static str,
    /// Manufacturer label (`UNVERIFIED` host stand-in).
    pub manufacturer: &'static str,
    /// Confirmed UE3 `MissionWeaponBalanceDefinition` object path when documented (`Fire` only).
    pub balance_path: Option<&'static str>,
    /// Stand-in base impact damage per shot (`UNVERIFIED`).
    pub base_damage: f64,
    /// Stand-in elemental status DoT DPS (`0.0` for Slag; `UNVERIFIED`).
    pub status_dps: f64,
    /// Stand-in elemental status / Slag debuff duration in seconds (`UNVERIFIED`).
    pub status_duration_sec: f32,
    /// Stand-in elemental status / Slag proc chance in `0.0..=1.0` (`UNVERIFIED`).
    pub status_chance: f32,
    /// Stand-in fire interval in seconds (`UNVERIFIED`).
    pub fire_interval_sec: f32,
    /// Stand-in magazine capacity (`UNVERIFIED`).
    pub clip_size: u32,
    /// Stand-in reload duration in seconds (`UNVERIFIED`).
    pub reload_time_sec: f32,
    /// Neutral own-words HUD usage/swap instruction (`UNVERIFIED`).
    pub usage_instruction: &'static str,
    /// True for stage 4 (`Slag`): instructs the player to swap to a non-Slag weapon after coating
    /// the target dummy in Slag (`UNVERIFIED`).
    pub requires_non_slag_swap: bool,
}

impl BorrowedMissionWeaponSpec {
    /// Materializes this borrowed tutorial pistol as a ready-to-equip [`LoadoutSlot`] with
    /// `mission_weapon = true`, elemental card metadata, and matching `WeaponFiringProfile`
    /// element/status parameters (`UNVERIFIED` host stand-in for `play.rs` loadout integration).
    pub fn to_loadout_slot(&self, level: u32) -> LoadoutSlot {
        let lvl = level.clamp(1, 80);
        let clip = self.clip_size.max(1) as i32;
        let mut ws = WeaponStats::new(
            sanitize_positive_f64(self.base_damage, 30.0),
            f64::from(sanitize_positive_f32(self.fire_interval_sec, 0.25)),
            Some(1.0),
            Some(4000.0),
        );
        ws.clip_size = Some(clip);
        ws.initial_clip = Some(clip);
        ws.initial_total_ammo = Some(clip.saturating_mul(10));
        ws.reload_time = Some(f64::from(sanitize_positive_f32(self.reload_time_sec, 1.5)));
        let wf_elem = match self.element {
            DamageElement::Fire => FiringDamageElement::Fire,
            DamageElement::Shock => FiringDamageElement::Shock,
            DamageElement::Corrosive => FiringDamageElement::Corrosive,
            DamageElement::Slag => FiringDamageElement::Slag,
            DamageElement::Explosive => FiringDamageElement::Explosive,
            DamageElement::Kinetic => FiringDamageElement::Normal,
        };
        ws.firing_profile.element = wf_elem;
        ws.firing_profile.status = Some(StatusEffectSpec {
            element: wf_elem,
            dps: sanitize_non_negative_f64(self.status_dps, 0.0),
            duration_s: f64::from(sanitize_positive_f32(self.status_duration_sec, 5.0)),
            base_chance: f64::from(self.status_chance.clamp(0.0, 1.0)),
        });

        let mut slot = LoadoutSlot::new(
            self.display_name,
            self.manufacturer,
            WeaponFamily::Pistol,
            "Uncommon",
            lvl,
            ws,
            GestaltParts::default(),
        );
        slot.mission_weapon = true;
        slot.balance_path = self.balance_path.map(str::to_string);
        slot.card_element = Some(self.card_element_tag.to_string());
        slot.card_status_dps = (self.status_dps.is_finite() && self.status_dps > 0.0)
            .then_some(self.status_dps as f32);
        slot.card_status_chance = Some((self.status_chance.clamp(0.0, 1.0)) * 100.0);
        slot.card_text_lines = vec![self.usage_instruction.to_string()];
        slot
    }
}

/// Borrowed mission-weapon lifecycle action emitted by [`RockPaperGenocideState`] so `play.rs`
/// grants, swaps, and reclaims Marcus's elemental training pistols cleanly (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub enum BorrowedWeaponAction {
    /// Grant (or swap in) Marcus's borrowed training pistol for the active stage.
    Grant(BorrowedMissionWeaponSpec),
    /// Reclaim / remove Marcus's borrowed training pistol (`item_id`) on stage swap or turn-in.
    Reclaim {
        item_id: &'static str,
        trial: RockPaperGenocideElement,
    },
}

/// One row of the 4-stage Rock, Paper, Genocide HUD / Mission Log checklist (`1/4`..`4/4`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RockPaperGenocideChecklistEntry {
    /// 1-based stage index (`1..=4`).
    pub stage_number: u8,
    /// Elemental trial for this row.
    pub element: RockPaperGenocideElement,
    /// Objective label (hydrated from `ExtractedMissionDef` or neutral own-words fallback).
    pub label: String,
    /// True once this stage's firing-range target objective has been satisfied.
    pub completed: bool,
    /// True when this stage is the currently active firing-range step.
    pub active: bool,
}

/// Firing-range dummy behavior state mirrored from `SANCTUARY_RPG_MISSION.md`
/// (`Idle`, `Targetable`, elemental trial active, `Slagged`, `ObjectiveComplete`, `ResetTarget`;
/// `UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RangeDummyTrialState {
    /// Retracted / inactive before entering the firing range.
    Idle,
    /// Deployed on the range rail and ready for hits.
    Targetable,
    /// Actively evaluating hits for the specified elemental trial.
    ElementalActive(RockPaperGenocideElement),
    /// Slagged by a Slag hit; awaiting a non-Slag amplified follow-up hit (`SLAG_DAMAGE_MULTIPLIER`).
    SlagPrimed,
    /// Current elemental objective satisfied; awaiting Marcus turn-in.
    ObjectiveComplete,
    /// Resetting / respawning on the range rail.
    Resetting { remaining_sec: f32 },
}

/// Structured feedback returned by [`RockPaperGenocideState::register_dummy_hit`] (and
/// [`RockPaperGenocideState::on_range_kill`]) when a shot or DoT lands on the active elemental
/// firing-range target dummy (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ElementalRangeHitFeedback {
    pub trial: RockPaperGenocideElement,
    pub hit_element: DamageElement,
    pub damage_dealt: f64,
    pub effectiveness_multiplier: f64,
    pub is_effective_match: bool,
    pub dot_or_slag_applied: bool,
    pub slag_amp_triggered: bool,
    pub objective_completed: bool,
    pub dummy_killed: bool,
    pub dummy_state: RangeDummyTrialState,
    pub feedback_toast: String,
    /// Corrective hint emitted when a hit/kill used the wrong element or missed Slag priming
    /// (`None` on valid elemental progress; `UNVERIFIED`).
    pub wrong_element_hint: Option<String>,
    /// Next stage element when [`RockPaperGenocideProgressionMode::ChainedFourStage`] automatically
    /// advanced to the next trial and respawned the range target (`None` otherwise).
    pub advanced_to_next_element: Option<RockPaperGenocideElement>,
    /// True when a wrong-element or unslagged lethal kill immediately reset the range dummy so the
    /// stage never stalls (`UNVERIFIED`).
    pub dummy_reset_for_retry: bool,
    /// True when this hit stripped the target dummy's active shield pool (Stage 2 Shock).
    pub shield_broken: bool,
}

/// Per-element progress and idempotent payout record inside [`RockPaperGenocideState`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RockPaperGenocideStageRecord {
    pub element: RockPaperGenocideElement,
    pub stage: SanctuaryFireMissionStage,
    pub elemental_hits: u32,
    pub dot_or_slag_procs: u32,
    pub slag_amp_hits: u32,
    pub wrong_element_hits: u32,
    pub shield_breaks: u32,
    pub objective_kills: u32,
    pub turned_in: bool,
    pub reward_xp_awarded: u32,
    pub reward_credits_awarded: u32,
}

impl RockPaperGenocideStageRecord {
    fn new(element: RockPaperGenocideElement) -> Self {
        Self {
            element,
            stage: SanctuaryFireMissionStage::NotStarted,
            elemental_hits: 0,
            dot_or_slag_procs: 0,
            slag_amp_hits: 0,
            wrong_element_hits: 0,
            shield_breaks: 0,
            objective_kills: 0,
            turned_in: false,
            reward_xp_awarded: 0,
            reward_credits_awarded: 0,
        }
    }
}

/// Idempotent Marcus turn-in reward payout for one elemental firing-range trial (or combined
/// 4-stage payout in [`RockPaperGenocideProgressionMode::ChainedFourStage`]; `UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideTurnInPayout {
    pub element: RockPaperGenocideElement,
    pub reward_xp: u32,
    pub reward_credits: u32,
    pub reward_drop_pos: [f64; 3],
    pub next_element: Option<RockPaperGenocideElement>,
    pub all_trials_complete: bool,
    /// Stable host item ID of the borrowed tutorial pistol reclaimed at turn-in (`None` if no
    /// borrowed weapon was active).
    pub reclaimed_weapon_id: Option<&'static str>,
    pub status_toast: String,
}

/// Multi-elemental Sanctuary firing-range controller implementing all four Rock, Paper, Genocide
/// elemental trials (`Fire -> Shock -> Corrosive -> Slag`) with real discovered Marcus/TargetDummy
/// anchors, strictly non-hostile range dummies, borrowed elemental training pistols, wrong-element
/// corrective hints without stalling, `1/4`..`4/4` HUD/Mission Log checklists, waypoint switching,
/// idempotent XP/cash payouts, and save-persistence helpers (`UNVERIFIED` host stand-in; lanes
/// W1-SANCTUARY-SLICE-FT & WD-8, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct RockPaperGenocideState {
    definitions: [Option<ExtractedMissionDef>; 4],
    records: [RockPaperGenocideStageRecord; 4],
    active_element: RockPaperGenocideElement,
    dummy_state: RangeDummyTrialState,
    giver_name: String,
    giver_location: [f64; 3],
    target_dummy_location: [f64; 3],
    range_center: [f64; 3],
    range_radius: f64,
    anchors_discovered: bool,
    tracked: bool,
    strict_elemental_match: bool,
    elemental_immunity_mode: bool,
    require_kill: bool,
    auto_reset_on_wrong_kill: bool,
    progression_mode: RockPaperGenocideProgressionMode,
    default_respawn_delay_sec: Option<f32>,
    borrowed_weapon: Option<RockPaperGenocideElement>,
    pending_weapon_actions: Vec<BorrowedWeaponAction>,
    pending_ammo_refills: Vec<BorrowedWeaponAmmoRefill>,
    last_hint: Option<String>,
    player_level: u32,
    player_xp_percent: u8,
    completion_persisted: bool,
    total_xp_awarded: u32,
    total_credits_awarded: u32,
    revision: u64,
}

impl Default for RockPaperGenocideState {
    fn default() -> Self {
        Self::new(
            DEFAULT_GIVER_LOCATION,
            DEFAULT_RANGE_CENTER,
            DEFAULT_RANGE_RADIUS_UU,
        )
    }
}

impl RockPaperGenocideState {
    /// Creates a new 4-stage multi-elemental firing-range trial controller starting at
    /// [`RockPaperGenocideElement::Fire`] in [`RockPaperGenocideProgressionMode::PerTrialTurnIn`].
    pub fn new(giver_location: [f64; 3], range_center: [f64; 3], range_radius: f64) -> Self {
        let clean_giver = sanitize_v3(giver_location, DEFAULT_GIVER_LOCATION);
        let clean_range = sanitize_v3(range_center, DEFAULT_RANGE_CENTER);
        let clean_radius = sanitize_positive_f64(range_radius, DEFAULT_RANGE_RADIUS_UU);
        Self {
            definitions: [None, None, None, None],
            records: [
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Fire),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Shock),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Corrosive),
                RockPaperGenocideStageRecord::new(RockPaperGenocideElement::Slag),
            ],
            active_element: RockPaperGenocideElement::Fire,
            dummy_state: RangeDummyTrialState::Idle,
            giver_name: DEFAULT_GIVER_NAME.to_string(),
            giver_location: clean_giver,
            target_dummy_location: clean_range,
            range_center: clean_range,
            range_radius: clean_radius,
            anchors_discovered: false,
            tracked: true,
            strict_elemental_match: true,
            elemental_immunity_mode: false,
            require_kill: false,
            auto_reset_on_wrong_kill: true,
            progression_mode: RockPaperGenocideProgressionMode::PerTrialTurnIn,
            default_respawn_delay_sec: Some(DEFAULT_RANGE_DUMMY_RESPAWN_SEC),
            borrowed_weapon: None,
            pending_weapon_actions: Vec::new(),
            pending_ammo_refills: Vec::new(),
            last_hint: None,
            player_level: 8,
            player_xp_percent: 0,
            completion_persisted: false,
            total_xp_awarded: 0,
            total_credits_awarded: 0,
            revision: 1,
        }
    }

    /// Creates a 4-stage controller wired to explicit [`SanctuaryMissionAnchors`] (either real
    /// runtime-discovered Marcus counter + firing-range TargetDummy anchors or synthetic test
    /// fallbacks; `UNVERIFIED`).
    pub fn from_anchors(anchors: SanctuaryMissionAnchors) -> Self {
        let mut state = Self::new(
            anchors.marcus_counter,
            anchors.range_zone_center,
            anchors.range_zone_radius,
        );
        state.set_anchors(anchors);
        state
    }

    /// Creates a turnkey 4-stage firing-range gauntlet controller wired to `anchors` with:
    /// - [`RockPaperGenocideProgressionMode::ChainedFourStage`] (`Accept -> Fire kill -> Shock
    ///   shield+kill -> Corrosive armor kill -> Slag prime + non-Slag follow-up kill -> Turn In`),
    /// - strict elemental kill validation (`strict_elemental_match = true`, `require_kill = true`),
    /// - automatic zero-stall dummy reset on wrong-element kills (`auto_reset_on_wrong_kill = true`).
    pub fn new_chained_four_stage(anchors: SanctuaryMissionAnchors) -> Self {
        Self::from_anchors(anchors)
            .with_progression_mode(RockPaperGenocideProgressionMode::ChainedFourStage)
            .with_require_kill(true)
            .with_auto_reset_on_wrong_kill(true)
    }

    /// Updates Marcus's counter anchor, TargetDummy spawn anchor, and firing-range trigger zone
    /// atomically, ignoring non-finite or non-positive fields (`UNVERIFIED`).
    pub fn set_anchors(&mut self, anchors: SanctuaryMissionAnchors) -> &mut Self {
        let giver = sanitize_v3(anchors.marcus_counter, self.giver_location);
        let dummy = sanitize_v3(anchors.target_dummy, self.target_dummy_location);
        let range = sanitize_v3(anchors.range_zone_center, self.range_center);
        let radius = sanitize_positive_f64(anchors.range_zone_radius, self.range_radius);
        let discovered = anchors.discovered && anchors.is_valid();
        if self.giver_location != giver
            || self.target_dummy_location != dummy
            || self.range_center != range
            || self.range_radius != radius
            || self.anchors_discovered != discovered
        {
            self.giver_location = giver;
            self.target_dummy_location = dummy;
            self.range_center = range;
            self.range_radius = radius;
            self.anchors_discovered = discovered;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_anchors`].
    pub fn with_anchors(mut self, anchors: SanctuaryMissionAnchors) -> Self {
        self.set_anchors(anchors);
        self
    }

    /// Current mission anchors snapshot (Marcus counter, TargetDummy spawn, and firing-range zone).
    pub const fn anchors(&self) -> SanctuaryMissionAnchors {
        SanctuaryMissionAnchors {
            marcus_counter: self.giver_location,
            target_dummy: self.target_dummy_location,
            range_zone_center: self.range_center,
            range_zone_radius: self.range_radius,
            discovered: self.anchors_discovered,
        }
    }

    /// True when anchors were supplied from runtime-discovered Sanctuary world data rather than
    /// synthetic test defaults.
    pub const fn has_discovered_anchors(&self) -> bool {
        self.anchors_discovered
    }

    /// Sets Marcus's counter/giver world location `[X, Y, Z]` (uu), ignoring non-finite inputs.
    pub fn set_giver_location(&mut self, location: [f64; 3]) -> &mut Self {
        if all_finite_v3(location) && self.giver_location != location {
            self.giver_location = location;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_giver_location`].
    pub fn with_giver_location(mut self, location: [f64; 3]) -> Self {
        self.set_giver_location(location);
        self
    }

    /// Sets the firing-range target dummy world anchor `[X, Y, Z]` (uu), ignoring non-finite inputs.
    pub fn set_target_dummy_location(&mut self, location: [f64; 3]) -> &mut Self {
        if all_finite_v3(location) && self.target_dummy_location != location {
            self.target_dummy_location = location;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_target_dummy_location`].
    pub fn with_target_dummy_location(mut self, location: [f64; 3]) -> Self {
        self.set_target_dummy_location(location);
        self
    }

    /// Sets the firing-range entry trigger zone (`center` uu, positive `radius` uu), ignoring
    /// non-finite or non-positive inputs.
    pub fn set_range_zone(&mut self, center: [f64; 3], radius: f64) -> &mut Self {
        if all_finite_v3(center)
            && radius.is_finite()
            && radius > 0.0
            && (self.range_center != center || self.range_radius != radius)
        {
            self.range_center = center;
            self.range_radius = radius;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_range_zone`].
    pub fn with_range_zone(mut self, center: [f64; 3], radius: f64) -> Self {
        self.set_range_zone(center, radius);
        self
    }

    /// Overrides the mission giver display name (default `"Marcus"`).
    pub fn set_giver_name(&mut self, name: impl Into<String>) -> &mut Self {
        let next = name.into();
        if !next.trim().is_empty() && self.giver_name != next {
            self.giver_name = next;
            self.bump_revision();
        }
        self
    }

    /// Mission giver display name (default `"Marcus"`).
    pub fn giver_name(&self) -> &str {
        &self.giver_name
    }

    /// Mission giver world coordinates `[X, Y, Z]` (uu).
    pub const fn giver_location(&self) -> [f64; 3] {
        self.giver_location
    }

    /// Firing-range target dummy spawn coordinates `[X, Y, Z]` (uu).
    pub const fn target_dummy_location(&self) -> [f64; 3] {
        self.target_dummy_location
    }

    /// Firing-range entry trigger zone center `[X, Y, Z]` (uu).
    pub const fn range_center(&self) -> [f64; 3] {
        self.range_center
    }

    /// Firing-range entry trigger zone radius (uu).
    pub const fn range_radius(&self) -> f64 {
        self.range_radius
    }

    /// Attaches an [`ExtractedMissionDef`] read from the player's installed packages for one
    /// elemental trial (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub fn set_definition(
        &mut self,
        element: RockPaperGenocideElement,
        def: ExtractedMissionDef,
    ) -> &mut Self {
        self.definitions[element.index()] = Some(def);
        self.bump_revision();
        self
    }

    /// Attaches extracted mission definitions for all four stages at once (`[Fire, Shock,
    /// Corrosive, Slag]`).
    pub fn set_definitions(&mut self, defs: [Option<ExtractedMissionDef>; 4]) -> &mut Self {
        self.definitions = defs;
        self.bump_revision();
        self
    }

    /// Underlying extracted mission definition for `element`, when supplied.
    pub fn definition_for(&self, element: RockPaperGenocideElement) -> Option<&ExtractedMissionDef> {
        self.definitions[element.index()].as_ref()
    }

    /// Sets whether the mission is currently tracked on the HUD and Mission Log.
    pub fn set_tracked(&mut self, tracked: bool) -> &mut Self {
        if self.tracked != tracked {
            self.tracked = tracked;
            self.bump_revision();
        }
        self
    }

    /// True if the mission is currently tracked on the HUD and Mission Log.
    pub const fn tracked(&self) -> bool {
        self.tracked
    }

    /// Updates player level and XP bar percentage (`0..=100`) mirrored into [`Self::to_mission_log_view`].
    pub fn set_player_progression(&mut self, level: u32, xp_percent: u8) -> &mut Self {
        let lvl = level.max(1);
        let pct = xp_percent.min(100);
        if self.player_level != lvl || self.player_xp_percent != pct {
            self.player_level = lvl;
            self.player_xp_percent = pct;
            self.bump_revision();
        }
        self
    }

    /// Configures whether elemental trials strictly require matching elemental/Slag-amp hits
    /// (default `true`; setting `false` allows any kill as a softlock-safe fallback).
    pub fn set_strict_elemental_match(&mut self, strict: bool) -> &mut Self {
        if self.strict_elemental_match != strict {
            self.strict_elemental_match = strict;
            self.bump_revision();
        }
        self
    }

    /// Whether elemental trials strictly reject wrong-element damage/kills.
    pub const fn strict_elemental_match(&self) -> bool {
        self.strict_elemental_match
    }

    /// Configures whether wrong-element hits on the firing-range dummy are treated as **IMMUNE**
    /// (`0.0` effective damage applied to HP/shield, keeping the target alive for the matching
    /// element while emitting immunity feedback; mirrors `Sanctuary_Dynamic.upk` `CharClass_TargetDummy*`
    /// `Behavior_CompareObject` gating; `UNVERIFIED` in live game). Defaults to `false` to preserve
    /// existing host behavior for callers expecting kill-and-reset retries.
    pub fn set_elemental_immunity_mode(&mut self, enabled: bool) -> &mut Self {
        if self.elemental_immunity_mode != enabled {
            self.elemental_immunity_mode = enabled;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_elemental_immunity_mode`].
    pub fn with_elemental_immunity_mode(mut self, enabled: bool) -> Self {
        self.set_elemental_immunity_mode(enabled);
        self
    }

    /// True when wrong-element hits against the active range dummy are resisted as immune (`0` dmg).
    pub const fn elemental_immunity_mode(&self) -> bool {
        self.elemental_immunity_mode
    }

    /// Evaluates whether `hit_element` bypasses or triggers elemental immunity on `trial`'s
    /// firing-range target dummy (`UNVERIFIED` in live game; mirrors `CharClass_TargetDummy*`
    /// `Behavior_CompareObject` checks in `Sanctuary_Dynamic.upk`).
    pub const fn evaluate_dummy_element_immunity(
        trial: RockPaperGenocideElement,
        hit_element: DamageElement,
        was_slagged_before: bool,
    ) -> DummyElementalImmunityResult {
        match trial {
            RockPaperGenocideElement::Fire => {
                if matches!(hit_element, DamageElement::Fire) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Shock => {
                if matches!(hit_element, DamageElement::Shock) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Corrosive => {
                if matches!(hit_element, DamageElement::Corrosive) {
                    DummyElementalImmunityResult::MatchingElement
                } else {
                    DummyElementalImmunityResult::ImmuneWrongElement
                }
            }
            RockPaperGenocideElement::Slag => match hit_element {
                DamageElement::Slag => DummyElementalImmunityResult::SlagCoatingPrime,
                _ if was_slagged_before => DummyElementalImmunityResult::SlagAmplifiedFollowUp,
                _ => DummyElementalImmunityResult::ImmuneWrongElement,
            },
        }
    }

    /// Peeks pending Marcus borrowed-weapon ammo refills without draining them.
    pub fn pending_ammo_refills(&self) -> &[BorrowedWeaponAmmoRefill] {
        &self.pending_ammo_refills
    }

    /// Drains queued [`BorrowedWeaponAmmoRefill`]s emitted by Marcus during active elemental trials.
    pub fn drain_ammo_refills(&mut self) -> Vec<BorrowedWeaponAmmoRefill> {
        std::mem::take(&mut self.pending_ammo_refills)
    }

    /// Queues an immediate free ammo refill (and ensures the active stage's borrowed pistol is
    /// lent) when a Rock, Paper, Genocide stage is in progress (`GoToRange` or `KillTargetWithFire`).
    /// Returns `None` outside active stages (`UNVERIFIED` host stand-in).
    pub fn request_marcus_ammo_refill(&mut self) -> Option<BorrowedWeaponAmmoRefill> {
        if self.all_trials_complete() {
            return None;
        }
        if !matches!(
            self.active_stage(),
            SanctuaryFireMissionStage::GoToRange | SanctuaryFireMissionStage::KillTargetWithFire
        ) {
            return None;
        }
        let elem = self.active_element;
        if self.borrowed_weapon != Some(elem) {
            self.grant_borrowed_weapon_for(elem);
        }
        let spec = elem.borrowed_weapon_spec();
        let refill = BorrowedWeaponAmmoRefill {
            item_id: spec.item_id,
            trial: elem,
            magazine_rounds: spec.clip_size,
            reserve_rounds: spec.clip_size.saturating_mul(10),
            reason: "marcus_range_ammo_refill",
        };
        self.push_ammo_refill(refill.clone());
        self.bump_revision();
        Some(refill)
    }

    /// Automatic low-ammo safeguard during active firing-range stages: when Maya's borrowed pistol
    /// has `clip_remaining == 0` and `reserve_remaining < spec.clip_size`, automatically tops up
    /// magazine + reserve ammo so the firing-range trial can never softlock (`UNVERIFIED`).
    pub fn on_borrowed_weapon_ammo_state(
        &mut self,
        clip_remaining: u32,
        reserve_remaining: u32,
    ) -> Option<BorrowedWeaponAmmoRefill> {
        if self.all_trials_complete()
            || self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire
        {
            return None;
        }
        let elem = self.active_element;
        let spec = elem.borrowed_weapon_spec();
        if clip_remaining == 0 && reserve_remaining < spec.clip_size {
            let refill = BorrowedWeaponAmmoRefill {
                item_id: spec.item_id,
                trial: elem,
                magazine_rounds: spec.clip_size,
                reserve_rounds: spec.clip_size.saturating_mul(10),
                reason: "auto_low_ammo_top_up",
            };
            self.push_ammo_refill(refill.clone());
            self.bump_revision();
            Some(refill)
        } else {
            None
        }
    }

    /// Evaluates all turn-in gate preconditions against Marcus's counter without mutating state
    /// (`UNVERIFIED` host stand-in).
    pub fn evaluate_turn_in_gate(
        &self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> RockPaperGenocideTurnInGate {
        if self.all_trials_complete() {
            return RockPaperGenocideTurnInGate::AllTrialsComplete;
        }
        let elem = self.active_element;
        let rec = &self.records[elem.index()];
        if rec.turned_in {
            return RockPaperGenocideTurnInGate::AlreadyTurnedIn(elem);
        }
        if rec.stage != SanctuaryFireMissionStage::ReadyToTurnIn {
            return RockPaperGenocideTurnInGate::ObjectiveIncomplete {
                element: elem,
                stage: rec.stage,
            };
        }
        let Some(dist) = distance_v3(eye, self.giver_location) else {
            return RockPaperGenocideTurnInGate::NotInRange {
                distance_uu: f64::INFINITY,
                max_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            };
        };
        if dist > GIVER_INTERACTION_DISTANCE_UU {
            return RockPaperGenocideTurnInGate::NotInRange {
                distance_uu: dist,
                max_distance_uu: GIVER_INTERACTION_DISTANCE_UU,
            };
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return RockPaperGenocideTurnInGate::NotAimingAtGiver;
        }
        let (pending_xp, pending_credits) = self.pending_turn_in_rewards();
        RockPaperGenocideTurnInGate::Ready {
            element: elem,
            pending_xp,
            pending_credits,
        }
    }

    /// Configures whether each elemental stage requires defeating (killing) the target dummy with
    /// the required elemental mechanic (`true`) vs accepting non-lethal elemental damage/procs
    /// (`false`, default for [`Self::new`]; `true` for [`Self::new_chained_four_stage`]).
    pub fn set_require_kill(&mut self, require_kill: bool) -> &mut Self {
        if self.require_kill != require_kill {
            self.require_kill = require_kill;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_require_kill`].
    pub fn with_require_kill(mut self, require_kill: bool) -> Self {
        self.set_require_kill(require_kill);
        self
    }

    /// True when stages require killing the target dummy with the required elemental mechanic.
    pub const fn require_kill(&self) -> bool {
        self.require_kill
    }

    /// Configures whether killing the target dummy with the wrong element (or unslagged in Stage 4)
    /// immediately resets the dummy for retry without stalling (`true` by default).
    pub fn set_auto_reset_on_wrong_kill(&mut self, auto_reset: bool) -> &mut Self {
        if self.auto_reset_on_wrong_kill != auto_reset {
            self.auto_reset_on_wrong_kill = auto_reset;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_auto_reset_on_wrong_kill`].
    pub fn with_auto_reset_on_wrong_kill(mut self, auto_reset: bool) -> Self {
        self.set_auto_reset_on_wrong_kill(auto_reset);
        self
    }

    /// Configures progression pacing (`PerTrialTurnIn` vs `ChainedFourStage`).
    pub fn set_progression_mode(&mut self, mode: RockPaperGenocideProgressionMode) -> &mut Self {
        if self.progression_mode != mode {
            self.progression_mode = mode;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_progression_mode`].
    pub fn with_progression_mode(mut self, mode: RockPaperGenocideProgressionMode) -> Self {
        self.set_progression_mode(mode);
        self
    }

    /// Active progression pacing mode.
    pub const fn progression_mode(&self) -> RockPaperGenocideProgressionMode {
        self.progression_mode
    }

    /// Sets the default auto-respawn delay used by [`Self::spawn_active_dummy_at_anchor`] and
    /// stage auto-advances (`None` disables timer-based respawn; non-finite/non-positive becomes
    /// `None`).
    pub fn set_default_respawn_delay(&mut self, delay_sec: Option<f32>) -> &mut Self {
        let clean = delay_sec
            .filter(|d| d.is_finite() && *d > 0.0)
            .map(|d| d.min(MAX_RANGE_DUMMY_RESPAWN_SEC));
        if self.default_respawn_delay_sec != clean {
            self.default_respawn_delay_sec = clean;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_default_respawn_delay`].
    pub fn with_default_respawn_delay(mut self, delay_sec: Option<f32>) -> Self {
        self.set_default_respawn_delay(delay_sec);
        self
    }

    /// Currently active elemental trial (`Fire`, `Shock`, `Corrosive`, or `Slag`).
    pub const fn active_element(&self) -> RockPaperGenocideElement {
        self.active_element
    }

    /// 1-based stage number (`1..=4`) for the currently active elemental trial.
    pub const fn stage_number(&self) -> u8 {
        self.active_element.stage_number()
    }

    /// Total number of elemental trials (`4`).
    pub const fn total_stages(&self) -> u8 {
        RockPaperGenocideElement::ALL.len() as u8
    }

    /// Compact stage checklist counter (`"1/4"`..`"4/4"`).
    pub fn stage_checklist_tag(&self) -> String {
        format!("{}/{}", self.stage_number(), self.total_stages())
    }

    /// Actor path ID of the currently active elemental stage's firing-range target dummy.
    pub const fn active_dummy_id(&self) -> &'static str {
        self.active_element.dummy_id()
    }

    /// Current firing-range dummy state (`UNVERIFIED`).
    pub const fn dummy_state(&self) -> RangeDummyTrialState {
        self.dummy_state
    }

    /// Lifecycle stage of the currently active elemental trial.
    pub const fn active_stage(&self) -> SanctuaryFireMissionStage {
        self.records[self.active_element.index()].stage
    }

    /// Per-element progress and payout record.
    pub const fn record(&self, element: RockPaperGenocideElement) -> &RockPaperGenocideStageRecord {
        &self.records[element.index()]
    }

    /// Number of elemental stages whose firing-range objective has been satisfied (`0..=4`).
    pub fn completed_stage_count(&self) -> u8 {
        self.records
            .iter()
            .filter(|r| {
                matches!(
                    r.stage,
                    SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
                )
            })
            .count() as u8
    }

    /// Number of elemental trials turned in (`0..=4`).
    pub fn completed_trial_count(&self) -> u8 {
        self.records.iter().filter(|r| r.turned_in).count() as u8
    }

    /// True once all four elemental trials (`Fire`, `Shock`, `Corrosive`, `Slag`) have been
    /// completed and turned in.
    pub fn all_trials_complete(&self) -> bool {
        self.records.iter().all(|r| r.turned_in)
    }

    /// Completion persistence flag: `true` once all four stages are turned in (or restored as
    /// complete from an `OWSV` / `.sav` mission record) so Sanctuary never re-offers the finished
    /// questline.
    pub const fn completion_persisted(&self) -> bool {
        self.completion_persisted
    }

    /// Drop-in compatibility alias for [`Self::completion_persisted`].
    pub const fn turn_in_claimed(&self) -> bool {
        self.completion_persisted
    }

    /// Cumulative XP granted across all turned-in elemental trials.
    pub const fn total_xp_awarded(&self) -> u32 {
        self.total_xp_awarded
    }

    /// Cumulative cash/credits granted across all turned-in elemental trials.
    pub const fn total_credits_awarded(&self) -> u32 {
        self.total_credits_awarded
    }

    /// Cumulative `(xp, credits)` claimed across all turn-ins.
    pub const fn claimed_rewards(&self) -> (u32, u32) {
        (self.total_xp_awarded, self.total_credits_awarded)
    }

    /// Most recent corrective wrong-element or Slag-swap hint, if any (`UNVERIFIED`).
    pub fn last_hint(&self) -> Option<&str> {
        self.last_hint.as_deref()
    }

    /// Borrowed tutorial pistol descriptor for any specified stage (`Fire`, `Shock`, `Corrosive`,
    /// or `Slag`).
    pub const fn borrowed_weapon_for_stage(
        element: RockPaperGenocideElement,
    ) -> BorrowedMissionWeaponSpec {
        element.borrowed_weapon_spec()
    }

    /// Currently lent borrowed tutorial pistol (`None` before accept and after final turn-in).
    pub fn active_borrowed_weapon(&self) -> Option<BorrowedMissionWeaponSpec> {
        self.borrowed_weapon.map(RockPaperGenocideElement::borrowed_weapon_spec)
    }

    /// Drains queued [`BorrowedWeaponAction`]s (`Grant` / `Reclaim`) emitted since the last drain
    /// so `play.rs` can synchronize Maya's loadout cleanly without leaking mission weapons.
    pub fn drain_borrowed_weapon_actions(&mut self) -> Vec<BorrowedWeaponAction> {
        std::mem::take(&mut self.pending_weapon_actions)
    }

    /// Monotonic revision counter bumped on every state mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    fn push_weapon_action(&mut self, action: BorrowedWeaponAction) {
        if self.pending_weapon_actions.len() >= MAX_PENDING_WEAPON_ACTIONS {
            self.pending_weapon_actions.remove(0);
        }
        self.pending_weapon_actions.push(action);
    }

    fn push_ammo_refill(&mut self, refill: BorrowedWeaponAmmoRefill) {
        if self.pending_ammo_refills.len() >= MAX_PENDING_AMMO_REFILLS {
            self.pending_ammo_refills.remove(0);
        }
        self.pending_ammo_refills.push(refill);
    }

    /// Active mission title for the current stage (from [`ExtractedMissionDef`] or neutral fallback).
    pub fn active_mission_title(&self) -> &str {
        self.title_for(self.active_element)
    }

    /// Active objective title carrying the `[1/4]`..`[4/4]` stage progress tag (`UNVERIFIED`).
    pub fn active_objective_title(&self) -> String {
        format!(
            "{} [{}]",
            self.title_for(self.active_element),
            self.stage_checklist_tag()
        )
    }

    /// Full 4-stage checklist (`1/4` Fire, `2/4` Shock, `3/4` Corrosive, `4/4` Slag) for HUD and
    /// Mission Log rendering (`UNVERIFIED`).
    pub fn stage_checklist(&self) -> Vec<RockPaperGenocideChecklistEntry> {
        let all_done = self.all_trials_complete();
        RockPaperGenocideElement::ALL
            .iter()
            .map(|&elem| {
                let rec = &self.records[elem.index()];
                let completed = matches!(
                    rec.stage,
                    SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
                );
                let active = !all_done
                    && elem == self.active_element
                    && matches!(
                        rec.stage,
                        SanctuaryFireMissionStage::GoToRange
                            | SanctuaryFireMissionStage::KillTargetWithFire
                    );
                RockPaperGenocideChecklistEntry {
                    stage_number: elem.stage_number(),
                    element: elem,
                    label: format!(
                        "{}/4: {}",
                        elem.stage_number(),
                        self.objective_label_for(elem)
                    ),
                    completed,
                    active,
                }
            })
            .collect()
    }

    /// Title for `element` (from [`ExtractedMissionDef`] when supplied, else neutral fallback).
    pub fn title_for(&self, element: RockPaperGenocideElement) -> &str {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| element.fallback_title())
    }

    /// Objective label for `element` (from [`ExtractedMissionDef`] when supplied, else neutral fallback).
    pub fn objective_label_for(&self, element: RockPaperGenocideElement) -> &str {
        if let Some(def) = self.definitions[element.index()].as_ref() {
            let obj = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(o) = obj {
                if !o.progress_message.is_empty() {
                    return o.progress_message.as_str();
                }
                if !o.name.is_empty() {
                    return o.name.as_str();
                }
            }
        }
        element.fallback_objective_label()
    }

    /// Reward XP for `element` (from [`ExtractedMissionDef`] if `> 0`, else clean-room fallback).
    pub fn reward_xp_for(&self, element: RockPaperGenocideElement) -> u32 {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.xp)
            .filter(|&xp| xp > 0)
            .unwrap_or_else(|| element.default_reward_xp())
    }

    /// Reward credits for `element` (from [`ExtractedMissionDef`] if `> 0`, else clean-room fallback).
    pub fn reward_credits_for(&self, element: RockPaperGenocideElement) -> u32 {
        self.definitions[element.index()]
            .as_ref()
            .map(|d| d.credits)
            .filter(|&c| c > 0)
            .unwrap_or_else(|| element.default_reward_credits())
    }

    /// Pending `(xp, credits)` payable on the next Marcus turn-in (`PerTrialTurnIn`: active trial's
    /// payout; `ChainedFourStage`: sum of all 4 unclaimed trials' payouts).
    pub fn pending_turn_in_rewards(&self) -> (u32, u32) {
        if self.all_trials_complete() {
            return (0, 0);
        }
        match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                let elem = self.active_element;
                if self.records[elem.index()].turned_in {
                    return (0, 0);
                }
                (self.reward_xp_for(elem), self.reward_credits_for(elem))
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                let mut xp = 0u32;
                let mut credits = 0u32;
                for elem in RockPaperGenocideElement::ALL {
                    if !self.records[elem.index()].turned_in {
                        xp = xp.saturating_add(self.reward_xp_for(elem));
                        credits = credits.saturating_add(self.reward_credits_for(elem));
                    }
                }
                (xp, credits)
            }
        }
    }

    /// Active world-space waypoint switching deterministically between Marcus's counter (for
    /// accept/turn-in) and the firing-range / TargetDummy anchor (during active elemental stages),
    /// returning `None` once all 4 trials are turned in (`UNVERIFIED`).
    pub fn active_waypoint(&self) -> Option<RockPaperGenocideWaypoint> {
        if self.all_trials_complete() {
            return None;
        }
        let elem = self.active_element;
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::MarcusAccept,
                world_pos: self.giver_location,
                label: self.giver_name.clone(),
                landmark_kind: "eligible",
            }),
            SanctuaryFireMissionStage::GoToRange => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::TargetDummy(elem),
                world_pos: self.range_center,
                label: FALLBACK_GO_TO_RANGE_LABEL.to_string(),
                landmark_kind: "objective",
            }),
            SanctuaryFireMissionStage::KillTargetWithFire => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::TargetDummy(elem),
                world_pos: self.target_dummy_location,
                label: format!(
                    "{}/4: {}",
                    elem.stage_number(),
                    self.objective_label_for(elem)
                ),
                landmark_kind: "objective",
            }),
            SanctuaryFireMissionStage::ReadyToTurnIn => Some(RockPaperGenocideWaypoint {
                target: RockPaperGenocideWaypointTarget::MarcusTurnIn,
                world_pos: self.giver_location,
                label: format!("Turn In to {}", self.giver_name),
                landmark_kind: "turnin",
            }),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Convenience `[f32; 3]` active waypoint world coordinates for drop-in use in
    /// `PlayWorld::active_waypoint_world_uu`.
    pub fn active_waypoint_world_uu(&self) -> Option<[f32; 3]> {
        let wp = self.active_waypoint()?;
        if !all_finite_v3(wp.world_pos) {
            return None;
        }
        Some(v3_to_f32(wp.world_pos))
    }

    fn is_aiming_at_giver(&self, eye: [f64; 3], rot: Rotator) -> bool {
        let Some(dist) = distance_v3(eye, self.giver_location) else {
            return false;
        };
        if dist > GIVER_INTERACTION_DISTANCE_UU {
            return false;
        }
        if dist <= 1.0e-6 {
            return true;
        }
        let fwd = rotator_axes(rot)[0];
        if !all_finite_v3(fwd) {
            return false;
        }
        let dx = (self.giver_location[0] - eye[0]) / dist;
        let dy = (self.giver_location[1] - eye[1]) / dist;
        let dz = (self.giver_location[2] - eye[2]) / dist;
        let cos_angle = dx * fwd[0] + dy * fwd[1] + dz * fwd[2];
        cos_angle.is_finite() && cos_angle >= GIVER_AIM_CONE_COS
    }

    fn compute_reward_drop_pos(&self, player_eye: [f64; 3]) -> [f64; 3] {
        let mut drop = self.giver_location;
        if all_finite_v3(player_eye) {
            let dx = player_eye[0] - self.giver_location[0];
            let dy = player_eye[1] - self.giver_location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-6 {
                let horiz = sqrt_f64(horiz_sq);
                let step = REWARD_DROP_FORWARD_OFFSET_UU.min(horiz * 0.5);
                let nx = self.giver_location[0] + (dx / horiz) * step;
                let ny = self.giver_location[1] + (dy / horiz) * step;
                if nx.is_finite() && ny.is_finite() {
                    drop[0] = nx;
                    drop[1] = ny;
                }
            }
        }
        drop
    }

    fn grant_borrowed_weapon_for(&mut self, element: RockPaperGenocideElement) {
        if let Some(prev) = self.borrowed_weapon.take() {
            if prev == element {
                self.borrowed_weapon = Some(element);
                return;
            }
            self.push_weapon_action(BorrowedWeaponAction::Reclaim {
                item_id: prev.borrowed_weapon_item_id(),
                trial: prev,
            });
        }
        self.borrowed_weapon = Some(element);
        self.push_weapon_action(BorrowedWeaponAction::Grant(element.borrowed_weapon_spec()));
    }

    fn reclaim_active_borrowed_weapon(&mut self) -> Option<&'static str> {
        let prev = self.borrowed_weapon.take()?;
        let item_id = prev.borrowed_weapon_item_id();
        self.push_weapon_action(BorrowedWeaponAction::Reclaim {
            item_id,
            trial: prev,
        });
        Some(item_id)
    }

    /// Returns the contextual Marcus interaction prompt when Maya is within
    /// [`GIVER_INTERACTION_DISTANCE_UU`] (`350 uu`) and aiming within [`GIVER_AIM_CONE_COS`].
    pub fn aim_prompt(&self, eye: [f64; 3], rot: Rotator) -> Option<String> {
        if self.all_trials_complete() || !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => Some("Accept Mission".to_string()),
            SanctuaryFireMissionStage::GoToRange
            | SanctuaryFireMissionStage::KillTargetWithFire => {
                Some(format!("Talk to {}", self.giver_name))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => Some("Turn In Mission".to_string()),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Accepts the currently active elemental trial (`NotStarted -> GoToRange`), queuing Marcus's
    /// borrowed training pistol grant for this stage. Returns `false` if already started or all
    /// trials are already complete.
    pub fn accept_active_trial(&mut self) -> bool {
        if self.all_trials_complete() {
            return false;
        }
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].stage != SanctuaryFireMissionStage::NotStarted {
            return false;
        }
        self.records[idx].stage = SanctuaryFireMissionStage::GoToRange;
        self.dummy_state = RangeDummyTrialState::Idle;
        self.last_hint = None;
        self.grant_borrowed_weapon_for(elem);
        self.bump_revision();
        true
    }

    /// Advances `GoToRange -> KillTargetWithFire` once Maya steps inside the firing-range zone and
    /// transitions the dummy into [`RangeDummyTrialState::ElementalActive`].
    pub fn on_player_position(&mut self, loc: [f64; 3]) -> bool {
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].stage != SanctuaryFireMissionStage::GoToRange {
            return false;
        }
        let Some(dist) = distance_v3(loc, self.range_center) else {
            return false;
        };
        if dist <= self.range_radius {
            self.records[idx].stage = SanctuaryFireMissionStage::KillTargetWithFire;
            self.dummy_state = RangeDummyTrialState::ElementalActive(elem);
            if self.borrowed_weapon != Some(elem) {
                self.grant_borrowed_weapon_for(elem);
            }
            if elem == RockPaperGenocideElement::Slag {
                self.last_hint = Some(elem.borrowed_weapon_spec().usage_instruction.to_string());
            }
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Drop-in range-entry helper: advances `GoToRange -> KillTargetWithFire` when Maya enters the
    /// firing range AND spawns the active stage's strictly non-hostile TargetDummy at
    /// [`Self::target_dummy_location`] (stripping any hostile skirmishers from Sanctuary's range).
    pub fn on_player_position_with_range(
        &mut self,
        loc: [f64; 3],
        range: &mut SanctuaryRangeCombatState,
    ) -> bool {
        let entered = self.on_player_position(loc);
        if entered {
            let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
        }
        entered
    }

    /// Spawns (or resets) the strictly non-hostile range target dummy (`hostile = false`,
    /// `can_attack = false`) configured for [`Self::active_element`] inside `range` at `location`
    /// with optional auto-respawn delay, clearing any stale prior-stage dummies and hostile
    /// combatants so Sanctuary remains a safe hub (`UNVERIFIED`).
    pub fn spawn_active_dummy(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        location: [f64; 3],
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        let elem = self.active_element;
        let loc = sanitize_v3(location, self.target_dummy_location);
        range.remove_hostile_combatants();
        range.clear_elemental_trial_dummies();
        let spawned = range.spawn_elemental_trial_dummy(elem, loc, respawn_delay_sec);
        if spawned {
            self.dummy_state = if self.active_stage() == SanctuaryFireMissionStage::KillTargetWithFire
            {
                RangeDummyTrialState::ElementalActive(elem)
            } else {
                RangeDummyTrialState::Targetable
            };
            self.bump_revision();
        }
        spawned
    }

    /// Convenience variant of [`Self::spawn_active_dummy`] using [`Self::target_dummy_location`].
    pub fn spawn_active_dummy_at_anchor(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        respawn_delay_sec: Option<f32>,
    ) -> bool {
        self.spawn_active_dummy(range, self.target_dummy_location, respawn_delay_sec)
    }

    /// Synchronizes [`Self::dummy_state`] and Sanctuary range safety with `range` after each
    /// `SanctuaryRangeCombatState::step` (`UNVERIFIED`):
    /// - strips any hostile combatants from Sanctuary's safe firing range,
    /// - ensures the active stage's non-hostile TargetDummy exists while `KillTargetWithFire`,
    /// - transitions `Resetting -> ElementalActive` once a respawn completes,
    /// - clears `SlagPrimed` back to `ElementalActive(Slag)` if the Slag debuff timed out.
    pub fn sync_with_range(&mut self, range: &mut SanctuaryRangeCombatState) {
        range.remove_hostile_combatants();
        if self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire {
            return;
        }
        let elem = self.active_element;
        let dummy_id = elem.dummy_id();
        match range.combatant_by_id(dummy_id) {
            None => {
                let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
            }
            Some(d) if !d.alive => {
                if d.respawn_delay_sec.is_none() {
                    if range.respawn_combatant_now(dummy_id) {
                        self.dummy_state = RangeDummyTrialState::ElementalActive(elem);
                        self.bump_revision();
                    }
                } else {
                    let rem = sanitize_non_negative_f32(d.respawn_remaining_sec, 0.0);
                    let next_state = RangeDummyTrialState::Resetting { remaining_sec: rem };
                    if self.dummy_state != next_state {
                        self.dummy_state = next_state;
                        self.bump_revision();
                    }
                }
            }
            Some(d) => {
                let slagged = d.is_slagged();
                let next_state = if elem == RockPaperGenocideElement::Slag && slagged {
                    RangeDummyTrialState::SlagPrimed
                } else {
                    RangeDummyTrialState::ElementalActive(elem)
                };
                if self.dummy_state != next_state {
                    self.dummy_state = next_state;
                    self.bump_revision();
                }
            }
        }
    }

    fn complete_active_objective(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        trial: RockPaperGenocideElement,
        was_kill: bool,
    ) -> Option<RockPaperGenocideElement> {
        let idx = trial.index();
        if was_kill {
            self.records[idx].objective_kills = self.records[idx].objective_kills.saturating_add(1);
        }
        self.last_hint = None;
        match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                self.records[idx].stage = SanctuaryFireMissionStage::ReadyToTurnIn;
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                None
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                if let Some(next_elem) = trial.next() {
                    range.discard_pending_kills_for(trial.dummy_id());
                    self.records[idx].stage = SanctuaryFireMissionStage::Complete;
                    self.active_element = next_elem;
                    self.records[next_elem.index()].stage =
                        SanctuaryFireMissionStage::KillTargetWithFire;
                    self.grant_borrowed_weapon_for(next_elem);
                    let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
                    self.dummy_state = RangeDummyTrialState::ElementalActive(next_elem);
                    if next_elem == RockPaperGenocideElement::Slag {
                        self.last_hint =
                            Some(next_elem.borrowed_weapon_spec().usage_instruction.to_string());
                    }
                    Some(next_elem)
                } else {
                    self.records[idx].stage = SanctuaryFireMissionStage::ReadyToTurnIn;
                    self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                    None
                }
            }
        }
    }

    /// Applies an elemental shot against the active trial's firing-range dummy in `range`, returning
    /// structured vulnerability, DoT/Slag proc, wrong-element hint, and objective-progression
    /// feedback (`UNVERIFIED`).
    ///
    /// - **Fire** (`1/4`): Flesh dummy (`1.5x` Fire multiplier).
    /// - **Shock** (`2/4`): Shielded dummy (`2.0x` Shock vs shield).
    /// - **Corrosive** (`3/4`): Armored dummy (`1.5x` Corrosive vs armor).
    /// - **Slag** (`4/4`): Flesh dummy; first a `Slag` hit primes [`RangeDummyTrialState::SlagPrimed`],
    ///   then a non-Slag follow-up benefits from [`SLAG_DAMAGE_MULTIPLIER`] (`2.0x`).
    ///
    /// When [`Self::require_kill`] is `true` (e.g. [`Self::new_chained_four_stage`]), each stage
    /// completes only upon killing the dummy with its required elemental mechanic. Wrong-element
    /// hits/kills never advance the stage, emit a crisp `wrong_element_hint`, and cleanly reset
    /// the dummy on lethal mistakes so the firing range never stalls.
    #[allow(clippy::too_many_arguments)]
    pub fn register_dummy_hit(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        raw_damage: f64,
        element: DamageElement,
        is_critical: bool,
        status_dps: f64,
        status_chance: f32,
        hit_world_pos: Option<[f64; 3]>,
    ) -> Option<ElementalRangeHitFeedback> {
        if !raw_damage.is_finite() || raw_damage <= 0.0 {
            return None;
        }
        let trial = self.active_element;
        let dummy_id = trial.dummy_id();
        let (was_slagged_before, had_shield_before, armor_before) = {
            let d = range.combatant_by_id(dummy_id)?;
            if !d.can_take_hits() {
                return None;
            }
            (
                d.is_slagged(),
                d.max_shield > 0.0 && d.shield > 0.0,
                d.armor_kind,
            )
        };

        if matches!(self.dummy_state, RangeDummyTrialState::Resetting { .. }) {
            self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
        }

        let idx = trial.index();
        let active_for_objective =
            self.records[idx].stage == SanctuaryFireMissionStage::KillTargetWithFire;

        // Opt-in elemental immunity gate (`CharClass_TargetDummy*` `Behavior_CompareObject` parity;
        // `UNVERIFIED` in live game): wrong-element shots (or unslagged non-Slag shots on Stage 4)
        // deal 0 damage and emit crisp IMMUNE feedback without ever killing or stalling the dummy.
        if self.elemental_immunity_mode && active_for_objective && self.strict_elemental_match {
            match Self::evaluate_dummy_element_immunity(trial, element, was_slagged_before) {
                DummyElementalImmunityResult::ImmuneWrongElement => {
                    self.records[idx].wrong_element_hits =
                        self.records[idx].wrong_element_hits.saturating_add(1);
                    let hint = if trial == RockPaperGenocideElement::Slag {
                        "IMMUNE: Target is not slagged — coat with Marcus's Slag pistol first, then swap to a non-Slag weapon!"
                            .to_string()
                    } else {
                        format!(
                            "IMMUNE ({element:?}): Only {:?} damages this range target.",
                            trial.required_element()
                        )
                    };
                    self.last_hint = Some(hint.clone());
                    self.bump_revision();
                    return Some(ElementalRangeHitFeedback {
                        trial,
                        hit_element: element,
                        damage_dealt: 0.0,
                        effectiveness_multiplier: 0.0,
                        is_effective_match: false,
                        dot_or_slag_applied: false,
                        slag_amp_triggered: false,
                        objective_completed: false,
                        dummy_killed: false,
                        dummy_state: self.dummy_state,
                        feedback_toast: hint.clone(),
                        wrong_element_hint: Some(hint),
                        advanced_to_next_element: None,
                        dummy_reset_for_retry: false,
                        shield_broken: false,
                    });
                }
                DummyElementalImmunityResult::SlagCoatingPrime => {
                    // Prevent a high-damage Slag shot (or a shot on a 1 HP target) from prematurely
                    // killing the Stage 4 dummy before the player swaps to a non-Slag weapon.
                    let cur_hp = range.combatant_by_id(dummy_id).map_or(0.0, |d| d.hp);
                    let safe_slag_dmg = if cur_hp.is_finite() && cur_hp > 1.0 {
                        raw_damage.min(cur_hp - 1.0)
                    } else {
                        0.0
                    };
                    let (damage_dealt, shield_broken) = if safe_slag_dmg > 0.0 {
                        let dmg_ev = range.apply_elemental_damage(
                            dummy_id,
                            safe_slag_dmg,
                            DamageElement::Slag,
                            is_critical,
                            0.0,
                            1.0,
                            hit_world_pos,
                        )?;
                        (f64::from(dmg_ev.amount), dmg_ev.shield_broken)
                    } else {
                        if !range.prime_slag_without_damage(dummy_id, DEFAULT_SLAG_DURATION_SEC) {
                            return None;
                        }
                        (0.0, false)
                    };
                    self.records[idx].elemental_hits =
                        self.records[idx].elemental_hits.saturating_add(1);
                    self.records[idx].dot_or_slag_procs =
                        self.records[idx].dot_or_slag_procs.saturating_add(1);
                    self.dummy_state = RangeDummyTrialState::SlagPrimed;
                    let toast =
                        "Target slagged — switch to a non-Slag weapon for 2x damage".to_string();
                    self.last_hint = Some(toast.clone());
                    self.bump_revision();
                    return Some(ElementalRangeHitFeedback {
                        trial,
                        hit_element: DamageElement::Slag,
                        damage_dealt: if damage_dealt.is_finite() && damage_dealt >= 0.0 {
                            damage_dealt
                        } else {
                            0.0
                        },
                        effectiveness_multiplier: 1.0,
                        is_effective_match: true,
                        dot_or_slag_applied: true,
                        slag_amp_triggered: false,
                        objective_completed: false,
                        dummy_killed: false,
                        dummy_state: self.dummy_state,
                        feedback_toast: toast,
                        wrong_element_hint: None,
                        advanced_to_next_element: None,
                        dummy_reset_for_retry: false,
                        shield_broken,
                    });
                }
                DummyElementalImmunityResult::MatchingElement
                | DummyElementalImmunityResult::SlagAmplifiedFollowUp => {}
            }
        }

        let effectiveness_multiplier = if was_slagged_before && element != DamageElement::Slag {
            let surface_mult = if had_shield_before {
                element.multiplier_vs_shield()
            } else {
                element.multiplier_vs_armor_kind(armor_before)
            };
            surface_mult * SLAG_DAMAGE_MULTIPLIER
        } else if had_shield_before {
            element.multiplier_vs_shield()
        } else {
            element.multiplier_vs_armor_kind(armor_before)
        };

        let dmg_ev = range.apply_elemental_damage(
            dummy_id,
            raw_damage,
            element,
            is_critical,
            status_dps,
            status_chance,
            hit_world_pos,
        )?;

        let (dot_or_slag_applied, is_slagged_after) = match range.combatant_by_id(dummy_id) {
            Some(d) if d.alive => match element {
                DamageElement::Fire => (d.is_burning(), d.is_slagged()),
                DamageElement::Shock => (d.is_electrocuted(), d.is_slagged()),
                DamageElement::Corrosive => (d.is_corroding(), d.is_slagged()),
                DamageElement::Slag => (d.is_slagged(), d.is_slagged()),
                DamageElement::Kinetic | DamageElement::Explosive => (false, d.is_slagged()),
            },
            _ => (false, false),
        };

        let slag_amp_triggered = was_slagged_before && element != DamageElement::Slag;
        let is_effective_match = match trial {
            RockPaperGenocideElement::Fire => element == DamageElement::Fire,
            RockPaperGenocideElement::Shock => element == DamageElement::Shock,
            RockPaperGenocideElement::Corrosive => element == DamageElement::Corrosive,
            RockPaperGenocideElement::Slag => {
                (element == DamageElement::Slag && !dmg_ev.killed) || slag_amp_triggered
            }
        };

        let mut objective_completed = false;

        if is_effective_match {
            self.records[idx].elemental_hits = self.records[idx].elemental_hits.saturating_add(1);
        } else {
            self.records[idx].wrong_element_hits =
                self.records[idx].wrong_element_hits.saturating_add(1);
        }
        if dot_or_slag_applied {
            self.records[idx].dot_or_slag_procs =
                self.records[idx].dot_or_slag_procs.saturating_add(1);
        }
        if slag_amp_triggered {
            self.records[idx].slag_amp_hits = self.records[idx].slag_amp_hits.saturating_add(1);
        }
        if dmg_ev.shield_broken {
            self.records[idx].shield_breaks = self.records[idx].shield_breaks.saturating_add(1);
        }

        if active_for_objective {
            if self.require_kill {
                match trial {
                    RockPaperGenocideElement::Fire => {
                        if (element == DamageElement::Fire && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Shock => {
                        if (element == DamageElement::Shock && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Corrosive => {
                        if (element == DamageElement::Corrosive && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Slag => {
                        if (slag_amp_triggered && dmg_ev.killed)
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        } else if element == DamageElement::Slag
                            && !dmg_ev.killed
                            && (dot_or_slag_applied || is_slagged_after)
                        {
                            self.dummy_state = RangeDummyTrialState::SlagPrimed;
                        }
                    }
                }
            } else {
                match trial {
                    RockPaperGenocideElement::Fire => {
                        if (element == DamageElement::Fire
                            && (dot_or_slag_applied
                                || dmg_ev.killed
                                || effectiveness_multiplier > 1.0))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Shock => {
                        if (element == DamageElement::Shock
                            && (dmg_ev.shield_broken
                                || dot_or_slag_applied
                                || dmg_ev.killed
                                || had_shield_before))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Corrosive => {
                        if (element == DamageElement::Corrosive
                            && (dot_or_slag_applied
                                || dmg_ev.killed
                                || effectiveness_multiplier > 1.0))
                            || (!self.strict_elemental_match && dmg_ev.killed)
                        {
                            objective_completed = true;
                        }
                    }
                    RockPaperGenocideElement::Slag => {
                        if slag_amp_triggered || (!self.strict_elemental_match && dmg_ev.killed) {
                            objective_completed = true;
                        } else if element == DamageElement::Slag
                            && !dmg_ev.killed
                            && (dot_or_slag_applied || is_slagged_after)
                        {
                            self.dummy_state = RangeDummyTrialState::SlagPrimed;
                        }
                    }
                }
            }
        }

        let mut advanced_to_next_element = None;
        let mut wrong_element_hint: Option<String> = None;
        let mut dummy_reset_for_retry = false;

        if objective_completed {
            advanced_to_next_element = self.complete_active_objective(range, trial, dmg_ev.killed);
        } else if active_for_objective {
            wrong_element_hint = match trial {
                RockPaperGenocideElement::Slag => {
                    if element == DamageElement::Slag && dmg_ev.killed {
                        Some(
                            "Target defeated by Slag alone — coat with Slag first, then swap to a non-Slag weapon for amplified follow-up damage!"
                                .to_string(),
                        )
                    } else if !was_slagged_before && element != DamageElement::Slag {
                        if dmg_ev.killed {
                            Some(
                                "Unslagged kill does not count — coat the target with Slag first, then swap to a non-Slag weapon! Resetting target."
                                    .to_string(),
                            )
                        } else {
                            Some(
                                "Target is not slagged — coat it with Marcus's Slag pistol first, then swap to a non-Slag weapon!"
                                    .to_string(),
                            )
                        }
                    } else if element == DamageElement::Slag && !is_slagged_after {
                        Some(
                            "Slag did not coat the target yet — fire again with Marcus's Slag pistol to prime Slag."
                                .to_string(),
                        )
                    } else {
                        None
                    }
                }
                _ if !is_effective_match => {
                    if dmg_ev.killed {
                        Some(format!(
                            "Wrong element ({element:?}) — only {:?} defeats this range target! Resetting target.",
                            trial.required_element()
                        ))
                    } else {
                        Some(format!(
                            "Wrong element ({element:?}) — switch to {:?} for this range trial.",
                            trial.required_element()
                        ))
                    }
                }
                _ => None,
            };

            if dmg_ev.killed {
                let has_timer_respawn = range
                    .combatant_by_id(dummy_id)
                    .is_some_and(|d| d.respawn_delay_sec.is_some());
                if self.auto_reset_on_wrong_kill || !has_timer_respawn {
                    dummy_reset_for_retry = range.respawn_combatant_now(dummy_id);
                    range.discard_pending_kills_for(dummy_id);
                    self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
                } else {
                    let rem = range
                        .combatant_by_id(dummy_id)
                        .map_or(0.0, |d| d.respawn_remaining_sec);
                    if rem > 0.0 {
                        self.dummy_state = RangeDummyTrialState::Resetting { remaining_sec: rem };
                    }
                }
            }

            if let Some(ref hint) = wrong_element_hint {
                self.last_hint = Some(hint.clone());
            } else if trial == RockPaperGenocideElement::Slag
                && self.dummy_state == RangeDummyTrialState::SlagPrimed
            {
                self.last_hint = Some(
                    "Target slagged — switch to a non-Slag weapon for 2x damage".to_string(),
                );
            } else if is_effective_match {
                self.last_hint = None;
            }
        }

        let feedback_toast = if objective_completed {
            if let Some(next_elem) = advanced_to_next_element {
                format!(
                    "Stage {}/4 complete ({:?}) — next stage: {}",
                    trial.stage_number(),
                    trial,
                    self.objective_label_for(next_elem)
                )
            } else {
                format!(
                    "Trial objective complete: {} — return to {}",
                    self.title_for(trial),
                    self.giver_name
                )
            }
        } else if let Some(ref hint) = wrong_element_hint {
            hint.clone()
        } else if trial == RockPaperGenocideElement::Slag
            && self.dummy_state == RangeDummyTrialState::SlagPrimed
        {
            "Target slagged — switch to a non-Slag weapon for 2x damage".to_string()
        } else if dmg_ev.shield_broken && trial == RockPaperGenocideElement::Shock {
            format!(
                "Shield stripped with {:?} ({}x) — finish the target!",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else if slag_amp_triggered {
            format!(
                "Slag-amplified {:?} hit ({}x) — finish off the slagged target!",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else if is_effective_match {
            format!(
                "Effective {:?} hit ({}x multiplier)",
                element,
                fmt_f(effectiveness_multiplier, 2)
            )
        } else {
            format!(
                "Ineffective {:?} hit — try {:?} for this range trial",
                element,
                trial.required_element()
            )
        };

        self.bump_revision();
        Some(ElementalRangeHitFeedback {
            trial,
            hit_element: element,
            damage_dealt: f64::from(dmg_ev.amount),
            effectiveness_multiplier,
            is_effective_match,
            dot_or_slag_applied,
            slag_amp_triggered,
            objective_completed,
            dummy_killed: dmg_ev.killed,
            dummy_state: self.dummy_state,
            feedback_toast,
            wrong_element_hint,
            advanced_to_next_element,
            dummy_reset_for_retry,
            shield_broken: dmg_ev.shield_broken,
        })
    }

    /// Processes a [`RangeKillEvent`] drained from [`SanctuaryRangeCombatState::drain_kill_events`]
    /// (for Burn/Electrocute/Corrode DoT kills or external damage kills).
    ///
    /// Strictly idempotent with [`Self::register_dummy_hit`]: returns `None` when the kill does not
    /// belong to the active trial dummy, when the active stage is not `KillTargetWithFire`, or when
    /// `register_dummy_hit` already handled and reset the dummy (`d.alive == true`).
    pub fn on_range_kill(
        &mut self,
        range: &mut SanctuaryRangeCombatState,
        kill_ev: &RangeKillEvent,
    ) -> Option<ElementalRangeHitFeedback> {
        let trial = self.active_element;
        if self.active_stage() != SanctuaryFireMissionStage::KillTargetWithFire
            || kill_ev.path != trial.dummy_id()
        {
            return None;
        }
        // If `register_dummy_hit` already reset the dummy for retry, do not double-process.
        if range.combatant_by_id(&kill_ev.path).is_some_and(|d| d.alive) {
            return None;
        }

        let element = kill_ev.killing_element;
        let slag_amp_triggered = kill_ev.was_slagged_at_death && element != DamageElement::Slag;
        let matched = match trial {
            RockPaperGenocideElement::Fire => {
                element == DamageElement::Fire || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Shock => {
                element == DamageElement::Shock || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Corrosive => {
                element == DamageElement::Corrosive || !self.strict_elemental_match
            }
            RockPaperGenocideElement::Slag => slag_amp_triggered || !self.strict_elemental_match,
        };

        let mut advanced_to_next_element = None;
        let mut wrong_element_hint = None;
        let mut dummy_reset_for_retry = false;

        if matched {
            advanced_to_next_element = self.complete_active_objective(range, trial, true);
        } else {
            let idx = trial.index();
            self.records[idx].wrong_element_hits =
                self.records[idx].wrong_element_hits.saturating_add(1);
            let hint = if trial == RockPaperGenocideElement::Slag {
                "Target must be coated with Slag and finished with a non-Slag weapon! Resetting target."
                    .to_string()
            } else {
                format!(
                    "Wrong element ({element:?}) — only {:?} kills advance this stage! Resetting target.",
                    trial.required_element()
                )
            };
            self.last_hint = Some(hint.clone());
            wrong_element_hint = Some(hint);
            if self.auto_reset_on_wrong_kill
                || range
                    .combatant_by_id(trial.dummy_id())
                    .is_none_or(|d| d.respawn_delay_sec.is_none())
            {
                dummy_reset_for_retry = range.respawn_combatant_now(trial.dummy_id());
                self.dummy_state = RangeDummyTrialState::ElementalActive(trial);
            }
        }

        let feedback_toast = if matched {
            if let Some(next_elem) = advanced_to_next_element {
                format!(
                    "Stage {}/4 complete ({:?}) — next stage: {}",
                    trial.stage_number(),
                    trial,
                    self.objective_label_for(next_elem)
                )
            } else {
                format!(
                    "Trial objective complete: {} — return to {}",
                    self.title_for(trial),
                    self.giver_name
                )
            }
        } else {
            wrong_element_hint.clone().unwrap_or_default()
        };

        let effectiveness_multiplier = if slag_amp_triggered { SLAG_DAMAGE_MULTIPLIER } else { 1.0 };
        self.bump_revision();
        Some(ElementalRangeHitFeedback {
            trial,
            hit_element: element,
            damage_dealt: 0.0,
            effectiveness_multiplier,
            is_effective_match: matched,
            dot_or_slag_applied: false,
            slag_amp_triggered,
            objective_completed: matched,
            dummy_killed: true,
            dummy_state: self.dummy_state,
            feedback_toast,
            wrong_element_hint,
            advanced_to_next_element,
            dummy_reset_for_retry,
            shield_broken: false,
        })
    }

    /// Turns in the currently active elemental trial at Marcus (strictly idempotent: awards XP and
    /// credits at most once per elemental trial, reclaims Marcus's borrowed tutorial pistol, and
    /// advances [`Self::active_element`] or marks [`Self::completion_persisted`] when all 4 trials
    /// finish).
    ///
    /// Returns `None` if Maya is out of range / not aiming at Marcus, if the active trial is not in
    /// [`SanctuaryFireMissionStage::ReadyToTurnIn`], or if it was already turned in.
    pub fn try_turn_in(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<RockPaperGenocideTurnInPayout> {
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        let elem = self.active_element;
        let idx = elem.index();
        if self.records[idx].turned_in
            || self.records[idx].stage != SanctuaryFireMissionStage::ReadyToTurnIn
        {
            return None;
        }

        let drop_pos = self.compute_reward_drop_pos(eye);
        let (reward_xp, reward_credits) = match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => {
                let xp = self.reward_xp_for(elem);
                let credits = self.reward_credits_for(elem);
                self.records[idx].stage = SanctuaryFireMissionStage::Complete;
                self.records[idx].turned_in = true;
                self.records[idx].reward_xp_awarded = xp;
                self.records[idx].reward_credits_awarded = credits;
                (xp, credits)
            }
            RockPaperGenocideProgressionMode::ChainedFourStage => {
                let mut sum_xp = 0u32;
                let mut sum_credits = 0u32;
                for stage_elem in RockPaperGenocideElement::ALL {
                    let sidx = stage_elem.index();
                    if !self.records[sidx].turned_in {
                        let xp = self.reward_xp_for(stage_elem);
                        let credits = self.reward_credits_for(stage_elem);
                        self.records[sidx].stage = SanctuaryFireMissionStage::Complete;
                        self.records[sidx].turned_in = true;
                        self.records[sidx].reward_xp_awarded = xp;
                        self.records[sidx].reward_credits_awarded = credits;
                        sum_xp = sum_xp.saturating_add(xp);
                        sum_credits = sum_credits.saturating_add(credits);
                    }
                }
                (sum_xp, sum_credits)
            }
        };

        self.total_xp_awarded = self.total_xp_awarded.saturating_add(reward_xp);
        self.total_credits_awarded = self.total_credits_awarded.saturating_add(reward_credits);
        let reclaimed_weapon_id = self.reclaim_active_borrowed_weapon();
        self.last_hint = None;

        let next_element = match self.progression_mode {
            RockPaperGenocideProgressionMode::PerTrialTurnIn => elem.next(),
            RockPaperGenocideProgressionMode::ChainedFourStage => None,
        };
        if let Some(next_elem) = next_element {
            self.active_element = next_elem;
            self.dummy_state = RangeDummyTrialState::Idle;
        } else {
            self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
        }
        let all_trials_complete = self.all_trials_complete();
        if all_trials_complete {
            self.completion_persisted = true;
        }
        let status_toast = format!(
            "Mission Complete: {} (+{} XP, +${})",
            self.title_for(elem),
            reward_xp,
            reward_credits
        );

        self.bump_revision();
        Some(RockPaperGenocideTurnInPayout {
            element: elem,
            reward_xp,
            reward_credits,
            reward_drop_pos: drop_pos,
            next_element,
            all_trials_complete,
            reclaimed_weapon_id,
            status_toast,
        })
    }

    /// Range-aware variant of [`Self::try_turn_in`] that also clears the firing-range target dummy
    /// once all four trials complete.
    pub fn try_turn_in_with_range(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
        range: &mut SanctuaryRangeCombatState,
    ) -> Option<RockPaperGenocideTurnInPayout> {
        let payout = self.try_turn_in(eye, rot)?;
        if payout.all_trials_complete {
            range.clear_elemental_trial_dummies();
        }
        Some(payout)
    }

    /// Unified Marcus interaction helper (`NotStarted -> accept`, `ReadyToTurnIn -> idempotent
    /// turn-in`, in-progress -> reminder toast, all complete -> `None`).
    pub fn try_interact_marcus(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<SanctuaryMissionInteraction> {
        if self.all_trials_complete() || !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        let elem = self.active_element;
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => {
                self.accept_active_trial();
                Some(SanctuaryMissionInteraction {
                    accepted: true,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Mission Accepted: {}", self.title_for(elem)),
                })
            }
            SanctuaryFireMissionStage::GoToRange => {
                let _ = self.request_marcus_ammo_refill();
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Objective: {FALLBACK_GO_TO_RANGE_LABEL}"),
                })
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let _ = self.request_marcus_ammo_refill();
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!(
                        "Objective: {} (Ammo Refilled)",
                        self.objective_label_for(elem)
                    ),
                })
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let payout = self.try_turn_in(eye, rot)?;
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: true,
                    reward_xp: payout.reward_xp,
                    reward_credits: payout.reward_credits,
                    reward_drop_pos: Some(payout.reward_drop_pos),
                    status_toast: payout.status_toast,
                })
            }
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Drop-in range-aware Marcus interaction helper for `play.rs`:
    /// - on accept: strips any hostile skirmishers and prepares the active non-hostile TargetDummy
    ///   at [`Self::target_dummy_location`],
    /// - on final turn-in: clears the firing-range dummy once all four trials complete.
    pub fn try_interact_marcus_with_range(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
        range: &mut SanctuaryRangeCombatState,
    ) -> Option<SanctuaryMissionInteraction> {
        let interaction = self.try_interact_marcus(eye, rot)?;
        if interaction.accepted {
            let _ = self.spawn_active_dummy_at_anchor(range, self.default_respawn_delay_sec);
        } else if interaction.completed && self.all_trials_complete() {
            range.clear_elemental_trial_dummies();
        }
        Some(interaction)
    }

    /// Exports all four elemental trial records as [`SaveMissionRecord`]s for `OWSV` v1 /
    /// [`PlayerSaveGame`] persistence (`UNVERIFIED` host stand-in).
    pub fn export_save_records(&self) -> Vec<SaveMissionRecord> {
        let all_done = self.all_trials_complete();
        RockPaperGenocideElement::ALL
            .iter()
            .map(|&elem| {
                let rec = &self.records[elem.index()];
                let (status, objective_progress) = match rec.stage {
                    SanctuaryFireMissionStage::NotStarted => {
                        (SaveMissionStatus::NotStarted, vec![0, 0, 0])
                    }
                    SanctuaryFireMissionStage::GoToRange => {
                        (SaveMissionStatus::Active, vec![0, 0, 0])
                    }
                    SanctuaryFireMissionStage::KillTargetWithFire => {
                        (SaveMissionStatus::Active, vec![1, 0, 0])
                    }
                    SanctuaryFireMissionStage::ReadyToTurnIn => {
                        (SaveMissionStatus::ReadyToTurnIn, vec![1, 1, 0])
                    }
                    SanctuaryFireMissionStage::Complete => (
                        SaveMissionStatus::Complete,
                        vec![1, 1, i32::from(rec.turned_in)],
                    ),
                };
                let mut saved = SaveMissionRecord::default();
                saved.mission_path = elem.mission_path().to_string();
                saved.status = status;
                saved.objective_progress = objective_progress;
                saved.active_tracked = self.tracked && !all_done && self.active_element == elem;
                saved
            })
            .collect()
    }

    /// Restores 4-stage progression and [`Self::completion_persisted`] from saved
    /// [`SaveMissionRecord`] entries, returning `true` if at least one Rock, Paper, Genocide record
    /// matched (`UNVERIFIED` host stand-in).
    pub fn restore_from_save_records(&mut self, records: &[SaveMissionRecord]) -> bool {
        let mut matched_any = false;
        let mut tracked_from_save: Option<bool> = None;

        for saved in records {
            let Some(elem) = RockPaperGenocideElement::from_mission_path(&saved.mission_path) else {
                continue;
            };
            matched_any = true;
            let idx = elem.index();
            let stage = match saved.status {
                SaveMissionStatus::NotStarted => SanctuaryFireMissionStage::NotStarted,
                SaveMissionStatus::Active => {
                    if saved.objective_progress.first().copied().unwrap_or(0) >= 1 {
                        SanctuaryFireMissionStage::KillTargetWithFire
                    } else {
                        SanctuaryFireMissionStage::GoToRange
                    }
                }
                SaveMissionStatus::ReadyToTurnIn => SanctuaryFireMissionStage::ReadyToTurnIn,
                SaveMissionStatus::Complete => SanctuaryFireMissionStage::Complete,
            };
            self.records[idx].stage = stage;
            self.records[idx].turned_in = stage == SanctuaryFireMissionStage::Complete
                && saved.objective_progress.get(2).copied().unwrap_or(1) >= 1;
            if saved.active_tracked {
                tracked_from_save = Some(true);
            }
        }

        if !matched_any {
            return false;
        }

        if let Some(t) = tracked_from_save {
            self.tracked = t;
        }

        let next_active = RockPaperGenocideElement::ALL
            .iter()
            .copied()
            .find(|&e| !self.records[e.index()].turned_in && self.records[e.index()].stage != SanctuaryFireMissionStage::Complete)
            .or_else(|| {
                RockPaperGenocideElement::ALL
                    .iter()
                    .copied()
                    .find(|&e| !self.records[e.index()].turned_in)
            })
            .unwrap_or(RockPaperGenocideElement::Slag);

        self.active_element = next_active;
        self.completion_persisted = self.all_trials_complete();
        self.pending_weapon_actions.clear();
        self.pending_ammo_refills.clear();
        self.last_hint = None;

        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.borrowed_weapon = None;
            }
            SanctuaryFireMissionStage::GoToRange => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                self.dummy_state = RangeDummyTrialState::ElementalActive(next_active);
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                self.borrowed_weapon = Some(next_active);
            }
            SanctuaryFireMissionStage::Complete => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                self.borrowed_weapon = None;
            }
        }

        self.bump_revision();
        true
    }

    /// Forces a deterministic stage transition for `--play-script` automation and tests (`UNVERIFIED`).
    pub fn force_stage(
        &mut self,
        element: RockPaperGenocideElement,
        stage: SanctuaryFireMissionStage,
    ) {
        self.active_element = element;
        let idx = element.index();
        self.records[idx].stage = stage;
        self.records[idx].turned_in = stage == SanctuaryFireMissionStage::Complete;
        if stage != SanctuaryFireMissionStage::Complete {
            self.completion_persisted = false;
        } else if self.all_trials_complete() {
            self.completion_persisted = true;
        }
        match stage {
            SanctuaryFireMissionStage::NotStarted => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.pending_ammo_refills.clear();
                let _ = self.reclaim_active_borrowed_weapon();
            }
            SanctuaryFireMissionStage::GoToRange => {
                self.dummy_state = RangeDummyTrialState::Idle;
                self.grant_borrowed_weapon_for(element);
            }
            SanctuaryFireMissionStage::KillTargetWithFire => {
                self.dummy_state = RangeDummyTrialState::ElementalActive(element);
                self.grant_borrowed_weapon_for(element);
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                if self.borrowed_weapon.is_none() {
                    self.grant_borrowed_weapon_for(element);
                }
            }
            SanctuaryFireMissionStage::Complete => {
                self.dummy_state = RangeDummyTrialState::ObjectiveComplete;
                self.pending_ammo_refills.clear();
                let _ = self.reclaim_active_borrowed_weapon();
            }
        }
        self.last_hint = None;
        self.bump_revision();
    }

    /// Produces a read-only [`MissionLogTabView`] snapshot for `Bl2MissionsDriver` /
    /// `StatusMenuTab::MissionLog` showing the 4-stage `1/4`..`4/4` checklist, rewards, and
    /// completion state (`UNVERIFIED`).
    pub fn to_mission_log_view(&self) -> MissionLogTabView {
        let any_started = self
            .records
            .iter()
            .any(|r| r.stage != SanctuaryFireMissionStage::NotStarted);
        if !any_started {
            return MissionLogTabView {
                active_mission_title: String::new(),
                active_mission_summary: String::new(),
                active_mission_level: 0,
                active_mission_reward_xp: 0,
                active_mission_reward_credits: 0,
                objectives: Vec::new(),
                tracked_missions: Vec::new(),
                player_level: self.player_level,
                xp_percent: self.player_xp_percent,
            };
        }

        let elem = self.active_element;
        let all_complete = self.all_trials_complete();
        let active_stage = self.active_stage();
        let mut objectives: Vec<MissionObjectiveView> = self
            .stage_checklist()
            .into_iter()
            .map(|entry| MissionObjectiveView {
                label: entry.label,
                completed: entry.completed,
                optional: false,
                progress: Some((u32::from(entry.completed), 1)),
            })
            .collect();

        if active_stage == SanctuaryFireMissionStage::ReadyToTurnIn || all_complete {
            objectives.push(MissionObjectiveView {
                label: format!("Turn In to {}", self.giver_name),
                completed: all_complete,
                optional: false,
                progress: Some((u32::from(all_complete), 1)),
            });
        }

        let title = if all_complete {
            self.title_for(RockPaperGenocideElement::Slag).to_string()
        } else {
            self.active_objective_title()
        };
        let summary = if active_stage == SanctuaryFireMissionStage::ReadyToTurnIn {
            self.definitions[elem.index()]
                .as_ref()
                .and_then(|d| d.turn_in_description.as_deref())
                .filter(|s| !s.is_empty())
                .unwrap_or(FALLBACK_TURN_IN_DESCRIPTION)
                .to_string()
        } else if let Some(def) = self.definitions[elem.index()].as_ref() {
            if !def.summary.is_empty() {
                def.summary.clone()
            } else if !def.description.is_empty() {
                def.description.clone()
            } else {
                FALLBACK_MISSION_SUMMARY.to_string()
            }
        } else {
            FALLBACK_MISSION_SUMMARY.to_string()
        };
        let level = self.definitions[elem.index()]
            .as_ref()
            .map(|d| d.level.max(1))
            .unwrap_or_else(|| self.player_level.max(1));
        let (reward_xp, reward_credits) = if all_complete {
            self.claimed_rewards()
        } else {
            self.pending_turn_in_rewards()
        };

        MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: summary,
            active_mission_level: level,
            active_mission_reward_xp: reward_xp,
            active_mission_reward_credits: reward_credits,
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level,
                completed: all_complete,
                tracked: self.tracked && !all_complete,
            }],
            player_level: self.player_level,
            xp_percent: self.player_xp_percent,
        }
    }

    /// Produces a HUD mission tracker snapshot for the active elemental trial with `[1/4]`..`[4/4]`
    /// stage indicator, active checklist, Slag swap prompt, and wrong-element hint (`UNVERIFIED`).
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        if !self.tracked || self.all_trials_complete() {
            return None;
        }
        let elem = self.active_element;
        let title = self.active_objective_title();
        match self.active_stage() {
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::Complete => None,
            SanctuaryFireMissionStage::GoToRange => Some(MissionTrackerState::new(
                title,
                vec![MissionTrackerLine::new(
                    FALLBACK_GO_TO_RANGE_LABEL,
                    false,
                    false,
                )],
            )),
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let mut lines = match self.progression_mode {
                    RockPaperGenocideProgressionMode::PerTrialTurnIn => vec![
                        MissionTrackerLine::new(FALLBACK_GO_TO_RANGE_LABEL, true, false),
                        MissionTrackerLine::new(self.objective_label_for(elem), false, false),
                    ],
                    RockPaperGenocideProgressionMode::ChainedFourStage => self
                        .stage_checklist()
                        .into_iter()
                        .take(elem.stage_number() as usize)
                        .map(|entry| MissionTrackerLine::new(entry.label, entry.completed, false))
                        .collect(),
                };
                if elem == RockPaperGenocideElement::Slag
                    && self.dummy_state == RangeDummyTrialState::SlagPrimed
                {
                    lines.push(MissionTrackerLine::new(
                        "Target Slagged — strike with non-Slag weapon",
                        false,
                        true,
                    ));
                } else if let Some(hint) = self.last_hint.as_deref() {
                    lines.push(MissionTrackerLine::new(hint, false, true));
                }
                Some(MissionTrackerState::new(title, lines))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let lines = match self.progression_mode {
                    RockPaperGenocideProgressionMode::PerTrialTurnIn => vec![
                        MissionTrackerLine::new(FALLBACK_GO_TO_RANGE_LABEL, true, false),
                        MissionTrackerLine::new(self.objective_label_for(elem), true, false),
                    ],
                    RockPaperGenocideProgressionMode::ChainedFourStage => self
                        .stage_checklist()
                        .into_iter()
                        .map(|entry| MissionTrackerLine::new(entry.label, entry.completed, false))
                        .collect(),
                };
                let mut state = MissionTrackerState::new(title, lines);
                state.turn_in = true;
                Some(state)
            }
        }
    }

    /// Produces dynamic tactical-map landmarks for the active elemental trial, mirroring
    /// [`Self::active_waypoint`] (`UNVERIFIED`).
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        let Some(wp) = self.active_waypoint() else {
            return Vec::new();
        };
        let label = match wp.target {
            RockPaperGenocideWaypointTarget::MarcusAccept
            | RockPaperGenocideWaypointTarget::MarcusTurnIn => self.giver_name.clone(),
            RockPaperGenocideWaypointTarget::TargetDummy(_) => wp.label,
        };
        vec![MapLandmarkView {
            label,
            kind: wp.landmark_kind.to_string(),
            position: v3_to_f32(wp.world_pos),
        }]
    }
}

