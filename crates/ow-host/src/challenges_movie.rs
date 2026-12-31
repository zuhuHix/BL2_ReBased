//! Owner: lane SM3-NATIVE-STATUS-TABS (`lane/sm3-native-map-missions-and-challenges-tabs`).
//! Native Borderlands 2 Scaleform `UI_StatusMenu.StatusMenu` `"challenges"` frame driver (Tab 5:
//! Badass Rank & Challenges) for `ow-host --play` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of the
//! installed `UI_StatusMenu.StatusMenu` SWF's `"challenges"` frame (Frame 12) clip hierarchy and
//! AS2 class surfaces (`ChallengesBasePanel`, `BadassInventoryPanel`, `ChallengeInventoryPanel`,
//! `ChallengeListPanel`):
//! - Root frame label `"challenges"` placing `challenges` (`ChallengesBasePanel`) with
//!   `challenges.badassPanel`, `challenges.challengesPanel`, `challenges.arrowLeft`, and
//!   `challenges.arrowRight`.
//! - `challenges.SetActivePanelByName("Badass" | "Challenges")`.
//! - `challenges.badassPanel`: `badassRankTitle`, `badassRankText`, `badassRankBar` (100 frames),
//!   `bonusStats.bonusHeader`, `bonusStats.dispText`, `tokens.tokensText.textbox`,
//!   `redeemTokenButton.dispText`, `minigames`, `bonusMessage`, `training`.
//! - `challenges.challengesPanel`: `SetListHeader`, `SetChallengeDescription`,
//!   `listPanel` (driven via `_root.ClearAllEntries` / `_root.SetTextEntry` / `_root.SetMoreBars`),
//!   `prestige`.
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Root frame label `"challenges"`, Scale-9 `bonusStats.bkgd` (`Sprite 74`), `Compacta Bd BT`
//!   (`$WillowCompact`) header fields (`badassRankTitle`, `badassRankText`, `bonusHeader`,
//!   `listPanel.header`), `_root.bMissionLogEnabled`, and clip/method names above were observed
//!   directly on the installed `UI_StatusMenu.StatusMenu` SWF.
//! - Live `Borderlands2.exe` (`2026-12-11` / `2026-12-12` `tabs_live.json` & `10_real_status_badass_rank.png`):
//!   confirmed `CHALLENGES (Category)` right header, full-height left `badassPanel` showing all 14
//!   Bonus Stat lines inside the frame, challenge rank numbers (`1..5`) beside tiered progress bars,
//!   yellow `header.nav5` highlight, and `#A4E8F3` `SIZE="15"` `LEADING="-2"` footer tooltip bar.
//! - Host fallback stat values (`+0.0%` when unlocked bonuses are empty), Scale-9 `bonusStats.bkgd`
//!   height fit (`326.0..=356.0` px, default `342.0` px), panel body colours (`#E6F2FA`, `#8A929A`,
//!   `#FFD100`), and fallback 3D tilt (`7.24 deg`) are **UNVERIFIED** in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived challenge descriptions or stat tables are embedded in
//!   this module; all live challenge/stat values come from [`BadassRankTabView`].

use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::{
    BadassRankTabView, BadassStatBonusView, ChallengeRowView, ChallengesSubPanel, StatusMenuTab,
    StatusMenuTabState, point_in_rect,
};
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification source note for this module.
pub const CHALLENGES_MOVIE_RECORD: &str =
    "observed UI_StatusMenu.StatusMenu Frame 12 ('challenges') clip hierarchy; UNVERIFIED in running game";

/// Maximum pre-warm frames stepped at 30 fps while booting `StatusMenu.swf` into `"challenges"`
/// (`UNVERIFIED` host bound).
pub const CHALLENGES_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const CHALLENGES_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees when a synthetic mock omits `challenges._yrotation` (`UNVERIFIED`).
pub const DEFAULT_CHALLENGES_Y_ROTATION_DEG: f64 = 7.24;

/// Stage centering offset moving BL2's authored `990x665` StatusMenu stage cleanly into `1280x720`
/// (`UNVERIFIED` host placement).
const STAGE_CENTER_DX: f64 = 145.0;
const STAGE_CENTER_DY: f64 = 24.0;

/// Host default colours for Badass Rank / Challenges text (`COLOR_TOOLTIP_TEXT = #A4E8F3` at
/// `SIZE="15"`, `LEADING="-2"` confirmed in live `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 12,
/// 2026-12-11; panel body colours remain `UNVERIFIED`).
const COLOR_ENABLED_TEXT: &str = "#E6F2FA";
const COLOR_DISABLED_TEXT: &str = "#8A929A";
const COLOR_TOOLTIP_TEXT: &str = "#A4E8F3";
const CHALLENGES_TOOLTIP_LEADING: i32 = -2;

/// Visible entries per scrolling page in `challenges.challengesPanel.listPanel` (`UNVERIFIED` host
/// window size).
pub const CHALLENGES_LIST_VISIBLE_ENTRIES: usize = 10;

/// Minimum and maximum Scale-9 height (in `bonusStats` local pixels) applied to
/// `challenges.badassPanel.bonusStats.bkgd` (`Sprite 74`, authored at `64.0 px` height while
/// `dispText` is `280.8 px` tall) so all 14 Bonus Stat lines fit cleanly inside the frame without
/// overflowing the bottom border (`UNVERIFIED` host layout fit).
const BONUS_STATS_BKGD_MIN_HEIGHT: f64 = 286.0;
const BONUS_STATS_BKGD_MAX_HEIGHT: f64 = 310.0;
const BONUS_STATS_BKGD_DEFAULT_HEIGHT: f64 = 300.0;
const BONUS_STATS_BKGD_BOTTOM_PAD: f64 = 14.0;
/// Authored `bonusStats.bonusHeader._y` (`-28.3`) and `bonusStats.dispText._y` (`-2.75`) positioned
/// cleanly inside our beveled dark-navy `__ow_bonus_bkgd` card (`UNVERIFIED` host polish).
const BONUS_STATS_HEADER_TARGET_Y: f64 = -22.0;
const BONUS_STATS_DISPTEXT_TARGET_Y: f64 = 4.0;

/// Standard 14 Borderlands 2 Badass Rank Bonus Stat names displayed at `+0.0%` when
/// [`BadassRankTabView::stat_bonuses`] is empty (confirmed in live `Borderlands2.exe`
/// `10_real_status_badass_rank.png`, 2026-12-12; fallback `+0.0%` values remain `UNVERIFIED`).
pub const DEFAULT_BADASS_BONUS_STAT_NAMES: [&str; 14] = [
    "Maximum Health",
    "Shield Capacity",
    "Shield Recharge Delay",
    "Shield Recharge Rate",
    "Melee Damage",
    "Grenade Damage",
    "Gun Accuracy",
    "Gun Damage",
    "Fire Rate",
    "Recoil Reduction",
    "Reload Speed",
    "Elemental Effect Chance",
    "Elemental Effect Damage",
    "Critical Hit Damage",
];

// ------------------------------------------------------------------------------------------------ vertical-slice challenge tracking & Badass Token redemption (UNVERIFIED)

/// Number of tiered ranks on each tracked vertical-slice challenge (`UNVERIFIED`).
pub const CHALLENGE_TIER_COUNT: usize = 5;

/// Default Badass Rank point rewards granted as each of the 5 challenge tiers completes
/// (`[1, 5, 10, 25, 50]`, total `91` per maxed challenge; `UNVERIFIED`).
pub const DEFAULT_TIER_REWARD_POINTS: [u32; CHALLENGE_TIER_COUNT] = [1, 5, 10, 25, 50];

/// Maximum cumulative bonus percentage stored in integer tenths per Badass Stat (`10_000` =
/// `+1000.0%`; `UNVERIFIED` overflow/display safety cap).
pub const MAX_BADASS_STAT_BONUS_TENTHS: i32 = 10_000;

/// Built-in vertical-slice combat, loot, economy, and exploration challenge hooks (`UNVERIFIED`;
/// own-words labels and descriptions only, zero game-derived payloads).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum VerticalSliceChallengeKind {
    ElementalKills,
    CriticalHits,
    PhaselockKills,
    LootChestsOpened,
    VendingPurchases,
    MapDiscovery,
}

impl VerticalSliceChallengeKind {
    /// All 6 vertical-slice challenge hooks in deterministic order.
    pub const ALL: [VerticalSliceChallengeKind; 6] = [
        VerticalSliceChallengeKind::ElementalKills,
        VerticalSliceChallengeKind::CriticalHits,
        VerticalSliceChallengeKind::PhaselockKills,
        VerticalSliceChallengeKind::LootChestsOpened,
        VerticalSliceChallengeKind::VendingPurchases,
        VerticalSliceChallengeKind::MapDiscovery,
    ];

    /// Stable machine identifier for this challenge hook.
    pub const fn id(self) -> &'static str {
        match self {
            VerticalSliceChallengeKind::ElementalKills => "vs_elemental_kills",
            VerticalSliceChallengeKind::CriticalHits => "vs_critical_hits",
            VerticalSliceChallengeKind::PhaselockKills => "vs_phaselock_kills",
            VerticalSliceChallengeKind::LootChestsOpened => "vs_loot_chests_opened",
            VerticalSliceChallengeKind::VendingPurchases => "vs_vending_purchases",
            VerticalSliceChallengeKind::MapDiscovery => "vs_map_discovery",
        }
    }

    /// Own-words display title (`UNVERIFIED` host placeholder).
    pub const fn title(self) -> &'static str {
        match self {
            VerticalSliceChallengeKind::ElementalKills => "Elemental Takedowns",
            VerticalSliceChallengeKind::CriticalHits => "Precision Strikes",
            VerticalSliceChallengeKind::PhaselockKills => "Phaselock Eliminations",
            VerticalSliceChallengeKind::LootChestsOpened => "Container Plunderer",
            VerticalSliceChallengeKind::VendingPurchases => "Vending Patron",
            VerticalSliceChallengeKind::MapDiscovery => "Zone Explorer",
        }
    }

    /// Own-words category header for grouping inside the Challenges list (`UNVERIFIED`).
    pub const fn category(self) -> &'static str {
        match self {
            VerticalSliceChallengeKind::ElementalKills => "Elemental",
            VerticalSliceChallengeKind::CriticalHits => "Combat",
            VerticalSliceChallengeKind::PhaselockKills => "Action Skill",
            VerticalSliceChallengeKind::LootChestsOpened => "Loot",
            VerticalSliceChallengeKind::VendingPurchases => "Economy",
            VerticalSliceChallengeKind::MapDiscovery => "Exploration",
        }
    }

    /// Own-words summary text (`UNVERIFIED` host placeholder, zero game text).
    pub const fn description(self) -> &'static str {
        match self {
            VerticalSliceChallengeKind::ElementalKills => {
                "Defeat enemies with elemental weapon or status damage."
            }
            VerticalSliceChallengeKind::CriticalHits => {
                "Land critical hits against hostile targets."
            }
            VerticalSliceChallengeKind::PhaselockKills => {
                "Defeat enemies while they are suspended by Phaselock."
            }
            VerticalSliceChallengeKind::LootChestsOpened => {
                "Open loot chests, lockers, and supply crates."
            }
            VerticalSliceChallengeKind::VendingPurchases => {
                "Purchase weapons, ammo, health, or upgrades from vending machines."
            }
            VerticalSliceChallengeKind::MapDiscovery => {
                "Explore and reveal new tactical map grid cells across playable zones."
            }
        }
    }

    /// Monotonically increasing 5-tier rank thresholds (`UNVERIFIED` vertical-slice tuning).
    pub const fn default_tier_thresholds(self) -> [u32; CHALLENGE_TIER_COUNT] {
        match self {
            VerticalSliceChallengeKind::ElementalKills => [5, 20, 60, 150, 350],
            VerticalSliceChallengeKind::CriticalHits => [10, 40, 120, 300, 750],
            VerticalSliceChallengeKind::PhaselockKills => [3, 15, 45, 120, 250],
            VerticalSliceChallengeKind::LootChestsOpened => [5, 15, 40, 100, 250],
            VerticalSliceChallengeKind::VendingPurchases => [2, 10, 25, 60, 150],
            VerticalSliceChallengeKind::MapDiscovery => [10, 30, 75, 150, 300],
        }
    }
}

/// Iconic first-hour Borderlands 2 challenges spanning `Glacial_P`, `SouthernShelf_P`, `Ice_P`
/// (Three Horns Divide), and `Sanctuary_P` (`UNVERIFIED` host tuning; own-words labels and
/// descriptions only, zero game-derived payloads).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FirstHourChallengeKind {
    PistolKills,
    BullymongKills,
    BanditKills,
    LootContainersOpened,
    SecondWinds,
    CriticalHits,
    IncendiaryDamage,
    ExplosiveDamage,
    VehicleRoadkills,
}

impl FirstHourChallengeKind {
    /// All 9 iconic first-hour challenge hooks in deterministic order.
    pub const ALL: [FirstHourChallengeKind; 9] = [
        FirstHourChallengeKind::PistolKills,
        FirstHourChallengeKind::BullymongKills,
        FirstHourChallengeKind::BanditKills,
        FirstHourChallengeKind::LootContainersOpened,
        FirstHourChallengeKind::SecondWinds,
        FirstHourChallengeKind::CriticalHits,
        FirstHourChallengeKind::IncendiaryDamage,
        FirstHourChallengeKind::ExplosiveDamage,
        FirstHourChallengeKind::VehicleRoadkills,
    ];

    /// Stable machine identifier for this first-hour challenge hook.
    pub const fn id(self) -> &'static str {
        match self {
            FirstHourChallengeKind::PistolKills => "fh_pistol_kills",
            FirstHourChallengeKind::BullymongKills => "fh_bullymong_kills",
            FirstHourChallengeKind::BanditKills => "fh_bandit_kills",
            FirstHourChallengeKind::LootContainersOpened => "fh_loot_containers_opened",
            FirstHourChallengeKind::SecondWinds => "fh_second_winds",
            FirstHourChallengeKind::CriticalHits => "fh_critical_hits",
            FirstHourChallengeKind::IncendiaryDamage => "fh_incendiary_damage",
            FirstHourChallengeKind::ExplosiveDamage => "fh_explosive_damage",
            FirstHourChallengeKind::VehicleRoadkills => "fh_vehicle_roadkills",
        }
    }

    /// Own-words display title (`UNVERIFIED` host placeholder).
    pub const fn title(self) -> &'static str {
        match self {
            FirstHourChallengeKind::PistolKills => "Pistol Kills",
            FirstHourChallengeKind::BullymongKills => "Bullymong Hunter",
            FirstHourChallengeKind::BanditKills => "Bandit Takedowns",
            FirstHourChallengeKind::LootContainersOpened => "Container Scavenger",
            FirstHourChallengeKind::SecondWinds => "Second Winds",
            FirstHourChallengeKind::CriticalHits => "Critical Hits",
            FirstHourChallengeKind::IncendiaryDamage => "Incendiary Damage",
            FirstHourChallengeKind::ExplosiveDamage => "Explosive Damage",
            FirstHourChallengeKind::VehicleRoadkills => "Roadkill",
        }
    }

    /// Own-words category header for grouping inside the Challenges list (`UNVERIFIED`).
    pub const fn category(self) -> &'static str {
        match self {
            FirstHourChallengeKind::PistolKills => "Weapons",
            FirstHourChallengeKind::BullymongKills => "Enemies",
            FirstHourChallengeKind::BanditKills => "Enemies",
            FirstHourChallengeKind::LootContainersOpened => "Loot",
            FirstHourChallengeKind::SecondWinds => "Combat",
            FirstHourChallengeKind::CriticalHits => "Combat",
            FirstHourChallengeKind::IncendiaryDamage => "Elemental",
            FirstHourChallengeKind::ExplosiveDamage => "Elemental",
            FirstHourChallengeKind::VehicleRoadkills => "Vehicles",
        }
    }

    /// Own-words summary text (`UNVERIFIED` host placeholder, zero game text).
    pub const fn description(self) -> &'static str {
        match self {
            FirstHourChallengeKind::PistolKills => "Eliminate enemies with pistols.",
            FirstHourChallengeKind::BullymongKills => "Hunt and defeat Bullymong creatures.",
            FirstHourChallengeKind::BanditKills => "Eliminate bandit raiders and marauders.",
            FirstHourChallengeKind::LootContainersOpened => {
                "Open loot chests, lockers, piles, and supply crates."
            }
            FirstHourChallengeKind::SecondWinds => {
                "Earn Second Winds by defeating an enemy while in Fight For Your Life."
            }
            FirstHourChallengeKind::CriticalHits => {
                "Land critical hits against hostile targets."
            }
            FirstHourChallengeKind::IncendiaryDamage => {
                "Deal fire and burn damage to enemies."
            }
            FirstHourChallengeKind::ExplosiveDamage => {
                "Deal explosive damage with grenades, rockets, or barrels."
            }
            FirstHourChallengeKind::VehicleRoadkills => {
                "Run over enemies with a vehicle in Three Horns Divide and beyond."
            }
        }
    }

    /// Monotonically increasing 5-tier rank thresholds (`UNVERIFIED` first-hour tuning).
    pub const fn default_tier_thresholds(self) -> [u32; CHALLENGE_TIER_COUNT] {
        match self {
            FirstHourChallengeKind::PistolKills => [10, 25, 75, 150, 300],
            FirstHourChallengeKind::BullymongKills => [5, 15, 40, 100, 250],
            FirstHourChallengeKind::BanditKills => [10, 30, 80, 200, 500],
            FirstHourChallengeKind::LootContainersOpened => [5, 15, 40, 100, 250],
            FirstHourChallengeKind::SecondWinds => [1, 5, 15, 35, 75],
            FirstHourChallengeKind::CriticalHits => [10, 40, 120, 300, 750],
            FirstHourChallengeKind::IncendiaryDamage => [100, 500, 2_000, 8_000, 25_000],
            FirstHourChallengeKind::ExplosiveDamage => [100, 500, 2_000, 8_000, 25_000],
            FirstHourChallengeKind::VehicleRoadkills => [1, 5, 15, 40, 100],
        }
    }
}

/// The 14 Borderlands 2 Badass Rank Bonus Stats in canonical order matching
/// [`DEFAULT_BADASS_BONUS_STAT_NAMES`] (`UNVERIFIED` host redemption model).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BadassBonusStat {
    MaximumHealth,
    ShieldCapacity,
    ShieldRechargeDelay,
    ShieldRechargeRate,
    MeleeDamage,
    GrenadeDamage,
    GunAccuracy,
    GunDamage,
    FireRate,
    RecoilReduction,
    ReloadSpeed,
    ElementalEffectChance,
    ElementalEffectDamage,
    CriticalHitDamage,
}

impl BadassBonusStat {
    /// All 14 Badass Bonus Stats in canonical order.
    pub const ALL: [BadassBonusStat; 14] = [
        BadassBonusStat::MaximumHealth,
        BadassBonusStat::ShieldCapacity,
        BadassBonusStat::ShieldRechargeDelay,
        BadassBonusStat::ShieldRechargeRate,
        BadassBonusStat::MeleeDamage,
        BadassBonusStat::GrenadeDamage,
        BadassBonusStat::GunAccuracy,
        BadassBonusStat::GunDamage,
        BadassBonusStat::FireRate,
        BadassBonusStat::RecoilReduction,
        BadassBonusStat::ReloadSpeed,
        BadassBonusStat::ElementalEffectChance,
        BadassBonusStat::ElementalEffectDamage,
        BadassBonusStat::CriticalHitDamage,
    ];

    /// Zero-based index `0..14` into [`DEFAULT_BADASS_BONUS_STAT_NAMES`].
    pub const fn index(self) -> usize {
        match self {
            BadassBonusStat::MaximumHealth => 0,
            BadassBonusStat::ShieldCapacity => 1,
            BadassBonusStat::ShieldRechargeDelay => 2,
            BadassBonusStat::ShieldRechargeRate => 3,
            BadassBonusStat::MeleeDamage => 4,
            BadassBonusStat::GrenadeDamage => 5,
            BadassBonusStat::GunAccuracy => 6,
            BadassBonusStat::GunDamage => 7,
            BadassBonusStat::FireRate => 8,
            BadassBonusStat::RecoilReduction => 9,
            BadassBonusStat::ReloadSpeed => 10,
            BadassBonusStat::ElementalEffectChance => 11,
            BadassBonusStat::ElementalEffectDamage => 12,
            BadassBonusStat::CriticalHitDamage => 13,
        }
    }

    /// Converts a zero-based index `0..14` back to a [`BadassBonusStat`].
    pub const fn from_index(idx: usize) -> Option<Self> {
        if idx < Self::ALL.len() {
            Some(Self::ALL[idx])
        } else {
            None
        }
    }

    /// Canonical display name matching [`DEFAULT_BADASS_BONUS_STAT_NAMES`].
    pub const fn name(self) -> &'static str {
        DEFAULT_BADASS_BONUS_STAT_NAMES[self.index()]
    }

    /// True for stats displayed as a negative percentage reduction in BL2's Badass Rank panel
    /// (`ShieldRechargeDelay` -> `-X.X%`; `RecoilReduction`, `GunAccuracy`, and
    /// `ElementalEffectDamage` display as `+X.X%`; `UNVERIFIED` host convention).
    pub const fn is_reduction_stat(self) -> bool {
        matches!(self, BadassBonusStat::ShieldRechargeDelay)
    }

    /// Resolves a canonical display name from [`DEFAULT_BADASS_BONUS_STAT_NAMES`] back to a
    /// [`BadassBonusStat`] (case-insensitive, trimmed; `UNVERIFIED`).
    pub fn from_display_name(name: &str) -> Option<Self> {
        let trimmed = name.trim();
        Self::ALL
            .into_iter()
            .find(|stat| stat.name().eq_ignore_ascii_case(trimmed))
    }

    /// Maps all 14 Badass Bonus entries onto [`crate::loadout::BadassStat`] (`UNVERIFIED`).
    pub const fn to_loadout_stat(self) -> Option<crate::loadout::BadassStat> {
        match self {
            BadassBonusStat::MaximumHealth => Some(crate::loadout::BadassStat::MaxHealth),
            BadassBonusStat::ShieldCapacity => Some(crate::loadout::BadassStat::ShieldCapacity),
            BadassBonusStat::ShieldRechargeDelay => {
                Some(crate::loadout::BadassStat::ShieldRechargeDelay)
            }
            BadassBonusStat::ShieldRechargeRate => {
                Some(crate::loadout::BadassStat::ShieldRechargeRate)
            }
            BadassBonusStat::MeleeDamage => Some(crate::loadout::BadassStat::MeleeDamage),
            BadassBonusStat::GrenadeDamage => Some(crate::loadout::BadassStat::GrenadeDamage),
            BadassBonusStat::GunAccuracy => Some(crate::loadout::BadassStat::GunAccuracy),
            BadassBonusStat::GunDamage => Some(crate::loadout::BadassStat::GunDamage),
            BadassBonusStat::FireRate => Some(crate::loadout::BadassStat::FireRate),
            BadassBonusStat::RecoilReduction => Some(crate::loadout::BadassStat::RecoilReduction),
            BadassBonusStat::ReloadSpeed => Some(crate::loadout::BadassStat::ReloadSpeed),
            BadassBonusStat::ElementalEffectChance => {
                Some(crate::loadout::BadassStat::ElementalEffectChance)
            }
            BadassBonusStat::ElementalEffectDamage => {
                Some(crate::loadout::BadassStat::ElementalEffectDamage)
            }
            BadassBonusStat::CriticalHitDamage => {
                Some(crate::loadout::BadassStat::CriticalDamage)
            }
        }
    }

    /// Converts any of the 14 [`crate::loadout::BadassStat`] entries into its canonical
    /// [`BadassBonusStat`].
    pub const fn from_loadout_stat(stat: crate::loadout::BadassStat) -> Self {
        match stat {
            crate::loadout::BadassStat::GunDamage => BadassBonusStat::GunDamage,
            crate::loadout::BadassStat::FireRate => BadassBonusStat::FireRate,
            crate::loadout::BadassStat::ReloadSpeed => BadassBonusStat::ReloadSpeed,
            crate::loadout::BadassStat::ShieldCapacity => BadassBonusStat::ShieldCapacity,
            crate::loadout::BadassStat::ShieldRechargeRate => BadassBonusStat::ShieldRechargeRate,
            crate::loadout::BadassStat::MaxHealth => BadassBonusStat::MaximumHealth,
            crate::loadout::BadassStat::ElementalEffectChance => {
                BadassBonusStat::ElementalEffectChance
            }
            crate::loadout::BadassStat::MeleeDamage => BadassBonusStat::MeleeDamage,
            crate::loadout::BadassStat::GrenadeDamage => BadassBonusStat::GrenadeDamage,
            crate::loadout::BadassStat::CriticalDamage => BadassBonusStat::CriticalHitDamage,
            crate::loadout::BadassStat::ShieldRechargeDelay => BadassBonusStat::ShieldRechargeDelay,
            crate::loadout::BadassStat::GunAccuracy => BadassBonusStat::GunAccuracy,
            crate::loadout::BadassStat::RecoilReduction => BadassBonusStat::RecoilReduction,
            crate::loadout::BadassStat::ElementalEffectDamage => {
                BadassBonusStat::ElementalEffectDamage
            }
        }
    }
}

/// Alias for [`BadassBonusStat`] used by the 5-choice Badass Token redemption UI flow (`UNVERIFIED`).
pub type BadassStat = BadassBonusStat;

/// Smooth power-curve scale factor and exponent (`5.0 * n^1.8`) governing cumulative Badass Rank
/// milestones required for each Badass Token (`UNVERIFIED` stand-in matching BL2's `n^1.8` growth).
pub const BADASS_TOKEN_POWER_SCALE: f64 = 5.0;
pub const BADASS_TOKEN_POWER_EXPONENT: f64 = 1.8;

/// Number of deterministic stat choices presented per Badass Token redemption offer (`UNVERIFIED`).
pub const BADASS_REDEEM_CHOICE_COUNT: usize = 5;

fn badass_rank_threshold_raw_f64(token_number: u32) -> f64 {
    if token_number == 0 {
        return 0.0;
    }
    let raw = BADASS_TOKEN_POWER_SCALE
        * ow_core::num::pow_f64(f64::from(token_number), BADASS_TOKEN_POWER_EXPONENT);
    if raw.is_finite() {
        raw.round()
    } else {
        f64::INFINITY
    }
}

/// Computes the cumulative Badass Rank threshold required to earn `token_number` (`1`-based)
/// using BL2's smooth power-curve progression (`round(5.0 * n^1.8)` via `ow_core::num::pow_f64`,
/// giving token 1 -> 5, token 2 -> 17, token 3 -> 36, token 4 -> 61, token 5 -> 91; `UNVERIFIED`).
pub fn badass_rank_threshold_for_token(token_number: u32) -> u32 {
    if token_number == 0 {
        return 0;
    }
    let raw = badass_rank_threshold_raw_f64(token_number);
    if !raw.is_finite() || raw >= f64::from(u32::MAX) {
        u32::MAX
    } else if raw <= 0.0 {
        0
    } else {
        raw as u32
    }
}

/// Computes total lifetime Badass Tokens earned for `badass_rank` via deterministic binary search
/// matching [`badass_rank_threshold_for_token`] (`UNVERIFIED`, overflow-safe O(log N)).
pub fn badass_tokens_earned_for_rank(badass_rank: u32) -> u32 {
    let target = f64::from(badass_rank);
    if target < badass_rank_threshold_raw_f64(1) {
        return 0;
    }
    let mut lo: u32 = 1;
    let mut hi: u32 = 100_000;
    while lo < hi {
        let mid = lo + (hi - lo + 1) / 2;
        if badass_rank_threshold_raw_f64(mid) <= target {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    lo
}

/// Returns the cumulative Badass Rank milestone required to earn the next Badass Token after
/// `badass_rank` (`UNVERIFIED`, saturating/overflow-safe).
pub fn next_badass_token_threshold(badass_rank: u32) -> u32 {
    let earned = badass_tokens_earned_for_rank(badass_rank);
    badass_rank_threshold_for_token(earned.saturating_add(1))
}

/// Returns the remaining Badass Rank points needed to earn the next Badass Token from
/// `badass_rank` (`UNVERIFIED`, saturating/overflow-safe).
pub fn rank_points_to_next_token(badass_rank: u32) -> u32 {
    next_badass_token_threshold(badass_rank).saturating_sub(badass_rank)
}

/// Normalized Tier 1–5 progress bar snapshot for the ECHO Badass Rank & Challenges tab
/// (`UNVERIFIED` host helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChallengeTierProgress {
    /// 1-based active tier (`1..=5`, remains `5` once completed).
    pub tier: u8,
    /// Progress clamped into `0..=target`.
    pub current: u32,
    /// Target goal for this tier (`>= 1`).
    pub target: u32,
    /// Normalized fill ratio strictly finite and clamped to `0.0..=1.0`.
    pub ratio_01: f64,
    /// Badass Rank reward points earned when this tier completes (`0` once completed).
    pub next_bar_reward: u32,
}

impl ChallengeTierProgress {
    /// Computes the active tier progress bar snapshot for `challenge` (`UNVERIFIED`).
    pub fn from_challenge(challenge: &TrackedChallenge) -> Self {
        let completed = challenge.is_completed();
        let tier = if completed {
            CHALLENGE_TIER_COUNT as u8
        } else {
            challenge
                .completed_tiers
                .saturating_add(1)
                .min(CHALLENGE_TIER_COUNT as u8)
        };
        let target = challenge.current_goal().max(1);
        let current = if completed {
            target
        } else {
            challenge.progress.min(target)
        };
        let ratio_01 = if completed {
            1.0
        } else {
            let raw = f64::from(current) / f64::from(target);
            if raw.is_finite() {
                raw.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        Self {
            tier,
            current,
            target,
            ratio_01,
            next_bar_reward: challenge.current_reward_points(),
        }
    }

    /// Computes a [`ChallengeTierProgress`] snapshot from a UI [`ChallengeRowView`] (`UNVERIFIED`).
    pub fn from_row_view(row: &ChallengeRowView) -> Self {
        let max_tiers = row.max_tiers.max(1).min(CHALLENGE_TIER_COUNT as u8);
        let tier = if row.completed {
            max_tiers
        } else {
            row.current_tier.saturating_add(1).min(max_tiers)
        };
        let target = row.goal.max(1);
        let current = if row.completed {
            target
        } else {
            row.progress.min(target)
        };
        let ratio_01 = if row.completed {
            1.0
        } else {
            let raw = f64::from(current) / f64::from(target);
            if raw.is_finite() {
                raw.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        Self {
            tier,
            current,
            target,
            ratio_01,
            next_bar_reward: if row.completed { 0 } else { row.reward_points },
        }
    }

    /// Integer percentage (`0..=100`) matching [`Self::current`] / [`Self::target`].
    pub const fn percent_u32(&self) -> u32 {
        let target = if self.target == 0 { 1 } else { self.target };
        let current = if self.current > target {
            target
        } else {
            self.current
        };
        ((current as u64 * 100) / target as u64) as u32
    }

    /// Renders a fixed-width ASCII progress bar (`[####----]`) safe for logs/diagnostics (`UNVERIFIED`).
    pub fn format_bar_ascii(&self, width: usize) -> String {
        let w = width.clamp(1, 64);
        let safe_ratio = if self.ratio_01.is_finite() {
            self.ratio_01.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let filled = ((safe_ratio * (w as f64)).round() as usize).min(w);
        let mut out = String::with_capacity(w + 2);
        out.push('[');
        for i in 0..w {
            out.push(if i < filled { '#' } else { '-' });
        }
        out.push(']');
        out
    }
}

/// Computes deterministic diminishing-returns bonus percentage (in integer tenths, e.g. `10` =
/// `+1.0%`) for `redemptions` Badass Tokens spent on a single stat (`UNVERIFIED`, O(1),
/// strictly non-decreasing, overflow-safe, capped at [`MAX_BADASS_STAT_BONUS_TENTHS`]).
pub const fn badass_bonus_tenths_for_redemptions(redemptions: u32) -> i32 {
    // Diminishing step bands: (tokens in band, tenths gained per token).
    const BANDS: [(u32, u32); 9] = [
        (1, 10),  // #1:       +1.0%
        (2, 9),   // #2..=3:   +0.9%
        (3, 8),   // #4..=6:   +0.8%
        (4, 7),   // #7..=10:  +0.7%
        (5, 6),   // #11..=15: +0.6%
        (7, 5),   // #16..=22: +0.5%
        (10, 4),  // #23..=32: +0.4%
        (16, 3),  // #33..=48: +0.3%
        (27, 2),  // #49..=75: +0.2%
    ];
    let mut rem = redemptions;
    let mut total: u64 = 0;
    let mut idx = 0;
    while idx < BANDS.len() && rem > 0 {
        let (cap, per_token) = BANDS[idx];
        let take = if rem < cap { rem } else { cap };
        total += (take as u64) * (per_token as u64);
        rem -= take;
        idx += 1;
    }
    if rem > 0 {
        // #76+: +0.1% per token up to the safety cap.
        total += rem as u64;
    }
    if total > MAX_BADASS_STAT_BONUS_TENTHS as u64 {
        MAX_BADASS_STAT_BONUS_TENTHS
    } else {
        total as i32
    }
}

/// Converts a raw floating-point bonus percentage into clamped integer tenths, sanitizing `NaN`
/// and `Inf` cleanly to `0` (`UNVERIFIED` NaN/overflow guard).
pub fn sanitize_bonus_percent_to_tenths(percent: f64) -> i32 {
    if !percent.is_finite() {
        return 0;
    }
    let scaled = (percent * 10.0).round();
    if !scaled.is_finite() {
        return 0;
    }
    let limit = f64::from(MAX_BADASS_STAT_BONUS_TENTHS);
    scaled.clamp(-limit, limit) as i32
}

/// Result returned when recording progress on a [`TrackedChallenge`] (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChallengeProgressUpdate {
    pub challenge_id: String,
    pub tiers_unlocked: u8,
    pub rank_points_earned: u32,
    pub new_tier: u8,
    pub completed: bool,
}

/// One 5-tier tracked vertical-slice or area challenge (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackedChallenge {
    pub id: String,
    pub title: String,
    pub category: String,
    pub description: String,
    pub tier_thresholds: [u32; CHALLENGE_TIER_COUNT],
    pub tier_rewards: [u32; CHALLENGE_TIER_COUNT],
    pub progress: u32,
    pub completed_tiers: u8,
}

impl TrackedChallenge {
    /// Creates a new 5-tier tracked challenge, sanitizing thresholds so each tier goal is `>= 1`
    /// and monotonically non-decreasing (`UNVERIFIED`).
    pub fn new(
        id: impl Into<String>,
        title: impl Into<String>,
        category: impl Into<String>,
        description: impl Into<String>,
        mut tier_thresholds: [u32; CHALLENGE_TIER_COUNT],
        tier_rewards: [u32; CHALLENGE_TIER_COUNT],
    ) -> Self {
        let mut floor = 1u32;
        for threshold in &mut tier_thresholds {
            if *threshold < floor {
                *threshold = floor;
            }
            floor = *threshold;
        }
        Self {
            id: id.into(),
            title: title.into(),
            category: category.into(),
            description: description.into(),
            tier_thresholds,
            tier_rewards,
            progress: 0,
            completed_tiers: 0,
        }
    }

    /// Creates a tracked challenge from one of the built-in [`VerticalSliceChallengeKind`] hooks.
    pub fn from_kind(kind: VerticalSliceChallengeKind) -> Self {
        Self::new(
            kind.id(),
            kind.title(),
            kind.category(),
            kind.description(),
            kind.default_tier_thresholds(),
            DEFAULT_TIER_REWARD_POINTS,
        )
    }

    /// Creates a tracked challenge from one of the built-in [`FirstHourChallengeKind`] hooks.
    pub fn from_first_hour_kind(kind: FirstHourChallengeKind) -> Self {
        Self::new(
            kind.id(),
            kind.title(),
            kind.category(),
            kind.description(),
            kind.default_tier_thresholds(),
            DEFAULT_TIER_REWARD_POINTS,
        )
    }

    /// Creates a 5-tier [`TrackedChallenge`] from a runtime-extracted `Startup.upk`
    /// [`ow_assets::challenges::ExtractedChallengeDef`] (padding missing tiers cleanly with the
    /// last goal and `0` reward points when a definition defines fewer than 5 tiers; `UNVERIFIED`).
    pub fn from_extracted_def(def: &ow_assets::challenges::ExtractedChallengeDef) -> Self {
        let mut thresholds = [1u32; CHALLENGE_TIER_COUNT];
        let mut rewards = [0u32; CHALLENGE_TIER_COUNT];
        let mut last_goal = 1u32;
        for idx in 0..CHALLENGE_TIER_COUNT {
            if let Some(level) = def.levels.get(idx) {
                let goal = level.goal_value.max(last_goal);
                thresholds[idx] = goal;
                rewards[idx] = level.reward_points;
                last_goal = goal;
            } else {
                thresholds[idx] = last_goal;
                rewards[idx] = 0;
            }
        }
        let id = if def.object_path.trim().is_empty() {
            def.name.clone()
        } else {
            def.object_path.clone()
        };
        Self::new(
            id,
            def.name.clone(),
            def.category.clone(),
            def.description.clone(),
            thresholds,
            rewards,
        )
    }

    /// True once all 5 tiers have been completed.
    pub const fn is_completed(&self) -> bool {
        (self.completed_tiers as usize) >= CHALLENGE_TIER_COUNT
    }

    /// Goal value for the next incomplete tier (or Tier 5's threshold once completed).
    pub const fn current_goal(&self) -> u32 {
        let idx = self.completed_tiers as usize;
        if idx < CHALLENGE_TIER_COUNT {
            self.tier_thresholds[idx]
        } else {
            self.tier_thresholds[CHALLENGE_TIER_COUNT - 1]
        }
    }

    /// Badass Rank reward points for the next incomplete tier (`0` once all 5 tiers are complete).
    pub const fn current_reward_points(&self) -> u32 {
        let idx = self.completed_tiers as usize;
        if idx < CHALLENGE_TIER_COUNT {
            self.tier_rewards[idx]
        } else {
            0
        }
    }

    /// Saturating-adds `delta` to `self.progress`, unlocks every newly crossed tier up to Tier 5,
    /// and returns the resulting [`ChallengeProgressUpdate`].
    pub fn add_progress(&mut self, delta: u32) -> ChallengeProgressUpdate {
        self.progress = self.progress.saturating_add(delta);
        let mut tiers_unlocked = 0u8;
        let mut rank_points_earned = 0u32;
        while (self.completed_tiers as usize) < CHALLENGE_TIER_COUNT {
            let idx = self.completed_tiers as usize;
            if self.progress >= self.tier_thresholds[idx] {
                self.completed_tiers = self.completed_tiers.saturating_add(1);
                tiers_unlocked = tiers_unlocked.saturating_add(1);
                rank_points_earned = rank_points_earned.saturating_add(self.tier_rewards[idx]);
            } else {
                break;
            }
        }
        ChallengeProgressUpdate {
            challenge_id: self.id.clone(),
            tiers_unlocked,
            rank_points_earned,
            new_tier: self.completed_tiers,
            completed: self.is_completed(),
        }
    }

    /// Projects this tracked challenge into a [`ChallengeRowView`] for [`Bl2ChallengesDriver`].
    pub fn to_row_view(&self) -> ChallengeRowView {
        let goal = self.current_goal().max(1);
        let completed = self.is_completed();
        ChallengeRowView {
            title: self.title.clone(),
            category: self.category.clone(),
            description: self.description.clone(),
            current_tier: self.completed_tiers,
            max_tiers: CHALLENGE_TIER_COUNT as u8,
            progress: if completed { goal } else { self.progress.min(goal) },
            goal,
            reward_points: self.current_reward_points(),
            completed,
        }
    }

    /// Returns the active [`ChallengeTierProgress`] bar snapshot for this challenge (`UNVERIFIED`).
    pub fn tier_progress(&self) -> ChallengeTierProgress {
        ChallengeTierProgress::from_challenge(self)
    }

    /// Returns per-tier [`ChallengeTierProgress`] snapshots for all 5 challenge tiers (`UNVERIFIED`).
    pub fn all_tiers_progress(&self) -> [ChallengeTierProgress; CHALLENGE_TIER_COUNT] {
        let mut bars = [ChallengeTierProgress {
            tier: 1,
            current: 0,
            target: 1,
            ratio_01: 0.0,
            next_bar_reward: 0,
        }; CHALLENGE_TIER_COUNT];
        for (idx, slot) in bars.iter_mut().enumerate() {
            let target = self.tier_thresholds[idx].max(1);
            let current = self.progress.min(target);
            let done = idx < self.completed_tiers as usize || current >= target;
            let ratio_01 = if done {
                1.0
            } else {
                let raw = f64::from(current) / f64::from(target);
                if raw.is_finite() {
                    raw.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            };
            *slot = ChallengeTierProgress {
                tier: (idx + 1) as u8,
                current: if done { target } else { current },
                target,
                ratio_01,
                next_bar_reward: if done { 0 } else { self.tier_rewards[idx] },
            };
        }
        bars
    }
}

/// Result returned when redeeming one Badass Token into a [`BadassBonusStat`] (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadassTokenRedemption {
    pub stat: BadassBonusStat,
    pub delta_tenths: i32,
    pub new_total_tenths: i32,
    pub tokens_remaining: u32,
}

/// One candidate stat choice displayed inside the 5-choice Badass Token redemption modal
/// (`UNVERIFIED` host UI model).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadassRedeemOffer {
    pub stat: BadassStat,
    pub current_bonus_tenths: i32,
    pub delta_tenths: i32,
    pub next_bonus_tenths: i32,
}

/// Interactive 5-choice Badass Token redemption modal UI state (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BadassTokenRedeemModal {
    pub open: bool,
    pub choices: Vec<BadassRedeemOffer>,
    pub selected_index: usize,
}

impl BadassTokenRedeemModal {
    /// Currently highlighted stat offer while the modal is open.
    pub fn selected_offer(&self) -> Option<&BadassRedeemOffer> {
        if !self.open {
            return None;
        }
        self.choices.get(self.selected_index)
    }

    /// Formats the 5-choice redemption offer as Flash-escaped `$WillowBody` HTML (`UNVERIFIED`).
    pub fn format_flash_html(&self) -> String {
        if !self.open || self.choices.is_empty() {
            return String::new();
        }
        let mut lines = Vec::with_capacity(self.choices.len() + 1);
        lines.push("<font color=\"#FFD100\"><b>REDEEM BADASS TOKEN</b></font>".to_string());
        for (idx, offer) in self.choices.iter().enumerate() {
            let selected = idx == self.selected_index;
            let prefix = if selected { "&gt; " } else { "  " };
            let color = if selected { "#FFD100" } else { COLOR_ENABLED_TEXT };
            let cur = format_stat_bonus_tenths(offer.stat, offer.current_bonus_tenths);
            let delta = format_stat_bonus_tenths(offer.stat, offer.delta_tenths);
            let next = format_stat_bonus_tenths(offer.stat, offer.next_bonus_tenths);
            lines.push(format!(
                "<font color=\"{color}\">{prefix}[{}] {} ({} -&gt; {}, {})</font>",
                idx + 1,
                escape_flash_html(offer.stat.name()),
                escape_flash_html(&cur),
                escape_flash_html(&next),
                escape_flash_html(&delta),
            ));
        }
        format!(
            "<textformat leading=\"-1\"><font face=\"$WillowBody\" size=\"14\">{}</font></textformat>",
            lines.join("\n")
        )
    }
}

/// Deterministic vertical-slice Challenge & Badass Rank tracker producing [`BadassRankTabView`]
/// snapshots for [`Bl2ChallengesDriver`] (`UNVERIFIED`, overflow-safe, zero game payloads).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChallengeTracker {
    area_name: String,
    badass_rank: u32,
    tokens_earned_total: u32,
    tokens_spent_total: u32,
    bonus_stats_enabled: bool,
    stat_redeem_counts: [u32; 14],
    challenges: Vec<TrackedChallenge>,
    redeem_modal: BadassTokenRedeemModal,
}

impl Default for ChallengeTracker {
    fn default() -> Self {
        Self::new_vertical_slice("")
    }
}

impl ChallengeTracker {
    /// Creates a tracker pre-seeded with the 6 built-in [`VerticalSliceChallengeKind`] hooks
    /// (`ElementalKills`, `CriticalHits`, `PhaselockKills`, `LootChestsOpened`,
    /// `VendingPurchases`, `MapDiscovery`; `UNVERIFIED`).
    pub fn new_vertical_slice(area_name: impl Into<String>) -> Self {
        let challenges = VerticalSliceChallengeKind::ALL
            .into_iter()
            .map(TrackedChallenge::from_kind)
            .collect();
        Self {
            area_name: area_name.into().trim().to_string(),
            badass_rank: 0,
            tokens_earned_total: 0,
            tokens_spent_total: 0,
            bonus_stats_enabled: true,
            stat_redeem_counts: [0; 14],
            challenges,
            redeem_modal: BadassTokenRedeemModal::default(),
        }
    }

    /// Creates a tracker pre-seeded with the 9 iconic [`FirstHourChallengeKind`] hooks
    /// (`PistolKills`, `BullymongKills`, `BanditKills`, `LootContainersOpened`, `SecondWinds`,
    /// `CriticalHits`, `IncendiaryDamage`, `ExplosiveDamage`, `VehicleRoadkills`; `UNVERIFIED`).
    pub fn new_first_hour(area_name: impl Into<String>) -> Self {
        let challenges = FirstHourChallengeKind::ALL
            .into_iter()
            .map(TrackedChallenge::from_first_hour_kind)
            .collect();
        Self {
            area_name: area_name.into().trim().to_string(),
            badass_rank: 0,
            tokens_earned_total: 0,
            tokens_spent_total: 0,
            bonus_stats_enabled: true,
            stat_redeem_counts: [0; 14],
            challenges,
            redeem_modal: BadassTokenRedeemModal::default(),
        }
    }

    /// Registers any missing [`FirstHourChallengeKind`] challenges on this tracker (`UNVERIFIED`).
    pub fn add_first_hour_challenges(&mut self) {
        for kind in FirstHourChallengeKind::ALL {
            let _ = self.add_challenge(TrackedChallenge::from_first_hour_kind(kind));
        }
    }

    /// Creates an empty tracker with no pre-seeded challenges (useful for custom/area tests).
    pub fn empty(area_name: impl Into<String>) -> Self {
        Self {
            area_name: area_name.into().trim().to_string(),
            badass_rank: 0,
            tokens_earned_total: 0,
            tokens_spent_total: 0,
            bonus_stats_enabled: true,
            stat_redeem_counts: [0; 14],
            challenges: Vec::new(),
            redeem_modal: BadassTokenRedeemModal::default(),
        }
    }

    /// Creates a tracker hydrated from runtime-extracted `Startup.upk` challenge definitions
    /// (`UNVERIFIED`).
    pub fn from_extracted_challenges(
        area_name: impl Into<String>,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) -> Self {
        let mut tracker = Self::empty(area_name);
        for def in defs {
            let _ = tracker.add_challenge(TrackedChallenge::from_extracted_def(def));
        }
        tracker
    }

    /// Area name associated with this tracker (e.g. runtime-supplied zone display name).
    pub fn area_name(&self) -> &str {
        &self.area_name
    }

    /// Updates the active area label without clearing accumulated Badass Rank or challenge progress.
    pub fn set_area_name(&mut self, area_name: impl Into<String>) {
        self.area_name = area_name.into().trim().to_string();
    }

    /// Registers a custom or area-specific [`TrackedChallenge`] (ignores duplicate `id`).
    pub fn add_challenge(&mut self, challenge: TrackedChallenge) -> bool {
        if self.challenges.iter().any(|c| c.id == challenge.id) {
            return false;
        }
        self.challenges.push(challenge);
        true
    }

    /// Records progress on one of the built-in [`VerticalSliceChallengeKind`] challenges,
    /// automatically accumulating Badass Rank and unlocking Badass Tokens on tier completions.
    pub fn record_kind_progress(
        &mut self,
        kind: VerticalSliceChallengeKind,
        delta: u32,
    ) -> Option<ChallengeProgressUpdate> {
        self.record_progress_by_id(kind.id(), delta)
    }

    /// Records progress on one of the built-in [`FirstHourChallengeKind`] challenges,
    /// automatically accumulating Badass Rank and unlocking Badass Tokens on tier completions.
    pub fn record_first_hour_progress(
        &mut self,
        kind: FirstHourChallengeKind,
        delta: u32,
    ) -> Option<ChallengeProgressUpdate> {
        self.record_progress_by_id(kind.id(), delta)
    }

    /// Records progress on the tracked challenge matching `challenge_id`, automatically
    /// accumulating Badass Rank across BL2's 5 challenge ranks (`1/5..5/5`) and minting Badass
    /// Tokens on BAR power-curve milestones (`UNVERIFIED`).
    pub fn record_challenge_progress(
        &mut self,
        challenge_id: &str,
        delta: u32,
    ) -> Option<ChallengeProgressUpdate> {
        self.record_progress_by_id(challenge_id, delta)
    }

    /// Records progress on the tracked challenge matching `challenge_id`, automatically
    /// accumulating Badass Rank and unlocking Badass Tokens on tier completions.
    pub fn record_progress_by_id(
        &mut self,
        challenge_id: &str,
        delta: u32,
    ) -> Option<ChallengeProgressUpdate> {
        let challenge = self.challenges.iter_mut().find(|c| c.id == challenge_id)?;
        let update = challenge.add_progress(delta);
        if update.rank_points_earned > 0 {
            let _ = self.award_badass_rank(update.rank_points_earned);
        }
        Some(update)
    }

    /// Saturating-adds `points` to Badass Rank and recomputes earned Badass Tokens. Returns the
    /// number of newly unlocked Badass Tokens.
    pub fn award_badass_rank(&mut self, points: u32) -> u32 {
        self.badass_rank = self.badass_rank.saturating_add(points);
        let next_earned = badass_tokens_earned_for_rank(self.badass_rank);
        let newly_earned = next_earned.saturating_sub(self.tokens_earned_total);
        if next_earned > self.tokens_earned_total {
            self.tokens_earned_total = next_earned;
        }
        newly_earned
    }

    /// Current cumulative Badass Rank.
    pub const fn badass_rank(&self) -> u32 {
        self.badass_rank
    }

    /// Unspent Badass Tokens currently available for redemption.
    pub const fn badass_tokens_available(&self) -> u32 {
        self.tokens_earned_total.saturating_sub(self.tokens_spent_total)
    }

    /// Lifetime Badass Tokens spent.
    pub const fn badass_tokens_spent(&self) -> u32 {
        self.tokens_spent_total
    }

    /// True when Badass Bonus Stats are currently enabled (`[Q]` toggle).
    pub const fn bonus_stats_enabled(&self) -> bool {
        self.bonus_stats_enabled
    }

    /// Enables or disables Badass Bonus Stats.
    pub fn set_bonus_stats_enabled(&mut self, enabled: bool) {
        self.bonus_stats_enabled = enabled;
    }

    /// Toggles Badass Bonus Stats on/off and returns the new state.
    pub fn toggle_bonus_stats(&mut self) -> bool {
        self.bonus_stats_enabled = !self.bonus_stats_enabled;
        self.bonus_stats_enabled
    }

    /// Live Badass Bonus toggle (`[Q] Toggle Bonus Stats`; clean alias for
    /// [`Self::toggle_bonus_stats`], `UNVERIFIED`).
    pub fn toggle_bonuses(&mut self) -> bool {
        self.toggle_bonus_stats()
    }

    /// Cumulative Badass Rank needed to earn the next Badass Token (`UNVERIFIED`).
    pub fn next_token_bar_threshold(&self) -> u32 {
        badass_rank_threshold_for_token(self.tokens_earned_total.saturating_add(1))
    }

    /// Progress (`0..=100`) between the previous Badass Token threshold and the next one
    /// (`UNVERIFIED`).
    pub fn progress_to_next_token_percent(&self) -> u32 {
        let prev = badass_rank_threshold_for_token(self.tokens_earned_total);
        let next = self.next_token_bar_threshold();
        if next <= prev {
            return 100;
        }
        let span = u64::from(next.saturating_sub(prev)).max(1);
        let cur = u64::from(self.badass_rank.saturating_sub(prev)).min(span);
        ((cur * 100) / span).min(100) as u32
    }

    /// Opens the deterministic 5-choice Badass Token redemption UI modal when at least 1 unspent
    /// Badass Token is available (`false` when 0 tokens remain; `UNVERIFIED`).
    pub fn open_redeem_token(&mut self) -> bool {
        if self.badass_tokens_available() == 0 {
            self.redeem_modal.open = false;
            self.redeem_modal.choices.clear();
            self.redeem_modal.selected_index = 0;
            return false;
        }
        if self.redeem_modal.open && !self.redeem_modal.choices.is_empty() {
            return true;
        }
        let stats = self.deterministic_token_choices(BADASS_REDEEM_CHOICE_COUNT);
        self.redeem_modal.choices = stats
            .into_iter()
            .map(|stat| {
                let count = self.stat_redeem_counts[stat.index()];
                let current_bonus_tenths = badass_bonus_tenths_for_redemptions(count);
                let next_bonus_tenths =
                    badass_bonus_tenths_for_redemptions(count.saturating_add(1));
                BadassRedeemOffer {
                    stat,
                    current_bonus_tenths,
                    delta_tenths: next_bonus_tenths.saturating_sub(current_bonus_tenths),
                    next_bonus_tenths,
                }
            })
            .collect();
        self.redeem_modal.selected_index = 0;
        self.redeem_modal.open = !self.redeem_modal.choices.is_empty();
        self.redeem_modal.open
    }

    /// Cancels and closes the Badass Token redemption modal without spending a token (`UNVERIFIED`).
    pub fn close_redeem_token(&mut self) -> bool {
        if !self.redeem_modal.open {
            return false;
        }
        self.redeem_modal.open = false;
        self.redeem_modal.choices.clear();
        self.redeem_modal.selected_index = 0;
        true
    }

    /// True while the 5-choice Badass Token redemption modal is open (`UNVERIFIED`).
    pub const fn is_redeem_modal_open(&self) -> bool {
        self.redeem_modal.open
    }

    /// Read-only view of the active Badass Token redemption modal state (`UNVERIFIED`).
    pub fn redeem_modal(&self) -> &BadassTokenRedeemModal {
        &self.redeem_modal
    }

    /// Active 5-choice stat offers while the redemption modal is open (empty when closed).
    pub fn redeem_choices(&self) -> &[BadassRedeemOffer] {
        &self.redeem_modal.choices
    }

    /// Zero-based selected offer index inside [`Self::redeem_choices`].
    pub const fn selected_redeem_choice(&self) -> usize {
        self.redeem_modal.selected_index
    }

    /// Selects offer `idx` (`0..choices.len()`) inside the open 5-choice Badass Token redemption
    /// modal (`false` when modal is closed or `idx` is out of range; `UNVERIFIED`).
    pub fn select_redeem_choice(&mut self, idx: usize) -> bool {
        if !self.redeem_modal.open || idx >= self.redeem_modal.choices.len() {
            return false;
        }
        self.redeem_modal.selected_index = idx;
        true
    }

    /// Moves the redemption modal highlight by `delta` (`-1` up, `+1` down), clamping cleanly to
    /// `0..choices.len()` (`UNVERIFIED`).
    pub fn move_redeem_choice(&mut self, delta: isize) -> bool {
        if !self.redeem_modal.open || self.redeem_modal.choices.is_empty() || delta == 0 {
            return false;
        }
        let max_idx = self.redeem_modal.choices.len().saturating_sub(1);
        let next = (self.redeem_modal.selected_index as isize)
            .saturating_add(delta)
            .clamp(0, max_idx as isize) as usize;
        if next == self.redeem_modal.selected_index {
            return false;
        }
        self.redeem_modal.selected_index = next;
        true
    }

    /// Confirms the highlighted choice in the open 5-choice Badass Token redemption modal,
    /// spending 1 Badass Token, boosting the chosen [`BadassStat`] via diminishing returns,
    /// closing the modal, and returning `Some(stat)` (`None` if modal is closed or no tokens
    /// remain; `UNVERIFIED`).
    pub fn confirm_redeem_choice(&mut self) -> Option<BadassStat> {
        if !self.redeem_modal.open {
            return None;
        }
        let chosen = self
            .redeem_modal
            .choices
            .get(self.redeem_modal.selected_index)
            .map(|offer| offer.stat);
        self.redeem_modal.open = false;
        self.redeem_modal.choices.clear();
        self.redeem_modal.selected_index = 0;
        let stat = chosen?;
        self.redeem_token(stat).map(|red| red.stat)
    }

    /// Number of Badass Tokens redeemed into `stat`.
    pub const fn stat_redeem_count(&self, stat: BadassBonusStat) -> u32 {
        self.stat_redeem_counts[stat.index()]
    }

    /// Stored bonus percentage in integer tenths for `stat` (ignoring `bonus_stats_enabled`).
    pub const fn raw_stat_bonus_tenths(&self, stat: BadassBonusStat) -> i32 {
        badass_bonus_tenths_for_redemptions(self.stat_redeem_counts[stat.index()])
    }

    /// Effective bonus percentage in integer tenths for `stat` (`0` when bonus stats are disabled).
    pub const fn effective_stat_bonus_tenths(&self, stat: BadassBonusStat) -> i32 {
        if self.bonus_stats_enabled {
            self.raw_stat_bonus_tenths(stat)
        } else {
            0
        }
    }

    /// Deterministically selects up to `count` distinct [`BadassBonusStat`] choices (typically `5`),
    /// prioritizing the least-redeemed stats with deterministic rotation by `tokens_spent_total`
    /// (`UNVERIFIED` host choice).
    pub fn deterministic_token_choices(&self, count: usize) -> Vec<BadassBonusStat> {
        let take = count.min(BadassBonusStat::ALL.len());
        if take == 0 {
            return Vec::new();
        }
        let rot = (self.tokens_spent_total as usize) % BadassBonusStat::ALL.len();
        let mut ranked: Vec<(u32, usize, BadassBonusStat)> = BadassBonusStat::ALL
            .iter()
            .copied()
            .map(|stat| {
                let idx = stat.index();
                let rotated_pos = (idx + BadassBonusStat::ALL.len() - rot) % BadassBonusStat::ALL.len();
                (self.stat_redeem_counts[idx], rotated_pos, stat)
            })
            .collect();
        ranked.sort_by_key(|&(redeemed, rotated_pos, _)| (redeemed, rotated_pos));
        ranked.into_iter().take(take).map(|(_, _, s)| s).collect()
    }

    /// Redeems 1 available Badass Token into `stat`, returning the deterministic bonus delta and
    /// remaining token count (`None` if no tokens are available).
    pub fn redeem_token(&mut self, stat: BadassBonusStat) -> Option<BadassTokenRedemption> {
        if self.badass_tokens_available() == 0 {
            return None;
        }
        let idx = stat.index();
        let before = badass_bonus_tenths_for_redemptions(self.stat_redeem_counts[idx]);
        self.stat_redeem_counts[idx] = self.stat_redeem_counts[idx].saturating_add(1);
        self.tokens_spent_total = self.tokens_spent_total.saturating_add(1);
        let after = badass_bonus_tenths_for_redemptions(self.stat_redeem_counts[idx]);
        Some(BadassTokenRedemption {
            stat,
            delta_tenths: after.saturating_sub(before),
            new_total_tenths: after,
            tokens_remaining: self.badass_tokens_available(),
        })
    }

    /// Slice of all tracked challenges.
    pub fn challenges(&self) -> &[TrackedChallenge] {
        &self.challenges
    }

    /// Projects this tracker's state into a [`BadassRankTabView`] suitable for
    /// [`StatusMenuTabState::set_badass_rank`] and [`Bl2ChallengesDriver`].
    pub fn to_tab_view(&self) -> BadassRankTabView {
        let stat_bonuses = BadassBonusStat::ALL
            .into_iter()
            .map(|stat| BadassStatBonusView {
                stat_name: stat.name().to_string(),
                bonus_percent_tenths: self.raw_stat_bonus_tenths(stat),
            })
            .collect();
        let challenges: Vec<ChallengeRowView> = self
            .challenges
            .iter()
            .map(TrackedChallenge::to_row_view)
            .collect();
        let challenges_completed = challenges.iter().filter(|c| c.completed).count() as u32;
        let challenges_total = challenges.len() as u32;
        BadassRankTabView {
            badass_rank: self.badass_rank,
            badass_tokens: self.badass_tokens_available(),
            bonus_stats_enabled: self.bonus_stats_enabled,
            stat_bonuses,
            challenges_completed,
            challenges_total,
            challenges,
        }
    }

    /// Pushes this tracker's [`BadassRankTabView`] snapshot into `tabs` with zero revision churn
    /// when unchanged (`UNVERIFIED`).
    pub fn sync_to_tab_state(&self, tabs: &mut StatusMenuTabState) -> bool {
        tabs.set_badass_rank(self.to_tab_view())
    }

    /// Synchronizes live Badass Rank, toggle state, and redeemed combat stat percentages into a
    /// [`crate::loadout::BadassRankProfile`] so `PlayWorld` stat recalculation picks up redeemed
    /// tokens immediately (`UNVERIFIED`).
    pub fn sync_to_badass_profile(&self, profile: &mut crate::loadout::BadassRankProfile) {
        profile.enabled = self.bonus_stats_enabled;
        profile.rank = self.badass_rank;
        for stat in BadassBonusStat::ALL {
            if let Some(combat_stat) = stat.to_loadout_stat() {
                let pct = (f64::from(self.raw_stat_bonus_tenths(stat)) / 10.0).clamp(0.0, 500.0)
                    as f32;
                *profile.tokens_spent.get_pct_mut(combat_stat) = pct;
            }
        }
    }
}

/// One visual row in the Challenges list panel (either a category divider or a challenge entry).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChallengeListRow {
    Category {
        name: String,
    },
    Challenge {
        source_index: usize,
    },
}

impl ChallengeListRow {
    /// Source index inside `BadassRankTabView::challenges` when this row is a challenge entry.
    pub const fn source_index(&self) -> Option<usize> {
        match self {
            ChallengeListRow::Challenge { source_index } => Some(*source_index),
            ChallengeListRow::Category { .. } => None,
        }
    }
}

/// Groups [`ChallengeRowView`] entries by category (preserving first-seen category order) into
/// divider + challenge rows for `challenges.challengesPanel.listPanel` (`UNVERIFIED` host layout).
pub fn build_challenge_rows(challenges: &[ChallengeRowView]) -> Vec<ChallengeListRow> {
    let mut groups: Vec<(String, Vec<usize>)> = Vec::new();
    for (idx, ch) in challenges.iter().enumerate() {
        let cat = if ch.category.trim().is_empty() {
            "General"
        } else {
            ch.category.trim()
        };
        if let Some((_, indices)) = groups
            .iter_mut()
            .find(|(existing, _)| existing.eq_ignore_ascii_case(cat))
        {
            indices.push(idx);
        } else {
            groups.push((cat.to_string(), vec![idx]));
        }
    }
    let mut rows = Vec::with_capacity(challenges.len() + groups.len());
    for (cat_name, indices) in groups {
        rows.push(ChallengeListRow::Category { name: cat_name });
        for source_index in indices {
            rows.push(ChallengeListRow::Challenge { source_index });
        }
    }
    rows
}

/// Computes the top row index of a scrolling window of `entries` rows keeping `selected` visible
/// (`UNVERIFIED` host list windowing).
pub fn challenge_window_top(
    row_count: usize,
    selected: usize,
    previous_top: usize,
    entries: usize,
) -> usize {
    if entries == 0 || row_count == 0 {
        return 0;
    }
    let max_top = row_count.saturating_sub(entries);
    let sel = selected.min(row_count.saturating_sub(1));
    let mut top = previous_top.min(max_top);
    if sel < top {
        top = sel;
    } else if sel >= top.saturating_add(entries) {
        top = sel.saturating_add(1).saturating_sub(entries);
    }
    top.min(max_top)
}

/// Computes a 0..=100 progress bar percentage for one [`ChallengeRowView`].
pub fn challenge_progress_percent(row: &ChallengeRowView) -> u32 {
    if row.completed {
        return 100;
    }
    let goal = row.goal.max(1);
    let prog = row.progress.min(goal);
    ((u64::from(prog) * 100) / u64::from(goal)).min(100) as u32
}

// ------------------------------------------------------------------------------------------------ pure formatting helpers

/// Formats a signed percentage stored in integer tenths (e.g. `15` -> `"+1.5%"`, `-20` -> `"-2.0%"`)
/// without using float formatting specifiers (`crate_edges_test.py` N6 clean).
pub fn format_bonus_tenths(tenths: i32) -> String {
    let sign = if tenths < 0 { "-" } else { "+" };
    let mag = tenths.unsigned_abs();
    let whole = mag / 10;
    let frac = mag % 10;
    format!("{sign}{whole}.{frac}%")
}

/// Formats a signed percentage for `stat` matching BL2 display conventions (`-X.X%` for
/// positive `ShieldRechargeDelay` bonus, `+X.X%` for the other 13 stats including
/// `GunAccuracy`, `RecoilReduction`, and `ElementalEffectDamage`; `UNVERIFIED`).
pub fn format_stat_bonus_tenths(stat: BadassBonusStat, tenths: i32) -> String {
    if stat.is_reduction_stat() && tenths > 0 {
        format_bonus_tenths(tenths.saturating_neg())
    } else {
        format_bonus_tenths(tenths)
    }
}

/// Formats `challenges.badassPanel.bonusStats.dispText` HTML from [`BadassRankTabView`] using
/// `$WillowBody` and `escape_flash_html`, showing all 14 standard Bonus Stat lines (`+0.0%` when
/// [`BadassRankTabView::stat_bonuses`] is empty) cleanly inside the expanded Scale-9 panel
/// (`10_real_status_badass_rank.png`, 2026-12-12; host layout tuning remains `UNVERIFIED`).
pub fn format_badass_bonus_stats_html(view: &BadassRankTabView) -> String {
    let color = if view.bonus_stats_enabled {
        COLOR_ENABLED_TEXT
    } else {
        COLOR_DISABLED_TEXT
    };
    let val_color = if view.bonus_stats_enabled {
        COLOR_ENABLED_TEXT
    } else {
        COLOR_DISABLED_TEXT
    };
    let mut lines = Vec::with_capacity(
        view.stat_bonuses
            .len()
            .max(DEFAULT_BADASS_BONUS_STAT_NAMES.len())
            + 1,
    );
    if !view.bonus_stats_enabled {
        lines.push(format!(
            "<font color=\"{COLOR_DISABLED_TEXT}\">{}</font>",
            escape_flash_html("Status: Disabled")
        ));
    }
    if view.stat_bonuses.is_empty() {
        for stat_name in DEFAULT_BADASS_BONUS_STAT_NAMES {
            lines.push(format!(
                "{} <font color=\"{val_color}\">+0.0%</font>",
                escape_flash_html(stat_name),
            ));
        }
    } else {
        for row in &view.stat_bonuses {
            let pct = match BadassBonusStat::from_display_name(&row.stat_name) {
                Some(stat) => format_stat_bonus_tenths(stat, row.bonus_percent_tenths),
                None => format_bonus_tenths(row.bonus_percent_tenths),
            };
            lines.push(format!(
                "{} <font color=\"{val_color}\">{}</font>",
                escape_flash_html(&row.stat_name),
                escape_flash_html(&pct)
            ));
        }
    }
    format!(
        "<textformat leading=\"-1\"><font face=\"$WillowBody\" size=\"14\" color=\"{color}\">{}</font></textformat>",
        lines.join("\n")
    )
}

/// Formats `challenges.challengesPanel.listPanel.header` HTML (`CHALLENGES (Category)`) in BL2's
/// condensed `$WillowCompact` (`Compacta Bd BT`) display font so it fits cleanly inside the
/// `318.75 px` header box without overflowing either panel border (confirmed on live
/// `Borderlands2.exe` `10_real_status_badass_rank.png`, 2026-12-12).
pub fn format_challenges_list_header_html(sort_label: &str) -> String {
    let label = if sort_label.trim().is_empty() {
        "Category"
    } else {
        sort_label.trim()
    };
    format!(
        "<font face=\"$WillowCompact\" size=\"26\">CHALLENGES </font><font face=\"$WillowBody\" size=\"15\">({})</font>",
        escape_flash_html(label)
    )
}

/// Returns the 1-based challenge rank displayed beside each challenge progress bar in
/// `ChallengeButton.setCurrentLevel` (`0` hides the label for single-tier / unstarted entries,
/// while multi-tier challenges show `1..=max_tiers`, matching `10_real_status_badass_rank.png`).
pub const fn challenge_display_rank(row: &ChallengeRowView) -> u8 {
    if row.current_tier > 0 {
        row.current_tier
    } else if row.max_tiers > 1 {
        1
    } else {
        0
    }
}

/// Computes the 1..=100 progress bar frame for `badassRankBar` (`UNVERIFIED` host projection).
pub fn badass_rank_bar_frame(view: &BadassRankTabView) -> u32 {
    if view.challenges_total > 0 {
        let completed = view.challenges_completed.min(view.challenges_total);
        let pct = (u64::from(completed) * 100) / u64::from(view.challenges_total);
        (pct as u32).clamp(1, 100)
    } else if view.badass_rank > 0 {
        ((view.badass_rank % 100) + 1).clamp(1, 100)
    } else {
        1
    }
}

/// Builds the footer tooltip HTML for the Badass Rank / Challenges screen, aligned to live
/// `Borderlands2.exe` `StatusMenuExGFxMovie` Frame 12 (`COLOR="#A4E8F3"`, `SIZE="15"`,
/// `LEADING="-2"`, 2026-12-11).
pub fn format_challenges_tooltip_html(view: &BadassRankTabView) -> String {
    let toggle_label = if view.bonus_stats_enabled {
        "[Q] Disable Bonus Stats"
    } else {
        "[Q] Enable Bonus Stats"
    };
    let bar = format!("[Enter] Redeem Token    {toggle_label}    [Escape] Close");
    format!(
        "<textformat leading=\"{CHALLENGES_TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"{COLOR_TOOLTIP_TEXT}\">{}</font></p></textformat>",
        escape_flash_html(&bar)
    )
}

// ------------------------------------------------------------------------------------------------ live tier progress banner & category summary (UNVERIFIED)

/// Canonical 5-tier Badass Rank reward progression (`+1 / +5 / +10 / +25 / +100`; `UNVERIFIED`
/// host display scale). Existing [`DEFAULT_TIER_REWARD_POINTS`] stays unchanged for backwards
/// compatibility with vertical-slice tests.
pub const BADASS_TIER_REWARD_SCALE: [u32; CHALLENGE_TIER_COUNT] = [1, 5, 10, 25, 100];

/// Returns the canonical BAR reward for a 1-based tier (`T1..=T5` -> `1/5/10/25/100`, otherwise
/// `0`; `UNVERIFIED`).
pub const fn badass_tier_reward_for_tier(tier_1_based: u8) -> u32 {
    match tier_1_based {
        1 => BADASS_TIER_REWARD_SCALE[0],
        2 => BADASS_TIER_REWARD_SCALE[1],
        3 => BADASS_TIER_REWARD_SCALE[2],
        4 => BADASS_TIER_REWARD_SCALE[3],
        5 => BADASS_TIER_REWARD_SCALE[4],
        _ => 0,
    }
}

/// Computes `(prev_threshold, next_threshold, ratio_01)` for the player's next Badass Token
/// milestone, strictly finite and clamped to `0.0..=1.0` against zero-span / `u32::MAX` overflow
/// (`UNVERIFIED`).
pub fn next_badass_token_progress_ratio(badass_rank: u32) -> (u32, u32, f64) {
    let earned = badass_tokens_earned_for_rank(badass_rank);
    let prev = badass_rank_threshold_for_token(earned);
    let next = badass_rank_threshold_for_token(earned.saturating_add(1));
    if next <= prev {
        return (prev, next, 1.0);
    }
    let span = f64::from(next.saturating_sub(prev));
    let done = f64::from(badass_rank.saturating_sub(prev));
    let raw = if span.is_finite() && span > 0.0 && done.is_finite() {
        done / span
    } else {
        0.0
    };
    let ratio = if raw.is_finite() {
        raw.clamp(0.0, 1.0)
    } else {
        0.0
    };
    (prev, next, ratio)
}

/// Live Badass Challenge progress banner snapshot combining active tier (`T1..T5`), `current / target`,
/// BAR reward (`+1/+5/+10/+25/+100`), and next-token threshold bar (`UNVERIFIED` host formatting).
#[derive(Debug, Clone, PartialEq)]
pub struct ChallengeProgressBannerView {
    pub title: String,
    pub category: String,
    pub tier: u8,
    pub tier_label: String,
    pub current: u32,
    pub target: u32,
    pub progress_label: String,
    pub bar_reward_points: u32,
    pub bar_reward_label: String,
    pub ratio_01: f64,
    pub percent_u32: u32,
    pub completed: bool,
    pub badass_rank: u32,
    pub next_token_prev_threshold: u32,
    pub next_token_target_threshold: u32,
    pub next_token_ratio_01: f64,
    pub points_to_next_token: u32,
    pub tokens_available: u32,
}

/// Builds a [`ChallengeProgressBannerView`] using the row's own `reward_points` when nonzero or
/// falling back to [`BADASS_TIER_REWARD_SCALE`] (`UNVERIFIED`).
pub fn build_challenge_progress_banner(
    row: &ChallengeRowView,
    badass_rank: u32,
    tokens_available: u32,
) -> ChallengeProgressBannerView {
    build_challenge_progress_banner_with_scale(row, badass_rank, tokens_available, false)
}

/// Builds a [`ChallengeProgressBannerView`], optionally overriding the displayed tier reward with
/// the canonical `+1/+5/+10/+25/+100` [`BADASS_TIER_REWARD_SCALE`] (`UNVERIFIED`).
pub fn build_challenge_progress_banner_with_scale(
    row: &ChallengeRowView,
    badass_rank: u32,
    tokens_available: u32,
    use_canonical_scale: bool,
) -> ChallengeProgressBannerView {
    let tp = ChallengeTierProgress::from_row_view(row);
    let tier = tp.tier.clamp(1, CHALLENGE_TIER_COUNT as u8);
    let bar_reward_points = if row.completed {
        0
    } else if use_canonical_scale || tp.next_bar_reward == 0 {
        badass_tier_reward_for_tier(tier)
    } else {
        tp.next_bar_reward
    };
    let bar_reward_label = if row.completed {
        "MAX".to_string()
    } else {
        format!("+{bar_reward_points} BAR")
    };
    let (next_token_prev_threshold, next_token_target_threshold, next_token_ratio_01) =
        next_badass_token_progress_ratio(badass_rank);
    let title = if row.title.trim().is_empty() {
        "Challenge".to_string()
    } else {
        row.title.trim().to_string()
    };
    let category = if row.category.trim().is_empty() {
        "General".to_string()
    } else {
        row.category.trim().to_string()
    };
    ChallengeProgressBannerView {
        title,
        category,
        tier,
        tier_label: format!("T{tier}"),
        current: tp.current,
        target: tp.target,
        progress_label: format!("{} / {}", tp.current, tp.target),
        bar_reward_points,
        bar_reward_label,
        ratio_01: if tp.ratio_01.is_finite() {
            tp.ratio_01.clamp(0.0, 1.0)
        } else {
            0.0
        },
        percent_u32: tp.percent_u32(),
        completed: row.completed,
        badass_rank,
        next_token_prev_threshold,
        next_token_target_threshold,
        next_token_ratio_01,
        points_to_next_token: next_token_target_threshold.saturating_sub(badass_rank),
        tokens_available,
    }
}

/// Formats a [`ChallengeProgressBannerView`] as concise plain text (`UNVERIFIED`).
pub fn format_challenge_progress_banner_text(banner: &ChallengeProgressBannerView) -> String {
    let token_part = if banner.tokens_available > 0 {
        format!(
            "Next Token: {} / {} ({} pts, {} ready)",
            banner.badass_rank,
            banner.next_token_target_threshold,
            banner.points_to_next_token,
            banner.tokens_available
        )
    } else {
        format!(
            "Next Token: {} / {} ({} pts)",
            banner.badass_rank, banner.next_token_target_threshold, banner.points_to_next_token
        )
    };
    format!(
        "{} [{}] {} ({}) | {token_part}",
        banner.title, banner.tier_label, banner.progress_label, banner.bar_reward_label
    )
}

/// Formats a [`ChallengeProgressBannerView`] as escaped Flash `$WillowBody` HTML (`UNVERIFIED`).
pub fn format_challenge_progress_banner_html(banner: &ChallengeProgressBannerView) -> String {
    let reward_color = if banner.completed {
        "#FFD100"
    } else {
        "#66FF77"
    };
    let bar_pct = ((if banner.ratio_01.is_finite() {
        banner.ratio_01.clamp(0.0, 1.0)
    } else {
        0.0
    }) * 100.0)
        .round() as u32;
    let token_pct = ((if banner.next_token_ratio_01.is_finite() {
        banner.next_token_ratio_01.clamp(0.0, 1.0)
    } else {
        0.0
    }) * 100.0)
        .round() as u32;
    format!(
        "<font face=\"$WillowBody\" size=\"14\" color=\"#DFFBFF\">{} <font color=\"#FFD100\">[{}]</font> {} ({bar_pct}%) <font color=\"{reward_color}\">{}</font></font>\n<font face=\"$WillowBody\" size=\"12\" color=\"#A4E8F3\">Token: {} / {} ({token_pct}%, {} pts left)</font>",
        escape_flash_html(&banner.title),
        escape_flash_html(&banner.tier_label),
        escape_flash_html(&banner.progress_label),
        escape_flash_html(&banner.bar_reward_label),
        banner.badass_rank,
        banner.next_token_target_threshold,
        banner.points_to_next_token,
    )
}

/// Aggregated completion summary for a single Challenges category (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq)]
pub struct ChallengeCategorySummary {
    pub category: String,
    pub total_challenges: usize,
    pub completed_challenges: usize,
    pub total_tiers_completed: u32,
    pub total_tiers_possible: u32,
    pub completion_ratio_01: f64,
}

impl ChallengeCategorySummary {
    /// Clamped integer completion percentage (`0..=100`).
    pub const fn percent_u32(&self) -> u32 {
        let denom = if self.total_tiers_possible == 0 {
            1
        } else {
            self.total_tiers_possible
        };
        let done = if self.total_tiers_completed > denom {
            denom
        } else {
            self.total_tiers_completed
        };
        ((done as u64 * 100) / denom as u64) as u32
    }
}

/// Summarizes [`ChallengeRowView`] entries by category in deterministic first-seen order
/// (case-insensitive grouping, overflow-safe; `UNVERIFIED`).
pub fn summarize_challenge_categories(
    challenges: &[ChallengeRowView],
) -> Vec<ChallengeCategorySummary> {
    let mut out: Vec<ChallengeCategorySummary> = Vec::new();
    for ch in challenges {
        let cat = if ch.category.trim().is_empty() {
            "General"
        } else {
            ch.category.trim()
        };
        let max_tiers = u32::from(ch.max_tiers.max(1).min(CHALLENGE_TIER_COUNT as u8));
        let done_tiers = if ch.completed {
            max_tiers
        } else {
            u32::from(ch.current_tier).min(max_tiers)
        };
        if let Some(entry) = out
            .iter_mut()
            .find(|e| e.category.eq_ignore_ascii_case(cat))
        {
            entry.total_challenges = entry.total_challenges.saturating_add(1);
            if ch.completed {
                entry.completed_challenges = entry.completed_challenges.saturating_add(1);
            }
            entry.total_tiers_completed = entry.total_tiers_completed.saturating_add(done_tiers);
            entry.total_tiers_possible = entry.total_tiers_possible.saturating_add(max_tiers);
        } else {
            out.push(ChallengeCategorySummary {
                category: cat.to_string(),
                total_challenges: 1,
                completed_challenges: usize::from(ch.completed),
                total_tiers_completed: done_tiers,
                total_tiers_possible: max_tiers,
                completion_ratio_01: 0.0,
            });
        }
    }
    for entry in &mut out {
        let raw = if entry.total_tiers_possible == 0 {
            0.0
        } else {
            f64::from(entry.total_tiers_completed) / f64::from(entry.total_tiers_possible)
        };
        entry.completion_ratio_01 = if raw.is_finite() {
            raw.clamp(0.0, 1.0)
        } else {
            0.0
        };
    }
    out
}

/// Formats category summaries as escaped Flash `$WillowBody` HTML (`UNVERIFIED`).
pub fn format_challenge_category_summary_html(summaries: &[ChallengeCategorySummary]) -> String {
    if summaries.is_empty() {
        return "<font face=\"$WillowBody\" size=\"13\" color=\"#8A929A\">No challenges tracked</font>".to_string();
    }
    let lines: Vec<String> = summaries
        .iter()
        .map(|s| {
            let pct = s.percent_u32();
            let color = if s.completed_challenges == s.total_challenges {
                "#66FF77"
            } else {
                "#DFFBFF"
            };
            format!(
                "<font color=\"{color}\">{}: {}/{} ({pct}%)</font>",
                escape_flash_html(&s.category),
                s.completed_challenges,
                s.total_challenges
            )
        })
        .collect();
    format!(
        "<textformat leading=\"-1\"><font face=\"$WillowBody\" size=\"13\">{}</font></textformat>",
        lines.join("\n")
    )
}

// ------------------------------------------------------------------------------------------------ hit-testing types

/// Interactive hit-test targets sampled via `getBounds(_root)` on the native `"challenges"` frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChallengesHitTarget {
    /// Switch to the Badass Rank sub-panel (`challenges.arrowLeft`).
    SelectBadassPanel,
    /// Switch to the Challenges list sub-panel (`challenges.arrowRight`).
    SelectChallengesPanel,
    /// Top-bar ECHO navigation tab (`header.nav1..nav5`).
    NavTab(StatusMenuTab),
    /// Header close button (`header.pcCloseButton`).
    CloseButton,
}

/// One projected `1280x720` stage-space hitbox sampled from the live `StatusMenu` `"challenges"` frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ChallengesHitRect {
    pub target: ChallengesHitTarget,
    pub screen_rect: [f32; 4],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChallengesSyncKey {
    view_hash: u64,
    active_panel: ChallengesSubPanel,
    selected_challenge: usize,
    redeem_serial: u64,
}

fn hash_badass_view(view: &BadassRankTabView) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &view.badass_rank.to_le_bytes());
    mix(&mut h, &view.badass_tokens.to_le_bytes());
    mix(&mut h, &[u8::from(view.bonus_stats_enabled)]);
    mix(&mut h, &view.challenges_completed.to_le_bytes());
    mix(&mut h, &view.challenges_total.to_le_bytes());
    for row in &view.stat_bonuses {
        mix(&mut h, row.stat_name.as_bytes());
        mix(&mut h, &[0xff]);
        mix(&mut h, &row.bonus_percent_tenths.to_le_bytes());
    }
    mix(&mut h, &[0xfe]);
    for ch in &view.challenges {
        mix(&mut h, ch.title.as_bytes());
        mix(&mut h, &[0xff]);
        mix(&mut h, ch.category.as_bytes());
        mix(&mut h, &[0xff]);
        mix(&mut h, ch.description.as_bytes());
        mix(&mut h, &[ch.current_tier, ch.max_tiers, u8::from(ch.completed)]);
        mix(&mut h, &ch.progress.to_le_bytes());
        mix(&mut h, &ch.goal.to_le_bytes());
        mix(&mut h, &ch.reward_points.to_le_bytes());
    }
    h
}

// ------------------------------------------------------------------------------------------------ Bl2ChallengesDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_StatusMenu.StatusMenu`
/// `"challenges"` frame (Tab 5: Badass Rank & Challenges) running inside [`RuffleMoviePlayer`].
pub struct Bl2ChallengesDriver {
    movie: MovieHandle,
    booted: bool,
    entered_challenges: bool,
    boot_ticks: u32,
    tilt: Menu3dTilt,
    rows: Vec<ChallengeListRow>,
    list_top: usize,
    hovered_nav_tab: Option<usize>,
    hit_rects: Vec<ChallengesHitRect>,
    redeem_modal: Option<BadassTokenRedeemModal>,
    redeem_serial: u64,
    last_sync_key: Option<ChallengesSyncKey>,
    last_panel: Option<ChallengesSubPanel>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2ChallengesDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            entered_challenges: false,
            boot_ticks: 0,
            tilt: Menu3dTilt::from_movie_pose(DEFAULT_CHALLENGES_Y_ROTATION_DEG, 640.0, 360.0),
            rows: Vec::new(),
            list_top: 0,
            hovered_nav_tab: None,
            hit_rects: Vec::new(),
            redeem_modal: None,
            redeem_serial: 0,
            last_sync_key: None,
            last_panel: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Challenges / Badass Rank driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_root.gotoAndStop("challenges")` has initialized `challenges.badassPanel` and
    /// `challenges.challengesPanel`.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Current stage-space 3D ECHO perspective tilt (`challenges._yrotation`, `_x`, `_y`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or settling before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Forces at least `frames` additional settle renders (e.g. after header hover change).
    pub fn bump_settle_frames(&mut self, frames: u8) {
        self.settle_frames_remaining = self.settle_frames_remaining.max(frames);
    }

    /// Currently projected `1280x720` stage-space hit targets sampled from `getBounds(_root)`.
    pub fn hit_rects(&self) -> &[ChallengesHitRect] {
        &self.hit_rects
    }

    /// Currently rendered visual challenge rows (grouped category dividers + challenge entries).
    pub fn rows(&self) -> &[ChallengeListRow] {
        &self.rows
    }

    /// Currently hovered header navigation tab index (`0..5`), if any.
    pub const fn hovered_nav_tab(&self) -> Option<usize> {
        self.hovered_nav_tab
    }

    /// Updates the displayed 5-choice Badass Token redemption modal state on this driver, bumping
    /// its dirty key ONLY when the modal visibility, choices, or selection actually changed
    /// (zero idle churn; `UNVERIFIED`).
    pub fn set_redeem_modal(&mut self, modal: Option<&BadassTokenRedeemModal>) -> bool {
        let next = modal.filter(|m| m.open && !m.choices.is_empty()).cloned();
        if self.redeem_modal == next {
            return false;
        }
        self.redeem_modal = next;
        self.redeem_serial = self.redeem_serial.wrapping_add(1);
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        true
    }

    /// True while a 5-choice Badass Token redemption modal is active on this driver (`UNVERIFIED`).
    pub fn is_redeem_modal_open(&self) -> bool {
        self.redeem_modal
            .as_ref()
            .is_some_and(|m| m.open && !m.choices.is_empty())
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against live projected `getBounds`
    /// targets (`header.pcCloseButton`, `header.nav1..nav5`, `challenges.arrowLeft`, `arrowRight`).
    pub fn hit_test(&self, stage_x: f32, stage_y: f32) -> Option<ChallengesHitTarget> {
        if !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        for hit in self.hit_rects.iter().rev() {
            if point_in_rect(stage_x, stage_y, hit.screen_rect) {
                return Some(hit.target);
            }
        }
        None
    }

    /// Drives header tab hover frames (`header.nav1..nav5`, skipping `BadassRank` = `nav5` which
    /// stays `"selected"`). Returns `true` if hover state changed.
    pub fn set_hovered_nav_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab_index: Option<usize>,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            return Ok(false);
        }
        let next = tab_index.filter(|&i| i < 5 && i != StatusMenuTab::BadassRank.index());
        if self.hovered_nav_tab == next {
            return Ok(false);
        }
        if let Some(prev) = self.hovered_nav_tab.take() {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", prev + 1)), "up");
        }
        if let Some(idx) = next {
            let _ = self.goto_and_stop_label(player, Some(&format!("header.nav{}", idx + 1)), "over");
            self.hovered_nav_tab = Some(idx);
        }
        self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        Ok(true)
    }

    /// Advances the `StatusMenu` movie by `delta_seconds`, completes boot if needed, and diff-pushes
    /// `tabs`. Returns `Ok(true)` once booted and synced.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync_after_advance(player, tabs)
    }

    /// Completes boot if needed and diff-pushes `tabs` after the caller has already advanced the
    /// movie once (used by [`crate::play::ui_layer::WindowedUiLayer`]).
    ///
    /// When already booted, settled (`settle_frames_remaining == 0`), and the Badass Rank view hash
    /// + active sub-panel are unchanged, issues **0 AVM1 calls**.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tabs: &StatusMenuTabState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }

        let sync_key = ChallengesSyncKey {
            view_hash: hash_badass_view(tabs.badass_rank()),
            active_panel: tabs.challenges_panel(),
            selected_challenge: tabs.challenge_selected_index(),
            redeem_serial: self.redeem_serial,
        };
        let state_changed = self.last_sync_key != Some(sync_key);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(true);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if state_changed {
            self.sync_state_inner(
                player,
                tabs.badass_rank(),
                tabs.challenges_panel(),
                tabs.challenge_selected_index(),
            )?;
            self.last_sync_key = Some(sync_key);
            self.settle_frames_remaining = self.settle_frames_remaining.max(4);
            return Ok(true);
        }

        if frame_advanced {
            self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
            if self.settle_frames_remaining == 0 {
                let _ = self.invoke_raw(player, "challenges.tweenEnd", &[AsValue::Bool(true)]);
                let _ = self.invoke_raw(
                    player,
                    "challenges.badassPanel.tweenEnd",
                    &[AsValue::Bool(true)],
                );
                let _ = self.invoke_raw(
                    player,
                    "challenges.challengesPanel.tweenEnd",
                    &[AsValue::Bool(true)],
                );
                self.update_3d_tilt(player)?;
                self.refresh_hit_targets(player)?;
            }
        }
        Ok(true)
    }

    /// Runs the bounded boot sequence for `UI_StatusMenu.StatusMenu` `"challenges"` frame
    /// (enforcing [`CHALLENGES_PREWARM_FRAMES`] so broken movies fail cleanly).
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        self.boot_ticks = self.boot_ticks.saturating_add(1);

        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            if self.boot_ticks < CHALLENGES_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu challenges movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        if !self.entered_challenges {
            // Enable Mission Log tab icon before entering Frame 12 so `header` frame 5 (`challenges`)
            // keeps `icon4` bright/enabled rather than dimming it to `"gray"`.
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "challenges")?;
            self.entered_challenges = true;
            // Wait 1 frame so Frame 12 DoAction and `ChallengeListPanel.onLoad` finish initializing.
            if self.boot_ticks < CHALLENGES_PREWARM_FRAMES {
                return Ok(false);
            }
        }

        let bp_x = self.get_number(player, "challenges.badassPanel._x")?;
        let cp_x = self.get_number(player, "challenges.challengesPanel._x")?;
        if !(bp_x.is_finite() && cp_x.is_finite()) {
            if self.boot_ticks < CHALLENGES_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu challenges frame did not initialize badassPanel/challengesPanel within boot budget"
                    .to_string(),
            ));
        }

        if self.boot_ticks < 3 {
            return Ok(false);
        }

        // Hide ring, enable Mission Log icon, highlight header.nav5 (`BadassRank`), center stage,
        // finish intro tweens, and hide transient popups.
        self.set_bool(player, "ring._visible", false)?;
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let _ = self.goto_and_stop_label(player, Some("header"), "challenges");
        for candidate in StatusMenuTab::ALL {
            let frame = if candidate == StatusMenuTab::BadassRank {
                "selected"
            } else {
                "up"
            };
            let clip = format!("header.{}", candidate.nav_clip_name());
            let _ = self.goto_and_stop_label(player, Some(&clip), frame);
        }
        let _ = self.set_string(player, "activeTab", StatusMenuTab::BadassRank.frame_label());

        if self.read_bounds_root(player, "header")?.is_some() {
            for clip in ["header", "challenges", "tooltips"] {
                let x = self.get_number(player, &format!("{clip}._x"))?;
                let y = self.get_number(player, &format!("{clip}._y"))?;
                if x.is_finite() {
                    self.set_number(player, &format!("{clip}._x"), x + STAGE_CENTER_DX)?;
                }
                if y.is_finite() {
                    self.set_number(player, &format!("{clip}._y"), y + STAGE_CENTER_DY)?;
                }
            }
        }

        let _ = self.invoke_raw(player, "challenges.challengesPanel.listPanel.init", &[]);
        let _ = self.set_bool(player, "challenges.badassPanel.minigames._visible", false);
        let _ = self.set_bool(player, "challenges.badassPanel.carrotPanel._visible", false);
        let _ = self.set_bool(player, "challenges.badassPanel.bonusMessage._visible", false);
        let _ = self.set_bool(player, "challenges.badassPanel.training._visible", false);
        let _ = self.set_bool(player, "challenges.challengesPanel.prestige._visible", false);

        let _ = self.invoke_raw(player, "challenges.tweenEnd", &[AsValue::Bool(true)]);
        let _ = self.invoke_raw(
            player,
            "challenges.badassPanel.tweenEnd",
            &[AsValue::Bool(true)],
        );
        let _ = self.invoke_raw(
            player,
            "challenges.challengesPanel.tweenEnd",
            &[AsValue::Bool(true)],
        );
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player)?;
        self.settle_frames_remaining = CHALLENGES_SETTLE_FRAMES;
        self.booted = true;
        Ok(true)
    }

    // -------------------------------------------------------------------------------------------- state sync

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        view: &BadassRankTabView,
        panel: ChallengesSubPanel,
        selected_challenge_index: usize,
    ) -> Result<(), MovieError> {
        if self.last_panel != Some(panel) {
            let _ = self.invoke_raw(
                player,
                "challenges.SetActivePanelByName",
                &[AsValue::String(panel.as_panel_name().to_string())],
            );
            self.last_panel = Some(panel);
        }

        // 1. Left panel: `challenges.badassPanel` (Rank, Tokens, Bonus Stats).
        // `badassRankTitle`, `badassRankText`, and `bonusHeader` are authored with `Compacta Bd BT`
        // (`$WillowCompact`), matching BL2's tall condensed header typography (`10_real_status_badass_rank.png`).
        self.set_html_text(
            player,
            "challenges.badassPanel.badassRankTitle",
            "<font face=\"$WillowCompact\" size=\"28\">BADASS RANK</font>",
        )?;
        self.set_html_text(
            player,
            "challenges.badassPanel.badassRankText",
            &format!("<font face=\"$WillowCompact\" size=\"38\">{}</font>", view.badass_rank),
        )?;
        let bar_frame = badass_rank_bar_frame(view);
        let _ = self.invoke_raw(
            player,
            "challenges.badassPanel.badassRankBar.gotoAndStop",
            &[AsValue::Number(f64::from(bar_frame))],
        );

        let header_color = if view.bonus_stats_enabled {
            COLOR_ENABLED_TEXT
        } else {
            COLOR_DISABLED_TEXT
        };
        // Keep `bonusHeader` concise (`"BONUS STATS"`) in `$WillowCompact` so it fits cleanly inside
        // the expanded Scale-9 `bonusStats.bkgd` frame without clipping.
        self.set_html_text(
            player,
            "challenges.badassPanel.bonusStats.bonusHeader",
            &format!(
                "<font face=\"$WillowCompact\" size=\"22\" color=\"{header_color}\">BONUS STATS</font>"
            ),
        )?;
        let stats_html = format_badass_bonus_stats_html(view);
        self.set_html_text(player, "challenges.badassPanel.bonusStats.dispText", &stats_html)?;
        self.fit_bonus_stats_panel_height(player)?;

        let tokens_text = format!(
            "<font face=\"$WillowBody\">BADASS TOKENS: {}</font>",
            view.badass_tokens
        );
        self.set_html_text(
            player,
            "challenges.badassPanel.tokens.tokensText.textbox",
            &tokens_text,
        )?;
        let redeem_text = if view.badass_tokens > 0 {
            format!("REDEEM TOKENS ({})", view.badass_tokens)
        } else {
            "NO TOKENS AVAILABLE".to_string()
        };
        let redeem_color = if view.badass_tokens > 0 {
            "#E6F2FA"
        } else {
            "#8FA8BE"
        };
        self.set_html_text(
            player,
            "challenges.badassPanel.redeemTokenButton.dispText",
            &format!(
                "<font face=\"$WillowBody\" color=\"{redeem_color}\">{}</font>",
                escape_flash_html(&redeem_text)
            ),
        )?;
        let _ = self.set_bool(
            player,
            "challenges.badassPanel.redeemTokenButton.disabled",
            view.badass_tokens == 0,
        );
        let _ = self.set_bool(player, "challenges.badassPanel.minigames._visible", false);
        let _ = self.set_bool(player, "challenges.badassPanel.carrotPanel._visible", false);
        let redeem_html = self
            .redeem_modal
            .as_ref()
            .filter(|m| m.open && !m.choices.is_empty())
            .map(BadassTokenRedeemModal::format_flash_html);
        if let Some(ref html) = redeem_html {
            let _ = self.set_bool(player, "challenges.badassPanel.bonusMessage._visible", true);
            let _ = self.set_html_text(player, "challenges.badassPanel.bonusMessage", html);
        } else {
            let _ = self.set_bool(player, "challenges.badassPanel.bonusMessage._visible", false);
        }
        let _ = self.set_bool(player, "challenges.badassPanel.training._visible", false);

        // 2. Right panel: `challenges.challengesPanel` (Challenges header, grouped list, description).
        let total_challenges = if view.challenges_total > 0 {
            view.challenges_total
        } else {
            view.challenges.len() as u32
        };
        let list_header = format_challenges_list_header_html("Category");
        let _ = self.invoke_raw(
            player,
            "challenges.challengesPanel.SetListHeader",
            &[AsValue::String(list_header)],
        );
        let list_path = "challenges.challengesPanel.listPanel";
        let _ = self.invoke_raw(
            player,
            "ClearAllEntries",
            &[AsValue::String(list_path.to_string())],
        );

        if view.challenges.is_empty() {
            self.rows.clear();
            self.list_top = 0;
            let _ = self.invoke_raw(
                player,
                "SetTextEntry",
                &[
                    AsValue::String(list_path.to_string()),
                    AsValue::Number(1.0),
                    AsValue::String(
                        "<font face=\"$WillowBody\"><b>PROGRESS OVERVIEW</b></font>".to_string(),
                    ),
                    AsValue::String("divider".to_string()),
                ],
            );
            let pct = badass_rank_bar_frame(view);
            // `ChallengeListPanel.setEntryInfo` splits non-divider entries on `'%'` into
            // `label%progressPercent%currentLevel%tracked` (`StatusMenu.swf` Export 726).
            let summary_row = format!(
                "<font face=\"$WillowBody\">Completed Challenges ({}/{})</font>%{pct}%{}%0",
                view.challenges_completed, total_challenges, view.challenges_completed
            );
            let _ = self.invoke_raw(
                player,
                "SetTextEntry",
                &[
                    AsValue::String(list_path.to_string()),
                    AsValue::Number(2.0),
                    AsValue::String(summary_row),
                    AsValue::String(
                        if total_challenges > 0 && view.challenges_completed >= total_challenges {
                            "complete".to_string()
                        } else {
                            "inprogress".to_string()
                        },
                    ),
                ],
            );
            let _ = self.invoke_raw(
                player,
                "SetMoreBars",
                &[
                    AsValue::String(format!("{list_path}.moreUp")),
                    AsValue::Bool(false),
                    AsValue::String(format!("{list_path}.moreDown")),
                    AsValue::Bool(false),
                ],
            );

            let desc_title = "<font face=\"$WillowBody\">BADASS CHALLENGES</font>".to_string();
            let desc_body = format!(
                "<font face=\"$WillowBody\">Complete challenges to earn Badass Rank and unlock permanent account stat bonuses. Currently {}/{} tracked challenges completed.</font>",
                view.challenges_completed, total_challenges
            );
            let levels_html = format!(
                "<font face=\"$WillowBody\">Rank: {}   Tokens: {}</font>",
                view.badass_rank, view.badass_tokens
            );
            let reward_hdr = "<font face=\"$WillowBody\">BONUS STATS</font>".to_string();
            let reward_body = format!(
                "<font face=\"$WillowBody\">{}</font>",
                if view.bonus_stats_enabled {
                    "Active"
                } else {
                    "Disabled"
                }
            );
            let _ = self.invoke_raw(
                player,
                "challenges.challengesPanel.SetChallengeDescription",
                &[
                    AsValue::String(desc_title),
                    AsValue::String(desc_body),
                    AsValue::String(levels_html),
                    AsValue::String(reward_hdr),
                    AsValue::String(reward_body),
                ],
            );
        } else {
            self.rows = build_challenge_rows(&view.challenges);
            let clamped_source = selected_challenge_index.min(view.challenges.len() - 1);
            let selected_row = self
                .rows
                .iter()
                .position(|r| r.source_index() == Some(clamped_source))
                .or_else(|| self.rows.iter().position(|r| r.source_index().is_some()));

            let entries = CHALLENGES_LIST_VISIBLE_ENTRIES;
            self.list_top = challenge_window_top(
                self.rows.len(),
                selected_row.unwrap_or(0),
                self.list_top,
                entries,
            );
            let visible_count = entries.min(self.rows.len().saturating_sub(self.list_top));
            for slot in 0..visible_count {
                let Some(row) = self.rows.get(self.list_top.saturating_add(slot)) else {
                    continue;
                };
                let (entry_text, entry_type) = match row {
                    ChallengeListRow::Category { name } => (
                        format!(
                            "<font face=\"$WillowBody\"><b>{}</b></font>",
                            escape_flash_html(name)
                        ),
                        "divider",
                    ),
                    ChallengeListRow::Challenge { source_index } => {
                        let Some(ch) = view.challenges.get(*source_index) else {
                            continue;
                        };
                        let pct = challenge_progress_percent(ch);
                        let rank = challenge_display_rank(ch);
                        // Escape `'%'` inside the Flash HTML title so AS2 `.split("%")` never splits titles.
                        let safe_title = escape_flash_html(&ch.title).replace('%', "&#37;");
                        let text = format!(
                            "<font face=\"$WillowBody\">{safe_title}</font>%{pct}%{rank}%0"
                        );
                        let kind = if ch.completed { "complete" } else { "inprogress" };
                        (text, kind)
                    }
                };
                let _ = self.invoke_raw(
                    player,
                    "SetTextEntry",
                    &[
                        AsValue::String(list_path.to_string()),
                        AsValue::Number((slot + 1) as f64),
                        AsValue::String(entry_text),
                        AsValue::String(entry_type.to_string()),
                    ],
                );
            }
            if let Some(sel_row) = selected_row {
                let rel_slot = sel_row.saturating_sub(self.list_top) + 1;
                let _ = self.invoke_raw(
                    player,
                    "MoveHighlightBar",
                    &[
                        AsValue::String(list_path.to_string()),
                        AsValue::Number(rel_slot as f64),
                    ],
                );
            }
            let _ = self.invoke_raw(
                player,
                "SetMoreBars",
                &[
                    AsValue::String(format!("{list_path}.moreUp")),
                    AsValue::Bool(self.list_top > 0),
                    AsValue::String(format!("{list_path}.moreDown")),
                    AsValue::Bool(self.list_top + entries < self.rows.len()),
                ],
            );

            let sel = &view.challenges[clamped_source];
            let desc_title = format!(
                "<font face=\"$WillowBody\">{}</font>",
                escape_flash_html(&sel.title)
            );
            let desc_src = if sel.description.trim().is_empty() {
                sel.category.as_str()
            } else {
                sel.description.as_str()
            };
            let desc_body = format!(
                "<font face=\"$WillowBody\">{}</font>",
                escape_flash_html(desc_src)
            );
            let levels_html = format!(
                "<font face=\"$WillowBody\">Tier {}/{}   Progress: {}/{}</font>",
                sel.current_tier,
                sel.max_tiers.max(1),
                sel.progress,
                sel.goal.max(1),
            );
            let reward_hdr = "<font face=\"$WillowBody\">REWARD</font>".to_string();
            let reward_body = if sel.completed {
                "<font face=\"$WillowBody\">Completed</font>".to_string()
            } else {
                format!(
                    "<font face=\"$WillowBody\">+{} Badass Rank</font>",
                    sel.reward_points
                )
            };
            let _ = self.invoke_raw(
                player,
                "challenges.challengesPanel.SetChallengeDescription",
                &[
                    AsValue::String(desc_title),
                    AsValue::String(desc_body),
                    AsValue::String(levels_html),
                    AsValue::String(reward_hdr),
                    AsValue::String(reward_body),
                ],
            );
        }
        let _ = self.set_bool(player, "challenges.challengesPanel.prestige._visible", false);

        // 3. Footer tooltip bar (`[Q]` toggle + `[Escape]` Close, or redemption modal controls).
        let tip_html = if self.is_redeem_modal_open() {
            format!(
                "<textformat leading=\"{CHALLENGES_TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"{COLOR_TOOLTIP_TEXT}\">{}</font></p></textformat>",
                escape_flash_html("[Up/Down] Choose Stat    [Enter] Confirm    [Escape] Cancel")
            )
        } else {
            format_challenges_tooltip_html(view)
        };
        self.set_html_text(player, "tooltips.tooltips", &tip_html)?;
        Ok(())
    }

    /// Expands the Scale-9 `challenges.badassPanel.bonusStats.bkgd` (`Sprite 74`, authored at
    /// `64.0 px` height while `dispText` is `280.8 px` tall) so all 14 Bonus Stat lines sit
    /// comfortably inside the panel border with zero bottom overflow (`UNVERIFIED` host fit).
    fn fit_bonus_stats_panel_height(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        let header_y =
            self.get_number(player, "challenges.badassPanel.bonusStats.bonusHeader._y")?;
        if header_y.is_finite() && header_y < BONUS_STATS_HEADER_TARGET_Y {
            let _ = self.set_number(
                player,
                "challenges.badassPanel.bonusStats.bonusHeader._y",
                BONUS_STATS_HEADER_TARGET_Y,
            );
        }
        let raw_disp_y =
            self.get_number(player, "challenges.badassPanel.bonusStats.dispText._y")?;
        let disp_y = if raw_disp_y.is_finite() && raw_disp_y < BONUS_STATS_DISPTEXT_TARGET_Y {
            let _ = self.set_number(
                player,
                "challenges.badassPanel.bonusStats.dispText._y",
                BONUS_STATS_DISPTEXT_TARGET_Y,
            );
            BONUS_STATS_DISPTEXT_TARGET_Y
        } else {
            raw_disp_y
        };
        let text_h =
            self.get_number(player, "challenges.badassPanel.bonusStats.dispText.textHeight")?;
        let bkgd_y = self.get_number(player, "challenges.badassPanel.bonusStats.bkgd._y")?;
        let target_h = if disp_y.is_finite() && text_h.is_finite() && text_h > 1.0 && bkgd_y.is_finite()
        {
            ((disp_y - bkgd_y) + text_h + BONUS_STATS_BKGD_BOTTOM_PAD)
                .clamp(BONUS_STATS_BKGD_MIN_HEIGHT, BONUS_STATS_BKGD_MAX_HEIGHT)
        } else {
            BONUS_STATS_BKGD_DEFAULT_HEIGHT
        };
        let _ = self.set_number(
            player,
            "challenges.badassPanel.bonusStats.bkgd._height",
            target_h,
        );
        // Ruffle 0.7.1 stretches `Sprite 74`'s (`bonusStats.bkgd`) top cyan gradient bevel by ~5.3x
        // when `_height` expands from 64 px to ~342 px (ignoring `DefineScalingGrid` on gradient
        // fills), creating a bright cyan slab behind `BONUS STATS`. Draw a crisp dark-navy beveled
        // backing clip at AS2 depth `-16382` (strictly between `bkgd` `-16383` and `dispText`/`bonusHeader`
        // `-16381`/`-16380`) matching BL2's dark translucent panel (`10_real_status_badass_rank.png`;
        // `UNVERIFIED` host vector workaround) and hide stretched `Sprite 74` when the clip builds.
        if bkgd_y.is_finite() {
            let draw_ok = self
                .invoke_raw(
                    player,
                    "challenges.badassPanel.bonusStats.createEmptyMovieClip",
                    &[
                        AsValue::String("__ow_bonus_bkgd".to_string()),
                        AsValue::Number(-16382.0),
                    ],
                )
                .is_ok();
            if draw_ok {
                let clip = "challenges.badassPanel.bonusStats.__ow_bonus_bkgd";
                let x0 = -150.0_f64;
                let x1 = 166.0_f64;
                let y0 = bkgd_y;
                let y1 = bkgd_y + target_h;
                let bevel = 12.0_f64;
                let _ = self.invoke_raw(player, &format!("{clip}.clear"), &[]);
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineStyle"),
                    &[
                        AsValue::Number(2.0),
                        AsValue::Number(f64::from(0x3BD6F5_u32)),
                        AsValue::Number(90.0),
                    ],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.beginFill"),
                    &[
                        AsValue::Number(f64::from(0x0A1A30_u32)),
                        AsValue::Number(84.0),
                    ],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.moveTo"),
                    &[AsValue::Number(x0 + bevel), AsValue::Number(y0)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x1), AsValue::Number(y0)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x1), AsValue::Number(y1 - bevel)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x1 - bevel), AsValue::Number(y1)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x0), AsValue::Number(y1)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x0), AsValue::Number(y0 + bevel)],
                );
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.lineTo"),
                    &[AsValue::Number(x0 + bevel), AsValue::Number(y0)],
                );
                let _ = self.invoke_raw(player, &format!("{clip}.endFill"), &[]);
                let _ = self.set_bool(
                    player,
                    "challenges.badassPanel.bonusStats.bkgd._visible",
                    false,
                );
            }
        }
        // Ensure `dispText` itself is tall enough to show all 14 lines without clipping.
        let disp_h =
            self.get_number(player, "challenges.badassPanel.bonusStats.dispText._height")?;
        if disp_h.is_finite() && disp_h < 296.0 {
            let _ = self.set_number(
                player,
                "challenges.badassPanel.bonusStats.dispText._height",
                304.0,
            );
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = self.get_number(player, "challenges._yrotation")?;
        let ox = self.get_number(player, "challenges._x")?;
        let oy = self.get_number(player, "challenges._y")?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_CHALLENGES_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() { ox } else { 640.0 };
        let y = if oy.is_finite() { oy } else { 360.0 };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- getBounds hit-testing

    /// Samples live `getBounds(_root)` for `challenges.arrowLeft`, `challenges.arrowRight`,
    /// `header.nav1..nav5`, and `header.pcCloseButton`, projected through `self.tilt`.
    pub fn refresh_hit_targets(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.hit_rects.clear();

        if let Some(b) = self.read_bounds_root(player, "challenges.arrowLeft")? {
            self.hit_rects.push(ChallengesHitRect {
                target: ChallengesHitTarget::SelectBadassPanel,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }
        if let Some(b) = self.read_bounds_root(player, "challenges.arrowRight")? {
            self.hit_rects.push(ChallengesHitRect {
                target: ChallengesHitTarget::SelectChallengesPanel,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }

        for tab in StatusMenuTab::ALL {
            let path = format!("header.{}", tab.nav_clip_name());
            if let Some(b) = self.read_bounds_root(player, &path)? {
                self.hit_rects.push(ChallengesHitRect {
                    target: ChallengesHitTarget::NavTab(tab),
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }
        if let Some(b) = self.read_bounds_root(player, "header.pcCloseButton")? {
            self.hit_rects.push(ChallengesHitRect {
                target: ChallengesHitTarget::CloseButton,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn set_html_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        html: &str,
    ) -> Result<(), MovieError> {
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_string(player, &format!("{path}.htmlText"), html)
    }

    fn read_bounds_root(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
    ) -> Result<Option<ClipBounds>, MovieError> {
        let b = player.get_bounds_in(self.movie, clip_path, "_root")?;
        self.avm_calls_total += 1;
        Ok(b)
    }

    fn goto_and_stop_label(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        label: &str,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndStop"),
            None => "gotoAndStop".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::String(label.to_string())])
    }

    fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<(), MovieError> {
        let _ = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::String(value.to_string()))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: bool,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Bool(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: f64,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Number(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    fn get_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<f64, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) => n,
            _ => f64::NAN,
        })
    }
}

// ------------------------------------------------------------------------------------------------ unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_ui::movie::MovieDescriptor;

    fn build_synthetic_challenges_status_menu_swf() -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, FrameLabel, Header, Rectangle, SwfStr, Tag,
            Twips,
        };

        const OP_END: u8 = 0x00;
        const OP_STOP: u8 = 0x07;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;
        const OP_PUSH: u8 = 0x96;

        let push_str = |buf: &mut Vec<u8>, s: &str| {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let push_i32 = |buf: &mut Vec<u8>, v: i32| {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        };
        let init_child = |buf: &mut Vec<u8>, parent: &[&str], name: &str| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, name);
            push_i32(buf, 0);
            buf.push(OP_INIT_OBJECT);
            buf.push(OP_SET_MEMBER);
        };
        let set_num = |buf: &mut Vec<u8>, parent: &[&str], field: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, field);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let define_setter_fn = |buf: &mut Vec<u8>,
                                parent: &[&str],
                                method_name: &str,
                                params: &[&str],
                                store_pairs: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst_field, param_name) in store_pairs {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst_field);
                push_str(&mut body, param_name);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut header_payload = Vec::new();
            header_payload.push(0);
            header_payload.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                header_payload.extend_from_slice(p.as_bytes());
                header_payload.push(0);
            }
            header_payload.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(header_payload.len() as u16).to_le_bytes());
            buf.extend_from_slice(&header_payload);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let frame1_asm = vec![OP_STOP, OP_END];
        let mut ch_asm = Vec::new();
        init_child(&mut ch_asm, &[], "ring");
        init_child(&mut ch_asm, &[], "header");
        for nav in ["nav1", "nav2", "nav3", "nav4", "nav5", "pcCloseButton"] {
            init_child(&mut ch_asm, &["header"], nav);
        }
        init_child(&mut ch_asm, &[], "tooltips");
        init_child(&mut ch_asm, &["tooltips"], "tooltips");

        init_child(&mut ch_asm, &[], "challenges");
        set_num(&mut ch_asm, &["challenges"], "_x", 640);
        set_num(&mut ch_asm, &["challenges"], "_y", 360);
        init_child(&mut ch_asm, &["challenges"], "arrowLeft");
        init_child(&mut ch_asm, &["challenges"], "arrowRight");

        init_child(&mut ch_asm, &["challenges"], "badassPanel");
        set_num(&mut ch_asm, &["challenges", "badassPanel"], "_x", -150);
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "badassRankTitle");
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "badassRankText");
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "badassRankBar");
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "bonusStats");
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel", "bonusStats"],
            "bonusHeader",
        );
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel", "bonusStats"],
            "dispText",
        );
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "tokens");
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel", "tokens"],
            "tokensText",
        );
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel", "tokens", "tokensText"],
            "textbox",
        );
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel"],
            "redeemTokenButton",
        );
        init_child(
            &mut ch_asm,
            &["challenges", "badassPanel", "redeemTokenButton"],
            "dispText",
        );
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "minigames");
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "bonusMessage");
        init_child(&mut ch_asm, &["challenges", "badassPanel"], "training");

        init_child(&mut ch_asm, &["challenges"], "challengesPanel");
        set_num(&mut ch_asm, &["challenges", "challengesPanel"], "_x", 150);
        init_child(&mut ch_asm, &["challenges", "challengesPanel"], "listPanel");
        init_child(&mut ch_asm, &["challenges", "challengesPanel"], "prestige");

        define_setter_fn(
            &mut ch_asm,
            &["challenges"],
            "SetActivePanelByName",
            &["nm"],
            &[("rec_panel", "nm")],
        );
        define_setter_fn(
            &mut ch_asm,
            &["challenges", "challengesPanel"],
            "SetListHeader",
            &["hdr"],
            &[("rec_ch_hdr", "hdr")],
        );
        define_setter_fn(
            &mut ch_asm,
            &["challenges", "challengesPanel"],
            "SetChallengeDescription",
            &["t", "d", "l", "rh", "r"],
            &[
                ("rec_ch_title", "t"),
                ("rec_ch_desc", "d"),
                ("rec_ch_levels", "l"),
                ("rec_ch_reward", "r"),
            ],
        );
        define_setter_fn(&mut ch_asm, &[], "ClearAllEntries", &["c"], &[]);
        define_setter_fn(
            &mut ch_asm,
            &[],
            "SetTextEntry",
            &["c", "s", "t", "ty"],
            &[("rec_last_slot", "s"), ("rec_last_entry", "t"), ("rec_last_type", "ty")],
        );
        define_setter_fn(&mut ch_asm, &[], "MoveHighlightBar", &["c", "s"], &[("rec_hl_slot", "s")]);
        define_setter_fn(
            &mut ch_asm,
            &[],
            "SetMoreBars",
            &["u", "bu", "d", "bd"],
            &[("rec_more_up", "bu"), ("rec_more_down", "bd")],
        );

        ch_asm.push(OP_STOP);
        ch_asm.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(1280.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(720.0),
            },
            frame_rate: Fixed8::from_f32(30.0),
            num_frames: 2,
        };
        let lbl = SwfStr::from_utf8_str("challenges");
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&frame1_asm),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: lbl,
                is_anchor: false,
            }),
            Tag::DoAction(&ch_asm),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic challenges SWF must serialize");
        out
    }

    fn build_minimal_empty_swf(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        body.push(0x00);
        body.extend_from_slice(&[0x00, 30]);
        body.extend_from_slice(&frame_count.to_le_bytes());
        if frame_count > 0 {
            body.extend_from_slice(&((1u16 << 6)).to_le_bytes());
        }
        body.extend_from_slice(&0u16.to_le_bytes());
        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn bonus_tenths_formatting_html_escaping_and_bar_frame() {
        assert_eq!(format_bonus_tenths(15), "+1.5%");
        assert_eq!(format_bonus_tenths(0), "+0.0%");
        assert_eq!(format_bonus_tenths(-23), "-2.3%");

        let view = BadassRankTabView {
            badass_rank: 420,
            badass_tokens: 3,
            bonus_stats_enabled: true,
            stat_bonuses: vec![BadassStatBonusView {
                stat_name: "Shield <Cap & Rate>".to_string(),
                bonus_percent_tenths: 35,
            }],
            challenges_completed: 6,
            challenges_total: 24,
            challenges: Vec::new(),
        };
        let html = format_badass_bonus_stats_html(&view);
        assert!(html.contains("$WillowBody"));
        assert!(html.contains("Shield &lt;Cap &amp; Rate&gt;"));
        assert!(html.contains("+3.5%"));
        assert_eq!(badass_rank_bar_frame(&view), 25);

        let tip_on = format_challenges_tooltip_html(&view);
        assert!(tip_on.contains("[Enter] Redeem Token    [Q] Disable Bonus Stats    [Escape] Close"));
        assert!(tip_on.contains("#A4E8F3"));
        assert!(tip_on.contains("size=\"15\""));
        assert!(tip_on.contains("leading=\"-2\""));

        // Empty `stat_bonuses` renders all 14 standard BL2 Bonus Stat lines at `+0.0%`.
        let empty_view = BadassRankTabView::default();
        let empty_html = format_badass_bonus_stats_html(&empty_view);
        for stat_name in DEFAULT_BADASS_BONUS_STAT_NAMES {
            assert!(
                empty_html.contains(stat_name),
                "expected default bonus stat {stat_name} in {empty_html}"
            );
        }
        assert!(empty_html.contains("+0.0%"));
        assert!(!empty_html.contains("No Badass Stat bonuses"));

        let header_html = format_challenges_list_header_html("Category");
        assert!(header_html.contains("$WillowCompact"));
        assert!(header_html.contains("CHALLENGES "));
        assert!(header_html.contains("(Category)"));

        // Verify all 3 branches of `challenge_display_rank`.
        let mut ch = ChallengeRowView {
            title: "Synth".to_string(),
            category: "General".to_string(),
            description: "Synthetic.".to_string(),
            current_tier: 3,
            max_tiers: 5,
            progress: 10,
            goal: 20,
            reward_points: 5,
            completed: false,
        };
        assert_eq!(challenge_display_rank(&ch), 3);
        ch.current_tier = 0;
        assert_eq!(challenge_display_rank(&ch), 1);
        ch.max_tiers = 1;
        assert_eq!(challenge_display_rank(&ch), 0);

        let mut view_off = view;
        view_off.bonus_stats_enabled = false;
        let tip_off = format_challenges_tooltip_html(&view_off);
        assert!(tip_off.contains("[Enter] Redeem Token    [Q] Enable Bonus Stats    [Escape] Close"));
    }

    #[test]
    fn synthetic_challenges_driver_boots_toggles_bonus_stats_and_diff_skips() {
        let swf = build_synthetic_challenges_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic challenges SWF");

        let mut driver = Bl2ChallengesDriver::new(handle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::BadassRank);
        tabs.set_badass_rank(BadassRankTabView {
            badass_rank: 250,
            badass_tokens: 2,
            bonus_stats_enabled: true,
            stat_bonuses: vec![
                BadassStatBonusView {
                    stat_name: "Max Health".to_string(),
                    bonus_percent_tenths: 25,
                },
                BadassStatBonusView {
                    stat_name: "Reload Speed".to_string(),
                    bonus_percent_tenths: 18,
                },
            ],
            challenges_completed: 5,
            challenges_total: 20,
            challenges: Vec::new(),
        });

        let mut booted = false;
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                booted = true;
                break;
            }
        }
        assert!(booted && driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_panel").unwrap(),
            AsValue::String("Badass".to_string())
        );

        // Settle and verify 0 AVM1 calls on idle ticks!
        for _ in 0..usize::from(CHALLENGES_SETTLE_FRAMES) + 4 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled challenges frame must issue 0 AVM1 calls"
        );

        // Press [Q] to disable bonus stats and switch panel to Challenges.
        assert!(!tabs.toggle_badass_bonus_stats());
        assert_eq!(tabs.toggle_challenges_panel(), ChallengesSubPanel::Challenges);
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_panel").unwrap(),
            AsValue::String("Challenges".to_string())
        );
        match player
            .get_variable(handle, "challenges.badassPanel.bonusStats.dispText.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("Status: Disabled"), "got {s}"),
            other => panic!("expected htmlText string, got {other:?}"),
        }

        // Populate extracted challenges, verify grouped categories, list entries, selection, and description.
        let mut populated = tabs.badass_rank().clone();
        populated.with_extracted_challenges(&[
            ow_assets::challenges::ExtractedChallengeDef {
                object_path: "Synth.CatA.Ch1".to_string(),
                name: "Synth Drill Alpha".to_string(),
                description: "Complete 10 synthetic drills.".to_string(),
                category: "Synth Category A".to_string(),
                levels: vec![
                    ow_assets::challenges::ExtractedChallengeLevel {
                        goal_value: 10,
                        reward_points: 1,
                    },
                    ow_assets::challenges::ExtractedChallengeLevel {
                        goal_value: 25,
                        reward_points: 5,
                    },
                ],
            },
            ow_assets::challenges::ExtractedChallengeDef {
                object_path: "Synth.CatB.Ch2".to_string(),
                name: "Synth 100% Accuracy".to_string(),
                description: "Hit 5 consecutive targets.".to_string(),
                category: "Synth Category B".to_string(),
                levels: vec![ow_assets::challenges::ExtractedChallengeLevel {
                    goal_value: 5,
                    reward_points: 10,
                }],
            },
        ]);
        populated.challenges[1].progress = 2;
        assert_eq!(populated.challenges_total, 2);
        assert!(tabs.set_badass_rank(populated));
        assert!(tabs.select_challenge_index(1));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(driver.rows().len(), 4, "2 categories + 2 challenges");
        assert_eq!(
            player.get_variable(handle, "rec_ch_hdr").unwrap(),
            AsValue::String(format_challenges_list_header_html("Category"))
        );
        match player.get_variable(handle, "rec_ch_title").unwrap() {
            AsValue::String(s) => assert!(s.contains("Synth 100% Accuracy"), "got {s}"),
            other => panic!("expected challenge title html, got {other:?}"),
        }
        match player.get_variable(handle, "rec_ch_levels").unwrap() {
            AsValue::String(s) => assert!(s.contains("Tier 0/1") && s.contains("2/5"), "got {s}"),
            other => panic!("expected challenge levels html, got {other:?}"),
        }
        match player.get_variable(handle, "rec_last_entry").unwrap() {
            AsValue::String(s) => assert!(s.contains("&#37;") && s.ends_with("%40%0%0"), "got {s}"),
            other => panic!("expected formatted challenge row, got {other:?}"),
        }
    }

    #[test]
    fn challenges_driver_enforces_boot_budget_on_broken_movie() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/ZeroChallenges.swf",
                build_minimal_empty_swf(0),
            ))
            .expect("load empty swf");
        let mut driver = Bl2ChallengesDriver::new(handle);
        let tabs = StatusMenuTabState::default();
        let mut saw_err = false;
        for _ in 0..=CHALLENGES_PREWARM_FRAMES + 2 {
            match driver.tick(&mut player, &tabs, 1.0 / 30.0) {
                Ok(false) => {}
                Ok(true) => panic!("0-frame SWF must not boot"),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        assert!(saw_err, "challenges driver must fail cleanly after CHALLENGES_PREWARM_FRAMES");
        assert!(!driver.is_booted());
    }

    #[test]
    fn vertical_slice_challenge_tracker_5_tiers_badass_rank_and_token_redemption() {
        // Badass Rank -> Token threshold math is monotonic and overflow-safe.
        assert_eq!(badass_rank_threshold_for_token(0), 0);
        assert_eq!(badass_rank_threshold_for_token(1), 5);
        assert_eq!(badass_tokens_earned_for_rank(0), 0);
        assert_eq!(badass_tokens_earned_for_rank(4), 0);
        assert_eq!(badass_tokens_earned_for_rank(5), 1);
        for tok in 1..=25u32 {
            let threshold = badass_rank_threshold_for_token(tok);
            assert!(
                badass_tokens_earned_for_rank(threshold) >= tok,
                "token {tok} must unlock at threshold {threshold}"
            );
            assert!(
                badass_tokens_earned_for_rank(threshold.saturating_sub(1)) < tok,
                "token {tok} must not unlock below threshold {threshold}"
            );
        }
        assert_eq!(badass_rank_threshold_for_token(u32::MAX), u32::MAX);
        assert!(badass_tokens_earned_for_rank(u32::MAX) > 1000);

        // Diminishing returns bonus curve & NaN/Inf guard.
        assert_eq!(badass_bonus_tenths_for_redemptions(0), 0);
        assert_eq!(badass_bonus_tenths_for_redemptions(1), 10);
        assert_eq!(badass_bonus_tenths_for_redemptions(2), 19);
        assert_eq!(badass_bonus_tenths_for_redemptions(4), 36);
        assert_eq!(
            badass_bonus_tenths_for_redemptions(u32::MAX),
            MAX_BADASS_STAT_BONUS_TENTHS
        );
        assert_eq!(sanitize_bonus_percent_to_tenths(f64::NAN), 0);
        assert_eq!(sanitize_bonus_percent_to_tenths(f64::INFINITY), 0);
        assert_eq!(sanitize_bonus_percent_to_tenths(2.5), 25);

        // Seed all 6 vertical-slice challenge hooks and verify 5-tier progression.
        let mut tracker = ChallengeTracker::new_vertical_slice("Synth Arena");
        assert_eq!(tracker.challenges().len(), 6);
        assert_eq!(tracker.badass_rank(), 0);
        assert_eq!(tracker.badass_tokens_available(), 0);
        assert_eq!(tracker.redeem_token(BadassBonusStat::GunDamage), None);

        // Cross Tier 1 & Tier 2 of ElementalKills ([5, 20, 60, 150, 350]) in one jump -> +1 + +5 = +6 rank -> 1 token!
        let upd = tracker
            .record_kind_progress(VerticalSliceChallengeKind::ElementalKills, 20)
            .expect("elemental kills challenge must exist");
        assert_eq!(upd.tiers_unlocked, 2);
        assert_eq!(upd.new_tier, 2);
        assert_eq!(upd.rank_points_earned, 6);
        assert!(!upd.completed);
        assert_eq!(tracker.badass_rank(), 6);
        assert_eq!(tracker.badass_tokens_available(), 1);

        // Complete all 5 tiers of PhaselockKills ([3, 15, 45, 120, 250]) -> +91 rank.
        let pl_upd = tracker
            .record_kind_progress(VerticalSliceChallengeKind::PhaselockKills, 300)
            .expect("phaselock kills challenge must exist");
        assert_eq!(pl_upd.tiers_unlocked, 5);
        assert_eq!(pl_upd.new_tier, 5);
        assert_eq!(pl_upd.rank_points_earned, 91);
        assert!(pl_upd.completed);
        assert_eq!(tracker.badass_rank(), 97);
        assert!(tracker.badass_tokens_available() >= 5);

        // Further progress on a completed challenge awards 0 extra rank (no double-award).
        let extra = tracker
            .record_kind_progress(VerticalSliceChallengeKind::PhaselockKills, 100)
            .unwrap();
        assert_eq!(extra.tiers_unlocked, 0);
        assert_eq!(extra.rank_points_earned, 0);
        assert_eq!(tracker.badass_rank(), 97);

        // Deterministic 5-choice token selection and redemption.
        let choices = tracker.deterministic_token_choices(5);
        assert_eq!(choices.len(), 5);
        let first_stat = choices[0];
        let red1 = tracker.redeem_token(first_stat).expect("redeem token #1");
        assert_eq!(red1.delta_tenths, 10);
        assert_eq!(red1.new_total_tenths, 10);
        assert_eq!(tracker.effective_stat_bonus_tenths(first_stat), 10);

        // Second token on same stat yields diminishing +9 tenths (+0.9% -> total +1.9%).
        let red2 = tracker.redeem_token(first_stat).expect("redeem token #2");
        assert_eq!(red2.delta_tenths, 9);
        assert_eq!(red2.new_total_tenths, 19);

        // Disabling bonus stats zeroes effective bonuses while preserving stored redemptions.
        assert!(!tracker.toggle_bonus_stats());
        assert_eq!(tracker.effective_stat_bonus_tenths(first_stat), 0);
        assert_eq!(tracker.raw_stat_bonus_tenths(first_stat), 19);
        assert!(tracker.toggle_bonus_stats());

        // Advance remaining vertical-slice hooks and project cleanly into Bl2ChallengesDriver.
        let _ = tracker.record_kind_progress(VerticalSliceChallengeKind::CriticalHits, 12);
        let _ = tracker.record_kind_progress(VerticalSliceChallengeKind::LootChestsOpened, 5);
        let _ = tracker.record_kind_progress(VerticalSliceChallengeKind::VendingPurchases, 2);
        let _ = tracker.record_kind_progress(VerticalSliceChallengeKind::MapDiscovery, 10);

        let view = tracker.to_tab_view();
        assert_eq!(view.stat_bonuses.len(), 14);
        assert_eq!(view.challenges_total, 6);
        assert_eq!(view.challenges_completed, 1);

        let swf = build_synthetic_challenges_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic challenges SWF");
        let mut driver = Bl2ChallengesDriver::new(handle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::BadassRank);
        tabs.set_badass_rank(view);
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        // 6 distinct categories + 6 challenges = 12 grouped rows.
        assert_eq!(driver.rows().len(), 12);
    }

    #[test]
    fn challenge_tracker_power_curve_5_rank_progression_redeem_modal_and_toggle_bonuses() {
        // 1. Verify smooth power-curve BAR milestones (`round(5.0 * n^1.8)`).
        assert_eq!(badass_rank_threshold_for_token(1), 5);
        assert_eq!(badass_rank_threshold_for_token(2), 17);
        assert_eq!(badass_rank_threshold_for_token(3), 36);
        assert_eq!(badass_rank_threshold_for_token(4), 61);
        assert_eq!(badass_rank_threshold_for_token(5), 91);
        assert_eq!(badass_tokens_earned_for_rank(90), 4);
        assert_eq!(badass_tokens_earned_for_rank(91), 5);

        let mut tracker = ChallengeTracker::new_vertical_slice("Synth Zone");
        assert!(!tracker.open_redeem_token(), "cannot open modal with 0 tokens");
        assert!(!tracker.select_redeem_choice(0));
        assert_eq!(tracker.confirm_redeem_choice(), None);

        // 2. Advance a challenge step-by-step across all 5 BL2 ranks (`1/5..5/5`).
        //    PhaselockKills thresholds: [3, 15, 45, 120, 250], rewards: [1, 5, 10, 25, 50].
        let id = VerticalSliceChallengeKind::PhaselockKills.id();
        let steps: [(u32, u8, u32, u32, bool); 5] = [
            (3, 1, 1, 1, false),    // tier 1/5: BAR 1 (0 tokens)
            (12, 2, 5, 6, false),   // tier 2/5: BAR 6 (1 token)
            (30, 3, 10, 16, false), // tier 3/5: BAR 16 (still 1 token, next at 17)
            (75, 4, 25, 41, false), // tier 4/5: BAR 41 (3 tokens)
            (130, 5, 50, 91, true), // tier 5/5: BAR 91 (5 tokens)
        ];
        for (delta, expected_tier, expected_pts, expected_bar, expected_done) in steps {
            let upd = tracker
                .record_challenge_progress(id, delta)
                .expect("known challenge id must update");
            assert_eq!(upd.tiers_unlocked, 1);
            assert_eq!(upd.new_tier, expected_tier);
            assert_eq!(upd.rank_points_earned, expected_pts);
            assert_eq!(upd.completed, expected_done);
            assert_eq!(tracker.badass_rank(), expected_bar);
        }
        assert_eq!(tracker.badass_tokens_available(), 5);
        assert_eq!(tracker.next_token_bar_threshold(), badass_rank_threshold_for_token(6));
        assert_eq!(tracker.record_challenge_progress("unknown_challenge", 5), None);

        // 3. Deterministic 5-choice redemption UI state: open, select, confirm, cancel.
        assert!(tracker.open_redeem_token());
        assert!(tracker.is_redeem_modal_open());
        assert_eq!(tracker.redeem_choices().len(), BADASS_REDEEM_CHOICE_COUNT);
        // All 5 choices must be distinct stats.
        let mut distinct = std::collections::BTreeSet::new();
        for offer in tracker.redeem_choices() {
            assert!(distinct.insert(offer.stat), "duplicate stat in 5-choice offer");
            assert_eq!(offer.current_bonus_tenths, 0);
            assert_eq!(offer.delta_tenths, 10);
            assert_eq!(offer.next_bonus_tenths, 10);
        }
        assert!(!tracker.select_redeem_choice(99), "out-of-range choice rejected");
        assert!(tracker.select_redeem_choice(2));
        assert_eq!(tracker.selected_redeem_choice(), 2);
        assert!(tracker.move_redeem_choice(1));
        assert_eq!(tracker.selected_redeem_choice(), 3);
        let expected_stat = tracker.redeem_choices()[3].stat;

        let chosen = tracker
            .confirm_redeem_choice()
            .expect("confirming open modal spends 1 token");
        assert_eq!(chosen, expected_stat);
        assert!(!tracker.is_redeem_modal_open());
        assert_eq!(tracker.badass_tokens_available(), 4);
        assert_eq!(tracker.badass_tokens_spent(), 1);
        assert_eq!(tracker.raw_stat_bonus_tenths(chosen), 10);
        assert_eq!(tracker.effective_stat_bonus_tenths(chosen), 10);
        assert_eq!(
            tracker.confirm_redeem_choice(),
            None,
            "second confirm without reopening must be a no-op"
        );

        // Cancel modal without spending a token.
        assert!(tracker.open_redeem_token());
        assert!(tracker.close_redeem_token());
        assert!(!tracker.is_redeem_modal_open());
        assert_eq!(tracker.badass_tokens_available(), 4);

        // 4. Live `toggle_bonuses()` zeroes effective bonuses while keeping raw progress, and
        //    `sync_to_badass_profile` propagates to `loadout::BadassRankProfile`.
        assert!(!tracker.toggle_bonuses());
        assert!(!tracker.bonus_stats_enabled());
        assert_eq!(tracker.effective_stat_bonus_tenths(chosen), 0);
        assert_eq!(tracker.raw_stat_bonus_tenths(chosen), 10);
        let mut profile = crate::loadout::BadassRankProfile::default();
        tracker.sync_to_badass_profile(&mut profile);
        assert!(!profile.enabled);
        assert_eq!(profile.rank, 91);
        assert!(tracker.toggle_bonuses());
        assert_eq!(tracker.effective_stat_bonus_tenths(chosen), 10);
        tracker.sync_to_badass_profile(&mut profile);
        assert!(profile.enabled);

        // 5. Driver renders active 5-choice redemption modal & settles cleanly with 0 idle AVM1 calls.
        assert!(tracker.open_redeem_token());
        let swf = build_synthetic_challenges_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/RedeemModal.swf", swf))
            .expect("load synthetic challenges SWF");
        let mut driver = Bl2ChallengesDriver::new(handle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::BadassRank);
        assert!(tracker.sync_to_tab_state(&mut tabs));
        assert!(driver.set_redeem_modal(Some(tracker.redeem_modal())));
        for _ in 0..8 {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());
        assert_eq!(
            player
                .get_variable(handle, "challenges.badassPanel.bonusMessage._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        for _ in 0..usize::from(CHALLENGES_SETTLE_FRAMES) + 4 {
            let _ = driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap();
        }
        let settled_calls = driver.avm_calls_total();
        for _ in 0..4 {
            assert!(driver.sync_after_advance(&mut player, &tabs).unwrap());
        }
        assert_eq!(driver.avm_calls_total(), settled_calls);

        // Confirming & closing hides bonusMessage cleanly on next tick.
        assert!(tracker.confirm_redeem_choice().is_some());
        let _ = tracker.sync_to_tab_state(&mut tabs);
        assert!(driver.set_redeem_modal(Some(tracker.redeem_modal())));
        assert!(driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "challenges.badassPanel.bonusMessage._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    /// Real-install GPU visual proof: boots Borderlands 2's real `UI_StatusMenu.StatusMenu`
    /// `"challenges"` frame (Tab 5) on `wgpu`, populates synthetic Badass Rank + stat bonuses +
    /// challenges progress, renders `local/p1/status_tabs_proof/03_badass_rank.png`, and asserts
    /// 0 `wgpu` validation errors, rich pixels, and live `getBounds` hit targets.
    #[test]
    #[ignore = "reads installed Borderlands 2 packages and renders offscreen on GPU"]
    fn real_install_bl2_challenges_movie_visual_proof() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let cooked = std::env::var_os("BL2_COOKED")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("BL2 CookedPCConsole directory not found (set BL2_COOKED)");
        let loc_dir = cooked
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());

        let status_bundle =
            ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc_dir.as_deref())
                .expect("convert_status_menu_bundle_with_loc must succeed");

        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &status_bundle.status_menu_swf,
            crate::inventory_movie::STATUS_MENU_STAGE_WIDTH as u32,
            crate::inventory_movie::STATUS_MENU_STAGE_HEIGHT as u32,
        )
        .expect("rewrite_swf_stage_rect must succeed");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            crate::executor::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");

        let (device, queue) = crate::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host real challenges visual proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("failed to request wgpu device");

        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let format = wgpu::TextureFormat::Rgba8UnormSrgb;
        let mut compositor = crate::ui::UiCompositor::new(&device, format);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("RuffleMoviePlayer::new_wgpu must succeed");

        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", rewritten),
                status_bundle.virtual_assets,
            )
            .expect("load StatusMenu.swf for challenges");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let mut driver = Bl2ChallengesDriver::new(handle);
        let mut tabs = StatusMenuTabState::default();
        tabs.set_active_tab(StatusMenuTab::BadassRank);
        tabs.set_badass_rank(BadassRankTabView {
            badass_rank: 1245,
            badass_tokens: 4,
            bonus_stats_enabled: true,
            stat_bonuses: Vec::new(),
            challenges_completed: 7,
            challenges_total: 42,
            challenges: vec![
                ChallengeRowView {
                    title: "Synth Rifle Drill".to_string(),
                    category: "Assault Rifle".to_string(),
                    description: "Synthetic rifle challenge description.".to_string(),
                    current_tier: 1,
                    max_tiers: 5,
                    progress: 12,
                    goal: 25,
                    reward_points: 5,
                    completed: false,
                },
                ChallengeRowView {
                    title: "Synth Range Check".to_string(),
                    category: "Assault Rifle".to_string(),
                    description: "Synthetic second challenge.".to_string(),
                    current_tier: 0,
                    max_tiers: 5,
                    progress: 0,
                    goal: 10,
                    reward_points: 1,
                    completed: false,
                },
                ChallengeRowView {
                    title: "Synth Duel Check".to_string(),
                    category: "Dueling".to_string(),
                    description: "Synthetic duel challenge.".to_string(),
                    current_tier: 2,
                    max_tiers: 5,
                    progress: 4,
                    goal: 5,
                    reward_points: 10,
                    completed: false,
                },
            ],
        });

        for _ in 0..CHALLENGES_PREWARM_FRAMES {
            if driver.tick(&mut player, &tabs, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames() {
                break;
            }
        }
        assert!(driver.is_booted(), "real StatusMenu challenges frame must boot");
        let hits = driver.hit_rects().len();
        eprintln!(
            "CHALLENGES_PROOF: tilt={:?}, hit_targets={}, avm_calls={}",
            driver.menu_tilt(),
            hits,
            driver.avm_calls_total(),
        );
        assert!(hits >= 5, "expected >= 5 live hit targets, got {hits}");

        let tex = player
            .render_to_texture(handle)
            .expect("render_to_texture must succeed");
        let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        let rgba = crate::anim::arms::capture_with(&device, &queue, format, (w, h), &mut |encoder, target| {
            {
                let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("challenges-proof-clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: target,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color {
                                r: 0.04,
                                g: 0.07,
                                b: 0.11,
                                a: 1.0,
                            }),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
            }
            compositor.encode_with_tilt_and_fade(
                &device,
                &queue,
                encoder,
                target,
                &tex_view,
                driver.menu_tilt(),
                false,
            );
            Ok(())
        })
        .expect("capture_with must succeed");

        let non_bg_pixels = rgba
            .chunks_exact(4)
            .filter(|px| px[0] > 70 || px[1] > 90 || px[2] > 110)
            .count();
        assert!(
            non_bg_pixels > 20_000,
            "expected rich rendered Challenges pixels (>20000), got {non_bg_pixels}"
        );

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let out_path = repo_root
            .join("local")
            .join("p1")
            .join("status_tabs_proof")
            .join("03_badass_rank.png");
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let encoded = ow_assets::png::encode(w, h, &rgba).expect("png::encode must succeed");
        std::fs::write(&out_path, encoded).expect("write PNG must succeed");
        eprintln!("wrote {} ({non_bg_pixels} bright pixels)", out_path.display());

        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let gpu_errors = errors.lock().unwrap();
        assert!(
            gpu_errors.is_empty(),
            "expected 0 wgpu validation errors, got {:?}",
            *gpu_errors
        );
    }
}
