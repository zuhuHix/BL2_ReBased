//! Owner: lane U2-RUFFLE-VIRTUAL-IMPORTS-AND-HUD-DRIVER (Track U Wave 1).
//! Real Borderlands 2 Scaleform HUD movie driver (`UI_HUD.HUD`) for `ow-host` over embedded Ruffle 0.7.1
//! (`crate::ui::RuffleMoviePlayer`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room implementation built from:
//! - `docs/verification/HUD_PARITY.md` (live-read vitals, ammo, grenades, pistol/shotgun crosshair & icon frames,
//!   FFYL, mission tracker, use prompt, hit arrows, level-up banner)
//! - `docs/verification/ACTION_SKILL_HUD.md` (live-read Maya frame `6`, Phaselock emblem & cooldown formulas,
//!   3D cluster turn layout model)
//! - `tools/hud_overlay/{index.html,hud_fields.js,action_skill.js,hud3d.js}` (our clean-room movie driver)
//!
//! **Verification status:**
//! - **Confirmed live in the running game (2026-10-22 / 2026-11-06 / 2026-12-12, `HUD_PARITY.md`,
//!   `ACTION_SKILL_HUD.md`, `CONTROLS.md:156-158`, `01_real_fast_travel_station.png`):**
//!   - `p1.character` frame `6` for Maya, `UI_HUD_AAIcons/AA-Siren.swf` in `p1.character.cooldown.icon.placeholderTexture`.
//!   - `p1.character.cooldown`: frame `100` ready (green Siren), frame `2` active (gold flames), frames `3..=99`
//!     receding red veil (`floor(2 + 98 * (1 - cooldown_left))`).
//!   - `p1.activeAbility`: `"siren_action"` (frame 3) while Phaselock holds a target with `p1.activeAbility.bar`
//!     draining `floor(1 + 99 * (1 - active_left))`, `"none"` (frame 1) otherwise.
//!   - Health/shield rounded integer texts; ammo/grenade `<cur>\u{00A0}/\u{00A0}<max>` with U+00A0 no-break spaces;
//!     zero-padded 2-digit level text (`"08"`).
//!   - Pistol (`outer=3`, `spread=9`, `ammo_icon=3`) and Shotgun (`outer=7`, `spread=17`, `ammo_icon=5`) frames.
//!   - Stage `1280x720` `exactFit`, root on `"16_9"`, `p1` children carrying `_yrotation` (`+25` left, `-25` right).
//!   - `p1.tools` use prompts: `"shop"` (`[E] SHOP`), `"talk"` (`[E] TALK`), `"open"` (`[E] OPEN`),
//!     `"use"` (`[E] USE`), and `"computer"` (glowing blue terminal/console icon for `[E] TRAVEL`, matched
//!     visually against `01_real_fast_travel_station.png` and real `UI_HUD.HUD` frame 11).
//! - **UNVERIFIED (host approximations / bench readings, not yet confirmed live in the running game):**
//!   - Crosshair and ammo-icon frames for `Smg`, `AssaultRifle`, `SniperRifle`, and `Launcher`.
//!   - Firing crosshair bloom widening (`crosshair_bloom`).
//!   - 2D affine 3D cluster-turn stand-in (`HUD_3D_SCALE = 1.095` fitted, `project_turned_clip`), because Ruffle draws
//!     2D affine transforms rather than Scaleform's native 3D perspective.
//!   - FFYL (`p1.dying1`, `p1.secondwind`), mission tracker (`p1.MissionNotifications.Module1..6`), damage direction
//!     arrows (`p1.dmg_u/r/d/l`), level-up banner (`p1.levelup`), and unused panel visibility defaults (`bossModule`,
//!     `coop1..3`, `minimapEcho`).
//!   - Keyword-based `UsePromptState::infer_from_prompt` frame classification (`"pickup"` frame 55 for ground
//!     pickups, `"guns"` frame 8 for equip prompts, `"use"` for doors/switches, `"open"` for loot containers, `"talk"` for turn-in/accept).
//!   - Non-Siren Vault Hunter action-skill HUD frames & icons (`Commando`/`soldier` frame 2, `Gunzerker`/`merc`
//!     frame 3, `Assassin`/`assassin` frame 4, DLC `Mechromancer`/`Psycho` on generic `aa` frame 6),
//!     `p1.activeAbility` non-Siren labels (`soldier_action` 5, `assassin_action` 7, `merc_action` 9, `dlc` 11),
//!     kill-skill buff slots (`p1.triggeredSkills.rush1..5`, labels `triggeredSkills` / `flaskBuff` / `none`,
//!     100-frame downward `cooldown` veil), and shield-break pulse (`p1.shielddown` `"go"`): frame labels and
//!     clip geometry were inspected in `UI_HUD.HUD`, but live in-game parity is **UNVERIFIED**.
//!   - Native enemy target health bar (`p1.ring`, Sprite 735, 31 frames: `"none"` / `"go"` / `"full"` / `"fade"` /
//!     `"fadein"`; `p1.ring.dangerous` Sprite 732 frames `1` / `"dangerous"` / `"deadly"` / `"friendly"` with
//!     `ename`/`elevel` `$WillowCompact` HTML and `TextBkgd._width = 77 + ename.textWidth`; `p1.ring.health`
//!     Sprite 713 100-frame `bar_frame_down` + inner `bar` Sprite 707 `"enemy"`/`"friendly"`/`"armor"`;
//!     `p1.ring.shield` Sprite 726 101-frame `bar_frame_down` + `"none"` frame 101) and dedicated boss bar
//!     (`p1.bossModule`, Sprite 355/938: `bossName`/`bossLevel` `$WillowCompact`, `bossBar` Sprite 352 and
//!     `bossShield` Sprite 348 both 100-frame `bar_frame_down`): clip hierarchy, fill directions, and text colors
//!     were verified in local `UI_HUD/HUD.swf`; host level-delta threat thresholds (`+3` / `+5`) and visibility/linger
//!     timing remain **UNVERIFIED** live in-game.
//!   - Native story HUD clips (Lane STORY-A1, `docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`):
//!     - `p1.WorldDiscovery` (Sprite `693`, 348 frames: `1: "stop"`, `2: "go"` -> f90, `93: "revisit"` -> f185,
//!       `186: "chapter"` -> f348; `youHaveDiscovered.discoveredText` EditText `682` `$WillowBody` 18px `#FFFFFF`;
//!       `LocationName.inner.DispText` EditText `684` `$WillowCompact` 58px `#D6F5F5`, `+30.0` `_height` expansion).
//!     - `p1.minimapEcho.echo` (Sprite `878`, 14 frames: `2: "go"` settling f8, `9: "out"` -> f1; `name` EditText `873`
//!       `$WillowCompact` 19px `#B2E7F2`; `avatar.avatars` Sprite `866` `loadMovie`; `background` Sprite `872` 1-frame
//!       in local `HUD.swf`, `"static"` vs frame `1` per `NATIVE_HUD_RING_AND_NOTIFICATIONS.md`).
//!     - `p1.MissionNotifications` (Sprite `160`, registered as `__Packages.MissionFeedbackController` via
//!       `Object.registerClass("MissionNotifications", MissionFeedbackController)` with `Module1..Module6` Sprite `159`
//!       outer labels `"Off"` / `"NoMovement"` / `"Reveal"` / `"Complete"` / `"Remove"` / `"Failure"` / `"TurnIn"` /
//!       `"NonTrackedFlip"` / `"Increment"` and `inner` Sprite `158` labels `"Complete"` / `"NotComplete"` / `"Failed"` /
//!       `"Optional"` / `"MissionName"` / `"Timer"` / `"OrLabel"` / `"TurnIn"` / `"HealthBar"`; note `p1.MissionFeedbackController`
//!       Sprite `694` is an empty 1-frame placeholder clip in local `HUD.swf`).
//!     - `p1.init` (Sprite `926` on `16_9` `p1`, 918 frames: `1: "none"`, `2: "health"` playing `"BOOT SEQUENCE INITIATED"`
//!       through `"READY..."` -> f368 `"none"`, plus `"weapon"` / `"grenade"` / `"skills"` / `"shield"` / `"objective"`;
//!       also supports synthetic `p1.bootup` `"go"` / `"none"` when present).
//!     Clip structures and frame labels were verified in local `UI_HUD/HUD.swf`; live in-game parity remains **UNVERIFIED**.
//!   - In-world `Weapon_Card` ground loot inspection popup (`_root.__ow_weapon_card`, [`GroundLootCardSnapshot`],
//!     [`Bl2HudDriver::set_ground_loot_card`]) and rich minimap overlays (`p1.minimapEcho.minimap.__ow_mm_extra`,
//!     [`HudMinimapExtraMarkers`], [`Bl2HudDriver::set_minimap_extra_markers`]: ground loot rarity dots capped at 16,
//!     `±180 uu` elevation chevrons, and off-radar objective edge arrows via `ow_core::num::atan2_f64`): synthesized
//!     Scaleform vector clips; live in-game parity remains **UNVERIFIED** (Lane WD-1).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::Path;

use ow_assets::localization::{
    IntFile, find_localization_int_dir, strip_bl2_text_markup, unquote_int_value,
};
use ow_assets::tactical_map::{MapLandmarkKind, TacticalMapBundle};
use ow_core::num::{atan2_f64, cos_f64, sin_f64, sqrt_f64, tan_f64};
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::down::DownPhase;
use crate::loadout::WeaponFamily;
use crate::overlay::{
    BOSS_BAR_FRACTION, BOSS_INTRO_FLAVOR_START, BossIntroCardTheme, BossIntroCardView,
    boss_intro_choreography, boss_intro_theme_hex_colors,
};
use crate::sim::{HudSnapshot, LoadoutHudView};
use crate::ui::RuffleMoviePlayer;

#[cfg(test)]
mod tests;

pub mod combat_feedback;
pub use combat_feedback::{
    BANNER_DEFAULT_DURATION_SEC, BANNER_MAX_DT_SEC, BANNER_SUBTITLE_MAX_CHARS,
    BANNER_TITLE_MAX_CHARS, DAMAGE_ARC_HEALTH_TINT_SRGB, DAMAGE_ARC_LIFETIME_SEC,
    DAMAGE_ARC_MAX_DT_SEC, DAMAGE_ARC_SHIELD_TINT_SRGB, DAMAGE_POPUP_DEFAULT_LIFETIME_SEC,
    DAMAGE_POPUP_RISE_PX, DamageArcEntry, DamagePopupStyle, FormattedDamagePopup,
    HudVitalsAlertState, LOW_AMMO_RATIO_THRESHOLD, LOW_HP_HEARTBEAT_THRESHOLD,
    LOW_HP_VIGNETTE_MAX_ALPHA, MAX_BANNERS, MAX_DAMAGE_ARCS, MilestoneBannerEntry,
    MilestoneBannerKind, MilestoneBannerQueue, SHIELD_BREAK_PULSE_DURATION_SEC,
    VITALS_ALERT_MAX_DT_SEC, wrap_bearing_rad,
};

/// Clean-room verification records cited by this module.
pub const HUD_RECORD: &str =
    "docs/verification/HUD_PARITY.md; docs/verification/ACTION_SKILL_HUD.md";

/// Maya's live `p1.character` frame in BL2 (`docs/verification/ACTION_SKILL_HUD.md`).
pub const MAYA_CHARACTER_FRAME: u32 = 6;

/// Character level at which BL2 unlocks the Vault Hunter's Action Skill (`p1.character` stays
/// hidden on frame `1` / `"none"` below this level; **UNVERIFIED** live HUD read at Lv 1..4).
pub const HUD_ACTION_SKILL_UNLOCK_LEVEL: u32 = 5;

/// Playback rate scale (`30.0 / 24.0 = 1.25x`) applied while `p1.init` `"health"` runs so its
/// 366 frames (`F2..F368`) complete in `~12.27..12.39 s` aligned with Act 2 end (`14.80 + 12.39 = 27.19 s`)
/// rather than overrunning to `30.13 s` at 24 fps (**UNVERIFIED** live).
pub const HUD_BOOTUP_HEALTH_SWF_RATE_SCALE: f32 = 30.0 / 24.0;

/// Minimum cooldown (seconds) between `WillowHUDGFxMovie::UpdateBootup` triggers on `p1.init`
/// (`docs/verification/NATIVE_HUD_BOOTUP.md:23-27`; **UNVERIFIED** live).
pub const HUD_BOOTUP_COOLDOWN_SEC: f32 = 0.2;

/// Player health fraction at or below which BL2's critical-health red warning triangle lights up
/// next to `p1.health` (`<= 25%` HP, e.g., `10 HP` at Glacial opening in `ref_01.png` /
/// `ref_angel_live.png`; `UI_HUD/HUD.swf` `Sprite 630` places the pulsing red warning triangle
/// `Sprite 629 -> Sprite 628` across frames `67..=99`; threshold **UNVERIFIED** against native).
pub const HUD_CRITICAL_HEALTH_FRAC: f32 = 0.25;

/// Diagonal component (stage px) of the continuous 8-direction opaque `#000000` outline ring for
/// native `$WillowBody` dialogue subtitles (`±1.25 px` on NE/NW/SE/SW -> `1.77 px` radius, paired
/// with [`SUBTITLE_STROKE_CARDINAL_OFFSET_PX`] = `±1.75 px` on N/S/E/W at `_alpha = 100.0`,
/// matching `ref_angel_live.png`'s crisp ~2 px jet-black outline around unbolded white glyphs;
/// **UNVERIFIED** host calibration).
pub const SUBTITLE_STROKE_OFFSET_PX: f64 = 1.25;

/// Cardinal component (stage px) of the continuous 8-direction opaque `#000000` subtitle outline
/// (`±1.75 px` on N/S/E/W; **UNVERIFIED** host calibration).
pub const SUBTITLE_STROKE_CARDINAL_OFFSET_PX: f64 = 1.75;

/// Opacity (`0..=100`) applied to all 8 subtitle outline `TextField` copies (`100.0` = fully
/// opaque `#000000` so bright backgrounds cannot bleed into `48/255` grey; **UNVERIFIED** host
/// calibration).
pub const SUBTITLE_OUTLINE_ALPHA: f64 = 100.0;

/// Authored fade-out duration (seconds) for `p1.ring` `"fade"` (`f13..22` at 30 fps; **UNVERIFIED**
/// host calibration constant).
const HUD_RING_FADE_DURATION_SEC: f32 = 10.0 / 30.0;

/// Authored close animation duration (seconds) for `p1.minimapEcho.echo` `"out"` (`F9..F14`,
/// 6 frames at 24 fps = `0.25 s`, verified in `UI_HUD/HUD.swf` Sprite `878`; **UNVERIFIED** live).
const HUD_ECHO_OUT_DURATION_SEC: f32 = 6.0 / 24.0;

/// Brief static interference pulse duration (seconds) on `p1.minimapEcho.echo.background` when
/// Angel enters an ECHO transmission (**UNVERIFIED** host clean-room stand-in pending Bink 2).
const HUD_ANGEL_ENTRY_STATIC_SEC: f32 = 0.35;

/// Maximum simultaneous floating XP popups tracked by `Bl2HudState::xp_popups` (used directly
/// by native `p1.xp` on real `UI_HUD/HUD.swf`, and capped for `_root.__ow_xp_popups` fallback
/// when a synthetic movie omits `p1.xp`; **UNVERIFIED** multi-popup cap).
pub const HUD_MAX_XP_POPUPS: usize = 4;

/// Transient animation window (seconds) covering native `p1.xp` (38 frames @ 24 fps, live
/// `ORACLE-LIVE-1` `ref_xp_popup.png`/`t2`/`t3` & `glacial_world_truth.json` `xp_trace`: ~1.5 s)
/// plus the 19-frame `p1.xpbar.xpbkgd` pulse fired on F35 (`~0.79 s`), ensuring idle HUD caching
/// advances every frame cleanly to completion.
const HUD_NATIVE_XP_POPUP_DURATION_SEC: f32 = 2.35;

/// Transient animation window (seconds) for `p1.xpbar.flash` (`Sprite 189`, 19 frames @ 24 fps =
/// `0.79 s`; **UNVERIFIED** host margin).
const HUD_XPBAR_FLASH_DURATION_SEC: f32 = 0.85;

/// Transient animation window (seconds) for `p1.levelup` -> `inner` (`Sprite 124`, 120 frames @
/// 24 fps = `5.0 s`; **UNVERIFIED** host margin).
const HUD_LEVELUP_ANIM_DURATION_SEC: f32 = 5.1;

/// ADS blend threshold (`>= 0.85`) at which `p1.crosshairs.outer._visible` hides cleanly while
/// `p1.crosshairs._visible` stays `true` (confirmed live in `ORACLE-LIVE-1` `weapon_ads_rig.json`
/// and `ref_pistol_hip.png` vs `ref_pistol_ads.png`; exact blend cutoff `0.85` is **UNVERIFIED**).
pub const HUD_ADS_CROSSHAIR_HIDE_THRESHOLD: f32 = 0.85;

/// Maya's class action-skill icon movie path (`docs/verification/ACTION_SKILL_HUD.md`).
pub const MAYA_SKILL_ICON_PATH: &str = "UI_HUD_AAIcons/AA-Siren.swf";

/// Commando (Axton) action-skill icon movie path (`Startup.upk` export `UI_HUD_AAIcons.AA-Commando`; **UNVERIFIED** live).
pub const COMMANDO_SKILL_ICON_PATH: &str = "UI_HUD_AAIcons/AA-Commando.swf";

/// Gunzerker (Salvador) action-skill icon movie path (`Startup.upk` export `UI_HUD_AAIcons.AA-Gunzerker`; **UNVERIFIED** live).
pub const GUNZERKER_SKILL_ICON_PATH: &str = "UI_HUD_AAIcons/AA-Gunzerker.swf";

/// Assassin (Zer0) action-skill icon movie path (`Startup.upk` export `UI_HUD_AAIcons.AA-Assassin`; **UNVERIFIED** live).
pub const ASSASSIN_SKILL_ICON_PATH: &str = "UI_HUD_AAIcons/AA-Assassin.swf";

/// Mechromancer (Gaige) action-skill icon movie path (`GD_Tulip_Mechro_Streaming_SF.upk`; **UNVERIFIED** live).
pub const MECHROMANCER_SKILL_ICON_PATH: &str = "UI_Tulip_SharedSkillIcons_Mech/AAIcon-MechroAA.swf";

/// Psycho (Krieg) action-skill icon movie path (`GD_Lilac_Psycho_Streaming_SF.upk`; **UNVERIFIED** live).
pub const PSYCHO_SKILL_ICON_PATH: &str = "UI_Lilac_SharedSkillIcons_Psyc/AAIcon-PsychoAA.swf";

/// Maximum active kill-skill / buff icon slots driven on `p1.triggeredSkills.rush1..=rush5` (**UNVERIFIED**).
pub const MAX_HUD_SKILL_BUFF_SLOTS: usize = 5;

/// Outer timeline clip for the native HUD ground-loot comparison card in `UI_HUD.HUD` (`cid=679`, 12 frames:
/// `1="off"`, `2="in"` settling at frame 6, `7="out"`; inspected from local `UI_HUD/HUD.swf`, **UNVERIFIED** live).
pub const HUD_GROUND_LOOT_CARD_OUTER_CLIP: &str = "p1.outerequip";

/// Inner ground-loot comparison card clip in `UI_HUD.HUD` (`cid=678`: `.bkgd`, `.manufacturer`, `.stat1..=.stat7`;
/// inspected from local `UI_HUD/HUD.swf`, **UNVERIFIED** live).
pub const HUD_GROUND_LOOT_CARD_CLIP: &str = "p1.outerequip.equipcard";

/// Maximum stat rows on `p1.outerequip.equipcard` (`stat1..=stat7`, verified in local `UI_HUD/HUD.swf`).
pub const MAX_GROUND_LOOT_STAT_ROWS: usize = 7;

/// Maximum structured stat rows rendered on the synthesized in-world `Weapon_Card` ground loot
/// inspection popup (`_root.__ow_weapon_card`; Lane WD-1, **UNVERIFIED** live).
pub const GROUND_LOOT_CARD_MAX_STAT_ROWS: usize = 5;

/// Highest BL2 item rarity tier index supported by [`GroundLootCardSnapshot`] and minimap loot dots
/// (`0=White`, `1=Green`, `2=Blue`, `3=Purple`, `4=Orange/Legendary`, `5=E-Tech/Magenta`,
/// `6=Pearlescent/Cyan`; **UNVERIFIED** live).
pub const GROUND_LOOT_MAX_RARITY_TIER: u8 = 6;

/// Persistent `_root` MovieClip name for the synthesized BL2-styled in-world `Weapon_Card`
/// ground loot inspection popup (`_root.__ow_weapon_card`; Lane WD-1, **UNVERIFIED** live).
pub const HUD_WEAPON_CARD_ROOT_CLIP: &str = "__ow_weapon_card";

/// Depth on `_root` for [`HUD_WEAPON_CARD_ROOT_CLIP`] (above `p1` and subtitles at `19_000..19_001`,
/// below `__ow_xp_popups` at `19_200` and `__ow_boss_card` at `19_500`; **UNVERIFIED**).
const HUD_WEAPON_CARD_ROOT_DEPTH: f64 = 19_100.0;

/// Vertical world-Z threshold in UE3 uu for minimap elevation chevrons (`dz > +180` -> `^`,
/// `dz < -180` -> `v`, `|dz| <= 180` -> flat dot; Lane WD-1, **UNVERIFIED** live).
pub const MINIMAP_ELEVATION_THRESHOLD_UU: f64 = 180.0;

/// Maximum ground loot rarity dots plotted on `p1.minimapEcho.minimap.__ow_mm_extra` per frame
/// (prioritizing higher rarity tiers, then nearest distance; Lane WD-1, **UNVERIFIED** live).
pub const MINIMAP_MAX_LOOT_MARKERS: usize = 16;

/// Persistent child MovieClip name inside `p1.minimapEcho.minimap` hosting additive loot rarity dots,
/// elevation chevrons, and clamped off-radar objective directional arrows (Lane WD-1, **UNVERIFIED** live).
pub const HUD_MINIMAP_OVERLAY_CLIP: &str = "__ow_mm_extra";

/// Minimum scale factor for the native 3D world-space `"objective clip"` waypoint diamond
/// (`GD_HUD.HUDDefinition` `CompassIconScaleMin = 0.35`; **UNVERIFIED** live in-game).
pub const HUD_WAYPOINT_SCALE_MIN: f32 = 0.35;

/// Maximum scale factor for the native 3D world-space `"objective clip"` waypoint diamond
/// (`GD_HUD.HUDDefinition` `CompassIconScaleMax = 0.70`; **UNVERIFIED** live in-game).
pub const HUD_WAYPOINT_SCALE_MAX: f32 = 0.70;

/// Minimum distance in meters below which the 3D world-space mission waypoint diamond hides cleanly
/// so close-up interaction prompts remain unobstructed (**UNVERIFIED** host calibration).
pub const HUD_WAYPOINT_MIN_DISTANCE_M: f32 = 3.0;

/// Depth used for `_root.WorldSpaceClip` (behind `p1`; verified in `UI_HUD/HUD.swf`
/// `CreateNewWorldSpaceClip`).
const HUD_WORLD_SPACE_CLIP_DEPTH: f64 = -16_384.0;

/// Exported library symbol name in `UI_HUD/HUD.swf` for the 3D world-space objective diamond (Sprite 22).
pub const HUD_WORLD_WAYPOINT_SYMBOL: &str = "objective clip";

/// Attached instance name under `_root.WorldSpaceClip.SubPanel` for the active objective diamond.
pub const HUD_WORLD_WAYPOINT_INSTANCE: &str = "ow_obj0";

/// Clean-room fallback text for `p1.reload` frame `"reload"` when `WillowMenu.int` `ToolTipsKB_Reload`
/// is unavailable (**UNVERIFIED** host stand-in).
pub const HUD_RELOAD_FALLBACK_TEXT: &str = "[R] RELOAD";

/// Clean-room fallback text for `p1.reload` frame `"empty"` when `WillowMenu.int`
/// `ToolTipsKB_OutOfAmmo` is unavailable (**UNVERIFIED** host stand-in).
pub const HUD_OUT_OF_AMMO_FALLBACK_TEXT: &str = "OUT OF AMMO";

/// Number of `advance` ticks after a `p1.reload` frame transition during which `p1.reload.desc`
/// and `p1.reload.reload._visible` are unconditionally re-applied so `UI_HUD/HUD.swf` Sprite `568`
/// Frames 2–4 queued `DoAction`s (`desc = "$<StringAliasMap:hud_tip_*>";`) cannot leave a lone `$`
/// (**UNVERIFIED** live).
const HUD_RELOAD_PROMPT_REAPPLY_TICKS: u8 = 3;

/// Number of stacked mission tracker modules in `p1.MissionNotifications` (`Module1..Module6`).
pub const TRACKER_MODULE_COUNT: usize = 6;

/// Reference stage width in pixels (`UI_HUD.HUD`, `ACTION_SKILL_HUD.md`).
pub const HUD_STAGE_WIDTH: f64 = 1280.0;

/// Reference stage height in pixels (`UI_HUD.HUD`, `ACTION_SKILL_HUD.md`).
pub const HUD_STAGE_HEIGHT: f64 = 720.0;

/// Reference stage horizontal centre in pixels.
pub const HUD_STAGE_CX: f64 = 640.0;

/// Reference stage vertical centre in pixels.
pub const HUD_STAGE_CY: f64 = 360.0;

/// Scaleform `UI_HUD.HUD_Definition.View3DFOV` in degrees (`ACTION_SKILL_HUD.md`).
pub const HUD_VIEW_3D_FOV_DEG: f64 = 70.0;

/// Fitted unturned-plane scale `F / D` for the 2D 3D-cluster-turn stand-in (UNVERIFIED, `ACTION_SKILL_HUD.md`).
pub const HUD_3D_SCALE: f64 = 1.095;

/// Seconds to wait after boot before reading clip bounds for [`Bl2HudDriver::apply_hud_3d_turn`]
/// (`ACTION_SKILL_HUD.md`, `tools/hud_overlay/index.html`: applying on the boot frame or during
/// `p1.character`'s ~1.3 s white cross-flare intro reads transient bounds ~585 px wide and pushes
/// the action-skill icon off the left edge; steady-state `p1.character` settles to ~73 px by 1.5 s).
pub const HUD_3D_SETTLE_SECONDS: f32 = 1.5;

/// Pre-warm frames stepped at 30 fps during `WindowedUiLayer::attach` so `UI_HUD.HUD`'s `"INITIALIZING..."`
/// text, `p1.character` boot-in flare, and `AA-Siren.swf` load finish before frame 1 and before
/// [`Bl2HudDriver::apply_hud_3d_turn`] reads steady-state bounds (UNVERIFIED host choice).
pub const HUD_PREWARM_FRAMES: u32 = 55;

/// Level 8 Maya fallback vitals / progression values used in windowed `--play` when `GameplayWorld` is
/// unavailable (host stand-ins, **UNVERIFIED** in the running game).
pub const PLAY_FALLBACK_HEALTH: f32 = 220.0;
pub const PLAY_FALLBACK_SHIELD: f32 = 180.0;
pub const PLAY_FALLBACK_GRENADES: u32 = 3;
pub const PLAY_FALLBACK_LEVEL: u32 = 8;
pub const PLAY_FALLBACK_XP_FRACTION: f32 = 0.35;

/// Host stand-in reserve ammo count per weapon family when a rolled starter weapon has no finite
/// reserve pool yet, so `UI_HUD.HUD` renders `<mag> / <reserve>` authentically (**UNVERIFIED**).
pub const fn fallback_ammo_reserve(family: WeaponFamily) -> i32 {
    match family {
        WeaponFamily::Pistol => 210,
        WeaponFamily::Smg => 360,
        WeaponFamily::AssaultRifle => 280,
        WeaponFamily::Shotgun => 80,
        WeaponFamily::SniperRifle => 72,
        WeaponFamily::Launcher => 12,
    }
}

/// Maximum firing bloom frame widening added on top of idle crosshair spread (UNVERIFIED host approximation).
const MAX_BLOOM_SPREAD_DELTA: f64 = 8.0;

/// Host stand-in display duration for the rolling HUD cash counter (`p1.slotmachine`) after a cash
/// delta before playing `"out"`, seconds (**UNVERIFIED**).
pub const HUD_CASH_DELTA_DISPLAY_SECONDS: f32 = 3.5;

/// BL2 8-digit currency spinner display cap (`tools/hud_overlay/inventory.js`, **UNVERIFIED**).
const MAX_DISPLAY_CREDITS: i32 = 99_999_999;

/// Unused `p1` child clips hidden on boot when present in `UI_HUD.HUD` (host choice, UNVERIFIED).
const BOOT_HIDDEN_CLIPS: &[&str] = &[
    "bossModule",
    "coop1",
    "coop2",
    "coop3",
    "crosshairsDualWield",
    "AssassinView",
    "badassToken",
    "challenges",
    "tradingTips",
    "slotmachine",
    "radial",
];

/// Horizontal origin (`1280x720` stage px) of the native `$WillowBody` dialogue subtitle box
/// (`x = 190..1090`, centered at `640.0`, 10 px clear of `Hud3dWarp` Region 4's `x1 = 180.0` and
/// with 190 px margins on both sides so non-16:9 viewports never clip; **UNVERIFIED** fitted host
/// calibration).
pub const SUBTITLE_BOX_X: f64 = 190.0;
/// Width (`1280x720` stage px) of the native `$WillowBody` dialogue subtitle box (`x = 190..1090`).
pub const SUBTITLE_BOX_W: f64 = 900.0;
/// Bottom-aligned anchor Y (`1280x720` stage px) for the native `$WillowBody` dialogue subtitle
/// block, calibrated against `ref_hud_bootup_start.png` and live `opening_after/t63_hud_done.png`
/// (`572.0 - 26.0 = 546.0` lands 1-line unbolded `$WillowBody` glyphs 28 px below `p1.init`'s
/// `518.0 px` progress bar and well above `HUD_XP_BAR_TOP_Y = 661.0`; **UNVERIFIED** fitted host
/// calibration).
pub const SUBTITLE_BOTTOM_Y: f64 = 572.0;
/// Minimum top Y ceiling (`1280x720` stage px) for bottom-aligned multi-line subtitles, sitting
/// strictly 8 px below `p1.init`'s horizontal cyan progress bar (`<= 518.0`; **UNVERIFIED**).
pub const SUBTITLE_MIN_TOP_Y: f64 = 526.0;
/// Nominal 1-line `textHeight` (px) of unbolded `$WillowBody` at [`SUBTITLE_FONT_SIZE_PX`] (`20`)
/// used when a synthetic headless SWF omits embedded font outlines (`textHeight == 0`; **UNVERIFIED**).
pub const SUBTITLE_SINGLE_LINE_HEIGHT_PX: f64 = 26.0;
/// Default 1-line top Y (`1280x720` stage px; `SUBTITLE_BOTTOM_Y - SUBTITLE_SINGLE_LINE_HEIGHT_PX`
/// = `546.0`, sitting 28 px below `p1.init`'s `518.0 px` bar while keeping `546 + 68 + 4 = 618`
/// clear of every `Hud3dWarp` region; **UNVERIFIED**).
pub const SUBTITLE_BOX_TOP_Y: f64 = SUBTITLE_BOTTOM_Y - SUBTITLE_SINGLE_LINE_HEIGHT_PX;
/// TextField height (`1280x720` stage px) providing headroom for up to 2 lines of unbolded
/// `$WillowBody` glyphs (`526 + 68 = 594 < 618` and `546 + 68 + 4 = 618 <= 618`, strictly clearing
/// all 5 `Hud3dWarp` regions; **UNVERIFIED**).
pub const SUBTITLE_BOX_H: f64 = 68.0;
/// Subtitle font size in points (unbolded `$WillowBody`; calibrated so ~87-char captions fit
/// cleanly on 1 single line inside `SUBTITLE_BOX_W = 900.0`, matching `ref_hud_bootup_start.png`;
/// **UNVERIFIED**).
pub const SUBTITLE_FONT_SIZE_PX: u32 = 20;
/// Maximum visible lines per paginated subtitle segment (`<= 2` lines so captions stay compact
/// and strictly clear of all 5 `Hud3dWarp` regions and the XP bar at `y = 661.0`; **UNVERIFIED**).
pub const SUBTITLE_MAX_VISIBLE_LINES: usize = 2;
/// Maximum Ruffle-measured `textHeight` (px) for a single subtitle page at `size="20"`
/// (1 line `<= 29 px`, 2 lines `<= 58 px`; triggers re-pagination on line 3+; **UNVERIFIED**).
pub const SUBTITLE_MAX_TEXT_HEIGHT_PX: f64 = 58.0;
/// Conservative per-page character budget for crisp 1–2 line unbolded `$WillowBody` chunks inside
/// `SUBTITLE_BOX_W` (`900 px`, matching BL2's ~70–100 char subtitle cadence; **UNVERIFIED**).
pub const SUBTITLE_MAX_PAGE_CHARS: usize = 104;
/// Lower bound on character budget when live Ruffle font-metric tightening splits wide glyphs.
const SUBTITLE_MIN_PAGE_CHARS: usize = 48;
/// Bottom edge of `p1.init`'s horizontal cyan progress bar (measured live at `y <= 518.0` in
/// `opening_after/t63_hud_done.png`; **UNVERIFIED**).
pub const P1_INIT_CYAN_BAR_BOTTOM_Y: f64 = 518.0;
/// Top edge of the bottom-center XP bar (`x = 440..573, y = 661..670`; **UNVERIFIED**).
pub const HUD_XP_BAR_TOP_Y: f64 = 661.0;

/// Bottom-aligned baseline (`1280x720` stage px) for dialogue subtitles during active Fight For
/// Your Life (`Downed` / `BleedingOut` / `Respawning`), placing subtitles cleanly ABOVE
/// `p1.ffyl`'s red skull and `"FIGHT FOR YOUR LIFE!"` bar (`y ~ 472..575`) while staying strictly
/// clear of `Hud3dWarp`'s bottom-corner warp regions (`y > 580`) and below the center crosshair
/// (`y = 360`; `w11_02_death_cam_end.png`; **UNVERIFIED** host layout).
pub const SUBTITLE_FFYL_BOTTOM_Y: f64 = 464.0;
/// Minimum top Y ceiling (`1280x720` stage px) for FFYL-shifted subtitles (cleanly below the
/// center crosshair at `y = 360`; **UNVERIFIED** host layout).
pub const SUBTITLE_FFYL_MIN_TOP_Y: f64 = 396.0;

/// Computes the bottom-aligned Y coordinate (`1280x720` stage px) for a subtitle block of measured
/// `textHeight`, keeping 1-line subtitles at `546.0` (28 px below `p1.init`) while growing upward
/// cleanly below `p1.init` (`>= SUBTITLE_MIN_TOP_Y = 526.0 > 518.0`) and strictly above
/// `HUD_XP_BAR_TOP_Y = 661.0` (**UNVERIFIED** fitted host calibration).
pub fn subtitle_box_y_for_text_height(text_height_px: f64) -> f64 {
    subtitle_box_y_for_text_height_ffyl(text_height_px, false)
}

/// FFYL-aware variant of [`subtitle_box_y_for_text_height`]: identical when `ffyl_active == false`,
/// and anchored to [`SUBTITLE_FFYL_BOTTOM_Y`] (`464.0`) during active FFYL so subtitles stay flat
/// (outside `Hud3dWarp` bottom corners) and never collide with `p1.ffyl`'s skull or `"FIGHT FOR
/// YOUR LIFE!"` bar (**UNVERIFIED** host layout).
pub fn subtitle_box_y_for_text_height_ffyl(text_height_px: f64, ffyl_active: bool) -> f64 {
    let h = if text_height_px.is_finite() && text_height_px > 0.0 {
        text_height_px
    } else {
        SUBTITLE_SINGLE_LINE_HEIGHT_PX
    };
    if ffyl_active {
        (SUBTITLE_FFYL_BOTTOM_Y - h)
            .min(SUBTITLE_FFYL_BOTTOM_Y)
            .max(SUBTITLE_FFYL_MIN_TOP_Y)
    } else {
        (SUBTITLE_BOTTOM_Y - h)
            .min(HUD_XP_BAR_TOP_Y - h - 4.0)
            .max(SUBTITLE_MIN_TOP_Y)
    }
}

// ------------------------------------------------------------------------------------------------ pure formulas

/// Normalizes runs of whitespace inside a dialogue subtitle line to single ASCII spaces.
pub fn normalize_subtitle_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Estimates a caption's display duration (seconds) using the same `18 chars/sec` reading rate
/// (`clamp(3.2, 8.5)`) used by play-mode story dialogue (`play.rs`; **UNVERIFIED** host heuristic).
pub fn estimate_subtitle_duration_sec(text: &str) -> f32 {
    let chars = text.chars().count() as f32;
    (chars / 18.0).clamp(3.2, 8.5)
}

fn strip_trailing_closers(word: &str) -> &str {
    word.trim_end_matches(|c: char| matches!(c, '"' | '\'' | ')' | ']' | '\u{201D}' | '\u{2019}'))
}

fn ends_with_sentence_boundary(word: &str) -> bool {
    let core = strip_trailing_closers(word);
    core.ends_with('.')
        || core.ends_with('!')
        || core.ends_with('?')
        || core.ends_with('\u{2026}')
}

fn ends_with_clause_boundary(word: &str) -> bool {
    let core = strip_trailing_closers(word);
    core.ends_with(',')
        || core.ends_with(';')
        || core.ends_with(':')
        || core.ends_with('\u{2014}')
        || core.ends_with('\u{2013}')
        || word == "-"
        || word == "--"
}

/// Paginates a dialogue subtitle line into segments of at most `max_page_chars` characters on
/// sentence, clause, or word boundaries without dropping or altering any word (**UNVERIFIED**).
///
/// Guarantees `paginate_subtitle_text(s, n).join(" ") == normalize_subtitle_whitespace(s)` for
/// every input string `s` and `n >= 1`.
pub fn paginate_subtitle_text(text: &str, max_page_chars: usize) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    let cap = max_page_chars.max(1);
    let word_lens: Vec<usize> = words.iter().map(|w| w.chars().count()).collect();
    let total_chars: usize = word_lens.iter().sum::<usize>() + words.len().saturating_sub(1);
    if total_chars <= cap {
        return vec![words.join(" ")];
    }

    let mut pages = Vec::new();
    let mut start = 0usize;

    while start < words.len() {
        let rem_words = words.len() - start;
        let rem_chars: usize =
            word_lens[start..].iter().sum::<usize>() + rem_words.saturating_sub(1);
        if rem_chars <= cap {
            pages.push(words[start..].join(" "));
            break;
        }

        // Furthest exclusive word index that fits inside `cap` (always advances by at least 1 word
        // so an unbreakable long token is preserved intact rather than dropped or looping).
        let mut max_end = start + 1;
        let mut fit_len = word_lens[start];
        while max_end < words.len() {
            let next_len = fit_len + 1 + word_lens[max_end];
            if next_len > cap {
                break;
            }
            fit_len = next_len;
            max_end += 1;
        }

        let rem_pages = rem_chars.div_ceil(cap).max(2);
        let min_target = ((cap * 45) / 100).max(1);
        let target_chars = (rem_chars / rem_pages).clamp(min_target, cap);
        let min_boundary_chars = (cap * 35) / 100;

        let mut best_sentence: Option<(usize, usize)> = None;
        let mut best_clause: Option<(usize, usize)> = None;
        let mut best_balanced_word: Option<(usize, usize)> = None;
        let mut cur_len = 0usize;

        for end in (start + 1)..=max_end {
            let w_idx = end - 1;
            if w_idx == start {
                cur_len = word_lens[w_idx];
            } else {
                cur_len += 1 + word_lens[w_idx];
            }
            let dist = cur_len.abs_diff(target_chars);
            let word = words[w_idx];

            if cur_len >= min_boundary_chars {
                if ends_with_sentence_boundary(word) {
                    if best_sentence.is_none_or(|(_, best_d)| dist <= best_d) {
                        best_sentence = Some((end, dist));
                    }
                } else if ends_with_clause_boundary(word)
                    && best_clause.is_none_or(|(_, best_d)| dist <= best_d)
                {
                    best_clause = Some((end, dist));
                }
            }
            if best_balanced_word.is_none_or(|(_, best_d)| dist <= best_d) {
                best_balanced_word = Some((end, dist));
            }
        }

        let chosen_end = if let Some((end, _)) = best_sentence {
            end
        } else if let Some((end, _)) = best_clause {
            end
        } else if rem_pages == 2 {
            best_balanced_word.map_or(max_end, |(end, _)| end)
        } else {
            max_end
        };

        let chosen_end = chosen_end.clamp(start + 1, max_end);
        pages.push(words[start..chosen_end].join(" "));
        start = chosen_end;
    }

    pages
}

/// Computes monotonically increasing cumulative end timestamps (seconds) for `pages` distributed
/// proportionally to each page's character count over `total_duration_sec` (**UNVERIFIED**).
pub fn compute_subtitle_page_end_secs(pages: &[String], total_duration_sec: f32) -> Vec<f32> {
    if pages.is_empty() {
        return Vec::new();
    }
    let dur = if total_duration_sec.is_finite() && total_duration_sec > 0.0 {
        total_duration_sec
    } else {
        3.2
    };
    if pages.len() == 1 {
        return vec![dur];
    }
    let weights: Vec<usize> = pages.iter().map(|p| p.chars().count().max(1)).collect();
    let total_weight: usize = weights.iter().sum::<usize>().max(1);
    let mut ends = Vec::with_capacity(pages.len());
    let mut cum = 0usize;
    for (idx, weight) in weights.iter().enumerate() {
        cum += *weight;
        if idx + 1 == pages.len() {
            ends.push(dur);
        } else {
            ends.push(dur * (cum as f32 / total_weight as f32));
        }
    }
    ends
}

/// Classifies an unnamed `p1.init.instance*` child clip using its local bounds and timeline
/// structure in `UI_HUD/HUD.swf` (`p1.init` = Sprite `926`, anchored at `y = 539.1`):
/// - Stray decorative `[ ]` corner brackets (`4x Sprite 891`, `Shape 733`): lower center band
///   (`y in -60..=60`, `x in 300..=850`), tiny square footprint (`w, h <= 20`, `|w - h| <= 4`),
///   48-frame timeline (`total_frames >= 30`). Suppressed across all bootup modules.
/// - Stray lower `[ ]` module icon boxes (`Sprite 906` in `"weapon"` and sibling single-module
///   boxes): same lower center band (`y in -60..=60`, `x in 300..=850`), compact box (`w <= 240`,
///   `h <= 70`) containing a nested unnamed `instance*` child. Restricted strictly to single-module
///   bootups (`module != HudBootupModule::Health`) so `"health"` F78 (`Sprite 890`, Health module
///   progress/graphic) and F172 (`Sprite 895`, XP module graphic) render completely intact.
///
/// Deliberately preserves unnamed banner wipe/reveal clips at `x ~= 22, y in -153..-122`
/// (`total_frames == 19`), wide progress/glow animations (`w > 240`), and all named clips
/// (`titleText`, `textbkgd`, `initializing`; **UNVERIFIED** host classification).
pub fn is_p1_init_stray_bracket_clip_for_module(
    module: HudBootupModule,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    total_frames: Option<f64>,
    has_nested_instance: bool,
) -> bool {
    if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() {
        return false;
    }
    let in_lower_band = (-60.0..=60.0).contains(&y) && (300.0..=850.0).contains(&x);
    if !in_lower_band {
        return false;
    }
    let is_corner_bracket = w >= 0.0
        && h >= 0.0
        && w <= 20.0
        && h <= 20.0
        && (w - h).abs() <= 4.0
        && total_frames.is_some_and(|tf| tf.is_finite() && tf >= 30.0);
    let is_lower_icon_box = module != HudBootupModule::Health
        && has_nested_instance
        && w > 0.0
        && w <= 240.0
        && h >= 0.0
        && h <= 70.0;
    is_corner_bracket || is_lower_icon_box
}

/// Convenience single-module wrapper for [`is_p1_init_stray_bracket_clip_for_module`]
/// (`HudBootupModule::Weapon`; **UNVERIFIED** host classification).
pub fn is_p1_init_stray_bracket_clip(
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    total_frames: Option<f64>,
    has_nested_instance: bool,
) -> bool {
    is_p1_init_stray_bracket_clip_for_module(
        HudBootupModule::Weapon,
        x,
        y,
        w,
        h,
        total_frames,
        has_nested_instance,
    )
}

fn sanitize_unit_frac(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

fn clamp01(v: f32) -> f64 {
    f64::from(sanitize_unit_frac(v))
}

/// Maps a `0.0..=1.0` fill fraction to a 100-frame BL2 bar where frame `1` is full and frame `100`
/// is empty (`p1.health`, `p1.shield`, `p1.bullets`, `p1.grenades`, `p1.dying1.bleedout`).
pub fn bar_frame_down(fill: f32) -> u32 {
    let clamped = clamp01(fill);
    let frame = 1.0 + ((1.0 - clamped) * 99.0).round();
    (frame as u32).clamp(1, 100)
}

/// Returns `true` when the player is alive (`health > 0`) at critical health (`<= 25%` of
/// `max_health`), lighting up `UI_HUD/HUD.swf`'s critical-health red warning triangle
/// (`Sprite 629 -> Sprite 628` on `p1.health` frames `67..=99`) and pulsing `p1.health.flash`
/// (**UNVERIFIED** native threshold).
pub fn is_critical_health(health: f32, max_health: f32) -> bool {
    health.is_finite()
        && max_health.is_finite()
        && max_health > 0.0
        && health > 0.0
        && (health / max_health) <= HUD_CRITICAL_HEALTH_FRAC
}

/// Maps a `0.0..=1.0` XP progress fraction to `p1.xpbar` frame `1..=100` (frame `N` is `N%` full).
pub fn xp_frame(fill: f32) -> u32 {
    let clamped = clamp01(fill);
    let frame = (clamped * 100.0).round() as u32;
    frame.clamp(1, 100)
}

/// Formats an XP gain popup string matching live `Borderlands2.exe` (`ORACLE-LIVE-1`:
/// `ref_xp_popup.png`, `ref_xp_popup_t2.png`, `glacial_world_truth.json` `xp_trace` ->
/// `p1.xp.xp.xp.text = "250xp"` — lowercase `xp`, no `+` prefix, no space).
pub fn format_xp_gain_text(amount: u32) -> String {
    format!("{amount}xp")
}

/// Returns `true` for Borderlands 2 Voice-of-God (`Part_VoG_Echo`) callers (`Angel` and `Lilith`),
/// which live `ORACLE-LIVE-1` (`angel_vog.json`, `ref_angel_live.png`) confirmed render via the
/// screen-space `Part_VoG_Echo` hologram (`AngelVogPass`) while leaving `p1.minimapEcho.echo`
/// idle on Frame 1 with empty `name.text`.
pub fn is_vog_echo_caller(caller_name: &str) -> bool {
    let trimmed = caller_name.trim();
    trimmed.eq_ignore_ascii_case("Angel") || trimmed.eq_ignore_ascii_case("Lilith")
}

fn parse_hex_rgb_u32(hex: &str, fallback: u32) -> u32 {
    let digits = hex.trim().strip_prefix('#').unwrap_or(hex.trim());
    if digits.len() == 6 {
        u32::from_str_radix(digits, 16).unwrap_or(fallback)
    } else {
        fallback
    }
}

/// Maps a `0.0..=1.0` remaining cooldown fraction to `p1.character.cooldown` frame `2..=100`
/// (`docs/verification/ACTION_SKILL_HUD.md`: `100` = ready green Siren, `2` = active gold flames,
/// `3..=99` = receding dark-red veil).
pub fn action_skill_cooldown_frame(cooldown_left: f32) -> u32 {
    let clamped = clamp01(cooldown_left);
    let frame = (2.0 + 98.0 * (1.0 - clamped)).floor() as u32;
    frame.clamp(2, 100)
}

/// Maps a `0.0..=1.0` remaining Phaselock duration fraction to `p1.activeAbility.bar` frame `1..=100`
/// (`docs/verification/ACTION_SKILL_HUD.md`: `1` = full emblem bar, `100` = empty).
pub fn action_skill_active_bar_frame(active_left: f32) -> u32 {
    let clamped = clamp01(active_left);
    let frame = (1.0 + 99.0 * (1.0 - clamped)).floor() as u32;
    frame.clamp(1, 100)
}

/// Concise HUD readout describing the Action Skill readiness/cooldown bar (`[F] Phaselock` etc.;
/// `UNVERIFIED` host UI prompt formatting).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSkillHudCue {
    pub unlocked: bool,
    pub ready: bool,
    pub active: bool,
    pub cooldown_frame: u32,
    pub active_bar_frame: Option<u32>,
    pub prompt_label: String,
}

/// Computes the Action Skill keycap/cooldown cue (`[F] Phaselock` when ready at Level 5+,
/// `"ACTIVE"` while running, `"COOLDOWN XX%"` while recharging, `"LOCKED (LV 5)"` below Level 5;
/// `UNVERIFIED` host UI formatting).
pub fn action_skill_hud_cue(
    class_icon: HudVaultHunterIcon,
    level: u32,
    cooldown_remaining: f32,
    active_remaining: Option<f32>,
) -> ActionSkillHudCue {
    let skill_name = match class_icon {
        HudVaultHunterIcon::Siren => "Phaselock",
        HudVaultHunterIcon::Commando => "Sabre Turret",
        HudVaultHunterIcon::Gunzerker => "Gunzerking",
        HudVaultHunterIcon::Assassin => "Decepti0n",
        HudVaultHunterIcon::Mechromancer => "Deathtrap",
        HudVaultHunterIcon::Psycho => "Buzz Axe Rampage",
    };
    if level < HUD_ACTION_SKILL_UNLOCK_LEVEL {
        return ActionSkillHudCue {
            unlocked: false,
            ready: false,
            active: false,
            cooldown_frame: 2,
            active_bar_frame: None,
            prompt_label: format!("LOCKED (LV {HUD_ACTION_SKILL_UNLOCK_LEVEL})"),
        };
    }
    if let Some(rem) = active_remaining {
        let clamped = sanitize_unit_frac(rem);
        return ActionSkillHudCue {
            unlocked: true,
            ready: false,
            active: true,
            cooldown_frame: action_skill_cooldown_frame(1.0),
            active_bar_frame: Some(action_skill_active_bar_frame(clamped)),
            prompt_label: format!("{skill_name} ACTIVE"),
        };
    }
    let cd = sanitize_unit_frac(cooldown_remaining);
    if cd <= 0.001 {
        ActionSkillHudCue {
            unlocked: true,
            ready: true,
            active: false,
            cooldown_frame: action_skill_cooldown_frame(0.0),
            active_bar_frame: None,
            prompt_label: format!("[F] {skill_name}"),
        }
    } else {
        let pct_done = ((1.0 - cd) * 100.0).round().clamp(0.0, 99.0) as u32;
        ActionSkillHudCue {
            unlocked: true,
            ready: false,
            active: false,
            cooldown_frame: action_skill_cooldown_frame(cd),
            active_bar_frame: None,
            prompt_label: format!("{skill_name} {pct_done}%"),
        }
    }
}

/// Persistent `_root` MovieClip name for the host Outrunner / vehicle HUD overlay
/// (`_root.__ow_vehicle_hud`; **UNVERIFIED** live).
pub const HUD_VEHICLE_ROOT_CLIP: &str = "__ow_vehicle_hud";

/// Depth on `_root` for [`HUD_VEHICLE_ROOT_CLIP`] (above weapon card `19_100`, below XP popups
/// `19_200`; **UNVERIFIED**).
const HUD_VEHICLE_ROOT_DEPTH: f64 = 19_150.0;

/// Occupied seat role inside a first-hour vehicle (Outrunner in `Ice_P`; **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum VehicleSeatKind {
    #[default]
    Driver,
    Gunner,
    Passenger,
}

impl VehicleSeatKind {
    /// Short uppercase seat badge shown on the vehicle HUD header (`UNVERIFIED`).
    pub const fn label(self) -> &'static str {
        match self {
            VehicleSeatKind::Driver => "DRIVER",
            VehicleSeatKind::Gunner => "GUNNER",
            VehicleSeatKind::Passenger => "PASSENGER",
        }
    }

    /// Default seat-switch hint string (`UNVERIFIED` host keybinding label).
    pub const fn switch_seat_prompt(self) -> &'static str {
        match self {
            VehicleSeatKind::Driver => "[C] GUNNER SEAT",
            VehicleSeatKind::Gunner => "[C] DRIVER SEAT",
            VehicleSeatKind::Passenger => "[C] SWITCH SEAT",
        }
    }
}

/// Vehicle HUD payload rendered onto `_root.__ow_vehicle_hud` while driving (e.g. Catch-A-Ride
/// Outrunner in `Ice_P` Three Horns Divide; **UNVERIFIED** host layout & styling).
#[derive(Debug, Clone, PartialEq)]
pub struct VehicleHudState {
    pub vehicle_name: String,
    pub health: f32,
    pub max_health: f32,
    /// Normalized turbo boost fuel fraction in `0.0..=1.0`.
    pub boost_frac: f32,
    pub boost_active: bool,
    pub seat: VehicleSeatKind,
    /// Optional mounted turret heat fraction in `0.0..=1.0`.
    pub turret_heat_frac: f32,
    pub turret_overheated: bool,
    pub exit_prompt: String,
    pub switch_seat_prompt: String,
}

impl VehicleHudState {
    /// Builds a default Outrunner HUD snapshot for `Ice_P` driving (`UNVERIFIED`).
    pub fn new_outrunner(
        health: f32,
        max_health: f32,
        boost_frac: f32,
        boost_active: bool,
        seat: VehicleSeatKind,
    ) -> Self {
        Self {
            vehicle_name: "OUTRUNNER".to_string(),
            health,
            max_health,
            boost_frac,
            boost_active,
            seat,
            turret_heat_frac: 0.0,
            turret_overheated: false,
            exit_prompt: "[E] EXIT".to_string(),
            switch_seat_prompt: seat.switch_seat_prompt().to_string(),
        }
    }

    /// Safe normalized health fraction in `0.0..=1.0`.
    pub fn health_frac(&self) -> f32 {
        if self.max_health.is_finite() && self.max_health > 0.0 && self.health.is_finite() {
            (self.health / self.max_health).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }

    /// True when vehicle health is alive and at or below critical threshold (`<= 25%`; `UNVERIFIED`).
    pub fn is_critical_health(&self) -> bool {
        is_critical_health(self.health, self.max_health)
    }

    /// Maps vehicle health onto BL2's 100-frame down bar (`1` full .. `100` empty).
    pub fn health_frame_down(&self) -> u32 {
        enemy_bar_frame_down(self.health_frac())
    }

    /// Maps turbo boost fraction onto a `0..=100` percentage bar fill.
    pub fn boost_pct(&self) -> u32 {
        (sanitize_unit_frac(self.boost_frac) * 100.0).round() as u32
    }

    /// Concise header summary line (`"OUTRUNNER | DRIVER"`; `UNVERIFIED`).
    pub fn header_text(&self) -> String {
        let name = self.vehicle_name.trim();
        let display = if name.is_empty() { "VEHICLE" } else { name };
        format!("{} | {}", display.to_ascii_uppercase(), self.seat.label())
    }

    /// Concise footer prompt line (`"[E] EXIT   [C] GUNNER SEAT"`; `UNVERIFIED`).
    pub fn prompt_text(&self) -> String {
        let exit = self.exit_prompt.trim();
        let seat = self.switch_seat_prompt.trim();
        match (exit.is_empty(), seat.is_empty()) {
            (false, false) => format!("{exit}   {seat}"),
            (false, true) => exit.to_string(),
            (true, false) => seat.to_string(),
            (true, true) => String::new(),
        }
    }

    /// Converts vehicle speed in Unreal units/s (cm/s) into clamped km/h (`0..=400`, NaN-safe;
    /// **UNVERIFIED** host readout).
    pub fn speed_kph_clamped(speed_uu_per_sec: f32) -> u32 {
        if !speed_uu_per_sec.is_finite() {
            return 0;
        }
        (speed_uu_per_sec.abs() * 0.036).clamp(0.0, 400.0).round() as u32
    }
}

/// Encodes `text` for Flash `TextField.htmlText`, replacing every non-ASCII code point (including
/// U+00A0 no-break space -> `&#160;` and non-BMP characters) plus `<`, `>`, `&` with numeric HTML
/// character references (`docs/verification/HUD_PARITY.md`, `tools/hud_overlay/hud_fields.js`).
pub fn encode_html_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    for ch in text.chars() {
        let code = ch as u32;
        if code > 127 || matches!(ch, '<' | '>' | '&') {
            let _ = write!(out, "&#{code};");
        } else {
            out.push(ch);
        }
    }
    out
}

/// Returns true when `text` contains non-ASCII characters and should be sent through `htmlText`
/// using [`encode_html_text`] (matching `tools/hud_overlay/hud_fields.js`).
pub fn needs_html_text(text: &str) -> bool {
    !text.is_ascii()
}

/// Formats an ammo or grenade ratio with U+00A0 no-break spaces around `/` (`HUD_PARITY.md`: `12 / 340`).
pub fn format_ratio_nbsp(left: i32, right: i32) -> String {
    format!("{left}\u{00A0}/\u{00A0}{right}")
}

/// Formats a health or shield pool rounded to the nearest non-negative integer (`HUD_PARITY.md`).
pub fn format_rounded_pool(value: f32) -> String {
    if !value.is_finite() || value <= 0.0 {
        return "0".to_string();
    }
    format!("{}", value.round() as u64)
}

/// Formats the player level zero-padded to at least two digits (`HUD_PARITY.md`: `"08"`, `"72"`).
pub fn format_level_text(level: u32) -> String {
    format!("{level:02}")
}

/// Crosshair and ammo-icon frame mapping for a weapon archetype on `UI_HUD.HUD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WeaponHudFrames {
    /// `p1.crosshairs.outer` frame (crosshair style).
    pub outer_frame: u32,
    /// `p1.crosshairs.outer.weapon` idle spread frame.
    pub spread_frame: u32,
    /// `p1.bullets.bullet_icon` frame (ammo type icon).
    pub ammo_icon_frame: u32,
    /// True only when confirmed against a live BL2 HUD read (`HUD_PARITY.md`: `Pistol`, `Shotgun`).
    pub verified_live: bool,
}

/// Returns the crosshair style, idle spread, and ammo-icon frames for `family`.
///
/// `Pistol` (`3 / 9 / 3`) and `Shotgun` (`7 / 17 / 5`) were read live in the running game
/// (`docs/verification/HUD_PARITY.md`, 2026-10-22). All other families are **UNVERIFIED** host
/// approximations.
pub const fn weapon_hud_frames(family: WeaponFamily) -> WeaponHudFrames {
    match family {
        WeaponFamily::Pistol => WeaponHudFrames {
            outer_frame: 3,
            spread_frame: 9,
            ammo_icon_frame: 3,
            verified_live: true,
        },
        WeaponFamily::Shotgun => WeaponHudFrames {
            outer_frame: 7,
            spread_frame: 17,
            ammo_icon_frame: 5,
            verified_live: true,
        },
        // UNVERIFIED host approximations for weapon families not captured in the 2026-10-22 live read.
        WeaponFamily::Smg => WeaponHudFrames {
            outer_frame: 4,
            spread_frame: 11,
            ammo_icon_frame: 2,
            verified_live: false,
        },
        WeaponFamily::AssaultRifle => WeaponHudFrames {
            outer_frame: 2,
            spread_frame: 10,
            ammo_icon_frame: 1,
            verified_live: false,
        },
        WeaponFamily::SniperRifle => WeaponHudFrames {
            outer_frame: 6,
            spread_frame: 6,
            ammo_icon_frame: 4,
            verified_live: false,
        },
        WeaponFamily::Launcher => WeaponHudFrames {
            outer_frame: 5,
            spread_frame: 12,
            ammo_icon_frame: 6,
            verified_live: false,
        },
    }
}

/// Computes the active crosshair spread frame by adding an optional firing bloom widening (`0.0..=1.0`,
/// **UNVERIFIED** host approximation) onto `base_spread`.
pub fn crosshair_spread_frame(base_spread: u32, bloom: f32) -> u32 {
    let b = clamp01(bloom);
    let delta = (b * MAX_BLOOM_SPREAD_DELTA).round() as u32;
    base_spread.saturating_add(delta).clamp(1, 30)
}

/// Result of [`project_turned_clip`] matching `tools/hud_overlay/hud3d.js` (UNVERIFIED host 2D stand-in
/// for Scaleform's `_yrotation` 3D cluster turn).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurnedClipProjection {
    pub x0: f64,
    pub y0: f64,
    pub sx: f64,
    pub sy: f64,
}

/// Focal length in stage pixels derived from `UI_HUD.HUD_Definition.View3DFOV = 70°` across 1280 px.
pub fn hud_3d_focal_px() -> f64 {
    let half_fov_rad = (HUD_VIEW_3D_FOV_DEG * 0.5) * (std::f64::consts::PI / 180.0);
    HUD_STAGE_CX / tan_f64(half_fov_rad)
}

/// Projects a clip turned `angle_deg` degrees about its vertical origin `(ox, oy)` with local
/// stage-pixel horizontal bounds `[u0, u1]` into a 2D affine scale + position meeting the perspective
/// projection at both edges horizontally and at their midpoint vertically (`tools/hud_overlay/hud3d.js`,
/// **UNVERIFIED** host approximation).
pub fn project_turned_clip(
    angle_deg: f64,
    ox: f64,
    oy: f64,
    u0: f64,
    u1: f64,
) -> TurnedClipProjection {
    let focal = hud_3d_focal_px();
    let depth = focal / HUD_3D_SCALE;
    let rad = angle_deg * (std::f64::consts::PI / 180.0);
    let s = sin_f64(rad);
    let c = cos_f64(rad);

    let proj_x = |u: f64| HUD_STAGE_CX + (ox + u * c - HUD_STAGE_CX) * focal / (depth + u * s);
    let x_u0 = proj_x(u0);
    let sx = if u1 > u0 {
        (proj_x(u1) - x_u0) / (u1 - u0)
    } else {
        focal * c / depth
    };
    let w_mid = depth + 0.5 * (u0 + u1) * s;
    let sy = focal / w_mid;
    TurnedClipProjection {
        x0: x_u0 - sx * u0,
        y0: HUD_STAGE_CY + (oy - HUD_STAGE_CY) * sy,
        sx,
        sy,
    }
}

// ------------------------------------------------------------------------------------------------ Bl2HudState

/// Selectable Borderlands 2 Vault Hunter class icon & active-ability HUD profile for `UI_HUD.HUD`
/// (AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Verified `p1.character` frame labels in `UI_HUD.HUD` (12 frames):
/// `1: "none"`, `2: "soldier"`, `3: "merc"`, `4: "assassin"`, `5: "siren"`, `6: "aa"`,
/// `7..=11: "*_none"`, `12: "vehicle"`.
///
/// Verified `p1.activeAbility` frame labels in `UI_HUD.HUD` (12 frames):
/// `1: "none"`, `3: "siren_action"`, `5: "soldier_action"`, `7: "assassin_action"`,
/// `9: "merc_action"`, `11: "dlc"`.
///
/// **Verification status:**
/// - `Siren` (`p1.character` frame `6` / `"aa"`, `AA-Siren.swf`, `p1.activeAbility` `"siren_action"` frame `3`):
///   confirmed live in the running game (`docs/verification/ACTION_SKILL_HUD.md`).
/// - `Commando`, `Gunzerker`, `Assassin`, `Mechromancer`, `Psycho`: labels, frame indices, and icon paths
///   inspected from local `UI_HUD.HUD` + `Startup.upk` / `Tulip` / `Lilac` packages; live in-game parity
///   remains **UNVERIFIED**.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HudVaultHunterIcon {
    #[default]
    Siren,
    Commando,
    Gunzerker,
    Assassin,
    Mechromancer,
    Psycho,
}

impl HudVaultHunterIcon {
    /// All 6 Borderlands 2 Vault Hunters in canonical order.
    pub const fn all() -> [Self; 6] {
        [
            Self::Siren,
            Self::Commando,
            Self::Gunzerker,
            Self::Assassin,
            Self::Mechromancer,
            Self::Psycho,
        ]
    }

    /// `p1.character` frame index in `UI_HUD.HUD` (`1..=12`).
    ///
    /// - `Siren`: `6` (`"aa"`, confirmed live in `ACTION_SKILL_HUD.md`; `"siren"` is frame `5` with identical children).
    /// - `Commando`: `2` (`"soldier"`, **UNVERIFIED** live).
    /// - `Gunzerker`: `3` (`"merc"`, **UNVERIFIED** live).
    /// - `Assassin`: `4` (`"assassin"`, **UNVERIFIED** live).
    /// - `Mechromancer` / `Psycho`: `6` (`"aa"`, DLC generic action-skill slot in `UI_HUD.HUD`; **UNVERIFIED** live).
    pub const fn character_frame(self) -> u32 {
        match self {
            Self::Siren => MAYA_CHARACTER_FRAME,
            Self::Commando => 2,
            Self::Gunzerker => 3,
            Self::Assassin => 4,
            Self::Mechromancer | Self::Psycho => 6,
        }
    }

    /// `p1.character` frame label corresponding to [`Self::character_frame`] in `UI_HUD.HUD`.
    pub const fn character_label(self) -> &'static str {
        match self {
            Self::Siren => "aa",
            Self::Commando => "soldier",
            Self::Gunzerker => "merc",
            Self::Assassin => "assassin",
            Self::Mechromancer | Self::Psycho => "aa",
        }
    }

    /// Action-skill icon SWF path loaded into `p1.character.cooldown.icon.placeholderTexture`.
    pub const fn skill_icon_path(self) -> &'static str {
        match self {
            Self::Siren => MAYA_SKILL_ICON_PATH,
            Self::Commando => COMMANDO_SKILL_ICON_PATH,
            Self::Gunzerker => GUNZERKER_SKILL_ICON_PATH,
            Self::Assassin => ASSASSIN_SKILL_ICON_PATH,
            Self::Mechromancer => MECHROMANCER_SKILL_ICON_PATH,
            Self::Psycho => PSYCHO_SKILL_ICON_PATH,
        }
    }

    /// `p1.activeAbility` frame label used while this class's action skill is actively draining.
    pub const fn active_ability_label(self) -> &'static str {
        match self {
            Self::Siren => "siren_action",
            Self::Commando => "soldier_action",
            Self::Gunzerker => "merc_action",
            Self::Assassin => "assassin_action",
            Self::Mechromancer | Self::Psycho => "dlc",
        }
    }

    /// `p1.activeAbility` frame index corresponding to [`Self::active_ability_label`] in `UI_HUD.HUD`.
    pub const fn active_ability_frame(self) -> u32 {
        match self {
            Self::Siren => 3,
            Self::Commando => 5,
            Self::Assassin => 7,
            Self::Gunzerker => 9,
            Self::Mechromancer | Self::Psycho => 11,
        }
    }

    /// Child clip path inside `p1.activeAbility` carrying the 100-frame draining bar (`1` full .. `100` empty),
    /// or `None` when the frame has no bar child (`assassin_action` frame `7`).
    pub const fn active_ability_bar_path(self) -> Option<&'static str> {
        match self {
            Self::Siren | Self::Commando | Self::Gunzerker => Some("p1.activeAbility.bar"),
            Self::Assassin => None,
            // In `UI_HUD.HUD` frame 11 (`"dlc"`), the 100-frame bar clip is named `placeholderTexture`.
            Self::Mechromancer | Self::Psycho => Some("p1.activeAbility.placeholderTexture"),
        }
    }

    /// Optional DLC active-ability bar SWF path for `Mechromancer` and `Psycho` (**UNVERIFIED** live).
    pub const fn dlc_active_bar_swf_path(self) -> Option<&'static str> {
        match self {
            Self::Mechromancer => Some("UI_Tulip_HUD_AABar/Mechromancer.swf"),
            Self::Psycho => Some("UI_Lilac_HUD_AABar/Psycho.swf"),
            _ => None,
        }
    }
}

/// One active kill-skill or buff/debuff slot rendered into `p1.triggeredSkills.rush1..=rush5`
/// (bounded up to [`MAX_HUD_SKILL_BUFF_SLOTS`] = 5 active slots; **UNVERIFIED** live in-game).
#[derive(Debug, Clone, PartialEq)]
pub struct HudSkillBuffSlot {
    /// Human-readable skill or buff identifier (carried for host diagnostics / future icon mapping).
    pub label: String,
    /// Remaining buff duration fraction in `0.0..=1.0` (`1.0` = full, `0.0` = expired; NaN/non-finite clamps to `0.0`).
    pub remaining_frac: f32,
    /// Optional stack counter (`0` hides `stackingText`, `1..=255` displays the numeric count).
    pub stacks: u8,
    /// When `true`, selects `"flaskBuff"` (frame 6) instead of `"triggeredSkills"` (frame 5) on `rushN` (**UNVERIFIED**).
    pub is_debuff: bool,
}

impl HudSkillBuffSlot {
    /// Constructs a new [`HudSkillBuffSlot`].
    pub fn new(
        label: impl Into<String>,
        remaining_frac: f32,
        stacks: u8,
        is_debuff: bool,
    ) -> Self {
        Self {
            label: label.into(),
            remaining_frac,
            stacks,
            is_debuff,
        }
    }

    /// Returns `remaining_frac` clamped to `0.0..=1.0` with NaN / non-finite values mapped to `0.0`.
    pub fn clamped_remaining_frac(&self) -> f32 {
        sanitize_unit_frac(self.remaining_frac)
    }

    /// Maps [`Self::remaining_frac`] to `p1.triggeredSkills.rushN.cooldown` frame `1..=100`
    /// (`1` = full remaining / no veil, `100` = expired; inspected from `UI_HUD.HUD`, **UNVERIFIED** live).
    pub fn cooldown_frame(&self) -> u32 {
        bar_frame_down(self.remaining_frac)
    }

    /// Target frame label on `p1.triggeredSkills.rushN` (`"triggeredSkills"` frame 5 vs `"flaskBuff"` frame 6; **UNVERIFIED** live).
    pub const fn rush_frame_label(&self) -> &'static str {
        if self.is_debuff {
            "flaskBuff"
        } else {
            "triggeredSkills"
        }
    }

    /// Formatted `stackingText` string (`""` when `stacks == 0`, otherwise decimal stack count).
    pub fn stacking_text(&self) -> String {
        if self.stacks == 0 {
            String::new()
        } else {
            self.stacks.to_string()
        }
    }
}

/// Overlay state for 6-Vault-Hunter action-skill class switching, active-duration drain, kill-skill
/// buff slots (capped at 5), and shield-breaking pulse (`p1.shielddown`), applied via
/// [`Bl2HudDriver::apply_skill_class_state`] without requiring external callers to alter `Bl2HudState`
/// construction (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live for non-Siren classes).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bl2HudSkillClassOverlay {
    pub class_icon: HudVaultHunterIcon,
    /// `Some(remaining_frac)` in `0.0..=1.0` while the action skill is actively running; `None` when
    /// ready or recharging on cooldown. NaN / non-finite values clamp cleanly to `0.0`.
    pub action_skill_active_frac: Option<f32>,
    /// Active kill-skill / buff slots (capped at [`MAX_HUD_SKILL_BUFF_SLOTS`] = 5).
    pub active_buffs: Vec<HudSkillBuffSlot>,
    /// Rising-edge (`false -> true`) trigger for `p1.shielddown` (`"go"`, frame 2).
    pub shield_breaking_pulse: bool,
}

/// One objective row shown in `p1.MissionNotifications.Module2..6` (`HUD_PARITY.md`).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTrackerLine {
    pub text: String,
    pub complete: bool,
    pub optional: bool,
}

impl MissionTrackerLine {
    pub fn new(text: impl Into<String>, complete: bool, optional: bool) -> Self {
        Self {
            text: text.into(),
            complete,
            optional,
        }
    }

    /// Builds a multi-objective tracker row formatted as `"<text>: <progress>/<target>"`, marking
    /// `complete = true` automatically when `target > 0 && progress >= target` (`UNVERIFIED`).
    pub fn with_progress(
        text: impl Into<String>,
        progress: u32,
        target: u32,
        optional: bool,
    ) -> Self {
        let base = text.into();
        let clamped_target = target.max(1);
        let clamped_prog = progress.min(clamped_target);
        let complete = target > 0 && progress >= target;
        let label = format!("{base}: {clamped_prog}/{clamped_target}");
        Self {
            text: label,
            complete,
            optional,
        }
    }
}

/// Active mission tracker payload for `p1.MissionNotifications.Module1..6` (`HUD_PARITY.md`, UNVERIFIED).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissionTrackerState {
    pub mission: String,
    pub turn_in: bool,
    /// Optional localized turn-in label; `None` preserves the movie's own built-in text.
    pub turn_in_label: Option<String>,
    pub lines: Vec<MissionTrackerLine>,
}

impl MissionTrackerState {
    pub fn new(mission: impl Into<String>, lines: Vec<MissionTrackerLine>) -> Self {
        Self {
            mission: mission.into(),
            turn_in: false,
            turn_in_label: None,
            lines,
        }
    }
}

/// Interaction / use prompt shown on `p1.tools` (`docs/verification/CONTROLS.md:156-158`,
/// `docs/verification/HUD_PARITY.md`, `tools/hud_overlay/hud_fields.js`).
///
/// Verified `p1.tools` frame labels present in real `UI_HUD.HUD` (59-frame clip):
/// `"none"` (1), `"use"` (2, pointing hand), `"smash"` (3), `"objective"` (4), `"open"` (5, chest),
/// `"drive"` (6), `"flip"` (7), `"guns"` (8, gun), `"talk"` (9, speech bubble), `"bountyboard"` (10),
/// `"computer"` (11, terminal/console — matches `01_real_fast_travel_station.png` for `[E] TRAVEL`),
/// `"heal"` (12), `"shop"` (13, dollar sign), `"cannotUse"` (14), `"full"` (15), `"pickup"` (55, grab hand),
/// `"full_static"` (56), `"full_ammo"` (57), `"full_weapon"` (58), `"trade"` (59).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsePromptState {
    /// Frame label on `p1.tools` (e.g. `"use"`, `"computer"`, `"shop"`, `"open"`, `"talk"`, `"pickup"`, `"guns"`).
    pub frame: String,
    /// Text written to the bound `desc` variable on `p1.tools` (preserving `[E] <ACTION>` cleanly).
    pub text: String,
}

impl UsePromptState {
    pub fn new(frame: impl Into<String>, text: impl Into<String>) -> Self {
        Self {
            frame: frame.into(),
            text: text.into(),
        }
    }

    /// Trims and normalizes `prompt` (preserving `[E] <ACTION>` text cleanly) and infers the matching
    /// `p1.tools` frame label in `UI_HUD.HUD` (AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// Returns `frame = "none"` with empty `text` when `prompt` is empty or whitespace-only.
    ///
    /// **Verification status:**
    /// - Confirmed live (`docs/verification/CONTROLS.md:156-158`): `"shop"`, `"talk"`, `"open"` (chest),
    ///   and `"use"`.
    /// - Confirmed visually against `01_real_fast_travel_station.png` + real `UI_HUD.HUD`: `"computer"`
    ///   (frame 11, glowing blue terminal/console icon) for Fast Travel (`[E] TRAVEL`).
    /// - **UNVERIFIED** live in-game (host keyword inference onto verified `UI_HUD.HUD` labels): `"pickup"`
    ///   (frame 55, grab hand) for `"PICK UP"` / `"TAKE"`, `"guns"` (frame 8, gun icon) for `"EQUIP"`,
    ///   `"open"` for doors / `"CLOSE"` / `"LOOT"`, and `"talk"` for `"TURN IN"` / `"ACCEPT MISSION"`.
    pub fn infer_from_prompt(prompt: &str) -> Self {
        let normalized = normalize_prompt_text(prompt);
        if normalized.is_empty() {
            return Self::new("none", "");
        }
        let upper_full = normalized.to_ascii_uppercase();
        let action = strip_leading_keycap(&normalized);
        let upper = action.to_ascii_uppercase();
        let frame = classify_use_prompt_frame(&upper_full, &upper);
        let display_text = format_bl2_use_prompt_text(&normalized);
        Self::new(frame, display_text)
    }
}

/// Formats an interaction prompt into Borderlands 2's concise uppercase `p1.tools` display text
/// (matching live `01_real_fast_travel_station.png` `[E] TRAVEL` and `CONTROLS.md:156-158`
/// `[E] SHOP` / `[E] TALK` / `[E] OPEN` / `[E] USE`; door/NPC condensation is **UNVERIFIED**
/// host formatting).
fn format_bl2_use_prompt_text(normalized: &str) -> String {
    let (prefix_opt, action) = split_leading_keycap(normalized);
    let upper_action = action.to_ascii_uppercase();
    let concise: String = if prefix_opt
        .is_some_and(|p| p.eq_ignore_ascii_case("[LOCKED]"))
    {
        upper_action
    } else if matches!(
        upper_action.as_str(),
        "OPEN DOOR"
            | "OPEN GATE"
            | "OPEN SHUTTER"
            | "OPEN HATCH"
            | "OPEN VAULT DOOR"
            | "OPEN GARAGE DOOR"
            | "OPEN CELL GATE"
    ) {
        "OPEN".to_string()
    } else if matches!(
        upper_action.as_str(),
        "CLOSE DOOR"
            | "CLOSE GATE"
            | "CLOSE SHUTTER"
            | "CLOSE HATCH"
            | "CLOSE VAULT DOOR"
            | "CLOSE GARAGE DOOR"
            | "CLOSE CELL GATE"
    ) {
        "CLOSE".to_string()
    } else if upper_action == "FAST TRAVEL" || upper_action == "FAST TRAVEL STATION" {
        "TRAVEL".to_string()
    } else if upper_action.starts_with("TALK TO ") || upper_action.starts_with("SPEAK TO ") {
        "TALK".to_string()
    } else {
        upper_action
    };
    match prefix_opt {
        Some(prefix) if !concise.is_empty() => format!("{} {}", prefix.to_ascii_uppercase(), concise),
        Some(prefix) => prefix.to_ascii_uppercase(),
        None => concise,
    }
}

fn split_leading_keycap(text: &str) -> (Option<&str>, &str) {
    if let Some(rest) = text.strip_prefix('[')
        && let Some(close) = rest.find(']')
    {
        let keycap = &text[..=close + 1];
        let after = rest[close + 1..].trim_start();
        return (Some(keycap), after);
    }
    (None, text)
}

fn normalize_prompt_text(prompt: &str) -> String {
    let mut out = String::with_capacity(prompt.len());
    for word in prompt.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

fn strip_leading_keycap(text: &str) -> &str {
    if let Some(rest) = text.strip_prefix('[')
        && let Some(close) = rest.find(']')
    {
        let after = rest[close + 1..].trim_start();
        if !after.is_empty() {
            return after;
        }
    }
    text
}

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let nlen = needle.len();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(needle) {
        let idx = start + rel;
        let end = idx + nlen;
        let left_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        let step = haystack[idx..].chars().next().map_or(1, char::len_utf8);
        start = idx + step;
    }
    false
}

fn contains_word_prefix(haystack: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(prefix) {
        let idx = start + rel;
        if idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() {
            return true;
        }
        let step = haystack[idx..].chars().next().map_or(1, char::len_utf8);
        start = idx + step;
    }
    false
}

fn classify_use_prompt_frame(upper_full: &str, upper_action: &str) -> &'static str {
    // 0. Locked / blocked doors or gates (`p1.tools` frame 14 `"cannotUse"`).
    if upper_full.starts_with("[LOCKED]") || contains_word(upper_action, "LOCKED") {
        return "cannotUse";
    }

    // 1. Talk / NPC / Turn-In BEFORE Shop so `"Talk to Marcus"` maps to `"talk"`, not `"shop"`.
    if contains_word(upper_action, "TALK")
        || contains_word(upper_action, "SPEAK")
        || contains_word(upper_action, "TURN IN")
        || contains_word(upper_action, "ACCEPT MISSION")
    {
        return "talk";
    }

    // 2. Weapon / Pickup BEFORE Shop so `"Pick up Pistol Ammo"` maps to `"pickup"`, not `"shop"`.
    if contains_word(upper_action, "EQUIP") {
        return "guns";
    }
    if contains_word(upper_action, "PICK UP")
        || contains_word(upper_action, "PICKUP")
        || contains_word(upper_action, "TAKE")
    {
        return "pickup";
    }

    // 3. Doors / gates / shutters / hatches / switches / breakers use the pointing-hand `"use"`
    //    icon (frame 2), NOT the loot-chest `"open"` icon (frame 5).
    if contains_word(upper_action, "DOOR")
        || contains_word(upper_action, "GATE")
        || contains_word(upper_action, "SHUTTER")
        || contains_word(upper_action, "HATCH")
        || contains_word(upper_action, "SWITCH")
        || contains_word(upper_action, "BREAKER")
        || contains_word(upper_action, "BUTTON")
        || contains_word(upper_action, "LEVER")
        || contains_word(upper_action, "VALVE")
    {
        return "use";
    }

    // 4. Smashable piles (Bullymong piles / smash prompts -> native `p1.tools` frame 3 `"smash"`).
    if contains_word(upper_action, "SMASH") {
        return "smash";
    }

    // 5. Loot chests / lockers / cabinets / crates (`p1.tools` frame 5 `"open"` chest icon).
    if contains_word(upper_action, "LOOT")
        || contains_word(upper_action, "CHEST")
        || contains_word(upper_action, "LOCKER")
        || contains_word(upper_action, "CABINET")
        || contains_word(upper_action, "CRATE")
        || contains_word(upper_action, "SAFE")
        || contains_word(upper_action, "BOX")
        || contains_word(upper_action, "OPEN")
    {
        return "open";
    }

    // 5. Shop / Vendor (`CONTROLS.md:156`).
    if contains_word(upper_action, "SHOP")
        || contains_word(upper_action, "BUY")
        || contains_word_prefix(upper_action, "VEND")
        || contains_word(upper_action, "MARCUS")
        || contains_word(upper_action, "AMMO")
        || contains_word(upper_action, "ZED")
        || contains_word(upper_action, "EARL")
        || contains_word(upper_action, "BLACK MARKET")
    {
        return "shop";
    }

    // 6. Fast Travel / Catch-A-Ride / Terminal (`01_real_fast_travel_station.png` shows frame 11 `"computer"`).
    if upper_action.contains("TRAVEL")
        || upper_action.contains("CATCH-A-RIDE")
        || contains_word(upper_action, "COMPUTER")
        || contains_word(upper_action, "TERMINAL")
    {
        return "computer";
    }

    // 7. Vehicles (`p1.tools` frame 6 `"drive"`).
    if contains_word(upper_action, "DRIVE") || contains_word(upper_action, "VEHICLE") {
        return "drive";
    }

    // 8. Default generic interaction (`CONTROLS.md:157`, frame 2 `"use"`).
    "use"
}

/// Comparison arrow rendered on each `p1.outerequip.equipcard.statN.arrow` row in `UI_HUD.HUD`
/// (AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Verified frame labels on imported `item card - arrows` (`SharedWillowComponents.swf`, `cid=244`, 4 frames):
/// `1: "up"` (`Better`), `2: "down"` (`Worse`), `3: "same"` (`Equal`), `4: "blank"` (`None`).
/// Live in-game parity remains **UNVERIFIED**.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum HudLootCompareArrow {
    Better,
    Worse,
    Equal,
    #[default]
    None,
}

impl HudLootCompareArrow {
    /// Verified `item card - arrows` frame label (`"up"`, `"down"`, `"same"`, `"blank"`).
    pub const fn frame_label(self) -> &'static str {
        match self {
            Self::Better => "up",
            Self::Worse => "down",
            Self::Equal => "same",
            Self::None => "blank",
        }
    }

    /// Verified 1-based frame index on `item card - arrows` (`1..=4`).
    pub const fn frame_index(self) -> u32 {
        match self {
            Self::Better => 1,
            Self::Worse => 2,
            Self::Equal => 3,
            Self::None => 4,
        }
    }
}

/// One stat comparison row displayed on `p1.outerequip.equipcard.stat1..=stat7`
/// (`TopStat.SetTopStat(label, mainValue, arrowFrame, auxValue, iconName)` in `UI_HUD.HUD`;
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudGroundLootStatRow {
    /// Stat label (e.g. `"Damage"`, `"Accuracy"`, `"Fire Rate"`, `"Reload Speed"`, `"Magazine Size"`).
    pub label: String,
    /// Formatted stat value text (e.g. `"42"`, `"91.2"`, `"4.8"`, `"21x7"`).
    pub value: String,
    /// Comparison arrow against the player's currently equipped item.
    pub compare: HudLootCompareArrow,
    /// Optional explicit `item card - inline icons` frame label (`None` infers from `label`).
    pub icon: Option<String>,
}

impl HudGroundLootStatRow {
    /// Constructs a new [`HudGroundLootStatRow`] with icon inference from `label`.
    pub fn new(
        label: impl Into<String>,
        value: impl Into<String>,
        compare: HudLootCompareArrow,
    ) -> Self {
        Self {
            label: label.into(),
            value: value.into(),
            compare,
            icon: None,
        }
    }

    /// Attaches an explicit `item card - inline icons` frame label.
    pub fn with_icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// Returns a trimmed, sanitized copy of this stat row.
    pub fn sanitized(&self) -> Self {
        let icon = self
            .icon
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        Self {
            label: self.label.trim().to_string(),
            value: self.value.trim().to_string(),
            compare: self.compare,
            icon,
        }
    }

    /// Resolves a verified `item card - inline icons` frame label (`SharedWillowComponents.swf`, `cid=240`, 25 frames).
    pub fn resolved_icon_label(&self) -> &'static str {
        if let Some(explicit) = self.icon.as_deref().and_then(canonical_inline_icon_label) {
            return explicit;
        }
        infer_inline_icon_from_label(&self.label)
    }
}

/// Ground-loot comparison card view pushed onto `UI_HUD.HUD`'s native `p1.outerequip.equipcard` via
/// [`Bl2HudDriver::sync_ground_loot_card`] (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
///
/// Verified `UI_HUD.HUD` clip paths:
/// - `p1.outerequip` (`cid=679`, 12 frames: `"off"` / `"in"` / `"out"`).
/// - `p1.outerequip.equipcard` (`cid=678`: `.bkgd`, `.manufacturer`, `.stat1..=.stat7`).
/// - `p1.outerequip.equipcard.manufacturer` (`Manufacturer.SetManufacturer(label, tint_rgb)`).
/// - `p1.outerequip.equipcard.stat1..=.stat7` (`TopStat.SetTopStat(label, mainValue, arrow, aux, icon)`).
///
/// Note: the compact `p1.outerequip.equipcard` clip exposes `.bkgd`, `.manufacturer`, and `.stat1..=.stat7`;
/// `title`, `rarity_name`, `item_kind_label`, `level_req`, `value_credits`, and `element_label` are sanitized and
/// retained as host metadata for callers / full card renderers (**UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq)]
pub struct HudGroundLootCardView {
    /// Item display title (e.g. `"Iron Repeater"`).
    pub title: String,
    /// Rarity tier name (e.g. `"Common"`, `"Uncommon"`, `"Rare"`, `"Epic"`, `"Legendary"`).
    pub rarity_name: String,
    /// Rarity accent RGB in `0.0..=1.0` (NaN/out-of-range values clamp cleanly).
    pub rarity_color_rgb: [f32; 3],
    /// Manufacturer display name (mapped to verified `SharedWillowComponents.swf` `'manufacturer logos'` labels).
    pub manufacturer: String,
    /// Item category label (e.g. `"Pistol"`, `"Shotgun"`, `"Shield"`, `"Grenade Mod"`).
    pub item_kind_label: String,
    /// Required player level (`0` or `1` omits requirement; clamped to `0..=99`).
    pub level_req: u32,
    /// Sale value in credits (clamped to `0..=99_999_999`).
    pub value_credits: u32,
    /// Up to [`MAX_GROUND_LOOT_STAT_ROWS`] (7) stat rows with comparison arrows.
    pub stat_rows: Vec<HudGroundLootStatRow>,
    /// Optional elemental affinity label (e.g. `"Fire"`, `"Shock"`, `"Corrosive"`, `"Explosive"`, `"Slag"`).
    pub element_label: Option<String>,
    /// Optional interact prompt (e.g. `"[E] Pick Up"` or `"[E] Equip"`), forwarded to `p1.tools` when
    /// `Bl2HudState::use_prompt` is unset.
    pub action_prompt: Option<String>,
}

impl Default for HudGroundLootCardView {
    fn default() -> Self {
        Self {
            title: String::new(),
            rarity_name: "Common".to_string(),
            rarity_color_rgb: [1.0, 1.0, 1.0],
            manufacturer: String::new(),
            item_kind_label: String::new(),
            level_req: 1,
            value_credits: 0,
            stat_rows: Vec::new(),
            element_label: None,
            action_prompt: None,
        }
    }
}

impl HudGroundLootCardView {
    /// Returns a sanitized and clamped copy safe to push into Flash/Ruffle AVM1.
    pub fn sanitized(&self) -> Self {
        let rgb = [
            sanitize_unit_frac(self.rarity_color_rgb[0]),
            sanitize_unit_frac(self.rarity_color_rgb[1]),
            sanitize_unit_frac(self.rarity_color_rgb[2]),
        ];
        let stat_rows = self
            .stat_rows
            .iter()
            .take(MAX_GROUND_LOOT_STAT_ROWS)
            .map(HudGroundLootStatRow::sanitized)
            .collect();
        let element_label = self
            .element_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
            .map(str::to_string);
        let action_prompt = self
            .action_prompt
            .as_deref()
            .map(normalize_prompt_text)
            .filter(|s| !s.is_empty());
        Self {
            title: self.title.trim().to_string(),
            rarity_name: self.rarity_name.trim().to_string(),
            rarity_color_rgb: rgb,
            manufacturer: self.manufacturer.trim().to_string(),
            item_kind_label: self.item_kind_label.trim().to_string(),
            level_req: self.level_req.min(99),
            value_credits: self.value_credits.min(MAX_DISPLAY_CREDITS as u32),
            stat_rows,
            element_label,
            action_prompt,
        }
    }

    /// Converts clamped `rarity_color_rgb` (`0.0..=1.0`) to a packed `0xRRGGBB` u32 for Scaleform tinting.
    pub fn rarity_hex_u32(&self) -> u32 {
        let r = (sanitize_unit_frac(self.rarity_color_rgb[0]) * 255.0).round() as u32;
        let g = (sanitize_unit_frac(self.rarity_color_rgb[1]) * 255.0).round() as u32;
        let b = (sanitize_unit_frac(self.rarity_color_rgb[2]) * 255.0).round() as u32;
        (r.min(255) << 16) | (g.min(255) << 8) | b.min(255)
    }

    /// Normalizes `self.manufacturer` onto the 15 verified `SharedWillowComponents.swf`
    /// `'manufacturer logos'` frame labels (`cid=171`/`211`).
    pub fn manufacturer_frame_label(&self) -> &'static str {
        canonical_manufacturer_label(&self.manufacturer)
    }

    /// Maps `self.element_label` to a verified `item card - inline icons` frame label when elemental.
    pub fn element_icon_label(&self) -> Option<&'static str> {
        let elem = self.element_label.as_deref()?.trim().to_ascii_lowercase();
        if elem.contains("fire") || elem.contains("incendiary") || elem.contains("burn") {
            Some("elementFire")
        } else if elem.contains("shock") || elem.contains("electr") {
            Some("elementShock")
        } else if elem.contains("corros") || elem.contains("acid") {
            Some("elementCorrosive")
        } else if elem.contains("explos") {
            Some("elementExplosive")
        } else if elem.contains("slag") {
            Some("misc1")
        } else {
            None
        }
    }
}

/// Maps a manufacturer string onto one of the 15 verified frame labels in `SharedWillowComponents.swf`
/// `'manufacturer logos'` (`cid=171` & `cid=211`): `jakobs`, `anshin`, `atlas`, `dahl`, `eridan`,
/// `gearbox`, `hyperion`, `maliwan`, `pangolin`, `tediore`, `torgue`, `vladof`, `bandit`, `s_and_s`, `none`.
pub fn canonical_manufacturer_label(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return "none";
    }
    match lower.as_str() {
        "jakobs" | "jacobs" => "jakobs",
        "anshin" => "anshin",
        "atlas" => "atlas",
        "dahl" => "dahl",
        "eridan" | "eridian" => "eridan",
        "gearbox" => "gearbox",
        "hyperion" => "hyperion",
        "maliwan" => "maliwan",
        "pangolin" => "pangolin",
        "tediore" | "tedior" => "tediore",
        "torgue" => "torgue",
        "vladof" => "vladof",
        "bandit" | "bandit made" => "bandit",
        "s_and_s" | "s&s" | "s and s" | "s&s munitions" => "s_and_s",
        _ => {
            if lower.contains("jakob") {
                "jakobs"
            } else if lower.contains("anshin") {
                "anshin"
            } else if lower.contains("atlas") {
                "atlas"
            } else if lower.contains("dahl") {
                "dahl"
            } else if lower.contains("erid") {
                "eridan"
            } else if lower.contains("gearbox") {
                "gearbox"
            } else if lower.contains("hyperion") {
                "hyperion"
            } else if lower.contains("maliwan") {
                "maliwan"
            } else if lower.contains("pangolin") {
                "pangolin"
            } else if lower.contains("tedior") {
                "tediore"
            } else if lower.contains("torgue") {
                "torgue"
            } else if lower.contains("vladof") {
                "vladof"
            } else if lower.contains("bandit") {
                "bandit"
            } else if lower.contains("s&s") || lower.contains("s_and_s") {
                "s_and_s"
            } else {
                "none"
            }
        }
    }
}

fn canonical_inline_icon_label(raw: &str) -> Option<&'static str> {
    const VERIFIED_ICONS: [&str; 25] = [
        "none",
        "grenadeDamage",
        "weaponDamage",
        "grenadeBlastRadius",
        "grenadeFuseTime",
        "shieldRechargeDelay",
        "weaponAccuracy",
        "weaponFireRate",
        "weaponClipSize",
        "shieldCapacity",
        "weaponsReloadSpeed",
        "shieldRechargeRate",
        "misc1",
        "misc2",
        "elementFire",
        "elementCorrosive",
        "elementExplosive",
        "elementShock",
        "elementAmp",
        "cross",
        "bullet",
        "shieldbooster",
        "elementalresistance",
        "absorbchance",
        "impactshield",
    ];
    let trimmed = raw.trim();
    VERIFIED_ICONS
        .into_iter()
        .find(|&icon| icon.eq_ignore_ascii_case(trimmed))
}

fn infer_inline_icon_from_label(label: &str) -> &'static str {
    let lower = label.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return "none";
    }
    if lower.contains("blast") || lower.contains("radius") {
        "grenadeBlastRadius"
    } else if lower.contains("fuse") {
        "grenadeFuseTime"
    } else if lower.contains("grenade") && lower.contains("damage") {
        "grenadeDamage"
    } else if lower.contains("burn") || lower.contains("ignite") || lower.contains("fire damage") {
        "elementFire"
    } else if lower.contains("shock") || lower.contains("electrocute") {
        "elementShock"
    } else if lower.contains("corrod") || lower.contains("corrosive") {
        "elementCorrosive"
    } else if lower.contains("explos") {
        "elementExplosive"
    } else if lower.contains("amp") {
        "elementAmp"
    } else if lower.contains("damage") {
        "weaponDamage"
    } else if lower.contains("accuracy") {
        "weaponAccuracy"
    } else if lower.contains("fire rate") || lower.contains("firerate") {
        "weaponFireRate"
    } else if lower.contains("reload") {
        "weaponsReloadSpeed"
    } else if lower.contains("magazine") || lower.contains("clip") {
        "weaponClipSize"
    } else if lower.contains("capacity") {
        "shieldCapacity"
    } else if lower.contains("recharge delay") || lower.contains("delay") {
        "shieldRechargeDelay"
    } else if lower.contains("recharge") {
        "shieldRechargeRate"
    } else if lower.contains("absorb") {
        "absorbchance"
    } else if lower.contains("resist") {
        "elementalresistance"
    } else if lower.contains("boost") {
        "shieldbooster"
    } else if lower.contains("health") || lower.contains("heal") {
        "cross"
    } else if lower.contains("ammo") {
        "bullet"
    } else {
        "none"
    }
}

fn escape_card_html(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Rarity header color and display metadata for BL2's 7 item rarity tiers (`0=White`..`6=Pearlescent`)
/// used by [`GroundLootCardSnapshot`] and minimap loot rarity dots
/// (Lane WD-1, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live hex calibration).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GroundLootRarityStyle {
    /// Clamped rarity tier index (`0..=6`).
    pub tier: u8,
    /// Human-readable rarity tier name.
    pub name: &'static str,
    /// Packed `0xRRGGBB` color for Scaleform vector fills & strokes.
    pub rgb_u32: u32,
    /// `#RRGGBB` hex string for Scaleform `TextField.htmlText`.
    pub hex: &'static str,
}

/// Maps a BL2 item rarity tier (`0=White`, `1=Green`, `2=Blue`, `3=Purple`, `4=Orange/Legendary`,
/// `5=E-Tech/Magenta`, `6=Pearlescent/Cyan`; values `> 6` clamp to `6`) to its clean-room
/// [`GroundLootRarityStyle`] (**UNVERIFIED** live hex calibration).
pub const fn ground_loot_rarity_style(rarity_tier: u8) -> GroundLootRarityStyle {
    match rarity_tier {
        0 => GroundLootRarityStyle {
            tier: 0,
            name: "Common",
            rgb_u32: 0xE8EEF2,
            hex: "#E8EEF2",
        },
        1 => GroundLootRarityStyle {
            tier: 1,
            name: "Uncommon",
            rgb_u32: 0x3CE04A,
            hex: "#3CE04A",
        },
        2 => GroundLootRarityStyle {
            tier: 2,
            name: "Rare",
            rgb_u32: 0x3C9BFF,
            hex: "#3C9BFF",
        },
        3 => GroundLootRarityStyle {
            tier: 3,
            name: "Epic",
            rgb_u32: 0xB45CFF,
            hex: "#B45CFF",
        },
        4 => GroundLootRarityStyle {
            tier: 4,
            name: "Legendary",
            rgb_u32: 0xFF9C20,
            hex: "#FF9C20",
        },
        5 => GroundLootRarityStyle {
            tier: 5,
            name: "E-Tech",
            rgb_u32: 0xFF42C4,
            hex: "#FF42C4",
        },
        _ => GroundLootRarityStyle {
            tier: 6,
            name: "Pearlescent",
            rgb_u32: 0x42F0FF,
            hex: "#42F0FF",
        },
    }
}

/// Normalizes an arbitrary signed comparison delta into `-1` (worse / red down arrow),
/// `0` (neutral), or `+1` (better / green up arrow) (**UNVERIFIED**).
pub const fn normalize_compare_delta(delta: i8) -> i8 {
    match delta.signum() {
        s if s > 0 => 1_i8,
        s if s < 0 => -1_i8,
        _ => 0_i8,
    }
}

/// Maps a signed comparison delta (`> 0` better, `< 0` worse, `0` neutral) onto [`HudLootCompareArrow`].
pub const fn compare_delta_to_arrow(delta: i8) -> HudLootCompareArrow {
    if delta > 0 {
        HudLootCompareArrow::Better
    } else if delta < 0 {
        HudLootCompareArrow::Worse
    } else {
        HudLootCompareArrow::Equal
    }
}

/// One structured stat comparison row on [`GroundLootCardSnapshot`] (up to
/// [`GROUND_LOOT_CARD_MAX_STAT_ROWS`] = 5 rows; Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundLootStatRow {
    /// Stat label (e.g. `"Damage"`, `"Accuracy"`, `"Fire Rate"`, `"Reload Speed"`, `"Magazine Size"`).
    pub label: String,
    /// Formatted stat value text (e.g. `"42"`, `"91.2"`, `"12x6"`).
    pub value_text: String,
    /// Comparison delta against the equipped item (`+1` = green up arrow, `-1` = red down arrow, `0` = neutral).
    pub compare_delta: i8,
}

impl GroundLootStatRow {
    /// Constructs a new [`GroundLootStatRow`] with normalized `compare_delta` (`-1`, `0`, or `+1`).
    pub fn new(label: impl Into<String>, value_text: impl Into<String>, compare_delta: i8) -> Self {
        Self {
            label: label.into(),
            value_text: value_text.into(),
            compare_delta: normalize_compare_delta(compare_delta),
        }
    }

    /// Returns a trimmed copy with `compare_delta` normalized to `-1 | 0 | 1`.
    pub fn sanitized(&self) -> Self {
        Self {
            label: self.label.trim().to_string(),
            value_text: self.value_text.trim().to_string(),
            compare_delta: normalize_compare_delta(self.compare_delta),
        }
    }

    /// Maps `compare_delta` onto [`HudLootCompareArrow`].
    pub const fn compare_arrow(&self) -> HudLootCompareArrow {
        compare_delta_to_arrow(self.compare_delta)
    }
}

/// Complete in-world `Weapon_Card` ground loot inspection popup snapshot driven onto persistent
/// `_root.__ow_weapon_card` via [`Bl2HudDriver::set_ground_loot_card`]
/// (Lane WD-1, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live layout & bindings).
#[derive(Debug, Clone, PartialEq)]
pub struct GroundLootCardSnapshot {
    /// Display title of the targeted ground item.
    pub title: String,
    /// Manufacturer label (e.g. `"Jakobs"`, `"Maliwan"`, `"Hyperion"`).
    pub manufacturer: String,
    /// Item archetype / category (e.g. `"Pistol"`, `"Shotgun"`, `"Shield"`, `"Grenade Mod"`).
    pub item_type: String,
    /// BL2 rarity tier (`0=White`, `1=Green`, `2=Blue`, `3=Purple`, `4=Orange/Legendary`,
    /// `5=E-Tech/Magenta`, `6=Pearlescent/Cyan`).
    pub rarity_tier: u8,
    /// Minimum character level required (`0` omits the level badge; clamped to `0..=99`).
    pub required_level: u8,
    /// Sale value in credits (clamped to `0..=99_999_999`).
    pub cash_value: u32,
    /// Up to [`GROUND_LOOT_CARD_MAX_STAT_ROWS`] (5) structured stat rows with compare arrows.
    pub stat_rows: Vec<GroundLootStatRow>,
    /// Optional elemental affinity label (e.g. `"Incendiary"`, `"Shock"`, `"Corrosive"`, `"Slag"`).
    pub element_label: Option<String>,
    /// Optional packed `0xRRGGBB` elemental tint (`None` infers a clean-room color from `element_label`).
    pub element_rgb: Option<u32>,
    /// Optional crimson red-text flavor line rendered in BL2 red (`#FF3B3B`).
    pub red_flavor_text: Option<String>,
    /// Primary interactive prompt (e.g. `"[E] Pick Up"`).
    pub primary_prompt: String,
    /// Optional hold-to-equip interactive prompt (e.g. `"Hold [E] Equip"`).
    pub hold_prompt: Option<String>,
    /// Hold-to-equip progress fraction in `0.0..=1.0` (clamped, NaN/Inf-safe -> `0.0`).
    pub hold_progress_0_to_1: f32,
}

impl Default for GroundLootCardSnapshot {
    fn default() -> Self {
        Self {
            title: String::new(),
            manufacturer: String::new(),
            item_type: String::new(),
            rarity_tier: 0,
            required_level: 1,
            cash_value: 0,
            stat_rows: Vec::new(),
            element_label: None,
            element_rgb: None,
            red_flavor_text: None,
            primary_prompt: "[E] Pick Up".to_string(),
            hold_prompt: None,
            hold_progress_0_to_1: 0.0,
        }
    }
}

/// Compact shield/grenade archetype badge projected onto HUD ground-loot & compare cards,
/// delegating classification to [`crate::vendor_movie::GearArchetypeBadge`] (`UNVERIFIED`
/// host taxonomy and display palette; zero Gearbox prose).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HudGearArchetypeTag {
    pub tag: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
    pub color_hex: u32,
    pub is_shield: bool,
}

/// Truncates `text` cleanly on Unicode scalar boundaries to at most `max_chars` characters
/// (never panics on multi-byte UTF-8 input; `UNVERIFIED`).
pub fn truncate_utf8_chars(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count <= max_chars {
        return trimmed.to_string();
    }
    if max_chars <= 3 {
        return trimmed.chars().take(max_chars).collect();
    }
    let mut out: String = trimmed.chars().take(max_chars - 3).collect();
    out.push_str("...");
    out
}

/// Infers a shield behavior or grenade delivery archetype tag from HUD loot card metadata
/// (`UNVERIFIED`).
pub fn infer_hud_gear_archetype_tag(
    item_kind: &str,
    title: &str,
    stat_labels: &[&str],
) -> Option<HudGearArchetypeTag> {
    use crate::vendor_movie::{GearGrenadeDelivery, GearShieldArchetype};
    let kind_lower = item_kind.to_ascii_lowercase();
    let title_lower = title.to_ascii_lowercase();
    let is_shield = kind_lower.contains("shield") || title_lower.contains("shield");
    let is_grenade = kind_lower.contains("grenade") || title_lower.contains("grenade");

    if is_shield {
        let hit = GearShieldArchetype::from_keywords(title)
            .or_else(|| GearShieldArchetype::from_keywords(item_kind))
            .or_else(|| {
                stat_labels
                    .iter()
                    .find_map(|s| GearShieldArchetype::from_keywords(s))
            });
        if let Some(s) = hit {
            return Some(HudGearArchetypeTag {
                tag: s.short_tag(),
                label: s.label(),
                hint: s.summary_hint(),
                color_hex: s.color_hex(),
                is_shield: true,
            });
        }
    }

    if is_grenade {
        let hit = GearGrenadeDelivery::from_keywords(title)
            .or_else(|| GearGrenadeDelivery::from_keywords(item_kind))
            .or_else(|| {
                stat_labels
                    .iter()
                    .find_map(|s| GearGrenadeDelivery::from_keywords(s))
            });
        if let Some(g) = hit {
            return Some(HudGearArchetypeTag {
                tag: g.short_tag(),
                label: g.label(),
                hint: g.summary_hint(),
                color_hex: g.color_hex(),
                is_shield: false,
            });
        }
    }

    None
}

/// Infers an optional archetype tag from a [`HudGroundLootCardView`] (`UNVERIFIED`).
pub fn hud_ground_loot_archetype_tag(card: &HudGroundLootCardView) -> Option<HudGearArchetypeTag> {
    let labels: Vec<&str> = card.stat_rows.iter().map(|r| r.label.as_str()).collect();
    infer_hud_gear_archetype_tag(&card.item_kind_label, &card.title, &labels)
}

/// Infers an optional archetype tag from a [`GroundLootCardSnapshot`] (`UNVERIFIED`).
pub fn ground_loot_snapshot_archetype_tag(
    snapshot: &GroundLootCardSnapshot,
) -> Option<HudGearArchetypeTag> {
    let labels: Vec<&str> = snapshot
        .stat_rows
        .iter()
        .map(|r| r.label.as_str())
        .collect();
    infer_hud_gear_archetype_tag(&snapshot.item_type, &snapshot.title, &labels)
}

/// Formats a [`HudGearArchetypeTag`] as Flash `TextField.htmlText`-safe markup using
/// [`encode_html_text`] (strictly ASCII-safe for non-ASCII/HTML characters; `UNVERIFIED`).
pub fn format_hud_gear_archetype_badge_html(tag: &HudGearArchetypeTag) -> String {
    let rgb = tag.color_hex & 0x00FF_FFFF;
    let safe_tag = encode_html_text(tag.tag);
    let safe_hint = encode_html_text(&truncate_utf8_chars(tag.hint, 64));
    format!(
        "<font face=\"$WillowBody\" size=\"12\" color=\"#{rgb:06X}\">{safe_tag}</font> <font face=\"$WillowBody\" size=\"11\" color=\"#DFFBFF\">{safe_hint}</font>"
    )
}

fn infer_element_rgb_u32(label: &str) -> u32 {
    const FIRE_RGB: u32 = 0xFF7624;
    const SHOCK_RGB: u32 = 0x58CEFF;
    const CORROSIVE_RGB: u32 = 0x6CEE42;
    const EXPLOSIVE_RGB: u32 = 0xFFD038;
    const SLAG_RGB: u32 = 0xBC56FF;
    const DEFAULT_ELEM_RGB: u32 = 0xD8E8F8;

    let lower = label.trim().to_ascii_lowercase();
    if lower.contains("fire") || lower.contains("incendiary") || lower.contains("burn") {
        FIRE_RGB
    } else if lower.contains("shock") || lower.contains("electr") {
        SHOCK_RGB
    } else if lower.contains("corros") || lower.contains("acid") {
        CORROSIVE_RGB
    } else if lower.contains("explos") {
        EXPLOSIVE_RGB
    } else if lower.contains("slag") {
        SLAG_RGB
    } else {
        DEFAULT_ELEM_RGB
    }
}

impl GroundLootCardSnapshot {
    /// Returns a sanitized, clamped copy safe for Scaleform/Ruffle rendering.
    pub fn sanitized(&self) -> Self {
        let stat_rows = self
            .stat_rows
            .iter()
            .take(GROUND_LOOT_CARD_MAX_STAT_ROWS)
            .map(GroundLootStatRow::sanitized)
            .collect();
        let element_label = self
            .element_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))
            .map(str::to_string);
        let element_rgb = self.element_rgb.map(|c| c & 0x00FF_FFFF);
        let red_flavor_text = self
            .red_flavor_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let hold_prompt = self
            .hold_prompt
            .as_deref()
            .map(normalize_prompt_text)
            .filter(|s| !s.is_empty());
        Self {
            title: self.title.trim().to_string(),
            manufacturer: self.manufacturer.trim().to_string(),
            item_type: self.item_type.trim().to_string(),
            rarity_tier: self.rarity_tier.min(GROUND_LOOT_MAX_RARITY_TIER),
            required_level: self.required_level.min(99),
            cash_value: self.cash_value.min(MAX_DISPLAY_CREDITS as u32),
            stat_rows,
            element_label,
            element_rgb,
            red_flavor_text,
            primary_prompt: normalize_prompt_text(&self.primary_prompt),
            hold_prompt,
            hold_progress_0_to_1: sanitize_unit_frac(self.hold_progress_0_to_1),
        }
    }

    /// Resolves BL2's 7-tier rarity palette for `self.rarity_tier`.
    pub const fn rarity_style(&self) -> GroundLootRarityStyle {
        ground_loot_rarity_style(self.rarity_tier)
    }

    /// Resolves the packed `0xRRGGBB` color for `self.element_label` (explicit `element_rgb`
    /// masked to 24-bit RGB, or inferred from `element_label`).
    pub fn resolved_element_rgb(&self) -> Option<u32> {
        let label = self
            .element_label
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("none"))?;
        Some(
            self.element_rgb
                .map(|rgb| rgb & 0x00FF_FFFF)
                .unwrap_or_else(|| infer_element_rgb_u32(label)),
        )
    }

    /// Returns `hold_progress_0_to_1` clamped to `0.0..=1.0` (NaN/Inf-safe -> `0.0`).
    pub fn sanitized_hold_progress(&self) -> f32 {
        sanitize_unit_frac(self.hold_progress_0_to_1)
    }
}

/// Health-bar fill palette for BL2's native `p1.ring.health.bar` clip (Sprite 707, 3 frames in `UI_HUD/HUD.swf`:
/// frame 1 `"enemy"` red flesh, frame 2 `"friendly"` green, frame 3 `"armor"` yellow; lane UI-PARITY-A,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyBarHealthKind {
    #[default]
    Flesh,
    Armor,
    Friendly,
}

impl EnemyBarHealthKind {
    /// Verified frame label on `p1.ring.health.bar` (Sprite 707 in `UI_HUD/HUD.swf`).
    pub const fn bar_frame_label(self) -> &'static str {
        match self {
            Self::Flesh => "enemy",
            Self::Armor => "armor",
            Self::Friendly => "friendly",
        }
    }
}

/// Threat / level-delta tier for BL2's native `p1.ring.dangerous` clip (Sprite 732, 4 frames in `UI_HUD/HUD.swf`:
/// frame 1 normal, frame 2 `"dangerous"`, frame 3 `"deadly"` with animated `skull`, frame 4 `"friendly"`;
/// lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum EnemyBarThreatKind {
    #[default]
    Normal,
    Dangerous,
    Deadly,
    Friendly,
}

impl EnemyBarThreatKind {
    /// Classifies threat tier from `(enemy_level - player_level)` (`>= +5` -> `Deadly` skull,
    /// `+3..=+4` -> `Dangerous`, else `Normal`; **UNVERIFIED** host threshold stand-in).
    pub fn from_level_delta(enemy_level: u32, player_level: u32) -> Self {
        let delta = i64::from(enemy_level) - i64::from(player_level);
        if delta >= 5 {
            Self::Deadly
        } else if delta >= 3 {
            Self::Dangerous
        } else {
            Self::Normal
        }
    }

    /// Verified `p1.ring.dangerous` text color hex from Sprite 732 DoAction bytecode in `UI_HUD/HUD.swf`
    /// (`#DFFBFF` for normal/dangerous/deadly, `#B4F7A6` for friendly).
    pub const fn text_color_hex(self) -> &'static str {
        match self {
            Self::Friendly => "#B4F7A6",
            Self::Normal | Self::Dangerous | Self::Deadly => "#DFFBFF",
        }
    }

    /// Verified frame label on `p1.ring.dangerous` (`None` means frame 1 normal, which has no label in `HUD.swf`).
    pub const fn frame_label(self) -> Option<&'static str> {
        match self {
            Self::Normal => None,
            Self::Dangerous => Some("dangerous"),
            Self::Deadly => Some("deadly"),
            Self::Friendly => Some("friendly"),
        }
    }
}

/// Native top-center enemy target health bar payload pushed into `UI_HUD.HUD`'s `p1.ring` (Sprite 735;
/// lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); host visibility/linger gating **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq)]
pub struct TargetEnemyHudState {
    pub display_name: String,
    pub level: u32,
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
    pub health_kind: EnemyBarHealthKind,
    pub threat: EnemyBarThreatKind,
}

/// Native dedicated boss health bar payload pushed into `UI_HUD.HUD`'s `p1.bossModule` (Sprite 355/938;
/// lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); host engagement gating **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq)]
pub struct BossEnemyHudState {
    pub display_name: String,
    pub level: u32,
    pub health_frac: f32,
    pub shield_frac: f32,
    pub has_shield: bool,
}

/// Persistent `_root` MovieClip name for active elemental status proc icons beside `p1.ring`
/// (Wave 37; visual layout and colors **UNVERIFIED** against running `Borderlands2.exe`).
pub const HUD_RING_PROC_ICONS_CLIP: &str = "__ow_ring_procs";
/// Depth on `_root` for [`HUD_RING_PROC_ICONS_CLIP`] (above `__ow_boss_bar` at `19_280`,
/// below `__ow_boss_card` at `19_500`; **UNVERIFIED**).
pub(super) const HUD_RING_PROC_ICONS_DEPTH: f64 = 19_285.0;
/// Persistent `_root` MovieClip name for active elemental status proc icons beside `p1.bossModule`
/// (Wave 37; visual layout and colors **UNVERIFIED** against running `Borderlands2.exe`).
pub const HUD_BOSS_PROC_ICONS_CLIP: &str = "__ow_boss_procs";
/// Depth on `_root` for [`HUD_BOSS_PROC_ICONS_CLIP`] (above `__ow_ring_procs` at `19_285`,
/// below `__ow_boss_card` at `19_500`; **UNVERIFIED**).
pub(super) const HUD_BOSS_PROC_ICONS_DEPTH: f64 = 19_290.0;
/// Maximum simultaneous elemental status proc icon slots per target/boss bar.
pub const MAX_ELEMENTAL_PROC_ICONS: usize = 5;
/// Top-left `1280x720` stage anchor `(x, y)` for the `p1.ring` elemental proc icon strip
/// (**UNVERIFIED** against running `Borderlands2.exe`).
pub const HUD_RING_PROC_ICON_ORIGIN: (f64, f64) = (776.0, 72.0);
/// Badge square side length (stage px) for `p1.ring` elemental proc icons (**UNVERIFIED**).
pub const HUD_RING_PROC_ICON_SIZE: f64 = 22.0;
/// Horizontal gap (stage px) between stacked `p1.ring` elemental proc icons (**UNVERIFIED**).
pub const HUD_RING_PROC_ICON_GAP: f64 = 4.0;
/// Top-left `1280x720` stage anchor `(x, y)` for the `p1.bossModule` elemental proc icon strip
/// (**UNVERIFIED** against running `Borderlands2.exe`).
pub const HUD_BOSS_PROC_ICON_ORIGIN: (f64, f64) = (920.0, 22.0);
/// Badge square side length (stage px) for `p1.bossModule` elemental proc icons (**UNVERIFIED**).
pub const HUD_BOSS_PROC_ICON_SIZE: f64 = 24.0;
/// Horizontal gap (stage px) between stacked `p1.bossModule` elemental proc icons (**UNVERIFIED**).
pub const HUD_BOSS_PROC_ICON_GAP: f64 = 4.0;

/// Canonical elemental status proc kind displayed as a color-coded status glyph beside BL2's
/// target-enemy health bar (`p1.ring`) and dedicated boss health bar (`p1.bossModule`).
///
/// Colors, glyph geometry, and screen anchors are clean-room stand-ins (**UNVERIFIED** against
/// running `Borderlands2.exe`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ElementalProcKind {
    Fire,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl ElementalProcKind {
    /// Canonical display stacking order for multi-proc badges beside HP bars (**UNVERIFIED**).
    pub const ALL: [Self; MAX_ELEMENTAL_PROC_ICONS] = [
        Self::Fire,
        Self::Shock,
        Self::Corrosive,
        Self::Slag,
        Self::Explosive,
    ];

    /// Single-bit mask value inside [`ElementalProcMask`].
    pub const fn bit(self) -> u8 {
        match self {
            Self::Fire => 1 << 0,
            Self::Shock => 1 << 1,
            Self::Corrosive => 1 << 2,
            Self::Slag => 1 << 3,
            Self::Explosive => 1 << 4,
        }
    }

    /// Lowercase machine token for serialized Scaleform state.
    pub const fn token(self) -> &'static str {
        match self {
            Self::Fire => "fire",
            Self::Shock => "shock",
            Self::Corrosive => "corrosive",
            Self::Slag => "slag",
            Self::Explosive => "explosive",
        }
    }

    /// Compact 3-letter uppercase glyph tag (**UNVERIFIED**).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Fire => "FIR",
            Self::Shock => "SHK",
            Self::Corrosive => "COR",
            Self::Slag => "SLG",
            Self::Explosive => "EXP",
        }
    }

    /// Full uppercase label for accessibility/inspection metadata (**UNVERIFIED**).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Fire => "FIRE",
            Self::Shock => "SHOCK",
            Self::Corrosive => "CORROSIVE",
            Self::Slag => "SLAG",
            Self::Explosive => "EXPLOSIVE",
        }
    }

    /// Clean-room packed `0xRRGGBB` accent color matching [`DamageNumberElement::color_hex`]
    /// (Fire = warm orange-red, Shock = electric cyan-blue, Corrosive = acid green,
    /// Slag = bright violet-purple, Explosive = amber gold; **UNVERIFIED** against running
    /// `Borderlands2.exe`).
    pub const fn color_rgb(self) -> u32 {
        match self {
            Self::Fire => 0xFF6A1A,
            Self::Shock => 0x38B6FF,
            Self::Corrosive => 0x5CFF47,
            Self::Slag => 0xC05CFF,
            Self::Explosive => 0xFFD84D,
        }
    }

    /// Clean-room `#RRGGBB` accent hex string (**UNVERIFIED** against running `Borderlands2.exe`).
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Fire => "#FF6A1A",
            Self::Shock => "#38B6FF",
            Self::Corrosive => "#5CFF47",
            Self::Slag => "#C05CFF",
            Self::Explosive => "#FFD84D",
        }
    }
}

/// Bitmask of active elemental status procs displayed beside BL2's target-enemy bar (`p1.ring`)
/// and dedicated boss bar (`p1.bossModule`).
///
/// `Default` is [`Self::EMPTY`] so existing callers remain unchanged. Visual colors, glyph shapes,
/// and placement are **UNVERIFIED** against running `Borderlands2.exe`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct ElementalProcMask(u8);

impl ElementalProcMask {
    const ALL_VALID_BITS: u8 = (1 << MAX_ELEMENTAL_PROC_ICONS) - 1;

    pub const EMPTY: Self = Self(0);
    pub const FIRE: Self = Self(ElementalProcKind::Fire.bit());
    pub const SHOCK: Self = Self(ElementalProcKind::Shock.bit());
    pub const CORROSIVE: Self = Self(ElementalProcKind::Corrosive.bit());
    pub const SLAG: Self = Self(ElementalProcKind::Slag.bit());
    pub const EXPLOSIVE: Self = Self(ElementalProcKind::Explosive.bit());

    /// Builds a mask from raw bits, truncating any unknown upper bits.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Self(bits & Self::ALL_VALID_BITS)
    }

    /// Returns the sanitized bit representation.
    pub const fn bits(self) -> u8 {
        self.0 & Self::ALL_VALID_BITS
    }

    /// Returns `true` when no elemental proc flags are active.
    pub const fn is_empty(self) -> bool {
        self.bits() == 0
    }

    /// Returns `true` when `kind` is active in this mask.
    pub const fn contains(self, kind: ElementalProcKind) -> bool {
        (self.0 & kind.bit()) != 0
    }

    /// Returns a copy of `self` with `kind` enabled.
    pub const fn with(self, kind: ElementalProcKind) -> Self {
        Self((self.0 & Self::ALL_VALID_BITS) | kind.bit())
    }

    /// Returns a copy of `self` with `kind` disabled.
    pub const fn without(self, kind: ElementalProcKind) -> Self {
        Self((self.0 & Self::ALL_VALID_BITS) & !kind.bit())
    }

    /// Returns the union of two proc masks.
    pub const fn union(self, other: Self) -> Self {
        Self((self.0 | other.0) & Self::ALL_VALID_BITS)
    }

    /// Sets or clears `kind` in place.
    pub fn set(&mut self, kind: ElementalProcKind, active: bool) {
        if active {
            self.insert(kind);
        } else {
            self.remove(kind);
        }
    }

    /// Enables `kind` in place.
    pub fn insert(&mut self, kind: ElementalProcKind) {
        self.0 = (self.0 & Self::ALL_VALID_BITS) | kind.bit();
    }

    /// Disables `kind` in place.
    pub fn remove(&mut self, kind: ElementalProcKind) {
        self.0 = (self.0 & Self::ALL_VALID_BITS) & !kind.bit();
    }

    /// Clears all active proc flags in place.
    pub fn clear(&mut self) {
        self.0 = 0;
    }

    /// Number of active elemental proc flags (`0..=MAX_ELEMENTAL_PROC_ICONS`).
    pub fn count(self) -> usize {
        self.bits().count_ones() as usize
    }

    /// Lists active proc kinds in canonical stacking order (`Fire`, `Shock`, `Corrosive`,
    /// `Slag`, `Explosive`).
    pub fn active_procs(self) -> Vec<ElementalProcKind> {
        ElementalProcKind::ALL
            .into_iter()
            .filter(|&k| self.contains(k))
            .collect()
    }

    /// Constructs a mask from the 4 elemental DoT/debuff booleans used on `BossHealthBarView`.
    pub const fn from_boss_flags(
        burning: bool,
        electrocuted: bool,
        corroding: bool,
        slagged: bool,
    ) -> Self {
        let mut bits = 0u8;
        if burning {
            bits |= ElementalProcKind::Fire.bit();
        }
        if electrocuted {
            bits |= ElementalProcKind::Shock.bit();
        }
        if corroding {
            bits |= ElementalProcKind::Corrosive.bit();
        }
        if slagged {
            bits |= ElementalProcKind::Slag.bit();
        }
        Self(bits)
    }

    /// Serializes active procs as comma-separated lowercase tokens (e.g. `"fire,slag"`).
    pub fn to_serialized_tokens(self) -> String {
        self.active_procs()
            .into_iter()
            .map(ElementalProcKind::token)
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl std::ops::BitOr for ElementalProcMask {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for ElementalProcMask {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 = (self.0 | rhs.0) & Self::ALL_VALID_BITS;
    }
}

/// Computed `1280x720` stage placement for a single stacked elemental proc badge
/// (**UNVERIFIED** against running `Borderlands2.exe`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ElementalProcBadgeLayout {
    pub slot_index: usize,
    pub kind: ElementalProcKind,
    pub x: f64,
    pub y: f64,
    pub size: f64,
}

/// Computes horizontal non-overlapping badge placements for `mask` starting at `origin`
/// (**UNVERIFIED** against running `Borderlands2.exe`).
pub fn compute_elemental_proc_badge_layouts(
    mask: ElementalProcMask,
    origin: (f64, f64),
    size: f64,
    gap: f64,
) -> Vec<ElementalProcBadgeLayout> {
    let safe_size = if size.is_finite() && size > 0.0 {
        size
    } else {
        HUD_RING_PROC_ICON_SIZE
    };
    let safe_gap = if gap.is_finite() && gap >= 0.0 {
        gap
    } else {
        HUD_RING_PROC_ICON_GAP
    };
    let step = safe_size + safe_gap;
    mask.active_procs()
        .into_iter()
        .take(MAX_ELEMENTAL_PROC_ICONS)
        .enumerate()
        .map(|(slot_index, kind)| ElementalProcBadgeLayout {
            slot_index,
            kind,
            x: origin.0 + (slot_index as f64) * step,
            y: origin.1,
            size: safe_size,
        })
        .collect()
}

/// Maps a `0.0..=1.0` fill fraction onto BL2's 100-frame enemy/boss health & shield bars
/// (`p1.ring.health` Sprite 713, `p1.ring.shield` Sprite 726, `p1.bossModule.bossBar` Sprite 352,
/// `p1.bossModule.bossShield` Sprite 348 — all verified `bar_frame_down` in `UI_HUD/HUD.swf`:
/// frame `1` = 100% full, frame `100` = 0% empty). While `fill > 0.0`, clamps to `1..=99` so frame
/// `100`'s empty/removal keyframe never hides a barely-alive enemy's health bar.
pub fn enemy_bar_frame_down(fill: f32) -> u32 {
    if !fill.is_finite() || fill <= 0.0 {
        100
    } else {
        bar_frame_down(fill).min(99)
    }
}

/// Formats an explicit `$WillowCompact` HTML string for `p1.ring.dangerous` / `p1.bossModule` text fields
/// so Ruffle renders embedded glyphs cleanly without hitting missing font subsets.
fn format_willow_compact_html(text: &str, size_px: u32, color_hex: &str, align: &str) -> String {
    format!(
        "<p align=\"{align}\"><font face=\"$WillowCompact\" size=\"{size_px}\" color=\"{color_hex}\">{}</font></p>",
        escape_card_html(text)
    )
}

/// Formats an explicit `$WillowBody` HTML string for native HUD notification text fields
/// (`p1.WorldDiscovery.youHaveDiscovered.discoveredText`, `p1.MissionNotifications.ModuleN.inner.text`).
fn format_willow_body_html(text: &str, size_px: u32, color_hex: &str, align: &str) -> String {
    format!(
        "<p align=\"{align}\"><font face=\"$WillowBody\" size=\"{size_px}\" color=\"{color_hex}\">{}</font></p>",
        escape_card_html(text)
    )
}

/// Formats an explicit right-aligned HTML string matching `UI_HUD/HUD.swf`'s authored `Sprite 158`
/// (`p1.MissionNotifications.ModuleN.inner.text`) per frame label so mission tracker rows and
/// mission fanfare rows stay visually consistent and safely HTML-escaped.
fn format_mission_module_html(inner_label: &str, text: &str) -> String {
    match inner_label {
        "MissionName" => format_willow_body_html(text, 16, "#8BE3F0", "right"),
        "Optional" => format_willow_body_html(text, 16, "#B0F5FF", "right"),
        "TurnIn" => format_willow_compact_html(text, 21, "#00FF00", "right"),
        // `"NotComplete"`, `"Complete"`, `"Failed"`, and any fallback label share
        // `Sprite 158`'s `$WillowBody` 16 px `#DFFBFF` right-aligned format.
        _ => format_willow_body_html(text, 16, "#DFFBFF", "right"),
    }
}

/// Normalizes an incoming [`MissionFanfareHudState`] into an active [`AppliedMissionFanfare`]
/// (or `None` when idle/empty), shared between Step 10 (`mission_tracker` gating) and Step 17
/// (`sync_mission_fanfare`) so both agree identically on whether a fanfare is active.
fn resolve_mission_fanfare(fanfare: Option<&MissionFanfareHudState>) -> Option<AppliedMissionFanfare> {
    fanfare.and_then(|f| {
        let title = f.mission_title.trim();
        let detail = f
            .detail_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        if f.sequence_id == 0
            || (title.is_empty()
                && detail.is_none()
                && f.kind != MissionFanfareKind::ReadyToTurnIn)
        {
            return None;
        }
        Some(AppliedMissionFanfare {
            kind: f.kind,
            mission_title: title.to_string(),
            detail_text: detail,
            sequence_id: f.sequence_id,
        })
    })
}

/// Height expansion in pixels applied to `p1.WorldDiscovery.LocationName.inner.DispText._height`
/// (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`; **UNVERIFIED** live).
pub const WORLD_DISCOVERY_DISP_HEIGHT_PAD: f64 = 30.0;

/// Auto-expire display duration in seconds for a single `p1.WorldDiscovery` banner (`sequence_id`)
/// so area discovery banners (`YOU HAVE DISCOVERED ...`) hide cleanly (`"stop"` + `_visible = false`)
/// after ~3.5 s rather than sticking indefinitely while walking around (lane W4-ECHO-TRACKER-OVERLAP,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
pub const HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC: f32 = 3.5;

/// Minimum downward clearance shift (in `p1` / 720p stage pixels) applied to
/// `p1.MissionNotifications._y` while `p1.minimapEcho.echo` is active so ECHO caller portraits
/// never slice across mission titles or objectives (lane W4-ECHO-TRACKER-OVERLAP,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
pub const HUD_MISSION_TRACKER_ECHO_SHIFT_Y: f64 = 92.0;

/// Extra vertical clearance margin (in `p1` stage pixels) added below `p1.minimapEcho.echo`'s
/// measured bottom edge when computing dynamic mission-tracker clearance (**UNVERIFIED** live).
pub const HUD_MISSION_TRACKER_ECHO_CLEARANCE_PAD: f64 = 16.0;

/// Upper bound on dynamic downward shift applied to `p1.MissionNotifications._y` while an ECHO
/// portrait is active so unexpected movie bounds cannot push the tracker off-screen (**UNVERIFIED**).
const HUD_MISSION_TRACKER_ECHO_MAX_SHIFT_Y: f64 = 200.0;

/// Default English banner header for first-time `p1.WorldDiscovery` when `discovered_label` is `None`
/// (**UNVERIFIED** live; real game reads localized `WillowMenu.WorldDiscovery`).
pub const DEFAULT_WORLD_DISCOVERY_LABEL: &str = "YOU HAVE DISCOVERED";

/// Default English turn-in detail text for [`MissionFanfareKind::ReadyToTurnIn`] when `detail_text`
/// is `None` (**UNVERIFIED** live).
pub const DEFAULT_MISSION_TURN_IN_TEXT: &str = "TURN IN!";

/// Native world / area discovery banner state driven onto `p1.WorldDiscovery` (`Sprite 693`, 348 frames
/// in `UI_HUD/HUD.swf`: `1: "stop"`, `2: "go"` -> f90, `93: "revisit"` -> f185, `186: "chapter"` -> f348;
/// AI-assisted (Antigravity / Gemini 4 Neon), Lane STORY-A1; **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorldDiscoveryHudState {
    /// Area or zone title written to `p1.WorldDiscovery.LocationName.inner.DispText.htmlText`.
    pub area_name: String,
    /// Optional header label written to `p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText`
    /// on first discovery (`None` falls back to [`DEFAULT_WORLD_DISCOVERY_LABEL`]).
    pub discovered_label: Option<String>,
    /// `true` plays `"go"` (first discovery, with `youHaveDiscovered` banner); `false` plays `"revisit"`.
    pub is_first_discovery: bool,
    /// Monotonic trigger sequence ID (`0` = idle/inactive; changing ID re-triggers the animation).
    pub sequence_id: u64,
}

/// Native ECHO caller popup state driven onto `p1.minimapEcho.echo` (`Sprite 878`, 14 frames in
/// `UI_HUD/HUD.swf`: `2: "go"` settling at f8, `9: "out"` -> f1; `name` EditText `873`;
/// `avatar.avatars` Sprite `866` `loadMovie`; `background` Sprite `872` `"static"` vs normal frame `1`;
/// AI-assisted (Antigravity / Gemini 4 Neon), Lane STORY-A1; **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EchoCallerHudState {
    /// Caller display name written to `p1.minimapEcho.echo.name.htmlText`.
    pub caller_name: String,
    /// Optional explicit virtual portrait SWF URL (validated via [`validate_echo_portrait_url`];
    /// invalid/traversal/scheme URLs fall back cleanly to `../ui_hud_echoportraits/echo-generic.swf`;
    /// `None` resolves automatically from `caller_name` via `ow_assets::swf_movie::resolve_echo_portrait_url`).
    pub portrait_url: Option<String>,
    /// Switches `p1.minimapEcho.echo.background` to `"static"` when `true`, or frame `1` when `false`
    /// (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`; local `HUD.swf` Sprite `872` is 1-frame,
    /// **UNVERIFIED** live).
    pub static_interference: bool,
    /// `true` shows/plays `p1.minimapEcho.echo` (`"go"`); `false` hides cleanly (`"out"` + `_visible = false`).
    pub active: bool,
}

/// Mission status fanfare category driven onto `p1.MissionNotifications` (the verified
/// `MissionFeedbackController` class instance in `UI_HUD/HUD.swf`, Sprite `160`, `Module1..Module6`
/// Sprite `159`; AI-assisted (Antigravity / Gemini 4 Neon), Lane STORY-A1; **UNVERIFIED** live).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MissionFanfareKind {
    /// Plays `"Reveal"` (f16..52) on `Module1` (`inner` `"MissionName"`) and optional `Module2` (`"NotComplete"`).
    #[default]
    Accepted,
    /// Shows `Module1` (`"NoMovement"` / `"MissionName"`) and plays `"Complete"` (f53..78) on `Module2` (`"Complete"`).
    ObjectiveComplete,
    /// Shows `Module1` (`"NoMovement"` / `"MissionName"`) and plays `"TurnIn"` (f116..149) on `Module2` (`"TurnIn"`).
    ReadyToTurnIn,
    /// Plays `"Complete"` (f53..78) on `Module1` (`"MissionName"`) and optional `Module2` (`"Complete"`).
    Completed,
    /// Plays `"Failure"` (f90..115) on `Module1` (`"Failed"`) and optional `Module2` (`"Failed"`).
    Failed,
}

/// Native mission status fanfare trigger driven onto `p1.MissionNotifications`
/// (`Object.registerClass("MissionNotifications", MissionFeedbackController)` in `UI_HUD/HUD.swf`;
/// note `p1.MissionFeedbackController` Sprite `694` is an empty 1-frame placeholder clip;
/// AI-assisted (Antigravity / Gemini 4 Neon), Lane STORY-A1; **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionFanfareHudState {
    pub kind: MissionFanfareKind,
    pub mission_title: String,
    pub detail_text: Option<String>,
    /// Monotonic trigger sequence ID (`0` = idle/inactive; changing ID triggers a new fanfare).
    pub sequence_id: u64,
}

/// Per-module HUD digistruct bootup frame on `UI_HUD/HUD.swf` `p1.init` (Sprite `926`, 918 frames).
///
/// Confirmed from local `UI_HUD/HUD.swf` Sprite `926` frame labels and Ghidra read-only analysis of
/// `WillowHUDGFxMovie::UpdateBootup` (`docs/verification/NATIVE_HUD_BOOTUP.md`); live in-game timing
/// remains **UNVERIFIED**.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub enum HudBootupModule {
    /// Primary ECHO HUD boot sequence (`"health"`, `p1.init` f2..f368, ~12.27 s at 30 fps):
    /// `"BOOT SEQUENCE INITIATED"` -> `"HEALTH DISPLAY MODULE"` -> `"EXPERIENCE POINT MODULE"` ->
    /// `"DIGITAL MAP DISPLAY"` -> `"READY..."` -> `stop()`.
    #[default]
    Health,
    /// Weapon ammo display bootup (`"weapon"`, `p1.init` f370..f476, ~3.55 s at 30 fps):
    /// `"WEAPON DISPLAY MODULE"` revealing `p1.bullets`.
    Weapon,
    /// Grenade display bootup (`"grenade"`, `p1.init` f483..f596, ~3.77 s at 30 fps):
    /// `"GRENADE DISPLAY MODULE"` revealing `p1.grenades`.
    Grenade,
    /// Action-skill display bootup (`"skills"`, `p1.init` f599..f700, ~3.37 s at 30 fps):
    /// `"SKILL DISPLAY MODULE"` revealing `p1.character`.
    Skills,
    /// Shield bar display bootup (`"shield"`, `p1.init` f703..f802, ~3.30 s at 30 fps):
    /// `"SHIELD DISPLAY MODULE"` revealing `p1.shield`.
    Shield,
    /// Objective indicator bootup (`"objective"`, `p1.init` f806..f918, ~3.73 s at 30 fps):
    /// `"OBJECTIVE INDICATOR"`.
    Objective,
}

impl HudBootupModule {
    /// Exact `p1.init` timeline frame label in `UI_HUD/HUD.swf`.
    pub const fn frame_label(self) -> &'static str {
        match self {
            Self::Health => "health",
            Self::Weapon => "weapon",
            Self::Grenade => "grenade",
            Self::Skills => "skills",
            Self::Shield => "shield",
            Self::Objective => "objective",
        }
    }

    /// 1-based start frame of this module's timeline segment in `UI_HUD/HUD.swf` `p1.init` (`Sprite 926`).
    pub const fn start_frame(self) -> u32 {
        match self {
            Self::Health => 2,
            Self::Weapon => 370,
            Self::Grenade => 483,
            Self::Skills => 599,
            Self::Shield => 703,
            Self::Objective => 806,
        }
    }

    /// Safe unscaled 24 fps playback duration ceiling (seconds) for `UI_HUD/HUD.swf` Sprite `926`:
    /// - `Health`: `15.35 s` (`368 / 24 = 15.333... s` + tiny margin so unscaled 24 fps callers
    ///   never clip `p1.init` early before F368 `"none"`).
    /// - Single-module bootups: 24 fps ceiling + safety margin so `fly_in_dismiss_frame_range`
    ///   is the normal exit (**UNVERIFIED** live).
    pub const fn duration_sec(self) -> f32 {
        match self {
            Self::Health => 15.35,
            Self::Weapon => 4.8,
            Self::Grenade => 5.3,
            Self::Skills => 4.7,
            Self::Shield => 4.6,
            Self::Objective => 5.1,
        }
    }

    /// 30 fps rate-scaled playback duration ceiling (seconds) when callers drive `HUD.swf`
    /// through [`Bl2HudDriver::effective_swf_advance_dt`] with
    /// [`Bl2HudDriver::set_use_scaled_health_bootup`] enabled (`Health = 12.39 s`, aligning
    /// `14.80 + 12.39 = 27.19 s` with Act 2 end `27.1857 s`; **UNVERIFIED** live).
    pub const fn scaled_duration_sec(self) -> f32 {
        match self {
            Self::Health => 12.39,
            _ => self.duration_sec(),
        }
    }

    /// Inclusive 1-based `p1.init` (`UI_HUD/HUD.swf` Sprite `926`) frame span where a single-module
    /// bootup finishes its `"INITIALIZING... <MODULE>"` progress bar and launches a raw solid-white
    /// fly-in flash shape (e.g., `"weapon"` `DefineShape 892` at `F435..F448`, `"grenade"`
    /// `Shape 892` at `F566..F567`, `"skills"` `Shape 400` at `F663..F686`, `"shield"` `Shape 892`
    /// at `F765..F778`, `"objective"` `Shape 11` at `F876..F897`) across an already-visible HUD
    /// cluster. Dismissing `p1.init` on entering this span keeps the progress bar intact while
    /// preventing the raw white shape from slashing over live HUD readouts (`Health` returns `None`
    /// because its multi-stage `F2..F368` sequence hides the HUD clusters first; **UNVERIFIED**
    /// live).
    pub const fn fly_in_dismiss_frame_range(self) -> Option<(u32, u32)> {
        match self {
            Self::Health => None,
            Self::Weapon => Some((435, 476)),
            Self::Grenade => Some((566, 596)),
            Self::Skills => Some((663, 700)),
            Self::Shield => Some((765, 802)),
            Self::Objective => Some((876, 918)),
        }
    }
}

/// Native Chapter 1 ECHO HUD digistruct bootup state driven onto `p1.init` (verified in `UI_HUD/HUD.swf`,
/// Sprite `926`, 918 frames: `1: "none"`, `2: "health"` playing `"BOOT SEQUENCE INITIATED"` through
/// `"READY..."` -> f368 `"none"`, plus `"weapon"`, `"grenade"`, `"skills"`, `"shield"`, `"objective"`)
/// or synthetic `p1.bootup` (`"go"` / `"none"`). Stays stopped and hidden (`_visible = false`) during
/// normal gameplay (AI-assisted (Antigravity / Gemini 4 Neon), Lane STORY-A1; **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HudBootupHudState {
    pub active: bool,
    pub sequence_id: u64,
    pub module: HudBootupModule,
}

impl HudBootupHudState {
    /// Constructs an active bootup trigger for `module` with monotonic `sequence_id`.
    pub const fn for_module(module: HudBootupModule, sequence_id: u64) -> Self {
        Self {
            active: true,
            sequence_id,
            module,
        }
    }
}

/// Validates and normalizes an ECHO caller portrait URL for `p1.minimapEcho.echo.avatar.avatars.loadMovie`
/// against `UI_HUD/HUD.swf` using [`crate::ui::resolve_virtual_asset_path`] /
/// [`crate::ui::normalize_virtual_asset_key`] and [`crate::ui::VirtualAssetTable::relative_url_from`].
///
/// Strictly rejects empty strings, `:`, `\0`, `?`, `#`, control characters, percent-encoded smuggling
/// (`%`), `..` escapes above the virtual root, and non-`.swf` paths (AI-assisted (Antigravity / Gemini 4 Neon),
/// Lane STORY-A1).
pub fn validate_echo_portrait_url(raw: &str) -> Result<String, MovieError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(MovieError::InvalidArgument {
            operation: "echo_portrait_url",
            reason: "empty ECHO portrait URL".to_string(),
        });
    }
    if trimmed
        .chars()
        .any(|c| matches!(c, ':' | '\0' | '?' | '#' | '%') || c.is_control())
    {
        return Err(MovieError::InvalidArgument {
            operation: "echo_portrait_url",
            reason: format!("disallowed character or scheme in ECHO portrait URL {raw:?}"),
        });
    }
    let slashed = trimmed.replace('\\', "/");
    let key = if slashed.starts_with("./") || slashed.starts_with("../") {
        crate::ui::resolve_virtual_asset_path("UI_HUD/HUD.swf", &slashed)?
    } else {
        crate::ui::normalize_virtual_asset_key(&slashed)?
    };
    if key
        .chars()
        .any(|c| matches!(c, ':' | '\0' | '?' | '#') || c.is_control())
        || !key.ends_with(".swf")
    {
        return Err(MovieError::InvalidArgument {
            operation: "echo_portrait_url",
            reason: format!("ECHO portrait URL must resolve to a .swf asset, got {key:?}"),
        });
    }
    Ok(crate::ui::VirtualAssetTable::relative_url_from(
        "UI_HUD/HUD.swf",
        &key,
    ))
}

/// Native BL2 `p1.minimapEcho.minimap` icon kinds matching `UI_HUD/HUD.swf` ExportAsset linkages
/// (`tools/hud_overlay/minimap.js`, `docs/verification/HUD_MINIMAP.md`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudMinimapIconKind {
    Shop,
    Health,
    FastTravel,
    Customize,
    LevelTravel,
    /// Hostile red enemy dot (`"enemy dot"`, cid=71 in `UI_HUD/HUD.swf`; **UNVERIFIED** live).
    Enemy,
    /// Friendly / co-op ally chevron (`"coop1"`, cid=108 in `UI_HUD/HUD.swf`; **UNVERIFIED** live).
    Ally,
    Eligible,
    /// Available new mission marker (`"icon_new mission"`, cid=68 in `UI_HUD/HUD.swf`).
    NewMission,
    /// Ready-to-turn-in mission marker (`"icon_mission turnin"`, cid=65 in `UI_HUD/HUD.swf`).
    TurnIn,
    Objective,
}

impl HudMinimapIconKind {
    /// Returns `(library_symbol, clip_prefix, clamp_to_edge, layer_index)` matching
    /// `tools/hud_overlay/minimap.js` (`KINDS` & `LAYER`) and verified `UI_HUD/HUD.swf` linkages.
    const fn spec(self) -> (&'static str, &'static str, bool, u32) {
        match self {
            Self::Shop => ("icon_shop", "shop", false, 0),
            Self::Health => ("icon_healthstation", "hstation", false, 0),
            Self::FastTravel => ("icon_travel station", "ftstation", false, 0),
            Self::Customize => ("icon_customize", "cstation", false, 0),
            Self::LevelTravel => ("icon_level transition", "ltstation", false, 0),
            Self::Enemy => ("enemy dot", "enemy", false, 1),
            Self::Ally => ("coop1", "ally", false, 2),
            Self::Eligible => ("icon_new mission", "eligible", true, 3),
            Self::NewMission => ("icon_new mission", "newmission", true, 3),
            Self::TurnIn => ("icon_mission turnin", "turnin", true, 3),
            Self::Objective => ("objective clip", "objective", true, 4),
        }
    }
}

/// One world-space icon plotted onto BL2's native `p1.minimapEcho.minimap`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudMinimapIcon {
    pub kind: HudMinimapIconKind,
    pub x: f64,
    pub y: f64,
}

/// Per-frame player pose and dynamic world icons pushed into BL2's native `p1.minimapEcho.minimap`
/// (`docs/verification/HUD_MINIMAP.md`, `tools/hud_overlay/minimap.js`).
#[derive(Debug, Clone, PartialEq)]
pub struct HudMinimapState {
    pub player_x: f64,
    pub player_y: f64,
    /// Player yaw in UE3 degrees (`Rotator.Yaw * 360 / 65536`; +yaw turns clockwise looking down `-Z`).
    pub yaw_deg: f64,
    pub icons: Vec<HudMinimapIcon>,
}

/// Static per-level tactical map metadata attached to [`Bl2HudDriver`] from [`TacticalMapBundle`].
#[derive(Debug, Clone, PartialEq)]
pub struct HudMinimapMetadata {
    /// Relative URL from `UI_HUD/HUD.swf` to the level's converted tactical map SWF.
    pub movie_url: String,
    /// World XY centre `[cx, cy]` (uu) of `WillowMapInfo.TacticalMapVolume`.
    pub centre_xy: [f64; 2],
    /// Extracted `<ALNUM>_PWDA_<DIGITS>` fog-of-war blob instance names.
    pub fog_blobs: Vec<String>,
    /// Static level landmarks (shops, fast travel, level travel, health, customize).
    pub static_icons: Vec<HudMinimapIcon>,
}

impl HudMinimapMetadata {
    /// Builds [`HudMinimapMetadata`] from an extracted [`TacticalMapBundle`].
    pub fn from_bundle(bundle: &TacticalMapBundle) -> Self {
        let movie_url = resolve_hud_minimap_movie_url(&bundle.movie_url);
        let static_icons = bundle
            .landmarks
            .iter()
            .filter_map(|lm| {
                let x = f64::from(lm.location[0]);
                let y = f64::from(lm.location[1]);
                if !x.is_finite() || !y.is_finite() {
                    return None;
                }
                let kind = match lm.kind {
                    MapLandmarkKind::Shop => HudMinimapIconKind::Shop,
                    MapLandmarkKind::Health => HudMinimapIconKind::Health,
                    MapLandmarkKind::FastTravel => HudMinimapIconKind::FastTravel,
                    MapLandmarkKind::Customize => HudMinimapIconKind::Customize,
                    MapLandmarkKind::LevelTravel => HudMinimapIconKind::LevelTravel,
                };
                Some(HudMinimapIcon { kind, x, y })
            })
            .collect();
        Self {
            movie_url,
            centre_xy: [f64::from(bundle.centre[0]), f64::from(bundle.centre[1])],
            fog_blobs: bundle.fog_blobs.clone(),
            static_icons,
        }
    }
}

/// Resolves a Scaleform `"/ package/<Pkg>/<Movie>"` tactical map URL into a relative path from
/// `UI_HUD/HUD.swf` inside Ruffle's virtual asset table.
pub fn resolve_hud_minimap_movie_url(raw_url: &str) -> String {
    if let Ok(key) = crate::ui::resolve_virtual_asset_path("UI_HUD/HUD.swf", raw_url) {
        return crate::ui::VirtualAssetTable::relative_url_from("UI_HUD/HUD.swf", &key);
    }
    raw_url.to_string()
}

// Live-verified `HUDWidget_Minimap` constants (`docs/verification/HUD_MINIMAP.md`,
// `tools/hud_overlay/minimap.js`).
const MINIMAP_WORLD_RADIUS: f64 = 6000.0;
const MINIMAP_HALF_W: f64 = 58.0;
const MINIMAP_HALF_H: f64 = 48.0;
const MINIMAP_UU_PER_UNIT: f64 = MINIMAP_WORLD_RADIUS / MINIMAP_HALF_H; // 125.0
const MINIMAP_UU_PER_MOVIE_UNIT: f64 = 128.0;
const MINIMAP_MAP_SCALE: f64 = MINIMAP_UU_PER_MOVIE_UNIT / MINIMAP_UU_PER_UNIT; // 1.024
const MINIMAP_NORTH_OFFSET_X: f64 = -16.0;
const MINIMAP_NORTH_OFFSET_Y: f64 = -18.800_003_051_757_812;
const MINIMAP_OBJECTIVE_SCALE: f64 = 140.0;
const MINIMAP_OBJECTIVE_FALLOFF: f64 = 18_000.0;
const MINIMAP_BASE_DEPTH: u32 = 100;
const MINIMAP_LAYER_DEPTHS: u32 = 100;

#[inline]
fn minimap_twip(v: f64) -> f64 {
    if !v.is_finite() {
        return 0.0;
    }
    (v * 20.0 + 1e-6).floor() / 20.0
}

#[inline]
fn minimap_wrap180(deg: f64) -> f64 {
    if !deg.is_finite() {
        return 0.0;
    }
    let mut r = ((deg % 360.0) + 360.0) % 360.0;
    if r >= 180.0 {
        r -= 360.0;
    }
    r
}

#[inline]
fn minimap_turn(x: f64, y: f64, yaw_deg: f64) -> (f64, f64) {
    let t = (-yaw_deg).to_radians();
    let (c, s) = (cos_f64(t), sin_f64(t));
    (x * c - y * s, x * s + y * c)
}

#[inline]
fn minimap_edge_factor(x: f64, y: f64) -> f64 {
    let fx = if x.abs() > MINIMAP_HALF_W {
        MINIMAP_HALF_W / x.abs()
    } else {
        1.0
    };
    let fy = if y.abs() > MINIMAP_HALF_H {
        MINIMAP_HALF_H / y.abs()
    } else {
        1.0
    };
    fx.min(fy)
}

#[inline]
fn minimap_objective_scale(dist: f64) -> f64 {
    if !dist.is_finite() || dist <= MINIMAP_WORLD_RADIUS {
        return MINIMAP_OBJECTIVE_SCALE;
    }
    (MINIMAP_OBJECTIVE_SCALE * (1.0 - (dist - MINIMAP_WORLD_RADIUS) / MINIMAP_OBJECTIVE_FALLOFF))
        .max(0.0)
}

/// Computed `p1.minimapEcho.minimap` layout matching `tools/hud_overlay/minimap.js::layout`.
#[derive(Debug, Clone, PartialEq)]
pub struct ComputedHudMinimapLayout {
    pub map_x: f64,
    pub map_y: f64,
    pub map_rotation: f64,
    pub map_scale: f64,
    pub north_x: f64,
    pub north_y: f64,
    pub icons: Vec<(String, &'static str, u32, f64, f64, bool, f64)>,
}

/// Evaluates BL2's live-verified `HUDWidget_Minimap` layout for `state` against `centre_xy` and
/// optional `static_icons` (`docs/verification/HUD_MINIMAP.md`, `tools/hud_overlay/minimap.js`).
pub fn compute_hud_minimap_layout(
    state: &HudMinimapState,
    centre_xy: [f64; 2],
    static_icons: &[HudMinimapIcon],
) -> ComputedHudMinimapLayout {
    let px = if state.player_x.is_finite() { state.player_x } else { 0.0 };
    let py = if state.player_y.is_finite() { state.player_y } else { 0.0 };
    let yaw = if state.yaw_deg.is_finite() { state.yaw_deg } else { 0.0 };
    let cx = if centre_xy[0].is_finite() { centre_xy[0] } else { 0.0 };
    let cy = if centre_xy[1].is_finite() { centre_xy[1] } else { 0.0 };

    let mp_x = (py - cy) / MINIMAP_UU_PER_MOVIE_UNIT * MINIMAP_MAP_SCALE;
    let mp_y = -(px - cx) / MINIMAP_UU_PER_MOVIE_UNIT * MINIMAP_MAP_SCALE;
    let (mx, my) = minimap_turn(mp_x, mp_y, yaw);

    let (nx, ny) = minimap_turn(0.0, -1.0, yaw);
    let nf = minimap_edge_factor(nx * 1000.0, ny * 1000.0) * 1000.0;
    let north_x = minimap_twip(nx * nf + MINIMAP_NORTH_OFFSET_X);
    let north_y = minimap_twip(ny * nf + MINIMAP_NORTH_OFFSET_Y);

    let mut counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut icons = Vec::with_capacity(static_icons.len() + state.icons.len());
    for icon in static_icons.iter().chain(state.icons.iter()) {
        if !icon.x.is_finite() || !icon.y.is_finite() {
            continue;
        }
        let (symbol, prefix, clamp_edge, layer) = icon.kind.spec();
        let entry = counts.entry(prefix).or_insert(0);
        let idx = *entry;
        *entry += 1;
        let ox = (icon.y - py) / MINIMAP_UU_PER_UNIT;
        let oy = -(icon.x - px) / MINIMAP_UU_PER_UNIT;
        let (mut ix, mut iy) = minimap_turn(ox, oy, yaw);
        let f = minimap_edge_factor(ix, iy);
        let visible = clamp_edge || (f - 1.0).abs() <= 1e-9;
        if clamp_edge {
            ix *= f;
            iy *= f;
        }
        let scale = if icon.kind == HudMinimapIconKind::Objective {
            let dx = icon.x - px;
            let dy = icon.y - py;
            (minimap_objective_scale(sqrt_f64(dx * dx + dy * dy)) * 100.0).round() / 100.0
        } else {
            100.0
        };
        icons.push((
            format!("{prefix}{idx}"),
            symbol,
            layer,
            minimap_twip(ix),
            minimap_twip(iy),
            visible,
            scale,
        ));
    }

    ComputedHudMinimapLayout {
        map_x: minimap_twip(-mx),
        map_y: minimap_twip(-my),
        map_rotation: minimap_wrap180(-yaw),
        map_scale: MINIMAP_MAP_SCALE * 100.0,
        north_x,
        north_y,
        icons,
    }
}

/// Vertical elevation band of a minimap marker relative to the player's world Z
/// (`dz > +180 uu` -> `Above`, `dz < -180 uu` -> `Below`, `|dz| <= 180 uu` -> `Level`;
/// Lane WD-1, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum MinimapElevation {
    /// Marker sits strictly above the player (`dz > +MINIMAP_ELEVATION_THRESHOLD_UU`): upward chevron `^`.
    Above,
    /// Marker is roughly level with the player (`|dz| <= MINIMAP_ELEVATION_THRESHOLD_UU`): flat dot.
    #[default]
    Level,
    /// Marker sits strictly below the player (`dz < -MINIMAP_ELEVATION_THRESHOLD_UU`): downward chevron `v`.
    Below,
}

/// Classifies a vertical world-Z delta `dz_uu = marker_z - player_z` into [`MinimapElevation`]
/// using [`MINIMAP_ELEVATION_THRESHOLD_UU`] (`180.0 uu`; non-finite inputs map to `Level`;
/// Lane WD-1, **UNVERIFIED** live).
pub fn classify_minimap_elevation(dz_uu: f64) -> MinimapElevation {
    if !dz_uu.is_finite() {
        return MinimapElevation::Level;
    }
    if dz_uu > MINIMAP_ELEVATION_THRESHOLD_UU {
        MinimapElevation::Above
    } else if dz_uu < -MINIMAP_ELEVATION_THRESHOLD_UU {
        MinimapElevation::Below
    } else {
        MinimapElevation::Level
    }
}

/// Additive rich minimap overlay marker categories driven via [`Bl2HudDriver::set_minimap_extra_markers`]
/// (Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MinimapExtraMarkerKind {
    /// Ground loot drop color-coded by `rarity_tier` (`0..=6`), capped at [`MINIMAP_MAX_LOOT_MARKERS`].
    Loot,
    /// Hostile enemy marker carrying world-Z elevation (`^` / `v` chevron).
    Enemy,
    /// Friendly NPC / ally marker carrying world-Z elevation (`^` / `v` chevron).
    Npc,
    /// Active mission objective carrying world-Z elevation and off-radar perimeter edge directional arrow.
    Objective,
}

/// One additive world-XYZ minimap marker supplied to [`Bl2HudDriver::set_minimap_extra_markers`]
/// without breaking existing [`HudMinimapIcon`] / [`HudMinimapState`] struct initializers
/// (Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MinimapExtraMarker {
    pub kind: MinimapExtraMarkerKind,
    /// World X coordinate (UE3 uu).
    pub x: f64,
    /// World Y coordinate (UE3 uu).
    pub y: f64,
    /// World Z coordinate (UE3 uu), compared against [`HudMinimapExtraMarkers::player_z`].
    pub z: f64,
    /// BL2 rarity tier (`0=White`..`6=Pearlescent`) for [`MinimapExtraMarkerKind::Loot`].
    pub rarity_tier: u8,
}

impl MinimapExtraMarker {
    /// Constructs a ground loot rarity dot marker at world `(x, y, z)`.
    pub const fn loot(x: f64, y: f64, z: f64, rarity_tier: u8) -> Self {
        Self {
            kind: MinimapExtraMarkerKind::Loot,
            x,
            y,
            z,
            rarity_tier,
        }
    }

    /// Constructs a hostile enemy elevation marker at world `(x, y, z)`.
    pub const fn enemy(x: f64, y: f64, z: f64) -> Self {
        Self {
            kind: MinimapExtraMarkerKind::Enemy,
            x,
            y,
            z,
            rarity_tier: 0,
        }
    }

    /// Constructs a friendly NPC elevation marker at world `(x, y, z)`.
    pub const fn npc(x: f64, y: f64, z: f64) -> Self {
        Self {
            kind: MinimapExtraMarkerKind::Npc,
            x,
            y,
            z,
            rarity_tier: 0,
        }
    }

    /// Constructs an active mission objective marker at world `(x, y, z)` (draws elevation chevron
    /// on-radar and a perimeter-clamped directional edge arrow when outside the radar box).
    pub const fn objective(x: f64, y: f64, z: f64) -> Self {
        Self {
            kind: MinimapExtraMarkerKind::Objective,
            x,
            y,
            z,
            rarity_tier: 0,
        }
    }
}

/// Additive rich minimap overlay bundle pushed onto [`Bl2HudDriver::set_minimap_extra_markers`]
/// (Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HudMinimapExtraMarkers {
    /// Player world Z coordinate (UE3 uu) used to compute `dz = marker.z - player_z`.
    pub player_z: f64,
    /// Ground loot drops, elevated enemies/NPCs, and objectives with off-radar edge arrows.
    pub markers: Vec<MinimapExtraMarker>,
}

impl HudMinimapExtraMarkers {
    /// Constructs a new [`HudMinimapExtraMarkers`] bundle for `player_z` and `markers`.
    pub fn new(player_z: f64, markers: Vec<MinimapExtraMarker>) -> Self {
        Self { player_z, markers }
    }
}

/// Projected minimap ground loot marker after rarity prioritization and [`MINIMAP_MAX_LOOT_MARKERS`]
/// capping (**UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedMinimapLootMarker {
    pub x: f64,
    pub y: f64,
    pub rarity_tier: u8,
    pub color_rgb: u32,
    pub elevation: MinimapElevation,
}

/// Projected on-radar enemy, NPC, or objective marker carrying classified [`MinimapElevation`]
/// (**UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedMinimapElevationMarker {
    pub kind: MinimapExtraMarkerKind,
    pub x: f64,
    pub y: f64,
    pub elevation: MinimapElevation,
    pub color_rgb: u32,
}

/// Perimeter-clamped directional edge arrow for an active mission objective lying strictly outside
/// the minimap radar panel box (`±58 x ±48` minimap units; Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ComputedMinimapEdgeArrow {
    /// Clamped X coordinate on the minimap perimeter (`[-58.0, +58.0]`).
    pub x: f64,
    /// Clamped Y coordinate on the minimap perimeter (`[-48.0, +48.0]`).
    pub y: f64,
    /// Pointing angle in radians computed via [`ow_core::num::atan2_f64`] (`0` = right/+X,
    /// `+PI/2` = down/+Y, `-PI/2` = up/-Y, `+PI` = left/-X in Flash coordinates).
    pub angle_rad: f64,
    /// Pointing angle in degrees (`0°` = right, `+90°` = down, `-90°` = up, `+180°` = left).
    pub angle_deg: f64,
    /// Vertical elevation relative to the player.
    pub elevation: MinimapElevation,
}

/// Pure computed layout for additive rich minimap overlays driven onto
/// `p1.minimapEcho.minimap.__ow_mm_extra` (Lane WD-1, **UNVERIFIED** live).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedMinimapExtraLayout {
    pub loot_dots: Vec<ComputedMinimapLootMarker>,
    pub elevation_markers: Vec<ComputedMinimapElevationMarker>,
    pub edge_objectives: Vec<ComputedMinimapEdgeArrow>,
}

impl ComputedMinimapExtraLayout {
    /// True when no loot dots, elevation chevrons, or off-radar objective edge arrows need drawing.
    pub fn has_drawable_graphics(&self) -> bool {
        !self.loot_dots.is_empty()
            || !self.edge_objectives.is_empty()
            || self
                .elevation_markers
                .iter()
                .any(|m| m.elevation != MinimapElevation::Level)
    }
}

/// Computes the deterministic rich minimap overlay layout (prioritized & capped ground loot rarity
/// dots, `±180 uu` elevation chevrons for enemy/NPC/objective/loot markers, and clamped off-radar
/// objective edge directional arrows via `ow_core::num::atan2_f64`; Lane WD-1, **UNVERIFIED** live).
pub fn compute_hud_minimap_extra_layout(
    player_x: f64,
    player_y: f64,
    player_z: f64,
    yaw_deg: f64,
    markers: &[MinimapExtraMarker],
) -> ComputedMinimapExtraLayout {
    let px = if player_x.is_finite() { player_x } else { 0.0 };
    let py = if player_y.is_finite() { player_y } else { 0.0 };
    let pz = if player_z.is_finite() { player_z } else { 0.0 };
    let yaw = if yaw_deg.is_finite() { yaw_deg } else { 0.0 };

    let mut loot_candidates: Vec<(u8, f64, usize, ComputedMinimapLootMarker)> = Vec::new();
    let mut elevation_markers: Vec<ComputedMinimapElevationMarker> = Vec::new();
    let mut edge_objectives: Vec<ComputedMinimapEdgeArrow> = Vec::new();

    for (orig_idx, m) in markers.iter().enumerate() {
        if !m.x.is_finite() || !m.y.is_finite() || !m.z.is_finite() {
            continue;
        }
        let ox = (m.y - py) / MINIMAP_UU_PER_UNIT;
        let oy = -(m.x - px) / MINIMAP_UU_PER_UNIT;
        let (ix, iy) = minimap_turn(ox, oy, yaw);
        let f = minimap_edge_factor(ix, iy);
        let on_radar = (f - 1.0).abs() <= 1e-9;
        let elevation = classify_minimap_elevation(m.z - pz);

        match m.kind {
            MinimapExtraMarkerKind::Loot => {
                if !on_radar {
                    continue;
                }
                let tier = m.rarity_tier.min(GROUND_LOOT_MAX_RARITY_TIER);
                let style = ground_loot_rarity_style(tier);
                let dx = m.x - px;
                let dy = m.y - py;
                let dist_sq = dx * dx + dy * dy;
                loot_candidates.push((
                    tier,
                    dist_sq,
                    orig_idx,
                    ComputedMinimapLootMarker {
                        x: minimap_twip(ix),
                        y: minimap_twip(iy),
                        rarity_tier: tier,
                        color_rgb: style.rgb_u32,
                        elevation,
                    },
                ));
            }
            MinimapExtraMarkerKind::Enemy => {
                if !on_radar {
                    continue;
                }
                elevation_markers.push(ComputedMinimapElevationMarker {
                    kind: MinimapExtraMarkerKind::Enemy,
                    x: minimap_twip(ix),
                    y: minimap_twip(iy),
                    elevation,
                    color_rgb: 0xFF3B3B,
                });
            }
            MinimapExtraMarkerKind::Npc => {
                if !on_radar {
                    continue;
                }
                elevation_markers.push(ComputedMinimapElevationMarker {
                    kind: MinimapExtraMarkerKind::Npc,
                    x: minimap_twip(ix),
                    y: minimap_twip(iy),
                    elevation,
                    color_rgb: 0x42F59B,
                });
            }
            MinimapExtraMarkerKind::Objective => {
                if on_radar {
                    elevation_markers.push(ComputedMinimapElevationMarker {
                        kind: MinimapExtraMarkerKind::Objective,
                        x: minimap_twip(ix),
                        y: minimap_twip(iy),
                        elevation,
                        color_rgb: 0xFFD838,
                    });
                } else {
                    let cx = minimap_twip(ix * f);
                    let cy = minimap_twip(iy * f);
                    let nx = if ix.abs() < 1e-12 { 0.0 } else { ix };
                    let ny = if iy.abs() < 1e-12 { 0.0 } else { iy };
                    let angle_rad = atan2_f64(ny, nx);
                    let angle_deg = angle_rad.to_degrees();
                    edge_objectives.push(ComputedMinimapEdgeArrow {
                        x: cx,
                        y: cy,
                        angle_rad,
                        angle_deg,
                        elevation,
                    });
                }
            }
        }
    }

    // Prioritize higher rarity tiers (Pearlescent > E-Tech > Legendary > Epic > Rare > Green > White),
    // breaking ties by nearest planar distance so Green+/Legendary drops are never crowded out while
    // keeping total loot markers cleanly capped at `MINIMAP_MAX_LOOT_MARKERS` (16).
    loot_candidates.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    loot_candidates.truncate(MINIMAP_MAX_LOOT_MARKERS);
    let loot_dots = loot_candidates.into_iter().map(|entry| entry.3).collect();

    ComputedMinimapExtraLayout {
        loot_dots,
        elevation_markers,
        edge_objectives,
    }
}

/// World-space 3D mission waypoint state projected into `UI_HUD/HUD.swf`'s `1280x720` stage
/// coordinates and driven onto `_root.WorldSpaceClip.SubPanel.ow_obj0` (`"objective clip"`,
/// Sprite 22; lane L7-4, AI-assisted (Antigravity / Gemini 4 Neon); clip hierarchy verified in
/// local `UI_HUD/HUD.swf`, live in-game parity **UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorldWaypointHudState {
    /// Horizontal position in `1280x720` stage pixels.
    pub screen_x: f32,
    /// Vertical position in `1280x720` stage pixels.
    pub screen_y: f32,
    /// `true` when the projected waypoint lies within the on-screen safe area (`edgeArrow` hidden).
    pub on_screen: bool,
    /// Rotation angle in degrees for `edgeArrow._rotation` when clamped to a screen edge
    /// (`0` = right, `90` = down, `-90` = up, `180` = left in Flash coordinates; **UNVERIFIED** live).
    pub edge_angle_deg: f32,
    /// Vertical elevation indicator relative to the player (`> 0` = `above`, `< 0` = `below`, `0` = level).
    pub elevation_sign: i8,
    /// `true` for optional objectives (`objective.optional._visible = true`).
    pub is_optional: bool,
    /// Distance-attenuated icon scale clamped to [`HUD_WAYPOINT_SCALE_MIN`]..=[`HUD_WAYPOINT_SCALE_MAX`].
    pub scale: f32,
}

/// Localized `p1.reload.desc` strings loaded at runtime from `WillowMenu.int` (`ToolTipsKB_Reload`
/// and `ToolTipsKB_OutOfAmmo`) with clean **UNVERIFIED** fallbacks (`[R] RELOAD` / `OUT OF AMMO`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HudReloadPromptStrings {
    pub reload: String,
    pub out_of_ammo: String,
}

impl Default for HudReloadPromptStrings {
    fn default() -> Self {
        Self {
            reload: HUD_RELOAD_FALLBACK_TEXT.to_string(),
            out_of_ammo: HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string(),
        }
    }
}

fn expand_reload_tooltip_string(raw: &str, key_hint: Option<&str>, fallback: &str) -> String {
    let cleaned = strip_bl2_text_markup(&unquote_int_value(raw));
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return fallback.to_string();
    }
    let mut out = String::with_capacity(trimmed.len() + 8);
    let mut rest = trimmed;
    let mut replaced_token = false;
    while !rest.is_empty() {
        let next_dollar = rest.find("$<StringAliasMap:");
        let next_plain = rest.find("<StringAliasMap:");
        let (start, prefix_len) = match (next_dollar, next_plain) {
            (Some(d), Some(p)) if d <= p => (d, "$<StringAliasMap:".len()),
            (Some(d), None) => (d, "$<StringAliasMap:".len()),
            (_, Some(p)) => (p, "<StringAliasMap:".len()),
            (None, None) => {
                out.push_str(rest);
                break;
            }
        };
        out.push_str(&rest[..start]);
        let after = &rest[start + prefix_len..];
        if let Some(end) = after.find('>') {
            let tail = &after[end + 1..];
            if let Some(hint) = key_hint {
                if out.ends_with('[') && tail.starts_with(']') {
                    out.push_str(hint.trim_start_matches('[').trim_end_matches(']'));
                } else {
                    out.push_str(hint);
                }
            }
            rest = tail;
            replaced_token = true;
        } else {
            out.push_str(&rest[start..]);
            break;
        }
    }
    if let Some(hint) = key_hint {
        let bare = hint.trim_start_matches('[').trim_end_matches(']');
        if out.contains("[%s]") {
            out = out.replace("[%s]", &format!("[{bare}]"));
            replaced_token = true;
        } else if out.contains("%s") {
            out = out.replace("%s", hint);
            replaced_token = true;
        } else if out.contains("[%1]") {
            out = out.replace("[%1]", &format!("[{bare}]"));
            replaced_token = true;
        } else if out.contains("%1") {
            out = out.replace("%1", hint);
            replaced_token = true;
        }
    }
    let normalized = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() || normalized.contains("StringAliasMap") || normalized.contains("<Strings:") {
        return fallback.to_string();
    }
    if let Some(hint) = key_hint
        && !replaced_token
        && !normalized.contains('[')
    {
        format!("{hint} {normalized}")
    } else {
        normalized
    }
}

fn find_int_key_any_section<'a>(int: &'a IntFile, key: &str) -> Option<&'a str> {
    for preferred in ["willowhudgfxmovie", "hud", "tooltips", "tooltipskb"] {
        if let Some(v) = int.get(preferred, key) {
            return Some(v);
        }
    }
    let key_lower = key.to_ascii_lowercase();
    for (_, entries) in int.sections() {
        if let Some(v) = entries.get(&key_lower) {
            return Some(v.as_str());
        }
    }
    None
}

impl HudReloadPromptStrings {
    /// Extracts `ToolTipsKB_Reload` and `ToolTipsKB_OutOfAmmo` from a parsed `WillowMenu.int`,
    /// expanding Scaleform `$<StringAliasMap:...>` / `<StringAliasMap:...>` keybind tokens to `[R]`
    /// and falling back to **UNVERIFIED** defaults when absent.
    pub fn from_int_file(int: &IntFile) -> Self {
        let reload = find_int_key_any_section(int, "ToolTipsKB_Reload")
            .map(|raw| expand_reload_tooltip_string(raw, Some("[R]"), HUD_RELOAD_FALLBACK_TEXT))
            .unwrap_or_else(|| HUD_RELOAD_FALLBACK_TEXT.to_string());
        let out_of_ammo = find_int_key_any_section(int, "ToolTipsKB_OutOfAmmo")
            .map(|raw| expand_reload_tooltip_string(raw, None, HUD_OUT_OF_AMMO_FALLBACK_TEXT))
            .unwrap_or_else(|| HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string());
        Self {
            reload,
            out_of_ammo,
        }
    }

    /// Reads `WillowGame/Localization/INT/WillowMenu.int` under `root_or_cooked` (Windows or Linux
    /// Aspyr case-insensitive layout), returning clean **UNVERIFIED** fallbacks if absent.
    pub fn load_from_game(root_or_cooked: &Path) -> Self {
        let Some(int_dir) = find_localization_int_dir(root_or_cooked) else {
            return Self::default();
        };
        let path = ow_core::install::resolve_child(&int_dir, "WillowMenu.int")
            .ok()
            .flatten()
            .unwrap_or_else(|| int_dir.join("WillowMenu.int"));
        let Ok(meta) = std::fs::metadata(&path) else {
            return Self::default();
        };
        if !meta.is_file() || meta.len() == 0 || meta.len() > 4 * 1024 * 1024 {
            return Self::default();
        }
        let Ok(bytes) = std::fs::read(&path) else {
            return Self::default();
        };
        let int = IntFile::parse_bytes(&bytes);
        Self::from_int_file(&int)
    }
}

/// Pure selector for `UI_HUD/HUD.swf`'s `p1.reload` frame label (`"none"`, `"reload"`, or `"empty"`):
/// - `"none"` when `!weapon_out || reloading || !hud_booted || boss_intro_active`
/// - `"empty"` when `ammo_in_clip <= 0 && ammo_reserve == Some(0)`
/// - `"reload"` when `ammo_reserve > 0 && ammo_clip_size > 0 && (ammo_in_clip <= 0 || ammo_in_clip * 4 <= ammo_clip_size)`
///   (`<= 25%` low-ammo threshold; **UNVERIFIED** live in-game)
/// - `"none"` otherwise.
pub fn reload_prompt_frame(state: &Bl2HudState, boss_intro_active: bool) -> &'static str {
    if !state.weapon_out || state.reloading || !state.hud_booted || boss_intro_active {
        return "none";
    }
    let clip = state.ammo_in_clip.max(0);
    match state.ammo_reserve {
        Some(0) if clip == 0 => "empty",
        Some(res)
            if res > 0
                && state.ammo_clip_size > 0
                && (clip == 0 || clip.saturating_mul(4) <= state.ammo_clip_size) =>
        {
            "reload"
        }
        _ => "none",
    }
}

/// Complete typed gameplay state pushed into Borderlands 2's real `UI_HUD.HUD` movie via [`Bl2HudDriver`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct Bl2HudState {
    // Vitals
    pub health: f32,
    pub max_health: f32,
    /// `None` hides the shield bar (`p1.shield.gotoAndStop("none")`).
    pub shield: Option<f32>,
    pub max_shield: Option<f32>,

    // Weapon & ammo
    pub weapon_out: bool,
    pub weapon_family: WeaponFamily,
    pub ammo_in_clip: i32,
    pub ammo_clip_size: i32,
    /// `None` for no-cost weapons (shows clip count only; UNVERIFIED).
    pub ammo_reserve: Option<i32>,
    /// True while the active weapon is actively reloading (suppresses `p1.reload` prompt).
    pub reloading: bool,
    /// Optional firing crosshair bloom in `0.0..=1.0` (UNVERIFIED host approximation).
    pub crosshair_bloom: f32,
    /// Optional explicit crosshair spread frame (`1..=30`) populated by
    /// [`Self::apply_reticle_feedback`] so Hyperion reverse-bloom can tighten below the weapon's
    /// idle frame while standard bloom expands it (**UNVERIFIED** host approximation).
    pub crosshair_spread_frame: Option<u32>,
    /// Bounded priority HUD toast queue mirrored onto `_root.__ow_hud_toast` when the driver's
    /// own queue is empty (**UNVERIFIED** host stand-in).
    pub hud_toasts: HudToastQueue,
    /// Optional active weapon display title (carried for host diagnostics / future item card hooks).
    pub weapon_title: Option<String>,
    /// Optional active weapon rarity accent RGB (linear `0.0..=1.0`, host stand-in, UNVERIFIED).
    pub weapon_rarity_color: Option<[f32; 3]>,

    // Grenades (`grenades_max == 0` hides the grenade bar via `"none"`).
    pub grenades: u32,
    pub grenades_max: u32,

    // Character & progression
    /// Vault Hunter class icon & active-ability HUD profile (default [`HudVaultHunterIcon::Siren`]).
    pub class_icon: HudVaultHunterIcon,
    /// Frame of `p1.character` (`MAYA_CHARACTER_FRAME = 6` for Maya).
    pub character_frame: u32,
    /// Class action-skill icon SWF path loaded into `p1.character.cooldown.icon.placeholderTexture`.
    pub skill_icon_path: Option<String>,
    pub level: u32,
    /// XP progress fraction in `0.0..=1.0`.
    pub xp_fraction: f32,
    pub class_mod_text: String,

    // Action skill (Maya Phaselock / 6-class active duration)
    /// `Some(remaining_fraction)` in `0.0..=1.0` while the class action skill is actively running; `None` otherwise.
    pub skill_active_remaining: Option<f32>,
    /// Cooldown pool remaining fraction (`0.0` = ready, `1.0` = full cooldown / active).
    pub skill_cooldown_remaining: f32,
    /// Active kill-skill / buff slots driven on `p1.triggeredSkills.rush1..=rush5` (capped at 5; **UNVERIFIED** live).
    pub active_buffs: Vec<HudSkillBuffSlot>,
    /// Rising-edge trigger for `p1.shielddown` (`"go"`) when the player's shield breaks (**UNVERIFIED** live).
    pub shield_breaking_pulse: bool,

    // Fight For Your Life / Second Wind
    pub down_phase: DownPhase,
    /// Bleed-out remaining fraction in `0.0..=1.0` while injured.
    pub bleedout_remaining: f32,
    /// Optional FFYL remaining fraction in `0.0..=1.0` while downed; when `Some`, overrides
    /// `bleedout_remaining` when syncing `p1.dying1.bleedout` (**UNVERIFIED**).
    pub ffyl_remaining_ratio: Option<f32>,
    pub injured_title: Option<String>,
    pub injured_tip: Option<String>,
    /// Monotonic counter of second winds; each increase plays `p1.secondwind` from `"go"`.
    pub second_wind_count: u32,
    /// True while the Second Wind flash/banner is active; a `false -> true` edge plays `p1.secondwind`
    /// when present (**UNVERIFIED**).
    pub second_wind_active: bool,
    pub second_wind_text: Option<String>,
    /// Optional top-center status toast text (e.g. mission accepted / completed / Second Wind;
    /// rendered by host overlay without touching missing Flash clips, **UNVERIFIED**).
    pub status_toast: Option<String>,

    // Mission tracker & interaction prompt
    pub mission_tracker: Option<MissionTrackerState>,
    pub use_prompt: Option<UsePromptState>,

    // Feedback (damage arrows & level-up banner)
    pub hit_count: u32,
    /// Hit direction side `'u'`, `'r'`, `'d'`, or `'l'` when `hit_count` increases.
    pub hit_side: Option<char>,
    pub level_up_count: u32,

    /// Whether `p1.minimapEcho` stays visible (`false` hides it until a tactical map movie is wired; UNVERIFIED).
    pub show_minimap: bool,
    /// Optional live player pose & dynamic icons driven onto `p1.minimapEcho.minimap` when a
    /// [`HudMinimapMetadata`] tactical map bundle is attached to [`Bl2HudDriver`].
    pub minimap: Option<HudMinimapState>,

    // Native BL2 enemy target bar (`p1.ring`) & boss bar (`p1.bossModule`)
    /// Active aimed or recently-damaged enemy target shown on `p1.ring` (`None` hides `p1.ring`; **UNVERIFIED** live).
    pub target_enemy: Option<TargetEnemyHudState>,
    /// Active engaged boss shown on `p1.bossModule` (`None` hides `p1.bossModule`; **UNVERIFIED** live).
    pub boss_enemy: Option<BossEnemyHudState>,

    // Native BL2 story HUD clips (Lane STORY-A1; **UNVERIFIED** live)
    /// Native world / area discovery banner (`p1.WorldDiscovery`; `None` stays stopped/hidden).
    pub world_discovery: Option<WorldDiscoveryHudState>,
    /// Native ECHO caller popup (`p1.minimapEcho.echo`; `None` or `active == false` stays hidden).
    pub echo_caller: Option<EchoCallerHudState>,
    /// Native mission status fanfare (`p1.MissionNotifications` / `MissionFeedbackController`; `None` = idle).
    pub mission_fanfare: Option<MissionFanfareHudState>,
    /// Native Chapter 1 HUD digistruct bootup (`p1.init` / `p1.bootup`; `None` or `active == false` stays hidden).
    pub hud_bootup: Option<HudBootupHudState>,
    /// Native bottom-center BL2 dialogue subtitle rendered in `$WillowBody` on `HUD.swf`'s
    /// unwarped center band (`(speaker, line)`; `None` hides subtitle TextFields; **UNVERIFIED**
    /// host typography layout).
    pub dialog_subtitle: Option<(String, String)>,
    /// Optional total display duration (seconds) for [`Self::dialog_subtitle`] used to distribute
    /// timed pagination segments proportionally to character count (`None` falls back to
    /// [`estimate_subtitle_duration_sec`]; **UNVERIFIED** host timing hint).
    pub dialog_subtitle_duration_sec: Option<f32>,
    /// Native 2x supersampled `$WillowCompact` freeze-frame boss intro title card rendered inside
    /// `UI_HUD/HUD.swf` (`_root.__ow_boss_card`, depth `19_500`, hiding `p1` while active;
    /// **UNVERIFIED** host layout & palette calibration).
    pub boss_intro_card: Option<BossIntroCardView>,
    /// Whether the player's ECHO HUD chrome has booted (`true` by default for Sanctuary and normal
    /// gameplay; set `false` during pre-ECHO Windshear Waste so only subtitles and `[E]` interact
    /// prompts display; **UNVERIFIED** live).
    pub hud_booted: bool,
    /// Optional set of discovered `<AREA>_PWDA_<N>` fog-of-war blob names for progressive minimap
    /// reveal (`None` = legacy reveal-all for backwards compatibility; `Some(set)` initializes all
    /// blobs to `set.contains(blob)` on map attach and diff-drives `toggleFogOfWarBlob`).
    pub uncovered_fog_blobs: Option<BTreeSet<String>>,
    /// When `true`, displays the badass/champion emblem (`p1.ring.champion._visible = true`) on
    /// the active enemy target health bar (auto-also enabled if target `display_name` contains
    /// `"badass"`, ASCII case-insensitive; **UNVERIFIED** live).
    pub target_enemy_is_badass: bool,
    /// Active elemental status proc icon mask (Fire / Shock / Corrosive / Slag / Explosive)
    /// rendered beside the native target-enemy health bar (`p1.ring`; default empty,
    /// **UNVERIFIED** visual colors/layout against running `Borderlands2.exe`).
    pub target_enemy_procs: ElementalProcMask,
    /// Active elemental status proc icon mask (Fire / Shock / Corrosive / Slag / Explosive)
    /// rendered beside the native dedicated boss health bar (`p1.bossModule`; default empty,
    /// **UNVERIFIED** visual colors/layout against running `Borderlands2.exe`).
    pub boss_enemy_procs: ElementalProcMask,
    /// Optional projected 3D world-space mission waypoint diamond driven onto
    /// `_root.WorldSpaceClip.SubPanel.ow_obj0` (`"objective clip"`; `None` hides cleanly;
    /// lane L7-4, **UNVERIFIED** live).
    pub world_waypoint: Option<WorldWaypointHudState>,
    /// Active floating `+N XP` popups `(amount, normalized_age_0_to_1)` (capped at
    /// [`HUD_MAX_XP_POPUPS`] = `4`) rendered natively in `_root.__ow_xp_popups` above `p1.xpbar`
    /// (**UNVERIFIED** host stand-in).
    pub xp_popups: Vec<(u32, f32)>,
    /// Active vehicle HUD state (Outrunner health, boost meter, turret heat, exit/seat prompts)
    /// rendered onto `_root.__ow_vehicle_hud` while driving (`None` hides cleanly; **UNVERIFIED**).
    pub vehicle: Option<VehicleHudState>,
}

impl Default for Bl2HudState {
    fn default() -> Self {
        Self {
            health: 100.0,
            max_health: 100.0,
            shield: Some(80.0),
            max_shield: Some(80.0),
            weapon_out: true,
            weapon_family: WeaponFamily::Pistol,
            ammo_in_clip: 12,
            ammo_clip_size: 12,
            ammo_reserve: Some(200),
            reloading: false,
            crosshair_bloom: 0.0,
            crosshair_spread_frame: None,
            hud_toasts: HudToastQueue::new(),
            weapon_title: None,
            weapon_rarity_color: None,
            grenades: 3,
            grenades_max: 3,
            class_icon: HudVaultHunterIcon::Siren,
            character_frame: MAYA_CHARACTER_FRAME,
            skill_icon_path: Some(MAYA_SKILL_ICON_PATH.to_string()),
            level: 8,
            xp_fraction: 0.0,
            class_mod_text: String::new(),
            skill_active_remaining: None,
            skill_cooldown_remaining: 0.0,
            active_buffs: Vec::new(),
            shield_breaking_pulse: false,
            down_phase: DownPhase::default(),
            bleedout_remaining: 1.0,
            ffyl_remaining_ratio: None,
            injured_title: None,
            injured_tip: None,
            second_wind_count: 0,
            second_wind_active: false,
            second_wind_text: None,
            status_toast: None,
            mission_tracker: None,
            use_prompt: None,
            hit_count: 0,
            hit_side: None,
            level_up_count: 0,
            show_minimap: false,
            minimap: None,
            target_enemy: None,
            boss_enemy: None,
            world_discovery: None,
            echo_caller: None,
            mission_fanfare: None,
            hud_bootup: None,
            dialog_subtitle: None,
            dialog_subtitle_duration_sec: None,
            boss_intro_card: None,
            hud_booted: true,
            uncovered_fog_blobs: None,
            target_enemy_is_badass: false,
            target_enemy_procs: ElementalProcMask::EMPTY,
            boss_enemy_procs: ElementalProcMask::EMPTY,
            world_waypoint: None,
            xp_popups: Vec::new(),
            vehicle: None,
        }
    }
}

impl Bl2HudState {
    /// Records an authentic level-up event on this HUD snapshot, updating `self.level` and
    /// incrementing `self.level_up_count` so `Bl2HudDriver` triggers `UI_HUD.HUD`'s `p1.levelup`
    /// (`LEVEL UP!`) SWF banner animation.
    pub fn record_level_up(&mut self, new_level: u32) {
        self.level = new_level.max(self.level.saturating_add(1));
        self.level_up_count = self.level_up_count.saturating_add(1);
    }

    /// Enqueues a notification into [`Self::hud_toasts`] for live `_root.__ow_hud_toast`
    /// rendering (`UNVERIFIED` host stand-in).
    pub fn push_hud_toast(
        &mut self,
        kind: HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Option<u64> {
        self.hud_toasts.push(kind, title, detail)
    }

    /// Maps weapon-specific [`crate::weapon::ReticleFeedbackState`] into
    /// [`Self::crosshair_bloom`] and [`Self::crosshair_spread_frame`] with strict NaN/Inf/bounds
    /// clamping (**UNVERIFIED** host approximation).
    ///
    /// Standard bloom expands the crosshair outward from the weapon family's base spread frame.
    /// Hyperion reverse-bloom (`hyperion_stabilization` in `0.0..=1.0`) progressively tightens
    /// both `crosshair_bloom` and `crosshair_spread_frame` during sustained fire.
    pub fn apply_reticle_feedback(&mut self, feedback: &crate::weapon::ReticleFeedbackState) {
        const HUD_RETICLE_BLOOM_FULL_DEG: f64 = 12.0;
        const MAX_HYPERION_TIGHTEN_DELTA: f64 = 4.0;

        let fb = (*feedback).sanitized();
        let raw_bloom_deg = if fb.bloom_degrees.is_finite() && fb.bloom_degrees > 0.0 {
            fb.bloom_degrees
        } else {
            let delta = fb.spread_degrees - fb.base_spread_degrees;
            if delta.is_finite() {
                delta.max(0.0)
            } else {
                0.0
            }
        };
        let bloom_frac = (raw_bloom_deg / HUD_RETICLE_BLOOM_FULL_DEG).clamp(0.0, 1.0);
        let base_frame = weapon_hud_frames(self.weapon_family).spread_frame;

        if fb.manufacturer == crate::weapon::WeaponManufacturerFeel::Hyperion {
            let stab = if fb.hyperion_stabilization.is_finite() {
                fb.hyperion_stabilization.clamp(0.0, 1.0)
            } else {
                0.0
            };
            let tightened_bloom = (bloom_frac * (1.0 - stab * 0.75)).clamp(0.0, 1.0);
            self.crosshair_bloom = tightened_bloom as f32;
            let bloom_delta = (tightened_bloom * MAX_BLOOM_SPREAD_DELTA).round();
            let tighten_delta = (stab * MAX_HYPERION_TIGHTEN_DELTA).round();
            let frame = (f64::from(base_frame) + bloom_delta - tighten_delta)
                .round()
                .clamp(1.0, 30.0) as u32;
            self.crosshair_spread_frame = Some(frame);
        } else {
            self.crosshair_bloom = bloom_frac as f32;
            self.crosshair_spread_frame =
                Some(crosshair_spread_frame(base_frame, self.crosshair_bloom));
        }
    }

    /// Builder variant of [`Self::apply_reticle_feedback`] (**UNVERIFIED** host approximation).
    pub fn with_reticle_feedback(mut self, feedback: &crate::weapon::ReticleFeedbackState) -> Self {
        self.apply_reticle_feedback(feedback);
        self
    }

    /// Arms a `p1.init` `"objective"` (`HudBootupModule::Objective`) HUD module bootup trigger
    /// with monotonic `sequence_id`.
    pub fn trigger_objective_bootup(&mut self, sequence_id: u64) {
        self.hud_bootup = Some(HudBootupHudState::for_module(
            HudBootupModule::Objective,
            sequence_id.max(1),
        ));
    }

    /// Builds a [`Bl2HudState`] from `ow-host`'s existing [`HudSnapshot`] and [`LoadoutHudView`]
    /// snapshot views (convenience helper for play-mode integration; falls back to Maya Level 8
    /// defaults for fields not yet present on the snapshots).
    pub fn from_snapshots(
        hud: Option<&HudSnapshot>,
        loadout: Option<&LoadoutHudView>,
        weapon_family: WeaponFamily,
    ) -> Self {
        let mut st = Self {
            weapon_family,
            ..Self::default()
        };
        if let Some(h) = hud {
            if let (Some(hp), Some(max_hp)) = (h.health, h.max_health)
                && max_hp.is_finite()
                && max_hp > 0.0
            {
                st.health = if hp.is_finite() { hp.max(0.0) } else { 0.0 };
                st.max_health = max_hp.max(1.0);
            }
            match (h.shield, h.max_shield) {
                (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => {
                    st.shield = Some(if sh.is_finite() { sh.max(0.0) } else { 0.0 });
                    st.max_shield = Some(max_sh);
                }
                _ => {
                    st.shield = None;
                    st.max_shield = None;
                }
            }
            if let Some(lvl) = h.exp_level {
                st.level = u32::try_from(lvl.max(1)).unwrap_or(1);
                // Live campaign snapshots carrying an authoritative `exp_level` (e.g. Level 1
                // fresh `Glacial_P` with 0 XP) must start with an empty XP bar (`0.0`, frame 1)
                // rather than inheriting the Level 8 fallback's 35% cyan fill (**UNVERIFIED**).
                st.xp_fraction = 0.0;
            }
            if let Some(clip) = h.ammo_in_clip {
                st.ammo_in_clip = clip.max(0);
            }
            if let Some(cap) = h.ammo_clip_size {
                st.ammo_clip_size = cap.max(1);
            }
            st.reloading = h.reloading;
            st.down_phase = h.down_phase;
            st.bleedout_remaining = sanitize_unit_frac(h.bleedout_remaining / 12.0);
            if h.down_phase == DownPhase::Downed && h.bleedout_remaining.is_finite() {
                st.ffyl_remaining_ratio = Some(st.bleedout_remaining);
            }
            st.set_interact_prompt_text(h.target_prompt.as_deref());
            if let Some(ref mission) = h.mission_status {
                if !mission.trim().is_empty() {
                    st.mission_tracker = Some(MissionTrackerState::new(mission.clone(), Vec::new()));
                }
            }
            st.target_enemy = h.target_enemy_hud.clone();
            st.boss_enemy = h.boss_enemy_hud.clone();
            if let Some(ref pl) = h.phaselock {
                if pl.lifted {
                    let frac = pl
                        .duration_seconds
                        .filter(|rem| rem.is_finite())
                        .map(|rem| sanitize_unit_frac(rem / 5.0))
                        .unwrap_or(1.0);
                    st.skill_active_remaining = Some(frac);
                    st.skill_cooldown_remaining = 1.0;
                } else if pl.on_cooldown {
                    st.skill_active_remaining = None;
                    let max_cd = pl
                        .cooldown_max
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(13.0)
                        .max(0.001);
                    let rem = pl
                        .cooldown_remaining
                        .filter(|v| v.is_finite())
                        .unwrap_or(0.0);
                    st.skill_cooldown_remaining = sanitize_unit_frac(rem / max_cd);
                } else {
                    st.skill_active_remaining = None;
                    st.skill_cooldown_remaining = 0.0;
                }
            }
        }
        if let Some(lh) = loadout {
            if let Some(clip) = lh.ammo_in_clip {
                st.ammo_in_clip = clip.max(0);
            }
            if let Some(cap) = lh.ammo_clip_size {
                st.ammo_clip_size = cap.max(1);
            }
            st.weapon_title = Some(lh.title.clone());
            st.weapon_rarity_color = Some(lh.rarity_color);
        }
        if let Some(total) = hud.and_then(|h| h.ammo_total) {
            st.ammo_reserve = Some(total.saturating_sub(st.ammo_in_clip).max(0));
        }
        st
    }

    /// Builds a live play-mode [`Bl2HudState`] from optional [`HudSnapshot`] (`GameplayWorld`) and
    /// [`LoadoutHudView`] (Maya's 4-slot rolled loadout + `PhaselockPlayState` + firing bloom).
    ///
    /// When `GameplayWorld` is live (`hud: Some`), prefers its real vitals, reserve ammo, down phase,
    /// Phaselock state, interact prompt, and mission status. When running in fallback mode (`hud: None`),
    /// supplies Level 8 Maya defaults (`220` health, `180` shield, `3 / 3` grenades, `LV 08`, `35%` XP,
    /// and [`fallback_ammo_reserve`] per weapon family — all **UNVERIFIED** host stand-ins).
    pub fn from_play_snapshots(
        hud: Option<&HudSnapshot>,
        loadout: Option<&LoadoutHudView>,
    ) -> Self {
        let weapon_family = loadout
            .map(|lh| lh.weapon_family)
            .unwrap_or(WeaponFamily::Pistol);
        let mut st = Self {
            health: PLAY_FALLBACK_HEALTH,
            max_health: PLAY_FALLBACK_HEALTH,
            shield: Some(PLAY_FALLBACK_SHIELD),
            max_shield: Some(PLAY_FALLBACK_SHIELD),
            weapon_family,
            grenades: PLAY_FALLBACK_GRENADES,
            grenades_max: PLAY_FALLBACK_GRENADES,
            level: PLAY_FALLBACK_LEVEL,
            xp_fraction: PLAY_FALLBACK_XP_FRACTION,
            ..Self::default()
        };

        if let Some(h) = hud {
            let has_live_health = if let (Some(hp), Some(max_hp)) = (h.health, h.max_health)
                && hp.is_finite()
                && max_hp.is_finite()
                && max_hp > 0.0
            {
                st.health = hp;
                st.max_health = max_hp;
                true
            } else {
                false
            };
            match (h.shield, h.max_shield) {
                (Some(sh), Some(max_sh))
                    if sh.is_finite() && max_sh.is_finite() && max_sh > 0.0 =>
                {
                    st.shield = Some(sh);
                    st.max_shield = Some(max_sh);
                }
                (_, Some(max_sh)) if max_sh.is_finite() && max_sh <= 0.0 => {
                    st.shield = None;
                    st.max_shield = None;
                }
                _ if has_live_health => {
                    st.shield = None;
                    st.max_shield = None;
                }
                _ => {}
            }
            if let Some(lvl) = h.exp_level {
                st.level = u32::try_from(lvl.max(1)).unwrap_or(1);
                // Live campaign snapshots carrying an authoritative `exp_level` (e.g. Level 1
                // fresh `Glacial_P` with 0 XP) must start with an empty XP bar (`0.0`, frame 1)
                // rather than inheriting the Level 8 fallback's 35% cyan fill (**UNVERIFIED**).
                st.xp_fraction = 0.0;
            }
            if let Some(clip) = h.ammo_in_clip {
                st.ammo_in_clip = clip.max(0);
            }
            if let Some(cap) = h.ammo_clip_size {
                st.ammo_clip_size = cap.max(1);
            }
            st.reloading = h.reloading;
            st.down_phase = h.down_phase;
            if h.bleedout_remaining.is_finite() {
                st.bleedout_remaining = (h.bleedout_remaining / 12.0).clamp(0.0, 1.0);
                if h.down_phase == DownPhase::Downed {
                    st.ffyl_remaining_ratio = Some(st.bleedout_remaining);
                }
            }
            st.set_interact_prompt_text(h.target_prompt.as_deref());
            if let Some(ref mission) = h.mission_status
                && !mission.trim().is_empty()
            {
                st.mission_tracker = Some(MissionTrackerState::new(mission.clone(), Vec::new()));
            }
            st.target_enemy = h.target_enemy_hud.clone();
            st.boss_enemy = h.boss_enemy_hud.clone();
        }

        if let Some(lh) = loadout {
            if let Some(clip) = lh.ammo_in_clip {
                st.ammo_in_clip = clip.max(0);
            }
            if let Some(cap) = lh.ammo_clip_size {
                st.ammo_clip_size = cap.max(1);
            }
            st.crosshair_bloom = if lh.crosshair_bloom.is_finite() {
                lh.crosshair_bloom.clamp(0.0, 1.0)
            } else {
                0.0
            };
            st.weapon_title = Some(lh.title.clone());
            st.weapon_rarity_color = Some(lh.rarity_color);
        }

        st.ammo_reserve = if let Some(total) = hud.and_then(|h| h.ammo_total) {
            Some(total.saturating_sub(st.ammo_in_clip).max(0))
        } else if let Some(res) = loadout.and_then(|lh| lh.ammo_reserve) {
            Some(res.max(0))
        } else {
            Some(fallback_ammo_reserve(st.weapon_family))
        };

        let phaselock = hud
            .and_then(|h| h.phaselock.as_ref())
            .or_else(|| loadout.map(|lh| &lh.phaselock));
        if let Some(pl) = phaselock {
            if pl.lifted {
                let frac = pl
                    .duration_seconds
                    .filter(|d| d.is_finite())
                    .map(|rem| (rem / crate::loadout::PHASELOCK_DURATION_SECONDS.max(0.001)).clamp(0.0, 1.0))
                    .unwrap_or(1.0);
                st.skill_active_remaining = Some(frac);
                st.skill_cooldown_remaining = 1.0;
            } else if pl.on_cooldown {
                st.skill_active_remaining = None;
                let max_cd = pl
                    .cooldown_max
                    .filter(|c| c.is_finite() && *c > 0.0)
                    .unwrap_or(crate::loadout::PHASELOCK_COOLDOWN_SECONDS);
                let rem = pl.cooldown_remaining.filter(|r| r.is_finite()).unwrap_or(0.0);
                st.skill_cooldown_remaining = (rem / max_cd).clamp(0.0, 1.0);
            } else {
                st.skill_active_remaining = None;
                st.skill_cooldown_remaining = 0.0;
            }
        }

        st
    }

    /// Builder helper attaching an explicit [`UsePromptState`] (or `None` to clear `p1.tools`).
    pub fn with_use_prompt(mut self, prompt: Option<UsePromptState>) -> Self {
        self.use_prompt = prompt;
        self
    }

    /// Sets or clears `self.use_prompt` directly from a host interaction prompt string (such as
    /// `PlaySnapshot.interact_prompt` or `HudSnapshot.target_prompt`), inferring the verified
    /// `p1.tools` frame label via [`UsePromptState::infer_from_prompt`].
    ///
    /// Passing `None` or an empty/whitespace-only string clears `self.use_prompt` to `None`.
    pub fn set_interact_prompt_text(&mut self, prompt: Option<&str>) {
        self.use_prompt = prompt
            .map(UsePromptState::infer_from_prompt)
            .filter(|p| !p.text.is_empty());
    }

    /// Builder helper selecting one of the 6 BL2 Vault Hunter class icon profiles and syncing
    /// `character_frame` and `skill_icon_path` to match.
    pub fn with_class_icon(mut self, icon: HudVaultHunterIcon) -> Self {
        self.set_class_icon(icon);
        self
    }

    /// Updates `class_icon`, `character_frame`, and `skill_icon_path` to match `icon`.
    pub fn set_class_icon(&mut self, icon: HudVaultHunterIcon) {
        self.class_icon = icon;
        self.character_frame = icon.character_frame();
        self.skill_icon_path = Some(icon.skill_icon_path().to_string());
    }

    /// Builder helper attaching up to [`MAX_HUD_SKILL_BUFF_SLOTS`] active kill-skill / buff slots.
    pub fn with_active_buffs(mut self, mut buffs: Vec<HudSkillBuffSlot>) -> Self {
        buffs.truncate(MAX_HUD_SKILL_BUFF_SLOTS);
        self.active_buffs = buffs;
        self
    }

    /// Builder helper setting the shield-breaking pulse flag (`p1.shielddown`).
    pub fn with_shield_breaking_pulse(mut self, pulse: bool) -> Self {
        self.shield_breaking_pulse = pulse;
        self
    }

    /// Builder helper attaching an optional native Scaleform boss intro title card view.
    pub fn with_boss_intro_card(mut self, card: Option<BossIntroCardView>) -> Self {
        self.boss_intro_card = card;
        self
    }

    /// Builder helper toggling pre-ECHO HUD chrome gating (`false` hides gameplay HUD bars).
    pub fn with_hud_booted(mut self, booted: bool) -> Self {
        self.hud_booted = booted;
        self
    }

    /// Builder helper attaching a progressive minimap fog-of-war uncovered blob set.
    pub fn with_uncovered_fog_blobs(mut self, blobs: Option<BTreeSet<String>>) -> Self {
        self.uncovered_fog_blobs = blobs;
        self
    }

    /// Builder helper marking the active `p1.ring` target enemy as a badass/champion.
    pub fn with_target_enemy_badass(mut self, is_badass: bool) -> Self {
        self.target_enemy_is_badass = is_badass;
        self
    }

    /// Builder helper setting active elemental status proc icons beside `p1.ring`
    /// (**UNVERIFIED** visual colors/layout against running `Borderlands2.exe`).
    pub fn with_target_enemy_procs(mut self, procs: ElementalProcMask) -> Self {
        self.target_enemy_procs = procs;
        self
    }

    /// Sets active elemental status proc icons beside `p1.ring` in place.
    pub fn set_target_enemy_procs(&mut self, procs: ElementalProcMask) {
        self.target_enemy_procs = procs;
    }

    /// Clears all active elemental status proc icons beside `p1.ring`.
    pub fn clear_target_enemy_procs(&mut self) {
        self.target_enemy_procs.clear();
    }

    /// Builder helper setting active elemental status proc icons beside `p1.bossModule`
    /// (**UNVERIFIED** visual colors/layout against running `Borderlands2.exe`).
    pub fn with_boss_enemy_procs(mut self, procs: ElementalProcMask) -> Self {
        self.boss_enemy_procs = procs;
        self
    }

    /// Sets active elemental status proc icons beside `p1.bossModule` in place.
    pub fn set_boss_enemy_procs(&mut self, procs: ElementalProcMask) {
        self.boss_enemy_procs = procs;
    }

    /// Clears all active elemental status proc icons beside `p1.bossModule`.
    pub fn clear_boss_enemy_procs(&mut self) {
        self.boss_enemy_procs.clear();
    }

    /// Builder helper setting whether the active weapon is currently reloading (`p1.reload` gate).
    pub fn with_reloading(mut self, reloading: bool) -> Self {
        self.reloading = reloading;
        self
    }

    /// Builder helper attaching an optional projected 3D world-space mission waypoint diamond.
    pub fn with_world_waypoint(mut self, waypoint: Option<WorldWaypointHudState>) -> Self {
        self.world_waypoint = waypoint;
        self
    }

    /// Builder helper attaching an optional vehicle HUD snapshot (Outrunner health, boost, seat,
    /// and exit/switch-seat prompts; **UNVERIFIED**).
    pub fn with_vehicle(mut self, vehicle: Option<VehicleHudState>) -> Self {
        self.vehicle = vehicle;
        self
    }

    /// Applies a [`Bl2HudSkillClassOverlay`] onto this [`Bl2HudState`] in place, clamping
    /// `action_skill_active_frac` and capping `active_buffs` at [`MAX_HUD_SKILL_BUFF_SLOTS`].
    pub fn apply_skill_class_overlay(&mut self, overlay: &Bl2HudSkillClassOverlay) {
        self.set_class_icon(overlay.class_icon);
        self.skill_active_remaining = overlay.action_skill_active_frac.map(sanitize_unit_frac);
        self.active_buffs = overlay
            .active_buffs
            .iter()
            .take(MAX_HUD_SKILL_BUFF_SLOTS)
            .cloned()
            .collect();
        self.shield_breaking_pulse = overlay.shield_breaking_pulse;
    }
}

// ------------------------------------------------------------------------------------------------ Bl2HudDriver

#[derive(Debug, Clone, PartialEq, Eq)]
enum BarTarget {
    Frame(u32),
    Label(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedDown {
    injured: bool,
    bleed_frame: u32,
    title: Option<String>,
    tip: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedBuffSlot {
    frame_label: &'static str,
    cooldown_frame: u32,
    stacks_text: String,
    icon_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedTargetEnemy {
    name_html: String,
    level_html: String,
    health_frame: u32,
    health_kind: EnemyBarHealthKind,
    shield_target: BarTarget,
    threat: EnemyBarThreatKind,
    is_badass: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedBossEnemy {
    name_html: String,
    level_html: String,
    health_frame: u32,
    shield_frame: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedWorldDiscovery {
    area_html: String,
    discovered_html: String,
    is_first_discovery: bool,
    sequence_id: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedEchoCaller {
    name_html: String,
    portrait_url: String,
    static_interference: bool,
    is_angel: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AppliedXpPopupSlot {
    amount: u32,
    y_tenth: i32,
    scale_pct: u16,
    alpha_pct: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedMissionFanfare {
    kind: MissionFanfareKind,
    mission_title: String,
    detail_text: Option<String>,
    sequence_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
struct AppliedHudBootup {
    active: bool,
    sequence_id: u64,
    module: HudBootupModule,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedBossCardContent {
    boss_id: String,
    title: String,
    tagline: String,
    theme: BossIntroCardTheme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AppliedWorldWaypoint {
    x_tenth: i32,
    y_tenth: i32,
    scale_pct_tenth: i32,
    on_screen: bool,
    edge_angle_tenth: i32,
    elevation_sign: i8,
    is_optional: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedWeaponCardBody {
    title: String,
    manufacturer: String,
    item_type: String,
    rarity_tier: u8,
    required_level: u8,
    cash_value: u32,
    stat_rows: Vec<GroundLootStatRow>,
    element_label: Option<String>,
    element_rgb: Option<u32>,
    red_flavor_text: Option<String>,
    primary_prompt: String,
    hold_prompt: Option<String>,
}

impl AppliedWeaponCardBody {
    fn from_sanitized(card: &GroundLootCardSnapshot) -> Self {
        Self {
            title: card.title.clone(),
            manufacturer: card.manufacturer.clone(),
            item_type: card.item_type.clone(),
            rarity_tier: card.rarity_tier,
            required_level: card.required_level,
            cash_value: card.cash_value,
            stat_rows: card.stat_rows.clone(),
            element_label: card.element_label.clone(),
            element_rgb: card.resolved_element_rgb(),
            red_flavor_text: card.red_flavor_text.clone(),
            primary_prompt: card.primary_prompt.clone(),
            hold_prompt: card.hold_prompt.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedMinimapExtraKey {
    loot: Vec<(i32, i32, u8, MinimapElevation)>,
    chevrons: Vec<(MinimapExtraMarkerKind, i32, i32, MinimapElevation)>,
    edges: Vec<(i32, i32, i32, MinimapElevation)>,
}

impl AppliedMinimapExtraKey {
    fn from_layout(layout: &ComputedMinimapExtraLayout) -> Self {
        let twip_i32 = |v: f64| (v * 20.0).round() as i32;
        let loot = layout
            .loot_dots
            .iter()
            .map(|l| (twip_i32(l.x), twip_i32(l.y), l.rarity_tier, l.elevation))
            .collect();
        let chevrons = layout
            .elevation_markers
            .iter()
            .filter(|m| m.elevation != MinimapElevation::Level)
            .map(|m| (m.kind, twip_i32(m.x), twip_i32(m.y), m.elevation))
            .collect();
        let edges = layout
            .edge_objectives
            .iter()
            .map(|e| {
                (
                    twip_i32(e.x),
                    twip_i32(e.y),
                    (e.angle_deg * 10.0).round() as i32,
                    e.elevation,
                )
            })
            .collect();
        Self {
            loot,
            chevrons,
            edges,
        }
    }
}

#[derive(Debug, Clone, Default)]
struct AppliedHudCache {
    class_icon: Option<HudVaultHunterIcon>,
    character_frame: Option<u32>,
    character_visible: Option<bool>,
    skill_icon_path: Option<String>,
    health_frame: Option<u32>,
    health_visible: Option<bool>,
    health_text: Option<String>,
    critical_health_warning: Option<bool>,
    shield_bar: Option<BarTarget>,
    shield_visible: Option<bool>,
    shield_text: Option<String>,
    bullets_bar: Option<BarTarget>,
    bullets_visible: Option<bool>,
    crosshairs_visible: Option<bool>,
    crosshairs_outer_visible: Option<bool>,
    ammo_text: Option<String>,
    weapon_outer: Option<u32>,
    weapon_spread: Option<u32>,
    weapon_ammo_icon: Option<u32>,
    grenades_bar: Option<BarTarget>,
    grenades_visible: Option<bool>,
    grenade_text: Option<String>,
    xp_frame: Option<u32>,
    xp_progress: Option<(u32, f32)>,
    level_text: Option<String>,
    class_mod_text: Option<String>,
    skill_emblem_label: Option<&'static str>,
    skill_emblem_bar: Option<u32>,
    skill_cooldown_frame: Option<u32>,
    buff_slots: [Option<AppliedBuffSlot>; MAX_HUD_SKILL_BUFF_SLOTS],
    shield_breaking_pulse: bool,
    down: Option<AppliedDown>,
    second_wind_count: u32,
    second_wind_active: bool,
    mission_tracker: Option<Option<MissionTrackerState>>,
    mission_notifications_visible: Option<bool>,
    use_prompt: Option<Option<UsePromptState>>,
    hit_count: Option<u32>,
    level_up_count: Option<u32>,
    show_minimap: Option<bool>,
    show_minimap_inner: Option<bool>,
    target_enemy: Option<Option<AppliedTargetEnemy>>,
    boss_enemy: Option<Option<AppliedBossEnemy>>,
    ring_proc_icons_created: bool,
    ring_proc_icons_failed: bool,
    ring_proc_icons_mask: Option<ElementalProcMask>,
    ring_proc_icons_visible: Option<bool>,
    ring_proc_slot_kinds: [Option<ElementalProcKind>; MAX_ELEMENTAL_PROC_ICONS],
    boss_proc_icons_created: bool,
    boss_proc_icons_failed: bool,
    boss_proc_icons_mask: Option<ElementalProcMask>,
    boss_proc_icons_visible: Option<bool>,
    boss_proc_slot_kinds: [Option<ElementalProcKind>; MAX_ELEMENTAL_PROC_ICONS],
    world_discovery: Option<Option<AppliedWorldDiscovery>>,
    world_discovery_disp_base_height: Option<f64>,
    echo_caller: Option<Option<AppliedEchoCaller>>,
    mission_fanfare: Option<Option<AppliedMissionFanfare>>,
    hud_bootup: Option<AppliedHudBootup>,
    dialog_subtitle: Option<Option<(String, String)>>,
    subtitle_ffyl_active: Option<bool>,
    subtitle_fields_created: bool,
    subtitle_fields_failed: bool,
    hud_booted: Option<bool>,
    p1_visible: Option<bool>,
    boss_card_created: bool,
    boss_card_failed: bool,
    boss_card_active: bool,
    boss_card_content: Option<AppliedBossCardContent>,
    boss_card_letterbox_key: Option<(i32, i32, BossIntroCardTheme)>,
    boss_card_flavor_visible: Option<bool>,
    world_waypoint_attached: bool,
    world_waypoint_failed: bool,
    world_waypoint: Option<Option<AppliedWorldWaypoint>>,
    reload_prompt: Option<(&'static str, String)>,
    angel_holo_created: bool,
    angel_holo_failed: bool,
    angel_holo_visible: Option<bool>,
    angel_holo_settled: bool,
    xp_popups_created: bool,
    xp_popups_failed: bool,
    xp_popups_visible: Option<bool>,
    xp_popups: Vec<AppliedXpPopupSlot>,
    native_xp_active: bool,
    native_xp_trigger: Option<(u32, f32)>,
    native_xp_popup_count: usize,
    weapon_card_created: bool,
    weapon_card_failed: bool,
    weapon_card_visible: Option<bool>,
    weapon_card_body: Option<AppliedWeaponCardBody>,
    weapon_card_hold_permille: Option<u16>,
    minimap_extra_created: bool,
    minimap_extra_failed: bool,
    minimap_extra_visible: Option<bool>,
    minimap_extra_key: Option<AppliedMinimapExtraKey>,
    vehicle_hud_created: bool,
    vehicle_hud_failed: bool,
    vehicle_hud_visible: Option<bool>,
    vehicle_hud_key: Option<AppliedVehicleHud>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppliedVehicleHud {
    header_text: String,
    hp_text: String,
    hp_pct: u32,
    hp_critical: bool,
    boost_text: String,
    boost_pct: u32,
    boost_active: bool,
    turret_text: String,
    prompt_text: String,
}

#[derive(Debug, Clone, PartialEq)]
struct ActiveTrainingText {
    title: String,
    body: String,
    remaining_sec: f32,
    opened: bool,
    text_pushed: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ActiveCashDelta {
    new_balance: i32,
    delta: i32,
    remaining_sec: f32,
    pushed: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct ActiveSubtitlePagination {
    source_key: (String, String),
    pages: Vec<String>,
    page_end_secs: Vec<f32>,
    total_duration_sec: f32,
    elapsed_sec: f32,
    active_page: usize,
    max_page_chars: usize,
}

impl ActiveSubtitlePagination {
    fn new(
        source_key: (String, String),
        duration_hint: Option<f32>,
        max_page_chars: usize,
    ) -> Self {
        let total_duration_sec = duration_hint
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or_else(|| estimate_subtitle_duration_sec(&source_key.1));
        let pages = paginate_subtitle_text(&source_key.1, max_page_chars);
        let page_end_secs = compute_subtitle_page_end_secs(&pages, total_duration_sec);
        Self {
            source_key,
            pages,
            page_end_secs,
            total_duration_sec,
            elapsed_sec: 0.0,
            active_page: 0,
            max_page_chars,
        }
    }

    fn page_index_at(&self, elapsed_sec: f32) -> usize {
        if self.pages.len() <= 1 {
            return 0;
        }
        let t = if elapsed_sec.is_finite() && elapsed_sec > 0.0 {
            elapsed_sec
        } else {
            0.0
        };
        for (idx, &end_sec) in self.page_end_secs.iter().enumerate() {
            if t < end_sec {
                return idx;
            }
        }
        self.pages.len().saturating_sub(1)
    }

    fn repaginate(&mut self, new_max_page_chars: usize) {
        self.max_page_chars = new_max_page_chars.max(SUBTITLE_MIN_PAGE_CHARS);
        self.pages = paginate_subtitle_text(&self.source_key.1, self.max_page_chars);
        self.page_end_secs = compute_subtitle_page_end_secs(&self.pages, self.total_duration_sec);
        self.active_page = self.page_index_at(self.elapsed_sec);
    }

    fn current_page_text(&self) -> Option<&str> {
        self.pages.get(self.active_page).map(String::as_str)
    }

    fn has_pending_pages(&self) -> bool {
        self.pages.len() > 1 && self.active_page + 1 < self.pages.len()
    }
}

/// Compatibility alias for [`Bl2HudDriver`].
pub type Bl2HudMovieDriver = Bl2HudDriver;

/// Stateful diff-pushing driver for Borderlands 2's real `UI_HUD.HUD` Scaleform movie running inside
/// [`RuffleMoviePlayer`].
///
/// Only invokes AVM1 bridge operations when quantized clip frames or formatted strings actually change,
/// keeping per-frame overhead near zero at 60 FPS.
pub struct Bl2HudDriver {
    movie: MovieHandle,
    booted: bool,
    layout_3d_applied: bool,
    apply_3d_turn: bool,
    use_gpu_hud_warp: bool,
    post_boot_seconds: f32,
    p1_keys: BTreeSet<String>,
    last: AppliedHudCache,
    skill_class_overlay: Option<Bl2HudSkillClassOverlay>,
    active_training: Option<ActiveTrainingText>,
    training_closing: bool,
    active_cash_delta: Option<ActiveCashDelta>,
    cash_closing: bool,
    desired_ground_loot_card: Option<HudGroundLootCardView>,
    applied_ground_loot_card: Option<Option<HudGroundLootCardView>>,
    desired_weapon_card: Option<GroundLootCardSnapshot>,
    minimap_meta: Option<HudMinimapMetadata>,
    minimap_extra_markers: Option<HudMinimapExtraMarkers>,
    minimap_movie_sent: Option<String>,
    minimap_fog_applied: bool,
    minimap_fog_wait_ticks: u8,
    minimap_fog_states: BTreeMap<String, bool>,
    minimap_scale_sent: bool,
    minimap_attached_icons: BTreeSet<String>,
    last_minimap_pose: Option<(f64, f64, f64, f64, f64)>,
    last_minimap_icons: BTreeMap<String, (bool, f64, f64, f64)>,
    played_init_frames: BTreeSet<String>,
    last_bootup_trigger_sec: Option<f32>,
    active_bootup_playing: Option<AppliedHudBootup>,
    active_bootup_elapsed_sec: f32,
    /// Latched to `true` once `p1.init._currentframe >= 2.0` has been observed during the current
    /// bootup so low-FPS frames that have not yet stepped past Frame 1 never falsely trigger
    /// `returned_to_none` (**UNVERIFIED** host guard).
    bootup_saw_frame_gt_1: bool,
    /// Ensures at most one anti-stall retry re-triggers `p1.init.gotoAndPlay(label)` if a queued
    /// Frame 1 `Stop()` raced with the initial bootup jump (**UNVERIFIED** host guard).
    bootup_frame1_retried: bool,
    bootup_auto_dismissed: Option<AppliedHudBootup>,
    inspected_init_instances: BTreeSet<String>,
    bootup_subclip_scan_due: bool,
    active_subtitle: Option<ActiveSubtitlePagination>,
    use_ring_transitions: bool,
    ring_fade_remaining_sec: f32,
    ring_fading_out: bool,
    reload_strings: HudReloadPromptStrings,
    reload_prompt_reapply_ticks: u8,
    reload_prompt_check_due: bool,
    /// Captured unshifted baseline `p1.MissionNotifications._y` (booted / post-3D-turn) so
    /// [`Self::sync_mission_notifications_echo_offset`] shifts cleanly below `p1.minimapEcho.echo`
    /// while an ECHO call is active and restores the exact baseline when it hides (**UNVERIFIED** live).
    mission_notifications_base_y: Option<f64>,
    /// Whether `p1.MissionNotifications._y` is currently shifted down for an active ECHO portrait.
    echo_active: bool,
    /// True while `p1.minimapEcho.echo` is playing its 6-frame `"out"` close animation (`F9..F14`
    /// @ 24 fps = `0.25 s`) before hiding `echo._visible = false` (**UNVERIFIED** live).
    echo_closing: bool,
    echo_closing_remaining_sec: f32,
    /// Remaining duration (seconds) of the brief static interference burst on `p1.minimapEcho.echo`
    /// when Angel enters an ECHO call (**UNVERIFIED** clean-room stand-in).
    angel_static_remaining_sec: f32,
    /// Remaining duration (seconds) of active one-shot Flash clip animations (`p1.xpbar.flash`,
    /// `p1.levelup`, `p1.hit*`, `p1.secondwind`, `p1.shielddown`) so event-driven idle HUD caching
    /// keeps 30 Hz cadence until they finish (**UNVERIFIED** host calibration).
    oneshot_anim_remaining_sec: f32,
    /// Remaining duration (seconds) for an active native `p1.xp` popup animation (Sprite 640,
    /// 38 frames @ 24 fps) so `sync_xp_popups` explicitly hides `p1.xp` upon completion and never
    /// leaves `"<N>xp"` frozen on screen.
    native_xp_remaining_sec: f32,
    /// Elapsed seconds since the current native `p1.xp` popup triggered (for early stall detection
    /// and immediate completion polling once F38 wraps back to F1 `"stop"`).
    native_xp_elapsed_sec: f32,
    /// Latched to `true` once `p1.xp._currentframe` advances past its launch frame during the
    /// current popup so returning to Frame 1 (`"stop"`) immediately hides `p1.xp` cleanly.
    native_xp_saw_playing: bool,
    /// Latched to `true` after one anti-stall kick if a queued Frame 1 `Stop()` froze `p1.xp`.
    native_xp_stalled_retried: bool,
    /// Total frame count cached for `p1.xp` (`>= 38` on real `UI_HUD/HUD.swf`).
    native_xp_total_frames: f64,
    /// Per-`sequence_id` elapsed display timer for `p1.WorldDiscovery` so discovery banners
    /// auto-expire cleanly after [`HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC`] (**UNVERIFIED** live).
    world_discovery_elapsed: Option<(u64, f32)>,
    /// One-shot post-`advance()` guard for `p1.MissionNotifications.ModuleN.inner.textbkgd._width`
    /// so `Sprite 158`'s queued frame `DoAction` (`textbkgd._width = text.textWidth + 75`) cannot
    /// collapse or clip behind scaled (`TurnIn` at `140%`) or newly laid-out text (**UNVERIFIED** live).
    pending_mission_bkgd_widths: Vec<(String, f64)>,
    /// Tracks whether `sync_state` rewrote `p1.MissionNotifications.Module1..6` during this tick.
    mission_notifications_touched: bool,
    /// When `true` (default), Voice-of-God callers (`Angel` / `Lilith`) are presented by the
    /// screen-space `Part_VoG_Echo` hologram (`AngelVogPass`), keeping `p1.minimapEcho.echo`
    /// completely idle on Frame 1 with zero procedural `__ow_angel_holo` cartoon drawing
    /// (confirmed live in `ORACLE-LIVE-1` `angel_vog.json` & `ref_angel_live.png`).
    use_screen_space_vog_overlay: bool,
    /// ADS / scope / sprint crosshair suppression inputs controlling `p1.crosshairs.outer._visible`
    /// while `p1.crosshairs._visible` stays `true` (confirmed live in `ORACLE-LIVE-1`
    /// `weapon_ads_rig.json` & `ref_pistol_hip.png` vs `ref_pistol_ads.png`).
    ads_blend: f32,
    scoped_ads: bool,
    sprinting: bool,
    hip_crosshair_hidden: bool,
    /// True while player health is alive and critical (`<= 25%` HP) on a booted HUD so Ruffle
    /// keeps advancing `p1.health`'s pulsing red warning triangle (`Sprite 629 -> Sprite 628`).
    critical_health_warning_active: bool,
    /// Optional gate controlling whether the top-right mission tracker (`p1.MissionNotifications`)
    /// is unlocked for display once HUD bootup completes (defaults to `true` for backwards
    /// compatibility; callers may hold `false` during pre-mission opening until mission HUD
    /// activation so `"MY FIRST GUN"` does not clutter the minimap in `ref_01.png` /
    /// `ref_angel_live.png`; **UNVERIFIED** live).
    mission_tracker_unlocked: bool,
    /// When `true` (opt-in for callers driving `player.advance` via [`Self::effective_swf_advance_dt`]),
    /// scales `p1.init` `"health"` by [`HUD_BOOTUP_HEALTH_SWF_RATE_SCALE`] (`1.25x`) and uses
    /// [`HudBootupModule::scaled_duration_sec`] (`12.39 s`, aligning with Act 2 end `27.19 s`).
    /// Defaults to `false` so unscaled 24 fps callers reach F368 cleanly without clipping early.
    use_scaled_health_bootup: bool,
    /// Monotonic count of `p1.levelup` (`LEVEL UP!`) native SWF animations triggered by this driver.
    level_up_triggers_fired: u64,
    /// Bounded priority toast queue rendered live onto `_root.__ow_hud_toast` (**UNVERIFIED**).
    hud_toast_queue: HudToastQueue,
    /// Diff-skip cache for `_root.__ow_hud_toast` so idle/unchanged frames emit zero AVM1 calls.
    last_hud_toast_id: Option<u64>,
    last_hud_toast_alpha_pct: Option<u32>,
    last_hud_toast_visible: Option<bool>,
    avm_calls_total: u64,
}


mod driver_core;
mod driver_sync;


// ---------------------------------------------------------------------------------------------------------------
// Lane W2-HUD-INTERACT: Maya Kill-Skill Buff Timers, Enemy Elemental Badges & Bounded Toast Queue
//
// AI-assisted (Antigravity / Gemini 4 Neon).
//
// **UNVERIFIED host stand-in scope (AGENTS.md rules 4 & 7):**
// - Maya kill-skill / buff slot ordering, tag abbreviations, accent colors, enemy elemental badge priority
//   order (`Slagged` > `Corroding` > `Electrocuted` > `Burning`), and toast queue durations/fade curves are
//   clean-room host stand-ins and have not been confirmed against the running `Borderlands2.exe`.
// ---------------------------------------------------------------------------------------------------------------

/// Default bounded capacity for [`HudToastQueue`] (**UNVERIFIED** host stand-in).
pub const DEFAULT_HUD_TOAST_QUEUE_CAPACITY: usize = 8;

/// Hard upper bound on [`HudToastQueue`] capacity (**UNVERIFIED** host stand-in).
pub const MAX_HUD_TOAST_QUEUE_CAPACITY: usize = 32;

/// Minimum toast display duration in seconds (**UNVERIFIED** host stand-in).
pub const MIN_HUD_TOAST_DURATION_SEC: f32 = 0.25;

/// Maximum toast display duration in seconds (**UNVERIFIED** host stand-in).
pub const MAX_HUD_TOAST_DURATION_SEC: f32 = 15.0;

/// Maya Siren active kill-skill and triggered buff icons rendered into the HUD buff tray
/// (`p1.triggeredSkills.rush1..=rush5`; **UNVERIFIED** live slot ordering & icon mapping).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MayaKillSkillKind {
    Accelerate,
    Fleet,
    Inertia,
    KineticReflection,
    Wreck,
    Elated,
    LifeTap,
    BlightPhoenix,
}

impl MayaKillSkillKind {
    /// Deterministic tray slot order (`0..=7`, grouped Motion -> Harmony -> Cataclysm; **UNVERIFIED**).
    pub const fn slot_order(self) -> u8 {
        match self {
            Self::Accelerate => 0,
            Self::Fleet => 1,
            Self::Inertia => 2,
            Self::KineticReflection => 3,
            Self::Wreck => 4,
            Self::Elated => 5,
            Self::LifeTap => 6,
            Self::BlightPhoenix => 7,
        }
    }

    /// Display name for HUD buff tooltips and diagnostics.
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Accelerate => "Accelerate",
            Self::Fleet => "Fleet",
            Self::Inertia => "Inertia",
            Self::KineticReflection => "Kinetic Reflection",
            Self::Wreck => "Wreck",
            Self::Elated => "Elated",
            Self::LifeTap => "Life Tap",
            Self::BlightPhoenix => "Blight Phoenix",
        }
    }

    /// Compact 3-letter badge code for host stand-in icon chips (**UNVERIFIED**).
    pub const fn short_tag(self) -> &'static str {
        match self {
            Self::Accelerate => "ACC",
            Self::Fleet => "FLT",
            Self::Inertia => "INR",
            Self::KineticReflection => "KRF",
            Self::Wreck => "WRK",
            Self::Elated => "ELT",
            Self::LifeTap => "LTP",
            Self::BlightPhoenix => "BPH",
        }
    }

    /// Maya skill tree owning this buff (`"Motion"`, `"Harmony"`, or `"Cataclysm"`).
    pub const fn tree_name(self) -> &'static str {
        match self {
            Self::Accelerate | Self::Fleet | Self::Inertia | Self::KineticReflection => "Motion",
            Self::Wreck | Self::Elated | Self::LifeTap => "Harmony",
            Self::BlightPhoenix => "Cataclysm",
        }
    }

    /// True for kill-triggered buffs (`Inertia`, `KineticReflection`, `LifeTap`, `BlightPhoenix`).
    pub const fn is_kill_skill(self) -> bool {
        matches!(
            self,
            Self::Inertia | Self::KineticReflection | Self::LifeTap | Self::BlightPhoenix
        )
    }

    /// Accent color hex by Maya skill tree (**UNVERIFIED** host stand-in palette).
    pub const fn accent_color_hex(self) -> &'static str {
        match self {
            Self::Accelerate | Self::Fleet | Self::Inertia | Self::KineticReflection => "#4CD6FF",
            Self::Wreck | Self::Elated | Self::LifeTap => "#6CE884",
            Self::BlightPhoenix => "#FF8A38",
        }
    }
}

impl Ord for MayaKillSkillKind {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.slot_order().cmp(&other.slot_order())
    }
}

impl PartialOrd for MayaKillSkillKind {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One active Maya kill-skill or triggered buff timer (**UNVERIFIED** host model).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MayaKillSkillBuff {
    pub kind: MayaKillSkillKind,
    pub remaining_sec: f32,
    pub total_duration_sec: f32,
    pub stacks: u8,
}

impl MayaKillSkillBuff {
    /// Creates a new Maya buff timer; non-finite or non-positive durations sanitize cleanly on query.
    pub fn new(kind: MayaKillSkillKind, remaining_sec: f32, total_duration_sec: f32) -> Self {
        Self {
            kind,
            remaining_sec,
            total_duration_sec,
            stacks: 0,
        }
    }

    /// Attaches an optional numeric stack count (`0` hides the counter).
    pub fn with_stacks(mut self, stacks: u8) -> Self {
        self.stacks = stacks;
        self
    }

    /// Returns normalized remaining duration in `0.0..=1.0`, mapping NaN/Inf/non-positive values to `0.0`.
    pub fn normalized_remaining(&self) -> f32 {
        if !self.remaining_sec.is_finite()
            || !self.total_duration_sec.is_finite()
            || self.remaining_sec <= 0.0
            || self.total_duration_sec <= 0.0
        {
            return 0.0;
        }
        sanitize_unit_frac(self.remaining_sec / self.total_duration_sec)
    }

    /// True while [`Self::normalized_remaining`] is strictly positive.
    pub fn is_active(&self) -> bool {
        self.normalized_remaining() > 0.0
    }

    /// Converts this Maya buff into a [`HudSkillBuffSlot`] ready for [`Bl2HudState::active_buffs`].
    pub fn to_hud_buff_slot(&self) -> HudSkillBuffSlot {
        HudSkillBuffSlot::new(
            self.kind.display_name(),
            self.normalized_remaining(),
            self.stacks,
            false,
        )
    }
}

/// Deduplicates, filters expired/NaN entries, orders deterministically by [`MayaKillSkillKind::slot_order`],
/// and caps Maya buffs to [`MAX_HUD_SKILL_BUFF_SLOTS`] (`5`) ready for `Bl2HudDriver` (**UNVERIFIED**).
pub fn format_maya_buff_slots(entries: &[MayaKillSkillBuff]) -> Vec<HudSkillBuffSlot> {
    let mut by_kind: BTreeMap<MayaKillSkillKind, MayaKillSkillBuff> = BTreeMap::new();
    for entry in entries {
        let frac = entry.normalized_remaining();
        if frac <= 0.0 {
            continue;
        }
        by_kind
            .entry(entry.kind)
            .and_modify(|existing| {
                if frac > existing.normalized_remaining()
                    || (frac == existing.normalized_remaining() && entry.stacks > existing.stacks)
                {
                    *existing = *entry;
                }
            })
            .or_insert(*entry);
    }
    by_kind
        .values()
        .take(MAX_HUD_SKILL_BUFF_SLOTS)
        .map(MayaKillSkillBuff::to_hud_buff_slot)
        .collect()
}

/// Stateful timer tracker for Maya's active kill-skills and triggered buffs (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MayaKillSkillTracker {
    active: BTreeMap<MayaKillSkillKind, MayaKillSkillBuff>,
}

impl MayaKillSkillTracker {
    pub fn new() -> Self {
        Self::default()
    }

    /// Activates or refreshes `kind` for `duration_sec` seconds. Ignores non-finite or non-positive durations.
    pub fn activate(&mut self, kind: MayaKillSkillKind, duration_sec: f32, stacks: u8) {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        self.active
            .insert(kind, MayaKillSkillBuff::new(kind, duration_sec, duration_sec).with_stacks(stacks));
    }

    /// Clears a single buff (for example when Phaselock ends or shield regenerates for `Fleet`).
    pub fn clear_kind(&mut self, kind: MayaKillSkillKind) {
        self.active.remove(&kind);
    }

    /// Clears all tracked Maya buffs.
    pub fn clear_all(&mut self) {
        self.active.clear();
    }

    /// Advances all active buff timers by `dt_sec` (ignores non-finite or non-positive `dt_sec`)
    /// and evicts expired entries.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        self.active.retain(|_, buff| {
            buff.remaining_sec -= dt_sec;
            buff.is_active()
        });
    }

    /// Active buffs in deterministic [`MayaKillSkillKind::slot_order`] order.
    pub fn active_entries(&self) -> Vec<MayaKillSkillBuff> {
        self.active.values().copied().collect()
    }

    /// Exports up to [`MAX_HUD_SKILL_BUFF_SLOTS`] (`5`) [`HudSkillBuffSlot`] entries for [`Bl2HudState`].
    pub fn to_hud_buff_slots(&self) -> Vec<HudSkillBuffSlot> {
        self.active
            .values()
            .filter(|b| b.is_active())
            .take(MAX_HUD_SKILL_BUFF_SLOTS)
            .map(MayaKillSkillBuff::to_hud_buff_slot)
            .collect()
    }
}

/// Elemental DoT / debuff status badges displayed alongside the target enemy health bar (`p1.ring`;
/// **UNVERIFIED** host priority & palette).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum EnemyElementalStatusKind {
    Slagged,
    Burning,
    Electrocuted,
    Corroding,
}

impl EnemyElementalStatusKind {
    /// Deterministic display priority when multiple elemental statuses are active simultaneously
    /// (`0` = highest: `Slagged` > `Corroding` > `Electrocuted` > `Burning`; **UNVERIFIED**).
    pub const fn priority_rank(self) -> u8 {
        match self {
            Self::Slagged => 0,
            Self::Corroding => 1,
            Self::Electrocuted => 2,
            Self::Burning => 3,
        }
    }

    /// Uppercase badge text rendered next to the enemy nameplate (**UNVERIFIED**).
    pub const fn badge_label(self) -> &'static str {
        match self {
            Self::Slagged => "SLAGGED",
            Self::Burning => "BURNING",
            Self::Electrocuted => "ELECTROCUTED",
            Self::Corroding => "CORRODING",
        }
    }

    /// Compact 3-letter badge code for tight multi-status layouts (**UNVERIFIED**).
    pub const fn short_code(self) -> &'static str {
        match self {
            Self::Slagged => "SLG",
            Self::Burning => "FIR",
            Self::Electrocuted => "SHK",
            Self::Corroding => "COR",
        }
    }

    /// Display hex color for `$WillowCompact` HTML badges (**UNVERIFIED** host stand-in).
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Slagged => "#BC56FF",
            Self::Corroding => "#6CEE42",
            Self::Electrocuted => "#58CEFF",
            Self::Burning => "#FF7624",
        }
    }

    /// Linear/sRGB 8-bit RGBA badge color (**UNVERIFIED** host stand-in).
    pub const fn color_srgb(self) -> [u8; 4] {
        match self {
            Self::Slagged => [188, 86, 255, 255],
            Self::Corroding => [108, 238, 66, 255],
            Self::Electrocuted => [88, 206, 255, 255],
            Self::Burning => [255, 118, 36, 255],
        }
    }
}

impl Ord for EnemyElementalStatusKind {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.priority_rank().cmp(&other.priority_rank())
    }
}

impl PartialOrd for EnemyElementalStatusKind {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One active elemental status badge on a targeted enemy (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnemyElementalStatusBadge {
    pub kind: EnemyElementalStatusKind,
    /// Normalized remaining duration in `0.0..=1.0` (sanitized NaN/Inf-safe).
    pub remaining_frac: f32,
}

impl EnemyElementalStatusBadge {
    pub fn new(kind: EnemyElementalStatusKind, remaining_frac: f32) -> Self {
        Self {
            kind,
            remaining_frac: sanitize_unit_frac(remaining_frac),
        }
    }

    pub fn is_active(&self) -> bool {
        sanitize_unit_frac(self.remaining_frac) > 0.0
    }
}

/// Deduplicates, filters inactive/NaN badges, and sorts active enemy elemental statuses by
/// [`EnemyElementalStatusKind::priority_rank`] (`Slagged` > `Corroding` > `Electrocuted` > `Burning`;
/// **UNVERIFIED**).
pub fn ordered_enemy_elemental_badges(
    badges: &[EnemyElementalStatusBadge],
) -> Vec<EnemyElementalStatusBadge> {
    let mut by_kind: BTreeMap<EnemyElementalStatusKind, f32> = BTreeMap::new();
    for b in badges {
        let frac = sanitize_unit_frac(b.remaining_frac);
        if frac <= 0.0 {
            continue;
        }
        by_kind
            .entry(b.kind)
            .and_modify(|cur| {
                if frac > *cur {
                    *cur = frac;
                }
            })
            .or_insert(frac);
    }
    by_kind
        .into_iter()
        .map(|(kind, remaining_frac)| EnemyElementalStatusBadge {
            kind,
            remaining_frac,
        })
        .collect()
}

/// Returns the highest-priority active elemental status badge for the enemy health bar, if any
/// (**UNVERIFIED**).
pub fn primary_enemy_elemental_badge(
    badges: &[EnemyElementalStatusBadge],
) -> Option<EnemyElementalStatusBadge> {
    ordered_enemy_elemental_badges(badges).into_iter().next()
}

/// Formats active enemy elemental status badges into an escaped `$WillowCompact` HTML strip ordered
/// by [`EnemyElementalStatusKind::priority_rank`], or `None` when no status is active (**UNVERIFIED**).
pub fn format_enemy_elemental_badge_html(
    badges: &[EnemyElementalStatusBadge],
) -> Option<String> {
    let ordered = ordered_enemy_elemental_badges(badges);
    if ordered.is_empty() {
        return None;
    }
    let mut inner = String::new();
    for (idx, badge) in ordered.iter().enumerate() {
        if idx > 0 {
            inner.push_str("<font face=\"$WillowCompact\" size=\"14\" color=\"#DFFBFF\"> | </font>");
        }
        let _ = write!(
            inner,
            "<font face=\"$WillowCompact\" size=\"14\" color=\"{}\">{}</font>",
            badge.kind.color_hex(),
            escape_card_html(badge.kind.badge_label()),
        );
    }
    Some(format!("<p align=\"center\">{inner}</p>"))
}

/// Toast notification category for [`HudToastQueue`] (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HudToastKind {
    LevelUp,
    BadassRank,
    AreaDiscovery,
    ChallengeCompleted,
    EridiumPickup,
}

impl HudToastKind {
    /// Deterministic display priority (`0` = highest: `LevelUp` > `BadassRank` > `AreaDiscovery` >
    /// `ChallengeCompleted` > `EridiumPickup`; **UNVERIFIED**).
    pub const fn priority_rank(self) -> u8 {
        match self {
            Self::LevelUp => 0,
            Self::BadassRank => 1,
            Self::AreaDiscovery => 2,
            Self::ChallengeCompleted => 3,
            Self::EridiumPickup => 4,
        }
    }

    /// Own-words default toast header (**UNVERIFIED**).
    pub const fn default_header(self) -> &'static str {
        match self {
            Self::LevelUp => "LEVEL UP!",
            Self::BadassRank => "BADASS RANK UP",
            Self::AreaDiscovery => "AREA DISCOVERED",
            Self::ChallengeCompleted => "CHALLENGE COMPLETED",
            Self::EridiumPickup => "ERIDIUM",
        }
    }

    /// Default display duration in seconds (**UNVERIFIED**).
    pub const fn default_duration_sec(self) -> f32 {
        match self {
            Self::LevelUp => 4.0,
            Self::BadassRank => 3.8,
            Self::AreaDiscovery => 3.5,
            Self::ChallengeCompleted => 3.5,
            Self::EridiumPickup => 2.2,
        }
    }

    /// Default trailing fade-out window in seconds (**UNVERIFIED**).
    pub const fn default_fade_out_sec(self) -> f32 {
        match self {
            Self::LevelUp | Self::BadassRank | Self::AreaDiscovery | Self::ChallengeCompleted => {
                0.45
            }
            Self::EridiumPickup => 0.35,
        }
    }

    /// Accent color hex for toast header styling (**UNVERIFIED**).
    pub const fn accent_color_hex(self) -> &'static str {
        match self {
            Self::LevelUp => "#FFD84D",
            Self::BadassRank => "#66E3FF",
            Self::AreaDiscovery => "#8CE8FF",
            Self::ChallengeCompleted => "#78F08A",
            Self::EridiumPickup => "#C05CFF",
        }
    }
}

impl Ord for HudToastKind {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.priority_rank().cmp(&other.priority_rank())
    }
}

impl PartialOrd for HudToastKind {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// One queued or active HUD toast notification managed by [`HudToastQueue`] (**UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct HudToastItem {
    pub id: u64,
    pub kind: HudToastKind,
    pub title: String,
    pub detail: Option<String>,
    pub duration_sec: f32,
    pub fade_out_sec: f32,
    pub elapsed_sec: f32,
}

impl HudToastItem {
    /// Remaining display time in seconds (`>= 0.0`, NaN-safe).
    pub fn remaining_sec(&self) -> f32 {
        if !self.duration_sec.is_finite() || !self.elapsed_sec.is_finite() {
            return 0.0;
        }
        (self.duration_sec - self.elapsed_sec).max(0.0)
    }

    /// True once `elapsed_sec >= duration_sec` (or on non-finite timers).
    pub fn is_expired(&self) -> bool {
        self.remaining_sec() <= 0.0
    }

    /// Normalized opacity in `0.0..=1.0`, holding `1.0` until the trailing `fade_out_sec` window
    /// and ramping smoothly to `0.0` at expiry (NaN-safe).
    pub fn alpha(&self) -> f32 {
        let rem = self.remaining_sec();
        if rem <= 0.0 {
            return 0.0;
        }
        if !self.fade_out_sec.is_finite() || self.fade_out_sec <= 0.0 {
            return 1.0;
        }
        if rem >= self.fade_out_sec {
            1.0
        } else {
            sanitize_unit_frac(rem / self.fade_out_sec)
        }
    }

    /// Plain text summary suitable for [`Bl2HudState::status_toast`] or host diagnostics.
    pub fn format_plain_text(&self) -> String {
        match self.detail.as_deref() {
            Some(detail) if !detail.is_empty() => format!("{} - {}", self.title, detail),
            _ => self.title.clone(),
        }
    }

    /// Escaped `$WillowCompact` HTML markup for HUD toast rendering (**UNVERIFIED**).
    pub fn format_html(&self) -> String {
        let header = format!(
            "<font face=\"$WillowCompact\" size=\"20\" color=\"{}\">{}</font>",
            self.kind.accent_color_hex(),
            escape_card_html(&self.title),
        );
        match self.detail.as_deref() {
            Some(detail) if !detail.is_empty() => format!(
                "<p align=\"center\">{header}<br/><font face=\"$WillowBody\" size=\"15\" color=\"#EFFBFF\">{}</font></p>",
                escape_card_html(detail),
            ),
            _ => format!("<p align=\"center\">{header}</p>"),
        }
    }
}

/// Bounded FIFO/priority toast queue for Eridium pickups, Area Discovery, Challenge Completed, and
/// Level-Up banners with deterministic fade-out timing (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct HudToastQueue {
    capacity: usize,
    next_id: u64,
    active: Option<HudToastItem>,
    pending: Vec<HudToastItem>,
}

impl Default for HudToastQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl HudToastQueue {
    /// Creates a toast queue with [`DEFAULT_HUD_TOAST_QUEUE_CAPACITY`] (`8`).
    pub fn new() -> Self {
        Self::with_capacity(DEFAULT_HUD_TOAST_QUEUE_CAPACITY)
    }

    /// Creates a toast queue with bounded capacity clamped to `1..=MAX_HUD_TOAST_QUEUE_CAPACITY`.
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            capacity: capacity.clamp(1, MAX_HUD_TOAST_QUEUE_CAPACITY),
            next_id: 1,
            active: None,
            pending: Vec::new(),
        }
    }

    /// Maximum total items (active + queued) held by this queue.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Currently displaying toast, if any.
    pub fn active(&self) -> Option<&HudToastItem> {
        self.active.as_ref()
    }

    /// Number of waiting toasts behind the active toast.
    pub fn queued_len(&self) -> usize {
        self.pending.len()
    }

    /// Total number of toasts currently held (active + queued).
    pub fn total_len(&self) -> usize {
        usize::from(self.active.is_some()) + self.pending.len()
    }

    /// True when no active or queued toasts exist.
    pub fn is_empty(&self) -> bool {
        self.active.is_none() && self.pending.is_empty()
    }

    /// Clears both the active toast and all queued toasts.
    pub fn clear(&mut self) {
        self.active = None;
        self.pending.clear();
    }

    /// Enqueues a toast with category default timing. Returns `None` when `title` is blank.
    pub fn push(
        &mut self,
        kind: HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
    ) -> Option<u64> {
        self.push_with_timing(
            kind,
            title,
            detail,
            kind.default_duration_sec(),
            kind.default_fade_out_sec(),
        )
    }

    /// Enqueues a toast with explicit duration and trailing fade-out window (sanitized and clamped).
    /// When full, evicts the lowest-priority queued item (oldest on tie); if capacity is `1` and an
    /// active item already exists, a strictly higher-priority toast replaces it, otherwise the new
    /// lower/equal-priority item is dropped cleanly.
    pub fn push_with_timing(
        &mut self,
        kind: HudToastKind,
        title: impl Into<String>,
        detail: Option<String>,
        duration_sec: f32,
        fade_out_sec: f32,
    ) -> Option<u64> {
        let title_str = title.into();
        let trimmed_title = title_str.trim();
        if trimmed_title.is_empty() {
            return None;
        }
        let detail_clean = detail.and_then(|d| {
            let t = d.trim();
            (!t.is_empty()).then(|| t.to_string())
        });
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec.clamp(MIN_HUD_TOAST_DURATION_SEC, MAX_HUD_TOAST_DURATION_SEC)
        } else {
            kind.default_duration_sec()
        };
        let fade = if fade_out_sec.is_finite() && fade_out_sec >= 0.0 {
            fade_out_sec.min(dur)
        } else {
            kind.default_fade_out_sec().min(dur)
        };

        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let item = HudToastItem {
            id,
            kind,
            title: trimmed_title.to_string(),
            detail: detail_clean,
            duration_sec: dur,
            fade_out_sec: fade,
            elapsed_sec: 0.0,
        };

        if self.active.is_none() {
            self.active = Some(item);
            return Some(id);
        }

        if self.capacity == 1 {
            if let Some(cur) = self.active.as_ref()
                && item.kind.priority_rank() < cur.kind.priority_rank()
            {
                self.active = Some(item);
                return Some(id);
            }
            return None;
        }

        let max_pending = self.capacity.saturating_sub(1);
        if self.pending.len() >= max_pending {
            // Find the lowest-priority (highest priority_rank), oldest (smallest id) pending toast.
            let victim_idx = self
                .pending
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| {
                    a.kind
                        .priority_rank()
                        .cmp(&b.kind.priority_rank())
                        .then_with(|| b.id.cmp(&a.id))
                })
                .map(|(idx, _)| idx);
            if let Some(idx) = victim_idx {
                let victim_rank = self.pending[idx].kind.priority_rank();
                if item.kind.priority_rank() <= victim_rank {
                    self.pending.remove(idx);
                } else {
                    // Queue is full of strictly higher-priority notifications; drop incoming cleanly.
                    return None;
                }
            }
        }

        self.pending.push(item);
        // Keep pending sorted by (priority_rank ASC, id ASC) so promotion is deterministic.
        self.pending.sort_by(|a, b| {
            a.kind
                .priority_rank()
                .cmp(&b.kind.priority_rank())
                .then_with(|| a.id.cmp(&b.id))
        });
        Some(id)
    }

    /// Convenience helper for an Eridium pickup toast (returns `None` if `amount == 0`).
    pub fn push_eridium(&mut self, amount: u32) -> Option<u64> {
        if amount == 0 {
            return None;
        }
        self.push(
            HudToastKind::EridiumPickup,
            format!("+{amount} ERIDIUM"),
            None,
        )
    }

    /// Convenience helper for an Area Discovery toast.
    pub fn push_area_discovery(&mut self, area_name: &str) -> Option<u64> {
        let trimmed = area_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.push(
            HudToastKind::AreaDiscovery,
            HudToastKind::AreaDiscovery.default_header(),
            Some(trimmed.to_string()),
        )
    }

    /// Convenience helper for a Challenge Completed toast.
    pub fn push_challenge_completed(
        &mut self,
        challenge_name: &str,
        rank_detail: Option<&str>,
    ) -> Option<u64> {
        let trimmed = challenge_name.trim();
        if trimmed.is_empty() {
            return None;
        }
        let detail = match rank_detail.map(str::trim).filter(|s| !s.is_empty()) {
            Some(rank) => format!("{trimmed} ({rank})"),
            None => trimmed.to_string(),
        };
        self.push(
            HudToastKind::ChallengeCompleted,
            HudToastKind::ChallengeCompleted.default_header(),
            Some(detail),
        )
    }

    /// Convenience helper for a Level-Up toast.
    pub fn push_level_up(&mut self, new_level: u32) -> Option<u64> {
        let level = new_level.max(1);
        self.push(
            HudToastKind::LevelUp,
            HudToastKind::LevelUp.default_header(),
            Some(format!("LEVEL {level}")),
        )
    }

    /// Convenience helper for a Badass Rank popup toast (**UNVERIFIED**).
    pub fn push_badass_rank(&mut self, rank: u32, tokens: u32) -> Option<u64> {
        let detail = if tokens > 0 {
            format!("RANK {rank} (+{tokens} TOKEN{})", if tokens == 1 { "" } else { "S" })
        } else {
            format!("RANK {rank}")
        };
        self.push(
            HudToastKind::BadassRank,
            HudToastKind::BadassRank.default_header(),
            Some(detail),
        )
    }

    /// Advances the active toast timer by `dt_sec`, expiring completed toasts and promoting the
    /// next highest-priority pending toast. Ignores non-finite or non-positive `dt_sec`.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        if let Some(cur) = self.active.as_mut() {
            cur.elapsed_sec += dt_sec;
            if cur.is_expired() {
                self.active = None;
            }
        }
        if self.active.is_none() && !self.pending.is_empty() {
            self.active = Some(self.pending.remove(0));
        }
    }
}

// ------------------------------------------------------------------------------------------------ first-hour HUD polish helpers (UNVERIFIED)

/// Uniform viewport transform mapping the `1280x720` reference HUD stage onto any target display
/// resolution (`1280x720`, `1920x1080`, `2560x1440`, `3840x2160`, etc.) with strict
/// NaN/Inf/zero-division guards (**UNVERIFIED** host helper).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HudViewportLayout {
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub scale: f64,
    pub offset_x: f64,
    pub offset_y: f64,
    pub scaled_width: f64,
    pub scaled_height: f64,
}

impl HudViewportLayout {
    /// Projects a point in `1280x720` reference stage pixels into target viewport pixels.
    pub fn project_stage_to_viewport(&self, stage_x: f64, stage_y: f64) -> [f64; 2] {
        let sx = if stage_x.is_finite() { stage_x } else { HUD_STAGE_CX };
        let sy = if stage_y.is_finite() { stage_y } else { HUD_STAGE_CY };
        let x = self.offset_x + sx * self.scale;
        let y = self.offset_y + sy * self.scale;
        [
            if x.is_finite() { x } else { 0.0 },
            if y.is_finite() { y } else { 0.0 },
        ]
    }
}

/// Computes a safe uniform `1280x720` -> `(viewport_w, viewport_h)` HUD layout. Non-finite or
/// non-positive dimensions fall back to the `1280x720` reference stage.
pub fn compute_hud_viewport_layout(viewport_w: f64, viewport_h: f64) -> HudViewportLayout {
    let w = if viewport_w.is_finite() && viewport_w > 0.0 {
        viewport_w
    } else {
        HUD_STAGE_WIDTH
    };
    let h = if viewport_h.is_finite() && viewport_h > 0.0 {
        viewport_h
    } else {
        HUD_STAGE_HEIGHT
    };
    let scale = (w / HUD_STAGE_WIDTH).min(h / HUD_STAGE_HEIGHT);
    let scaled_width = HUD_STAGE_WIDTH * scale;
    let scaled_height = HUD_STAGE_HEIGHT * scale;
    HudViewportLayout {
        viewport_width: w,
        viewport_height: h,
        scale,
        offset_x: (w - scaled_width) * 0.5,
        offset_y: (h - scaled_height) * 0.5,
        scaled_width,
        scaled_height,
    }
}

/// Returns a smooth `0.0..=1.0` pulsing intensity for the critical-health warning overlay when
/// alive and at or below [`HUD_CRITICAL_HEALTH_FRAC`] (`<= 25%`; **UNVERIFIED**).
pub fn low_health_warning_pulse(health: f32, max_health: f32, time_sec: f32) -> f32 {
    if !is_critical_health(health, max_health) {
        return 0.0;
    }
    let t = if time_sec.is_finite() { time_sec } else { 0.0 };
    let wave = (0.5 + 0.5 * ow_core::num::sin_f64(f64::from(t) * 6.0)) as f32;
    sanitize_unit_frac(0.35 + 0.65 * wave)
}

/// Returns a smooth `0.0..=1.0` pulsing intensity for the shield-depleted warning overlay when
/// `max_shield > 0` and current `shield <= 0` (**UNVERIFIED**).
pub fn shield_depleted_warning_pulse(shield: f32, max_shield: f32, time_sec: f32) -> f32 {
    if !max_shield.is_finite() || max_shield <= 0.0 || !shield.is_finite() || shield > 0.0 {
        return 0.0;
    }
    let t = if time_sec.is_finite() { time_sec } else { 0.0 };
    let wave = (0.5 + 0.5 * ow_core::num::sin_f64(f64::from(t) * 4.5)) as f32;
    sanitize_unit_frac(0.25 + 0.55 * wave)
}

/// Maximum simultaneous directional damage arcs tracked by [`DirectionalDamageArcState`].
pub const MAX_DIRECTIONAL_DAMAGE_ARCS: usize = 8;

/// One decaying directional incoming-damage arc centered on the reticle (**UNVERIFIED**).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DirectionalDamageArc {
    /// Relative hit direction in degrees (`0` = front, `90` = right, `180` = rear, `270` = left).
    pub angle_deg: f32,
    /// Initial normalized hit severity in `0.0..=1.0`.
    pub intensity: f32,
    pub age_sec: f32,
    pub lifetime_sec: f32,
}

impl DirectionalDamageArc {
    /// Current faded opacity in `0.0..=1.0` (NaN-safe).
    pub fn alpha(&self) -> f32 {
        if !self.lifetime_sec.is_finite()
            || self.lifetime_sec <= 0.0
            || !self.age_sec.is_finite()
            || self.age_sec >= self.lifetime_sec
        {
            return 0.0;
        }
        let life_frac = sanitize_unit_frac(1.0 - (self.age_sec / self.lifetime_sec));
        sanitize_unit_frac(self.intensity) * life_frac
    }

    /// True once the arc has fully decayed or holds non-finite timing.
    pub fn is_expired(&self) -> bool {
        self.alpha() <= 0.0
    }
}

/// Bounded queue of decaying directional damage arcs (**UNVERIFIED** host helper).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DirectionalDamageArcState {
    arcs: Vec<DirectionalDamageArc>,
}

impl DirectionalDamageArcState {
    pub fn new() -> Self {
        Self { arcs: Vec::new() }
    }

    pub fn active(&self) -> &[DirectionalDamageArc] {
        &self.arcs
    }

    /// Records a directional hit arc with safe angle normalization and intensity/lifetime clamping.
    pub fn push_hit(&mut self, angle_deg: f32, intensity: f32, lifetime_sec: f32) {
        let angle = if angle_deg.is_finite() {
            angle_deg.rem_euclid(360.0)
        } else {
            0.0
        };
        let clamped_intensity = sanitize_unit_frac(intensity);
        if clamped_intensity <= 0.0 {
            return;
        }
        let life = if lifetime_sec.is_finite() && lifetime_sec > 0.0 {
            lifetime_sec.clamp(0.1, 4.0)
        } else {
            0.85
        };
        if self.arcs.len() >= MAX_DIRECTIONAL_DAMAGE_ARCS {
            self.arcs.remove(0);
        }
        self.arcs.push(DirectionalDamageArc {
            angle_deg: angle,
            intensity: clamped_intensity,
            age_sec: 0.0,
            lifetime_sec: life,
        });
    }

    /// Advances all active arcs by `dt_sec` and prunes expired arcs.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        for arc in &mut self.arcs {
            arc.age_sec += dt_sec;
        }
        self.arcs.retain(|arc| !arc.is_expired());
    }
}

/// Elemental color category for floating damage numbers (**UNVERIFIED** host palette).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DamageNumberElement {
    Normal,
    Incendiary,
    Shock,
    Corrosive,
    Slag,
    Explosive,
}

impl DamageNumberElement {
    /// Hex tint matching BL2's floating combat text palette (**UNVERIFIED**).
    pub const fn color_hex(self) -> &'static str {
        match self {
            Self::Normal => "#FFFFFF",
            Self::Incendiary => "#FF6A1A",
            Self::Shock => "#38B6FF",
            Self::Corrosive => "#5CFF47",
            Self::Slag => "#C05CFF",
            Self::Explosive => "#FFD84D",
        }
    }
}

/// Maximum simultaneous floating damage numbers tracked by [`FloatingDamageNumberFeed`].
pub const MAX_FLOATING_DAMAGE_NUMBERS: usize = 24;

/// One rising/fading floating combat damage readout (**UNVERIFIED**).
#[derive(Debug, Clone, PartialEq)]
pub struct FloatingDamageNumber {
    pub amount: u32,
    pub critical: bool,
    pub element: DamageNumberElement,
    pub stage_x: f64,
    pub stage_y: f64,
    pub age_sec: f32,
    pub lifetime_sec: f32,
}

impl FloatingDamageNumber {
    /// Display string including `"CRITICAL!"` marker for critical hits.
    pub fn label(&self) -> String {
        if self.critical {
            format!("{} CRITICAL!", self.amount)
        } else {
            self.amount.to_string()
        }
    }

    /// Hex color for this readout (critical normal hits shift warm yellow-gold; elemental hits keep
    /// their elemental hue).
    pub const fn color_hex(&self) -> &'static str {
        match (self.critical, self.element) {
            (true, DamageNumberElement::Normal) => "#FFE033",
            _ => self.element.color_hex(),
        }
    }

    /// Current upward-shifted stage position in `1280x720` coordinates (NaN-safe).
    pub fn current_stage_pos(&self) -> [f64; 2] {
        let base_x = if self.stage_x.is_finite() {
            self.stage_x
        } else {
            HUD_STAGE_CX
        };
        let base_y = if self.stage_y.is_finite() {
            self.stage_y
        } else {
            HUD_STAGE_CY
        };
        let progress = if self.lifetime_sec.is_finite() && self.lifetime_sec > 0.0 && self.age_sec.is_finite() {
            (f64::from(self.age_sec) / f64::from(self.lifetime_sec)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        [base_x, base_y - progress * 48.0]
    }

    /// Fading opacity in `0.0..=1.0` (NaN-safe).
    pub fn alpha(&self) -> f32 {
        if !self.lifetime_sec.is_finite()
            || self.lifetime_sec <= 0.0
            || !self.age_sec.is_finite()
            || self.age_sec >= self.lifetime_sec
        {
            return 0.0;
        }
        sanitize_unit_frac(1.0 - (self.age_sec / self.lifetime_sec))
    }

    /// True once expired or non-finite.
    pub fn is_expired(&self) -> bool {
        self.alpha() <= 0.0
    }
}

/// Bounded feed of rising/fading floating damage numbers (**UNVERIFIED** host helper).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FloatingDamageNumberFeed {
    entries: Vec<FloatingDamageNumber>,
}

impl FloatingDamageNumberFeed {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
        }
    }

    pub fn active(&self) -> &[FloatingDamageNumber] {
        &self.entries
    }

    /// Appends a damage readout, ignoring zero-damage hits and sanitizing non-finite coordinates.
    pub fn push(
        &mut self,
        amount: u32,
        critical: bool,
        element: DamageNumberElement,
        stage_x: f64,
        stage_y: f64,
        lifetime_sec: f32,
    ) {
        if amount == 0 {
            return;
        }
        let life = if lifetime_sec.is_finite() && lifetime_sec > 0.0 {
            lifetime_sec.clamp(0.15, 3.0)
        } else {
            0.9
        };
        if self.entries.len() >= MAX_FLOATING_DAMAGE_NUMBERS {
            self.entries.remove(0);
        }
        self.entries.push(FloatingDamageNumber {
            amount,
            critical,
            element,
            stage_x: if stage_x.is_finite() { stage_x } else { HUD_STAGE_CX },
            stage_y: if stage_y.is_finite() { stage_y } else { HUD_STAGE_CY },
            age_sec: 0.0,
            lifetime_sec: life,
        });
    }

    /// Advances all active floating damage numbers by `dt_sec` and prunes expired ones.
    pub fn tick(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        for entry in &mut self.entries {
            entry.age_sec += dt_sec;
        }
        self.entries.retain(|entry| !entry.is_expired());
    }
}


#[cfg(test)]
pub(crate) fn build_synthetic_hud_swf_for_bootup_test() -> Vec<u8> {
    story_a1_hud_tests::build_p3_hud_swf()
}


#[cfg(test)]
mod sl2_down_hud_tests;
#[cfg(test)]
mod wf5_ground_loot_card_tests;
#[cfg(test)]
mod ui_parity_a_enemy_bar_tests;
#[cfg(test)]
mod story_a1_hud_tests;
#[cfg(test)]
mod l7_4_waypoint_and_reload_tests;
#[cfg(test)]
mod w2_killskill_badges_toasts_tests;
