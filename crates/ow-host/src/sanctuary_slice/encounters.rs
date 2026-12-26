use super::*;

// ------------------------------------------------------------------------------------------------ Part 3: Outdoor Map Encounter Packs

/// Data-driven definition for one enemy archetype inside a [`MapEncounterPack`] (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapEncounterEnemySpec {
    pub id_suffix: &'static str,
    pub display_name: &'static str,
    pub armor_kind: EnemyArmorKind,
    pub ai_behavior: EnemyAiBehavior,
    pub forward_dist_uu: f32,
    pub lateral_offset_uu: f32,
    pub z_offset_uu: f32,
    pub base_hp_lv1: f64,
    pub base_shield_lv1: f64,
    pub level_offset: i8,
    pub attack_damage_lv1: f32,
    pub attack_interval_sec: f32,
    pub attack_range_uu: f64,
    pub move_speed_uu_per_sec: f64,
    pub tether_radius_uu: f64,
}

/// Data-driven outdoor/hub map encounter pack resolved by [`MapEncounterPack::for_map`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MapEncounterPack {
    pub map_key: &'static str,
    pub display_zone: &'static str,
    pub level_range: Option<(u8, u8)>,
    pub is_sanctuary_range: bool,
    pub enemies: &'static [MapEncounterEnemySpec],
}

const ICE_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BullymongSlinger_1",
        display_name: "Bullymong Slinger",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 700.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 9.0,
        attack_interval_sec: 1.7,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 120.0,
        tether_radius_uu: 220.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BullymongBrute_1",
        display_name: "Bullymong Brute",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 860.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 145.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 14.0,
        attack_interval_sec: 1.4,
        attack_range_uu: 1400.0,
        move_speed_uu_per_sec: 145.0,
        tether_radius_uu: 320.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditMarauder_1",
        display_name: "Bandit Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 1080.0,
        lateral_offset_uu: -160.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: 0,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BadassMarauder_1",
        display_name: "Badass Marauder",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 1260.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 150.0,
        base_shield_lv1: 90.0,
        level_offset: 1,
        attack_damage_lv1: 16.0,
        attack_interval_sec: 1.3,
        attack_range_uu: 1600.0,
        move_speed_uu_per_sec: 105.0,
        tether_radius_uu: 240.0,
    },
];

const GLACIAL_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BullymongMonglet_1",
        display_name: "Bullymong Monglet",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 680.0,
        lateral_offset_uu: -130.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 50.0,
        base_shield_lv1: 0.0,
        level_offset: -1,
        attack_damage_lv1: 7.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1200.0,
        move_speed_uu_per_sec: 140.0,
        tether_radius_uu: 260.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BullymongMonglet_2",
        display_name: "Bullymong Monglet",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 820.0,
        lateral_offset_uu: 140.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 55.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 7.5,
        attack_interval_sec: 1.6,
        attack_range_uu: 1300.0,
        move_speed_uu_per_sec: 125.0,
        tether_radius_uu: 220.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "AdultBullymong_1",
        display_name: "Adult Bullymong",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 1020.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 110.0,
        base_shield_lv1: 0.0,
        level_offset: 1,
        attack_damage_lv1: 11.0,
        attack_interval_sec: 1.45,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 135.0,
        tether_radius_uu: 280.0,
    },
];

const SOUTHERN_SHELF_P_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "BanditMarauder_1",
        display_name: "Bandit Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 740.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: -1,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditPsycho_1",
        display_name: "Bandit Psycho",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 860.0,
        lateral_offset_uu: 150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 12.0,
        attack_interval_sec: 1.35,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 155.0,
        tether_radius_uu: 320.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "BanditBruiser_1",
        display_name: "Bandit Bruiser",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 1100.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 130.0,
        base_shield_lv1: 0.0,
        level_offset: 1,
        attack_damage_lv1: 14.0,
        attack_interval_sec: 1.65,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 95.0,
        tether_radius_uu: 200.0,
    },
];

const GENERIC_PANDORA_ENEMIES: &[MapEncounterEnemySpec] = &[
    MapEncounterEnemySpec {
        id_suffix: "Marauder_1",
        display_name: "Marauder",
        armor_kind: EnemyArmorKind::Shielded,
        ai_behavior: EnemyAiBehavior::Patrol,
        forward_dist_uu: 760.0,
        lateral_offset_uu: -150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 85.0,
        base_shield_lv1: 45.0,
        level_offset: 0,
        attack_damage_lv1: 10.0,
        attack_interval_sec: 1.5,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 110.0,
        tether_radius_uu: 240.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "Psycho_1",
        display_name: "Psycho",
        armor_kind: EnemyArmorKind::Flesh,
        ai_behavior: EnemyAiBehavior::RusherChase,
        forward_dist_uu: 900.0,
        lateral_offset_uu: 150.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 75.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 12.0,
        attack_interval_sec: 1.35,
        attack_range_uu: 1350.0,
        move_speed_uu_per_sec: 150.0,
        tether_radius_uu: 300.0,
    },
    MapEncounterEnemySpec {
        id_suffix: "ArmoredNomad_1",
        display_name: "Armored Nomad",
        armor_kind: EnemyArmorKind::Armored,
        ai_behavior: EnemyAiBehavior::SkirmisherStrafe,
        forward_dist_uu: 1140.0,
        lateral_offset_uu: 0.0,
        z_offset_uu: 0.0,
        base_hp_lv1: 125.0,
        base_shield_lv1: 0.0,
        level_offset: 0,
        attack_damage_lv1: 13.0,
        attack_interval_sec: 1.6,
        attack_range_uu: 1500.0,
        move_speed_uu_per_sec: 100.0,
        tether_radius_uu: 210.0,
    },
];

pub(super) fn normalize_map_name(map_name: &str) -> String {
    let trimmed = map_name.trim();
    let tail = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    let lower = tail.to_ascii_lowercase();
    lower.strip_suffix(".upk").unwrap_or(&lower).to_string()
}

impl MapEncounterPack {
    /// Resolves the encounter pack for `map_name` using case-insensitive map matching
    /// (`Ice_P`, `Glacial_P`, `SouthernShelf_P`, `Sanctuary_P`, or generic Pandora Skirmisher
    /// fallback for any other map; `UNVERIFIED` host stand-in).
    pub fn for_map(map_name: &str) -> Self {
        match normalize_map_name(map_name).as_str() {
            "ice_p" => Self {
                map_key: "Ice_P",
                display_zone: "Three Horns Divide",
                level_range: None,
                is_sanctuary_range: false,
                enemies: ICE_P_ENEMIES,
            },
            "glacial_p" => Self {
                map_key: "Glacial_P",
                display_zone: "Windshear Waste",
                level_range: Some((1, 2)),
                is_sanctuary_range: false,
                enemies: GLACIAL_P_ENEMIES,
            },
            "southernshelf_p" => Self {
                map_key: "SouthernShelf_P",
                display_zone: "Southern Shelf",
                level_range: Some((3, 5)),
                is_sanctuary_range: false,
                enemies: SOUTHERN_SHELF_P_ENEMIES,
            },
            "sanctuary_p" => Self {
                map_key: "Sanctuary_P",
                display_zone: "Sanctuary",
                level_range: None,
                is_sanctuary_range: true,
                enemies: &[],
            },
            _ => Self {
                map_key: "PandoraSkirmisher",
                display_zone: "Pandora Frontier",
                level_range: None,
                is_sanctuary_range: false,
                enemies: GENERIC_PANDORA_ENEMIES,
            },
        }
    }
}

// ------------------------------------------------------------------------------------------------ Part 4: 6-Vault-Hunter Action Skill Runtime

/// Action skill kind for all 6 playable Vault Hunters (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ActiveActionSkillKind {
    #[default]
    Phaselock,
    SabreTurret,
    Gunzerking,
    Decepti0n,
    Deathtrap,
    BuzzAxeRampage,
}

impl ActiveActionSkillKind {
    /// Default `(active_duration_s, cooldown_duration_s)` baseline for this Vault Hunter action
    /// skill (`UNVERIFIED` host stand-in).
    pub const fn base_timings(self) -> (f32, f32) {
        match self {
            Self::Phaselock => (PHASELOCK_DURATION_SEC, PHASELOCK_COOLDOWN_SEC),
            Self::SabreTurret => (SABRE_TURRET_DURATION_SEC, SABRE_TURRET_COOLDOWN_SEC),
            Self::Gunzerking => (GUNZERKING_DURATION_SEC, GUNZERKING_COOLDOWN_SEC),
            Self::Decepti0n => (DECEPTION_DURATION_SEC, DECEPTION_COOLDOWN_SEC),
            Self::Deathtrap => (DEATHTRAP_DURATION_SEC, DEATHTRAP_COOLDOWN_SEC),
            Self::BuzzAxeRampage => (
                BUZZ_AXE_RAMPAGE_DURATION_SEC,
                BUZZ_AXE_RAMPAGE_COOLDOWN_SEC,
            ),
        }
    }

    /// Display name for HUD status toasts (`UNVERIFIED` host stand-in).
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Phaselock => "Phaselock",
            Self::SabreTurret => "Sabre Turret",
            Self::Gunzerking => "Gunzerking",
            Self::Decepti0n => "Decepti0n",
            Self::Deathtrap => "Deathtrap",
            Self::BuzzAxeRampage => "Buzz Axe Rampage",
        }
    }
}

/// Event returned when [`ActionSkillRuntime::activate`] starts an action skill (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSkillActivateEvent {
    pub kind: ActiveActionSkillKind,
    pub duration_s: f32,
    pub cooldown_s: f32,
    pub deployable_pos: Option<[f32; 3]>,
    /// Fractional instant heal granted on activation (e.g. `0.50` for Gunzerking).
    pub instant_heal_fraction: f32,
    pub stealth_entered: bool,
    pub status_toast: String,
}

/// Per-step report produced by [`ActionSkillRuntime::step`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActionSkillStepReport {
    /// Autonomous shots/strikes fired this step by `SabreTurret` or `Deathtrap`.
    pub shots_fired: u32,
    /// Total post-multiplier damage dealt by autonomous deployable attacks this step.
    pub damage_dealt: f32,
    /// Number of combatants killed by autonomous deployable attacks this step.
    pub kills: u32,
    /// Fractional max-health regeneration ticked this step (e.g. Gunzerking `3.5%/s * dt`).
    pub health_regen_fraction: f32,
    /// Ammo units regenerated this step (e.g. Gunzerking `1.5/s * dt`).
    pub ammo_regen_delta: f32,
    /// VFX tracer endpoints `[origin, target]` emitted by `SabreTurret` or `Deathtrap` this step.
    pub tracers: Vec<[[f32; 3]; 2]>,
    /// True on the step the active duration expired and transitioned to cooldown.
    pub skill_ended: bool,
    /// True on the step the cooldown finished and the skill became ready again.
    pub cooldown_ready: bool,
}

/// Self-contained, deterministic 6-Vault-Hunter action skill runtime (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct ActionSkillRuntime {
    pub kind: ActiveActionSkillKind,
    pub active_remaining_s: f32,
    pub active_duration_s: f32,
    pub cooldown_remaining_s: f32,
    pub cooldown_duration_s: f32,
    pub deployable_pos: Option<[f32; 3]>,
    pub fire_accum_s: f32,
    pub shots_fired: u32,
    pub kills_during_skill: u32,
    /// Optional positive override for deployable per-hit damage (`0.0` uses per-skill default).
    deployable_damage_override: f64,
}

impl Default for ActionSkillRuntime {
    fn default() -> Self {
        Self::new(ActiveActionSkillKind::Phaselock)
    }
}

impl ActionSkillRuntime {
    /// Creates a ready-to-activate runtime for `kind`.
    pub fn new(kind: ActiveActionSkillKind) -> Self {
        let (duration, cooldown) = kind.base_timings();
        Self {
            kind,
            active_remaining_s: 0.0,
            active_duration_s: duration,
            cooldown_remaining_s: 0.0,
            cooldown_duration_s: cooldown,
            deployable_pos: None,
            fire_accum_s: 0.0,
            shots_fired: 0,
            kills_during_skill: 0,
            deployable_damage_override: 0.0,
        }
    }

    /// Optional builder overriding autonomous deployable (`SabreTurret` / `Deathtrap`) base damage
    /// for level-scaled Wave 2 integration (`UNVERIFIED`).
    pub fn with_deployable_damage(mut self, damage: f64) -> Self {
        self.deployable_damage_override = sanitize_non_negative_f64(damage, 0.0);
        self
    }

    /// Resets active/cooldown timers and clears any deployable without changing `kind`.
    pub fn reset(&mut self) {
        self.active_remaining_s = 0.0;
        self.cooldown_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.shots_fired = 0;
        self.kills_during_skill = 0;
    }

    /// True while the action skill is currently active.
    pub fn is_active(&self) -> bool {
        self.active_remaining_s.is_finite() && self.active_remaining_s > 0.0
    }

    /// True while the action skill is recharging on cooldown (not active).
    pub fn is_on_cooldown(&self) -> bool {
        !self.is_active()
            && self.cooldown_remaining_s.is_finite()
            && self.cooldown_remaining_s > 0.0
    }

    /// True when the action skill is neither active nor on cooldown.
    pub fn is_ready(&self) -> bool {
        !self.is_active() && !self.is_on_cooldown()
    }

    /// Remaining active fraction in `0.0..=1.0` while active, or `None` when inactive
    /// (for unified HUD active-bar reporting).
    pub fn active_fraction(&self) -> Option<f32> {
        if !self.is_active()
            || !self.active_duration_s.is_finite()
            || self.active_duration_s <= 0.0
        {
            return None;
        }
        Some((self.active_remaining_s / self.active_duration_s).clamp(0.0, 1.0))
    }

    /// Remaining cooldown fraction in `0.0..=1.0` (`1.0` immediately on cooldown start, `0.0`
    /// when ready or active).
    pub fn cooldown_fraction(&self) -> f32 {
        if !self.is_on_cooldown()
            || !self.cooldown_duration_s.is_finite()
            || self.cooldown_duration_s <= 0.0
        {
            return 0.0;
        }
        (self.cooldown_remaining_s / self.cooldown_duration_s).clamp(0.0, 1.0)
    }

    /// Elapsed active fraction in `0.0..=1.0` (`0.0` at activation -> `1.0` at expiry).
    pub fn active_elapsed_fraction(&self) -> f32 {
        match self.active_fraction() {
            Some(rem) => (1.0 - rem).clamp(0.0, 1.0),
            None => 0.0,
        }
    }

    /// True while Zer0's `Decepti0n` stealth cloak is active.
    pub fn stealth_active(&self) -> bool {
        self.kind == ActiveActionSkillKind::Decepti0n && self.is_active()
    }

    /// True while Salvador's `Gunzerking` dual-wield buff is active.
    pub fn is_dual_wielding(&self) -> bool {
        self.kind == ActiveActionSkillKind::Gunzerking && self.is_active()
    }

    /// Current fire-rate multiplier (`1.45` while Gunzerking, `1.0` otherwise; `UNVERIFIED`).
    pub fn fire_rate_multiplier(&self) -> f32 {
        if self.is_dual_wielding() {
            GUNZERKING_FIRE_RATE_MULT
        } else {
            1.0
        }
    }

    /// Current ramped `(gun_mult, melee_mult)` for `Decepti0n` (`1.0..=3.0x` gun / `1.0..=6.5x`
    /// melee over the active duration), or `(1.0, 1.0)` when `Decepti0n` stealth is inactive.
    pub fn deception_damage_multipliers(&self) -> (f32, f32) {
        if !self.stealth_active() {
            return (1.0, 1.0);
        }
        let t = self.active_elapsed_fraction();
        let gun = 1.0 + (DECEPTION_MAX_GUN_DAMAGE_MULT - 1.0) * t;
        let melee = 1.0 + (DECEPTION_MAX_MELEE_DAMAGE_MULT - 1.0) * t;
        (gun, melee)
    }

    /// Current gun damage multiplier (`1.25` while Gunzerking, ramped `1.0..=3.0` while in
    /// Decepti0n stealth, `1.0` otherwise; `UNVERIFIED`).
    pub fn gun_damage_multiplier(&self) -> f32 {
        if self.is_dual_wielding() {
            GUNZERKING_DAMAGE_MULT
        } else if self.stealth_active() {
            self.deception_damage_multipliers().0
        } else {
            1.0
        }
    }

    /// Current melee damage multiplier (`3.5` (`+250%`) while Buzz Axe Rampage is active, ramped
    /// `1.0..=6.5` while in Decepti0n stealth, `1.0` otherwise; `UNVERIFIED`).
    pub fn melee_damage_multiplier(&self) -> f32 {
        if self.is_active() && self.kind == ActiveActionSkillKind::BuzzAxeRampage {
            BUZZ_AXE_RAMPAGE_MELEE_MULT
        } else if self.stealth_active() {
            self.deception_damage_multipliers().1
        } else {
            1.0
        }
    }

    /// Current movement speed multiplier (`1.33` (`+33%`) while Buzz Axe Rampage is active, `1.0`
    /// otherwise; `UNVERIFIED`).
    pub fn move_speed_multiplier(&self) -> f32 {
        if self.is_active() && self.kind == ActiveActionSkillKind::BuzzAxeRampage {
            BUZZ_AXE_RAMPAGE_MOVE_SPEED_MULT
        } else {
            1.0
        }
    }

    /// Activates the requested Vault Hunter action skill (`UNVERIFIED` host stand-in).
    pub fn activate(
        &mut self,
        kind: ActiveActionSkillKind,
        player_pos: [f32; 3],
        player_yaw_rad: f32,
        cooldown_mult: f32,
        duration_bonus_s: f32,
    ) -> Result<ActionSkillActivateEvent, &'static str> {
        if !all_finite_v3_f32(player_pos) || !player_yaw_rad.is_finite() {
            return Err("non-finite player transform");
        }
        if self.is_active() {
            return Err("action skill already active");
        }
        if self.is_on_cooldown() {
            return Err("action skill on cooldown");
        }

        let clean_cd_mult = if cooldown_mult.is_finite() && cooldown_mult > 0.0 {
            cooldown_mult.clamp(0.1, 4.0)
        } else {
            1.0
        };
        let clean_dur_bonus = if duration_bonus_s.is_finite() {
            duration_bonus_s.clamp(-10.0, 60.0)
        } else {
            0.0
        };

        let (base_dur, base_cd) = kind.base_timings();
        let duration_s = (base_dur + clean_dur_bonus).clamp(0.5, 180.0);
        let cooldown_s = (base_cd * clean_cd_mult).clamp(0.5, 300.0);

        let fwd_x = cos_f64(f64::from(player_yaw_rad));
        let fwd_y = sin_f64(f64::from(player_yaw_rad));
        if !fwd_x.is_finite() || !fwd_y.is_finite() {
            return Err("non-finite player facing");
        }

        let deployable_pos = match kind {
            ActiveActionSkillKind::SabreTurret => Some([
                (f64::from(player_pos[0]) + fwd_x * f64::from(SABRE_TURRET_DEPLOY_DISTANCE_UU))
                    as f32,
                (f64::from(player_pos[1]) + fwd_y * f64::from(SABRE_TURRET_DEPLOY_DISTANCE_UU))
                    as f32,
                player_pos[2],
            ]),
            ActiveActionSkillKind::Deathtrap => Some([
                (f64::from(player_pos[0]) + fwd_x * f64::from(DEATHTRAP_DEPLOY_DISTANCE_UU))
                    as f32,
                (f64::from(player_pos[1]) + fwd_y * f64::from(DEATHTRAP_DEPLOY_DISTANCE_UU))
                    as f32,
                player_pos[2],
            ]),
            ActiveActionSkillKind::Decepti0n => Some(player_pos),
            ActiveActionSkillKind::Phaselock
            | ActiveActionSkillKind::Gunzerking
            | ActiveActionSkillKind::BuzzAxeRampage => None,
        };
        if let Some(pos) = deployable_pos
            && !all_finite_v3_f32(pos)
        {
            return Err("non-finite deployable position");
        }

        let instant_heal_fraction = match kind {
            ActiveActionSkillKind::Gunzerking => GUNZERKING_INSTANT_HEAL_FRACTION,
            _ => 0.0,
        };

        self.kind = kind;
        self.active_duration_s = duration_s;
        self.active_remaining_s = duration_s;
        self.cooldown_duration_s = cooldown_s;
        self.cooldown_remaining_s = 0.0;
        self.deployable_pos = deployable_pos;
        self.fire_accum_s = 0.0;
        self.shots_fired = 0;
        self.kills_during_skill = 0;

        Ok(ActionSkillActivateEvent {
            kind,
            duration_s,
            cooldown_s,
            deployable_pos,
            instant_heal_fraction,
            stealth_entered: kind == ActiveActionSkillKind::Decepti0n,
            status_toast: format!("{} Activated", kind.display_name()),
        })
    }

    /// Reclaims an active `SabreTurret` early, refunding proportional cooldown
    /// (`remaining / duration * 0.70`) and immediately starting the reduced cooldown (`UNVERIFIED`).
    ///
    /// Returns `Some(refunded_cooldown_seconds)` on success, or `None` if no active `SabreTurret`
    /// is deployed.
    pub fn reclaim_deployable(&mut self) -> Option<f32> {
        if self.kind != ActiveActionSkillKind::SabreTurret || !self.is_active() {
            return None;
        }
        let cd_dur = sanitize_non_negative_f32(self.cooldown_duration_s, SABRE_TURRET_COOLDOWN_SEC);
        let rem_frac = self.active_fraction().unwrap_or(0.0);
        let refund_frac = (rem_frac * SABRE_TURRET_RECLAIM_REFUND_MAX).clamp(0.0, 1.0);
        let refunded_s = (cd_dur * refund_frac).max(0.0);
        let next_cd = (cd_dur - refunded_s).max(0.0);

        self.cooldown_duration_s = cd_dur;
        self.active_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.cooldown_remaining_s = next_cd;
        Some(refunded_s)
    }

    /// Breaks Zer0's `Decepti0n` stealth cloak immediately on attack, returning the ramped
    /// `(gun_mult, melee_mult)` applicable to the breaking attack and starting cooldown (`UNVERIFIED`).
    ///
    /// Returns `(1.0, 1.0)` without mutating state if `Decepti0n` stealth is not active.
    pub fn break_deception_on_attack(&mut self) -> (f32, f32) {
        if !self.stealth_active() {
            return (1.0, 1.0);
        }
        let cd_dur = sanitize_non_negative_f32(self.cooldown_duration_s, DECEPTION_COOLDOWN_SEC);
        let mults = self.deception_damage_multipliers();
        self.cooldown_duration_s = cd_dur;
        self.active_remaining_s = 0.0;
        self.deployable_pos = None;
        self.fire_accum_s = 0.0;
        self.cooldown_remaining_s = cd_dur;
        mults
    }

    /// Applies damage-driven cooldown reduction for Krieg's `BuzzAxeRampage` while recharging
    /// (`UNVERIFIED` host stand-in). Returns the cooldown seconds removed (`0.0` otherwise).
    pub fn on_player_damaged(&mut self, dmg: f32) -> f32 {
        if self.kind != ActiveActionSkillKind::BuzzAxeRampage
            || !self.is_on_cooldown()
            || !dmg.is_finite()
            || dmg <= 0.0
        {
            return 0.0;
        }
        let raw_reduction = (dmg * BUZZ_AXE_DAMAGE_COOLDOWN_SEC_PER_HP)
            .clamp(0.0, BUZZ_AXE_MAX_COOLDOWN_REDUCTION_PER_HIT_SEC);
        let applied = raw_reduction.min(self.cooldown_remaining_s);
        self.cooldown_remaining_s = (self.cooldown_remaining_s - applied).max(0.0);
        applied
    }

    /// Records a player kill while an action skill is active (`UNVERIFIED` host stand-in).
    ///
    /// Returns `true` when Krieg's `BuzzAxeRampage` is active (triggering a full health restore
    /// on kill), and `false` otherwise.
    pub fn on_kill_during_skill(&mut self) -> bool {
        if !self.is_active() {
            return false;
        }
        self.kills_during_skill = self.kills_during_skill.saturating_add(1);
        self.kind == ActiveActionSkillKind::BuzzAxeRampage
    }

    fn effective_deployable_damage(&self) -> f64 {
        if self.deployable_damage_override.is_finite() && self.deployable_damage_override > 0.0 {
            return self.deployable_damage_override;
        }
        match self.kind {
            ActiveActionSkillKind::SabreTurret => SABRE_TURRET_BURST_DAMAGE,
            ActiveActionSkillKind::Deathtrap => DEATHTRAP_SHOCK_DAMAGE,
            _ => 0.0,
        }
    }

    fn find_nearest_live_target(
        range: &SanctuaryRangeState,
        origin: [f64; 3],
        max_range_uu: f64,
    ) -> Option<(String, [f64; 3], f64)> {
        if !all_finite_v3(origin) || !max_range_uu.is_finite() || max_range_uu <= 0.0 {
            return None;
        }
        let mut best: Option<(String, [f64; 3], f64)> = None;
        for c in range.combatants() {
            if !c.alive || c.is_friendly_npc() || !all_finite_v3(c.location) {
                continue;
            }
            let Some(dist) = distance_v3(origin, c.location) else {
                continue;
            };
            if dist > max_range_uu {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, best_d)| dist < *best_d) {
                best = Some((c.id.clone(), c.location, dist));
            }
        }
        best
    }

    /// Advances active timers, autonomous deployable targeting/firing/movement (`SabreTurret` and
    /// `Deathtrap`), `Gunzerking` health/ammo regen ticks, and cooldown recovery by `dt` seconds
    /// (`UNVERIFIED` host stand-in).
    pub fn step(
        &mut self,
        dt: f32,
        player_pos: [f32; 3],
        range: &mut SanctuaryRangeState,
    ) -> ActionSkillStepReport {
        let mut report = ActionSkillStepReport::default();
        if !dt.is_finite() || dt <= 0.0 || !all_finite_v3_f32(player_pos) {
            return report;
        }
        let clean_dt = dt.min(MAX_ACTION_SKILL_STEP_DT_SEC);

        if self.is_active() {
            let active_dt = clean_dt.min(self.active_remaining_s);
            match self.kind {
                ActiveActionSkillKind::Gunzerking => {
                    report.health_regen_fraction =
                        GUNZERKING_HEALTH_REGEN_FRAC_PER_SEC * active_dt;
                    report.ammo_regen_delta = GUNZERKING_AMMO_REGEN_PER_SEC * active_dt;
                }
                ActiveActionSkillKind::SabreTurret => {
                    if let Some(turret_pos_f32) = self.deployable_pos
                        && all_finite_v3_f32(turret_pos_f32)
                    {
                        let turret_origin = [
                            f64::from(turret_pos_f32[0]),
                            f64::from(turret_pos_f32[1]),
                            f64::from(turret_pos_f32[2]),
                        ];
                        self.fire_accum_s = if self.fire_accum_s.is_finite() {
                            self.fire_accum_s + active_dt
                        } else {
                            active_dt
                        };
                        let mut bursts = 0u32;
                        while self.fire_accum_s >= SABRE_TURRET_FIRE_INTERVAL_SEC && bursts < 16 {
                            let Some((target_id, target_loc, _)) = Self::find_nearest_live_target(
                                range,
                                turret_origin,
                                SABRE_TURRET_RANGE_UU,
                            ) else {
                                self.fire_accum_s = SABRE_TURRET_FIRE_INTERVAL_SEC;
                                break;
                            };
                            self.fire_accum_s -= SABRE_TURRET_FIRE_INTERVAL_SEC;
                            bursts += 1;
                            let dmg = self.effective_deployable_damage();
                            if let Some(ev) = range.apply_elemental_damage(
                                &target_id,
                                dmg,
                                DamageElement::Kinetic,
                                false,
                                0.0,
                                0.0,
                                Some(target_loc),
                            ) {
                                self.shots_fired = self.shots_fired.saturating_add(1);
                                report.shots_fired = report.shots_fired.saturating_add(1);
                                if ev.amount.is_finite() && ev.amount > 0.0 {
                                    report.damage_dealt += ev.amount;
                                }
                                if ev.killed {
                                    self.kills_during_skill =
                                        self.kills_during_skill.saturating_add(1);
                                    report.kills = report.kills.saturating_add(1);
                                }
                                let tgt_f32 = v3_to_f32(target_loc);
                                if all_finite_v3_f32(tgt_f32) {
                                    report.tracers.push([turret_pos_f32, tgt_f32]);
                                }
                            }
                        }
                    }
                }
                ActiveActionSkillKind::Deathtrap => {
                    let player_f64 = [
                        f64::from(player_pos[0]),
                        f64::from(player_pos[1]),
                        f64::from(player_pos[2]),
                    ];
                    let current_pos = self
                        .deployable_pos
                        .filter(|p| all_finite_v3_f32(*p))
                        .map(|p| [f64::from(p[0]), f64::from(p[1]), f64::from(p[2])])
                        .unwrap_or(player_f64);

                    let nearest_engage =
                        Self::find_nearest_live_target(range, current_pos, DEATHTRAP_ENGAGE_RANGE_UU)
                            .or_else(|| {
                                Self::find_nearest_live_target(
                                    range,
                                    player_f64,
                                    DEATHTRAP_ENGAGE_RANGE_UU,
                                )
                            });
                    let anchor = nearest_engage
                        .as_ref()
                        .map(|(_, loc, _)| *loc)
                        .unwrap_or(player_f64);
                    let active_dur = sanitize_positive_f32(
                        self.active_duration_s,
                        DEATHTRAP_DURATION_SEC,
                    );
                    let elapsed_s = (active_dur - self.active_remaining_s + active_dt).max(0.0);
                    let orbit_angle = if elapsed_s.is_finite() {
                        f64::from(elapsed_s) * DEATHTRAP_ORBIT_RAD_PER_SEC
                    } else {
                        0.0
                    };
                    let desired = [
                        anchor[0] + cos_f64(orbit_angle) * DEATHTRAP_ORBIT_RADIUS_UU,
                        anchor[1] + sin_f64(orbit_angle) * DEATHTRAP_ORBIT_RADIUS_UU,
                        anchor[2] + 40.0,
                    ];
                    let next_pos = if !all_finite_v3(desired) {
                        current_pos
                    } else if let Some(dist) = distance_v3(current_pos, desired)
                        && dist > 1.0e-6
                    {
                        let adv = (DEATHTRAP_MOVE_SPEED_UU_PER_SEC * f64::from(active_dt)).min(dist);
                        let ratio = adv / dist;
                        let candidate = [
                            current_pos[0] + (desired[0] - current_pos[0]) * ratio,
                            current_pos[1] + (desired[1] - current_pos[1]) * ratio,
                            current_pos[2] + (desired[2] - current_pos[2]) * ratio,
                        ];
                        if all_finite_v3(candidate) {
                            candidate
                        } else {
                            current_pos
                        }
                    } else {
                        desired
                    };
                    let next_pos_f32 = v3_to_f32(next_pos);
                    if all_finite_v3_f32(next_pos_f32) {
                        self.deployable_pos = Some(next_pos_f32);
                    }

                    self.fire_accum_s = if self.fire_accum_s.is_finite() {
                        self.fire_accum_s + active_dt
                    } else {
                        active_dt
                    };
                    let mut strikes = 0u32;
                    while self.fire_accum_s >= DEATHTRAP_ATTACK_INTERVAL_SEC && strikes < 16 {
                        let Some((target_id, target_loc, _)) = Self::find_nearest_live_target(
                            range,
                            next_pos,
                            DEATHTRAP_STRIKE_RANGE_UU,
                        ) else {
                            self.fire_accum_s = DEATHTRAP_ATTACK_INTERVAL_SEC;
                            break;
                        };
                        self.fire_accum_s -= DEATHTRAP_ATTACK_INTERVAL_SEC;
                        strikes += 1;
                        let dmg = self.effective_deployable_damage();
                        if let Some(ev) = range.apply_elemental_damage(
                            &target_id,
                            dmg,
                            DamageElement::Shock,
                            false,
                            DEATHTRAP_SHOCK_DOT_DPS,
                            1.0,
                            Some(target_loc),
                        ) {
                            self.shots_fired = self.shots_fired.saturating_add(1);
                            report.shots_fired = report.shots_fired.saturating_add(1);
                            if ev.amount.is_finite() && ev.amount > 0.0 {
                                report.damage_dealt += ev.amount;
                            }
                            if ev.killed {
                                self.kills_during_skill =
                                    self.kills_during_skill.saturating_add(1);
                                report.kills = report.kills.saturating_add(1);
                            }
                            let tgt_f32 = v3_to_f32(target_loc);
                            if all_finite_v3_f32(tgt_f32) {
                                report.tracers.push([next_pos_f32, tgt_f32]);
                            }
                        }
                    }
                }
                ActiveActionSkillKind::Phaselock
                | ActiveActionSkillKind::Decepti0n
                | ActiveActionSkillKind::BuzzAxeRampage => {}
            }

            self.active_remaining_s = (self.active_remaining_s - active_dt).max(0.0);
            if self.active_remaining_s <= 1.0e-6 {
                self.active_remaining_s = 0.0;
                self.deployable_pos = None;
                self.fire_accum_s = 0.0;
                self.cooldown_remaining_s = self.cooldown_duration_s;
                report.skill_ended = true;
            }
        } else if self.is_on_cooldown() {
            self.cooldown_remaining_s = (self.cooldown_remaining_s - clean_dt).max(0.0);
            if self.cooldown_remaining_s <= 1.0e-6 {
                self.cooldown_remaining_s = 0.0;
                report.cooldown_ready = true;
            }
        }

        report
    }
}

// ------------------------------------------------------------------------------------------------ Interactive --play 14-Link Vertical-Slice Gate Evaluator (lane WG2)

/// Minimum horizontal XY displacement (uu) from Maya's spawn pose required to credit
/// [`PlaySliceLink::L2WalkAndCollide`] (**UNVERIFIED** host threshold).
pub const PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU: f64 = 10.0;

/// Lower Z sanity bound (uu) below which a pawn is treated as having fallen out of the world
/// (**UNVERIFIED** host guard).
pub const PLAY_SLICE_FALL_FLOOR_Z_UU: f64 = -10_000.0;

/// Ordered 14-link Phase 4 interactive `ow-host --play` vertical-slice gate links (`ROADMAP.md`
/// vertical slice: spawn, walk, aim/ADS, fight, Phaselock, loot, equip, vendor, mission accept &
/// complete, FFYL, Second Wind / bleed-out, New-U respawn, save & fast-travel readiness).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). Clean-room `ow-host --play` vertical-slice check
/// (**UNVERIFIED** parity: a passing host suite means "the host did this", never parity with the
/// running Borderlands 2 executable; `AGENTS.md` rule 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PlaySliceLink {
    /// L1: Maya spawned with a valid non-fly playable view/mover pose.
    L1SpawnMaya,
    /// L2: Maya walked and collided smoothly across the floor without falling through.
    L2WalkAndCollide,
    /// L3: Aim Down Sights (`ADS`) engaged (FOV zoom, ADS viewmodel blend, or scope overlay).
    L3AimAndAds,
    /// L4: Weapon fired in combat and an enemy combatant was defeated.
    L4FightAndKill,
    /// L5: Maya's Phaselock action skill cast (active orb, cast arms action, or cooldown state).
    L5PhaselockCast,
    /// L6: Interactive loot container opened with spawned drops and/or ground loot collected.
    L6LootContainerAndPickup,
    /// L7: Weapon equipped/swapped in inventory or switched across loadout slots.
    L7EquipWeapon,
    /// L8: Interactive vending machine overlay opened and/or transacted.
    L8VendorInteraction,
    /// L9: Sanctuary Fire Mission accepted (`stage != NotStarted` / tracker / accept cue).
    L9MissionAccept,
    /// L10: Sanctuary Fire Mission completed and turned in (`stage == Complete` / complete cue).
    L10MissionComplete,
    /// L11: Maya entered Fight For Your Life (`DownPhase::Downed`).
    L11EnterFfyl,
    /// L12: Recovered via Second Wind or progressed into FFYL Bleed-Out.
    L12SecondWindOrBleedOut,
    /// L13: Completed New-U reconstruction respawn sequence back to `DownPhase::Alive`.
    L13NewURespawn,
    /// L14: Host OWSV v1 save encode/decode round-trip AND Fast Travel station/menu readiness.
    L14SaveAndFastTravelReady,
}

impl PlaySliceLink {
    /// All 14 vertical-slice links in canonical Phase 4 evaluation order.
    pub const ALL: [PlaySliceLink; 14] = [
        PlaySliceLink::L1SpawnMaya,
        PlaySliceLink::L2WalkAndCollide,
        PlaySliceLink::L3AimAndAds,
        PlaySliceLink::L4FightAndKill,
        PlaySliceLink::L5PhaselockCast,
        PlaySliceLink::L6LootContainerAndPickup,
        PlaySliceLink::L7EquipWeapon,
        PlaySliceLink::L8VendorInteraction,
        PlaySliceLink::L9MissionAccept,
        PlaySliceLink::L10MissionComplete,
        PlaySliceLink::L11EnterFfyl,
        PlaySliceLink::L12SecondWindOrBleedOut,
        PlaySliceLink::L13NewURespawn,
        PlaySliceLink::L14SaveAndFastTravelReady,
    ];

    /// 0-based canonical array index (`0..14`).
    pub const fn index(self) -> usize {
        match self {
            Self::L1SpawnMaya => 0,
            Self::L2WalkAndCollide => 1,
            Self::L3AimAndAds => 2,
            Self::L4FightAndKill => 3,
            Self::L5PhaselockCast => 4,
            Self::L6LootContainerAndPickup => 5,
            Self::L7EquipWeapon => 6,
            Self::L8VendorInteraction => 7,
            Self::L9MissionAccept => 8,
            Self::L10MissionComplete => 9,
            Self::L11EnterFfyl => 10,
            Self::L12SecondWindOrBleedOut => 11,
            Self::L13NewURespawn => 12,
            Self::L14SaveAndFastTravelReady => 13,
        }
    }

    /// 1-based canonical link number (`1..=14`).
    pub const fn number(self) -> usize {
        self.index() + 1
    }

    /// Short link code (`"L1"` through `"L14"`).
    pub const fn code(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "L1",
            Self::L2WalkAndCollide => "L2",
            Self::L3AimAndAds => "L3",
            Self::L4FightAndKill => "L4",
            Self::L5PhaselockCast => "L5",
            Self::L6LootContainerAndPickup => "L6",
            Self::L7EquipWeapon => "L7",
            Self::L8VendorInteraction => "L8",
            Self::L9MissionAccept => "L9",
            Self::L10MissionComplete => "L10",
            Self::L11EnterFfyl => "L11",
            Self::L12SecondWindOrBleedOut => "L12",
            Self::L13NewURespawn => "L13",
            Self::L14SaveAndFastTravelReady => "L14",
        }
    }

    /// Stable machine-readable snake_case link identifier.
    pub const fn id(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "spawn_maya",
            Self::L2WalkAndCollide => "walk_and_collide",
            Self::L3AimAndAds => "aim_and_ads",
            Self::L4FightAndKill => "fight_and_kill",
            Self::L5PhaselockCast => "phaselock_cast",
            Self::L6LootContainerAndPickup => "loot_container_and_pickup",
            Self::L7EquipWeapon => "equip_weapon",
            Self::L8VendorInteraction => "vendor_interaction",
            Self::L9MissionAccept => "mission_accept",
            Self::L10MissionComplete => "mission_complete",
            Self::L11EnterFfyl => "enter_ffyl",
            Self::L12SecondWindOrBleedOut => "second_wind_or_bleed_out",
            Self::L13NewURespawn => "new_u_respawn",
            Self::L14SaveAndFastTravelReady => "save_and_fast_travel_ready",
        }
    }

    /// Concise human-readable label for summary reports.
    pub const fn label(self) -> &'static str {
        match self {
            Self::L1SpawnMaya => "Spawn Maya",
            Self::L2WalkAndCollide => "Walk & Collide",
            Self::L3AimAndAds => "Aim & ADS",
            Self::L4FightAndKill => "Fight & Kill",
            Self::L5PhaselockCast => "Phaselock Cast",
            Self::L6LootContainerAndPickup => "Loot Container & Pickup",
            Self::L7EquipWeapon => "Equip Weapon",
            Self::L8VendorInteraction => "Vendor Interaction",
            Self::L9MissionAccept => "Mission Accept",
            Self::L10MissionComplete => "Mission Complete",
            Self::L11EnterFfyl => "Enter FFYL",
            Self::L12SecondWindOrBleedOut => "Second Wind / Bleed-Out",
            Self::L13NewURespawn => "New-U Respawn",
            Self::L14SaveAndFastTravelReady => "Save & Fast-Travel Ready",
        }
    }
}

impl fmt::Display for PlaySliceLink {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.code(), self.id())
    }
}

/// Evaluation outcome for one [`PlaySliceLink`] inside [`PlaySliceGateReport`] (**UNVERIFIED**
/// clean-room `ow-host --play` check).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceLinkOutcome {
    pub link: PlaySliceLink,
    pub passed: bool,
    pub detail: String,
}

impl PlaySliceLinkOutcome {
    /// Constructs a [`PlaySliceLinkOutcome`].
    pub fn new(link: PlaySliceLink, passed: bool, detail: impl Into<String>) -> Self {
        Self {
            link,
            passed,
            detail: detail.into(),
        }
    }
}

/// Full 14-link evaluation report produced by [`PlaySliceGateObserver::finish`].
///
/// AI-assisted (Antigravity / Gemini 4 Neon). **UNVERIFIED** host vertical-slice check: passing
/// 14/14 means `ow-host --play` executed every link cleanly, not real-game parity (`AGENTS.md`
/// rule 7).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceGateReport {
    pub links: Vec<PlaySliceLinkOutcome>,
}

impl PlaySliceGateReport {
    /// Number of vertical-slice links that passed (`0..=total_count()`).
    pub fn passed_count(&self) -> usize {
        self.links.iter().filter(|entry| entry.passed).count()
    }

    /// Total number of evaluated vertical-slice links (normally `14`).
    pub fn total_count(&self) -> usize {
        self.links.len()
    }

    /// True only when at least one link is present and every link passed.
    pub fn all_passed(&self) -> bool {
        !self.links.is_empty() && self.passed_count() == self.total_count()
    }

    /// Ordered list of links that did not pass.
    pub fn failed_links(&self) -> Vec<PlaySliceLink> {
        self.links
            .iter()
            .filter(|entry| !entry.passed)
            .map(|entry| entry.link)
            .collect()
    }

    /// Looks up the recorded outcome for a specific [`PlaySliceLink`].
    pub fn outcome(&self, link: PlaySliceLink) -> Option<&PlaySliceLinkOutcome> {
        self.links.iter().find(|entry| entry.link == link)
    }

    /// Renders a deterministic multi-line summary for logs and test diagnostics.
    pub fn format_summary(&self) -> String {
        let passed = self.passed_count();
        let total = self.total_count();
        let verdict = if self.all_passed() { "PASS" } else { "FAIL" };
        let mut out = format!(
            "ow-host --play 14-link vertical-slice gate (UNVERIFIED host check, not real-game parity): {passed}/{total} {verdict}\n"
        );
        for entry in &self.links {
            let status = if entry.passed { "PASS" } else { "FAIL" };
            out.push_str(&format!(
                "  [{status}] {:>3} {:<26} ({}) - {}\n",
                entry.link.code(),
                entry.link.id(),
                entry.link.label(),
                entry.detail
            ));
        }
        out
    }
}

/// Single newly-unlocked vertical-slice milestone event emitted by [`PlaySliceGateObserver`] for
/// live `ow-host --play` telemetry (`UNVERIFIED` host telemetry; lane W1-SANCTUARY-SLICE-FT).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlaySliceMilestoneEvent {
    pub link: PlaySliceLink,
    pub step: u64,
    pub detail: String,
}

/// Non-consuming live vertical-slice progress snapshot reported by
/// [`PlaySliceGateObserver::telemetry_snapshot`] for `ow-host --play` overlays and diagnostics
/// (`UNVERIFIED` host telemetry; not real-game parity per `AGENTS.md` rule 7).
#[derive(Debug, Clone, PartialEq)]
pub struct PlaySliceTelemetrySnapshot {
    pub observed_steps: u64,
    pub passed_count: usize,
    pub total_count: usize,
    pub completion_ratio: f32,
    pub all_passed: bool,
    pub next_pending_link: Option<PlaySliceLink>,
    pub last_completed_link: Option<PlaySliceLink>,
    pub completed_links_in_order: Vec<PlaySliceLink>,
    pub milestone_steps: [Option<u64>; 14],
    pub elemental_trials_completed: u8,
    pub elemental_trials_total: u8,
    pub range_hits_recorded: u64,
    pub range_respawns_recorded: u32,
    pub saw_fall_through: bool,
}

impl PlaySliceTelemetrySnapshot {
    /// Renders a single-line live HUD/log telemetry summary using `ow_core::fmt::fmt_f`
    /// (`UNVERIFIED` host diagnostic).
    pub fn compact_hud_line(&self) -> String {
        let pct = if self.completion_ratio.is_finite() {
            (self.completion_ratio * 100.0).clamp(0.0, 100.0)
        } else {
            0.0
        };
        let next_str = match self.next_pending_link {
            Some(link) => format!("{} {}", link.code(), link.id()),
            None => "COMPLETE".to_string(),
        };
        format!(
            "SLICE {}/{} ({}%) | next: {} | elem: {}/{} | range_hits: {} | respawns: {}",
            self.passed_count,
            self.total_count,
            fmt_f(f64::from(pct), 1),
            next_str,
            self.elemental_trials_completed,
            self.elemental_trials_total,
            self.range_hits_recorded,
            self.range_respawns_recorded
        )
    }

    /// Formats the chronological milestone log of every link unlocked so far (`UNVERIFIED`).
    pub fn format_milestone_log(&self) -> String {
        let mut out = format!(
            "PlaySlice live milestones ({}/{} passed, steps={}):\n",
            self.passed_count, self.total_count, self.observed_steps
        );
        for &link in &self.completed_links_in_order {
            let step = self.milestone_steps[link.index()].unwrap_or(0);
            out.push_str(&format!(
                "  step {:>5}: {} {} ({})\n",
                step,
                link.code(),
                link.id(),
                link.label()
            ));
        }
        out
    }
}

/// Stateful clean-room observer evaluating all 14 Phase 4 interactive `--play` vertical-slice
/// links across [`Snapshot`]s and live [`PlayWorld`] ticks (`lane/wg2-live-play-14link-phase4-gate`,
/// extended with live milestone telemetry by `lane/w1-sanctuary-slice-and-fast-travel`).
///
/// AI-assisted (Antigravity / Gemini 4 Neon). **UNVERIFIED** parity check (`AGENTS.md` rule 7):
/// proves `ow-host --play` executed each link end-to-end without asserting real-game parity.
#[derive(Debug, Clone)]
pub struct PlaySliceGateObserver {
    observed_steps: u64,
    outcomes: [Option<String>; 14],
    milestone_steps: [Option<u64>; 14],
    completed_order: Vec<PlaySliceLink>,
    pending_milestone_events: Vec<PlaySliceMilestoneEvent>,
    elemental_trials_completed: u8,
    range_hits_recorded: u64,
    range_respawns_recorded: u32,
    initial_eye: Option<[f64; 3]>,
    initial_mover_loc: Option<[f64; 3]>,
    initial_loadout_revision: Option<u64>,
    initial_weapon_slot: Option<usize>,
    saw_weapon_fire: bool,
    saw_enemy_kill: bool,
    saw_container_open: bool,
    saw_loot_spawned: bool,
    saw_loot_pickup: bool,
    saw_second_wind: bool,
    saw_bleed_out: bool,
    saw_respawn_sequence: bool,
    saw_fast_travel_station: bool,
    saw_fast_travel_menu_open: bool,
    saw_valid_save_roundtrip: bool,
    last_save_summary: Option<String>,
    saw_fall_through: bool,
    last_snapshot_fly: bool,
    last_down_phase: DownPhase,
}

impl Default for PlaySliceGateObserver {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaySliceGateObserver {
    /// Creates a fresh observer with all 14 vertical-slice links pending.
    pub fn new() -> Self {
        Self {
            observed_steps: 0,
            outcomes: std::array::from_fn(|_| None),
            milestone_steps: [None; 14],
            completed_order: Vec::new(),
            pending_milestone_events: Vec::new(),
            elemental_trials_completed: 0,
            range_hits_recorded: 0,
            range_respawns_recorded: 0,
            initial_eye: None,
            initial_mover_loc: None,
            initial_loadout_revision: None,
            initial_weapon_slot: None,
            saw_weapon_fire: false,
            saw_enemy_kill: false,
            saw_container_open: false,
            saw_loot_spawned: false,
            saw_loot_pickup: false,
            saw_second_wind: false,
            saw_bleed_out: false,
            saw_respawn_sequence: false,
            saw_fast_travel_station: false,
            saw_fast_travel_menu_open: false,
            saw_valid_save_roundtrip: false,
            last_save_summary: None,
            saw_fall_through: false,
            last_snapshot_fly: false,
            last_down_phase: DownPhase::Alive,
        }
    }

    /// Number of [`Self::observe_snapshot`] calls recorded so far.
    pub const fn observed_steps(&self) -> u64 {
        self.observed_steps
    }

    /// Returns `true` if `link` has already been satisfied.
    pub fn is_passed(&self, link: PlaySliceLink) -> bool {
        self.outcomes[link.index()].is_some()
    }

    fn record_milestone_unlock(&mut self, link: PlaySliceLink, detail: &str) {
        let idx = link.index();
        if self.milestone_steps[idx].is_none() {
            self.milestone_steps[idx] = Some(self.observed_steps);
            if !self.completed_order.contains(&link) {
                self.completed_order.push(link);
            }
            self.pending_milestone_events.push(PlaySliceMilestoneEvent {
                link,
                step: self.observed_steps,
                detail: detail.to_string(),
            });
        }
    }

    fn mark_passed(&mut self, link: PlaySliceLink, detail: String) {
        let idx = link.index();
        if self.outcomes[idx].is_none() {
            self.record_milestone_unlock(link, &detail);
            self.outcomes[idx] = Some(detail);
        }
    }

    fn set_detail_passed(&mut self, link: PlaySliceLink, detail: String) {
        let idx = link.index();
        if self.outcomes[idx].is_none() {
            self.record_milestone_unlock(link, &detail);
        }
        self.outcomes[idx] = Some(detail);
    }

    fn update_l4_fight_and_kill(&mut self) {
        if self.saw_weapon_fire && self.saw_enemy_kill {
            self.mark_passed(
                PlaySliceLink::L4FightAndKill,
                "weapon fire and enemy defeat observed in live play".to_string(),
            );
        }
    }

    fn update_l6_loot(&mut self) {
        if self.saw_container_open && self.saw_loot_pickup {
            self.set_detail_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "interactive container opened and ground loot collected".to_string(),
            );
        } else if self.saw_container_open && self.saw_loot_spawned {
            self.mark_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "interactive container opened with 3D loot drops spawned".to_string(),
            );
        } else if self.saw_loot_pickup {
            self.mark_passed(
                PlaySliceLink::L6LootContainerAndPickup,
                "ground loot pickup collected".to_string(),
            );
        }
    }

    fn update_l12_second_wind_or_bleed_out(&mut self) {
        if self.saw_second_wind && self.saw_bleed_out {
            self.set_detail_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "Second Wind recovery and FFYL bleed-out both observed".to_string(),
            );
        } else if self.saw_second_wind {
            self.mark_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "Second Wind recovery observed from FFYL".to_string(),
            );
        } else if self.saw_bleed_out {
            self.mark_passed(
                PlaySliceLink::L12SecondWindOrBleedOut,
                "FFYL bleed-out transition observed".to_string(),
            );
        }
    }

    fn update_l14_save_and_fast_travel(&mut self, save_detail: Option<&str>) {
        if let Some(s) = save_detail {
            self.last_save_summary = Some(s.to_string());
        }
        if self.saw_valid_save_roundtrip
            && (self.saw_fast_travel_station || self.saw_fast_travel_menu_open)
        {
            let ft_desc = if self.saw_fast_travel_menu_open {
                "Fast Travel station & menu open"
            } else {
                "Fast Travel station registered"
            };
            let detail = match self.last_save_summary.as_deref() {
                Some(s) => format!("{s}; {ft_desc}"),
                None => format!("OWSV v{HOST_SESSION_VERSION} save round-trip ok; {ft_desc}"),
            };
            if self.saw_fast_travel_menu_open {
                self.set_detail_passed(PlaySliceLink::L14SaveAndFastTravelReady, detail);
            } else {
                self.mark_passed(PlaySliceLink::L14SaveAndFastTravelReady, detail);
            }
        }
    }

    fn record_fall_through(&mut self) {
        self.saw_fall_through = true;
        let idx = PlaySliceLink::L2WalkAndCollide.index();
        self.outcomes[idx] = None;
        self.milestone_steps[idx] = None;
        self.completed_order
            .retain(|&link| link != PlaySliceLink::L2WalkAndCollide);
    }

    /// Observes one simulation [`Snapshot`] across all snapshot-visible vertical-slice links.
    pub fn observe_snapshot(&mut self, snap: &Snapshot) {
        self.observed_steps = self.observed_steps.saturating_add(1);

        // L1 Spawn Maya & L2 Walk and Collide (strictly non-fly finite view poses; fall-through revokes L2).
        if let Some(view) = snap.view {
            self.last_snapshot_fly = view.fly;
            if !view.fly {
                if !all_finite_v3_f32(view.eye) || f64::from(view.eye[2]) <= PLAY_SLICE_FALL_FLOOR_Z_UU {
                    self.record_fall_through();
                } else {
                    let eye = [
                        f64::from(view.eye[0]),
                        f64::from(view.eye[1]),
                        f64::from(view.eye[2]),
                    ];
                    if let Some(start) = self.initial_eye {
                        let dx = eye[0] - start[0];
                        let dy = eye[1] - start[1];
                        let sq = dx * dx + dy * dy;
                        if sq.is_finite() && !self.saw_fall_through {
                            let dist = sqrt_f64(sq);
                            if dist >= PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU {
                                self.mark_passed(
                                    PlaySliceLink::L2WalkAndCollide,
                                    format!(
                                        "walked {} uu with finite grounded view Z={}",
                                        fmt_f(dist, 1),
                                        fmt_f(eye[2], 1)
                                    ),
                                );
                            }
                        }
                    } else {
                        self.initial_eye = Some(eye);
                        self.mark_passed(
                            PlaySliceLink::L1SpawnMaya,
                            format!(
                                "spawned playable Maya view at [{}, {}, {}]",
                                fmt_f(eye[0], 1),
                                fmt_f(eye[1], 1),
                                fmt_f(eye[2], 1)
                            ),
                        );
                    }
                }
            }
        }

        // L3 Aim and ADS (ignore Front-End Main Menu stage camera FOV).
        let gameplay_fov_active = snap.front_end_menu.is_none()
            && snap
                .effective_fov_deg
                .is_some_and(|fov| fov.is_finite() && fov > 0.0);
        let ads_active = gameplay_fov_active
            || (snap.combat_viewmodel_pose.ads_blend.is_finite()
                && snap.combat_viewmodel_pose.ads_blend > 0.05)
            || snap.hide_hip_crosshair
            || snap.scope_overlay.is_some();
        if ads_active {
            let detail = if let Some(fov) = snap.effective_fov_deg {
                format!(
                    "ADS engaged (effective FOV {} deg, blend {})",
                    fmt_f(f64::from(fov), 1),
                    fmt_f(f64::from(snap.combat_viewmodel_pose.ads_blend), 2)
                )
            } else {
                format!(
                    "ADS engaged (viewmodel blend {})",
                    fmt_f(f64::from(snap.combat_viewmodel_pose.ads_blend), 2)
                )
            };
            self.mark_passed(PlaySliceLink::L3AimAndAds, detail);
        }

        // L4 Fight and Kill.
        let fired = snap.shot.is_some()
            || !snap.shot_vfx.is_empty()
            || snap.arms_action == Some(ArmsAction::Fire)
            || !snap.floating_damage.is_empty()
            || snap.hitmarker.is_some();
        if fired {
            self.saw_weapon_fire = true;
        }
        let killed = snap.extra_audio_cues.contains(&PlayAudioCue::EnemyDeath)
            || snap.hitmarker.as_ref().is_some_and(|h| h.is_kill)
            || !snap.xp_popups.is_empty()
            || snap.pawn_snapshots.as_ref().is_some_and(|pawns| {
                pawns
                    .iter()
                    .any(|p| p.role == PawnRole::Enemy && p.pose_state.is_dead())
            });
        if killed {
            self.saw_enemy_kill = true;
        }
        self.update_l4_fight_and_kill();

        // L5 Phaselock Cast.
        let phaselock_seen = snap.phaselock_orb.is_some()
            || snap.arms_action == Some(ArmsAction::PhaselockCast)
            || snap.extra_audio_cues.contains(&PlayAudioCue::PhaselockCast)
            || snap.hud.as_ref().and_then(|h| h.phaselock.as_ref()).is_some_and(|p| {
                p.lifted || p.on_cooldown || p.active_target.is_some()
            })
            || snap.loadout_hud.as_ref().is_some_and(|lh| {
                lh.phaselock.lifted
                    || lh.phaselock.on_cooldown
                    || lh.phaselock.active_target.is_some()
            });
        if phaselock_seen {
            self.mark_passed(
                PlaySliceLink::L5PhaselockCast,
                "Maya Phaselock cast observed (orb/arms/HUD state active)".to_string(),
            );
        }

        // L6 Loot Container & Pickup.
        if snap.world_audio_cues.contains(&WorldAudioCue::ChestOpen)
            || snap.extra_audio_cues.contains(&PlayAudioCue::ChestOpen)
            || !snap.loot_transform_updates.is_empty()
        {
            self.saw_container_open = true;
        }
        if !snap.loot_beams.is_empty() {
            self.saw_loot_spawned = true;
        }
        if snap.world_audio_cues.iter().any(|c| {
            matches!(
                c,
                WorldAudioCue::PickupCash
                    | WorldAudioCue::PickupAmmo
                    | WorldAudioCue::PickupHealth
                    | WorldAudioCue::PickupWeapon
            )
        }) || snap.extra_audio_cues.iter().any(|c| {
            matches!(
                c,
                PlayAudioCue::PickupCash
                    | PlayAudioCue::PickupAmmo
                    | PlayAudioCue::PickupHealth
                    | PlayAudioCue::PickupWeapon
            )
        }) {
            self.saw_loot_pickup = true;
        }
        self.update_l6_loot();

        // L7 Equip Weapon (inventory equip/swap or loadout slot switch).
        if self.initial_loadout_revision.is_none() {
            self.initial_loadout_revision = Some(snap.loadout_revision);
        }
        if self.initial_weapon_slot.is_none() {
            self.initial_weapon_slot = snap.active_weapon_slot;
        }
        let equipped_in_inv = snap.world_audio_cues.contains(&WorldAudioCue::InventoryEquip)
            || snap.extra_audio_cues.contains(&PlayAudioCue::InventoryEquip)
            || snap.loadout_slots_sync.is_some()
            || self
                .initial_loadout_revision
                .is_some_and(|init| snap.loadout_revision > init);
        let switched_slot = self
            .initial_weapon_slot
            .zip(snap.active_weapon_slot)
            .is_some_and(|(init, now)| now != init);
        if equipped_in_inv {
            self.set_detail_passed(
                PlaySliceLink::L7EquipWeapon,
                format!(
                    "weapon equipped/swapped (loadout revision {})",
                    snap.loadout_revision
                ),
            );
        } else if switched_slot {
            self.mark_passed(
                PlaySliceLink::L7EquipWeapon,
                format!(
                    "active weapon slot switched to slot {}",
                    snap.active_weapon_slot.unwrap_or(0) + 1
                ),
            );
        }

        // L8 Vendor Interaction.
        let vendor_transacted = snap
            .world_audio_cues
            .iter()
            .any(|c| matches!(c, WorldAudioCue::VendorBuy | WorldAudioCue::VendorSell))
            || snap
                .extra_audio_cues
                .iter()
                .any(|c| matches!(c, PlayAudioCue::VendorBuy | PlayAudioCue::VendorSell));
        let vendor_opened = snap.vendor_ui.is_some()
            || snap.world_audio_cues.contains(&WorldAudioCue::VendorOpen)
            || snap.extra_audio_cues.contains(&PlayAudioCue::VendorOpen);
        if vendor_transacted {
            self.set_detail_passed(
                PlaySliceLink::L8VendorInteraction,
                "vending machine opened and transaction completed".to_string(),
            );
        } else if vendor_opened {
            self.mark_passed(
                PlaySliceLink::L8VendorInteraction,
                "vending machine shop overlay opened".to_string(),
            );
        }

        // L9 Mission Accept & L10 Mission Complete.
        if snap.extra_audio_cues.contains(&PlayAudioCue::MissionAccept)
            || snap.mission_tracker.is_some()
            || snap
                .mission_log_view
                .as_ref()
                .is_some_and(|ml| ml.tracked_missions.iter().any(|e| !e.completed))
        {
            self.mark_passed(
                PlaySliceLink::L9MissionAccept,
                "Sanctuary Fire Mission accepted and tracked".to_string(),
            );
        }
        if snap.extra_audio_cues.contains(&PlayAudioCue::MissionComplete)
            || snap
                .mission_log_view
                .as_ref()
                .is_some_and(|ml| ml.tracked_missions.iter().any(|e| e.completed))
            || snap
                .status_toast
                .as_deref()
                .is_some_and(|t| t.starts_with("Mission Complete:"))
        {
            self.mark_passed(
                PlaySliceLink::L10MissionComplete,
                "Sanctuary Fire Mission turned in and completed".to_string(),
            );
        }

        // L11 Enter FFYL, L12 Second Wind / Bleed-Out, L13 New-U Respawn.
        let phase = snap.down_phase;
        if phase == DownPhase::Downed
            || snap.ffyl_remaining_ratio.is_some()
            || snap
                .hud
                .as_ref()
                .is_some_and(|h| h.down_phase == DownPhase::Downed)
            || snap.extra_audio_cues.contains(&PlayAudioCue::FfylEnter)
        {
            self.mark_passed(
                PlaySliceLink::L11EnterFfyl,
                "entered Fight For Your Life (DownPhase::Downed)".to_string(),
            );
        }

        if snap.second_wind_active
            || snap.extra_audio_cues.contains(&PlayAudioCue::SecondWind)
            || (self.last_down_phase == DownPhase::Downed && phase == DownPhase::Alive)
        {
            self.saw_second_wind = true;
        }
        if matches!(phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            self.saw_bleed_out = true;
        }
        self.update_l12_second_wind_or_bleed_out();

        if phase == DownPhase::Respawning
            || snap.extra_audio_cues.contains(&PlayAudioCue::RespawnWarp)
        {
            self.saw_respawn_sequence = true;
        }
        if self.saw_respawn_sequence && phase == DownPhase::Alive {
            self.mark_passed(
                PlaySliceLink::L13NewURespawn,
                "New-U reconstruction sequence completed back to DownPhase::Alive".to_string(),
            );
        }

        self.last_down_phase = phase;
    }

    /// Observes live [`PlayWorld`] subsystem state directly (mover, ADS, range combat, Phaselock,
    /// loot containers/world, loadout, vendors, mission stage, down/respawn runtime, Fast Travel
    /// stations/menu, and in-memory OWSV v1 save round-trip readiness).
    pub fn observe_play_world(&mut self, sim: &PlayWorld) {
        // L1 & L2 via live Mover coordinates (skipped during fly camera; fall-through revokes L2).
        if !self.last_snapshot_fly {
            let loc = sim.mover().location;
            if !all_finite_v3(loc) || loc[2] <= PLAY_SLICE_FALL_FLOOR_Z_UU {
                self.record_fall_through();
            } else if let Some(start) = self.initial_mover_loc {
                let dx = loc[0] - start[0];
                let dy = loc[1] - start[1];
                let sq = dx * dx + dy * dy;
                if sq.is_finite() && !self.saw_fall_through {
                    let dist = sqrt_f64(sq);
                    if dist >= PLAY_SLICE_WALK_MIN_DISPLACEMENT_UU {
                        self.mark_passed(
                            PlaySliceLink::L2WalkAndCollide,
                            format!(
                                "mover walked {} uu (Z={})",
                                fmt_f(dist, 1),
                                fmt_f(loc[2], 1)
                            ),
                        );
                    }
                }
            } else {
                self.initial_mover_loc = Some(loc);
                self.mark_passed(
                    PlaySliceLink::L1SpawnMaya,
                    format!(
                        "spawned Maya mover at [{}, {}, {}]",
                        fmt_f(loc[0], 1),
                        fmt_f(loc[1], 1),
                        fmt_f(loc[2], 1)
                    ),
                );
            }
        }

        // L3 ADS state.
        if sim.ads_held() || (sim.ads_state().blend.is_finite() && sim.ads_state().blend > 0.05) {
            self.mark_passed(
                PlaySliceLink::L3AimAndAds,
                format!(
                    "ADS active (blend {}, effective FOV {} deg)",
                    fmt_f(f64::from(sim.ads_state().blend), 2),
                    fmt_f(f64::from(sim.effective_fov_deg()), 1)
                ),
            );
        }

        // L4 Range combatant defeat + live firing-range hit/respawn telemetry.
        self.observe_range_state(sim.sanctuary_range());
        if sim.sanctuary_range().combatants().iter().any(|c| !c.alive) {
            self.saw_enemy_kill = true;
            self.update_l4_fight_and_kill();
        }

        // L5 Phaselock live state.
        if sim.phaselock_play().is_active() || sim.phaselock_play().is_on_cooldown() {
            self.mark_passed(
                PlaySliceLink::L5PhaselockCast,
                format!("Phaselock runtime active ({})", sim.phaselock_play().hud_label()),
            );
        }

        // L6 Loot containers and spawned world drops.
        if sim.loot_containers().containers().iter().any(|c| !c.is_closed()) {
            self.saw_container_open = true;
        }
        if !sim.loot().pickups().is_empty() {
            self.saw_loot_spawned = true;
        }
        self.update_l6_loot();

        // L7 Loadout mutation / active slot switch.
        let rev = sim.loadout_revision();
        if self.initial_loadout_revision.is_none() {
            self.initial_loadout_revision = Some(rev);
        }
        if let Some(lo) = sim.loadout() {
            let slot = lo.active_index();
            if self.initial_weapon_slot.is_none() {
                self.initial_weapon_slot = Some(slot);
            }
            if self.initial_loadout_revision.is_some_and(|init| rev > init) {
                self.set_detail_passed(
                    PlaySliceLink::L7EquipWeapon,
                    format!("loadout mutated to revision {rev} (slot {})", slot + 1),
                );
            } else if self.initial_weapon_slot.is_some_and(|init| slot != init) {
                self.mark_passed(
                    PlaySliceLink::L7EquipWeapon,
                    format!("switched active loadout slot to {}", slot + 1),
                );
            }
        }

        // L8 Vendor open state.
        if sim.vendors().is_open() {
            self.mark_passed(
                PlaySliceLink::L8VendorInteraction,
                "interactive vending machine open in PlayWorld".to_string(),
            );
        }

        // L9 & L10 Sanctuary Fire Mission lifecycle stages.
        if let Some(mission) = sim.sanctuary_mission() {
            let stage = mission.stage();
            if stage != SanctuaryFireMissionStage::NotStarted {
                self.mark_passed(
                    PlaySliceLink::L9MissionAccept,
                    format!("Sanctuary Fire Mission stage {:?}", stage),
                );
            }
            if stage == SanctuaryFireMissionStage::Complete {
                self.mark_passed(
                    PlaySliceLink::L10MissionComplete,
                    "Sanctuary Fire Mission reached SanctuaryFireMissionStage::Complete".to_string(),
                );
            }
        }

        // L11, L12, L13 HostPlayDownRuntime phases & New-U respawn completion.
        let down_phase = sim.host_down().phase();
        if down_phase == DownPhase::Downed {
            self.mark_passed(
                PlaySliceLink::L11EnterFfyl,
                "HostPlayDownRuntime entered DownPhase::Downed".to_string(),
            );
        }
        if sim.host_down().second_wind_flash_sec().is_finite()
            && sim.host_down().second_wind_flash_sec() > 0.0
        {
            self.saw_second_wind = true;
            self.update_l12_second_wind_or_bleed_out();
        }
        if matches!(down_phase, DownPhase::BleedingOut | DownPhase::Respawning) {
            self.saw_bleed_out = true;
            self.update_l12_second_wind_or_bleed_out();
        }
        if matches!(
            sim.host_down().respawn_stage(),
            RespawnStage::Tunnel | RespawnStage::ReMaterializing { .. }
        ) || sim.rerez_visual().is_some()
        {
            self.saw_respawn_sequence = true;
        }
        if (self.saw_respawn_sequence && down_phase == DownPhase::Alive)
            || sim.last_respawn_cost_notice().is_some()
        {
            let detail = match sim.last_respawn_cost_notice() {
                Some(notice) => format!(
                    "New-U respawn completed (fee ${}, remaining ${})",
                    notice.fee, notice.remaining_cash
                ),
                None => "New-U respawn completed back to DownPhase::Alive".to_string(),
            };
            self.set_detail_passed(PlaySliceLink::L13NewURespawn, detail);
        }

        // L14 Save (OWSV v1 encode/decode round-trip) & interactive Fast Travel menu readiness.
        // Require the Fast Travel menu to actually open before validating the host save round-trip
        // so an idle world with a static station cannot rubber-stamp L14 on tick 1.
        if !sim.fast_travel_stations().stations().is_empty() {
            self.saw_fast_travel_station = true;
        }
        if sim.fast_travel_menu().open {
            self.saw_fast_travel_menu_open = true;
        }
        if !self.saw_valid_save_roundtrip && self.saw_fast_travel_menu_open {
            let save = sim.export_host_save(0, "Sanctuary");
            self.observe_save_and_fast_travel_ready(&save, true);
        } else if self.saw_valid_save_roundtrip {
            self.update_l14_save_and_fast_travel(None);
        }
    }

    /// Convenience helper observing both a frame's [`Snapshot`] and live [`PlayWorld`] state.
    pub fn observe_step(&mut self, sim: &PlayWorld, snap: &Snapshot) {
        self.observe_snapshot(snap);
        self.observe_play_world(sim);
    }

    /// Validates an OWSV v1 [`PlayerSaveGame`] encode/decode round-trip paired with Fast Travel
    /// readiness to evaluate [`PlaySliceLink::L14SaveAndFastTravelReady`].
    pub fn observe_save_and_fast_travel_ready(
        &mut self,
        save: &PlayerSaveGame,
        fast_travel_ready: bool,
    ) {
        if fast_travel_ready {
            self.saw_fast_travel_station = true;
        }
        if save.schema_version != HOST_SESSION_VERSION
            || save.character.character_name.is_empty()
            || save.world.last_map_name.is_empty()
        {
            return;
        }
        let Ok(encoded) = save.encode_host_session() else {
            return;
        };
        let Ok(decoded) = PlayerSaveGame::decode_host_session(&encoded) else {
            return;
        };
        if decoded == *save {
            self.saw_valid_save_roundtrip = true;
            let save_summary = format!(
                "OWSV v{} save round-trip ok ({} bytes, map={}, weapons={}, missions={})",
                save.schema_version,
                encoded.len(),
                save.world.last_map_name,
                save.weapons.len(),
                save.missions.len()
            );
            self.update_l14_save_and_fast_travel(Some(&save_summary));
        }
    }

    /// Feeds live Sanctuary firing-range hit and respawn telemetry into the slice observer
    /// (`UNVERIFIED` host telemetry).
    pub fn observe_range_state(&mut self, range: &SanctuaryRangeCombatState) {
        self.range_hits_recorded = self
            .range_hits_recorded
            .max(range.total_hits_registered());
        self.range_respawns_recorded = self
            .range_respawns_recorded
            .max(range.total_respawns());
    }

    /// Feeds live multi-elemental Rock, Paper, Genocide trial progress into the slice observer,
    /// mirroring elemental trial completion counts and crediting L9 / L10 milestones cleanly
    /// (`UNVERIFIED` host telemetry).
    pub fn observe_elemental_trials(&mut self, rpg: &RockPaperGenocideState) {
        let completed = rpg.completed_trial_count();
        self.elemental_trials_completed = self.elemental_trials_completed.max(completed);
        let any_started = RockPaperGenocideElement::ALL
            .iter()
            .any(|&e| rpg.record(e).stage != SanctuaryFireMissionStage::NotStarted);
        if any_started {
            self.mark_passed(
                PlaySliceLink::L9MissionAccept,
                format!(
                    "Rock, Paper, Genocide elemental trial active ({:?})",
                    rpg.active_element()
                ),
            );
        }
        if completed > 0 {
            self.set_detail_passed(
                PlaySliceLink::L10MissionComplete,
                format!(
                    "Rock, Paper, Genocide elemental trials completed ({completed}/4, +{} XP, +${})",
                    rpg.total_xp_awarded(),
                    rpg.total_credits_awarded()
                ),
            );
        }
    }

    /// Drains newly unlocked [`PlaySliceMilestoneEvent`]s since the last drain so `ow-host --play`
    /// can emit exact one-shot milestone telemetry without duplicate logs (`UNVERIFIED`).
    pub fn drain_milestone_events(&mut self) -> Vec<PlaySliceMilestoneEvent> {
        std::mem::take(&mut self.pending_milestone_events)
    }

    /// Produces a non-consuming live [`PlaySliceTelemetrySnapshot`] of all 14 vertical-slice links,
    /// chronological milestone steps, elemental trial completion, and firing-range hit/respawn
    /// counters (`UNVERIFIED` host diagnostic).
    pub fn telemetry_snapshot(&self) -> PlaySliceTelemetrySnapshot {
        let total_count = PlaySliceLink::ALL.len();
        let passed_count = self.outcomes.iter().filter(|o| o.is_some()).count();
        let completion_ratio = if total_count > 0 {
            (passed_count as f32 / total_count as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let next_pending_link = PlaySliceLink::ALL
            .iter()
            .copied()
            .find(|&link| self.outcomes[link.index()].is_none());
        let last_completed_link = self.completed_order.last().copied();
        PlaySliceTelemetrySnapshot {
            observed_steps: self.observed_steps,
            passed_count,
            total_count,
            completion_ratio,
            all_passed: total_count > 0 && passed_count == total_count,
            next_pending_link,
            last_completed_link,
            completed_links_in_order: self.completed_order.clone(),
            milestone_steps: self.milestone_steps,
            elemental_trials_completed: self.elemental_trials_completed,
            elemental_trials_total: RockPaperGenocideElement::ALL.len() as u8,
            range_hits_recorded: self.range_hits_recorded,
            range_respawns_recorded: self.range_respawns_recorded,
            saw_fall_through: self.saw_fall_through,
        }
    }

    /// Finalizes the 14-link evaluation into a deterministic [`PlaySliceGateReport`].
    pub fn finish(&self) -> PlaySliceGateReport {
        let links = PlaySliceLink::ALL
            .iter()
            .map(|&link| match &self.outcomes[link.index()] {
                Some(detail) => PlaySliceLinkOutcome::new(link, true, detail.clone()),
                None => PlaySliceLinkOutcome::new(link, false, "not observed"),
            })
            .collect();
        PlaySliceGateReport { links }
    }
}

