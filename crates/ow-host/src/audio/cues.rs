//! Verified Borderlands 2 Wwise event catalog and live-play audio cue router.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Lanes `A2` (`lane/a2-live-play-audio`), `F3`
//! (`lane/f3-accurate-wwise-audio-attribution`), `WA2`
//! (`lane/wa2-wwise-combat-shield-ffyl-and-spatial-audio`), and `WD8`
//! (`lane/wd8-combat-surface-and-ambient-audio`).
//! Decisions:
//! - `docs/decisions/2026-12/2026-12-08-14-live-play-audio-cues.md`
//! - `docs/decisions/2026-12/2026-12-08-19-accurate-wwise-switch-and-weapon-audio-attribution.md`
//!
//! Maps high-level gameplay cues ([`PlayAudioCue`]) and per-weapon `(WeaponFamily, WeaponManufacturerAudio, is_etech)`
//! profiles to real Borderlands 2 Wwise `AkEvent` names verified against the player's installed `.pck` banks and
//! `.wem` Vorbis decoders (`ow_assets::wwise::WwiseAudioStore` + [`crate::audio::decode_wem_to_pcm`]), passing
//! verified Wwise bank-v62 switch priorities (`FirstPerson` and Sanctuary `PM_Concrete`) and driving live audio
//! playback from per-frame [`Snapshot`] diffs via [`PlayAudioBridge`].
//!
//! ## Verification status
//! - **Event identity, v62 `SwitchCntr` routing & decoding**: every primary, per-weapon, and fallback event name in
//!   [`cue_candidates`], [`weapon_fire_candidates`], [`weapon_reload_candidates`], and [`weapon_equip_candidates`] was
//!   scanned from installed BL2 `.upk` packages (`Startup.upk`, `WillowGame.upk`, `Sanctuary_P.upk`,
//!   `Sanctuary_Dynamic.upk`, `Sanctuary_Audio.upk`, `GD_Siren_Streaming_SF.upk`) and verified to resolve in
//!   `WwiseAudioStore` (following Play-only `0x0403` actions and parsed v62 `SwitchCntr` branches) and decode to
//!   finite, non-silent PCM via `ww2ogg` (aoTuV 6.03 codebooks) + `lewton`.
//! - **Host stand-ins (UNVERIFIED in the running game)**:
//!   - Relative per-cue mix gains ([`cue_default_gain`]) are tasteful host stand-ins (BL2's Wwise bus hierarchy,
//!     attenuation curves, RTPCs, and voice ducking are not modelled here).
//!   - Footstep stride cadence ([`FOOTSTEP_STRIDE_SECONDS`] = `0.42 s`), minimum horizontal speed
//!     ([`FOOTSTEP_MIN_HORIZ_SPEED_UU`] = `90 uu/s`), grounded threshold ([`GROUNDED_MAX_VZ_UU`] = `40 uu/s`),
//!     and jump/fall velocity thresholds are clean-room host stand-ins (**UNVERIFIED**).
//!   - Sanctuary movement cues default to `PM_Concrete` (`Ground_Textures` switch); dynamic per-triangle
//!     `PhysicalMaterial` raycast switching is not yet wired (**UNVERIFIED**).
//!   - E-Tech weapon detection from `LoadoutHudView` (`title`/`weapon_type`/`rarity_name`) is a clean-room host
//!     heuristic until live weapon-part barrel audio properties are read directly (**UNVERIFIED**).
//!   - Random-container variation selection uses [`AudioEngine`]'s deterministic round-robin (**UNVERIFIED**).

use std::collections::BTreeMap;
use std::path::Path;

use ow_assets::wwise::{
    SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE, SWITCH_PM_DIRT, SWITCH_PM_METAL_SOLID, SWITCH_PM_SNOW,
};
use ow_core::num::sqrt_f64;

use crate::anim::arms::ArmsAction;
use crate::audio::{
    AudioEngine, DEFAULT_SPATIAL_REF_DISTANCE_UU, FootstepSurface, SpatialAudioListener,
    compute_spatial_gain_pan, footstep_cue_for_surface, footstep_surface_for_map,
};
use crate::doors::DoorAudioCue;
use crate::down::DownPhase;
use crate::loadout::WeaponFamily;
use crate::sim::{LoadoutHudView, Snapshot, WorldAudioCue};

/// Named looping voice tag used for Sanctuary's ambient bed inside [`crate::audio::AudioMixer`].
pub const SANCTUARY_AMBIENCE_LOOP_TAG: &str = "sanctuary_ambience";

/// Host stand-in footstep stride interval in seconds (**UNVERIFIED** in the running game).
pub const FOOTSTEP_STRIDE_SECONDS: f32 = 0.42;

/// Minimum horizontal ground speed (uu/s) before footsteps cadence triggers (**UNVERIFIED** host stand-in).
pub const FOOTSTEP_MIN_HORIZ_SPEED_UU: f64 = 90.0;

/// Maximum absolute vertical speed (uu/s) treated as roughly grounded (**UNVERIFIED** host stand-in).
pub const GROUNDED_MAX_VZ_UU: f64 = 40.0;

/// Upward vertical velocity threshold (uu/s) that triggers a jump audio cue (**UNVERIFIED** host stand-in).
pub const JUMP_MIN_VZ_UU: f64 = 140.0;

/// Downward vertical velocity threshold (uu/s) that arms a landing thud on touchdown (**UNVERIFIED** host stand-in).
pub const FALL_MIN_SPEED_UU: f64 = 120.0;

/// Maximum plausible single-frame speed (uu/s) before treating eye motion as a teleport/respawn (**UNVERIFIED**).
const TELEPORT_SPEED_GUARD_UU: f64 = 3_000.0;

/// High-level gameplay audio cues routed by [`PlayAudioBridge`].
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PlayAudioCue {
    WeaponFirePistol,
    WeaponFireSmg,
    WeaponFireAssaultRifle,
    WeaponFireShotgun,
    WeaponFireSniper,
    WeaponFireLauncher,
    WeaponReload,
    WeaponEquip,
    PhaselockCast,
    PhaselockMiss,
    PhaselockEnd,
    Footstep,
    Jump,
    Land,
    DoorOpen,
    DoorClose,
    ChestOpen,
    PickupCash,
    PickupAmmo,
    PickupHealth,
    PickupWeapon,
    VendorOpen,
    VendorBuy,
    VendorSell,
    VendorDenied,
    VendorClose,
    InventoryOpen,
    InventoryClose,
    InventoryEquip,
    InventoryDrop,
    UiClick,
    SanctuaryAmbience,
    ShieldDepleted,
    ShieldRechargeStart,
    ShieldFull,
    CritHit,
    EnemyHit,
    EnemyDeath,
    FfylEnter,
    SecondWind,
    RespawnWarp,
    MissionAccept,
    MissionObjective,
    MissionComplete,
    LevelUp,
    SkillSpend,
    FastTravelOpen,
    PauseOpen,
    PauseClose,
    GrenadeThrow,
    GrenadeBounce,
    GrenadeExplosion,
    MeleeSwing,
    MeleeImpact,
    HitmarkerNormal,
    HitmarkerCrit,
    ActionSkillTurretDeploy,
    ActionSkillCloak,
    FootstepSnow,
    FootstepMetal,
    FootstepDirt,
}

impl PlayAudioCue {
    /// Every [`PlayAudioCue`] variant in deterministic order (used by tests and diagnostics).
    pub const ALL: &'static [PlayAudioCue] = &[
        PlayAudioCue::WeaponFirePistol,
        PlayAudioCue::WeaponFireSmg,
        PlayAudioCue::WeaponFireAssaultRifle,
        PlayAudioCue::WeaponFireShotgun,
        PlayAudioCue::WeaponFireSniper,
        PlayAudioCue::WeaponFireLauncher,
        PlayAudioCue::WeaponReload,
        PlayAudioCue::WeaponEquip,
        PlayAudioCue::PhaselockCast,
        PlayAudioCue::PhaselockMiss,
        PlayAudioCue::PhaselockEnd,
        PlayAudioCue::Footstep,
        PlayAudioCue::Jump,
        PlayAudioCue::Land,
        PlayAudioCue::DoorOpen,
        PlayAudioCue::DoorClose,
        PlayAudioCue::ChestOpen,
        PlayAudioCue::PickupCash,
        PlayAudioCue::PickupAmmo,
        PlayAudioCue::PickupHealth,
        PlayAudioCue::PickupWeapon,
        PlayAudioCue::VendorOpen,
        PlayAudioCue::VendorBuy,
        PlayAudioCue::VendorSell,
        PlayAudioCue::VendorDenied,
        PlayAudioCue::VendorClose,
        PlayAudioCue::InventoryOpen,
        PlayAudioCue::InventoryClose,
        PlayAudioCue::InventoryEquip,
        PlayAudioCue::InventoryDrop,
        PlayAudioCue::UiClick,
        PlayAudioCue::SanctuaryAmbience,
        PlayAudioCue::ShieldDepleted,
        PlayAudioCue::ShieldRechargeStart,
        PlayAudioCue::ShieldFull,
        PlayAudioCue::CritHit,
        PlayAudioCue::EnemyHit,
        PlayAudioCue::EnemyDeath,
        PlayAudioCue::FfylEnter,
        PlayAudioCue::SecondWind,
        PlayAudioCue::RespawnWarp,
        PlayAudioCue::MissionAccept,
        PlayAudioCue::MissionObjective,
        PlayAudioCue::MissionComplete,
        PlayAudioCue::LevelUp,
        PlayAudioCue::SkillSpend,
        PlayAudioCue::FastTravelOpen,
        PlayAudioCue::PauseOpen,
        PlayAudioCue::PauseClose,
        PlayAudioCue::GrenadeThrow,
        PlayAudioCue::GrenadeBounce,
        PlayAudioCue::GrenadeExplosion,
        PlayAudioCue::MeleeSwing,
        PlayAudioCue::MeleeImpact,
        PlayAudioCue::HitmarkerNormal,
        PlayAudioCue::HitmarkerCrit,
        PlayAudioCue::ActionSkillTurretDeploy,
        PlayAudioCue::ActionSkillCloak,
        PlayAudioCue::FootstepSnow,
        PlayAudioCue::FootstepMetal,
        PlayAudioCue::FootstepDirt,
    ];

    /// Maps a [`WeaponFamily`] to its corresponding weapon-fire cue.
    pub const fn weapon_fire(family: WeaponFamily) -> Self {
        match family {
            WeaponFamily::Pistol => PlayAudioCue::WeaponFirePistol,
            WeaponFamily::Smg => PlayAudioCue::WeaponFireSmg,
            WeaponFamily::AssaultRifle => PlayAudioCue::WeaponFireAssaultRifle,
            WeaponFamily::Shotgun => PlayAudioCue::WeaponFireShotgun,
            WeaponFamily::SniperRifle => PlayAudioCue::WeaponFireSniper,
            WeaponFamily::Launcher => PlayAudioCue::WeaponFireLauncher,
        }
    }

    /// Concise diagnostic label for this cue.
    pub const fn label(self) -> &'static str {
        match self {
            PlayAudioCue::WeaponFirePistol => "weapon_fire_pistol",
            PlayAudioCue::WeaponFireSmg => "weapon_fire_smg",
            PlayAudioCue::WeaponFireAssaultRifle => "weapon_fire_assault_rifle",
            PlayAudioCue::WeaponFireShotgun => "weapon_fire_shotgun",
            PlayAudioCue::WeaponFireSniper => "weapon_fire_sniper",
            PlayAudioCue::WeaponFireLauncher => "weapon_fire_launcher",
            PlayAudioCue::WeaponReload => "weapon_reload",
            PlayAudioCue::WeaponEquip => "weapon_equip",
            PlayAudioCue::PhaselockCast => "phaselock_cast",
            PlayAudioCue::PhaselockMiss => "phaselock_miss",
            PlayAudioCue::PhaselockEnd => "phaselock_end",
            PlayAudioCue::Footstep => "footstep",
            PlayAudioCue::Jump => "jump",
            PlayAudioCue::Land => "land",
            PlayAudioCue::DoorOpen => "door_open",
            PlayAudioCue::DoorClose => "door_close",
            PlayAudioCue::ChestOpen => "chest_open",
            PlayAudioCue::PickupCash => "pickup_cash",
            PlayAudioCue::PickupAmmo => "pickup_ammo",
            PlayAudioCue::PickupHealth => "pickup_health",
            PlayAudioCue::PickupWeapon => "pickup_weapon",
            PlayAudioCue::VendorOpen => "vendor_open",
            PlayAudioCue::VendorBuy => "vendor_buy",
            PlayAudioCue::VendorSell => "vendor_sell",
            PlayAudioCue::VendorDenied => "vendor_denied",
            PlayAudioCue::VendorClose => "vendor_close",
            PlayAudioCue::InventoryOpen => "inventory_open",
            PlayAudioCue::InventoryClose => "inventory_close",
            PlayAudioCue::InventoryEquip => "inventory_equip",
            PlayAudioCue::InventoryDrop => "inventory_drop",
            PlayAudioCue::UiClick => "ui_click",
            PlayAudioCue::SanctuaryAmbience => "sanctuary_ambience",
            PlayAudioCue::ShieldDepleted => "shield_depleted",
            PlayAudioCue::ShieldRechargeStart => "shield_recharge_start",
            PlayAudioCue::ShieldFull => "shield_full",
            PlayAudioCue::CritHit => "crit_hit",
            PlayAudioCue::EnemyHit => "enemy_hit",
            PlayAudioCue::EnemyDeath => "enemy_death",
            PlayAudioCue::FfylEnter => "ffyl_enter",
            PlayAudioCue::SecondWind => "second_wind",
            PlayAudioCue::RespawnWarp => "respawn_warp",
            PlayAudioCue::MissionAccept => "mission_accept",
            PlayAudioCue::MissionObjective => "mission_objective",
            PlayAudioCue::MissionComplete => "mission_complete",
            PlayAudioCue::LevelUp => "level_up",
            PlayAudioCue::SkillSpend => "skill_spend",
            PlayAudioCue::FastTravelOpen => "fast_travel_open",
            PlayAudioCue::PauseOpen => "pause_open",
            PlayAudioCue::PauseClose => "pause_close",
            PlayAudioCue::GrenadeThrow => "grenade_throw",
            PlayAudioCue::GrenadeBounce => "grenade_bounce",
            PlayAudioCue::GrenadeExplosion => "grenade_explosion",
            PlayAudioCue::MeleeSwing => "melee_swing",
            PlayAudioCue::MeleeImpact => "melee_impact",
            PlayAudioCue::HitmarkerNormal => "hitmarker_normal",
            PlayAudioCue::HitmarkerCrit => "hitmarker_crit",
            PlayAudioCue::ActionSkillTurretDeploy => "action_skill_turret_deploy",
            PlayAudioCue::ActionSkillCloak => "action_skill_cloak",
            PlayAudioCue::FootstepSnow => "footstep_snow",
            PlayAudioCue::FootstepMetal => "footstep_metal",
            PlayAudioCue::FootstepDirt => "footstep_dirt",
        }
    }
}

/// Ordered candidate BL2 Wwise `AkEvent` names for `cue`.
///
/// Every candidate below was verified against an installed Borderlands 2 base-game `.pck` archive set
/// (`Startup_SFX`, `Sanctuary_P_SFX`, and shared player/UI banks). [`PlayAudioBridge`] tries candidates in order
/// and caches the first event that resolves and decodes cleanly.
pub const fn cue_candidates(cue: PlayAudioCue) -> &'static [&'static str] {
    match cue {
        PlayAudioCue::WeaponFirePistol => &[
            "Ak_Play_Wep_Pistol_Maliwan_Shot",
            "Ak_Play_Wep_Pistol_Vladof_Shot",
            "Ak_Play_Wep_Pistol_Hyperion_Shot",
            "Ak_Play_Wep_Pistol_Dahl_Shot",
            "Ak_Play_Wep_Pistol_Jakobs_Shot",
        ],
        PlayAudioCue::WeaponFireSmg => &[
            "Ak_Play_Wep_SMG_Dahl_Shot_Short",
            "Ak_Play_Wep_SMG_Hyperion_Shot_Short",
            "Ak_Play_Wep_SMG_BT_Shot_Short",
            "Ak_Play_Wep_SMG_Alien_Shot_Short",
        ],
        PlayAudioCue::WeaponFireAssaultRifle => &[
            "Ak_Play_Wep_Rifle_Dahl_Shot",
            "Ak_Play_Wep_Rifle_Vladof_Shot_Short",
            "Ak_Play_Wep_Rifle_Jakobs_Shot",
            "Ak_Play_Wep_Rifle_Bandit_Shot_Short",
        ],
        PlayAudioCue::WeaponFireShotgun => &[
            "Ak_Play_Wep_Shotgun_Tediore_Shot",
            "Ak_Play_Wep_Shotgun_Jakobs_Shot",
            "Ak_Play_Wep_Shotgun_Hyperion_Shot",
            "Ak_Play_Wep_Shotgun_Torgue_Shot",
        ],
        PlayAudioCue::WeaponFireSniper => &[
            "Ak_Play_wep_Sniper_Jakobs_shot",
            "Ak_Play_wep_Sniper_Dahl_shot",
            "Ak_Play_wep_Sniper_Maliwan_shot",
            "Ak_Play_wep_Sniper_Hyperion_shot",
        ],
        PlayAudioCue::WeaponFireLauncher => &[
            "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
            "Ak_Play_Wep_Rocket_Launcher_Vladof_Shot",
            "Ak_Play_Wep_Rocket_Launcher_Maliwan_Shot",
            "Ak_Play_Wep_Rocket_Launcher_BT_Shot",
        ],
        PlayAudioCue::WeaponReload => &[
            "Ak_Play_Wep_Pistol_Maliwan_Clip_Out",
            "Ak_Play_Wep_Pistol_Maliwan_Clip_In",
            "Ak_Play_Wep_SMG_Dahl_Reload_Insert",
            "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In",
        ],
        PlayAudioCue::WeaponEquip => &[
            "Ak_Play_Obj_Pickup_Equip_Pistol",
            "Ak_Play_Obj_Pickup_Equip_SMG",
            "Ak_Play_Obj_Pickup_Equip_Rifle",
            "Ak_Play_Obj_Pickup_Equip_Shotgun",
            "Ak_Play_Fol_Player_Weapon_Up",
        ],
        PlayAudioCue::PhaselockCast => &[
            "Ak_Play_FX_Player_Phaselock_Activate",
            "Ak_Play_FX_GameContentOnly_Phaselock_Activate",
        ],
        PlayAudioCue::PhaselockMiss => &[
            "Ak_Play_FX_Maya_Phaselock_False_Start",
            "Ak_Play_FX_Player_Phaselock_Miss",
        ],
        PlayAudioCue::PhaselockEnd => &[
            "Ak_Play_FX_Player_Phaselock_Collapse",
            "Ak_Play_FX_GameContentOnly_Phaselock_Collapse",
        ],
        PlayAudioCue::Footstep => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
            "Ak_Play_Fs_Ladder",
        ],
        PlayAudioCue::Jump => &[
            "Ak_Play_Fs_Jump",
            "Ak_Play_Foley_Armor_Jump",
        ],
        PlayAudioCue::Land => &[
            "Ak_Play_Fs_Land",
            "Ak_Play_Foley_Armor_Land",
        ],
        PlayAudioCue::DoorOpen => &[
            "Ak_Play_Door_Wood_Open",
            "Ak_Play_Obj_Door_BlackMarket_Slider_Open",
            "Ak_Play_Seq_Ep04_anim_GenericDoor_open",
        ],
        PlayAudioCue::DoorClose => &[
            "Ak_Play_Door_Wood_Close",
            "Ak_Play_Obj_Door_BlackMarket_Slider_Close",
            "Ak_Play_Seq_Ep04_anim_GenericDoor_close",
        ],
        PlayAudioCue::ChestOpen => &[
            "Ak_Play_Chest_Open_01",
            "Ak_Play_Metal_Crate_Open",
            "Ak_Play_Locker_Open",
            "Ak_Play_obj_Chest_Ammo_Open",
        ],
        PlayAudioCue::PickupCash => &[
            "Ak_Play_Obj_Pickup_Cash",
            "Ak_Play_Obj_Pickup_Eridium",
        ],
        PlayAudioCue::PickupAmmo => &[
            "Ak_Play_Obj_Pickup_Ammo",
            "Ak_Play_Obj_Drop_Ammo",
        ],
        PlayAudioCue::PickupHealth => &[
            "Ak_Play_Obj_Pickup_Health",
            "Ak_Play_Obj_Drop_Health",
        ],
        PlayAudioCue::PickupWeapon => &[
            "Ak_Play_Obj_Pickup_Pistol",
            "Ak_Play_Obj_Pickup_SMG",
            "Ak_Play_Obj_Pickup_Rifle",
            "Ak_Play_Obj_Pickup_Shotgun",
        ],
        PlayAudioCue::VendorOpen => &[
            "Ak_Play_UI_Vending_Open",
            "Ak_Play_UI_BackMenu_Open_Main",
        ],
        PlayAudioCue::VendorBuy => &[
            "Ak_Play_UI_Vending_Buy",
            "Ak_Play_UI_Generic_Confirm",
        ],
        PlayAudioCue::VendorSell => &[
            "Ak_Play_UI_Vending_Sell",
            "Ak_Play_UI_Generic_Confirm",
        ],
        PlayAudioCue::VendorDenied => &[
            "Ak_Play_UI_Vending_No_Money",
            "Ak_Play_Obj_Button_Fail",
            "Ak_Play_UI_Fast_Travel_Invalid_Location",
        ],
        PlayAudioCue::VendorClose => &[
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::InventoryOpen => &[
            "Ak_Play_UI_BackMenu_Open_Main",
            "Ak_Play_UI_Vending_Open",
        ],
        PlayAudioCue::InventoryClose => &[
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::InventoryEquip => &[
            "Ak_Play_Obj_Pickup_Equip_Pistol",
            "Ak_Play_Fol_Player_Weapon_Up",
        ],
        PlayAudioCue::InventoryDrop => &[
            "Ak_Play_Obj_Drop_Ammo",
            "Ak_Play_Obj_Pickup_Pistol",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::UiClick => &[
            "Ak_Play_UI_Generic_InGame_Select",
            "Ak_Play_UI_Generic_Confirm",
            "Ak_Play_UI_Generic_InGame_Movement",
        ],
        PlayAudioCue::SanctuaryAmbience => &[
            "Ak_Play_map_Sanctuary_Wind_Soft_01_lp",
            "Ak_Play_map_Sanctuary_amb_Gun_Stairs",
            "Ak_Play_map_Sanct_amb_Roland_entrance_01_lp",
            "Ak_Play_map_Sanctuary_amb_Roland_WaitRm",
        ],
        PlayAudioCue::ShieldDepleted => &[
            "Ak_Play_UI_Shield_Power_Down",
            "Ak_Play_UI_Shield_Impact",
        ],
        PlayAudioCue::ShieldRechargeStart => &[
            "Ak_Play_UI_Shield_Power_Up",
            "Ak_Play_FX_Player_Shield_Nova_Power_On",
        ],
        PlayAudioCue::ShieldFull => &[
            "Ak_Play_UI_Shield_Confirm",
            "Ak_Play_UI_Shield_Booster",
        ],
        PlayAudioCue::CritHit => &[
            "Ak_Play_FX_Assassin_Bore_Impact",
            "Ak_Play_Mon_Loader_Damage_Critical",
            "Ak_Play_UI_Shield_Roid_Buff_Hit",
        ],
        PlayAudioCue::EnemyHit => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_Imp_Axe_Flesh",
            "Ak_Play_wep_melee_BladedWeap_hit",
        ],
        PlayAudioCue::EnemyDeath => &[
            "Ak_Play_Gib_Explosion",
            "Ak_Play_Imp_BodyFall",
            "Ak_Play_Mon_Loader_Death_Impact",
        ],
        PlayAudioCue::FfylEnter => &[
            "Ak_Play_UI_Alert_CoOp_Buddy_Down",
            "Ak_Play_FX_Player_Down_State",
        ],
        PlayAudioCue::SecondWind => &[
            "Ak_Play_UI_HUD_Second_Wind",
            "Ak_Play_UI_HUD_Active_Ready",
        ],
        PlayAudioCue::RespawnWarp => &[
            "Ak_Play_Portal_Enter",
            "Ak_Play_FX_Death_and_Dying_Materialization_3D",
            "Ak_Play_UI_Inventory_FX_Player_Rez",
        ],
        PlayAudioCue::MissionAccept => &[
            "Ak_Play_UI_HUD_New_MIssion",
            "Ak_Play_UI_Accept_Mission_03",
        ],
        PlayAudioCue::MissionObjective => &[
            "Ak_Play_UI_HUD_Objective_Increment",
            "Ak_Play_UI_HUD_Objective_Success",
            "Ak_Play_UI_HUD_New_Objective",
        ],
        PlayAudioCue::MissionComplete => &[
            "Ak_Play_UI_HUD_Mission_Complete",
            "Ak_Play_UI_Mission_Reward",
        ],
        PlayAudioCue::LevelUp => &[
            "Ak_Play_UI_Alert_Level_Up",
            "Ak_Play_UI_Badass_Rank_Up",
        ],
        PlayAudioCue::SkillSpend => &[
            "Ak_Play_UI_Skills_Buy_Point_1",
            "Ak_Play_UI_Skills_Buy_Action_Ability",
            "Ak_Play_UI_Skills_Buy_Point_2",
        ],
        PlayAudioCue::FastTravelOpen => &[
            "Ak_Play_UI_FastTravel_Open",
            "Ak_Play_Fast_Travel_Open",
            "Ak_Play_UI_HUD_FastTravel_Request",
        ],
        PlayAudioCue::PauseOpen => &[
            "Ak_Play_UI_Generic_InGame_SubMenu_Open",
            "Ak_Play_UI_BackMenu_Open_Main",
        ],
        PlayAudioCue::PauseClose => &[
            "Ak_Play_UI_Generic_InGame_Close",
            "Ak_Play_UI_BackMenu_Close_Main",
            "Ak_Play_UI_Generic_Back",
        ],
        PlayAudioCue::GrenadeThrow => &[
            "Ak_Play_Wep_Shotgun_Tediore_Reload_Throw",
            "Ak_Play_Wep_Rifle_Tediore_Reload_Throw",
            "Ak_Play_Mon_Loader_Grenade_Throw",
        ],
        PlayAudioCue::GrenadeBounce => &[
            "Ak_Play_Imp_Grenade_Rubber",
            "Ak_Play_Imp_Grenade_Roll",
        ],
        PlayAudioCue::GrenadeExplosion => &[
            "Ak_Play_Grenade_Explosion",
            "Ak_Play_Exp_Elemental_Explosive_LG",
            "Ak_Play_Exp_Elemental_Explosive_MED",
            "Ak_Play_Explosive_Blast_Large",
        ],
        PlayAudioCue::MeleeSwing => &[
            "Ak_Play_wep_melee_Maya_swing",
            "Ak_Play_Wep_Melee_Generic_Attack",
            "Ak_Play_wep_melee_Axton_swing",
            "Ak_Play_wep_melee_Zero_swing",
        ],
        PlayAudioCue::MeleeImpact => &[
            "Ak_Play_wep_melee_Maya_hit",
            "Ak_Play_wep_melee_BladedWeap_hit",
            "Ak_Play_wep_melee_Merc_impact",
            "Ak_Play_wep_melee_Axton_hit",
            "Ak_Play_wep_melee_Zero_hit",
        ],
        PlayAudioCue::HitmarkerNormal => &[
            "Ak_Play_Imp_Bullets",
            "Ak_Play_UI_Shield_Impact",
            "Ak_Play_UI_Generic_InGame_Select",
        ],
        PlayAudioCue::HitmarkerCrit => &[
            "Ak_Play_FX_Assassin_Bore_Impact",
            "Ak_Play_Mon_Loader_Damage_Critical",
            "Ak_Play_UI_Shield_Roid_Buff_Hit",
        ],
        PlayAudioCue::ActionSkillTurretDeploy => &[
            "Ak_Play_Wep_Soldier_Turret_Deploy",
            "Ak_Play_Wep_Soldier_Turret_Charge",
            "Ak_Play_Wep_Soldier_Turret_Release",
        ],
        PlayAudioCue::ActionSkillCloak => &[
            "Ak_Play_FX_Assassin_ActionSkill_Start",
            "Ak_Play_FX_Assassin_Deception_Ending",
        ],
        PlayAudioCue::FootstepSnow => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepMetal => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
        PlayAudioCue::FootstepDirt => &[
            "Ak_Play_Fs_Walk",
            "Ak_Play_Fs_Run",
        ],
    }
}

/// Default relative linear playback gain for `cue` (**UNVERIFIED** host stand-in mix levels).
///
/// Borderlands 2 mixes audio through Wwise buses, RTPC curves, distance attenuation, and voice ducking that are
/// not yet modelled; these linear gains prevent full-scale Vorbis SFX from clipping harshly on first listen.
pub const fn cue_default_gain(cue: PlayAudioCue) -> f32 {
    match cue {
        PlayAudioCue::WeaponFirePistol => 0.54,
        PlayAudioCue::WeaponFireSmg => 0.50,
        PlayAudioCue::WeaponFireAssaultRifle => 0.55,
        PlayAudioCue::WeaponFireShotgun => 0.58,
        PlayAudioCue::WeaponFireSniper => 0.58,
        PlayAudioCue::WeaponFireLauncher => 0.62,
        PlayAudioCue::WeaponReload => 0.46,
        PlayAudioCue::WeaponEquip => 0.45,
        PlayAudioCue::PhaselockCast => 0.60,
        PlayAudioCue::PhaselockMiss => 0.56,
        PlayAudioCue::PhaselockEnd => 0.56,
        PlayAudioCue::Footstep => 0.22,
        PlayAudioCue::Jump => 0.28,
        PlayAudioCue::Land => 0.34,
        PlayAudioCue::DoorOpen => 0.48,
        PlayAudioCue::DoorClose => 0.48,
        PlayAudioCue::ChestOpen => 0.50,
        PlayAudioCue::PickupCash => 0.46,
        PlayAudioCue::PickupAmmo => 0.45,
        PlayAudioCue::PickupHealth => 0.46,
        PlayAudioCue::PickupWeapon => 0.46,
        PlayAudioCue::VendorOpen => 0.44,
        PlayAudioCue::VendorBuy => 0.45,
        PlayAudioCue::VendorSell => 0.45,
        PlayAudioCue::VendorDenied => 0.45,
        PlayAudioCue::VendorClose => 0.42,
        PlayAudioCue::InventoryOpen => 0.44,
        PlayAudioCue::InventoryClose => 0.42,
        PlayAudioCue::InventoryEquip => 0.45,
        PlayAudioCue::InventoryDrop => 0.44,
        PlayAudioCue::UiClick => 0.40,
        PlayAudioCue::SanctuaryAmbience => 0.18,
        PlayAudioCue::ShieldDepleted => 0.56,
        PlayAudioCue::ShieldRechargeStart => 0.46,
        PlayAudioCue::ShieldFull => 0.48,
        PlayAudioCue::CritHit => 0.54,
        PlayAudioCue::EnemyHit => 0.44,
        PlayAudioCue::EnemyDeath => 0.52,
        PlayAudioCue::FfylEnter => 0.62,
        PlayAudioCue::SecondWind => 0.62,
        PlayAudioCue::RespawnWarp => 0.58,
        PlayAudioCue::MissionAccept => 0.50,
        PlayAudioCue::MissionObjective => 0.48,
        PlayAudioCue::MissionComplete => 0.56,
        PlayAudioCue::LevelUp => 0.62,
        PlayAudioCue::SkillSpend => 0.48,
        PlayAudioCue::FastTravelOpen => 0.48,
        PlayAudioCue::PauseOpen => 0.44,
        PlayAudioCue::PauseClose => 0.42,
        PlayAudioCue::GrenadeThrow => 0.48,
        PlayAudioCue::GrenadeBounce => 0.42,
        PlayAudioCue::GrenadeExplosion => 0.64,
        PlayAudioCue::MeleeSwing => 0.48,
        PlayAudioCue::MeleeImpact => 0.54,
        PlayAudioCue::HitmarkerNormal => 0.42,
        PlayAudioCue::HitmarkerCrit => 0.56,
        PlayAudioCue::ActionSkillTurretDeploy => 0.60,
        PlayAudioCue::ActionSkillCloak => 0.58,
        PlayAudioCue::FootstepSnow => 0.24,
        PlayAudioCue::FootstepMetal => 0.24,
        PlayAudioCue::FootstepDirt => 0.22,
    }
}

/// Preferred Wwise switch IDs (priority order) for resolving `cue` through bank-v62 `SwitchCntr` (`0x06`) objects.
///
/// - Player movement cues (`Footstep`, `Jump`, `Land`) select `FirstPerson` (`FirstOrThirdPerson`) plus `PM_Concrete`
///   (`Ground_Textures`), matching Sanctuary's `PhysMat_Concrete` pavement so footsteps play only clean concrete steps
///   instead of 147 mixed water/snow/mud/ice/flesh/3rd-person clips.
/// - All other player-centric cues prefer `FirstPerson`.
pub const fn cue_switches(cue: PlayAudioCue) -> &'static [u32] {
    match cue {
        PlayAudioCue::Footstep | PlayAudioCue::Jump | PlayAudioCue::Land => {
            &[SWITCH_FIRST_PERSON, SWITCH_PM_CONCRETE]
        }
        PlayAudioCue::FootstepSnow => &[SWITCH_FIRST_PERSON, SWITCH_PM_SNOW],
        PlayAudioCue::FootstepMetal => &[SWITCH_FIRST_PERSON, SWITCH_PM_METAL_SOLID],
        PlayAudioCue::FootstepDirt => &[SWITCH_FIRST_PERSON, SWITCH_PM_DIRT],
        _ => &[SWITCH_FIRST_PERSON],
    }
}

/// Borderlands 2 weapon manufacturer classification for per-weapon Wwise event attribution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WeaponManufacturerAudio {
    Maliwan,
    Vladof,
    Jakobs,
    Hyperion,
    Dahl,
    Torgue,
    Bandit,
    Tediore,
    Unknown,
}

impl WeaponManufacturerAudio {
    /// Parses a manufacturer display string (e.g. `"Vladof"`, `"Bandit"`, `"Torgue"`) case-insensitively.
    pub fn parse(raw: &str) -> Self {
        let lower = raw.trim().to_ascii_lowercase();
        if lower.contains("maliwan") {
            Self::Maliwan
        } else if lower.contains("vladof") {
            Self::Vladof
        } else if lower.contains("jakobs") {
            Self::Jakobs
        } else if lower.contains("hyperion") {
            Self::Hyperion
        } else if lower.contains("dahl") {
            Self::Dahl
        } else if lower.contains("torgue") {
            Self::Torgue
        } else if lower.contains("bandit") || lower.contains("scav") || lower == "bt" {
            Self::Bandit
        } else if lower.contains("tediore") {
            Self::Tediore
        } else {
            Self::Unknown
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Maliwan => "Maliwan",
            Self::Vladof => "Vladof",
            Self::Jakobs => "Jakobs",
            Self::Hyperion => "Hyperion",
            Self::Dahl => "Dahl",
            Self::Torgue => "Torgue",
            Self::Bandit => "Bandit",
            Self::Tediore => "Tediore",
            Self::Unknown => "Unknown",
        }
    }
}

/// Compact weapon audio routing key extracted from [`LoadoutHudView`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WeaponAudioProfile {
    pub family: WeaponFamily,
    pub manufacturer: WeaponManufacturerAudio,
    pub is_etech: bool,
}

impl Default for WeaponAudioProfile {
    fn default() -> Self {
        Self {
            family: WeaponFamily::Pistol,
            manufacturer: WeaponManufacturerAudio::Unknown,
            is_etech: false,
        }
    }
}

impl WeaponAudioProfile {
    pub fn from_loadout_hud(hud: Option<&LoadoutHudView>) -> Self {
        let Some(hud) = hud else {
            return Self::default();
        };
        Self {
            family: hud.weapon_family,
            manufacturer: WeaponManufacturerAudio::parse(&hud.manufacturer),
            is_etech: is_etech_weapon(&hud.title, &hud.weapon_type, &hud.rarity_name),
        }
    }
}

/// Detects Borderlands 2 E-Tech (Alien barrel) weapons from HUD metadata (`title`, `weapon_type`, `rarity_name`).
///
/// Uses whole-word matching for canonical E-Tech barrel titles (`Dart`, `Spiker`, `Blaster`, `Splatgun`, `Railer`,
/// `PBFG`, `Topneaa`, `Moloko`, `Longbow`) plus substring checks for `"plasma caster"`, `"prazma"`, `"e-tech"`,
/// `"etech"`, and `"alien"` (**UNVERIFIED** host heuristic until barrel audio properties are read directly).
pub fn is_etech_weapon(title: &str, weapon_type: &str, rarity_name: &str) -> bool {
    let check_marker = |s: &str| {
        let lower = s.to_ascii_lowercase();
        lower.contains("e-tech")
            || lower.contains("etech")
            || lower.contains("e_tech")
            || lower.contains("alien")
            || lower.contains("plasma caster")
            || lower.contains("prazma")
    };
    if check_marker(rarity_name) || check_marker(weapon_type) || check_marker(title) {
        return true;
    }
    let lower_title = title.to_ascii_lowercase();
    for word in lower_title.split(|c: char| !c.is_ascii_alphanumeric()) {
        if matches!(
            word,
            "dart" | "spiker" | "blaster" | "splatgun" | "railer" | "pbfg" | "topneaa" | "moloko" | "longbow"
        ) {
            return true;
        }
    }
    false
}

/// Ordered verified BL2 Wwise firing `AkEvent` candidates for `(family, manufacturer, is_etech)`.
///
/// Every event name below was scanned from `Startup.upk` and verified to resolve in `Startup_SFX` with a
/// `FirstOrThirdPerson` `SwitchCntr` (`FirstPerson` branch) and decode cleanly via `ww2ogg` + `lewton`.
pub const fn weapon_fire_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
    is_etech: bool,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => {
            if is_etech {
                match manufacturer {
                    M::Vladof => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Vladof_Shot"],
                    M::Maliwan => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Hyperion_Shot"],
                    M::Dahl => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Dahl_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_BT_Shot"],
                    M::Tediore => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Tediore_Shot"],
                    _ => &["Ak_Play_Wep_Pistol_Alien_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                }
            } else {
                match manufacturer {
                    M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Pistol_BT_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Tediore => &["Ak_Play_Wep_Pistol_Tediore_Shot", "Ak_Play_Wep_Pistol_Maliwan_Shot"],
                    M::Unknown => cue_candidates(PlayAudioCue::WeaponFirePistol),
                }
            }
        }
        WeaponFamily::Smg => {
            if is_etech {
                &["Ak_Play_Wep_SMG_Alien_Shot_Short", "Ak_Play_Wep_SMG_Maliwan_Shot_Short"]
            } else {
                match manufacturer {
                    M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Bandit => &["Ak_Play_Wep_SMG_BT_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    M::Tediore => &["Ak_Play_Wep_SMG_Tediore_Shot_Short", "Ak_Play_Wep_SMG_Dahl_Shot_Short"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireSmg),
                }
            }
        }
        WeaponFamily::AssaultRifle => {
            if is_etech {
                &["Ak_Play_Wep_Rifle_Alien_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"]
            } else {
                match manufacturer {
                    M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Shot", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Rifle_Bandit_Shot_Short", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Shot_Long", "Ak_Play_Wep_Rifle_Dahl_Shot"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireAssaultRifle),
                }
            }
        }
        WeaponFamily::Shotgun => {
            if is_etech {
                &["Ak_Play_Wep_Shotgun_Alien_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"]
            } else {
                match manufacturer {
                    M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Hyperion => &["Ak_Play_Wep_Shotgun_Hyperion_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Torgue => &["Ak_Play_Wep_Shotgun_Torgue_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Shot", "Ak_Play_Wep_Shotgun_Tediore_Shot"],
                    _ => cue_candidates(PlayAudioCue::WeaponFireShotgun),
                }
            }
        }
        WeaponFamily::SniperRifle => {
            // BL2 has no separate Play_Wep_Sniper_Alien_Shot in Audio_Banks.pck; E-Tech railers prefer Maliwan's
            // energy sniper shot when manufacturer is unknown, or the manufacturer's verified sniper shot otherwise.
            match manufacturer {
                M::Jakobs => &["Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Dahl => &["Ak_Play_wep_Sniper_Dahl_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Maliwan => &["Ak_Play_wep_Sniper_Maliwan_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Hyperion => &["Ak_Play_wep_Sniper_Hyperion_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                M::Vladof => &["Ak_Play_wep_Sniper_Vladof_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                _ if is_etech => &["Ak_Play_wep_Sniper_Maliwan_shot", "Ak_Play_wep_Sniper_Jakobs_shot"],
                _ => cue_candidates(PlayAudioCue::WeaponFireSniper),
            }
        }
        WeaponFamily::Launcher => {
            if is_etech {
                &["Ak_Play_Wep_Rocket_Launcher_Alien_Shot", "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot"]
            } else {
                match manufacturer {
                    M::Torgue => &["Ak_Play_Wep_Rocket_Launcher_Torgue_Shot"],
                    M::Vladof => &[
                        "Ak_Play_Wep_Rocket_Launcher_Vladof_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Maliwan => &[
                        "Ak_Play_Wep_Rocket_Launcher_Maliwan_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Bandit => &[
                        "Ak_Play_Wep_Rocket_Launcher_BT_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    M::Tediore => &[
                        "Ak_Play_Wep_Rocket_Launcher_Tediore_Shot",
                        "Ak_Play_Wep_Rocket_Launcher_Torgue_Shot",
                    ],
                    _ => cue_candidates(PlayAudioCue::WeaponFireLauncher),
                }
            }
        }
    }
}

/// Ordered verified BL2 Wwise reload `AkEvent` candidates for `(family, manufacturer)`.
pub const fn weapon_reload_candidates(
    family: WeaponFamily,
    manufacturer: WeaponManufacturerAudio,
) -> &'static [&'static str] {
    use WeaponManufacturerAudio as M;
    match family {
        WeaponFamily::Pistol => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Pistol_Vladof_Clip_In", "Ak_Play_Wep_Pistol_Vladof_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Pistol_Jakobs_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Hyperion => &["Ak_Play_Wep_Pistol_Hyperion_Clip_In", "Ak_Play_Wep_Pistol_Hyperion_Clip_Out"],
            M::Dahl => &["Ak_Play_Wep_Pistol_Dahl_Clip_In", "Ak_Play_Wep_Pistol_Dahl_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Pistol_Torgue_Clip_In", "Ak_Play_Wep_Pistol_Torgue_Cyl_Open"],
            M::Bandit => &["Ak_Play_Wep_Pistol_BT_Clip_In", "Ak_Play_Wep_Pistol_BT_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", "Ak_Play_Wep_Pistol_Maliwan_Clip_In"],
            M::Unknown => &["Ak_Play_Wep_Pistol_Maliwan_Clip_In", "Ak_Play_Wep_Pistol_Maliwan_Clip_Out"],
        },
        WeaponFamily::Smg => match manufacturer {
            M::Maliwan => &["Ak_Play_Wep_SMG_Maliwan_Reload_Insert", "Ak_Play_Wep_SMG_Maliwan_Reload_Eject"],
            M::Dahl => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert", "Ak_Play_Wep_SMG_Dahl_Reload_Eject"],
            M::Hyperion => &["Ak_Play_Wep_SMG_Hyperion_Reload_Insert", "Ak_Play_Wep_SMG_Hyperion_Reload_Eject"],
            M::Bandit => &["Ak_Play_Wep_SMG_BT_Reload_Insert", "Ak_Play_Wep_SMG_BT_Reload_Eject"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_SMG_Dahl_Reload_Insert"],
            _ => &["Ak_Play_Wep_SMG_Dahl_Reload_Insert", "Ak_Play_Wep_SMG_Maliwan_Reload_Insert"],
        },
        WeaponFamily::AssaultRifle => match manufacturer {
            M::Dahl => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In", "Ak_Play_Wep_Rifle_Dahl_Reload_Clip_Out"],
            M::Vladof => &["Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_Out"],
            M::Jakobs => &["Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In", "Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_Out"],
            M::Torgue => &["Ak_Play_Wep_Rifle_Torgue_Reload_Clip_In", "Ak_Play_Wep_Rifle_Torgue_Reload_Clip_Out"],
            M::Bandit => &["Ak_Play_Wep_Rifle_BT_Clip_In", "Ak_Play_Wep_Rifle_BT_Clip_Out"],
            M::Tediore => &["Ak_Play_Wep_Rifle_Tediore_Reload_Throw", "Ak_Play_Wep_Rifle_Tediore_Reload"],
            _ => &["Ak_Play_Wep_Rifle_Dahl_Reload_Clip_In", "Ak_Play_Wep_Rifle_Vladof_Reload_Clip_In"],
        },
        WeaponFamily::Shotgun => match manufacturer {
            M::Tediore => &["Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", "Ak_Play_Wep_Shotgun_Tediore_Reload"],
            M::Jakobs => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Jakobs_Reload_Open"],
            M::Hyperion => &[
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Hyperion_Reload_Eject",
            ],
            M::Torgue => &[
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Insert",
                "Ak_Play_Wep_Shotgun_Torgue_Reload_Eject",
            ],
            M::Bandit => &["Ak_Play_Wep_Shotgun_BT_Reload_Insert", "Ak_Play_Wep_Shotgun_BT_Reload_Start"],
            _ => &["Ak_Play_Wep_Shotgun_Jakobs_Reload_Load", "Ak_Play_Wep_Shotgun_Hyperion_Reload_Insert"],
        },
        WeaponFamily::SniperRifle => match manufacturer {
            M::Jakobs => &[
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Insert",
                "Ak_Play_Wep_Sniper_Jakobs_Reload_Bolt_Back",
            ],
            M::Dahl => &["Ak_Play_Wep_Sniper_Dahl_Reload_Eject", "Ak_Play_Wep_Sniper_Dahl_Reload_Insert"],
            M::Maliwan => &[
                "Ak_Play_Wep_Sniper_Reload_Maliwan_Insert",
                "Ak_Play_Wep_Sniper_Maliwan_Reload_Open",
            ],
            M::Hyperion => &[
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Insert",
                "Ak_Play_Wep_Sniper_Hyperion_Reload_Eject",
            ],
            M::Vladof => &["Ak_Play_Wep_Sniper_Vladof_Reload_Insert", "Ak_Play_Wep_Sniper_Vladof_Reload_Bolt"],
            _ => &["Ak_Play_Wep_Sniper_Jakobs_Reload_Insert", "Ak_Play_Wep_Sniper_Vladof_Reload_Insert"],
        },
        WeaponFamily::Launcher => match manufacturer {
            M::Torgue => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Eject",
            ],
            M::Vladof => &[
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Start",
            ],
            M::Maliwan => &[
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Load",
                "Ak_Play_Wep_Rocket_Launcher_Maliwan_Reload_Spin",
            ],
            M::Bandit => &[
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_Eject",
                "Ak_Play_Wep_Rocket_Launcher_BT_Reload_End",
            ],
            M::Tediore => &[
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload_Throw",
                "Ak_Play_Wep_Rocket_Launcher_Tediore_Reload",
            ],
            _ => &[
                "Ak_Play_Wep_Rocket_Launcher_Torgue_Reload_Insert",
                "Ak_Play_Wep_Rocket_Launcher_Vladof_Reload_Insert",
            ],
        },
    }
}

/// Ordered verified BL2 Wwise weapon-equip `AkEvent` candidates for `family`.
pub const fn weapon_equip_candidates(family: WeaponFamily) -> &'static [&'static str] {
    match family {
        WeaponFamily::Pistol => &["Ak_Play_Obj_Pickup_Equip_Pistol"],
        WeaponFamily::Smg => &["Ak_Play_Obj_Pickup_Equip_SMG", "Ak_Play_Obj_Pickup_Equip_Pistol"],
        WeaponFamily::AssaultRifle => &["Ak_Play_Obj_Pickup_Equip_Rifle", "Ak_Play_Obj_Pickup_Equip_SMG"],
        WeaponFamily::Shotgun => &["Ak_Play_Obj_Pickup_Equip_Shotgun", "Ak_Play_Obj_Pickup_Equip_Rifle"],
        WeaponFamily::SniperRifle => &["Ak_Play_Obj_Pickup_Equip_Rifle", "Ak_Play_Obj_Pickup_Equip_Shotgun"],
        WeaponFamily::Launcher => &["Ak_Play_Obj_Pickup_Equip_RL", "Ak_Play_Obj_Pickup_Equip_Shotgun"],
    }
}

/// Core frequent cues prewarmed at bridge startup `(cue, max_clips_per_event)`.
///
/// Starter weapon shots (5 sources each) are warmed in full so the very first trigger hits the decoded clip cache
/// in sub-millisecond time regardless of variation index; concrete footsteps + armor foley warm a bounded interleaved
/// slice so startup stays well under 1.5 s and within the clip cache budget.
const CORE_PREWARM_CUES: &[(PlayAudioCue, usize)] = &[
    (PlayAudioCue::WeaponFirePistol, 5),
    (PlayAudioCue::WeaponFireSmg, 2),
    (PlayAudioCue::WeaponFireAssaultRifle, 1),
    (PlayAudioCue::WeaponFireShotgun, 2),
    (PlayAudioCue::WeaponReload, 1),
    (PlayAudioCue::WeaponEquip, 1),
    (PlayAudioCue::Footstep, 2),
    (PlayAudioCue::Jump, 2),
    (PlayAudioCue::Land, 2),
    (PlayAudioCue::DoorOpen, 1),
    (PlayAudioCue::DoorClose, 1),
    (PlayAudioCue::PickupCash, 1),
    (PlayAudioCue::PickupAmmo, 1),
    (PlayAudioCue::PickupHealth, 1),
    (PlayAudioCue::PickupWeapon, 1),
    (PlayAudioCue::UiClick, 1),
    (PlayAudioCue::InventoryOpen, 1),
    (PlayAudioCue::InventoryClose, 1),
];

/// Starter-loadout specific weapon events prewarmed in addition to [`CORE_PREWARM_CUES`] so Maya's 4 rolled starter
/// weapons (Vladof E-Tech Dart Pistol, Dahl SMG, Jakobs AR, Tediore Shotgun) hit cache in microseconds on first use.
const STARTER_WEAPON_PREWARM_EVENTS: &[(&str, usize)] = &[
    ("Ak_Play_Wep_Pistol_Alien_Shot", 5),
    ("Ak_Play_Wep_Rifle_Jakobs_Shot", 2),
    ("Ak_Play_Wep_Pistol_Vladof_Clip_In", 1),
    ("Ak_Play_Wep_SMG_Dahl_Reload_Insert", 1),
    ("Ak_Play_Wep_Rifle_Jakobs_Reload_Clip_In", 1),
    ("Ak_Play_Wep_Shotgun_Tediore_Reload_Throw", 1),
    ("Ak_Play_Obj_Pickup_Equip_SMG", 1),
    ("Ak_Play_Obj_Pickup_Equip_Rifle", 1),
    ("Ak_Play_Obj_Pickup_Equip_Shotgun", 1),
];

/// Diagnostic counters reported by [`PlayAudioBridge::stats`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioBridgeStats {
    /// True when the underlying [`AudioEngine`] has a live OS `cpal` output stream.
    pub has_output_device: bool,
    /// Number of distinct [`PlayAudioCue`] variants with a cached winning BL2 event name.
    pub resolved_cues: usize,
    /// Number of `.wem` clips pre-decoded during bridge initialization.
    pub prewarmed_clips: usize,
    /// True when the map's ambient loop voice is currently active in the mixer.
    pub ambience_active: bool,
    /// Total number of cue triggers that successfully queued a voice in [`AudioEngine`].
    pub total_triggered: u64,
}

/// Bridges live [`Snapshot`] updates and explicit gameplay triggers to [`AudioEngine`].
pub struct PlayAudioBridge {
    engine: AudioEngine,
    resolved_cues: BTreeMap<PlayAudioCue, &'static str>,
    last_triggered_event: Option<&'static str>,
    prewarmed_clips: usize,
    ambience_active: bool,
    total_triggered: u64,
    last_frame_cues: Vec<PlayAudioCue>,
    last_arms_action: Option<ArmsAction>,
    last_weapon_slot: Option<usize>,
    phaselock_was_active: bool,
    last_eye: Option<[f32; 3]>,
    footstep_accum: f32,
    was_rising: bool,
    was_falling: bool,
    last_shield: Option<f32>,
    shield_was_recharging: bool,
    last_down_phase: DownPhase,
    last_second_wind_active: bool,
    last_pause_open: bool,
    last_exp_level: Option<i32>,
    footstep_surface: FootstepSurface,
}

impl PlayAudioBridge {
    /// Opens an optional live OS audio engine for `cooked_dir`, prewarms core frequent gameplay cues, and starts
    /// Sanctuary ambience when `map_name` contains `"sanctuary"` (case-insensitive).
    pub fn new(cooked_dir: &Path, map_name: &str) -> Self {
        let engine = AudioEngine::new_optional(cooked_dir);
        Self::from_engine(engine, map_name)
    }

    /// Creates a deterministic headless bridge (never opens hardware audio devices) for tests and `--slice-gate`.
    pub fn new_headless(cooked_dir: Option<&Path>, sample_rate: u32, map_name: &str) -> Self {
        let engine = AudioEngine::new_headless(cooked_dir, sample_rate);
        Self::from_engine(engine, map_name)
    }

    fn from_engine(engine: AudioEngine, map_name: &str) -> Self {
        let mut bridge = Self {
            engine,
            resolved_cues: BTreeMap::new(),
            last_triggered_event: None,
            prewarmed_clips: 0,
            ambience_active: false,
            total_triggered: 0,
            last_frame_cues: Vec::new(),
            last_arms_action: None,
            last_weapon_slot: None,
            phaselock_was_active: false,
            last_eye: None,
            footstep_accum: 0.0,
            was_rising: false,
            was_falling: false,
            last_shield: None,
            shield_was_recharging: false,
            last_down_phase: DownPhase::Alive,
            last_second_wind_active: false,
            last_pause_open: false,
            last_exp_level: None,
            footstep_surface: footstep_surface_for_map(map_name),
        };
        bridge.prewarm_core_cues();
        if map_name.to_ascii_lowercase().contains("sanctuary") {
            bridge.start_sanctuary_ambience();
        }
        bridge
    }

    fn prewarm_core_cues(&mut self) {
        if self.engine.store().is_none() {
            return;
        }
        for &(cue, max_clips) in CORE_PREWARM_CUES {
            let switches = cue_switches(cue);
            for &candidate in cue_candidates(cue) {
                let warmed = self.engine.prewarm_event_max_with_switches(candidate, switches, max_clips);
                if warmed > 0 {
                    self.resolved_cues.insert(cue, candidate);
                    self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed);
                    break;
                }
            }
        }
        for &(event_name, max_clips) in STARTER_WEAPON_PREWARM_EVENTS {
            let warmed = self
                .engine
                .prewarm_event_max_with_switches(event_name, &[SWITCH_FIRST_PERSON], max_clips);
            self.prewarmed_clips = self.prewarmed_clips.saturating_add(warmed);
        }
    }

    fn start_sanctuary_ambience(&mut self) -> bool {
        if self.engine.store().is_none() {
            return false;
        }
        let gain = cue_default_gain(PlayAudioCue::SanctuaryAmbience);
        let switches = cue_switches(PlayAudioCue::SanctuaryAmbience);
        for &candidate in cue_candidates(PlayAudioCue::SanctuaryAmbience) {
            if self
                .engine
                .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, candidate, switches, gain)
            {
                self.resolved_cues.insert(PlayAudioCue::SanctuaryAmbience, candidate);
                self.prewarmed_clips = self.prewarmed_clips.saturating_add(1);
                self.ambience_active = true;
                return true;
            }
        }
        false
    }

    /// Stops the Sanctuary ambient loop if active; returns `true` if a loop was stopped.
    pub fn stop_ambience(&mut self) -> bool {
        let stopped = self.engine.stop_loop(SANCTUARY_AMBIENCE_LOOP_TAG);
        self.ambience_active = false;
        stopped
    }

    /// Triggers `cue` at [`cue_default_gain`], caching the winning BL2 event name for fast repeat playback.
    ///
    /// Returns `true` if a voice was queued in [`AudioEngine`].
    pub fn trigger(&mut self, cue: PlayAudioCue) -> bool {
        self.trigger_with_gain(cue, cue_default_gain(cue))
    }

    /// Explicit helper alias for [`Self::trigger`] (used by combat/mission/UI callers firing one-shot cues directly).
    pub fn trigger_cue(&mut self, cue: PlayAudioCue) -> bool {
        self.trigger(cue)
    }

    /// Triggers `cue` spatialized at 3D world position `source` relative to `listener` using [`cue_default_gain`]
    /// and [`compute_spatial_gain_pan`] (**UNVERIFIED** host stand-in).
    ///
    /// Returns `true` if an audible voice was queued in [`AudioEngine`].
    pub fn trigger_spatial_cue(
        &mut self,
        cue: PlayAudioCue,
        listener: &SpatialAudioListener,
        source: [f64; 3],
        max_distance_uu: f32,
    ) -> bool {
        if !max_distance_uu.is_finite() || max_distance_uu <= 0.0 {
            return false;
        }
        let base_gain = cue_default_gain(cue);
        let ref_dist = DEFAULT_SPATIAL_REF_DISTANCE_UU.min(max_distance_uu * 0.25);
        let (spatial_gain, _) = compute_spatial_gain_pan(listener, source, base_gain, ref_dist, max_distance_uu);
        if spatial_gain <= 1e-4 {
            return false;
        }
        let switches = cue_switches(cue);
        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self
                .engine
                .play_event_spatial(cached, switches, listener, source, base_gain, max_distance_uu)
        {
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }
        for &candidate in cue_candidates(cue) {
            if self
                .engine
                .play_event_spatial(candidate, switches, listener, source, base_gain, max_distance_uu)
            {
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        false
    }

    /// Triggers `cue` with an explicit linear `gain`, caching the winning BL2 event name on first resolution.
    ///
    /// Returns `true` if a voice was queued in [`AudioEngine`].
    pub fn trigger_with_gain(&mut self, cue: PlayAudioCue, gain: f32) -> bool {
        let switches = cue_switches(cue);
        if cue == PlayAudioCue::SanctuaryAmbience {
            if let Some(&cached) = self.resolved_cues.get(&cue)
                && self
                    .engine
                    .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, cached, switches, gain)
            {
                self.ambience_active = true;
                self.last_triggered_event = Some(cached);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
            for &candidate in cue_candidates(cue) {
                if self
                    .engine
                    .play_looping_event_with_switches(SANCTUARY_AMBIENCE_LOOP_TAG, candidate, switches, gain)
                {
                    self.resolved_cues.insert(cue, candidate);
                    self.ambience_active = true;
                    self.last_triggered_event = Some(candidate);
                    self.total_triggered = self.total_triggered.saturating_add(1);
                    return true;
                }
            }
            return false;
        }

        if let Some(&cached) = self.resolved_cues.get(&cue)
            && self.engine.play_event_with_switches(cached, switches, gain)
        {
            self.last_triggered_event = Some(cached);
            self.total_triggered = self.total_triggered.saturating_add(1);
            return true;
        }

        for &candidate in cue_candidates(cue) {
            if self.engine.play_event_with_switches(candidate, switches, gain) {
                self.resolved_cues.insert(cue, candidate);
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        false
    }

    /// Triggers a weapon-fire sound tailored to `profile` (`(family, manufacturer, is_etech)`), falling back to
    /// the generic family cue if a synthetic archive only provides fallback events.
    pub fn trigger_weapon_fire(&mut self, profile: WeaponAudioProfile) -> bool {
        let cue = PlayAudioCue::weapon_fire(profile.family);
        let gain = cue_default_gain(cue);
        let primary = weapon_fire_candidates(profile.family, profile.manufacturer, profile.is_etech);
        self.trigger_candidates_with_fallback(primary, cue, gain)
    }

    /// Triggers a weapon-reload sound tailored to `profile` (`(family, manufacturer)`), falling back to
    /// [`PlayAudioCue::WeaponReload`].
    pub fn trigger_weapon_reload(&mut self, profile: WeaponAudioProfile) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponReload);
        let primary = weapon_reload_candidates(profile.family, profile.manufacturer);
        self.trigger_candidates_with_fallback(primary, PlayAudioCue::WeaponReload, gain)
    }

    /// Triggers a weapon-equip sound tailored to `family`, falling back to [`PlayAudioCue::WeaponEquip`].
    pub fn trigger_weapon_equip(&mut self, family: WeaponFamily) -> bool {
        let gain = cue_default_gain(PlayAudioCue::WeaponEquip);
        let primary = weapon_equip_candidates(family);
        self.trigger_candidates_with_fallback(primary, PlayAudioCue::WeaponEquip, gain)
    }

    fn trigger_candidates_with_fallback(
        &mut self,
        candidates: &'static [&'static str],
        fallback_cue: PlayAudioCue,
        gain: f32,
    ) -> bool {
        let switches = cue_switches(fallback_cue);
        for &candidate in candidates {
            if self.engine.play_event_with_switches(candidate, switches, gain) {
                self.last_triggered_event = Some(candidate);
                self.total_triggered = self.total_triggered.saturating_add(1);
                return true;
            }
        }
        self.trigger_with_gain(fallback_cue, gain)
    }

    /// Inspects `snap` and frame delta `dt` (seconds), triggering audio cues for shots, edge-detected arms actions,
    /// door cues, world interaction cues (chests, pickups, vendors), Phaselock collapse, and synthesized grounded
    /// footstep/jump/land movement.
    ///
    /// Returns the number of gameplay cues dispatched this frame (also available via [`Self::last_frame_cues`]).
    /// When running without Wwise archives (`cooked_dir == None`), cues are still detected and counted while
    /// playback degrades silently.
    pub fn sync_snapshot(&mut self, snap: &Snapshot, dt: f32) -> usize {
        self.last_frame_cues.clear();

        let weapon_profile = WeaponAudioProfile::from_loadout_hud(snap.loadout_hud.as_ref());

        // 1. Weapon fire (per-frame pulse on `snap.shot.this_frame`), routed by (family, manufacturer, is_etech).
        if snap.shot.as_ref().is_some_and(|s| s.this_frame) {
            self.last_frame_cues.push(PlayAudioCue::weapon_fire(weapon_profile.family));
            let _ = self.trigger_weapon_fire(weapon_profile);
        }

        // 2. Edge-detected arms actions (Reload / Equip / PhaselockCast; never machine-guns on held states).
        let current_action = match snap.arms_action {
            Some(ArmsAction::Idle) | None => None,
            other => other,
        };
        let slot_changed = snap.active_weapon_slot != self.last_weapon_slot
            && snap.active_weapon_slot.is_some();
        self.last_weapon_slot = snap.active_weapon_slot;

        if let Some(action) = current_action {
            let is_new_edge = Some(action) != self.last_arms_action
                || (action == ArmsAction::Equip && slot_changed);
            if is_new_edge {
                match action {
                    ArmsAction::Reload => {
                        self.last_frame_cues.push(PlayAudioCue::WeaponReload);
                        let _ = self.trigger_weapon_reload(weapon_profile);
                    }
                    ArmsAction::Equip => {
                        self.last_frame_cues.push(PlayAudioCue::WeaponEquip);
                        let _ = self.trigger_weapon_equip(weapon_profile.family);
                    }
                    ArmsAction::PhaselockCast => self.dispatch_frame_cue(PlayAudioCue::PhaselockCast),
                    ArmsAction::PhaselockMiss => {
                        if !snap.world_audio_cues.contains(&WorldAudioCue::PhaselockMiss) {
                            self.dispatch_frame_cue(PlayAudioCue::PhaselockMiss);
                        }
                    }
                    ArmsAction::Idle | ArmsAction::Fire => {}
                }
            }
        }
        self.last_arms_action = current_action;

        // 3. Door open / close cues emitted by DoorsState.
        for &door_cue in &snap.door_audio_cues {
            match door_cue {
                DoorAudioCue::Open => self.dispatch_frame_cue(PlayAudioCue::DoorOpen),
                DoorAudioCue::Close => self.dispatch_frame_cue(PlayAudioCue::DoorClose),
            }
        }

        // 4. World interaction cues (loot chests, pickups, and vending machines).
        for &world_cue in &snap.world_audio_cues {
            let cue = match world_cue {
                WorldAudioCue::ChestOpen => PlayAudioCue::ChestOpen,
                WorldAudioCue::PickupCash => PlayAudioCue::PickupCash,
                WorldAudioCue::PickupAmmo => PlayAudioCue::PickupAmmo,
                WorldAudioCue::PickupHealth => PlayAudioCue::PickupHealth,
                WorldAudioCue::PickupWeapon => PlayAudioCue::PickupWeapon,
                WorldAudioCue::VendorOpen => PlayAudioCue::VendorOpen,
                WorldAudioCue::VendorBuy => PlayAudioCue::VendorBuy,
                WorldAudioCue::VendorSell => PlayAudioCue::VendorSell,
                WorldAudioCue::VendorDenied => PlayAudioCue::VendorDenied,
                WorldAudioCue::VendorClose => PlayAudioCue::VendorClose,
                WorldAudioCue::PhaselockMiss => PlayAudioCue::PhaselockMiss,
                WorldAudioCue::InventoryOpen => PlayAudioCue::InventoryOpen,
                WorldAudioCue::InventoryClose => PlayAudioCue::InventoryClose,
                WorldAudioCue::InventoryEquip => PlayAudioCue::InventoryEquip,
                WorldAudioCue::InventoryDrop => PlayAudioCue::InventoryDrop,
            };
            self.dispatch_frame_cue(cue);
        }

        // 5. Phaselock collapse when an active orb disappears.
        let phaselock_active = snap.phaselock_orb.is_some();
        if self.phaselock_was_active && !phaselock_active {
            self.dispatch_frame_cue(PlayAudioCue::PhaselockEnd);
        }
        self.phaselock_was_active = phaselock_active;

        // 6. Grounded footstep cadence + jump / landing detection (UNVERIFIED host stand-in).
        self.update_movement_audio(snap, dt);

        // 7. Shield depletion / recharge start / full chime edge detection (UNVERIFIED host stand-in).
        self.update_shield_audio(snap);

        // 8. FFYL enter, Second Wind revive, and New-U respawn warp edge detection (UNVERIFIED host stand-in).
        self.update_down_respawn_audio(snap);

        // 9. Pause menu open / close edge detection (UNVERIFIED host stand-in).
        let pause_open = snap.pause_menu.is_some();
        if !self.last_pause_open && pause_open {
            self.dispatch_frame_cue(PlayAudioCue::PauseOpen);
        } else if self.last_pause_open && !pause_open {
            self.dispatch_frame_cue(PlayAudioCue::PauseClose);
        }
        self.last_pause_open = pause_open;

        // 10. Player experience level-up fanfare edge detection (UNVERIFIED host stand-in).
        if let Some(cur_level) = snap.hud.as_ref().and_then(|h| h.exp_level)
            && cur_level > 0
        {
            if let Some(prev_level) = self.last_exp_level
                && cur_level > prev_level
            {
                self.dispatch_frame_cue(PlayAudioCue::LevelUp);
            }
            self.last_exp_level = Some(cur_level);
        }

        self.last_frame_cues.len()
    }

    fn update_shield_audio(&mut self, snap: &Snapshot) {
        const SHIELD_EPS: f32 = 1e-3;
        let Some(hud) = snap.hud.as_ref() else {
            return;
        };
        let (Some(cur_shield), Some(max_shield)) = (hud.shield, hud.max_shield) else {
            self.last_shield = None;
            self.shield_was_recharging = false;
            return;
        };
        if !cur_shield.is_finite() || !max_shield.is_finite() || max_shield <= SHIELD_EPS {
            self.last_shield = None;
            self.shield_was_recharging = false;
            return;
        }
        let clamped_shield = cur_shield.clamp(0.0, max_shield);
        let Some(prev_shield) = self.last_shield else {
            self.last_shield = Some(clamped_shield);
            self.shield_was_recharging = false;
            return;
        };
        self.last_shield = Some(clamped_shield);

        if prev_shield > SHIELD_EPS && clamped_shield <= SHIELD_EPS {
            self.shield_was_recharging = false;
            self.dispatch_frame_cue(PlayAudioCue::ShieldDepleted);
        } else if clamped_shield < prev_shield - SHIELD_EPS {
            // Took damage while not fully depleted; re-arm recharge start for after the next recharge delay.
            self.shield_was_recharging = false;
        } else if prev_shield < max_shield - SHIELD_EPS && clamped_shield >= max_shield - SHIELD_EPS {
            self.shield_was_recharging = false;
            self.dispatch_frame_cue(PlayAudioCue::ShieldFull);
        } else if clamped_shield > prev_shield + SHIELD_EPS && prev_shield < max_shield - SHIELD_EPS {
            if !self.shield_was_recharging {
                self.shield_was_recharging = true;
                self.dispatch_frame_cue(PlayAudioCue::ShieldRechargeStart);
            }
        }
    }

    fn update_down_respawn_audio(&mut self, snap: &Snapshot) {
        let cur_phase = if snap.down_phase != DownPhase::Alive {
            snap.down_phase
        } else {
            snap.hud.as_ref().map_or(DownPhase::Alive, |h| h.down_phase)
        };
        if self.last_down_phase == DownPhase::Alive && cur_phase == DownPhase::Downed {
            self.dispatch_frame_cue(PlayAudioCue::FfylEnter);
        } else if self.last_down_phase != DownPhase::Respawning && cur_phase == DownPhase::Respawning {
            self.dispatch_frame_cue(PlayAudioCue::RespawnWarp);
        }
        self.last_down_phase = cur_phase;

        if !self.last_second_wind_active && snap.second_wind_active {
            self.dispatch_frame_cue(PlayAudioCue::SecondWind);
        }
        self.last_second_wind_active = snap.second_wind_active;
    }

    fn update_movement_audio(&mut self, snap: &Snapshot, dt: f32) {
        let Some(view) = snap.view else {
            self.reset_movement_state();
            return;
        };
        if !view.eye.iter().all(|c| c.is_finite()) || view.fly {
            self.reset_movement_state();
            return;
        }
        let Some(prev) = self.last_eye else {
            self.last_eye = Some(view.eye);
            self.footstep_accum = 0.0;
            self.was_rising = false;
            self.was_falling = false;
            return;
        };
        self.last_eye = Some(view.eye);

        if !dt.is_finite() || dt <= 1e-5 || dt >= 1.0 {
            self.footstep_accum = 0.0;
            self.was_rising = false;
            self.was_falling = false;
            return;
        }

        let dt_f64 = f64::from(dt);
        let dx = f64::from(view.eye[0]) - f64::from(prev[0]);
        let dy = f64::from(view.eye[1]) - f64::from(prev[1]);
        let dz = f64::from(view.eye[2]) - f64::from(prev[2]);
        let horiz_speed = sqrt_f64(dx * dx + dy * dy) / dt_f64;
        let vz = dz / dt_f64;

        if !horiz_speed.is_finite()
            || !vz.is_finite()
            || horiz_speed > TELEPORT_SPEED_GUARD_UU
            || vz.abs() > TELEPORT_SPEED_GUARD_UU
        {
            self.footstep_accum = 0.0;
            self.was_rising = false;
            self.was_falling = false;
            return;
        }

        let grounded = vz.abs() < GROUNDED_MAX_VZ_UU;
        if vz > JUMP_MIN_VZ_UU {
            if !self.was_rising && !self.was_falling {
                self.dispatch_frame_cue(PlayAudioCue::Jump);
            }
            self.was_rising = true;
            self.was_falling = false;
            self.footstep_accum = 0.0;
        } else if vz < -FALL_MIN_SPEED_UU {
            self.was_falling = true;
            self.was_rising = false;
            self.footstep_accum = 0.0;
        } else if grounded {
            if self.was_falling {
                self.dispatch_frame_cue(PlayAudioCue::Land);
                self.was_falling = false;
                self.was_rising = false;
                self.footstep_accum = 0.0;
            } else {
                self.was_rising = false;
                if horiz_speed >= FOOTSTEP_MIN_HORIZ_SPEED_UU {
                    self.footstep_accum += dt;
                    if self.footstep_accum >= FOOTSTEP_STRIDE_SECONDS {
                        self.footstep_accum %= FOOTSTEP_STRIDE_SECONDS;
                        self.dispatch_frame_cue(footstep_cue_for_surface(self.footstep_surface));
                    }
                } else {
                    self.footstep_accum = 0.0;
                }
            }
        }
    }

    fn reset_movement_state(&mut self) {
        self.last_eye = None;
        self.footstep_accum = 0.0;
        self.was_rising = false;
        self.was_falling = false;
    }

    fn dispatch_frame_cue(&mut self, cue: PlayAudioCue) {
        self.last_frame_cues.push(cue);
        let _ = self.trigger(cue);
    }

    /// Returns diagnostic statistics for this audio bridge.
    pub fn stats(&self) -> AudioBridgeStats {
        AudioBridgeStats {
            has_output_device: self.engine.has_output_device(),
            resolved_cues: self.resolved_cues.len(),
            prewarmed_clips: self.prewarmed_clips,
            ambience_active: self.ambience_active,
            total_triggered: self.total_triggered,
        }
    }

    /// Returns the cached winning BL2 Wwise event name for `cue`, if already resolved.
    pub fn resolved_event_name(&self, cue: PlayAudioCue) -> Option<&'static str> {
        self.resolved_cues.get(&cue).copied()
    }

    /// Returns the most recently triggered BL2 Wwise event name (including per-weapon overrides).
    pub fn last_triggered_event(&self) -> Option<&'static str> {
        self.last_triggered_event
    }

    /// Cues dispatched during the most recent [`Self::sync_snapshot`] call.
    pub fn last_frame_cues(&self) -> &[PlayAudioCue] {
        &self.last_frame_cues
    }

    /// Shared access to the underlying [`AudioEngine`] (for diagnostics and headless PCM inspection).
    pub fn engine(&self) -> &AudioEngine {
        &self.engine
    }

    /// Default footstep surface inferred from this bridge's map name (**UNVERIFIED** host stand-in).
    pub fn footstep_surface(&self) -> FootstepSurface {
        self.footstep_surface
    }

    /// Mutable access to the underlying [`AudioEngine`] (for master gain control or custom event triggers).
    pub fn engine_mut(&mut self) -> &mut AudioEngine {
        &mut self.engine
    }
}

#[cfg(test)]
mod tests;
