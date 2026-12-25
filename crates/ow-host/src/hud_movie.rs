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
/// (`x = 110..1170`, centered at `640`, matching live `ref_angel_live.png`'s `x = 138..1135`
/// single-line subtitle span for a 92–95 character line; **UNVERIFIED** fitted host calibration).
pub const SUBTITLE_BOX_X: f64 = 110.0;
/// Width (`1280x720` stage px) of the native `$WillowBody` dialogue subtitle box (`x = 110..1170`).
pub const SUBTITLE_BOX_W: f64 = 1060.0;
/// Bottom-aligned anchor Y (`1280x720` stage px) for the native `$WillowBody` dialogue subtitle
/// block, calibrated against `ref_angel_live.png` (`white y = 537..561`, `black y = 535..563`;
/// `560.0 - 29.0 = 531.0` lands unbolded `$WillowBody` white glyphs at `y = 539..561`, well above
/// `HUD_XP_BAR_TOP_Y = 661.0`; **UNVERIFIED** fitted host calibration).
pub const SUBTITLE_BOTTOM_Y: f64 = 560.0;
/// Minimum top Y ceiling (`1280x720` stage px) for bottom-aligned multi-line subtitles, sitting
/// strictly below `p1.init`'s horizontal cyan progress bar (`<= 508.0`; **UNVERIFIED**).
pub const SUBTITLE_MIN_TOP_Y: f64 = 512.0;
/// Nominal 1-line `textHeight` (px) of unbolded `$WillowBody` at [`SUBTITLE_FONT_SIZE_PX`] used
/// when a synthetic headless SWF omits embedded font outlines (`textHeight == 0`; **UNVERIFIED**).
pub const SUBTITLE_SINGLE_LINE_HEIGHT_PX: f64 = 29.0;
/// Default 1-line top Y (`1280x720` stage px; `SUBTITLE_BOTTOM_Y - SUBTITLE_SINGLE_LINE_HEIGHT_PX`
/// = `531.0`, placing 1-line white glyphs at `y ~= 539..561` per `ref_angel_live.png`; **UNVERIFIED**).
pub const SUBTITLE_BOX_TOP_Y: f64 = SUBTITLE_BOTTOM_Y - SUBTITLE_SINGLE_LINE_HEIGHT_PX;
/// TextField height (`1280x720` stage px) providing headroom for up to 3 lines of unbolded
/// `$WillowBody` glyphs without vertical clipping (**UNVERIFIED**).
pub const SUBTITLE_BOX_H: f64 = 112.0;
/// Subtitle font size in points (unbolded `$WillowBody`; calibrated against `ref_angel_live.png`'s
/// `25 px` white glyph height and `998 px` 95-char single-line width; **UNVERIFIED**).
pub const SUBTITLE_FONT_SIZE_PX: u32 = 22;
/// Maximum visible lines per paginated subtitle segment (`<= 3` lines so captions stay strictly
/// above `Hud3dWarp` `y0 = 618.0` and the XP bar at `y = 661.0`).
pub const SUBTITLE_MAX_VISIBLE_LINES: usize = 3;
/// Maximum Ruffle-measured `textHeight` (px) for a single subtitle page at `size="22"`
/// (1 line `<= 32 px`, 3 lines `<= 92 px`; triggers re-pagination on line 4+; **UNVERIFIED**).
pub const SUBTITLE_MAX_TEXT_HEIGHT_PX: f64 = 92.0;
/// Conservative per-page character budget for up to 3 lines of unbolded `$WillowBody` inside
/// `SUBTITLE_BOX_W` (`1060 px`; **UNVERIFIED**).
pub const SUBTITLE_MAX_PAGE_CHARS: usize = 240;
/// Lower bound on character budget when live Ruffle font-metric tightening splits wide glyphs.
const SUBTITLE_MIN_PAGE_CHARS: usize = 48;
/// Bottom edge of `p1.init`'s horizontal cyan progress bar (`y = 497..508`; **UNVERIFIED**).
pub const P1_INIT_CYAN_BAR_BOTTOM_Y: f64 = 508.0;
/// Top edge of the bottom-center XP bar (`x = 440..573, y = 661..670`; **UNVERIFIED**).
pub const HUD_XP_BAR_TOP_Y: f64 = 661.0;

/// Computes the bottom-aligned Y coordinate (`1280x720` stage px) for a subtitle block of measured
/// `textHeight`, keeping 1-line subtitles at `ref_angel_live.png`'s band (`531.0`) while growing
/// upward cleanly below `p1.init` (`>= SUBTITLE_MIN_TOP_Y = 512.0`) and strictly above
/// `HUD_XP_BAR_TOP_Y = 661.0` (**UNVERIFIED** fitted host calibration).
pub fn subtitle_box_y_for_text_height(text_height_px: f64) -> f64 {
    let h = if text_height_px.is_finite() && text_height_px > 0.0 {
        text_height_px
    } else {
        SUBTITLE_SINGLE_LINE_HEIGHT_PX
    };
    (SUBTITLE_BOTTOM_Y - h)
        .min(HUD_XP_BAR_TOP_Y - h - 4.0)
        .max(SUBTITLE_MIN_TOP_Y)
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
        start = idx + 1;
    }
    false
}

fn contains_word_prefix(haystack: &str, prefix: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut start = 0;
    while let Some(rel) = haystack[start..].find(prefix) {
        let idx = start + rel;
        if idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() {
            return true;
        }
        start = idx + 1;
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
            if let (Some(hp), Some(max_hp)) = (h.health, h.max_health) {
                st.health = hp;
                st.max_health = max_hp.max(1.0);
            }
            match (h.shield, h.max_shield) {
                (Some(sh), Some(max_sh)) if max_sh > 0.0 => {
                    st.shield = Some(sh);
                    st.max_shield = Some(max_sh);
                }
                _ => {
                    st.shield = None;
                    st.max_shield = None;
                }
            }
            if let Some(lvl) = h.exp_level {
                st.level = u32::try_from(lvl.max(1)).unwrap_or(1);
            }
            if let Some(clip) = h.ammo_in_clip {
                st.ammo_in_clip = clip.max(0);
            }
            if let Some(cap) = h.ammo_clip_size {
                st.ammo_clip_size = cap.max(1);
            }
            st.reloading = h.reloading;
            st.down_phase = h.down_phase;
            st.bleedout_remaining = (h.bleedout_remaining / 12.0).clamp(0.0, 1.0);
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
                        .map(|rem| (rem / 5.0).clamp(0.0, 1.0))
                        .unwrap_or(1.0);
                    st.skill_active_remaining = Some(frac);
                    st.skill_cooldown_remaining = 1.0;
                } else if pl.on_cooldown {
                    st.skill_active_remaining = None;
                    let max_cd = pl.cooldown_max.unwrap_or(13.0).max(0.001);
                    let rem = pl.cooldown_remaining.unwrap_or(0.0);
                    st.skill_cooldown_remaining = (rem / max_cd).clamp(0.0, 1.0);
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
            st.ammo_reserve = Some((total - st.ammo_in_clip).max(0));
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
            Some((total - st.ammo_in_clip).max(0))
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
    world_discovery: Option<Option<AppliedWorldDiscovery>>,
    world_discovery_disp_base_height: Option<f64>,
    echo_caller: Option<Option<AppliedEchoCaller>>,
    mission_fanfare: Option<Option<AppliedMissionFanfare>>,
    hud_bootup: Option<AppliedHudBootup>,
    dialog_subtitle: Option<Option<(String, String)>>,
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
    avm_calls_total: u64,
}

impl Bl2HudDriver {
    /// Creates a new driver bound to a loaded `UI_HUD/HUD.swf` [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            layout_3d_applied: false,
            apply_3d_turn: true,
            use_gpu_hud_warp: false,
            post_boot_seconds: 0.0,
            p1_keys: BTreeSet::new(),
            last: AppliedHudCache::default(),
            skill_class_overlay: None,
            active_training: None,
            training_closing: false,
            active_cash_delta: None,
            cash_closing: false,
            desired_ground_loot_card: None,
            applied_ground_loot_card: None,
            desired_weapon_card: None,
            minimap_meta: None,
            minimap_extra_markers: None,
            minimap_movie_sent: None,
            minimap_fog_applied: false,
            minimap_fog_wait_ticks: 0,
            minimap_fog_states: BTreeMap::new(),
            minimap_scale_sent: false,
            minimap_attached_icons: BTreeSet::new(),
            last_minimap_pose: None,
            last_minimap_icons: BTreeMap::new(),
            played_init_frames: BTreeSet::new(),
            last_bootup_trigger_sec: None,
            active_bootup_playing: None,
            active_bootup_elapsed_sec: 0.0,
            bootup_saw_frame_gt_1: false,
            bootup_frame1_retried: false,
            bootup_auto_dismissed: None,
            inspected_init_instances: BTreeSet::new(),
            bootup_subclip_scan_due: false,
            active_subtitle: None,
            use_ring_transitions: false,
            ring_fade_remaining_sec: 0.0,
            ring_fading_out: false,
            reload_strings: HudReloadPromptStrings::default(),
            reload_prompt_reapply_ticks: 0,
            reload_prompt_check_due: false,
            mission_notifications_base_y: None,
            echo_active: false,
            echo_closing: false,
            echo_closing_remaining_sec: 0.0,
            angel_static_remaining_sec: 0.0,
            oneshot_anim_remaining_sec: 0.0,
            native_xp_remaining_sec: 0.0,
            native_xp_elapsed_sec: 0.0,
            native_xp_saw_playing: false,
            native_xp_stalled_retried: false,
            native_xp_total_frames: 0.0,
            world_discovery_elapsed: None,
            pending_mission_bkgd_widths: Vec::new(),
            mission_notifications_touched: false,
            use_screen_space_vog_overlay: true,
            ads_blend: 0.0,
            scoped_ads: false,
            sprinting: false,
            hip_crosshair_hidden: false,
            critical_health_warning_active: false,
            mission_tracker_unlocked: true,
            use_scaled_health_bootup: false,
            level_up_triggers_fired: 0,
            avm_calls_total: 0,
        }
    }

    /// Configures localized `p1.reload.desc` strings (`WillowMenu.int` `ToolTipsKB_Reload` /
    /// `ToolTipsKB_OutOfAmmo`) used when `p1.reload` enters `"reload"` or `"empty"`.
    pub fn set_reload_prompt_strings(&mut self, strings: HudReloadPromptStrings) {
        self.reload_strings = strings;
        self.last.reload_prompt = None;
    }

    /// Returns the currently configured localized `p1.reload.desc` prompt strings.
    pub fn reload_prompt_strings(&self) -> &HudReloadPromptStrings {
        &self.reload_strings
    }

    /// Attaches extracted per-level tactical map metadata so `p1.minimapEcho.minimap` renders
    /// BL2's native rotating tactical map SWF, landmarks, and objective icons.
    pub fn set_minimap_metadata(&mut self, meta: HudMinimapMetadata) {
        self.minimap_meta = Some(meta);
        self.minimap_movie_sent = None;
        self.minimap_fog_applied = false;
        self.minimap_fog_wait_ticks = 0;
        self.minimap_fog_states.clear();
        self.minimap_scale_sent = false;
        self.last_minimap_pose = None;
    }

    /// True when a valid per-level tactical map SWF URL has been attached to this HUD driver.
    pub fn has_minimap_metadata(&self) -> bool {
        self.minimap_meta
            .as_ref()
            .is_some_and(|m| !m.movie_url.trim().is_empty())
    }

    /// Sets or clears additive rich minimap markers (ground loot rarity dots, `±180 uu` elevation
    /// chevrons for enemies/NPCs/objectives/loot, and perimeter-clamped off-radar objective edge
    /// arrows) rendered onto persistent `p1.minimapEcho.minimap.__ow_mm_extra`
    /// (Lane WD-1, **UNVERIFIED** live).
    pub fn set_minimap_extra_markers(&mut self, extra: Option<&HudMinimapExtraMarkers>) {
        self.minimap_extra_markers = extra.cloned();
    }

    /// Returns the currently queued additive [`HudMinimapExtraMarkers`], if any.
    pub fn minimap_extra_markers(&self) -> Option<&HudMinimapExtraMarkers> {
        self.minimap_extra_markers.as_ref()
    }

    /// True while `p1.minimapEcho.minimap` has requested its tactical map SWF and is still
    /// waiting for `mapPlaceholder` to finish loading so fog-of-war blobs can be uncovered.
    pub fn needs_minimap_fog_tick(&self) -> bool {
        const MAX_MINIMAP_FOG_WAIT_TICKS: u8 = 60;
        self.minimap_movie_sent.is_some()
            && !self.minimap_fog_applied
            && self.minimap_fog_wait_ticks < MAX_MINIMAP_FOG_WAIT_TICKS
            && self
                .minimap_meta
                .as_ref()
                .is_some_and(|m| !m.fog_blobs.is_empty())
    }

    /// Underlying [`MovieHandle`] owned/driven by this HUD driver.
    pub fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_framesloaded >= _totalframes`, `_root` has entered `"16_9"`, and `p1._name == "p1"`.
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// True while the native Scaleform `$WillowCompact` boss intro title card (`_root.__ow_boss_card`)
    /// is actively displayed on top of the HUD movie (hiding `p1`).
    pub fn is_boss_intro_active(&self) -> bool {
        self.last.boss_card_active
    }

    /// Enables or disables smooth `p1.ring` `"go"` / `"fade"` timeline transitions (default `false`
    /// for backwards compatibility with immediate `"full"` / `"none"` snapshots; **UNVERIFIED** live).
    pub fn set_ring_transitions(&mut self, enabled: bool) {
        self.use_ring_transitions = enabled;
    }

    /// True while a multi-page dialogue subtitle has upcoming timed segments still awaiting display,
    /// keeping `WindowedUiLayer` at active HUD cadence until the final page is shown.
    pub fn has_active_subtitle_pagination(&self) -> bool {
        self.active_subtitle
            .as_ref()
            .is_some_and(ActiveSubtitlePagination::has_pending_pages)
    }

    /// Number of paginated segments for the currently active dialogue subtitle (`0` when hidden).
    pub fn active_subtitle_page_count(&self) -> usize {
        self.active_subtitle.as_ref().map_or(0, |s| s.pages.len())
    }

    /// Zero-based active page index for the currently displayed dialogue subtitle (`None` when hidden).
    pub fn active_subtitle_page_index(&self) -> Option<usize> {
        self.active_subtitle.as_ref().map(|s| s.active_page)
    }

    /// Clears the `PlayedInitFrames` deduplication set and `0.2 s` trigger cooldown on `p1.init`
    /// (for new sessions or level reloads; `docs/verification/NATIVE_HUD_BOOTUP.md:23-33`).
    pub fn reset_played_init_frames(&mut self) {
        self.played_init_frames.clear();
        self.last_bootup_trigger_sec = None;
        self.active_bootup_playing = None;
        self.active_bootup_elapsed_sec = 0.0;
        self.bootup_saw_frame_gt_1 = false;
        self.bootup_frame1_retried = false;
        self.bootup_auto_dismissed = None;
        self.inspected_init_instances.clear();
        self.bootup_subclip_scan_due = false;
    }

    /// True while any `p1.init` (or synthetic `p1.bootup`) HUD bootup sequence is actively playing.
    pub fn is_hud_bootup_playing(&self) -> bool {
        self.active_bootup_playing.is_some()
    }

    /// True while the primary `p1.init` `"health"` multi-stage ECHO bootup sequence is playing.
    pub fn is_health_bootup_playing(&self) -> bool {
        self.active_bootup_playing
            .is_some_and(|b| b.module == HudBootupModule::Health)
    }

    /// True while the `p1.init` `"objective"` mission-tracker bootup sequence is playing.
    pub fn is_objective_bootup_playing(&self) -> bool {
        self.active_bootup_playing
            .is_some_and(|b| b.module == HudBootupModule::Objective)
    }

    /// True while the critical-health red warning triangle (`<= 25%` HP) is actively lit on a
    /// booted HUD (**UNVERIFIED** native threshold).
    pub fn is_critical_health_warning_active(&self) -> bool {
        self.critical_health_warning_active
    }

    /// Gates whether the top-right mission tracker (`p1.MissionNotifications`) is unlocked for
    /// display after HUD bootup completes (defaults to `true` for backwards compatibility).
    /// Setting `false` during pre-mission opening suppresses quest tracker clutter beneath the
    /// minimap matching `ref_01.png` and `ref_angel_live.png` (**UNVERIFIED** live).
    pub fn set_mission_tracker_unlocked(&mut self, unlocked: bool) {
        self.mission_tracker_unlocked = unlocked;
    }

    /// Returns the total number of native `p1.levelup` (`LEVEL UP!`) SWF animations triggered.
    pub fn level_up_triggers_fired(&self) -> u64 {
        self.level_up_triggers_fired
    }

    /// Enables or disables 30 fps (`1.25x`) rate-scaled `p1.init` `"health"` playback aligned
    /// with Act 2 end (`12.39 s` instead of `15.35 s` at 24 fps). Callers enabling this MUST
    /// advance `RuffleMoviePlayer` with [`Self::effective_swf_advance_dt`].
    pub fn set_use_scaled_health_bootup(&mut self, enabled: bool) {
        self.use_scaled_health_bootup = enabled;
    }

    /// Returns whether 30 fps (`1.25x`) rate-scaled `p1.init` `"health"` playback is enabled.
    pub fn uses_scaled_health_bootup(&self) -> bool {
        self.use_scaled_health_bootup
    }

    /// Returns the effective SWF timeline delta (seconds) to pass to `RuffleMoviePlayer::advance`:
    /// when [`Self::uses_scaled_health_bootup`] is `true` and `p1.init` `"health"` is playing,
    /// scales by [`HUD_BOOTUP_HEALTH_SWF_RATE_SCALE`] (`30/24 = 1.25x`) so F2..F368 finishes in
    /// `~12.27..12.39 s` aligned with Act 2 end (`27.19 s`); otherwise returns `delta_seconds`.
    pub fn effective_swf_advance_dt(&self, delta_seconds: f32) -> f32 {
        if !delta_seconds.is_finite() || delta_seconds <= 0.0 {
            return 0.0;
        }
        if self.use_scaled_health_bootup && self.is_health_bootup_playing() {
            delta_seconds * HUD_BOOTUP_HEALTH_SWF_RATE_SCALE
        } else {
            delta_seconds
        }
    }

    /// Returns whether the top-right mission tracker is unlocked for display once HUD bootup is ready.
    pub fn is_mission_tracker_unlocked(&self) -> bool {
        self.mission_tracker_unlocked
    }

    /// True while `p1.minimapEcho.echo` is finishing its 6-frame `"out"` close animation (`0.25 s`).
    pub fn is_echo_closing(&self) -> bool {
        self.echo_closing
    }

    /// True while Angel's brief entry static interference pulse on `p1.minimapEcho.echo` is active
    /// (**UNVERIFIED** host clean-room stand-in).
    pub fn is_angel_entry_static_active(&self) -> bool {
        self.angel_static_remaining_sec > 0.0
    }

    /// True while any driver-owned transient Flash timeline animation is still settling
    /// (Angel entry static, `p1.ring` fade-out, critical-health warning triangle `Sprite 628`,
    /// one-shot `p1.xpbar.flash` / `p1.health.flash` / `p1.levelup` / `p1.hit*` / `p1.secondwind`
    /// / `p1.shielddown`, training/cash close, or mission backdrop width reconciliation;
    /// **UNVERIFIED** host calibration).
    pub fn has_active_transient_animation(&self) -> bool {
        self.angel_static_remaining_sec > 0.0
            || self.oneshot_anim_remaining_sec > 0.0
            || self.native_xp_remaining_sec > 0.0
            || self.critical_health_warning_active
            || (self.ring_fading_out && self.ring_fade_remaining_sec > 0.0)
            || self.training_closing
            || self.cash_closing
            || !self.pending_mission_bkgd_widths.is_empty()
    }

    /// True once the Scaleform 3D cluster-turn 2D approximation (`hud3d.js`) has been applied to `p1`.
    pub fn is_3d_turn_applied(&self) -> bool {
        self.layout_3d_applied
    }

    /// Enables or disables the 2D 3D-cluster-turn approximation (`true` by default).
    pub fn set_apply_3d_turn(&mut self, enabled: bool) {
        self.apply_3d_turn = enabled;
    }

    /// Enables or disables GPU perspective-warp mode ([`crate::ui::Hud3dWarp`]; default `false`
    /// so headless and legacy 2D affine callers keep exact backwards compatibility; lane
    /// UI-PARITY-WIRE, AI-assisted (Antigravity / Gemini 4 Neon)).
    ///
    /// When enabled, [`Self::apply_hud_3d_turn`] follows `tools/hud_overlay/hud_warp.js`'s
    /// flat-canvas contract: it scales `p1` by [`HUD_3D_SCALE`] (`1.095`, **UNVERIFIED**) about
    /// `(HUD_STAGE_CX, HUD_STAGE_CY)` and skips the 2D affine `project_turned_clip` shrink/reposition
    /// on individual turned child clips, letting the GPU homography shader perform the true 3D
    /// `_yrotation` warp without double-transforming the HUD.
    pub fn set_gpu_hud_warp(&mut self, enabled: bool) {
        self.use_gpu_hud_warp = enabled;
    }

    /// True when [`Self::apply_hud_3d_turn`] leaves turned child clips flat inside `p1` for GPU
    /// perspective warping ([`crate::ui::Hud3dWarp`]).
    pub fn gpu_hud_warp(&self) -> bool {
        self.use_gpu_hud_warp
    }

    /// Controls whether Voice-of-God callers (`Angel` / `Lilith`) are rendered by the screen-space
    /// `Part_VoG_Echo` translucent hologram (`AngelVogPass`) rather than the right-hand Scaleform
    /// ECHO box (`p1.minimapEcho.echo` / legacy procedural `__ow_angel_holo`).
    ///
    /// Defaults to `true`, matching live `ORACLE-LIVE-1` (`angel_vog.json`, `ref_angel_live.png`):
    /// while Angel speaks via `Part_VoG_Echo`, `p1.minimapEcho.echo` stays idle on Frame 1 with
    /// empty `name.text` and zero procedural vector face. Set `false` only to opt back into the
    /// legacy procedural stand-in.
    pub fn set_use_screen_space_vog_overlay(&mut self, enabled: bool) {
        self.use_screen_space_vog_overlay = enabled;
    }

    /// Returns whether screen-space `Part_VoG_Echo` suppression is enabled for VoG callers
    /// (`Angel` / `Lilith`). Defaults to `true`.
    pub fn use_screen_space_vog_overlay(&self) -> bool {
        self.use_screen_space_vog_overlay
    }

    /// Updates ADS blend (`0.0..=1.0`), scoped-optic flag, and sprint flag controlling
    /// `p1.crosshairs.outer._visible` while `p1.crosshairs._visible` stays `true`
    /// (confirmed live in `ORACLE-LIVE-1` `weapon_ads_rig.json` & `ref_pistol_hip.png` vs
    /// `ref_pistol_ads.png`: hipfire -> `outer._visible = true`, ADS / sprint -> `false`).
    pub fn set_ads_crosshair_state(&mut self, ads_blend: f32, scoped: bool, sprinting: bool) {
        self.ads_blend = sanitize_unit_frac(ads_blend);
        self.scoped_ads = scoped;
        self.sprinting = sprinting;
    }

    /// Explicit override hiding `p1.crosshairs.outer._visible` (e.g. from host `hide_hip_crosshair`
    /// while aiming down sights or sprinting; live `ORACLE-LIVE-1` `weapon_ads_rig.json`).
    pub fn set_hip_crosshair_hidden(&mut self, hidden: bool) {
        self.hip_crosshair_hidden = hidden;
    }

    /// Returns `true` when `p1.crosshairs.outer._visible` should be hidden due to full ADS
    /// (`ads_blend >= HUD_ADS_CROSSHAIR_HIDE_THRESHOLD`), scoped zoom, sprinting, or explicit
    /// suppression (`set_hip_crosshair_hidden`).
    pub fn is_hip_crosshair_hidden(&self) -> bool {
        self.hip_crosshair_hidden
            || self.scoped_ads
            || self.sprinting
            || (self.ads_blend.is_finite() && self.ads_blend >= HUD_ADS_CROSSHAIR_HIDE_THRESHOLD)
    }

    /// Cumulative count of AVM1 bridge calls issued by this driver (for diagnostics and diff-skip tests).
    pub fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// Sets the 6-Vault-Hunter action-skill class, active-duration drain, kill-skill buff slots
    /// (capped at [`MAX_HUD_SKILL_BUFF_SLOTS`] = 5), and shield-breaking pulse overlay to push on
    /// the next [`Self::sync_state`] / [`Self::tick`] without requiring callers to modify
    /// [`Bl2HudState`] construction.
    pub fn apply_skill_class_state(&mut self, state: &Bl2HudSkillClassOverlay) {
        let buffs = state
            .active_buffs
            .iter()
            .take(MAX_HUD_SKILL_BUFF_SLOTS)
            .map(|b| HudSkillBuffSlot {
                label: b.label.clone(),
                remaining_frac: sanitize_unit_frac(b.remaining_frac),
                stacks: b.stacks,
                is_debuff: b.is_debuff,
            })
            .collect();
        self.skill_class_overlay = Some(Bl2HudSkillClassOverlay {
            class_icon: state.class_icon,
            action_skill_active_frac: state.action_skill_active_frac.map(sanitize_unit_frac),
            active_buffs: buffs,
            shield_breaking_pulse: state.shield_breaking_pulse,
        });
    }

    /// Clears any explicit [`Bl2HudSkillClassOverlay`] set via [`Self::apply_skill_class_state`],
    /// returning to reading class/skill/buff fields directly from [`Bl2HudState`].
    pub fn clear_skill_class_state(&mut self) {
        self.skill_class_overlay = None;
    }

    /// Returns the active [`HudVaultHunterIcon`] (from the pending overlay if set, else the last
    /// synced class icon, defaulting to [`HudVaultHunterIcon::Siren`]).
    pub fn class_icon(&self) -> HudVaultHunterIcon {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon
        } else {
            self.last.class_icon.unwrap_or(HudVaultHunterIcon::Siren)
        }
    }

    /// Returns the current `p1.character` frame index (`2..=6`) driven by this HUD driver.
    pub fn class_icon_frame(&self) -> u32 {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon.character_frame()
        } else {
            self.last.character_frame.unwrap_or(MAYA_CHARACTER_FRAME)
        }
    }

    /// Returns the number of active kill-skill / buff slots (`0..=5`) currently tracked by this driver.
    pub fn active_buff_count(&self) -> usize {
        if let Some(ref ov) = self.skill_class_overlay {
            ov.active_buffs.len().min(MAX_HUD_SKILL_BUFF_SLOTS)
        } else {
            self.last.buff_slots.iter().filter(|s| s.is_some()).count()
        }
    }

    /// Displays BL2's native left-side blue ECHO training text panel (`p1.training`, `AddTrainingText`
    /// path in `docs/verification/COMBAT_DOWN_RESPAWN.md`) for `duration_sec` seconds, then closes it
    /// cleanly via `"out"` once expired (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
    /// clip timing & background height padding).
    ///
    /// Passing a non-positive/non-finite duration or blank `title` + `body` clears any active panel.
    pub fn show_training_text(&mut self, title: &str, body: &str, duration_sec: f32) {
        let valid_dur = duration_sec.is_finite() && duration_sec > 0.0;
        if !valid_dur || (title.trim().is_empty() && body.trim().is_empty()) {
            if self.active_training.take().is_some() {
                self.training_closing = true;
            }
            return;
        }
        self.active_training = Some(ActiveTrainingText {
            title: title.to_string(),
            body: body.to_string(),
            remaining_sec: duration_sec.min(120.0),
            opened: false,
            text_pushed: false,
        });
        self.training_closing = false;
    }

    /// Returns `(title, body, remaining_sec)` while a native training text notice is active.
    pub fn active_training_text(&self) -> Option<(&str, &str, f32)> {
        self.active_training
            .as_ref()
            .map(|t| (t.title.as_str(), t.body.as_str(), t.remaining_sec))
    }

    /// Displays BL2's native HUD rolling cash counter (`p1.slotmachine.credits`) at `new_balance` and,
    /// when `delta < 0`, plays the bold red `-$<fee>` floating readout (`p1.moneyRemoval` label
    /// `"ganked"`, `p1.moneyRemoval.inner.moneyText`; `docs/verification/HUD_PARITY.md` line 34;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** display timeout).
    pub fn show_cash_delta(&mut self, new_balance: i32, delta: i32) {
        self.active_cash_delta = Some(ActiveCashDelta {
            new_balance: new_balance.clamp(0, MAX_DISPLAY_CREDITS),
            delta,
            remaining_sec: HUD_CASH_DELTA_DISPLAY_SECONDS,
            pushed: false,
        });
        self.cash_closing = false;
    }

    /// Returns `(new_balance, delta, remaining_sec)` while a native HUD cash-delta readout is active.
    pub fn active_cash_delta(&self) -> Option<(i32, i32, f32)> {
        self.active_cash_delta
            .as_ref()
            .map(|c| (c.new_balance, c.delta, c.remaining_sec))
    }

    /// Queues or clears the native BL2 Scaleform ground-loot comparison card (`p1.outerequip.equipcard` in
    /// `UI_HUD.HUD`, plus optional `p1.tools` prompt when `Bl2HudState::use_prompt` is unset) to be
    /// diff-pushed on the next [`Self::sync_state`] / [`Self::tick`] / [`Self::sync_after_advance`]
    /// (Lane WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live in-game).
    ///
    /// Inputs are sanitized and clamped (`rarity_color_rgb` to `0.0..=1.0`, `level_req` to `0..=99`,
    /// `value_credits` to `0..=99_999_999`, `stat_rows` capped at [`MAX_GROUND_LOOT_STAT_ROWS`] = 7).
    /// Passing `None` hides `p1.outerequip` (`"off"` + `_visible = false`) cleanly.
    pub fn sync_ground_loot_card(&mut self, card: Option<&HudGroundLootCardView>) {
        self.desired_ground_loot_card = card.map(HudGroundLootCardView::sanitized);
    }

    /// Returns the currently queued sanitized [`HudGroundLootCardView`], or `None` when hidden.
    pub fn active_ground_loot_card(&self) -> Option<&HudGroundLootCardView> {
        self.desired_ground_loot_card.as_ref()
    }

    /// Queues or clears the rich in-world `Weapon_Card` ground loot inspection popup rendered on
    /// persistent `_root.__ow_weapon_card` (title, rarity header, manufacturer, item type, level,
    /// cash value, up to 5 stat rows with green/red/neutral compare arrows, optional element/RGB,
    /// red flavor text, primary prompt, and `Hold [E] Equip` progress bar; Lane WD-1, **UNVERIFIED** live).
    ///
    /// Additive to [`Self::sync_ground_loot_card`] so existing callers and `HudSnapshot` initializers
    /// remain 100% backwards-compatible. Passing `None` hides `_root.__ow_weapon_card` cleanly.
    pub fn set_ground_loot_card(&mut self, card: Option<&GroundLootCardSnapshot>) {
        self.desired_weapon_card = card.map(GroundLootCardSnapshot::sanitized);
    }

    /// Returns the currently queued sanitized [`GroundLootCardSnapshot`], or `None` when hidden.
    pub fn ground_loot_card(&self) -> Option<&GroundLootCardSnapshot> {
        self.desired_weapon_card.as_ref()
    }

    /// Advances the HUD movie by `delta_seconds`, completes the boot sequence if needed, and diff-pushes
    /// `state` into `p1.*` clips. Returns `Ok(true)` once booted and synced, `Ok(false)` while still
    /// waiting for movie boot.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let swf_dt = self.effective_swf_advance_dt(delta_seconds);
        let _ = player.advance(self.movie, swf_dt)?;
        self.sync_after_advance(player, state, delta_seconds)
    }

    /// Completes the boot sequence if needed, diff-pushes `state` into `p1.*`, and applies the Scaleform
    /// 3D cluster turn once `HUD_3D_SETTLE_SECONDS` has elapsed (avoiding `p1.character`'s transient
    /// boot-in flare bounds). Used by [`crate::play::ui_layer::WindowedUiLayer`] after advancing the
    /// movie once so callbacks and timeline stepping are never duplicated.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player)?;
        }
        if !self.booted {
            return Ok(false);
        }
        if delta_seconds.is_finite() && delta_seconds > 0.0 {
            self.post_boot_seconds += delta_seconds;
            if self.active_bootup_playing.is_some() {
                self.active_bootup_elapsed_sec += delta_seconds;
                self.bootup_subclip_scan_due = true;
            }
            if self
                .last
                .reload_prompt
                .as_ref()
                .is_some_and(|(lbl, _)| *lbl != "none")
            {
                self.reload_prompt_check_due = true;
            }
            if let Some(sub) = self.active_subtitle.as_mut()
                && sub.pages.len() > 1
            {
                sub.elapsed_sec += delta_seconds;
            }
            if self.ring_fading_out && self.ring_fade_remaining_sec > 0.0 {
                self.ring_fade_remaining_sec =
                    (self.ring_fade_remaining_sec - delta_seconds).max(0.0);
            }
            if self.echo_closing && self.echo_closing_remaining_sec > 0.0 {
                self.echo_closing_remaining_sec =
                    (self.echo_closing_remaining_sec - delta_seconds).max(0.0);
            }
            if self.angel_static_remaining_sec > 0.0 {
                self.angel_static_remaining_sec =
                    (self.angel_static_remaining_sec - delta_seconds).max(0.0);
            }
            if self.oneshot_anim_remaining_sec > 0.0 {
                self.oneshot_anim_remaining_sec =
                    (self.oneshot_anim_remaining_sec - delta_seconds).max(0.0);
            }
            if self.native_xp_remaining_sec > 0.0 {
                self.native_xp_remaining_sec =
                    (self.native_xp_remaining_sec - delta_seconds).max(0.0);
                self.native_xp_elapsed_sec += delta_seconds;
            }
            if let Some(tr) = self.active_training.as_mut()
                && tr.opened
            {
                tr.remaining_sec = (tr.remaining_sec - delta_seconds).max(0.0);
                if tr.remaining_sec <= 0.0 {
                    self.active_training = None;
                    self.training_closing = true;
                }
            }
            if let Some(cd) = self.active_cash_delta.as_mut()
                && cd.pushed
            {
                cd.remaining_sec = (cd.remaining_sec - delta_seconds).max(0.0);
                if cd.remaining_sec <= 0.0 {
                    self.active_cash_delta = None;
                    self.cash_closing = true;
                }
            }
            if let Some((_, elapsed)) = self.world_discovery_elapsed.as_mut() {
                *elapsed += delta_seconds;
            }
        }
        let pending_bkgd = if delta_seconds.is_finite() && delta_seconds > 0.0 {
            std::mem::take(&mut self.pending_mission_bkgd_widths)
        } else {
            Vec::new()
        };
        self.mission_notifications_touched = false;
        self.sync_state(player, state)?;
        if !pending_bkgd.is_empty() && !self.mission_notifications_touched {
            self.reconcile_mission_bkgd_widths_after_advance(player, &pending_bkgd)?;
        }
        if self.apply_3d_turn
            && !self.layout_3d_applied
            && self.post_boot_seconds >= HUD_3D_SETTLE_SECONDS
        {
            self.apply_hud_3d_turn(player)?;
        }
        Ok(true)
    }

    /// Runs the boot check (`_framesloaded >= _totalframes`, jump root to `"none"` then `"16_9"`, wait
    /// for `p1._name == "p1"`, hide `bossModule` and unused coop/modal clips).
    pub fn try_boot(&mut self, player: &mut RuffleMoviePlayer) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if total <= 0.0 || loaded < total {
            return Ok(false);
        }
        let p1_name = self.get_string(player, "p1._name")?;
        if p1_name.as_deref() != Some("p1") {
            self.goto_and_stop_label(player, None, "none")?;
            self.goto_and_stop_label(player, None, "16_9")?;
            let p1_after = self.get_string(player, "p1._name")?;
            if p1_after.as_deref() != Some("p1") {
                return Ok(false);
            }
        }

        // Suppress unnamed `_root` sibling clips placed on `"16_9"` alongside `p1` (specifically
        // `UI_HUD/HUD.swf` Sprite `935` at `depth=664`, whose Frame 2 spawns 15 `Sprite 933` /
        // `Shape 930` `#081343` white-bordered digistruct particles calling Scaleform `tweenTo`
        // with `_z: 16000`; if `Tween` stalls or prewarm finishes under 0.3 s wall-clock, those
        // 15 dark boxes freeze permanently over the center crosshair). Stopping and hiding them
        // immediately on frame 1 prevents them from ever spawning or stalling.
        if let Ok(root_keys) = player.list_keys(self.movie, "_root") {
            self.avm_calls_total += 1;
            for key in root_keys {
                if key.starts_with("instance") && key != "p1" {
                    let _ = self.goto_and_stop_frame(player, Some(&key), 1);
                    let _ = self.set_bool(player, &format!("{key}._visible"), false);
                }
            }
        }

        // Cache direct child names of `p1` so we only touch clips that actually exist in the movie.
        let keys = player.list_keys(self.movie, "p1")?;
        self.avm_calls_total += 1;
        self.p1_keys = keys.into_iter().collect();

        for clip in BOOT_HIDDEN_CLIPS {
            if self.p1_keys.contains(*clip) {
                self.set_bool(player, &format!("p1.{clip}._visible"), false)?;
            }
        }
        // Hide native target enemy health bar (`p1.ring`) on boot until an enemy is aimed at or damaged.
        if self.p1_keys.contains("ring") {
            self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
            self.set_bool(player, "p1.ring._visible", false)?;
        }
        // Keep Chapter 1 HUD digistruct bootup (`p1.init` in real `UI_HUD/HUD.swf`, or `p1.bootup`
        // in synthetic clips) stopped and hidden during normal gameplay.
        if self.p1_keys.contains("init") {
            self.goto_and_stop_label(player, Some("p1.init"), "none")?;
            self.set_bool(player, "p1.init._visible", false)?;
        }
        if self.p1_keys.contains("bootup") {
            self.goto_and_stop_label(player, Some("p1.bootup"), "none")?;
            self.set_bool(player, "p1.bootup._visible", false)?;
        }
        // Keep native low-ammo / out-of-ammo prompt (`p1.reload`, Sprite 568) hidden on `"none"` at boot.
        if self.p1_keys.contains("reload") {
            self.goto_and_stop_label(player, Some("p1.reload"), "none")?;
            self.set_bool(player, "p1.reload._visible", false)?;
            self.set_string(player, "p1.reload.desc", "")?;
        }
        // Park native XP gain callout (`p1.xp`, Sprite 640, 38 frames) idle on `"stop"` at boot
        // (confirmed live in `ORACLE-LIVE-1` `glacial_world_truth.json` `xp_trace` row 0:
        // `p1.xp._currentframe = 1.0`, `p1.xp.xp._visible = false`).
        if self.p1_keys.contains("xp") {
            self.goto_and_stop_label(player, Some("p1.xp"), "stop")?;
            self.set_bool(player, "p1.xp.xp._visible", false)?;
            self.set_bool(player, "p1.xp._visible", false)?;
        }
        // Capture unshifted `p1.MissionNotifications._y` baseline on boot so ECHO caller overlap
        // clearance can shift down and restore cleanly (lane W4-ECHO-TRACKER-OVERLAP; UNVERIFIED live).
        if self.p1_keys.contains("MissionNotifications") {
            let base_y = self.get_number(player, "p1.MissionNotifications._y")?;
            if base_y.is_finite() {
                self.mission_notifications_base_y = Some(base_y);
            }
        }
        // Establish clean idle baselines for story HUD clips so default frames emit 0 extra AVM1 calls.
        self.last.world_discovery = Some(None);
        self.last.echo_caller = Some(None);
        self.last.mission_fanfare = Some(None);
        self.last.hud_bootup = Some(AppliedHudBootup::default());
        self.last.hud_booted = Some(true);
        self.last.character_visible = Some(true);
        self.last.p1_visible = Some(true);
        self.last.world_waypoint = Some(None);
        self.last.reload_prompt = Some(("none", String::new()));
        self.echo_active = false;
        self.echo_closing = false;
        self.echo_closing_remaining_sec = 0.0;
        self.world_discovery_elapsed = None;
        self.booted = true;
        Ok(true)
    }

    /// Diff-pushes `state` into the booted `UI_HUD.HUD` movie (`p1.*`). No-op until [`is_booted`] is true.
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
    ) -> Result<(), MovieError> {
        if !self.booted {
            return Ok(());
        }

        // 0. Native 2x supersampled `$WillowCompact` boss intro title card (`_root.__ow_boss_card`,
        //    depth `19_500`). While active, hides `p1` (matching BL2 `SeqAct_ToggleCinematicMode`)
        //    and hides dialogue subtitles, returning cleanly so gameplay HUD clips do not churn.
        self.sync_boss_intro_card(player, state.boss_intro_card.as_ref())?;
        if state.boss_intro_card.is_some() {
            self.sync_dialog_subtitle(player, None, None)?;
            self.sync_world_waypoint(player, None, false)?;
            self.sync_xp_popups(player, &[], false)?;
            self.sync_weapon_card_overlay(player, false)?;
            self.sync_minimap_extra_overlay(player, false, None)?;
            self.sync_reload_prompt(player, state, true)?;
            return Ok(());
        }

        // 0a. Poll active `p1.init` bootup completion BEFORE evaluating `health_bootup_in_flight`
        //     so the exact tick `p1.init` finishes (F368 / `"none"` / fly-in dismiss / timeout /
        //     injured interrupt) immediately restores crosshairs, mission tracker, world discovery,
        //     waypoint, XP popups, and all HUD modules without stalling in idle HUD cache.
        self.poll_hud_bootup_completion(player, state)?;

        // 0b. Pre-ECHO HUD chrome gating (`!state.hud_booted` hides core gameplay bars, crosshairs,
        //     minimap, and mission notifications so only world subtitles and `[E]` interact prompt show).
        //     When `hud_booted` flips `false -> true` alongside `HudBootupModule::Health`, keep
        //     `health`, `shield`, `bullets`, `grenades`, `character`, `xpbar`, `levelClassMod`,
        //     `minimapEcho.minimap`, `MissionNotifications`, and `crosshairs` hidden so `p1.init`
        //     F2 -> F134 -> F229 -> F335 owns their progressive reveal with zero 1-frame pop.
        let health_bootup_starting = state.hud_booted
            && state.hud_bootup.as_ref().is_some_and(|b| {
                b.active
                    && b.module == HudBootupModule::Health
                    && (!self.p1_keys.contains("init") || !self.played_init_frames.contains("health"))
                    && self.bootup_auto_dismissed.is_none_or(|d| {
                        !(d.active && d.module == b.module && d.sequence_id == b.sequence_id)
                    })
            });
        let health_bootup_in_flight =
            state.hud_booted && (self.is_health_bootup_playing() || health_bootup_starting);
        let objective_bootup_starting = state.hud_booted
            && state.hud_bootup.as_ref().is_some_and(|b| {
                b.active
                    && b.module == HudBootupModule::Objective
                    && (!self.p1_keys.contains("init")
                        || !self.played_init_frames.contains("objective"))
                    && self.bootup_auto_dismissed.is_none_or(|d| {
                        !(d.active && d.module == b.module && d.sequence_id == b.sequence_id)
                    })
            });
        let objective_bootup_in_flight =
            state.hud_booted && (self.is_objective_bootup_playing() || objective_bootup_starting);
        let mission_tracker_ready = state.hud_booted
            && !health_bootup_in_flight
            && !objective_bootup_in_flight
            && self.mission_tracker_unlocked;
        self.sync_hud_booted_chrome(player, state.hud_booted, health_bootup_in_flight)?;

        // Resolve effective class icon, character frame, icon path, active-duration drain, buffs,
        // and shield-break pulse (explicit `apply_skill_class_state` overlay takes precedence over `state`).
        let effective_class_icon = self
            .skill_class_overlay
            .as_ref()
            .map(|ov| ov.class_icon)
            .unwrap_or(state.class_icon);
        let char_frame = if let Some(ref ov) = self.skill_class_overlay {
            ov.class_icon.character_frame()
        } else if state.class_icon != HudVaultHunterIcon::Siren
            && state.character_frame == MAYA_CHARACTER_FRAME
        {
            state.class_icon.character_frame()
        } else {
            state.character_frame.max(1)
        };
        let effective_icon_path: Option<String> = if let Some(ref ov) = self.skill_class_overlay {
            Some(ov.class_icon.skill_icon_path().to_string())
        } else if state.class_icon != HudVaultHunterIcon::Siren
            && state.skill_icon_path.as_deref() == Some(MAYA_SKILL_ICON_PATH)
        {
            Some(state.class_icon.skill_icon_path().to_string())
        } else {
            state.skill_icon_path.clone()
        };
        let effective_active_remaining = if let Some(ref ov) = self.skill_class_overlay {
            ov.action_skill_active_frac
        } else {
            state.skill_active_remaining
        };
        let effective_shield_pulse = if let Some(ref ov) = self.skill_class_overlay {
            ov.shield_breaking_pulse
        } else {
            state.shield_breaking_pulse
        };

        // 1. Character frame MUST come first so `p1.character.cooldown` exists on frames 2..=6.
        //    Gate BL2's Action Skill icon until Level 5: below Level 5, hide `p1.character` and
        //    hold frame `1` (`"none"`) so the green Siren icon does not glow READY at Level 1.
        let skill_unlocked = state.level >= HUD_ACTION_SKILL_UNLOCK_LEVEL;
        let effective_char_frame = if skill_unlocked { char_frame } else { 1 };
        let char_visible = state.hud_booted && skill_unlocked && !health_bootup_in_flight;
        if self.p1_keys.contains("character") && self.last.character_visible != Some(char_visible) {
            self.set_bool(player, "p1.character._visible", char_visible)?;
            self.last.character_visible = Some(char_visible);
        }
        if self.last.character_frame != Some(effective_char_frame) {
            self.goto_and_stop_frame(player, Some("p1.character"), effective_char_frame)?;
            self.last.character_frame = Some(effective_char_frame);
            // Changing character frame resets `p1.character.cooldown` state, so invalidate icon & cooldown cache.
            self.last.skill_icon_path = None;
            self.last.skill_cooldown_frame = None;
        }
        self.last.class_icon = Some(effective_class_icon);

        // 2. Class action-skill icon (`UI_HUD_AAIcons/AA-<Class>.swf` or DLC `AAIcon-*`).
        if skill_unlocked {
            if let Some(ref icon_path) = effective_icon_path {
                if self.last.skill_icon_path.as_deref() != Some(icon_path.as_str()) {
                    self.invoke_raw(
                        player,
                        "p1.character.cooldown.icon.placeholderTexture.loadMovie",
                        &[AsValue::String(icon_path.clone())],
                    )?;
                    self.last.skill_icon_path = Some(icon_path.clone());
                }
            }
        }

        // 3. Health bar, rounded integer text & critical-health warning triangle (`HUD_PARITY.md`).
        //    In `UI_HUD/HUD.swf`, `p1.health` (`Sprite 630` / `952`) places the pulsing red
        //    warning triangle (`Sprite 629 -> Sprite 628`, 23-frame fade-in + `"loop"`) on frames
        //    `67..=99` and removes it on frame `100`. Keeping any alive health (`health > 0`) on
        //    frames `1..=99` and pulsing `p1.health.flash` + keeping transient animation stepping
        //    active while `health_frac <= 0.25` lights up the red warning triangle cleanly
        //    (matching `ref_01.png` / `ref_angel_live.png`; threshold **UNVERIFIED** native).
        let hp_fill = if state.max_health.is_finite() && state.max_health > 0.0 {
            state.health / state.max_health
        } else {
            0.0
        };
        let hp_alive = state.health.is_finite() && state.health > 0.0 && state.max_health.is_finite() && state.max_health > 0.0;
        let hp_frame = if hp_alive {
            bar_frame_down(hp_fill).min(99)
        } else {
            bar_frame_down(hp_fill)
        };
        if self.last.health_frame != Some(hp_frame) {
            self.goto_and_stop_frame(player, Some("p1.health"), hp_frame)?;
            self.last.health_frame = Some(hp_frame);
        }
        let hp_text = format_rounded_pool(state.health);
        if self.last.health_text.as_deref() != Some(hp_text.as_str()) {
            self.set_text_field(player, "p1.health.health_disp", &hp_text)?;
            self.last.health_text = Some(hp_text);
        }
        let crit_health_active =
            state.hud_booted && !health_bootup_in_flight && is_critical_health(state.health, state.max_health);
        self.critical_health_warning_active = crit_health_active;
        if self.last.critical_health_warning != Some(crit_health_active) {
            if self.p1_keys.contains("health") {
                if crit_health_active {
                    let _ = self.goto_and_play_label(player, Some("p1.health.flash"), "go");
                    self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.8);
                } else if self.last.critical_health_warning == Some(true) {
                    let _ = self.goto_and_stop_label(player, Some("p1.health.flash"), "stop");
                }
            }
            self.last.critical_health_warning = Some(crit_health_active);
        }

        // 4. Shield bar & rounded integer text (`"none"` when no shield equipped).
        let (sh_target, sh_text, sh_equipped) = match (state.shield, state.max_shield) {
            (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => (
                BarTarget::Frame(bar_frame_down(sh / max_sh)),
                Some(format_rounded_pool(sh)),
                true,
            ),
            _ => (BarTarget::Label("none"), None, false),
        };
        let sh_visible = state.hud_booted && sh_equipped && !health_bootup_in_flight;
        if self.p1_keys.contains("shield") && self.last.shield_visible != Some(sh_visible) {
            self.set_bool(player, "p1.shield._visible", sh_visible)?;
            self.last.shield_visible = Some(sh_visible);
        }
        if self.last.shield_bar.as_ref() != Some(&sh_target) {
            self.apply_bar_target(player, "p1.shield", &sh_target)?;
            self.last.shield_bar = Some(sh_target);
        }
        if let Some(text) = sh_text {
            if self.last.shield_text.as_deref() != Some(text.as_str()) {
                self.set_text_field(player, "p1.shield.shield_disp", &text)?;
                self.last.shield_text = Some(text);
            }
        } else {
            self.last.shield_text = None;
        }

        // 5. Weapon ammo bar, text (`<mag>&#160;/&#160;<reserve>`), ammo icon, and crosshairs.
        let bullets_visible = state.hud_booted && state.weapon_out && !health_bootup_in_flight;
        if self.p1_keys.contains("bullets") && self.last.bullets_visible != Some(bullets_visible) {
            self.set_bool(player, "p1.bullets._visible", bullets_visible)?;
            self.last.bullets_visible = Some(bullets_visible);
        }
        // Crosshair visibility (confirmed live in `ORACLE-LIVE-1` `weapon_ads_rig.json` and
        // `ref_pistol_hip.png` vs `ref_pistol_ads.png`): `p1.crosshairs._visible` stays `true`
        // once HUD bootup completes with a weapon equipped, while `p1.crosshairs.outer._visible`
        // hides cleanly during full ADS (`ads_blend >= 0.85` / scoped) and sprint, and restores
        // cleanly during hipfire.
        let crosshairs_visible = state.hud_booted && state.weapon_out && !health_bootup_in_flight;
        let crosshairs_outer_visible = crosshairs_visible && !self.is_hip_crosshair_hidden();
        if self.p1_keys.contains("crosshairs") {
            if self.last.crosshairs_visible != Some(crosshairs_visible) {
                self.set_bool(player, "p1.crosshairs._visible", crosshairs_visible)?;
                self.last.crosshairs_visible = Some(crosshairs_visible);
            }
            if self.last.crosshairs_outer_visible != Some(crosshairs_outer_visible) {
                self.set_bool(
                    player,
                    "p1.crosshairs.outer._visible",
                    crosshairs_outer_visible,
                )?;
                self.last.crosshairs_outer_visible = Some(crosshairs_outer_visible);
            }
        }
        let bullets_target = if !state.weapon_out {
            BarTarget::Label("noWeapon")
        } else {
            let fill = if state.ammo_clip_size > 0 {
                state.ammo_in_clip.max(0) as f32 / state.ammo_clip_size as f32
            } else {
                0.0
            };
            BarTarget::Frame(bar_frame_down(fill))
        };
        if self.last.bullets_bar.as_ref() != Some(&bullets_target) {
            self.apply_bar_target(player, "p1.bullets", &bullets_target)?;
            self.last.bullets_bar = Some(bullets_target);
        }
        if state.weapon_out {
            let ammo_text = match state.ammo_reserve {
                Some(res) => format_ratio_nbsp(state.ammo_in_clip.max(0), res.max(0)),
                None => format!("{}", state.ammo_in_clip.max(0)),
            };
            if self.last.ammo_text.as_deref() != Some(ammo_text.as_str()) {
                self.set_text_field(player, "p1.bullets.bullet_c", &ammo_text)?;
                self.last.ammo_text = Some(ammo_text);
            }
            let wf = weapon_hud_frames(state.weapon_family);
            if self.last.weapon_outer != Some(wf.outer_frame) {
                self.goto_and_stop_frame(player, Some("p1.crosshairs.outer"), wf.outer_frame)?;
                self.last.weapon_outer = Some(wf.outer_frame);
                // Switching crosshair outer frame resets the inner `weapon` clip; force spread re-push.
                self.last.weapon_spread = None;
            }
            let spread = crosshair_spread_frame(wf.spread_frame, state.crosshair_bloom);
            if self.last.weapon_spread != Some(spread) {
                self.goto_and_stop_frame(player, Some("p1.crosshairs.outer.weapon"), spread)?;
                self.last.weapon_spread = Some(spread);
            }
            if self.last.weapon_ammo_icon != Some(wf.ammo_icon_frame) {
                self.goto_and_stop_frame(player, Some("p1.bullets.bullet_icon"), wf.ammo_icon_frame)?;
                self.last.weapon_ammo_icon = Some(wf.ammo_icon_frame);
            }
        } else {
            self.last.ammo_text = None;
            self.last.weapon_ammo_icon = None;
        }

        // 6. Grenades bar & text (`"none"` when max == 0).
        let gr_visible = state.hud_booted && state.grenades_max > 0 && !health_bootup_in_flight;
        if self.p1_keys.contains("grenades") && self.last.grenades_visible != Some(gr_visible) {
            self.set_bool(player, "p1.grenades._visible", gr_visible)?;
            self.last.grenades_visible = Some(gr_visible);
        }
        let (gr_target, gr_text) = if state.grenades_max == 0 {
            (BarTarget::Label("none"), None)
        } else {
            let fill = (state.grenades.min(state.grenades_max) as f32) / (state.grenades_max as f32);
            (
                BarTarget::Frame(bar_frame_down(fill)),
                Some(format_ratio_nbsp(
                    state.grenades as i32,
                    state.grenades_max as i32,
                )),
            )
        };
        if self.last.grenades_bar.as_ref() != Some(&gr_target) {
            self.apply_bar_target(player, "p1.grenades", &gr_target)?;
            self.last.grenades_bar = Some(gr_target);
        }
        if let Some(text) = gr_text {
            if self.last.grenade_text.as_deref() != Some(text.as_str()) {
                self.set_text_field(player, "p1.grenades.grenadesDisp", &text)?;
                self.last.grenade_text = Some(text);
            }
        } else {
            self.last.grenade_text = None;
        }

        // 7. XP bar, zero-padded level, and class-mod title.
        let xpf = xp_frame(state.xp_fraction);
        if self.last.xp_frame != Some(xpf) {
            self.goto_and_stop_frame(player, Some("p1.xpbar"), xpf)?;
            self.last.xp_frame = Some(xpf);
        }
        let cur_xp_frac = sanitize_unit_frac(state.xp_fraction);
        // Detect authentic in-game XP wrap-around single-level advance (`level == prev + 1` with
        // XP bar wrapping from higher progress back down), never firing on save-load level jumps
        // (e.g. `1 -> 5` or `1 -> 55`) and deferring cache updates while `p1.init` Health runs.
        let xp_wrap_level_up = matches!(
            self.last.xp_progress,
            Some((prev_lvl, prev_frac))
                if state.level == prev_lvl.saturating_add(1) && cur_xp_frac + 1.0e-5 < prev_frac
        );
        let xp_increased = match self.last.xp_progress {
            Some((prev_lvl, prev_frac)) => {
                state.level > prev_lvl
                    || (state.level == prev_lvl && cur_xp_frac > prev_frac + 1.0e-5)
            }
            None => false,
        };
        if xp_increased && state.hud_booted && !health_bootup_in_flight && self.p1_keys.contains("xpbar") {
            let _ = self.goto_and_play_label(player, Some("p1.xpbar.flash"), "go");
            self.oneshot_anim_remaining_sec =
                self.oneshot_anim_remaining_sec.max(HUD_XPBAR_FLASH_DURATION_SEC);
        }
        if !health_bootup_in_flight || self.last.xp_progress.is_none() {
            self.last.xp_progress = Some((state.level, cur_xp_frac));
        }
        let lvl_text = format_level_text(state.level);
        if self.last.level_text.as_deref() != Some(lvl_text.as_str()) {
            self.set_text_field(player, "p1.levelClassMod.level", &lvl_text)?;
            self.last.level_text = Some(lvl_text);
        }
        if self.last.class_mod_text.as_deref() != Some(state.class_mod_text.as_str()) {
            self.set_text_field(player, "p1.levelClassMod.comm", &state.class_mod_text)?;
            self.last.class_mod_text = Some(state.class_mod_text.clone());
        }

        // 8. 6-Vault-Hunter Action Skill active duration drain & cooldown (`ACTION_SKILL_HUD.md`).
        match effective_active_remaining {
            None => {
                if self.last.skill_emblem_label != Some("none") {
                    self.goto_and_stop_label(player, Some("p1.activeAbility"), "none")?;
                    self.last.skill_emblem_label = Some("none");
                    self.last.skill_emblem_bar = None;
                }
            }
            Some(rem) => {
                let target_label = effective_class_icon.active_ability_label();
                if self.last.skill_emblem_label != Some(target_label) {
                    self.goto_and_stop_label(player, Some("p1.activeAbility"), target_label)?;
                    self.last.skill_emblem_label = Some(target_label);
                    self.last.skill_emblem_bar = None;
                }
                if let Some(bar_path) = effective_class_icon.active_ability_bar_path() {
                    let bar_f = action_skill_active_bar_frame(rem);
                    if self.last.skill_emblem_bar != Some(bar_f) {
                        self.goto_and_stop_frame(player, Some(bar_path), bar_f)?;
                        self.last.skill_emblem_bar = Some(bar_f);
                    }
                }
            }
        }
        if skill_unlocked {
            let eff_cooldown = if effective_active_remaining.is_some() {
                1.0
            } else {
                state.skill_cooldown_remaining
            };
            let cd_frame = action_skill_cooldown_frame(eff_cooldown);
            if self.last.skill_cooldown_frame != Some(cd_frame) {
                self.goto_and_stop_frame(player, Some("p1.character.cooldown"), cd_frame)?;
                self.last.skill_cooldown_frame = Some(cd_frame);
            }
        }

        // 8b. Kill-skill / buff slots (`p1.triggeredSkills.rush1..=rush5`, capped at 5; UNVERIFIED live).
        // Each `rushN` clip in `UI_HUD.HUD` places a baked magenta placeholder square at
        // `p1.triggeredSkills.rushN.placeholderTexture` on frames `respondSkills` (4),
        // `triggeredSkills` (5), and `flaskBuff` (6). Load the active class's staged action-skill
        // icon SWF into `placeholderTexture` (or hide `placeholderTexture` if no icon SWF loads)
        // so the raw magenta placeholder rectangle never renders (**UNVERIFIED** live).
        let buff_icon_path: Option<String> = effective_icon_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let desired_buffs: [Option<AppliedBuffSlot>; MAX_HUD_SKILL_BUFF_SLOTS] = {
            let slice: &[HudSkillBuffSlot] = match self.skill_class_overlay.as_ref() {
                Some(ov) => &ov.active_buffs,
                None => &state.active_buffs,
            };
            std::array::from_fn(|idx| {
                slice.get(idx).map(|slot| AppliedBuffSlot {
                    frame_label: slot.rush_frame_label(),
                    cooldown_frame: slot.cooldown_frame(),
                    stacks_text: slot.stacking_text(),
                    icon_path: buff_icon_path.clone(),
                })
            })
        };
        for (idx, desired) in desired_buffs.into_iter().enumerate() {
            if self.last.buff_slots[idx] != desired {
                if self.p1_keys.contains("triggeredSkills") {
                    let slot_path = format!("p1.triggeredSkills.rush{}", idx + 1);
                    let placeholder_path = format!("{slot_path}.placeholderTexture");
                    match &desired {
                        Some(slot) => {
                            let (
                                was_none,
                                label_changed,
                                cooldown_changed,
                                stacks_changed,
                                icon_changed,
                            ) = match self.last.buff_slots[idx].as_ref() {
                                None => (true, true, true, true, true),
                                Some(prev) => {
                                    let lc = prev.frame_label != slot.frame_label;
                                    (
                                        false,
                                        lc,
                                        lc || prev.cooldown_frame != slot.cooldown_frame,
                                        lc || prev.stacks_text != slot.stacks_text,
                                        lc || prev.icon_path != slot.icon_path,
                                    )
                                }
                            };
                            if label_changed {
                                self.goto_and_stop_label(player, Some(&slot_path), slot.frame_label)?;
                            }
                            if was_none {
                                self.set_bool(player, &format!("{slot_path}._visible"), true)?;
                            }
                            if icon_changed {
                                match slot.icon_path.as_deref() {
                                    Some(icon_url) => {
                                        self.set_bool(
                                            player,
                                            &format!("{placeholder_path}._visible"),
                                            true,
                                        )?;
                                        self.invoke_raw(
                                            player,
                                            &format!("{placeholder_path}.loadMovie"),
                                            &[AsValue::String(icon_url.to_string())],
                                        )?;
                                        // If `loadMovie` could not replace the baked placeholder
                                        // (e.g. an optional DLC icon SWF was not staged), hide the
                                        // raw magenta placeholder clip rather than rendering magenta.
                                        if let Some(loaded_url) = self.get_string(
                                            player,
                                            &format!("{placeholder_path}._url"),
                                        )? && loaded_url
                                            .to_ascii_lowercase()
                                            .ends_with("/hud.swf")
                                        {
                                            self.set_bool(
                                                player,
                                                &format!("{placeholder_path}._visible"),
                                                false,
                                            )?;
                                        }
                                    }
                                    None => {
                                        self.set_bool(
                                            player,
                                            &format!("{placeholder_path}._visible"),
                                            false,
                                        )?;
                                    }
                                }
                            }
                            if cooldown_changed {
                                self.goto_and_stop_frame(
                                    player,
                                    Some(&format!("{slot_path}.cooldown")),
                                    slot.cooldown_frame,
                                )?;
                            }
                            if stacks_changed {
                                self.set_text_field(
                                    player,
                                    &format!("{slot_path}.stackingText"),
                                    &slot.stacks_text,
                                )?;
                            }
                        }
                        None => {
                            self.goto_and_stop_label(player, Some(&slot_path), "none")?;
                            self.set_bool(player, &format!("{slot_path}._visible"), false)?;
                        }
                    }
                }
                self.last.buff_slots[idx] = desired;
            }
        }

        // 8c. Shield-breaking pulse (`p1.shielddown` rising edge -> `"go"`; UNVERIFIED live).
        if effective_shield_pulse && !self.last.shield_breaking_pulse && self.p1_keys.contains("shielddown") {
            self.goto_and_play_label(player, Some("p1.shielddown"), "go")?;
            self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.6);
        }
        self.last.shield_breaking_pulse = effective_shield_pulse;

        // 9. Fight For Your Life (`p1.dying1`) & Second Wind (`p1.secondwind`).
        let is_injured = matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut);
        let bleed_ratio = state.ffyl_remaining_ratio.unwrap_or(state.bleedout_remaining);
        let desired_down = AppliedDown {
            injured: is_injured,
            bleed_frame: if is_injured {
                bar_frame_down(bleed_ratio)
            } else {
                1
            },
            title: state.injured_title.clone(),
            tip: state.injured_tip.clone(),
        };
        if self.last.down.as_ref() != Some(&desired_down) {
            if self.p1_keys.contains("dying1") {
                if !desired_down.injured {
                    self.goto_and_stop_label(player, Some("p1.dying1"), "off")?;
                } else {
                    let was_injured = self.last.down.as_ref().is_some_and(|d| d.injured);
                    if !was_injured {
                        self.goto_and_stop_label(player, Some("p1.dying1"), "fight")?;
                    }
                    self.goto_and_stop_frame(player, Some("p1.dying1.bleedout"), desired_down.bleed_frame)?;
                    if let Some(ref title) = desired_down.title {
                        self.set_text_field(player, "p1.dying1.fight", title)?;
                    }
                    if let Some(ref tip) = desired_down.tip {
                        self.set_text_field(player, "p1.dying1.suicide", tip)?;
                    }
                }
            }
            self.last.down = Some(desired_down);
        }
        let trigger_second_wind = state.second_wind_count > self.last.second_wind_count
            || (state.second_wind_active && !self.last.second_wind_active);
        if trigger_second_wind {
            if self.p1_keys.contains("secondwind") {
                if let Some(ref text) = state.second_wind_text {
                    self.set_text_field(player, "p1.secondwind.inner.text1", text)?;
                    self.set_text_field(player, "p1.secondwind.inner.text2", text)?;
                }
                self.goto_and_play_label(player, Some("p1.secondwind"), "go")?;
                self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(1.2);
            }
            self.last.second_wind_count = self.last.second_wind_count.max(state.second_wind_count);
        }
        self.last.second_wind_active = state.second_wind_active;

        // 10. Mission tracker (`p1.MissionNotifications.Module1..6`).
        //     Gate writes and visibility cleanly on HUD bootup + mission module readiness:
        //     suppress while pre-ECHO (`!state.hud_booted`), while `p1.init` `"health"` or
        //     `"objective"` bootup is in flight, or while `mission_tracker_unlocked` is `false`
        //     so quest tracker text never clutters the minimap during the opening before ECHO /
        //     mission HUD activation (`ref_01.png`, `ref_angel_live.png`; **UNVERIFIED** live).
        let desired_mission_fanfare = if !mission_tracker_ready {
            None
        } else {
            resolve_mission_fanfare(state.mission_fanfare.as_ref())
        };
        let desired_mission_tracker = if !mission_tracker_ready {
            None
        } else {
            state.mission_tracker.clone()
        };
        let mut mission_tracker_applied = false;
        if self.last.mission_tracker.as_ref() != Some(&desired_mission_tracker) {
            if desired_mission_fanfare.is_none() {
                self.apply_mission_tracker(player, desired_mission_tracker.as_ref())?;
                mission_tracker_applied = true;
            }
            self.last.mission_tracker = Some(desired_mission_tracker.clone());
        }
        if self.p1_keys.contains("MissionNotifications")
            && self.last.mission_notifications_visible != Some(mission_tracker_ready)
        {
            self.set_bool(player, "p1.MissionNotifications._visible", mission_tracker_ready)?;
            self.last.mission_notifications_visible = Some(mission_tracker_ready);
        }

        // 11. Interaction / use prompt (`p1.tools` + bound `desc` variable), falling back to the active
        //     ground-loot comparison card's `action_prompt` when `state.use_prompt` is unset.
        let effective_use_prompt: Option<UsePromptState> = state.use_prompt.clone().or_else(|| {
            self.desired_ground_loot_card
                .as_ref()
                .and_then(|c| c.action_prompt.as_deref())
                .map(UsePromptState::infer_from_prompt)
                .filter(|p| !p.text.is_empty())
        });
        if self.last.use_prompt.as_ref() != Some(&effective_use_prompt) {
            if self.p1_keys.contains("tools") {
                match effective_use_prompt.as_ref() {
                    Some(prompt)
                        if !prompt.frame.trim().is_empty()
                            && !prompt.frame.eq_ignore_ascii_case("none") =>
                    {
                        self.goto_and_stop_label(player, Some("p1.tools"), &prompt.frame)?;
                        // Delete any own String property `p1.tools["desc"]` written by an earlier
                        // prompt or hide/boot tick so Ruffle resolves `p1.tools.desc` to the child
                        // EditText DisplayObject (`EditText 572` / `601`, authored with
                        // `wordWrap = true`, `autoSize = "none"`, fixed width `351.2 px`) rather
                        // than a shadowing String primitive before configuring `wordWrap`/`autoSize`
                        // (lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED live).
                        let _ = self.delete_var(player, "p1.tools.desc")?;
                        self.set_bool(player, "p1.tools.desc.wordWrap", false)?;
                        self.set_string(player, "p1.tools.desc.autoSize", "left")?;
                        self.set_string(player, "p1.tools.desc", &prompt.text)?;
                        self.set_bool(player, "p1.tools._visible", true)?;
                        // In real `UI_HUD.HUD`, Frame 1 (`"none"`) sets `use._visible = false` and
                        // Frame 2 (`"use"`) sets `use._visible = true` via DoAction, which Ruffle
                        // queues until the next `advance()`. Flip `p1.tools.use._visible`
                        // synchronously so `"use"` renders its icon on frame 0 with no pop-in.
                        if prompt.frame.eq_ignore_ascii_case("use") {
                            self.set_bool(player, "p1.tools.use._visible", true)?;
                        }
                    }
                    _ => {
                        self.goto_and_stop_label(player, Some("p1.tools"), "none")?;
                        self.set_string(player, "p1.tools.desc", "")?;
                        self.set_bool(player, "p1.tools.use._visible", false)?;
                        self.set_bool(player, "p1.tools._visible", false)?;
                    }
                }
            }
            self.last.use_prompt = Some(effective_use_prompt);
        }

        // 12. Damage-direction arrows & level-up banner (first state establishes baseline).
        match self.last.hit_count {
            None => {
                self.last.hit_count = Some(state.hit_count);
            }
            Some(prev) if state.hit_count > prev => {
                if let Some(side) = state.hit_side
                    && matches!(side, 'u' | 'r' | 'd' | 'l')
                {
                    let arrow = format!("p1.dmg_{side}");
                    self.goto_and_stop_label(player, Some(&format!("{arrow}.inner")), "Health")?;
                    self.goto_and_play_frame(player, Some(&arrow), 2)?;
                    self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.5);
                }
                self.last.hit_count = Some(state.hit_count);
            }
            _ => {}
        }
        // First state establishes `level_up_count` baseline cleanly (never fires spurious LEVEL UP!
        // on driver attach / save load with non-zero count). While `health_bootup_in_flight`, hold
        // `self.last.level_up_count` steady so any real level-up during `p1.init` is deferred and
        // fires cleanly on the tick bootup completes rather than being swallowed!
        let level_up_count_advanced = if health_bootup_in_flight {
            if self.last.level_up_count.is_none() {
                self.last.level_up_count = Some(state.level_up_count);
            }
            false
        } else {
            match self.last.level_up_count {
                None => {
                    self.last.level_up_count = Some(state.level_up_count);
                    false
                }
                Some(prev) if state.level_up_count > prev => {
                    self.last.level_up_count = Some(state.level_up_count);
                    true
                }
                Some(prev) if state.level_up_count < prev => {
                    self.last.level_up_count = Some(state.level_up_count);
                    false
                }
                Some(_) => false,
            }
        };
        if (level_up_count_advanced || (xp_wrap_level_up && state.hud_booted))
            && !health_bootup_in_flight
        {
            if self.p1_keys.contains("levelup") {
                let _ = self.set_bool(player, "p1.levelup._visible", true);
            }
            self.goto_and_stop_label(player, Some("p1.levelup"), "stop")?;
            self.goto_and_play_label(player, Some("p1.levelup"), "go")?;
            self.oneshot_anim_remaining_sec =
                self.oneshot_anim_remaining_sec.max(HUD_LEVELUP_ANIM_DURATION_SEC);
            self.level_up_triggers_fired = self.level_up_triggers_fired.saturating_add(1);
        }

        // 13. Minimap & ECHO container visibility toggle (`p1.minimapEcho` parents both `minimap` and `echo`).
        //     Keep `p1.minimapEcho` hidden pre-ECHO (`!state.hud_booted`), and once booted keep it
        //     visible whenever `show_minimap` is enabled OR a non-VoG ECHO call is active/closing its
        //     `"out"` animation (`F9..F14`, 0.25 s). Voice-of-God callers (`Angel` / `Lilith`) are
        //     suppressed from the minimap ECHO box when `use_screen_space_vog_overlay` is `true`
        //     (confirmed live in `ORACLE-LIVE-1` `angel_vog.json` & `ref_angel_live.png`).
        //     During `HudBootupModule::Health`, keep `minimap` hidden on frame 0 and never force
        //     `minimap._visible = true` so `p1.init` F335 owns its reveal.
        let echo_active = state.echo_caller.as_ref().is_some_and(|e| {
            e.active && !(self.use_screen_space_vog_overlay && is_vog_echo_caller(&e.caller_name))
        });
        if self.echo_closing && (!state.hud_booted || (!echo_active && self.echo_closing_remaining_sec <= 0.0)) {
            if self.p1_keys.contains("minimapEcho") {
                self.set_bool(player, "p1.minimapEcho.echo._visible", false)?;
            }
            self.echo_closing = false;
            self.echo_closing_remaining_sec = 0.0;
        }
        let echo_will_close = state.hud_booted
            && !echo_active
            && self.last.echo_caller.as_ref().is_some_and(Option::is_some);
        let echo_keeping_container = echo_active || self.echo_closing || echo_will_close;
        let minimap_container_visible =
            state.hud_booted && (state.show_minimap || echo_keeping_container);
        if self.last.show_minimap != Some(minimap_container_visible)
            && self.p1_keys.contains("minimapEcho")
        {
            self.set_bool(player, "p1.minimapEcho._visible", minimap_container_visible)?;
            self.last.show_minimap = Some(minimap_container_visible);
        }
        if minimap_container_visible && self.p1_keys.contains("minimapEcho") {
            if health_bootup_starting {
                if self.last.show_minimap_inner != Some(false) {
                    self.set_bool(player, "p1.minimapEcho.minimap._visible", false)?;
                    self.last.show_minimap_inner = Some(false);
                }
            } else if !health_bootup_in_flight
                && self.last.show_minimap_inner != Some(state.show_minimap)
            {
                // Only explicitly toggle `p1.minimapEcho.minimap._visible` when ECHO is active without minimap,
                // or when restoring `minimap._visible = true` after hiding it.
                if !state.show_minimap || self.last.show_minimap_inner == Some(false) {
                    self.set_bool(player, "p1.minimapEcho.minimap._visible", state.show_minimap)?;
                    self.last.show_minimap_inner = Some(state.show_minimap);
                }
            }
        }

        // 14. Native BL2 ECHO training text box (`p1.training`) & cash delta (`p1.slotmachine` + `p1.moneyRemoval`).
        self.sync_training_text(player)?;
        self.sync_cash_delta(player)?;

        // 15. Native BL2 ground-loot comparison card (`p1.outerequip` / `p1.outerequip.equipcard`)
        //     and additive in-world `Weapon_Card` inspection popup (`_root.__ow_weapon_card`; Lane WD-1, UNVERIFIED).
        self.sync_ground_loot_card_movie(player)?;
        self.sync_weapon_card_overlay(player, state.hud_booted && !health_bootup_in_flight)?;

        // 16. Native BL2 target enemy bar (`p1.ring`) & dedicated boss bar (`p1.bossModule`).
        // Matches `WillowHUDGFxMovie.UpdateCurrentTarget` (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`):
        // never duplicate an enemy in `p1.ring` while it is already displayed by `p1.bossModule`.
        let boss_matches_target = match (state.target_enemy.as_ref(), state.boss_enemy.as_ref()) {
            (Some(t), Some(b)) => {
                !b.display_name.trim().is_empty()
                    && t.display_name.trim().eq_ignore_ascii_case(b.display_name.trim())
            }
            _ => false,
        };
        let effective_target = if boss_matches_target {
            None
        } else {
            state.target_enemy.as_ref()
        };
        self.sync_target_enemy_bar(player, effective_target, state.target_enemy_is_badass)?;
        self.sync_boss_enemy_bar(player, state.boss_enemy.as_ref())?;

        // 17. Native BL2 story HUD clips (Lane STORY-A1; diff-cached for 0 extra AVM1 calls when unchanged).
        //     Keep `WorldDiscovery` and `MissionNotifications` cleanly suppressed while `p1.init` `"health"`
        //     is actively booting so discovery banners never collide on top of `"BOOT SEQUENCE INITIATED"`
        //     (UNVERIFIED live).
        let effective_world_discovery = if health_bootup_in_flight {
            None
        } else {
            state.world_discovery.as_ref()
        };
        self.sync_world_discovery(player, effective_world_discovery)?;
        self.sync_echo_caller(player, state.echo_caller.as_ref())?;
        self.sync_mission_fanfare(
            player,
            desired_mission_fanfare,
            desired_mission_tracker.as_ref(),
            mission_tracker_applied,
            mission_tracker_ready,
        )?;
        self.sync_hud_bootup(player, state)?;
        self.sync_dialog_subtitle(
            player,
            state.dialog_subtitle.as_ref(),
            state.dialog_subtitle_duration_sec,
        )?;

        // 18. Native BL2 rotating tactical minimap (`p1.minimapEcho.minimap`; live-verified rules
        //     from `docs/verification/HUD_MINIMAP.md` / `tools/hud_overlay/minimap.js`) plus
        //     additive rich overlay markers (`__ow_mm_extra`: loot dots, elevation chevrons, edge arrows;
        //     Lane WD-1, **UNVERIFIED** live).
        self.sync_minimap(
            player,
            state.hud_booted && state.show_minimap,
            state.minimap.as_ref(),
            state.uncovered_fog_blobs.as_ref(),
        )?;
        self.sync_minimap_extra_overlay(
            player,
            state.hud_booted && state.show_minimap && !health_bootup_in_flight,
            state.minimap.as_ref(),
        )?;

        // 19. Native BL2 low-ammo / out-of-ammo prompt (`p1.reload`, Sprite 568; lane L7-4, UNVERIFIED live).
        self.sync_reload_prompt(player, state, false)?;

        // 20. Native BL2 3D world-space mission waypoint diamond (`_root.WorldSpaceClip.SubPanel.ow_obj0`,
        //     exported `"objective clip"` Sprite 22; lane L7-4, UNVERIFIED live). Hidden during `p1.init`
        //     `"health"` bootup so no stray waypoint diamond renders before HUD boot completes.
        self.sync_world_waypoint(
            player,
            state.world_waypoint.as_ref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;

        // 21. Native `$WillowCompact` floating `+N XP` popups (`_root.__ow_xp_popups`, centered just
        //     above `p1.xpbar`, zero dark pill background box; **UNVERIFIED** host stand-in).
        self.sync_xp_popups(
            player,
            &state.xp_popups,
            state.hud_booted && !health_bootup_in_flight,
        )?;

        // 22. Host Outrunner / vehicle HUD overlay (`_root.__ow_vehicle_hud`: vehicle name & seat,
        //     health bar, turbo boost meter, turret heat, exit/seat prompts; **UNVERIFIED** live).
        self.sync_vehicle_hud(
            player,
            state.vehicle.as_ref(),
            state.hud_booted && !health_bootup_in_flight,
        )?;

        Ok(())
    }

    fn write_reload_prompt_desc(
        &mut self,
        player: &mut RuffleMoviePlayer,
        desc: &str,
    ) -> Result<(), MovieError> {
        // Clear any shadowing own property on `p1.reload.desc` first, then probe BEFORE writing
        // whether a real named child EditText (`p1.reload.desc.text`) exists. Calling
        // `set_text_field` unconditionally on an unnamed variable-bound EditText (`UI_HUD/HUD.swf`
        // EditText 564/567, `html=true`, `var_name="desc"`) would auto-create a plain Object
        // `{ text: desc }` at `p1.reload.desc` instead of setting the bound string variable!
        let _ = self.delete_var(player, "p1.reload.desc")?;
        if self.get_string(player, "p1.reload.desc.text")?.is_some() {
            self.set_text_field(player, "p1.reload.desc", desc)?;
        } else {
            let encoded = encode_html_text(desc);
            self.set_string(player, "p1.reload.desc", &encoded)?;
        }
        self.set_bool(player, "p1.reload.reload._visible", true)?;
        self.set_bool(player, "p1.reload._visible", true)?;
        Ok(())
    }

    fn reload_prompt_desc_needs_reapply(
        &mut self,
        player: &mut RuffleMoviePlayer,
        desired: &str,
    ) -> Result<bool, MovieError> {
        let expected_var = encode_html_text(desired);
        if let Some(cur) = self.get_string(player, "p1.reload.desc")? {
            return Ok(cur.starts_with('$') || cur != expected_var);
        }
        if let Some(cur) = self.get_string(player, "p1.reload.desc.text")? {
            return Ok(cur.starts_with('$') || cur != desired);
        }
        Ok(true)
    }

    fn sync_reload_prompt(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        boss_intro_active: bool,
    ) -> Result<(), MovieError> {
        let label = reload_prompt_frame(state, boss_intro_active);
        let desc = match label {
            "reload" => self.reload_strings.reload.clone(),
            "empty" => self.reload_strings.out_of_ammo.clone(),
            _ => String::new(),
        };
        let check_due = std::mem::take(&mut self.reload_prompt_check_due);
        let state_matches = self
            .last
            .reload_prompt
            .as_ref()
            .is_some_and(|(prev_lbl, prev_desc)| *prev_lbl == label && prev_desc == &desc);
        if state_matches {
            if label == "none" || !check_due || !self.p1_keys.contains("reload") {
                return Ok(());
            }
            // `UI_HUD/HUD.swf` `p1.reload` (Sprite 568) Frames 2–4 queue a `DoAction`
            // (`desc = "$<StringAliasMap:hud_tip_*>"; reload._visible = true;`) that executes on
            // the *next* Ruffle tick after `gotoAndStop(label)` and would otherwise overwrite
            // `p1.reload.desc` with an unresolved `$<StringAliasMap:...>` tag (whose HTML parser
            // strips `<...>` leaving a lone `$`). Re-apply unconditionally for the first few ticks
            // after a frame transition and repair any subsequent overwrite (**UNVERIFIED** live).
            if self.reload_prompt_reapply_ticks > 0 {
                self.reload_prompt_reapply_ticks -= 1;
                self.write_reload_prompt_desc(player, &desc)?;
            } else if self.reload_prompt_desc_needs_reapply(player, &desc)? {
                self.write_reload_prompt_desc(player, &desc)?;
            }
            return Ok(());
        }
        if self.p1_keys.contains("reload") {
            if label == "none" {
                self.goto_and_stop_label(player, Some("p1.reload"), "none")?;
                self.set_bool(player, "p1.reload._visible", false)?;
                self.set_string(player, "p1.reload.desc", "")?;
                self.reload_prompt_reapply_ticks = 0;
            } else {
                self.goto_and_stop_label(player, Some("p1.reload"), label)?;
                self.write_reload_prompt_desc(player, &desc)?;
                self.reload_prompt_reapply_ticks = HUD_RELOAD_PROMPT_REAPPLY_TICKS;
            }
        } else {
            self.reload_prompt_reapply_ticks = 0;
        }
        self.last.reload_prompt = Some((label, desc));
        Ok(())
    }

    fn ensure_world_waypoint_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<bool, MovieError> {
        if self.last.world_waypoint_attached {
            return Ok(true);
        }
        if self.last.world_waypoint_failed {
            return Ok(false);
        }

        // 1. Lazily create `_root.WorldSpaceClip.SubPanel`, preferring native
        //    `_root.CreateNewWorldSpaceClip()` when defined in `UI_HUD/HUD.swf`, falling back to
        //    `createEmptyMovieClip("WorldSpaceClip", -16384)` behind `p1`.
        let mut has_subpanel = self
            .get_string(player, "WorldSpaceClip.SubPanel._name")?
            .is_some_and(|n| !n.is_empty());
        if !has_subpanel {
            let _ = self.invoke_raw(player, "CreateNewWorldSpaceClip", &[]);
            has_subpanel = self
                .get_string(player, "WorldSpaceClip.SubPanel._name")?
                .is_some_and(|n| !n.is_empty());
        }
        if !has_subpanel {
            let mut has_ws = self
                .get_string(player, "WorldSpaceClip._name")?
                .is_some_and(|n| !n.is_empty());
            if !has_ws {
                let _ = self.invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String("WorldSpaceClip".to_string()),
                        AsValue::Number(HUD_WORLD_SPACE_CLIP_DEPTH),
                    ],
                );
                has_ws = self
                    .get_string(player, "WorldSpaceClip._name")?
                    .is_some_and(|n| !n.is_empty());
            }
            if !has_ws {
                let _ = self.invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String("WorldSpaceClip".to_string()),
                        AsValue::Number(1.0),
                    ],
                );
                has_ws = self
                    .get_string(player, "WorldSpaceClip._name")?
                    .is_some_and(|n| !n.is_empty());
            }
            if !has_ws {
                self.last.world_waypoint_failed = true;
                return Ok(false);
            }
            let _ = self.invoke_raw(
                player,
                "WorldSpaceClip.createEmptyMovieClip",
                &[
                    AsValue::String("SubPanel".to_string()),
                    AsValue::Number(1.0),
                ],
            );
            has_subpanel = self
                .get_string(player, "WorldSpaceClip.SubPanel._name")?
                .is_some_and(|n| !n.is_empty());
        }
        if !has_subpanel {
            self.last.world_waypoint_failed = true;
            return Ok(false);
        }

        let _ = self.set_bool(player, "WorldSpaceClip._visible", true);
        let _ = self.set_bool(player, "WorldSpaceClip.SubPanel._visible", true);

        // 2. Attach exported library symbol `"objective clip"` (Sprite 22) as `ow_obj0`.
        let obj_path = format!("WorldSpaceClip.SubPanel.{HUD_WORLD_WAYPOINT_INSTANCE}");
        let mut attached = self
            .get_string(player, &format!("{obj_path}._name"))?
            .is_some_and(|n| !n.is_empty());
        if !attached {
            let _ = self.invoke_raw(
                player,
                "WorldSpaceClip.SubPanel.attachMovie",
                &[
                    AsValue::String(HUD_WORLD_WAYPOINT_SYMBOL.to_string()),
                    AsValue::String(HUD_WORLD_WAYPOINT_INSTANCE.to_string()),
                    AsValue::Number(1.0),
                ],
            );
            attached = self
                .get_string(player, &format!("{obj_path}._name"))?
                .is_some_and(|n| !n.is_empty());
        }
        if attached {
            self.last.world_waypoint_attached = true;
            Ok(true)
        } else {
            self.last.world_waypoint_failed = true;
            Ok(false)
        }
    }

    fn sync_world_waypoint(
        &mut self,
        player: &mut RuffleMoviePlayer,
        waypoint: Option<&WorldWaypointHudState>,
        hud_booted: bool,
    ) -> Result<(), MovieError> {
        let obj_path = format!("WorldSpaceClip.SubPanel.{HUD_WORLD_WAYPOINT_INSTANCE}");
        let desired = if hud_booted {
            waypoint
                .filter(|w| w.screen_x.is_finite() && w.screen_y.is_finite())
                .map(|w| {
                    let scale = if w.scale.is_finite() {
                        w.scale.clamp(HUD_WAYPOINT_SCALE_MIN, HUD_WAYPOINT_SCALE_MAX)
                    } else {
                        HUD_WAYPOINT_SCALE_MAX
                    };
                    let edge_angle = if !w.on_screen && w.edge_angle_deg.is_finite() {
                        w.edge_angle_deg
                    } else {
                        0.0
                    };
                    AppliedWorldWaypoint {
                        x_tenth: (f64::from(w.screen_x) * 10.0).round() as i32,
                        y_tenth: (f64::from(w.screen_y) * 10.0).round() as i32,
                        scale_pct_tenth: (f64::from(scale) * 1000.0).round() as i32,
                        on_screen: w.on_screen,
                        edge_angle_tenth: (f64::from(edge_angle) * 10.0).round() as i32,
                        elevation_sign: w.elevation_sign.clamp(-1, 1),
                        is_optional: w.is_optional,
                    }
                })
        } else {
            None
        };

        if self.last.world_waypoint == Some(desired) {
            return Ok(());
        }

        match desired {
            None => {
                if self.last.world_waypoint_attached {
                    self.set_bool(player, &format!("{obj_path}._visible"), false)?;
                }
                self.last.world_waypoint = Some(None);
            }
            Some(wp) => {
                if !self.ensure_world_waypoint_clip(player)? {
                    self.last.world_waypoint = Some(None);
                    return Ok(());
                }
                let prev = self.last.world_waypoint.flatten();
                if prev.is_none() {
                    self.set_bool(player, &format!("{obj_path}._visible"), true)?;
                }
                if prev.is_none_or(|p| p.x_tenth != wp.x_tenth) {
                    self.set_number(player, &format!("{obj_path}._x"), f64::from(wp.x_tenth) * 0.1)?;
                }
                if prev.is_none_or(|p| p.y_tenth != wp.y_tenth) {
                    self.set_number(player, &format!("{obj_path}._y"), f64::from(wp.y_tenth) * 0.1)?;
                }
                if prev.is_none_or(|p| p.scale_pct_tenth != wp.scale_pct_tenth) {
                    let pct = f64::from(wp.scale_pct_tenth) * 0.1;
                    self.set_number(player, &format!("{obj_path}._xscale"), pct)?;
                    self.set_number(player, &format!("{obj_path}._yscale"), pct)?;
                }
                if prev.is_none_or(|p| p.is_optional != wp.is_optional) {
                    self.set_bool(
                        player,
                        &format!("{obj_path}.objective.optional._visible"),
                        wp.is_optional,
                    )?;
                }
                if prev.is_none_or(|p| p.elevation_sign != wp.elevation_sign) {
                    self.set_bool(player, &format!("{obj_path}.above._visible"), wp.elevation_sign > 0)?;
                    self.set_bool(player, &format!("{obj_path}.below._visible"), wp.elevation_sign < 0)?;
                }
                if prev.is_none_or(|p| p.on_screen != wp.on_screen) {
                    self.set_bool(player, &format!("{obj_path}.edgeArrow._visible"), !wp.on_screen)?;
                }
                if !wp.on_screen
                    && prev.is_none_or(|p| p.on_screen || p.edge_angle_tenth != wp.edge_angle_tenth)
                {
                    self.set_number(
                        player,
                        &format!("{obj_path}.edgeArrow._rotation"),
                        f64::from(wp.edge_angle_tenth) * 0.1,
                    )?;
                }
                self.last.world_waypoint = Some(Some(wp));
            }
        }
        Ok(())
    }

    fn sync_minimap(
        &mut self,
        player: &mut RuffleMoviePlayer,
        show_minimap: bool,
        minimap: Option<&HudMinimapState>,
        uncovered_fog_blobs: Option<&BTreeSet<String>>,
    ) -> Result<(), MovieError> {
        if !show_minimap || !self.p1_keys.contains("minimapEcho") {
            return Ok(());
        }
        let Some(mm) = minimap else {
            return Ok(());
        };
        let Some(meta) = self.minimap_meta.clone() else {
            return Ok(());
        };
        if meta.movie_url.trim().is_empty() {
            return Ok(());
        }

        const MM: &str = "p1.minimapEcho.minimap";
        const PH: &str = "p1.minimapEcho.minimap.mapPlaceholder";

        if self.minimap_movie_sent.as_deref() != Some(meta.movie_url.as_str()) {
            let _ = self.invoke_raw(
                player,
                &format!("{MM}.setMapMovie"),
                &[AsValue::String(meta.movie_url.clone())],
            );
            self.minimap_movie_sent = Some(meta.movie_url.clone());
            self.minimap_fog_applied = false;
            self.minimap_fog_wait_ticks = 0;
            self.minimap_fog_states.clear();
            self.minimap_scale_sent = false;
            self.last_minimap_pose = None;
        }

        if !meta.fog_blobs.is_empty() {
            let ready = if self.minimap_fog_applied {
                true
            } else {
                let ph_w = self.get_number(player, &format!("{PH}._width")).unwrap_or(0.0);
                if ph_w.is_finite() && ph_w > 0.0 {
                    true
                } else {
                    self.minimap_fog_wait_ticks = self.minimap_fog_wait_ticks.saturating_add(1);
                    false
                }
            };
            if ready {
                let first_attach = !self.minimap_fog_applied;
                for blob in &meta.fog_blobs {
                    let desired_uncovered = match uncovered_fog_blobs {
                        None => true,
                        Some(set) => set.contains(blob),
                    };
                    if first_attach || self.minimap_fog_states.get(blob) != Some(&desired_uncovered)
                    {
                        let _ = self.invoke_raw(
                            player,
                            &format!("{MM}.toggleFogOfWarBlob"),
                            &[
                                AsValue::String(blob.clone()),
                                AsValue::Bool(desired_uncovered),
                            ],
                        );
                        self.minimap_fog_states
                            .insert(blob.clone(), desired_uncovered);
                    }
                }
                self.minimap_fog_applied = true;
            }
        }

        let layout = compute_hud_minimap_layout(mm, meta.centre_xy, &meta.static_icons);
        if !self.minimap_scale_sent {
            let _ = self.set_number(player, &format!("{PH}._xscale"), layout.map_scale);
            let _ = self.set_number(player, &format!("{PH}._yscale"), layout.map_scale);
            let _ = self.set_number(player, &format!("{MM}.DirArrow._rotation"), 0.0);
            self.minimap_scale_sent = true;
        }

        let pose = (
            layout.map_x,
            layout.map_y,
            layout.map_rotation,
            layout.north_x,
            layout.north_y,
        );
        let prev_pose = self.last_minimap_pose;
        if prev_pose.is_none_or(|p| (p.0 - pose.0).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._x"), pose.0);
        }
        if prev_pose.is_none_or(|p| (p.1 - pose.1).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._y"), pose.1);
        }
        if prev_pose.is_none_or(|p| (p.2 - pose.2).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{PH}._rotation"), pose.2);
        }
        if prev_pose.is_none_or(|p| (p.3 - pose.3).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{MM}.north._x"), pose.3);
        }
        if prev_pose.is_none_or(|p| (p.4 - pose.4).abs() > 1e-6) {
            let _ = self.set_number(player, &format!("{MM}.north._y"), pose.4);
        }
        self.last_minimap_pose = Some(pose);

        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut added = false;
        for (name, symbol, layer, ix, iy, visible, scale) in layout.icons {
            seen.insert(name.clone());
            let clip = format!("{MM}.{name}");
            if !self.minimap_attached_icons.contains(&name) {
                let depth = MINIMAP_BASE_DEPTH
                    + layer * MINIMAP_LAYER_DEPTHS
                    + (self.minimap_attached_icons.len() as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.attachMovie"),
                    &[
                        AsValue::String(symbol.to_string()),
                        AsValue::String(name.clone()),
                        AsValue::Number(f64::from(depth)),
                    ],
                );
                if symbol == "objective clip" {
                    for sub in ["above", "below", "edgeArrow", "objective.optional"] {
                        let _ = self.set_bool(player, &format!("{clip}.{sub}._visible"), false);
                    }
                }
                self.minimap_attached_icons.insert(name.clone());
                added = true;
            }
            let prev = self.last_minimap_icons.get(&name).copied();
            if prev.is_none_or(|p| p.0 != visible) {
                let _ = self.set_bool(player, &format!("{clip}._visible"), visible);
            }
            if prev.is_none_or(|p| (p.1 - ix).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._x"), ix);
            }
            if prev.is_none_or(|p| (p.2 - iy).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._y"), iy);
            }
            if prev.is_none_or(|p| (p.3 - scale).abs() > 1e-6) {
                let _ = self.set_number(player, &format!("{clip}._xscale"), scale);
                let _ = self.set_number(player, &format!("{clip}._yscale"), scale);
            }
            self.last_minimap_icons.insert(name, (visible, ix, iy, scale));
        }

        // Hide any previously-attached icon slots that are no longer reported this frame.
        let to_hide: Vec<String> = self
            .minimap_attached_icons
            .iter()
            .filter(|name| {
                !seen.contains(*name)
                    && self
                        .last_minimap_icons
                        .get(*name)
                        .is_none_or(|p| p.0)
            })
            .cloned()
            .collect();
        for name in to_hide {
            let _ = self.set_bool(player, &format!("{MM}.{name}._visible"), false);
            if let Some(entry) = self.last_minimap_icons.get_mut(&name) {
                entry.0 = false;
            }
        }

        if added {
            for (idx, top) in ["DirArrow", "north", "flash"].iter().enumerate() {
                let depth = MINIMAP_BASE_DEPTH + 5 * MINIMAP_LAYER_DEPTHS + (idx as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.{top}.swapDepths"),
                    &[AsValue::Number(f64::from(depth))],
                );
            }
        }

        Ok(())
    }

    /// Draws an upward (`^`) or downward (`v`) elevation chevron at `(x, y)` inside `clip_path`
    /// (Lane WD-1, **UNVERIFIED** live).
    fn draw_minimap_chevron(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        x: f64,
        y: f64,
        elevation: MinimapElevation,
        color_rgb: u32,
        scale: f64,
    ) -> Result<(), MovieError> {
        const CHEVRON_ALPHA: f64 = 96.0;
        let dir = match elevation {
            MinimapElevation::Above => -1.0,
            MinimapElevation::Below => 1.0,
            MinimapElevation::Level => return Ok(()),
        };
        let s = scale;
        let pts = [
            (x, y + dir * 4.2 * s),
            (x + 4.0 * s, y - dir * 0.4 * s),
            (x + 2.4 * s, y - dir * 1.7 * s),
            (x, y + dir * 1.4 * s),
            (x - 2.4 * s, y - dir * 1.7 * s),
            (x - 4.0 * s, y - dir * 0.4 * s),
        ];
        self.draw_boss_card_polygon(
            player,
            clip_path,
            color_rgb,
            CHEVRON_ALPHA,
            Some((0.9, 0x081018, 95.0)),
            &pts,
        )
    }

    /// Draws a ground loot rarity dot (diamond) or rarity elevation chevron at `(x, y)` inside
    /// `clip_path` (Lane WD-1, **UNVERIFIED** live).
    fn draw_minimap_loot_marker(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        marker: &ComputedMinimapLootMarker,
    ) -> Result<(), MovieError> {
        const LOOT_ALPHA: f64 = 96.0;
        const LOOT_CHEVRON_SCALE: f64 = 1.0;
        const RADIUS_LEGENDARY: f64 = 3.8;
        const RADIUS_UNCOMMON: f64 = 3.2;
        const RADIUS_COMMON: f64 = 2.6;
        match marker.elevation {
            MinimapElevation::Level => {
                let r = if marker.rarity_tier >= 4 {
                    RADIUS_LEGENDARY
                } else if marker.rarity_tier >= 1 {
                    RADIUS_UNCOMMON
                } else {
                    RADIUS_COMMON
                };
                let pts = [
                    (marker.x, marker.y - r),
                    (marker.x + r, marker.y),
                    (marker.x, marker.y + r),
                    (marker.x - r, marker.y),
                ];
                self.draw_boss_card_polygon(
                    player,
                    clip_path,
                    marker.color_rgb,
                    LOOT_ALPHA,
                    Some((1.0, 0x081018, 95.0)),
                    &pts,
                )
            }
            MinimapElevation::Above | MinimapElevation::Below => self.draw_minimap_chevron(
                player,
                clip_path,
                marker.x,
                marker.y,
                marker.elevation,
                marker.color_rgb,
                LOOT_CHEVRON_SCALE,
            ),
        }
    }

    /// Draws a perimeter-clamped directional objective arrow rotated by `edge.angle_rad`
    /// (computed via `ow_core::num::atan2_f64`) plus an optional inward elevation chevron
    /// (Lane WD-1, **UNVERIFIED** live).
    fn draw_minimap_edge_arrow(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        edge: &ComputedMinimapEdgeArrow,
    ) -> Result<(), MovieError> {
        const EDGE_ARROW_RGB: u32 = 0xFFD838;
        const EDGE_ARROW_ALPHA: f64 = 98.0;
        let c = cos_f64(edge.angle_rad);
        let s = sin_f64(edge.angle_rad);
        let xform = |lx: f64, ly: f64| (edge.x + lx * c - ly * s, edge.y + lx * s + ly * c);
        let pts = [
            xform(6.5, 0.0),
            xform(-3.5, 4.2),
            xform(-1.4, 0.0),
            xform(-3.5, -4.2),
        ];
        self.draw_boss_card_polygon(
            player,
            clip_path,
            EDGE_ARROW_RGB,
            EDGE_ARROW_ALPHA,
            Some((1.0, 0x1A1204, 95.0)),
            &pts,
        )?;
        if edge.elevation != MinimapElevation::Level {
            let (cx, cy) = (edge.x - 7.5 * c, edge.y - 7.5 * s);
            self.draw_minimap_chevron(
                player,
                clip_path,
                cx,
                cy,
                edge.elevation,
                EDGE_ARROW_RGB,
                0.8,
            )?;
        }
        Ok(())
    }

    /// Drives persistent `p1.minimapEcho.minimap.__ow_mm_extra` with additive ground loot rarity
    /// dots, elevation chevrons, and perimeter-clamped off-radar objective directional arrows
    /// (zero per-frame allocations, diff-skipped when unchanged; Lane WD-1, **UNVERIFIED** live).
    fn sync_minimap_extra_overlay(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
        minimap: Option<&HudMinimapState>,
    ) -> Result<(), MovieError> {
        const MM: &str = "p1.minimapEcho.minimap";
        const OVERLAY_CLIP: &str = "p1.minimapEcho.minimap.__ow_mm_extra";
        const OVERLAY_DEPTH: f64 = (MINIMAP_BASE_DEPTH + 4 * MINIMAP_LAYER_DEPTHS + 60) as f64;

        let layout = if allow_visible
            && self.p1_keys.contains("minimapEcho")
            && let (Some(mm), Some(extra)) = (minimap, self.minimap_extra_markers.as_ref())
            && !extra.markers.is_empty()
        {
            Some(compute_hud_minimap_extra_layout(
                mm.player_x,
                mm.player_y,
                extra.player_z,
                mm.yaw_deg,
                &extra.markers,
            ))
        } else {
            None
        };

        let Some(layout) = layout.filter(ComputedMinimapExtraLayout::has_drawable_graphics) else {
            if self.last.minimap_extra_visible == Some(true) && self.last.minimap_extra_created {
                let _ = self.set_bool(player, &format!("{OVERLAY_CLIP}._visible"), false);
            }
            self.last.minimap_extra_visible = Some(false);
            return Ok(());
        };

        if self.last.minimap_extra_failed {
            return Ok(());
        }

        let desired_key = AppliedMinimapExtraKey::from_layout(&layout);
        let key_changed = self.last.minimap_extra_key.as_ref() != Some(&desired_key);
        let vis_changed = self.last.minimap_extra_visible != Some(true);
        if !key_changed && !vis_changed {
            return Ok(());
        }

        if !self.last.minimap_extra_created {
            if self
                .invoke_raw(
                    player,
                    &format!("{MM}.createEmptyMovieClip"),
                    &[
                        AsValue::String(HUD_MINIMAP_OVERLAY_CLIP.to_string()),
                        AsValue::Number(OVERLAY_DEPTH),
                    ],
                )
                .is_err()
                || !self
                    .get_string(player, &format!("{OVERLAY_CLIP}._name"))
                    .ok()
                    .flatten()
                    .is_some_and(|n| !n.is_empty())
            {
                self.last.minimap_extra_failed = true;
                return Ok(());
            }
            // Keep player direction arrow, north compass, and flash stacked strictly above extra markers.
            for (idx, top) in ["DirArrow", "north", "flash"].iter().enumerate() {
                let depth = MINIMAP_BASE_DEPTH + 5 * MINIMAP_LAYER_DEPTHS + (idx as u32);
                let _ = self.invoke_raw(
                    player,
                    &format!("{MM}.{top}.swapDepths"),
                    &[AsValue::Number(f64::from(depth))],
                );
            }
            self.last.minimap_extra_created = true;
        }

        if key_changed {
            self.invoke_raw(player, &format!("{OVERLAY_CLIP}.clear"), &[])?;

            let mut chevron_count = 0usize;
            for loot in &layout.loot_dots {
                self.draw_minimap_loot_marker(player, OVERLAY_CLIP, loot)?;
                if loot.elevation != MinimapElevation::Level {
                    chevron_count += 1;
                }
            }
            const MARKER_CHEVRON_SCALE: f64 = 0.95;
            for marker in &layout.elevation_markers {
                match marker.elevation {
                    MinimapElevation::Above => {
                        self.draw_minimap_chevron(
                            player,
                            OVERLAY_CLIP,
                            marker.x,
                            marker.y - 4.5,
                            MinimapElevation::Above,
                            marker.color_rgb,
                            MARKER_CHEVRON_SCALE,
                        )?;
                        chevron_count += 1;
                    }
                    MinimapElevation::Below => {
                        self.draw_minimap_chevron(
                            player,
                            OVERLAY_CLIP,
                            marker.x,
                            marker.y + 4.5,
                            MinimapElevation::Below,
                            marker.color_rgb,
                            MARKER_CHEVRON_SCALE,
                        )?;
                        chevron_count += 1;
                    }
                    MinimapElevation::Level => {}
                }
            }
            for edge in &layout.edge_objectives {
                self.draw_minimap_edge_arrow(player, OVERLAY_CLIP, edge)?;
                if edge.elevation != MinimapElevation::Level {
                    chevron_count += 1;
                }
            }

            // Expose lightweight inspectable summary fields on `__ow_mm_extra`.
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.lootCount"),
                layout.loot_dots.len() as f64,
            )?;
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.chevronCount"),
                chevron_count as f64,
            )?;
            self.set_number(
                player,
                &format!("{OVERLAY_CLIP}.edgeArrowCount"),
                layout.edge_objectives.len() as f64,
            )?;
            if let Some(first_edge) = layout.edge_objectives.first() {
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0Angle"),
                    first_edge.angle_deg,
                )?;
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0X"),
                    first_edge.x,
                )?;
                self.set_number(
                    player,
                    &format!("{OVERLAY_CLIP}.edgeArrow0Y"),
                    first_edge.y,
                )?;
            }

            self.last.minimap_extra_key = Some(desired_key);
        }

        if vis_changed {
            self.set_bool(player, &format!("{OVERLAY_CLIP}._visible"), true)?;
            self.last.minimap_extra_visible = Some(true);
        }

        Ok(())
    }

    fn sync_target_enemy_bar(
        &mut self,
        player: &mut RuffleMoviePlayer,
        target: Option<&TargetEnemyHudState>,
        target_is_badass: bool,
    ) -> Result<(), MovieError> {
        let desired = target.map(|t| {
            let color = t.threat.text_color_hex();
            let name_trimmed = t.display_name.trim();
            // `WillowHUDGFxMovie.UpdateTargetInformation` formats `elevel` two-digit zero-padded (`%02d`;
            // `docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`, UNVERIFIED live).
            let level_str = format_level_text(t.level.max(1));
            let health_frame = enemy_bar_frame_down(t.health_frac);
            let shield_target = if health_frame < 100
                && t.has_shield
                && t.shield_frac.is_finite()
                && t.shield_frac > 0.0
            {
                BarTarget::Frame(enemy_bar_frame_down(t.shield_frac))
            } else {
                BarTarget::Label("none")
            };
            let is_badass =
                target_is_badass || name_trimmed.to_ascii_lowercase().contains("badass");
            AppliedTargetEnemy {
                name_html: format_willow_compact_html(name_trimmed, 18, color, "left"),
                level_html: format_willow_compact_html(&level_str, 22, color, "right"),
                health_frame,
                health_kind: t.health_kind,
                shield_target,
                threat: t.threat,
                is_badass,
            }
        });
        if self.ring_fading_out && desired.is_none() && self.ring_fade_remaining_sec <= 0.0 {
            if self.p1_keys.contains("ring") {
                self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
                self.set_bool(player, "p1.ring._visible", false)?;
            }
            self.ring_fading_out = false;
        }
        if self.last.target_enemy.as_ref() == Some(&desired) {
            return Ok(());
        }
        if self.p1_keys.contains("ring") {
            let had_prev = self.last.target_enemy.is_some();
            let prev = self.last.target_enemy.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    self.ring_fading_out = false;
                    self.ring_fade_remaining_sec = 0.0;
                    let was_shown = prev.is_some();
                    let threat_changed = prev.is_none_or(|p| p.threat != cur.threat);
                    let name_changed = threat_changed || prev.is_none_or(|p| p.name_html != cur.name_html);
                    let level_changed = threat_changed || prev.is_none_or(|p| p.level_html != cur.level_html);
                    let health_changed = prev.is_none_or(|p| p.health_frame != cur.health_frame);
                    let health_kind_changed =
                        health_changed || prev.is_none_or(|p| p.health_kind != cur.health_kind);
                    let shield_changed = prev.is_none_or(|p| p.shield_target != cur.shield_target);
                    let badass_changed = prev.is_none_or(|p| p.is_badass != cur.is_badass);

                    if !was_shown {
                        if self.use_ring_transitions {
                            self.goto_and_play_label(player, Some("p1.ring"), "go")?;
                        } else {
                            self.goto_and_stop_label(player, Some("p1.ring"), "full")?;
                        }
                        self.set_bool(player, "p1.ring._visible", true)?;
                        // Frame 1 (`"none"`) DoAction sets `health._visible = false`; jumping straight to
                        // `"full"` skips Frame 2 (`"go"`), so restore `health._visible = true` synchronously.
                        self.set_bool(player, "p1.ring.health._visible", true)?;
                        self.set_bool(player, "p1.ring.npc._visible", false)?;
                        self.set_bool(player, "p1.ring.minibar._visible", false)?;
                        let _ = self.goto_and_stop_frame(player, Some("p1.ring.health.enemyheal"), 1);
                    }
                    if !was_shown || badass_changed {
                        self.set_bool(player, "p1.ring.champion._visible", cur.is_badass)?;
                    }
                    if threat_changed {
                        match cur.threat.frame_label() {
                            Some(lbl) => {
                                self.goto_and_stop_label(player, Some("p1.ring.dangerous"), lbl)?;
                            }
                            None => {
                                self.goto_and_stop_frame(player, Some("p1.ring.dangerous"), 1)?;
                            }
                        }
                    }
                    if name_changed {
                        self.set_bool(player, "p1.ring.dangerous.ename.html", true)?;
                        self.set_string(player, "p1.ring.dangerous.ename.htmlText", &cur.name_html)?;
                        let text_w = self.get_number(player, "p1.ring.dangerous.ename.textWidth")?;
                        if text_w.is_finite() && text_w > 0.0 {
                            self.set_number(player, "p1.ring.dangerous.TextBkgd._width", 77.0 + text_w)?;
                        }
                    }
                    if level_changed {
                        self.set_bool(player, "p1.ring.dangerous.elevel.html", true)?;
                        self.set_string(player, "p1.ring.dangerous.elevel.htmlText", &cur.level_html)?;
                    }
                    if health_changed {
                        self.goto_and_stop_frame(player, Some("p1.ring.health"), cur.health_frame)?;
                    }
                    if health_kind_changed && cur.health_frame < 100 {
                        self.goto_and_stop_label(
                            player,
                            Some("p1.ring.health.bar"),
                            cur.health_kind.bar_frame_label(),
                        )?;
                    }
                    if shield_changed {
                        self.apply_bar_target(player, "p1.ring.shield", &cur.shield_target)?;
                        self.set_bool(
                            player,
                            "p1.ring.shield._visible",
                            !matches!(cur.shield_target, BarTarget::Label("none")),
                        )?;
                    }
                }
                None => {
                    if prev.is_some() && self.use_ring_transitions {
                        self.goto_and_play_label(player, Some("p1.ring"), "fade")?;
                        self.ring_fading_out = true;
                        self.ring_fade_remaining_sec = HUD_RING_FADE_DURATION_SEC;
                    } else if prev.is_some() || !had_prev {
                        self.goto_and_stop_label(player, Some("p1.ring"), "none")?;
                        self.set_bool(player, "p1.ring._visible", false)?;
                        self.ring_fading_out = false;
                        self.ring_fade_remaining_sec = 0.0;
                    }
                }
            }
        }
        self.last.target_enemy = Some(desired);
        Ok(())
    }

    fn sync_boss_enemy_bar(
        &mut self,
        player: &mut RuffleMoviePlayer,
        boss: Option<&BossEnemyHudState>,
    ) -> Result<(), MovieError> {
        let desired = boss.map(|b| {
            let name_trimmed = b.display_name.trim();
            let level_str = format_level_text(b.level.max(1));
            let shield_frame = if b.has_shield && b.shield_frac.is_finite() && b.shield_frac > 0.0 {
                Some(enemy_bar_frame_down(b.shield_frac))
            } else {
                None
            };
            AppliedBossEnemy {
                name_html: format_willow_compact_html(name_trimmed, 21, "#FFFFFF", "left"),
                level_html: format_willow_compact_html(&level_str, 21, "#FFFFFF", "right"),
                health_frame: enemy_bar_frame_down(b.health_frac),
                shield_frame,
            }
        });
        if self.last.boss_enemy.as_ref() == Some(&desired) {
            return Ok(());
        }
        if self.p1_keys.contains("bossModule") {
            let had_prev = self.last.boss_enemy.is_some();
            let prev = self.last.boss_enemy.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    let was_shown = prev.is_some();
                    let name_changed = prev.is_none_or(|p| p.name_html != cur.name_html);
                    let level_changed = prev.is_none_or(|p| p.level_html != cur.level_html);
                    let health_changed = prev.is_none_or(|p| p.health_frame != cur.health_frame);
                    let shield_changed = prev.is_none_or(|p| p.shield_frame != cur.shield_frame);

                    if !was_shown {
                        self.set_bool(player, "p1.bossModule._visible", true)?;
                    }
                    if name_changed {
                        self.set_bool(player, "p1.bossModule.bossName.html", true)?;
                        self.set_string(player, "p1.bossModule.bossName.htmlText", &cur.name_html)?;
                    }
                    if level_changed {
                        self.set_bool(player, "p1.bossModule.bossLevel.html", true)?;
                        self.set_string(player, "p1.bossModule.bossLevel.htmlText", &cur.level_html)?;
                    }
                    if health_changed {
                        self.goto_and_stop_frame(
                            player,
                            Some("p1.bossModule.bossBar"),
                            cur.health_frame,
                        )?;
                    }
                    if shield_changed {
                        match cur.shield_frame {
                            Some(frame) => {
                                self.set_bool(player, "p1.bossModule.bossShield._visible", true)?;
                                self.goto_and_stop_frame(
                                    player,
                                    Some("p1.bossModule.bossShield"),
                                    frame,
                                )?;
                            }
                            None => {
                                self.set_bool(player, "p1.bossModule.bossShield._visible", false)?;
                            }
                        }
                    }
                }
                None => {
                    if prev.is_some() || !had_prev {
                        self.set_bool(player, "p1.bossModule._visible", false)?;
                    }
                }
            }
        }
        self.last.boss_enemy = Some(desired);
        Ok(())
    }

    fn sync_world_discovery(
        &mut self,
        player: &mut RuffleMoviePlayer,
        discovery: Option<&WorldDiscoveryHudState>,
    ) -> Result<(), MovieError> {
        let desired = discovery.and_then(|d| {
            let area = d.area_name.trim();
            if d.sequence_id == 0 || area.is_empty() {
                return None;
            }
            // Enforce ~3.5 s display window per `sequence_id` so area discovery banners
            // (`YOU HAVE DISCOVERED ...`) auto-expire cleanly rather than sticking indefinitely
            // while walking around (lane W4-ECHO-TRACKER-OVERLAP; UNVERIFIED live).
            match self.world_discovery_elapsed {
                Some((seq, elapsed)) if seq == d.sequence_id => {
                    if elapsed >= HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC {
                        return None;
                    }
                }
                _ => {
                    self.world_discovery_elapsed = Some((d.sequence_id, 0.0));
                }
            }
            let header = d
                .discovered_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(DEFAULT_WORLD_DISCOVERY_LABEL);
            Some(AppliedWorldDiscovery {
                area_html: format_willow_compact_html(area, 58, "#D6F5F5", "center"),
                discovered_html: format_willow_body_html(header, 18, "#FFFFFF", "left"),
                is_first_discovery: d.is_first_discovery,
                sequence_id: d.sequence_id,
            })
        });
        if discovery.is_none_or(|d| d.sequence_id == 0 || d.area_name.trim().is_empty()) {
            self.world_discovery_elapsed = None;
        }
        if self.last.world_discovery.as_ref() == Some(&desired) {
            return Ok(());
        }

        if self.p1_keys.contains("WorldDiscovery") {
            let prev = self.last.world_discovery.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    let frame_label = if cur.is_first_discovery { "go" } else { "revisit" };
                    self.set_bool(player, "p1.WorldDiscovery._visible", true)?;
                    self.goto_and_play_label(player, Some("p1.WorldDiscovery"), frame_label)?;
                    self.set_bool(player, "p1.WorldDiscovery.LocationName._visible", true)?;
                    if cur.is_first_discovery {
                        self.set_bool(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered._visible",
                            true,
                        )?;
                        self.set_bool(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered.discoveredText.html",
                            true,
                        )?;
                        self.set_string(
                            player,
                            "p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText",
                            &cur.discovered_html,
                        )?;
                    }
                    self.set_bool(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.html",
                        true,
                    )?;
                    self.set_string(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.htmlText",
                        &cur.area_html,
                    )?;

                    // Expand `LocationName.inner.DispText._height` by `+30.0` relative to its cached
                    // baseline / `textHeight` (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`;
                    // caching baseline avoids compounding `+30.0` across repeated triggers).
                    let base_h = match self.last.world_discovery_disp_base_height {
                        Some(h) => Some(h),
                        None => {
                            let h = self.get_number(
                                player,
                                "p1.WorldDiscovery.LocationName.inner.DispText._height",
                            )?;
                            if h.is_finite() && h > 0.0 {
                                self.last.world_discovery_disp_base_height = Some(h);
                                Some(h)
                            } else {
                                None
                            }
                        }
                    };
                    let text_h = self.get_number(
                        player,
                        "p1.WorldDiscovery.LocationName.inner.DispText.textHeight",
                    )?;
                    let target_h = if text_h.is_finite() && text_h > 0.0 {
                        let expanded = text_h + WORLD_DISCOVERY_DISP_HEIGHT_PAD;
                        Some(base_h.map_or(expanded, |b| (b + WORLD_DISCOVERY_DISP_HEIGHT_PAD).max(expanded)))
                    } else {
                        base_h.map(|b| b + WORLD_DISCOVERY_DISP_HEIGHT_PAD)
                    };
                    if let Some(h) = target_h {
                        self.set_number(
                            player,
                            "p1.WorldDiscovery.LocationName.inner.DispText._height",
                            h,
                        )?;
                    }
                }
                None => {
                    if prev.is_some() {
                        self.goto_and_stop_label(player, Some("p1.WorldDiscovery"), "stop")?;
                        self.set_bool(player, "p1.WorldDiscovery._visible", false)?;
                    }
                }
            }
        }
        self.last.world_discovery = Some(desired);
        Ok(())
    }

    fn sync_echo_caller(
        &mut self,
        player: &mut RuffleMoviePlayer,
        echo: Option<&EchoCallerHudState>,
    ) -> Result<(), MovieError> {
        let prev_is_angel = self
            .last
            .echo_caller
            .as_ref()
            .and_then(|o| o.as_ref())
            .is_some_and(|p| p.is_angel);

        let desired = echo.and_then(|e| {
            if !e.active {
                return None;
            }
            let caller_trimmed = e.caller_name.trim();
            // Confirmed live in `ORACLE-LIVE-1` (`angel_vog.json` `peak_sample.hud_echo`,
            // `ref_angel_live.png`): while Voice-of-God callers (`Angel` / `Lilith`) speak via
            // screen-space `Part_VoG_Echo` (`AngelVogPass`), `p1.minimapEcho.echo` stays idle on
            // Frame 1 with empty `name.text` and zero procedural cartoon portrait.
            if self.use_screen_space_vog_overlay && is_vog_echo_caller(caller_trimmed) {
                return None;
            }
            let is_angel = caller_trimmed.eq_ignore_ascii_case("Angel");
            if is_angel && !prev_is_angel {
                // Briefly pulse ECHO static interference on Angel entry when legacy procedural
                // stand-in mode (`use_screen_space_vog_overlay == false`) is explicitly enabled
                // (**UNVERIFIED** clean-room stand-in pending Bink 2).
                self.angel_static_remaining_sec = HUD_ANGEL_ENTRY_STATIC_SEC;
            } else if !is_angel {
                self.angel_static_remaining_sec = 0.0;
            }
            let effective_static =
                e.static_interference || (is_angel && self.angel_static_remaining_sec > 0.0);
            let portrait_url = match e.portrait_url.as_deref() {
                Some(raw) => validate_echo_portrait_url(raw).unwrap_or_else(|_| {
                    ow_assets::swf_movie::ECHO_GENERIC_PORTRAIT_REL_URL.to_string()
                }),
                None => ow_assets::swf_movie::resolve_echo_portrait_url(caller_trimmed),
            };
            Some(AppliedEchoCaller {
                name_html: format_willow_compact_html(caller_trimmed, 19, "#B2E7F2", "center"),
                portrait_url,
                static_interference: effective_static,
                is_angel,
            })
        });
        if desired.is_none() {
            self.angel_static_remaining_sec = 0.0;
        }
        if self.last.echo_caller.as_ref() == Some(&desired)
            && self.echo_active == desired.is_some()
        {
            // While `p1.minimapEcho.echo` plays its `go` slide-in timeline (`F2..F8`), Flash
            // timeline keyframes can re-show `avatar` or finalize `background` bounds — keep
            // `avatar` hidden and redraw `__ow_angel_holo` cleanly once the clip settles (`F8`).
            if self.p1_keys.contains("minimapEcho")
                && desired.as_ref().is_some_and(|cur| cur.is_angel)
            {
                let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", false);
                if !self.last.angel_holo_settled {
                    let cur_frame = self
                        .get_number(player, "p1.minimapEcho.echo._currentframe")
                        .ok()
                        .filter(|f| f.is_finite());
                    if cur_frame.is_some_and(|f| f >= 7.5) {
                        self.last.angel_holo_visible = None;
                        self.sync_angel_hologram(player, true)?;
                        self.last.angel_holo_settled = true;
                    }
                }
            }
            return Ok(());
        }

        if self.p1_keys.contains("minimapEcho") {
            let prev = self.last.echo_caller.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    self.echo_closing = false;
                    self.echo_closing_remaining_sec = 0.0;
                    let was_active = prev.is_some();
                    let name_changed = prev.is_none_or(|p| p.name_html != cur.name_html);
                    let portrait_changed = prev.is_none_or(|p| p.portrait_url != cur.portrait_url);
                    let static_changed =
                        prev.is_none_or(|p| p.static_interference != cur.static_interference);

                    if !was_active {
                        self.set_bool(player, "p1.minimapEcho.echo._visible", true)?;
                        self.goto_and_play_label(player, Some("p1.minimapEcho.echo"), "go")?;
                    }
                    if name_changed {
                        self.set_bool(player, "p1.minimapEcho.echo.name.html", true)?;
                        self.set_string(
                            player,
                            "p1.minimapEcho.echo.name.htmlText",
                            &cur.name_html,
                        )?;
                    }
                    if portrait_changed {
                        if cur.is_angel {
                            // Real BL2 plays a Bink 2 (`KB2j`) video for Angel rather than a SWF
                            // portrait; unload any prior SWF in `avatar.avatars` so generic green
                            // waveform bars (`Echo-Generic.swf`) never draw over `__ow_angel_holo`
                            // (**UNVERIFIED** clean-room stand-in pending Bink 2 video support).
                            let _ = self.invoke_raw(
                                player,
                                "p1.minimapEcho.echo.avatar.avatars.unloadMovie",
                                &[],
                            );
                        } else {
                            self.invoke_raw(
                                player,
                                "p1.minimapEcho.echo.avatar.avatars.loadMovie",
                                &[AsValue::String(cur.portrait_url.clone())],
                            )?;
                        }
                    }
                    if static_changed {
                        if cur.static_interference {
                            self.goto_and_stop_label(
                                player,
                                Some("p1.minimapEcho.echo.background"),
                                "static",
                            )?;
                        } else {
                            self.goto_and_stop_frame(
                                player,
                                Some("p1.minimapEcho.echo.background"),
                                1,
                            )?;
                        }
                    }
                    self.sync_angel_hologram(player, cur.is_angel)?;
                }
                None => {
                    let had_prev = prev.is_some();
                    self.sync_angel_hologram(player, false)?;
                    if had_prev {
                        if self.last.hud_booted != Some(false) {
                            // Play `p1.minimapEcho.echo` `"out"` (`F9..F14`, 6 frames @ 24 fps = 0.25 s)
                            // and defer `echo._visible = false` until the close animation completes.
                            self.goto_and_play_label(player, Some("p1.minimapEcho.echo"), "out")?;
                            self.echo_closing = true;
                            self.echo_closing_remaining_sec = HUD_ECHO_OUT_DURATION_SEC;
                        } else {
                            self.set_bool(player, "p1.minimapEcho.echo._visible", false)?;
                            self.echo_closing = false;
                            self.echo_closing_remaining_sec = 0.0;
                        }
                    }
                }
            }
        }
        self.sync_mission_notifications_echo_offset(player, desired.is_some())?;
        self.last.echo_caller = Some(desired);
        Ok(())
    }

    /// Resolves the ECHO portrait window rectangle `(x, y, width, height)` inside
    /// `p1.minimapEcho.echo`'s local coordinate space, clamped cleanly clear of
    /// `p1.minimapEcho.echo.name` so the caller nameplate stays unobstructed (**UNVERIFIED**
    /// clean-room stand-in pending Bink 2 video support).
    fn resolve_echo_portrait_rect(&mut self, player: &mut RuffleMoviePlayer) -> (f64, f64, f64, f64) {
        let mut rect: Option<(f64, f64, f64, f64)> = None;
        for (child, inset) in [
            ("p1.minimapEcho.echo.background", 8.0_f64),
            ("p1.minimapEcho.echo.avatar", 0.0_f64),
        ] {
            if let Ok(Some(b)) = player.get_bounds(self.movie, child) {
                self.avm_calls_total += 1;
                if b.x_min.is_finite()
                    && b.x_max.is_finite()
                    && b.y_min.is_finite()
                    && b.y_max.is_finite()
                {
                    let cx = self.get_number(player, &format!("{child}._x")).unwrap_or(0.0);
                    let cy = self.get_number(player, &format!("{child}._y")).unwrap_or(0.0);
                    let xs = self.get_number(player, &format!("{child}._xscale")).unwrap_or(100.0);
                    let ys = self.get_number(player, &format!("{child}._yscale")).unwrap_or(100.0);
                    let sx = if xs.is_finite() && xs > 0.0 { xs / 100.0 } else { 1.0 };
                    let sy = if ys.is_finite() && ys > 0.0 { ys / 100.0 } else { 1.0 };
                    let x0 = (if cx.is_finite() { cx } else { 0.0 }) + b.x_min * sx + inset;
                    let y0 = (if cy.is_finite() { cy } else { 0.0 }) + b.y_min * sy + inset;
                    let w = (b.x_max - b.x_min) * sx - inset * 2.0;
                    let h = (b.y_max - b.y_min) * sy - inset * 2.0;
                    if w >= 24.0 && h >= 24.0 {
                        rect = Some((x0, y0, w, h));
                        break;
                    }
                }
            }
        }
        // Fallback portrait box inside `p1.minimapEcho.echo` when dynamic bounds are unavailable
        // (UNVERIFIED clean-room stand-in).
        let (mut x0, mut y0, mut w, mut h) = rect.unwrap_or((12.0, 10.0, 108.0, 96.0));
        if let Ok(name_y) = self.get_number(player, "p1.minimapEcho.echo.name._y")
            && name_y.is_finite()
        {
            let name_h = self
                .get_number(player, "p1.minimapEcho.echo.name._height")
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .unwrap_or(24.0);
            let center_y = y0 + h * 0.5;
            if name_y >= center_y {
                let max_bottom = name_y - 3.0;
                if y0 + h > max_bottom {
                    h = (max_bottom - y0).max(24.0);
                }
            } else {
                let min_top = name_y + name_h + 3.0;
                if y0 < min_top {
                    let bottom = y0 + h;
                    y0 = min_top;
                    h = (bottom - y0).max(24.0);
                }
            }
        }
        if !x0.is_finite() || !y0.is_finite() || !w.is_finite() || !h.is_finite() {
            x0 = 12.0;
            y0 = 10.0;
            w = 108.0;
            h = 96.0;
        }
        (x0, y0, w, h)
    }

    /// Shows or hides the clean-room procedural Angel hologram (`p1.minimapEcho.echo.__ow_angel_holo`)
    /// inside the ECHO portrait window. Real BL2 plays Bink 2 (`KB2j`) video for Angel (no MIT
    /// decoder); this procedural holographic blue silhouette + scanlines + glowing cyan visor/eyes
    /// replaces the blank green generic waveform while keeping `"Angel"`'s nameplate unobstructed
    /// and hides immediately when another caller speaks or ECHO closes (**UNVERIFIED** clean-room
    /// stand-in pending Bink 2 video support).
    fn sync_angel_hologram(
        &mut self,
        player: &mut RuffleMoviePlayer,
        show: bool,
    ) -> Result<(), MovieError> {
        const HOLO_NAME: &str = "__ow_angel_holo";
        const HOLO_PATH: &str = "p1.minimapEcho.echo.__ow_angel_holo";
        const HOLO_DEPTH: f64 = 16000.0;

        if !show {
            self.last.angel_holo_settled = false;
            if self.last.angel_holo_visible == Some(true) {
                if self.last.angel_holo_created {
                    let _ = self.set_bool(player, &format!("{HOLO_PATH}._visible"), false);
                }
                let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", true);
                self.last.angel_holo_visible = Some(false);
            }
            return Ok(());
        }

        if self.last.angel_holo_failed {
            return Ok(());
        }
        if !self.last.angel_holo_created {
            if self
                .invoke_raw(
                    player,
                    "p1.minimapEcho.echo.createEmptyMovieClip",
                    &[AsValue::String(HOLO_NAME.to_string()), AsValue::Number(HOLO_DEPTH)],
                )
                .is_err()
            {
                self.last.angel_holo_failed = true;
                return Ok(());
            }
            self.last.angel_holo_created = true;
        }

        let _ = self.set_bool(player, "p1.minimapEcho.echo.avatar._visible", false);
        if self.last.angel_holo_visible != Some(true) {
            let (bx, by, bw, bh) = self.resolve_echo_portrait_rect(player);
            self.draw_angel_hologram_graphics(player, HOLO_PATH, bx, by, bw, bh)?;
            self.set_bool(player, &format!("{HOLO_PATH}._visible"), true)?;
            self.last.angel_holo_visible = Some(true);
            let cur_frame = self
                .get_number(player, "p1.minimapEcho.echo._currentframe")
                .ok()
                .filter(|f| f.is_finite());
            self.last.angel_holo_settled = cur_frame.is_some_and(|f| f >= 7.5);
        }
        Ok(())
    }

    /// Draws the clean-room procedural holographic Angel silhouette, glowing cyan visor/eyes, and
    /// scanlines into `clip_path` inside `(bx, by, bw, bh)` (**UNVERIFIED** clean-room stand-in
    /// pending Bink 2 video support).
    fn draw_angel_hologram_graphics(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        bx: f64,
        by: f64,
        bw: f64,
        bh: f64,
    ) -> Result<(), MovieError> {
        let px = |u: f64| bx + bw * u;
        let py = |v: f64| by + bh * v;

        self.invoke_raw(player, &format!("{clip_path}.clear"), &[])?;

        // 1) Deep holographic sapphire viewport backing with cyan telemetry border.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x061A36,
            92.0,
            Some((1.5, 0x38D8FF, 90.0)),
            &[
                (px(0.0), py(0.0)),
                (px(1.0), py(0.0)),
                (px(1.0), py(1.0)),
                (px(0.0), py(1.0)),
            ],
        )?;
        // Soft inner glow vignette panel.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x0C3464,
            52.0,
            None,
            &[
                (px(0.06), py(0.06)),
                (px(0.94), py(0.06)),
                (px(0.94), py(0.94)),
                (px(0.06), py(0.94)),
            ],
        )?;

        // 2) Translucent holographic aura diamond behind the silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x1BA8F0,
            28.0,
            Some((1.0, 0x5CEEFF, 45.0)),
            &[
                (px(0.50), py(0.08)),
                (px(0.84), py(0.46)),
                (px(0.50), py(0.90)),
                (px(0.16), py(0.46)),
            ],
        )?;

        // 3) Shoulders / collar silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x166EC0,
            84.0,
            Some((1.2, 0x5AE6FF, 88.0)),
            &[
                (px(0.14), py(0.97)),
                (px(0.22), py(0.75)),
                (px(0.39), py(0.66)),
                (px(0.61), py(0.66)),
                (px(0.78), py(0.75)),
                (px(0.86), py(0.97)),
            ],
        )?;
        // Inner collar chevron highlight.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x3CC8FF,
            46.0,
            None,
            &[
                (px(0.34), py(0.72)),
                (px(0.50), py(0.86)),
                (px(0.66), py(0.72)),
                (px(0.58), py(0.68)),
                (px(0.50), py(0.78)),
                (px(0.42), py(0.68)),
            ],
        )?;

        // 4) Neck + swept holographic hair/crown framing silhouette.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x1B82D8,
            88.0,
            None,
            &[
                (px(0.43), py(0.54)),
                (px(0.57), py(0.54)),
                (px(0.59), py(0.70)),
                (px(0.41), py(0.70)),
            ],
        )?;
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x10549E,
            86.0,
            Some((1.0, 0x4CE2FF, 76.0)),
            &[
                (px(0.28), py(0.62)),
                (px(0.24), py(0.38)),
                (px(0.31), py(0.17)),
                (px(0.50), py(0.11)),
                (px(0.69), py(0.17)),
                (px(0.76), py(0.38)),
                (px(0.72), py(0.62)),
                (px(0.63), py(0.55)),
                (px(0.65), py(0.32)),
                (px(0.50), py(0.21)),
                (px(0.35), py(0.32)),
                (px(0.37), py(0.55)),
            ],
        )?;

        // 5) Luminous holographic face contour.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x2AA8EE,
            88.0,
            Some((1.2, 0x8AF4FF, 84.0)),
            &[
                (px(0.35), py(0.30)),
                (px(0.42), py(0.20)),
                (px(0.58), py(0.20)),
                (px(0.65), py(0.30)),
                (px(0.63), py(0.48)),
                (px(0.55), py(0.58)),
                (px(0.45), py(0.58)),
                (px(0.37), py(0.48)),
            ],
        )?;

        // 6) Translucent glowing cyan visor band + left/right glowing cyan-white eyes.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0x5CEEFF,
            44.0,
            Some((0.8, 0x9EFAFF, 75.0)),
            &[
                (px(0.32), py(0.35)),
                (px(0.68), py(0.35)),
                (px(0.66), py(0.43)),
                (px(0.34), py(0.43)),
            ],
        )?;
        // Left eye.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0xE0FFFF,
            98.0,
            Some((1.0, 0x38E8FF, 100.0)),
            &[
                (px(0.38), py(0.39)),
                (px(0.43), py(0.365)),
                (px(0.475), py(0.39)),
                (px(0.43), py(0.415)),
            ],
        )?;
        // Right eye.
        self.draw_boss_card_polygon(
            player,
            clip_path,
            0xE0FFFF,
            98.0,
            Some((1.0, 0x38E8FF, 100.0)),
            &[
                (px(0.525), py(0.39)),
                (px(0.57), py(0.365)),
                (px(0.62), py(0.39)),
                (px(0.57), py(0.415)),
            ],
        )?;

        // 7) Holographic horizontal scanlines across the portrait frame.
        self.invoke_raw(
            player,
            &format!("{clip_path}.lineStyle"),
            &[
                AsValue::Number(1.0),
                AsValue::Number(f64::from(0x7CF4FFu32)),
                AsValue::Number(28.0),
            ],
        )?;
        const SCANLINE_COUNT: usize = 11;
        for i in 1..=SCANLINE_COUNT {
            let v = (i as f64) / ((SCANLINE_COUNT + 1) as f64);
            let sy = py(v);
            self.invoke_raw(
                player,
                &format!("{clip_path}.moveTo"),
                &[AsValue::Number(px(0.03)), AsValue::Number(sy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(px(0.97)), AsValue::Number(sy)],
            )?;
        }

        // 8) Corner holographic telemetry bracket ticks.
        self.invoke_raw(
            player,
            &format!("{clip_path}.lineStyle"),
            &[
                AsValue::Number(1.5),
                AsValue::Number(f64::from(0x8CF6FFu32)),
                AsValue::Number(90.0),
            ],
        )?;
        let tick_w = (bw * 0.11).clamp(6.0, 14.0);
        let tick_h = (bh * 0.11).clamp(6.0, 14.0);
        for (cx, cy, dx, dy) in [
            (bx + 3.0, by + 3.0, tick_w, tick_h),
            (bx + bw - 3.0, by + 3.0, -tick_w, tick_h),
            (bx + 3.0, by + bh - 3.0, tick_w, -tick_h),
            (bx + bw - 3.0, by + bh - 3.0, -tick_w, -tick_h),
        ] {
            self.invoke_raw(
                player,
                &format!("{clip_path}.moveTo"),
                &[AsValue::Number(cx + dx), AsValue::Number(cy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(cx), AsValue::Number(cy)],
            )?;
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(cx), AsValue::Number(cy + dy)],
            )?;
        }
        Ok(())
    }

    /// Drives BL2's native 38-frame XP gain callout (`p1.xp`, Sprite `640`) when present on real
    /// `UI_HUD/HUD.swf`, falling back to `_root.__ow_xp_popups` only on synthetic movies lacking
    /// `p1.xp`.
    ///
    /// Confirmed live in `ORACLE-LIVE-1` (`ref_xp_popup.png`, `ref_xp_popup_t2.png`,
    /// `ref_xp_popup_t3.png`, `glacial_world_truth.json` `xp_trace`):
    /// - Exact text format: `"<N>xp"` (lowercase `xp`, no `+` prefix, no space; white `#FFFFFF`
    /// Drives BL2's native 38-frame XP gain callout (`p1.xp`, Sprite `640`) when present on real
    /// `UI_HUD/HUD.swf`, falling back to `_root.__ow_xp_popups` only on synthetic SWFs that omit
    /// `p1.xp`.
    ///
    /// Confirmed live in `ORACLE-LIVE-1` (`ref_xp_popup.png`, `ref_xp_popup_t2.png`,
    /// `ref_xp_popup_t3.png`, `glacial_world_truth.json` `xp_trace`):
    /// - Format: `p1.xp.xp.xp.text = "<N>xp"` (lowercase `xp`, no `+`, no space, `#FFFFFF`
    ///   `$WillowBody` size `21`, centered, `LEADING="6"`, crisp black outline via `GlowFilter`).
    /// - Trajectory: `p1.xp` pops visible below screen center (`F6..F9` pure-white `140% -> 100%`
    ///   elastic pop-in with zero yellow flash artifacts), holds steady (`F9..F20`), swoops
    ///   downward into `p1.xpbar` while shrinking `100% -> 80%` (`F21..F32`), flashes white and
    ///   triggers `p1.xpbar.xpbkgd.gotoAndPlay("go")` on `F35`, and hides cleanly on `F38 -> F1`.
    fn sync_xp_popups(
        &mut self,
        player: &mut RuffleMoviePlayer,
        popups: &[(u32, f32)],
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const ROOT: &str = "__ow_xp_popups";
        const ROOT_DEPTH: f64 = 19_200.0;
        const FIELD_W: f64 = 320.0;
        const FIELD_H: f64 = 38.0;
        // Live `ORACLE-LIVE-1` (`ref_xp_popup.png`, `glacial_world_truth.json` `xp_trace`):
        // `p1._x (216.05) + p1.xp._x (291.95) + p1.xp.xp._x (-4.0) + 94.5 = 598.5` stage X.
        const CENTER_X: f64 = 598.5;
        // Live `ORACLE-LIVE-1` (`ref_xp_popup.png` -> `t2` -> `t3`, `xp_trace`) vertical motion
        // on 720p stage: starts below crosshair (`y = 384`), holds across `t = 0.0..=0.50`,
        // swoops downward into `p1.xpbar` (`y = 618`) across `t = 0.50..=0.86`, and absorbs/fades
        // across `t = 0.86..=1.0`.
        const START_Y: f64 = 384.0;
        const END_Y: f64 = 618.0;
        const STACK_STEP_Y: f64 = 26.0;
        const FONT_SIZE_PX: u32 = 21;
        // Real 38-frame `UI_HUD/HUD.swf` `Sprite 640` Frame 6: `140%` elastic peak with pure white
        // color transform (`mult=128, add=128` -> `#FFFFFF`, zero yellow pixels), settling smoothly
        // `F6 -> F9` (100%), holding `F9..F20`, dropping `F21..F32`, flashing `F33..F37`, hiding `F38`.
        const REAL_XP_START_FRAME: u32 = 6;

        let mut valid: Vec<(usize, u32, f32)> = Vec::with_capacity(popups.len().min(HUD_MAX_XP_POPUPS));
        if allow_visible {
            for (idx, &(amount, age)) in popups.iter().enumerate() {
                if valid.len() >= HUD_MAX_XP_POPUPS {
                    break;
                }
                if amount == 0 || !age.is_finite() || !(0.0..=1.0).contains(&age) {
                    continue;
                }
                valid.push((idx, amount, age));
            }
        }
        // Order newest-first (smallest age) so we immediately identify the freshest XP gain.
        valid.sort_by(|a, b| a.2.total_cmp(&b.2).then_with(|| a.0.cmp(&b.0)));

        // Primary path: real `UI_HUD/HUD.swf` native 38-frame `p1.xp` clip (Sprite 640).
        if self.p1_keys.contains("xp") {
            if self.last.xp_popups_visible == Some(true) && self.last.xp_popups_created {
                let _ = self.set_bool(player, &format!("{ROOT}._visible"), false);
                self.last.xp_popups_visible = Some(false);
                self.last.xp_popups.clear();
            }
            let hide_native_xp = |this: &mut Self, p: &mut RuffleMoviePlayer| {
                let _ = this.goto_and_stop_label(p, Some("p1.xp"), "stop");
                let _ = this.set_bool(p, "p1.xp.xp._visible", false);
                let _ = this.set_bool(p, "p1.xp._visible", false);
                this.last.native_xp_active = false;
                this.native_xp_remaining_sec = 0.0;
                this.native_xp_elapsed_sec = 0.0;
                this.native_xp_saw_playing = false;
                this.native_xp_stalled_retried = false;
            };
            if !allow_visible {
                if self.last.native_xp_active {
                    hide_native_xp(self, player);
                }
                self.last.native_xp_trigger = None;
                self.last.native_xp_popup_count = 0;
                return Ok(());
            }

            // Poll `p1.xp._currentframe` cleanly once `>= 0.12 s` has elapsed so:
            // 1. If a queued Frame 1 `Stop()` raced with trigger and stalled `p1.xp`, we kick it
            //    forward once so it never freezes on screen.
            // 2. As soon as `p1.xp` advances past its start frame and later wraps past F38 back
            //    to Frame 1 (`"stop"`), we hide it on the exact completion tick.
            // 3. When `native_xp_remaining_sec <= 0.0`, we unconditionally hide and rewind.
            if self.last.native_xp_active {
                if self.native_xp_remaining_sec <= 0.0 {
                    hide_native_xp(self, player);
                } else if self.native_xp_total_frames >= 2.0 && self.native_xp_elapsed_sec >= 0.12 {
                    let is_real_38 = self.native_xp_total_frames >= 38.0;
                    let cur_f = self
                        .get_number(player, "p1.xp._currentframe")
                        .ok()
                        .filter(|f| f.is_finite() && *f >= 1.0);
                    let playing_threshold = if is_real_38 {
                        f64::from(REAL_XP_START_FRAME) + 0.5
                    } else {
                        1.5
                    };
                    if cur_f.is_some_and(|f| f >= playing_threshold) {
                        self.native_xp_saw_playing = true;
                    }
                    if self.native_xp_saw_playing && cur_f.is_some_and(|f| f <= 1.5) {
                        hide_native_xp(self, player);
                    } else if !self.native_xp_saw_playing
                        && !self.native_xp_stalled_retried
                        && cur_f.is_some_and(|f| f < playing_threshold)
                    {
                        self.native_xp_stalled_retried = true;
                        let _ = self.set_bool(player, "p1.xp._visible", true);
                        let _ = self.set_bool(player, "p1.xp.xp._visible", true);
                        if is_real_38 {
                            let _ = self.goto_and_play_frame(
                                player,
                                Some("p1.xp"),
                                REAL_XP_START_FRAME + 1,
                            );
                        } else {
                            let _ = self.goto_and_play_label(player, Some("p1.xp"), "go");
                        }
                    }
                }
            }

            let Some(&(_, newest_amount, newest_age)) = valid.first() else {
                self.last.native_xp_trigger = None;
                self.last.native_xp_popup_count = 0;
                if self.last.native_xp_active && self.native_xp_remaining_sec <= 0.0 {
                    hide_native_xp(self, player);
                }
                return Ok(());
            };
            let popup_count = valid.len();
            let is_new_event = match self.last.native_xp_trigger {
                None => true,
                Some((prev_amount, prev_age)) => {
                    newest_age + 0.005 < prev_age
                        || (newest_amount != prev_amount && newest_age <= 0.25)
                        || (popup_count > self.last.native_xp_popup_count && newest_age <= 0.10)
                }
            };
            self.last.native_xp_trigger = Some((newest_amount, newest_age));
            self.last.native_xp_popup_count = popup_count;
            if !is_new_event {
                return Ok(());
            }

            // Real `UI_HUD/HUD.swf` Sprite 640 (`38` frames):
            // - F1 (`"stop"`) is the ONLY frame carrying `PlaceObject2 flags=0x26 ch=639` (placing
            //   `p1.xp.xp`); F38 executes `RemoveObject2 depth=1`. If `p1.xp.xp` was removed on F38,
            //   step to F1 first so `ch=639` exists on depth 1 before playing from F6.
            // - F6 (`scale = 140%`, pure-white `cx`, ZERO yellow pixels) plays the full elastic
            //   pop-in (`F6..F9`), crisp white hold (`F9..F20`), smooth downward drop + shrink
            //   into `p1.xpbar` (`F21..F32`), white absorb flash + `p1.xpbar.xpbkgd` pulse on F35
            //   (`F33..F37`), and clean removal on `F38 -> F1`.
            let xp_text = format_xp_gain_text(newest_amount);
            let xp_html = format!(
                "<textformat indent=\"0\" leftmargin=\"0\" rightmargin=\"0\" leading=\"6\"><p align=\"center\"><font face=\"$WillowBody\" size=\"{FONT_SIZE_PX}\" color=\"#FFFFFF\" kerning=\"0\">{}</font></p></textformat>",
                escape_card_html(&xp_text)
            );
            let total_frames = self.get_number(player, "p1.xp._totalframes").unwrap_or(0.0);
            let is_real_38 = total_frames.is_finite() && total_frames >= 38.0;
            self.native_xp_total_frames = if total_frames.is_finite() { total_frames } else { 0.0 };
            if is_real_38 {
                let child_missing = self
                    .get_string(player, "p1.xp.xp._name")
                    .ok()
                    .flatten()
                    .is_none_or(|n| n.is_empty());
                if child_missing {
                    let _ = self.goto_and_stop_frame(player, Some("p1.xp"), 1);
                }
            }
            self.set_bool(player, "p1.xp._visible", true)?;
            if is_real_38 {
                self.goto_and_play_frame(player, Some("p1.xp"), REAL_XP_START_FRAME)?;
            } else {
                self.goto_and_play_label(player, Some("p1.xp"), "go")?;
            }
            self.set_bool(player, "p1.xp.xp._visible", true)?;
            self.set_bool(player, "p1.xp.xp.xp.html", true)?;
            let _ = self.set_number(player, "p1.xp.xp.xp.textColor", f64::from(0xFFFFFFu32));
            self.set_string(player, "p1.xp.xp.xp.htmlText", &xp_html)?;
            self.last.native_xp_active = true;
            self.native_xp_saw_playing = false;
            self.native_xp_stalled_retried = false;
            self.native_xp_elapsed_sec = 0.0;
            // F6..F38 = 33 frames @ 24 fps = 1.375 s (+0.275 s safety margin = 1.65 s);
            // keep `oneshot_anim_remaining_sec` covering F35's 19-frame `p1.xpbar.xpbkgd` pulse too.
            let dur = if is_real_38 {
                1.65
            } else {
                HUD_NATIVE_XP_POPUP_DURATION_SEC
            };
            self.native_xp_remaining_sec = dur;
            self.oneshot_anim_remaining_sec = self
                .oneshot_anim_remaining_sec
                .max(HUD_NATIVE_XP_POPUP_DURATION_SEC);
            return Ok(());
        }

        // Fallback path for synthetic SWFs without `p1.xp`: render live-matched `"<N>xp"`
        // (`$WillowBody` 21 px `#FFFFFF` with crisp 4-way black outline + shadow, zero background
        // box) following the live `p1.xp` elastic pop-in (`140% -> 100%`), hold, downward-drop
        // (`y = 384 -> 618`, `100% -> 80%`), and absorb fade curve.
        let mut desired: Vec<AppliedXpPopupSlot> = Vec::with_capacity(valid.len());
        let mut prev_y: Option<f64> = None;
        for (_, amount, age) in valid {
            let t = f64::from(age.clamp(0.0, 1.0));
            let alpha_f = if t <= 0.86 {
                100.0
            } else {
                ((1.0 - t) / 0.14).clamp(0.0, 1.0) * 100.0
            };
            let alpha_pct = alpha_f.round().clamp(0.0, 100.0) as u8;
            if alpha_pct == 0 {
                continue;
            }
            let scale_f = if t <= 0.14 {
                let u = (t / 0.14).clamp(0.0, 1.0);
                140.0 - 40.0 * u * u
            } else if t <= 0.50 {
                100.0
            } else if t <= 0.86 {
                let u = ((t - 0.50) / 0.36).clamp(0.0, 1.0);
                100.0 - 20.0 * u
            } else {
                80.0
            };
            let scale_pct = scale_f.round().clamp(50.0, 150.0) as u16;
            let raw_y = if t <= 0.50 {
                START_Y
            } else if t <= 0.86 {
                let u = ((t - 0.50) / 0.36).clamp(0.0, 1.0);
                START_Y + (END_Y - START_Y) * (u * u)
            } else {
                END_Y
            };
            let y = match prev_y {
                None => raw_y,
                Some(py) => raw_y.max(py + STACK_STEP_Y),
            }
            .min(END_Y);
            prev_y = Some(y);
            desired.push(AppliedXpPopupSlot {
                amount,
                y_tenth: (y * 10.0).round() as i32,
                scale_pct,
                alpha_pct,
            });
        }

        if desired.is_empty() {
            if self.last.xp_popups_visible == Some(true) && self.last.xp_popups_created {
                let _ = self.set_bool(player, &format!("{ROOT}._visible"), false);
            }
            self.last.xp_popups_visible = Some(false);
            self.last.xp_popups.clear();
            return Ok(());
        }

        if self.last.xp_popups_failed {
            return Ok(());
        }
        if self.last.xp_popups_visible == Some(true) && self.last.xp_popups == desired {
            return Ok(());
        }

        if !self.last.xp_popups_created {
            if self
                .invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[AsValue::String(ROOT.to_string()), AsValue::Number(ROOT_DEPTH)],
                )
                .is_err()
            {
                self.last.xp_popups_failed = true;
                return Ok(());
            }
            for slot_idx in 0..HUD_MAX_XP_POPUPS {
                let slot_name = format!("slot{slot_idx}");
                let slot_path = format!("{ROOT}.{slot_name}");
                let depth = (slot_idx as f64) * 10.0 + 10.0;
                if self
                    .invoke_raw(
                        player,
                        &format!("{ROOT}.createEmptyMovieClip"),
                        &[AsValue::String(slot_name), AsValue::Number(depth)],
                    )
                    .is_err()
                {
                    self.last.xp_popups_failed = true;
                    return Ok(());
                }
                for (field_name, f_depth, ox, oy) in [
                    ("out_l", 1.0, -1.5, 0.0),
                    ("out_r", 2.0, 1.5, 0.0),
                    ("out_u", 3.0, 0.0, -1.5),
                    ("out_d", 4.0, 0.0, 1.5),
                    ("shadow", 5.0, 1.5, 1.5),
                    ("fg", 6.0, 0.0, 0.0),
                ] {
                    if self
                        .invoke_raw(
                            player,
                            &format!("{slot_path}.createTextField"),
                            &[
                                AsValue::String(field_name.to_string()),
                                AsValue::Number(f_depth),
                                AsValue::Number(-FIELD_W * 0.5 + ox),
                                AsValue::Number(oy),
                                AsValue::Number(FIELD_W),
                                AsValue::Number(FIELD_H),
                            ],
                        )
                        .is_err()
                    {
                        self.last.xp_popups_failed = true;
                        return Ok(());
                    }
                    let f_path = format!("{slot_path}.{field_name}");
                    let _ = self.set_bool(player, &format!("{f_path}.embedFonts"), true);
                    let _ = self.set_bool(player, &format!("{f_path}.html"), true);
                    let _ = self.set_string(player, &format!("{f_path}.antiAliasType"), "advanced");
                    let _ = self.set_bool(player, &format!("{f_path}.selectable"), false);
                    let _ = self.set_bool(player, &format!("{f_path}.multiline"), false);
                    let _ = self.set_bool(player, &format!("{f_path}.wordWrap"), false);
                    let _ = self.set_bool(player, &format!("{f_path}.border"), false);
                    let _ = self.set_bool(player, &format!("{f_path}.background"), false);
                }
                let _ = self.set_bool(player, &format!("{slot_path}._visible"), false);
            }
            self.last.xp_popups_created = true;
        }

        for slot_idx in 0..HUD_MAX_XP_POPUPS {
            let slot_path = format!("{ROOT}.slot{slot_idx}");
            if let Some(cur) = desired.get(slot_idx) {
                let prev = self.last.xp_popups.get(slot_idx);
                if prev.map(|p| p.amount) != Some(cur.amount) {
                    let xp_text = format_xp_gain_text(cur.amount);
                    let shadow_html = format_willow_body_html(&xp_text, FONT_SIZE_PX, "#000000", "center");
                    let fg_html = format_willow_body_html(&xp_text, FONT_SIZE_PX, "#FFFFFF", "center");
                    for out_name in ["out_l", "out_r", "out_u", "out_d", "shadow"] {
                        self.set_string(
                            player,
                            &format!("{slot_path}.{out_name}.htmlText"),
                            &shadow_html,
                        )?;
                    }
                    self.set_string(player, &format!("{slot_path}.fg.htmlText"), &fg_html)?;
                }
                self.set_number(player, &format!("{slot_path}._x"), CENTER_X)?;
                self.set_number(
                    player,
                    &format!("{slot_path}._y"),
                    f64::from(cur.y_tenth) / 10.0,
                )?;
                self.set_number(
                    player,
                    &format!("{slot_path}._xscale"),
                    f64::from(cur.scale_pct),
                )?;
                self.set_number(
                    player,
                    &format!("{slot_path}._yscale"),
                    f64::from(cur.scale_pct),
                )?;
                self.set_number(
                    player,
                    &format!("{slot_path}._alpha"),
                    f64::from(cur.alpha_pct),
                )?;
                self.set_bool(player, &format!("{slot_path}._visible"), true)?;
            } else if slot_idx < self.last.xp_popups.len() || self.last.xp_popups_visible != Some(true) {
                self.set_bool(player, &format!("{slot_path}._visible"), false)?;
            }
        }
        self.set_bool(player, &format!("{ROOT}._visible"), true)?;
        self.last.xp_popups_visible = Some(true);
        self.last.xp_popups = desired;
        Ok(())
    }

    /// Shifts `p1.MissionNotifications._y` below `p1.minimapEcho.echo` while an ECHO caller
    /// portrait is active so mission titles and objectives never collide with the portrait card,
    /// and restores the captured baseline `_y` when the ECHO call hides
    /// (lane W4-ECHO-TRACKER-OVERLAP, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** live).
    fn sync_mission_notifications_echo_offset(
        &mut self,
        player: &mut RuffleMoviePlayer,
        echo_active: bool,
    ) -> Result<(), MovieError> {
        if self.echo_active == echo_active {
            return Ok(());
        }
        self.echo_active = echo_active;
        if !self.p1_keys.contains("MissionNotifications") {
            return Ok(());
        }
        let base_y = match self.mission_notifications_base_y {
            Some(y) => y,
            None => {
                let y = self.get_number(player, "p1.MissionNotifications._y")?;
                if !y.is_finite() {
                    return Ok(());
                }
                self.mission_notifications_base_y = Some(y);
                y
            }
        };
        let target_y = if echo_active {
            let mut y = base_y + HUD_MISSION_TRACKER_ECHO_SHIFT_Y;
            if self.p1_keys.contains("minimapEcho") {
                let me_y = self.get_number(player, "p1.minimapEcho._y")?;
                let me_ys_raw = self.get_number(player, "p1.minimapEcho._yscale")?;
                let me_ys = if me_ys_raw.is_finite() && me_ys_raw > 0.0 {
                    me_ys_raw / 100.0
                } else {
                    1.0
                };
                let echo_y = self.get_number(player, "p1.minimapEcho.echo._y")?;
                let echo_ys_raw = self.get_number(player, "p1.minimapEcho.echo._yscale")?;
                let echo_ys = if echo_ys_raw.is_finite() && echo_ys_raw > 0.0 {
                    echo_ys_raw / 100.0
                } else {
                    1.0
                };
                if me_y.is_finite() && echo_y.is_finite() {
                    let echo_bottom_local = match player.get_bounds(self.movie, "p1.minimapEcho.echo")? {
                        Some(b) if b.y_max.is_finite() && b.y_max > b.y_min => {
                            self.avm_calls_total += 1;
                            Some(b.y_max * echo_ys)
                        }
                        _ => {
                            let h = self.get_number(player, "p1.minimapEcho.echo._height")?;
                            (h.is_finite() && h > 0.0).then_some(h)
                        }
                    };
                    if let Some(bottom_local) = echo_bottom_local {
                        let echo_bottom_p1 = me_y + me_ys * (echo_y + bottom_local);
                        if echo_bottom_p1.is_finite() {
                            let clearance_y = (echo_bottom_p1 + HUD_MISSION_TRACKER_ECHO_CLEARANCE_PAD)
                                .min(base_y + HUD_MISSION_TRACKER_ECHO_MAX_SHIFT_Y);
                            y = y.max(clearance_y);
                        }
                    }
                }
            }
            y
        } else {
            base_y
        };
        if target_y.is_finite() {
            self.set_number(player, "p1.MissionNotifications._y", target_y)?;
        }
        Ok(())
    }

    fn sync_mission_fanfare(
        &mut self,
        player: &mut RuffleMoviePlayer,
        desired: Option<AppliedMissionFanfare>,
        mission_tracker: Option<&MissionTrackerState>,
        mission_tracker_applied: bool,
        hud_booted: bool,
    ) -> Result<(), MovieError> {
        if self.last.mission_fanfare.as_ref() == Some(&desired) {
            return Ok(());
        }

        // Verified in `local/ui/run/UI_HUD/HUD.swf`: `p1.MissionNotifications` (Sprite 160) is the
        // `MissionFeedbackController` class instance (`Module1..Module6` Sprite 159), whereas
        // `p1.MissionFeedbackController` (Sprite 694) is an empty 1-frame clip.
        if self.p1_keys.contains("MissionNotifications") {
            let prev = self.last.mission_fanfare.as_ref().and_then(|o| o.as_ref());
            match desired.as_ref() {
                Some(cur) => {
                    self.pending_mission_bkgd_widths.clear();
                    self.mission_notifications_touched = true;
                    if hud_booted {
                        self.set_bool(player, "p1.MissionNotifications._visible", true)?;
                    }

                    // Build `(outer_label, play_outer, inner_label, raw_text)` rows for Module1..2.
                    // Mapping of `MissionFanfareKind` onto verified `Module1..6` / `inner` labels is
                    // UNVERIFIED live in-game.
                    let mut rows: Vec<(&'static str, bool, &'static str, &str)> = Vec::new();
                    match cur.kind {
                        MissionFanfareKind::Accepted => {
                            if !cur.mission_title.is_empty() {
                                rows.push((
                                    "Reveal",
                                    true,
                                    "MissionName",
                                    cur.mission_title.as_str(),
                                ));
                            }
                            if let Some(ref detail) = cur.detail_text {
                                rows.push((
                                    "Reveal",
                                    true,
                                    "NotComplete",
                                    detail.as_str(),
                                ));
                            }
                        }
                        MissionFanfareKind::ObjectiveComplete => {
                            if !cur.mission_title.is_empty() && cur.detail_text.is_some() {
                                rows.push((
                                    "NoMovement",
                                    false,
                                    "MissionName",
                                    cur.mission_title.as_str(),
                                ));
                            }
                            let obj_text = cur
                                .detail_text
                                .as_deref()
                                .unwrap_or(cur.mission_title.as_str());
                            rows.push(("Complete", true, "Complete", obj_text));
                        }
                        MissionFanfareKind::ReadyToTurnIn => {
                            if !cur.mission_title.is_empty() {
                                rows.push((
                                    "NoMovement",
                                    false,
                                    "MissionName",
                                    cur.mission_title.as_str(),
                                ));
                            }
                            let turn_in_text = cur
                                .detail_text
                                .as_deref()
                                .unwrap_or(DEFAULT_MISSION_TURN_IN_TEXT);
                            rows.push(("TurnIn", true, "TurnIn", turn_in_text));
                        }
                        MissionFanfareKind::Completed => {
                            if !cur.mission_title.is_empty() {
                                rows.push((
                                    "Complete",
                                    true,
                                    "MissionName",
                                    cur.mission_title.as_str(),
                                ));
                            }
                            if let Some(ref detail) = cur.detail_text {
                                rows.push(("Complete", true, "Complete", detail.as_str()));
                            }
                        }
                        MissionFanfareKind::Failed => {
                            if !cur.mission_title.is_empty() {
                                rows.push((
                                    "Failure",
                                    true,
                                    "Failed",
                                    cur.mission_title.as_str(),
                                ));
                            }
                            if let Some(ref detail) = cur.detail_text {
                                rows.push(("Failure", true, "Failed", detail.as_str()));
                            }
                        }
                    }

                    for k in 1..=TRACKER_MODULE_COUNT {
                        let module = format!("p1.MissionNotifications.Module{k}");
                        match rows.get(k - 1) {
                            Some(&(outer_label, play_outer, inner_label, raw_text)) => {
                                if play_outer {
                                    self.goto_and_play_label(player, Some(&module), outer_label)?;
                                } else {
                                    self.goto_and_stop_label(player, Some(&module), outer_label)?;
                                }
                                let inner = format!("{module}.inner");
                                self.set_bool(player, &format!("{inner}._visible"), true)?;
                                self.goto_and_stop_label(player, Some(&inner), inner_label)?;
                                self.apply_mission_module_text(player, &inner, inner_label, raw_text)?;
                            }
                            None => {
                                self.goto_and_stop_label(player, Some(&module), "Off")?;
                            }
                        }
                    }
                }
                None => {
                    if prev.is_some() && !mission_tracker_applied {
                        // Restore the active mission tracker cleanly (or turn Module1..6 `"Off"`
                        // when `mission_tracker` is `None` or has an empty mission title).
                        self.apply_mission_tracker(player, mission_tracker)?;
                    }
                }
            }
        }
        self.last.mission_fanfare = Some(desired);
        Ok(())
    }

    fn sync_dialog_subtitle(
        &mut self,
        player: &mut RuffleMoviePlayer,
        subtitle: Option<&(String, String)>,
        duration_hint: Option<f32>,
    ) -> Result<(), MovieError> {
        const SUB_SHADOW_NAME: &str = "__ow_sub_shadow";
        const SUB_OUTLINE_EXTRA: [(&str, f64, f64, f64); 7] = [
            ("__ow_sub_outline_n", 18_993.0, 0.0, -SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_s", 18_994.0, 0.0, SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_w", 18_995.0, -SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_e", 18_996.0, SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_ul", 18_997.0, -SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_ur", 18_998.0, SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_dl", 18_999.0, -SUBTITLE_STROKE_OFFSET_PX, SUBTITLE_STROKE_OFFSET_PX),
        ];
        const SUB_FG_NAME: &str = "__ow_sub_fg";
        // Bottom-aligned centered unbolded white `$WillowBody` size-22 subtitles anchored strictly
        // below `p1.init`'s horizontal cyan progress bar (`>= SUBTITLE_MIN_TOP_Y = 512.0 > 508.0`),
        // inside `x = 110..1170` (`SUBTITLE_BOX_W = 1060.0`, centered at `640`) and anchored to
        // `SUBTITLE_BOTTOM_Y = 560.0` (`SUBTITLE_BOX_H = 112.0`, 1-line `_y = 531.0`):
        // - Continuous 8-direction opaque (`_alpha = 100.0`) crisp jet-black outline
        //   (`N/S/E/W` at `±1.75 px` + `NE/NW/SE/SW` at `±1.25 px` via `__ow_sub_shadow` + 7 extra
        //   fields) eliminating cardinal stem gaps and grey bleed (`ref_01.png`,
        //   `ref_angel_live.png`; **UNVERIFIED** fitted host layout).
        const MAX_METRIC_TIGHTEN_ITERS: usize = 4;

        if self.last.subtitle_fields_failed {
            return Ok(());
        }
        let source_key = subtitle.and_then(|(speaker, line)| {
            let clean_line = normalize_subtitle_whitespace(line);
            if clean_line.is_empty() {
                None
            } else {
                Some((speaker.trim().to_string(), clean_line))
            }
        });

        let Some(key) = source_key else {
            self.active_subtitle = None;
            if self.last.dialog_subtitle.as_ref() == Some(&None) {
                return Ok(());
            }
            if !self.last.subtitle_fields_created {
                self.last.dialog_subtitle = Some(None);
                return Ok(());
            }
            for &(name, _, _, _) in &SUB_OUTLINE_EXTRA {
                let _ = self.set_bool(player, &format!("{name}._visible"), false);
            }
            self.set_bool(player, &format!("{SUB_SHADOW_NAME}._visible"), false)?;
            self.set_bool(player, &format!("{SUB_FG_NAME}._visible"), false)?;
            self.last.dialog_subtitle = Some(None);
            return Ok(());
        };

        let is_same_source = self
            .active_subtitle
            .as_ref()
            .is_some_and(|active| active.source_key == key);
        if !is_same_source {
            self.active_subtitle = Some(ActiveSubtitlePagination::new(
                key.clone(),
                duration_hint,
                SUBTITLE_MAX_PAGE_CHARS,
            ));
        } else if let Some(active) = self.active_subtitle.as_mut() {
            active.active_page = active.page_index_at(active.elapsed_sec);
        }

        let desired_rendered = self
            .active_subtitle
            .as_ref()
            .and_then(|active| active.current_page_text().map(|p| (key.0.clone(), p.to_string())));

        if self.last.dialog_subtitle.as_ref() == Some(&desired_rendered) {
            return Ok(());
        }

        if !self.last.subtitle_fields_created {
            let create_shadow = self.invoke_raw(
                player,
                "createTextField",
                &[
                    AsValue::String(SUB_SHADOW_NAME.to_string()),
                    AsValue::Number(19_000.0),
                    AsValue::Number(SUBTITLE_BOX_X + SUBTITLE_STROKE_OFFSET_PX),
                    AsValue::Number(SUBTITLE_BOX_TOP_Y + SUBTITLE_STROKE_OFFSET_PX),
                    AsValue::Number(SUBTITLE_BOX_W),
                    AsValue::Number(SUBTITLE_BOX_H),
                ],
            );
            let create_fg = self.invoke_raw(
                player,
                "createTextField",
                &[
                    AsValue::String(SUB_FG_NAME.to_string()),
                    AsValue::Number(19_001.0),
                    AsValue::Number(SUBTITLE_BOX_X),
                    AsValue::Number(SUBTITLE_BOX_TOP_Y),
                    AsValue::Number(SUBTITLE_BOX_W),
                    AsValue::Number(SUBTITLE_BOX_H),
                ],
            );
            if create_shadow.is_err() || create_fg.is_err() {
                if create_shadow.is_ok() {
                    let _ = self.set_bool(player, &format!("{SUB_SHADOW_NAME}._visible"), false);
                }
                self.last.subtitle_fields_failed = true;
                self.last.dialog_subtitle = Some(desired_rendered);
                return Ok(());
            }
            for &(name, depth, dx, dy) in &SUB_OUTLINE_EXTRA {
                let _ = self.invoke_raw(
                    player,
                    "createTextField",
                    &[
                        AsValue::String(name.to_string()),
                        AsValue::Number(depth),
                        AsValue::Number(SUBTITLE_BOX_X + dx),
                        AsValue::Number(SUBTITLE_BOX_TOP_Y + dy),
                        AsValue::Number(SUBTITLE_BOX_W),
                        AsValue::Number(SUBTITLE_BOX_H),
                    ],
                );
            }
            for field in SUB_OUTLINE_EXTRA
                .iter()
                .map(|&(name, _, _, _)| name)
                .chain([SUB_SHADOW_NAME, SUB_FG_NAME])
            {
                let _ = self.set_bool(player, &format!("{field}.embedFonts"), true);
                let _ = self.set_bool(player, &format!("{field}.multiline"), true);
                let _ = self.set_bool(player, &format!("{field}.wordWrap"), true);
                let _ = self.set_bool(player, &format!("{field}.html"), true);
                let _ = self.set_bool(player, &format!("{field}.selectable"), false);
                let _ = self.set_bool(player, &format!("{field}.border"), false);
                let _ = self.set_bool(player, &format!("{field}.background"), false);
            }
            for field in SUB_OUTLINE_EXTRA
                .iter()
                .map(|&(name, _, _, _)| name)
                .chain([SUB_SHADOW_NAME])
            {
                let _ = self.set_number(player, &format!("{field}._alpha"), SUBTITLE_OUTLINE_ALPHA);
            }
            self.last.subtitle_fields_created = true;
        }

        let mut rendered_page = String::new();
        let mut measured_text_h = 0.0_f64;
        for iter in 0..=MAX_METRIC_TIGHTEN_ITERS {
            let Some(page_text) = self
                .active_subtitle
                .as_ref()
                .and_then(ActiveSubtitlePagination::current_page_text)
                .map(str::to_string)
            else {
                break;
            };
            let enc_line = encode_html_text(&page_text);
            let fg_html = format!(
                "<p align=\"center\"><font face=\"$WillowBody\" size=\"{SUBTITLE_FONT_SIZE_PX}\" color=\"#FFFFFF\">{enc_line}</font></p>"
            );
            let shadow_html = format!(
                "<p align=\"center\"><font face=\"$WillowBody\" size=\"{SUBTITLE_FONT_SIZE_PX}\" color=\"#000000\">{enc_line}</font></p>"
            );
            for &(name, _, _, _) in &SUB_OUTLINE_EXTRA {
                let _ = self.set_string(player, &format!("{name}.htmlText"), &shadow_html);
            }
            self.set_string(player, &format!("{SUB_SHADOW_NAME}.htmlText"), &shadow_html)?;
            self.set_string(player, &format!("{SUB_FG_NAME}.htmlText"), &fg_html)?;
            rendered_page = page_text;

            // Verify live Flash/Ruffle `$WillowBody` metrics so even unusually wide uppercase or
            // localized strings never overflow past 3 visible lines (`textHeight <= 92 px`) or clip
            // inside `SUBTITLE_BOX_H`.
            let text_h = self
                .get_number(player, &format!("{SUB_FG_NAME}.textHeight"))
                .unwrap_or(0.0);
            measured_text_h = text_h;
            let max_scroll = self
                .get_number(player, &format!("{SUB_FG_NAME}.maxscroll"))
                .unwrap_or(1.0);
            let overflows = (text_h.is_finite() && text_h > SUBTITLE_MAX_TEXT_HEIGHT_PX)
                || (max_scroll.is_finite() && max_scroll > 1.0);
            if !overflows || iter == MAX_METRIC_TIGHTEN_ITERS {
                break;
            }
            let Some(active) = self.active_subtitle.as_mut() else {
                break;
            };
            if active.max_page_chars <= SUBTITLE_MIN_PAGE_CHARS {
                break;
            }
            let scaled = if text_h.is_finite() && text_h > SUBTITLE_MAX_TEXT_HEIGHT_PX {
                ((active.max_page_chars as f64) * (SUBTITLE_MAX_TEXT_HEIGHT_PX / text_h) * 0.90)
                    .floor() as usize
            } else {
                active.max_page_chars.saturating_sub(24)
            };
            let next_budget = scaled
                .min(active.max_page_chars.saturating_sub(16))
                .max(SUBTITLE_MIN_PAGE_CHARS);
            if next_budget >= active.max_page_chars {
                break;
            }
            active.repaginate(next_budget);
        }

        // Bottom-align against `SUBTITLE_BOTTOM_Y` clamped cleanly below `p1.init`
        // (`SUBTITLE_MIN_TOP_Y`) and strictly above `HUD_XP_BAR_TOP_Y`. Explicitly set `_x` and
        // `_y` because AVM1 `createTextField` truncates fractional coordinates to integers whereas
        // `_x`/`_y` properties preserve exact 1/20-px twips.
        let box_y = subtitle_box_y_for_text_height(measured_text_h);
        let _ = self.set_number(player, &format!("{SUB_FG_NAME}._x"), SUBTITLE_BOX_X);
        let _ = self.set_number(player, &format!("{SUB_FG_NAME}._y"), box_y);
        let _ = self.set_number(
            player,
            &format!("{SUB_SHADOW_NAME}._x"),
            SUBTITLE_BOX_X + SUBTITLE_STROKE_OFFSET_PX,
        );
        let _ = self.set_number(
            player,
            &format!("{SUB_SHADOW_NAME}._y"),
            box_y + SUBTITLE_STROKE_OFFSET_PX,
        );
        for &(name, _, dx, dy) in &SUB_OUTLINE_EXTRA {
            let _ = self.set_number(player, &format!("{name}._x"), SUBTITLE_BOX_X + dx);
            let _ = self.set_number(player, &format!("{name}._y"), box_y + dy);
            let _ = self.set_bool(player, &format!("{name}._visible"), true);
        }
        self.set_bool(player, &format!("{SUB_SHADOW_NAME}._visible"), true)?;
        self.set_bool(player, &format!("{SUB_FG_NAME}._visible"), true)?;
        self.last.dialog_subtitle = Some(Some((key.0, rendered_page)));
        Ok(())
    }

    fn sync_hud_booted_chrome(
        &mut self,
        player: &mut RuffleMoviePlayer,
        hud_booted: bool,
        health_bootup_starting: bool,
    ) -> Result<(), MovieError> {
        if self.last.hud_booted == Some(hud_booted) {
            return Ok(());
        }
        // Reset `PlayedInitFrames` whenever `hud_booted` transitions `true -> false` (e.g. a
        // reused HUD driver starting a New Game) so `"health"` can replay cleanly.
        if !hud_booted && self.last.hud_booted == Some(true) {
            self.reset_played_init_frames();
            self.echo_closing = false;
            self.echo_closing_remaining_sec = 0.0;
            self.angel_static_remaining_sec = 0.0;
            self.oneshot_anim_remaining_sec = 0.0;
            if self.p1_keys.contains("minimapEcho") {
                self.sync_angel_hologram(player, false)?;
                self.set_bool(player, "p1.minimapEcho.echo._visible", false)?;
            }
            self.sync_xp_popups(player, &[], false)?;
        }
        // Core HUD chrome clips hidden pre-ECHO (`!hud_booted`) and restored once booted;
        // `character`, `shield`, `bullets`, `grenades`, and `minimapEcho` are gated via their
        // own per-clip visibility caches in `sync_state`. When `hud_booted` flips `false -> true`
        // alongside `HudBootupModule::Health`, keep `health`, `xpbar`, `levelClassMod`, and
        // `crosshairs` hidden so `p1.init` F2 -> F134 -> F229 -> F335 owns their progressive reveal.
        for clip in ["health", "xpbar", "levelClassMod", "crosshairs"] {
            if self.p1_keys.contains(clip) {
                let visible = hud_booted && !health_bootup_starting;
                self.set_bool(player, &format!("p1.{clip}._visible"), visible)?;
                if clip == "crosshairs" {
                    self.last.crosshairs_visible = Some(visible);
                    let outer_vis = visible && !self.is_hip_crosshair_hidden();
                    self.set_bool(player, "p1.crosshairs.outer._visible", outer_vis)?;
                    self.last.crosshairs_outer_visible = Some(outer_vis);
                }
            }
        }
        if self.p1_keys.contains("MissionNotifications") {
            let mn_vis = hud_booted && !health_bootup_starting && self.mission_tracker_unlocked;
            self.set_bool(player, "p1.MissionNotifications._visible", mn_vis)?;
            self.last.mission_notifications_visible = Some(mn_vis);
        }
        self.last.hud_booted = Some(hud_booted);
        Ok(())
    }

    /// Renders or hides the lightweight host Outrunner / vehicle HUD overlay
    /// (`_root.__ow_vehicle_hud`) with vehicle name/seat header, health bar (critical red tint
    /// at `<= 25%`), turbo boost bar (cyan/gold when active), optional turret heat readout, and
    /// `[E] EXIT` / `[C] SWITCH SEAT` prompts (`UNVERIFIED` live). Diff-cached so `None` costs
    /// 0 AVM1 calls once hidden.
    fn sync_vehicle_hud(
        &mut self,
        player: &mut RuffleMoviePlayer,
        vehicle: Option<&VehicleHudState>,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const PANEL_X: f64 = 460.0;
        const PANEL_Y: f64 = 588.0;
        const PANEL_W: f64 = 360.0;
        const PANEL_H: f64 = 78.0;
        const BAR_X: f64 = 16.0;
        const BAR_W: f64 = 328.0;
        const HP_BAR_Y: f64 = 24.0;
        const HP_BAR_H: f64 = 12.0;
        const BOOST_BAR_Y: f64 = 42.0;
        const BOOST_BAR_H: f64 = 8.0;

        let desired = if allow_visible {
            vehicle.map(|v| {
                let hp_frac = v.health_frac();
                let hp_pct = (hp_frac * 100.0).round().clamp(0.0, 100.0) as u32;
                let hp_cur = if v.health.is_finite() {
                    v.health.max(0.0).round() as u32
                } else {
                    0
                };
                let hp_max = if v.max_health.is_finite() {
                    v.max_health.max(0.0).round() as u32
                } else {
                    0
                };
                let boost_pct = v.boost_pct();
                let turret_text = if v.turret_overheated {
                    "TURRET OVERHEATED".to_string()
                } else if v.turret_heat_frac.is_finite() && v.turret_heat_frac > 0.01 {
                    let heat_pct = (v.turret_heat_frac.clamp(0.0, 1.0) * 100.0).round() as u32;
                    format!("HEAT {heat_pct}%")
                } else {
                    String::new()
                };
                AppliedVehicleHud {
                    header_text: v.header_text(),
                    hp_text: format!("HP {hp_cur}/{hp_max}"),
                    hp_pct,
                    hp_critical: v.is_critical_health(),
                    boost_text: if v.boost_active {
                        format!("BOOST {boost_pct}% [ACTIVE]")
                    } else {
                        format!("BOOST {boost_pct}%")
                    },
                    boost_pct,
                    boost_active: v.boost_active,
                    turret_text,
                    prompt_text: v.prompt_text(),
                }
            })
        } else {
            None
        };

        let Some(cur) = desired else {
            if self.last.vehicle_hud_visible == Some(true) && self.last.vehicle_hud_created {
                let _ = self.set_bool(
                    player,
                    &format!("{HUD_VEHICLE_ROOT_CLIP}._visible"),
                    false,
                );
            }
            self.last.vehicle_hud_visible = Some(false);
            self.last.vehicle_hud_key = None;
            return Ok(());
        };

        if self.last.vehicle_hud_failed {
            return Ok(());
        }
        if self.last.vehicle_hud_visible == Some(true) && self.last.vehicle_hud_key.as_ref() == Some(&cur)
        {
            return Ok(());
        }

        if !self.last.vehicle_hud_created {
            if self
                .invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String(HUD_VEHICLE_ROOT_CLIP.to_string()),
                        AsValue::Number(HUD_VEHICLE_ROOT_DEPTH),
                    ],
                )
                .is_err()
            {
                self.last.vehicle_hud_failed = true;
                return Ok(());
            }
            let _ = self.set_number(player, &format!("{HUD_VEHICLE_ROOT_CLIP}._x"), PANEL_X);
            let _ = self.set_number(player, &format!("{HUD_VEHICLE_ROOT_CLIP}._y"), PANEL_Y);
            for (name, depth, x, y, w, h) in [
                ("header_tf", 20.0, 12.0, 4.0, 210.0, 20.0),
                ("hp_tf", 21.0, 224.0, 4.0, 124.0, 20.0),
                ("boost_tf", 22.0, 12.0, 52.0, 180.0, 18.0),
                ("turret_tf", 23.0, 196.0, 52.0, 152.0, 18.0),
                ("prompt_tf", 24.0, 12.0, 66.0, 336.0, 18.0),
            ] {
                if self
                    .invoke_raw(
                        player,
                        &format!("{HUD_VEHICLE_ROOT_CLIP}.createTextField"),
                        &[
                            AsValue::String(name.to_string()),
                            AsValue::Number(depth),
                            AsValue::Number(x),
                            AsValue::Number(y),
                            AsValue::Number(w),
                            AsValue::Number(h),
                        ],
                    )
                    .is_err()
                {
                    self.last.vehicle_hud_failed = true;
                    return Ok(());
                }
                let f_path = format!("{HUD_VEHICLE_ROOT_CLIP}.{name}");
                let _ = self.set_bool(player, &format!("{f_path}.html"), true);
                let _ = self.set_bool(player, &format!("{f_path}.selectable"), false);
                let _ = self.set_bool(player, &format!("{f_path}.multiline"), false);
                let _ = self.set_bool(player, &format!("{f_path}.wordWrap"), false);
            }
            for (bar_name, depth) in [("bg", 1.0), ("hp_fill", 2.0), ("boost_fill", 3.0)] {
                let _ = self.invoke_raw(
                    player,
                    &format!("{HUD_VEHICLE_ROOT_CLIP}.createEmptyMovieClip"),
                    &[AsValue::String(bar_name.to_string()), AsValue::Number(depth)],
                );
            }
            let bg_path = format!("{HUD_VEHICLE_ROOT_CLIP}.bg");
            let _ = self.draw_boss_card_polygon(
                player,
                &bg_path,
                0x0A141C,
                78.0,
                Some((1.5, 0x3A8CA8, 90.0)),
                &[
                    (0.0, 0.0),
                    (PANEL_W, 0.0),
                    (PANEL_W, PANEL_H),
                    (0.0, PANEL_H),
                ],
            );
            self.last.vehicle_hud_created = true;
        }

        let _ = self.set_bool(player, &format!("{HUD_VEHICLE_ROOT_CLIP}._visible"), true);

        let hp_fill_path = format!("{HUD_VEHICLE_ROOT_CLIP}.hp_fill");
        let _ = self.invoke_raw(player, &format!("{hp_fill_path}.clear"), &[]);
        let hp_w = (BAR_W * (f64::from(cur.hp_pct) / 100.0)).max(0.0);
        if hp_w > 0.5 {
            let hp_color = if cur.hp_critical { 0xE83838 } else { 0x48D058 };
            let _ = self.draw_boss_card_polygon(
                player,
                &hp_fill_path,
                hp_color,
                95.0,
                None,
                &[
                    (BAR_X, HP_BAR_Y),
                    (BAR_X + hp_w, HP_BAR_Y),
                    (BAR_X + hp_w, HP_BAR_Y + HP_BAR_H),
                    (BAR_X, HP_BAR_Y + HP_BAR_H),
                ],
            );
        }

        let boost_fill_path = format!("{HUD_VEHICLE_ROOT_CLIP}.boost_fill");
        let _ = self.invoke_raw(player, &format!("{boost_fill_path}.clear"), &[]);
        let boost_w = (BAR_W * (f64::from(cur.boost_pct) / 100.0)).max(0.0);
        if boost_w > 0.5 {
            let boost_color = if cur.boost_active { 0xFFD100 } else { 0x33D6FF };
            let _ = self.draw_boss_card_polygon(
                player,
                &boost_fill_path,
                boost_color,
                95.0,
                None,
                &[
                    (BAR_X, BOOST_BAR_Y),
                    (BAR_X + boost_w, BOOST_BAR_Y),
                    (BAR_X + boost_w, BOOST_BAR_Y + BOOST_BAR_H),
                    (BAR_X, BOOST_BAR_Y + BOOST_BAR_H),
                ],
            );
        }

        let _ = self.set_string(
            player,
            &format!("{HUD_VEHICLE_ROOT_CLIP}.header_tf.htmlText"),
            &format_willow_compact_html(&cur.header_text, 14, "#D6F5F5", "left"),
        );
        let hp_hex = if cur.hp_critical { "#FF5555" } else { "#FFFFFF" };
        let _ = self.set_string(
            player,
            &format!("{HUD_VEHICLE_ROOT_CLIP}.hp_tf.htmlText"),
            &format_willow_compact_html(&cur.hp_text, 14, hp_hex, "right"),
        );
        let boost_hex = if cur.boost_active { "#FFD100" } else { "#6ED4FF" };
        let _ = self.set_string(
            player,
            &format!("{HUD_VEHICLE_ROOT_CLIP}.boost_tf.htmlText"),
            &format_willow_body_html(&cur.boost_text, 12, boost_hex, "left"),
        );
        let _ = self.set_string(
            player,
            &format!("{HUD_VEHICLE_ROOT_CLIP}.turret_tf.htmlText"),
            &format_willow_body_html(&cur.turret_text, 12, "#FF8A38", "right"),
        );
        let _ = self.set_string(
            player,
            &format!("{HUD_VEHICLE_ROOT_CLIP}.prompt_tf.htmlText"),
            &format_willow_body_html(&cur.prompt_text, 11, "#A4E8F3", "center"),
        );

        self.last.vehicle_hud_visible = Some(true);
        self.last.vehicle_hud_key = Some(cur);
        Ok(())
    }

    fn draw_boss_card_polygon(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        fill_rgb: u32,
        fill_alpha: f64,
        stroke: Option<(f64, u32, f64)>,
        pts: &[(f64, f64)],
    ) -> Result<(), MovieError> {
        if pts.len() < 3 {
            return Ok(());
        }
        match stroke {
            Some((w, rgb, alpha)) => {
                self.invoke_raw(
                    player,
                    &format!("{clip_path}.lineStyle"),
                    &[
                        AsValue::Number(w),
                        AsValue::Number(f64::from(rgb)),
                        AsValue::Number(alpha),
                    ],
                )?;
            }
            None => {
                self.invoke_raw(player, &format!("{clip_path}.lineStyle"), &[])?;
            }
        }
        self.invoke_raw(
            player,
            &format!("{clip_path}.beginFill"),
            &[
                AsValue::Number(f64::from(fill_rgb)),
                AsValue::Number(fill_alpha),
            ],
        )?;
        self.invoke_raw(
            player,
            &format!("{clip_path}.moveTo"),
            &[AsValue::Number(pts[0].0), AsValue::Number(pts[0].1)],
        )?;
        for &(x, y) in &pts[1..] {
            self.invoke_raw(
                player,
                &format!("{clip_path}.lineTo"),
                &[AsValue::Number(x), AsValue::Number(y)],
            )?;
        }
        self.invoke_raw(
            player,
            &format!("{clip_path}.lineTo"),
            &[AsValue::Number(pts[0].0), AsValue::Number(pts[0].1)],
        )?;
        self.invoke_raw(player, &format!("{clip_path}.endFill"), &[])
    }

    fn sync_boss_intro_card(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: Option<&BossIntroCardView>,
    ) -> Result<(), MovieError> {
        const ROOT_NAME: &str = "__ow_boss_card";
        match card {
            None => {
                if self.last.boss_card_active {
                    if self.last.boss_card_created {
                        let _ = self.set_bool(player, &format!("{ROOT_NAME}._visible"), false);
                    }
                    if self.last.p1_visible != Some(true) {
                        self.set_bool(player, "p1._visible", true)?;
                        self.last.p1_visible = Some(true);
                    }
                    self.last.boss_card_active = false;
                }
                return Ok(());
            }
            Some(view) => {
                if self.last.p1_visible != Some(false) {
                    self.set_bool(player, "p1._visible", false)?;
                    self.last.p1_visible = Some(false);
                }
                self.last.boss_card_active = true;
                if self.last.boss_card_failed {
                    return Ok(());
                }
                if self.sync_boss_intro_card_inner(player, view).is_err() {
                    self.last.boss_card_failed = true;
                    if self.last.boss_card_created {
                        let _ = self.set_bool(player, &format!("{ROOT_NAME}._visible"), false);
                    }
                }
            }
        }
        Ok(())
    }

    /// Drives the native 2x supersampled `$WillowCompact` boss intro title card on `_root.__ow_boss_card`
    /// (depth `19_500`; **UNVERIFIED** host layout, animation curves, and palette calibration).
    fn sync_boss_intro_card_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        card: &BossIntroCardView,
    ) -> Result<(), MovieError> {
        const ROOT: &str = "__ow_boss_card";
        const LB: &str = "__ow_boss_card.letterbox";
        const SLASH: &str = "__ow_boss_card.slash_bg";
        const TITLE_GRP: &str = "__ow_boss_card.title_group";
        const TITLE_INK: &str = "__ow_boss_card.title_group.title_ink";
        const TITLE_ACCENT: &str = "__ow_boss_card.title_group.title_accent";
        const TITLE_FG: &str = "__ow_boss_card.title_group.title_fg";
        const FLAVOR_GRP: &str = "__ow_boss_card.flavor_group";
        const FLAVOR_BG: &str = "__ow_boss_card.flavor_group.flavor_bg";
        const FLAVOR_SHADOW: &str = "__ow_boss_card.flavor_group.flavor_shadow";
        const FLAVOR_FG: &str = "__ow_boss_card.flavor_group.flavor_fg";
        // Staggered tagline threshold & letterbox fraction unified with `crate::overlay`
        // (`InterpData_1` `1.40 / 4.65 s` ≈ `0.301`, `BOSS_BAR_FRACTION = 0.115` -> `82.8 px`
        // at 720p; UNVERIFIED live in-game, calibrated from cooked `Prop_TitleCard_02`).
        let flavor_start_progress = f64::from(BOSS_INTRO_FLAVOR_START);
        let letterbox_max_h = HUD_STAGE_HEIGHT * f64::from(BOSS_BAR_FRACTION);
        const BANNER_ANCHOR_X: f64 = 58.0; // UNVERIFIED host calibration
        const BANNER_ANCHOR_Y: f64 = 398.0; // UNVERIFIED host calibration
        const BANNER_H: f64 = 104.0; // UNVERIFIED host calibration
        const FLAVOR_ANCHOR_X: f64 = 84.0; // UNVERIFIED host calibration
        const FLAVOR_ANCHOR_Y: f64 = 512.0; // UNVERIFIED host calibration

        if !self.last.boss_card_created {
            self.invoke_raw(
                player,
                "createEmptyMovieClip",
                &[AsValue::String(ROOT.to_string()), AsValue::Number(19_500.0)],
            )?;
            self.invoke_raw(
                player,
                &format!("{ROOT}.createEmptyMovieClip"),
                &[AsValue::String("letterbox".to_string()), AsValue::Number(10.0)],
            )?;
            self.invoke_raw(
                player,
                &format!("{ROOT}.createEmptyMovieClip"),
                &[AsValue::String("slash_bg".to_string()), AsValue::Number(20.0)],
            )?;
            self.invoke_raw(
                player,
                &format!("{ROOT}.createEmptyMovieClip"),
                &[AsValue::String("title_group".to_string()), AsValue::Number(30.0)],
            )?;
            self.invoke_raw(
                player,
                &format!("{ROOT}.createEmptyMovieClip"),
                &[AsValue::String("flavor_group".to_string()), AsValue::Number(40.0)],
            )?;
            // Slant angles aligned with cooked `InterpData_1` (`titlecard_textures.rs`:
            // `TITLE_SLANT_DEG = -5.56`, `FLAVOR_SLANT_DEG = -8.11`; UNVERIFIED live).
            self.set_number(player, &format!("{SLASH}._rotation"), -5.56)?;
            self.set_number(player, &format!("{TITLE_GRP}._rotation"), -5.56)?;
            self.set_number(player, &format!("{FLAVOR_GRP}._rotation"), -8.11)?;

            // Title text layers inside `title_group` (`+5,+5` ink, `+2.5,+2.5` accent, `0,0` fg).
            for (name, depth, ox, oy) in [
                ("title_ink", 10.0, 26.0 + 5.0, 12.0 + 5.0),
                ("title_accent", 20.0, 26.0 + 2.5, 12.0 + 2.5),
                ("title_fg", 30.0, 26.0, 12.0),
            ] {
                self.invoke_raw(
                    player,
                    &format!("{TITLE_GRP}.createTextField"),
                    &[
                        AsValue::String(name.to_string()),
                        AsValue::Number(depth),
                        AsValue::Number(ox),
                        AsValue::Number(oy),
                        AsValue::Number(820.0),
                        AsValue::Number(96.0),
                    ],
                )?;
            }
            for field in [TITLE_INK, TITLE_ACCENT, TITLE_FG] {
                let _ = self.set_bool(player, &format!("{field}.embedFonts"), true);
                let _ = self.set_bool(player, &format!("{field}.html"), true);
                let _ = self.set_string(player, &format!("{field}.antiAliasType"), "advanced");
                let _ = self.set_bool(player, &format!("{field}.selectable"), false);
                let _ = self.set_bool(player, &format!("{field}.multiline"), false);
                let _ = self.set_bool(player, &format!("{field}.wordWrap"), false);
                let _ = self.set_bool(player, &format!("{field}.border"), false);
                let _ = self.set_bool(player, &format!("{field}.background"), false);
            }

            // Flavor tagline ribbon + shadow + foreground inside `flavor_group`.
            self.invoke_raw(
                player,
                &format!("{FLAVOR_GRP}.createEmptyMovieClip"),
                &[AsValue::String("flavor_bg".to_string()), AsValue::Number(10.0)],
            )?;
            for (name, depth, ox, oy) in [
                ("flavor_shadow", 20.0, 20.0 + 2.0, 7.0 + 2.0),
                ("flavor_fg", 30.0, 20.0, 7.0),
            ] {
                self.invoke_raw(
                    player,
                    &format!("{FLAVOR_GRP}.createTextField"),
                    &[
                        AsValue::String(name.to_string()),
                        AsValue::Number(depth),
                        AsValue::Number(ox),
                        AsValue::Number(oy),
                        AsValue::Number(760.0),
                        AsValue::Number(42.0),
                    ],
                )?;
            }
            for field in [FLAVOR_SHADOW, FLAVOR_FG] {
                let _ = self.set_bool(player, &format!("{field}.embedFonts"), true);
                let _ = self.set_bool(player, &format!("{field}.html"), true);
                let _ = self.set_string(player, &format!("{field}.antiAliasType"), "advanced");
                let _ = self.set_bool(player, &format!("{field}.selectable"), false);
                let _ = self.set_bool(player, &format!("{field}.multiline"), false);
                let _ = self.set_bool(player, &format!("{field}.wordWrap"), false);
                let _ = self.set_bool(player, &format!("{field}.border"), false);
                let _ = self.set_bool(player, &format!("{field}.background"), false);
            }

            self.last.boss_card_created = true;
            self.last.boss_card_content = None;
            self.last.boss_card_letterbox_key = None;
            self.last.boss_card_flavor_visible = None;
        }

        self.set_bool(player, &format!("{ROOT}._visible"), true)?;

        // Theme palette unified with `overlay::boss_intro_theme_hex_colors` (`Mati_TCText_*`
        // calibrated linear->sRGB palettes; UNVERIFIED live).
        let hex_pal = boss_intro_theme_hex_colors(card.theme);
        let primary_rgb = parse_hex_rgb_u32(hex_pal.accent_primary, 0x1E82FF);
        let secondary_rgb = parse_hex_rgb_u32(hex_pal.accent_secondary, 0xFF6B1A);
        let secondary_css = hex_pal.accent_secondary;
        let title_css = hex_pal.title_text;
        let plate_rgb = parse_hex_rgb_u32(hex_pal.plate_bg, 0x0F131A);
        let tagline_bg_rgb = parse_hex_rgb_u32(hex_pal.tagline_bg, 0x101B2E);
        let tagline_css = hex_pal.tagline_text;
        let ink_rgb = parse_hex_rgb_u32(hex_pal.ink, 0x060608);
        let ink_css = hex_pal.ink;

        let content = AppliedBossCardContent {
            boss_id: card.boss_id.clone(),
            title: card.title.clone(),
            tagline: card.tagline.clone(),
            theme: card.theme,
        };
        if self.last.boss_card_content.as_ref() != Some(&content) {
            let title_trimmed = content.title.trim();
            let enc_title = encode_html_text(title_trimmed);
            let mut chosen_size: u32 = 76;
            let mut measured_w: f64 = 0.0;
            for &sz in &[76u32, 64, 54, 44] {
                chosen_size = sz;
                let fg_html = format!(
                    "<p align=\"left\"><font face=\"$WillowCompact\" size=\"{sz}\" color=\"{title_css}\"><b>{enc_title}</b></font></p>"
                );
                self.set_string(player, &format!("{TITLE_FG}.htmlText"), &fg_html)?;
                let tw = self
                    .get_number(player, &format!("{TITLE_FG}.textWidth"))
                    .unwrap_or(0.0);
                measured_w = if tw.is_finite() && tw > 0.0 { tw } else { 0.0 };
                if measured_w <= 760.0 {
                    break;
                }
            }
            let ink_html = format!(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"{chosen_size}\" color=\"{ink_css}\"><b>{enc_title}</b></font></p>"
            );
            let accent_html = format!(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"{chosen_size}\" color=\"{secondary_css}\"><b>{enc_title}</b></font></p>"
            );
            self.set_string(player, &format!("{TITLE_INK}.htmlText"), &ink_html)?;
            self.set_string(player, &format!("{TITLE_ACCENT}.htmlText"), &accent_html)?;

            let fallback_w =
                (title_trimmed.chars().count() as f64) * (f64::from(chosen_size) * 0.48);
            let title_w = if measured_w > 0.0 { measured_w } else { fallback_w };
            let w = (title_w + 96.0).clamp(420.0, 880.0);
            let h = BANNER_H;
            let sk = 26.0;

            // Redraw true anti-aliased vector slanted comic-book splash banner via Flash Drawing API.
            self.invoke_raw(player, &format!("{SLASH}.clear"), &[])?;
            // 1) Heavy offset `#060608` drop-plate.
            self.draw_boss_card_polygon(
                player,
                SLASH,
                ink_rgb,
                96.0,
                None,
                &[
                    (sk + 9.0, 10.0),
                    (w + 27.0, 10.0),
                    (w - sk + 27.0, h + 10.0),
                    (9.0, h + 10.0),
                ],
            )?;
            // 2) Primary color slash slab with `3.0 px` `#060608` comic outline.
            self.draw_boss_card_polygon(
                player,
                SLASH,
                primary_rgb,
                100.0,
                Some((3.0, ink_rgb, 100.0)),
                &[(sk, 0.0), (w + 16.0, 0.0), (w - sk + 16.0, h), (0.0, h)],
            )?;
            // 3) 3 tapered kinetic speed-shards trailing off the right cut.
            self.draw_boss_card_polygon(
                player,
                SLASH,
                primary_rgb,
                100.0,
                Some((2.0, ink_rgb, 100.0)),
                &[
                    (w + 26.0, 6.0),
                    (w + 96.0, 6.0),
                    (w + 78.0, 26.0),
                    (w + 19.0, 26.0),
                ],
            )?;
            self.draw_boss_card_polygon(
                player,
                SLASH,
                secondary_rgb,
                100.0,
                Some((2.0, ink_rgb, 100.0)),
                &[
                    (w + 16.0, 36.0),
                    (w + 118.0, 36.0),
                    (w + 96.0, 56.0),
                    (w + 9.0, 56.0),
                ],
            )?;
            self.draw_boss_card_polygon(
                player,
                SLASH,
                primary_rgb,
                100.0,
                Some((2.0, ink_rgb, 100.0)),
                &[
                    (w + 6.0, 68.0),
                    (w + 74.0, 68.0),
                    (w + 56.0, 88.0),
                    (w - 2.0, 88.0),
                ],
            )?;
            // 4) `6 px` secondary accent leading bevel.
            self.draw_boss_card_polygon(
                player,
                SLASH,
                secondary_rgb,
                100.0,
                None,
                &[
                    (sk + 3.0, 3.0),
                    (sk + 9.0, 3.0),
                    (9.0, h - 3.0),
                    (3.0, h - 3.0),
                ],
            )?;
            // 5) Deep-ink inner plate (`plate_bg`, alpha 94) with `3.0 px` `#060608` comic outline.
            self.draw_boss_card_polygon(
                player,
                SLASH,
                plate_rgb,
                94.0,
                Some((3.0, ink_rgb, 100.0)),
                &[
                    (sk + 12.0, 6.0),
                    (w - 6.0, 6.0),
                    (w - sk - 6.0, h - 6.0),
                    (12.0, h - 6.0),
                ],
            )?;

            // Flavor tagline text (`$WillowBody`, size 24) + slanted ribbon background.
            // When `card.tagline` is empty (default until verified localized flavor / `Tex_TCNames_*`
            // compositing is wired), skip drawing the ribbon and leave only the `$WillowCompact` title.
            let tagline_trimmed = content.tagline.trim();
            self.invoke_raw(player, &format!("{FLAVOR_BG}.clear"), &[])?;
            if tagline_trimmed.is_empty() {
                self.set_string(player, &format!("{FLAVOR_FG}.htmlText"), "")?;
                self.set_string(player, &format!("{FLAVOR_SHADOW}.htmlText"), "")?;
                self.set_bool(player, &format!("{FLAVOR_GRP}._visible"), false)?;
                self.last.boss_card_flavor_visible = Some(false);
            } else {
                let enc_tag = encode_html_text(tagline_trimmed);
                let flavor_fg_html = format!(
                    "<p align=\"left\"><font face=\"$WillowBody\" size=\"24\" color=\"{tagline_css}\"><b>{enc_tag}</b></font></p>"
                );
                let flavor_sh_html = format!(
                    "<p align=\"left\"><font face=\"$WillowBody\" size=\"24\" color=\"{ink_css}\"><b>{enc_tag}</b></font></p>"
                );
                self.set_string(player, &format!("{FLAVOR_FG}.htmlText"), &flavor_fg_html)?;
                self.set_string(player, &format!("{FLAVOR_SHADOW}.htmlText"), &flavor_sh_html)?;
                let f_tw = self
                    .get_number(player, &format!("{FLAVOR_FG}.textWidth"))
                    .unwrap_or(0.0);
                let f_fallback = (tagline_trimmed.chars().count() as f64) * 13.5;
                let fw = ((if f_tw.is_finite() && f_tw > 0.0 {
                    f_tw
                } else {
                    f_fallback
                }) + 56.0)
                    .clamp(240.0, 780.0);
                let fh = 42.0;
                let fsk = 12.0;
                self.draw_boss_card_polygon(
                    player,
                    FLAVOR_BG,
                    ink_rgb,
                    92.0,
                    None,
                    &[
                        (fsk + 5.0, 5.0),
                        (fw + 5.0, 5.0),
                        (fw - fsk + 5.0, fh + 5.0),
                        (5.0, fh + 5.0),
                    ],
                )?;
                self.draw_boss_card_polygon(
                    player,
                    FLAVOR_BG,
                    tagline_bg_rgb,
                    94.0,
                    Some((2.5, ink_rgb, 100.0)),
                    &[(fsk, 0.0), (fw, 0.0), (fw - fsk, fh), (0.0, fh)],
                )?;
                self.draw_boss_card_polygon(
                    player,
                    FLAVOR_BG,
                    secondary_rgb,
                    100.0,
                    None,
                    &[
                        (fsk + 2.0, 2.0),
                        (fsk + 8.0, 2.0),
                        (8.0, fh - 2.0),
                        (2.0, fh - 2.0),
                    ],
                )?;
            }

            self.last.boss_card_content = Some(content);
        }

        // Per-frame kinetic animation curves unified with `overlay::boss_intro_choreography`
        // (`InterpData_1` staggered title -> delayed flavor-text punch-in; UNVERIFIED live).
        let p = if card.progress.is_finite() {
            f64::from(card.progress).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fa = if card.freeze_alpha.is_finite() {
            f64::from(card.freeze_alpha).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let choreo = boss_intro_choreography(card.progress);

        let bar_h = letterbox_max_h * f64::from(choreo.bar_slide);
        let vig_alpha = 12.0 * fa * f64::from(choreo.bg_alpha);
        let lb_key = (
            (bar_h * 2.0).round() as i32,
            (vig_alpha * 2.0).round() as i32,
            card.theme,
        );
        if self.last.boss_card_letterbox_key != Some(lb_key) {
            self.invoke_raw(player, &format!("{LB}.clear"), &[])?;
            if vig_alpha > 0.25 {
                self.draw_boss_card_polygon(
                    player,
                    LB,
                    0x080A10,
                    vig_alpha,
                    None,
                    &[
                        (0.0, 0.0),
                        (HUD_STAGE_WIDTH, 0.0),
                        (HUD_STAGE_WIDTH, HUD_STAGE_HEIGHT),
                        (0.0, HUD_STAGE_HEIGHT),
                    ],
                )?;
            }
            if bar_h > 0.5 {
                // Top 100% opaque matte black bar + 3 px primary accent inner rule + 1.5 px white tick.
                self.draw_boss_card_polygon(
                    player,
                    LB,
                    0x08080A,
                    100.0,
                    None,
                    &[(0.0, 0.0), (HUD_STAGE_WIDTH, 0.0), (HUD_STAGE_WIDTH, bar_h), (0.0, bar_h)],
                )?;
                let rule_top = (bar_h - 3.0).max(0.0);
                self.draw_boss_card_polygon(
                    player,
                    LB,
                    primary_rgb,
                    100.0,
                    None,
                    &[
                        (0.0, rule_top),
                        (HUD_STAGE_WIDTH, rule_top),
                        (HUD_STAGE_WIDTH, bar_h),
                        (0.0, bar_h),
                    ],
                )?;
                if bar_h > 4.5 {
                    self.draw_boss_card_polygon(
                        player,
                        LB,
                        0xFFFFFF,
                        85.0,
                        None,
                        &[
                            (0.0, rule_top - 1.5),
                            (HUD_STAGE_WIDTH, rule_top - 1.5),
                            (HUD_STAGE_WIDTH, rule_top),
                            (0.0, rule_top),
                        ],
                    )?;
                }
                // Bottom 100% opaque matte black bar + 3 px primary accent inner rule + 1.5 px white tick.
                let bot_y = HUD_STAGE_HEIGHT - bar_h;
                self.draw_boss_card_polygon(
                    player,
                    LB,
                    0x08080A,
                    100.0,
                    None,
                    &[
                        (0.0, bot_y),
                        (HUD_STAGE_WIDTH, bot_y),
                        (HUD_STAGE_WIDTH, HUD_STAGE_HEIGHT),
                        (0.0, HUD_STAGE_HEIGHT),
                    ],
                )?;
                let bot_rule_end = (bot_y + 3.0).min(HUD_STAGE_HEIGHT);
                self.draw_boss_card_polygon(
                    player,
                    LB,
                    primary_rgb,
                    100.0,
                    None,
                    &[
                        (0.0, bot_y),
                        (HUD_STAGE_WIDTH, bot_y),
                        (HUD_STAGE_WIDTH, bot_rule_end),
                        (0.0, bot_rule_end),
                    ],
                )?;
                if bar_h > 4.5 {
                    self.draw_boss_card_polygon(
                        player,
                        LB,
                        0xFFFFFF,
                        85.0,
                        None,
                        &[
                            (0.0, bot_rule_end),
                            (HUD_STAGE_WIDTH, bot_rule_end),
                            (HUD_STAGE_WIDTH, bot_rule_end + 1.5),
                            (0.0, bot_rule_end + 1.5),
                        ],
                    )?;
                }
            }
            self.last.boss_card_letterbox_key = Some(lb_key);
        }

        // Title + slash banner kinetic slam-in (`114% -> 100%` overshoot + `+10 px` hold drift).
        let title_enter = f64::from(choreo.title_slide_in);
        let title_scale = 100.0 + 14.0 * (1.0 - title_enter);
        let title_drift = 10.0 * f64::from(choreo.title_drift);
        let title_exit = 160.0 * f64::from(choreo.exit_t);
        let title_alpha = 100.0 * f64::from(choreo.title_alpha);
        let banner_x = BANNER_ANCHOR_X - 240.0 * (1.0 - title_enter) + title_drift + title_exit;
        for clip in [SLASH, TITLE_GRP] {
            self.set_number(player, &format!("{clip}._x"), banner_x)?;
            self.set_number(player, &format!("{clip}._y"), BANNER_ANCHOR_Y)?;
            self.set_number(player, &format!("{clip}._xscale"), title_scale)?;
            self.set_number(player, &format!("{clip}._yscale"), title_scale)?;
            self.set_number(player, &format!("{clip}._alpha"), title_alpha)?;
        }

        // Staggered flavor tagline ribbon (`progress >= BOSS_INTRO_FLAVOR_START`, `114% -> 100%`
        // punch-in + `+10 px` hold drift).
        let flavor_vis = p >= flavor_start_progress && !card.tagline.trim().is_empty();
        if self.last.boss_card_flavor_visible != Some(flavor_vis) {
            self.set_bool(player, &format!("{FLAVOR_GRP}._visible"), flavor_vis)?;
            self.last.boss_card_flavor_visible = Some(flavor_vis);
        }
        if flavor_vis {
            let f_enter = f64::from(choreo.flavor_slide_in);
            let f_scale = 100.0 + 14.0 * (1.0 - f_enter);
            let f_drift = 10.0 * f64::from(choreo.flavor_drift);
            let f_exit = 160.0 * f64::from(choreo.exit_t);
            let f_alpha = 100.0 * f64::from(choreo.flavor_alpha);
            let flavor_x = FLAVOR_ANCHOR_X - 180.0 * (1.0 - f_enter) + f_drift + f_exit;
            self.set_number(player, &format!("{FLAVOR_GRP}._x"), flavor_x)?;
            self.set_number(player, &format!("{FLAVOR_GRP}._y"), FLAVOR_ANCHOR_Y)?;
            self.set_number(player, &format!("{FLAVOR_GRP}._xscale"), f_scale)?;
            self.set_number(player, &format!("{FLAVOR_GRP}._yscale"), f_scale)?;
            self.set_number(player, &format!("{FLAVOR_GRP}._alpha"), f_alpha)?;
        }

        Ok(())
    }

    fn bootup_clip_path(&self) -> Option<&'static str> {
        if self.p1_keys.contains("bootup") {
            Some("p1.bootup")
        } else if self.p1_keys.contains("init") {
            Some("p1.init")
        } else {
            None
        }
    }

    /// Polls whether an actively playing `p1.init` (or `p1.bootup`) sequence has completed,
    /// timed out, hit its trailing single-module white fly-in window, or been interrupted by FFYL.
    /// Called at the top of `sync_state` before `health_bootup_in_flight` is evaluated so the exact
    /// completion tick immediately restores crosshairs, mission tracker, world discovery, waypoint,
    /// and all HUD modules with zero stale suppression.
    fn poll_hud_bootup_completion(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
    ) -> Result<(), MovieError> {
        let (Some(clip_path), Some(playing)) = (self.bootup_clip_path(), self.active_bootup_playing) else {
            return Ok(());
        };
        let timeout_sec = if self.use_scaled_health_bootup {
            playing.module.scaled_duration_sec()
        } else {
            playing.module.duration_sec()
        };
        let timed_out = self.active_bootup_elapsed_sec >= timeout_sec;
        let current_init_frame = if clip_path == "p1.init"
            && (self.active_bootup_elapsed_sec >= 0.5 || self.bootup_subclip_scan_due)
        {
            self.get_number(player, "p1.init._currentframe")
                .ok()
                .filter(|f| f.is_finite() && *f >= 1.0)
        } else {
            None
        };
        let start_frame = playing.module.start_frame();
        let total_init_frames = if clip_path == "p1.init" && current_init_frame.is_some() {
            self.get_number(player, "p1.init._totalframes")
                .ok()
                .filter(|f| f.is_finite() && *f >= 1.0)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let is_real_init = total_init_frames >= 368.0;
        let advanced_past_start = if is_real_init {
            current_init_frame.is_some_and(|f| f > f64::from(start_frame) + 0.5)
        } else {
            current_init_frame.is_some_and(|f| f >= 2.0)
        };
        if advanced_past_start {
            self.bootup_saw_frame_gt_1 = true;
        }
        let returned_to_none = self.bootup_saw_frame_gt_1
            && current_init_frame.is_some_and(|f| (f - 1.0).abs() < 0.5);
        let reached_health_end = playing.module == HudBootupModule::Health
            && current_init_frame.is_some_and(|f| f >= 367.5);
        let reached_fly_in = current_init_frame.is_some_and(|f| {
            playing
                .module
                .fly_in_dismiss_frame_range()
                .is_some_and(|(start, end)| {
                    f >= f64::from(start) - 0.5 && f <= f64::from(end) + 0.5
                })
        });
        let injured_interrupt = matches!(state.down_phase, DownPhase::Downed | DownPhase::BleedingOut);
        if timed_out
            || returned_to_none
            || reached_health_end
            || reached_fly_in
            || injured_interrupt
        {
            // Immediately unlock `mission_tracker_unlocked` when `p1.init` `"health"` reaches
            // F368 / finishes (or `"objective"` finishes) so `p1.MissionNotifications` restores on
            // the exact completion tick with ZERO ~0.7 s stall!
            if !injured_interrupt
                && matches!(
                    playing.module,
                    HudBootupModule::Health | HudBootupModule::Objective
                )
            {
                self.mission_tracker_unlocked = true;
            }
            self.goto_and_stop_label(player, Some(clip_path), "none")?;
            self.set_bool(player, &format!("{clip_path}._visible"), false)?;
            self.restore_hud_modules_after_bootup(player, state)?;
            if reached_fly_in {
                let flash_clip = match playing.module {
                    HudBootupModule::Weapon if self.p1_keys.contains("bullets") => Some("p1.bullets.flash"),
                    HudBootupModule::Grenade if self.p1_keys.contains("grenades") => Some("p1.grenades.flash"),
                    HudBootupModule::Skills if self.p1_keys.contains("character") => Some("p1.character.flash"),
                    HudBootupModule::Shield if self.p1_keys.contains("shield") => Some("p1.shield.flash"),
                    _ => None,
                };
                if let Some(flash_path) = flash_clip {
                    let _ = self.goto_and_play_label(player, Some(flash_path), "go");
                    self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(0.6);
                }
            }
            self.active_bootup_playing = None;
            self.active_bootup_elapsed_sec = 0.0;
            self.bootup_saw_frame_gt_1 = false;
            self.bootup_frame1_retried = false;
            self.bootup_auto_dismissed = Some(playing);
            self.inspected_init_instances.clear();
            self.bootup_subclip_scan_due = false;
        } else if clip_path == "p1.init"
            && !self.bootup_saw_frame_gt_1
            && !self.bootup_frame1_retried
            && self.active_bootup_elapsed_sec >= 0.25
            && current_init_frame.is_some_and(|f| {
                (f - 1.0).abs() < 0.5
                    || (is_real_init && (f - f64::from(start_frame)).abs() < 0.5)
            })
        {
            // Anti-stall recovery: if an earlier queued Frame 1 `Stop()` raced with
            // `gotoAndPlay(label)` on the start tick (freezing `p1.init` either on Frame 1 or on
            // the module's start frame such as Frame 2 `"health"`), re-issue the play jump once
            // so `p1.init` visibly advances through its full timeline (**UNVERIFIED** host guard).
            self.bootup_frame1_retried = true;
            let _ = self.set_bool(player, "p1._visible", true);
            self.last.p1_visible = Some(true);
            let _ = self.set_bool(player, "p1.init._visible", true);
            let _ = self.set_number(player, "p1.init._alpha", 100.0);
            if is_real_init
                && current_init_frame.is_some_and(|f| (f - f64::from(start_frame)).abs() < 0.5)
            {
                let _ = self.goto_and_play_frame(player, Some("p1.init"), start_frame + 1);
            } else {
                let _ = self.goto_and_play_label(player, Some("p1.init"), playing.module.frame_label());
            }
        } else if clip_path == "p1.init" && self.bootup_subclip_scan_due {
            self.suppress_p1_init_bracket_subclips(player, playing.module);
        }
        Ok(())
    }

    fn sync_hud_bootup(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
    ) -> Result<(), MovieError> {
        let desired = state
            .hud_bootup
            .as_ref()
            .map_or_else(AppliedHudBootup::default, |b| AppliedHudBootup {
                active: b.active,
                sequence_id: if b.active { b.sequence_id } else { 0 },
                module: if b.active { b.module } else { HudBootupModule::default() },
            });

        // Real `UI_HUD/HUD.swf` places per-module ECHO HUD bootup on `p1.init` (Sprite 926,
        // labels `"health"`, `"weapon"`, `"grenade"`, `"skills"`, `"shield"`, `"objective"`).
        // Also support synthetic `p1.bootup` (`"go"` / `"none"`) when present.
        let target: Option<(&'static str, &'static str)> = self.bootup_clip_path().map(|clip| {
            let label = if clip == "p1.bootup" {
                "go"
            } else {
                desired.module.frame_label()
            };
            (clip, label)
        });

        if desired.active && self.bootup_auto_dismissed == Some(desired) {
            self.last.hud_bootup = Some(desired);
            return Ok(());
        }
        if self.last.hud_bootup == Some(desired) {
            return Ok(());
        }

        if let Some((clip_path, play_label)) = target {
            let prev = self.last.hud_bootup.unwrap_or_default();
            if desired.active {
                let retrigger = !prev.active
                    || desired.module != prev.module
                    || (desired.sequence_id != 0 && desired.sequence_id != prev.sequence_id);
                if retrigger {
                    // Enforce `WillowHUDGFxMovie::UpdateBootup` `PlayedInitFrames` case-insensitive
                    // deduplication and `0.2 s` cooldown (`docs/verification/NATIVE_HUD_BOOTUP.md:23-33`).
                    if clip_path == "p1.init" {
                        let label_key = play_label.to_ascii_lowercase();
                        if self.played_init_frames.contains(&label_key) {
                            self.last.hud_bootup = Some(desired);
                            return Ok(());
                        }
                        if let Some(last_t) = self.last_bootup_trigger_sec
                            && self.post_boot_seconds - last_t < HUD_BOOTUP_COOLDOWN_SEC
                        {
                            // Keep `self.last.hud_bootup` unchanged so the pending trigger fires as
                            // soon as the `0.2 s` cooldown elapses on a subsequent tick.
                            return Ok(());
                        }
                    }
                    if self
                        .active_bootup_playing
                        .is_some_and(|p| p.module != desired.module)
                        || (prev.active && desired.module != prev.module)
                    {
                        self.restore_hud_modules_after_bootup(player, state)?;
                    }
                    if desired.module == HudBootupModule::Health {
                        for clip in [
                            "health",
                            "shield",
                            "bullets",
                            "grenades",
                            "character",
                            "xpbar",
                            "levelClassMod",
                            "triggeredSkills",
                            "MissionNotifications",
                            "crosshairs",
                        ] {
                            if self.p1_keys.contains(clip) {
                                self.set_bool(player, &format!("p1.{clip}._visible"), false)?;
                                match clip {
                                    "shield" => self.last.shield_visible = Some(false),
                                    "bullets" => self.last.bullets_visible = Some(false),
                                    "grenades" => self.last.grenades_visible = Some(false),
                                    "character" => self.last.character_visible = Some(false),
                                    "MissionNotifications" => {
                                        self.last.mission_notifications_visible = Some(false);
                                    }
                                    "crosshairs" => {
                                        self.last.crosshairs_visible = Some(false);
                                        self.set_bool(player, "p1.crosshairs.outer._visible", false)?;
                                        self.last.crosshairs_outer_visible = Some(false);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if self.p1_keys.contains("minimapEcho") {
                            self.set_bool(player, "p1.minimapEcho.minimap._visible", false)?;
                            self.last.show_minimap_inner = Some(false);
                        }
                    } else if desired.module == HudBootupModule::Objective
                        && self.p1_keys.contains("MissionNotifications")
                    {
                        self.set_bool(player, "p1.MissionNotifications._visible", false)?;
                        self.last.mission_notifications_visible = Some(false);
                    }
                    if clip_path == "p1.init" {
                        self.played_init_frames.insert(play_label.to_ascii_lowercase());
                        self.last_bootup_trigger_sec = Some(self.post_boot_seconds);
                    }
                    self.active_bootup_playing = Some(desired);
                    self.active_bootup_elapsed_sec = 0.0;
                    self.bootup_saw_frame_gt_1 = false;
                    self.bootup_frame1_retried = false;
                    self.bootup_auto_dismissed = None;
                    self.inspected_init_instances.clear();
                    if self.last.p1_visible != Some(true) {
                        self.set_bool(player, "p1._visible", true)?;
                        self.last.p1_visible = Some(true);
                    }
                    self.set_bool(player, &format!("{clip_path}._visible"), true)?;
                    let _ = self.set_number(player, &format!("{clip_path}._alpha"), 100.0);
                    self.goto_and_play_label(player, Some(clip_path), play_label)?;
                    if clip_path == "p1.init" {
                        if desired.module == HudBootupModule::Health {
                            // Synchronously seed Frame 2's opening title and visibility because
                            // Ruffle's `advance()` already ran earlier in the frame; Frame 0
                            // immediately shows `"BOOT SEQUENCE INITIATED"` while the next tick
                            // steps F2's `DoAction` without swallowing `PlaySpecialUISound`
                            // callbacks (**UNVERIFIED** host synchronization).
                            let _ = self.set_bool(player, "p1.init.titleText._visible", true);
                            let _ = self.set_string(
                                player,
                                "p1.init.titleText.text.text",
                                "BOOT SEQUENCE INITIATED",
                            );
                        }
                        self.bootup_subclip_scan_due = true;
                        self.suppress_p1_init_bracket_subclips(player, desired.module);
                    }
                }
            } else if !state.hud_booted && (prev.active || self.active_bootup_playing.is_some()) {
                // Only force-abort an in-progress `p1.init` playback if the HUD itself was reset
                // (`!state.hud_booted`). While `state.hud_booted` remains `true`, let `p1.init`
                // finish naturally to F368 `"none"` / `fly_in_dismiss_frame_range` / its 24 fps
                // `duration_sec()` ceiling instead of cutting it off early when sim timers drift.
                self.goto_and_stop_label(player, Some(clip_path), "none")?;
                self.set_bool(player, &format!("{clip_path}._visible"), false)?;
                self.restore_hud_modules_after_bootup(player, state)?;
                self.active_bootup_playing = None;
                self.active_bootup_elapsed_sec = 0.0;
                self.bootup_saw_frame_gt_1 = false;
                self.bootup_frame1_retried = false;
                self.bootup_auto_dismissed = None;
                self.inspected_init_instances.clear();
                self.bootup_subclip_scan_due = false;
            }
        }
        self.last.hud_bootup = Some(desired);
        Ok(())
    }

    /// Surgically suppresses positively identified stray decorative `[ ]` corner brackets
    /// (`4x Sprite 891`, `Shape 733`, 48 frames, tiny square footprint at `y in -60..=60`) across
    /// all bootup modules, and lower `[ ]` module icon boxes (`Sprite 906` and siblings with a
    /// nested `instance*` child at `y in -60..=60`) strictly on single-module bootups
    /// (`module != HudBootupModule::Health`) so `p1.init` `"health"` F78 (`Sprite 890`) and F172
    /// (`Sprite 895`) render completely intact alongside `titleText`, `textbkgd`, `initializing`,
    /// unnamed header/title wipe clips (`x ~= 22, y in -153..-122, 19 frames`), and the cyan
    /// progress bar (**UNVERIFIED** host suppression).
    fn suppress_p1_init_bracket_subclips(
        &mut self,
        player: &mut RuffleMoviePlayer,
        module: HudBootupModule,
    ) {
        self.bootup_subclip_scan_due = false;
        if let Ok(keys) = player.list_keys(self.movie, "p1.init") {
            self.avm_calls_total += 1;
            for key in keys {
                if !key.starts_with("instance")
                    || !self.inspected_init_instances.insert(key.clone())
                {
                    continue;
                }
                let sub_path = format!("p1.init.{key}");
                let Ok(x) = self.get_number(player, &format!("{sub_path}._x")) else {
                    continue;
                };
                let Ok(y) = self.get_number(player, &format!("{sub_path}._y")) else {
                    continue;
                };
                let Ok(w) = self.get_number(player, &format!("{sub_path}._width")) else {
                    continue;
                };
                let Ok(h) = self.get_number(player, &format!("{sub_path}._height")) else {
                    continue;
                };
                let total_frames = self
                    .get_number(player, &format!("{sub_path}._totalframes"))
                    .ok();
                let has_nested_instance = player.list_keys(self.movie, &sub_path).ok().is_some_and(
                    |sub_keys| {
                        self.avm_calls_total += 1;
                        sub_keys.iter().any(|k| k.starts_with("instance"))
                    },
                );
                if is_p1_init_stray_bracket_clip_for_module(
                    module,
                    x,
                    y,
                    w,
                    h,
                    total_frames,
                    has_nested_instance,
                ) {
                    let _ = self.goto_and_stop_frame(player, Some(&sub_path), 1);
                    let _ = self.set_bool(player, &format!("{sub_path}._visible"), false);
                }
            }
        }
    }

    /// Restores `_visible` on every `p1` module hidden by `UI_HUD/HUD.swf` `p1.init` Frame 2
    /// (`"health"` ActionScript hides `health`, `shield`, `bullets`, `xpbar`, `levelClassMod`,
    /// `triggeredSkills`, `character`, `grenades`, and `minimapEcho.minimap`) when `p1.init`
    /// stops early before Frame 368 (`"none"`), keeping `self.last` caches coherent so steady-state
    /// frames emit zero extra AVM1 calls.
    fn restore_hud_modules_after_bootup(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
    ) -> Result<(), MovieError> {
        for clip in [
            "health",
            "health_icon",
            "xpbar",
            "levelClassMod",
            "triggeredSkills",
            "MissionNotifications",
            "crosshairs",
        ] {
            if self.p1_keys.contains(clip) {
                let vis = if clip == "crosshairs" {
                    state.hud_booted && state.weapon_out
                } else if clip == "MissionNotifications" {
                    state.hud_booted && self.mission_tracker_unlocked
                } else {
                    state.hud_booted
                };
                self.set_bool(player, &format!("p1.{clip}._visible"), vis)?;
                if clip == "MissionNotifications" {
                    self.last.mission_notifications_visible = Some(vis);
                }
                if clip == "crosshairs" {
                    self.last.crosshairs_visible = Some(vis);
                    let outer_vis = vis && !self.is_hip_crosshair_hidden();
                    self.set_bool(player, "p1.crosshairs.outer._visible", outer_vis)?;
                    self.last.crosshairs_outer_visible = Some(outer_vis);
                }
            }
        }
        if self.p1_keys.contains("character") {
            let char_vis = state.hud_booted && state.level >= HUD_ACTION_SKILL_UNLOCK_LEVEL;
            self.set_bool(player, "p1.character._visible", char_vis)?;
            self.last.character_visible = Some(char_vis);
        }
        if self.p1_keys.contains("shield") {
            let shield_vis = state.hud_booted
                && state.shield.is_some()
                && state
                    .max_shield
                    .is_some_and(|m| m.is_finite() && m > 0.0);
            self.set_bool(player, "p1.shield._visible", shield_vis)?;
            self.last.shield_visible = Some(shield_vis);
        }
        if self.p1_keys.contains("bullets") {
            let bullets_vis = state.hud_booted && state.weapon_out;
            self.set_bool(player, "p1.bullets._visible", bullets_vis)?;
            self.last.bullets_visible = Some(bullets_vis);
        }
        if self.p1_keys.contains("grenades") {
            let gr_vis = state.hud_booted && state.grenades_max > 0;
            self.set_bool(player, "p1.grenades._visible", gr_vis)?;
            self.last.grenades_visible = Some(gr_vis);
        }
        if self.p1_keys.contains("minimapEcho") {
            let echo_active = state.echo_caller.as_ref().is_some_and(|e| {
                e.active && !(self.use_screen_space_vog_overlay && is_vog_echo_caller(&e.caller_name))
            });
            let show_container = state.hud_booted && (state.show_minimap || echo_active);
            let show_inner = state.hud_booted && state.show_minimap;
            self.set_bool(player, "p1.minimapEcho._visible", show_container)?;
            self.set_bool(player, "p1.minimapEcho.minimap._visible", show_inner)?;
            self.last.show_minimap = Some(show_container);
            self.last.show_minimap_inner = Some(show_inner);
        }
        if self.p1_keys.contains("bearing") {
            self.set_bool(player, "p1.bearing.objective._visible", state.hud_booted)?;
        }
        Ok(())
    }

    fn sync_ground_loot_card_movie(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let desired = self.desired_ground_loot_card.clone();
        if self.applied_ground_loot_card.as_ref() == Some(&desired) {
            return Ok(());
        }
        let was_shown = self
            .applied_ground_loot_card
            .as_ref()
            .is_some_and(Option::is_some);

        if self.p1_keys.contains("outerequip") {
            match desired.as_ref() {
                Some(card) => {
                    self.set_bool(player, "p1.outerequip._visible", true)?;
                    self.set_bool(player, "p1.outerequip.equipcard._visible", true)?;
                    self.set_bool(player, "p1.outerequip.equipcard.bkgd._visible", true)?;
                    if !was_shown {
                        self.goto_and_play_label(player, Some(HUD_GROUND_LOOT_CARD_OUTER_CLIP), "in")?;
                    }

                    let maker = card.manufacturer_frame_label();
                    let rarity_hex = card.rarity_hex_u32();
                    self.invoke_raw(
                        player,
                        "p1.outerequip.equipcard.manufacturer.SetManufacturer",
                        &[
                            AsValue::String(maker.to_string()),
                            AsValue::Number(f64::from(rarity_hex)),
                        ],
                    )?;
                    self.set_bool(
                        player,
                        "p1.outerequip.equipcard.manufacturer._visible",
                        maker != "none",
                    )?;

                    for idx in 0..MAX_GROUND_LOOT_STAT_ROWS {
                        let stat_clip = format!("{HUD_GROUND_LOOT_CARD_CLIP}.stat{}", idx + 1);
                        if let Some(row) = card.stat_rows.get(idx) {
                            let label_html = escape_card_html(&row.label);
                            let main_html = format!(
                                "<font face=\"$WillowBody\" size=\"15\" color=\"#E6E6E6\"><b>{}</b></font>",
                                escape_card_html(&row.value)
                            );
                            let arrow_label = row.compare.frame_label();
                            let icon_label = row.resolved_icon_label();
                            self.invoke_raw(
                                player,
                                &format!("{stat_clip}.SetTopStat"),
                                &[
                                    AsValue::String(label_html),
                                    AsValue::String(main_html),
                                    AsValue::String(arrow_label.to_string()),
                                    AsValue::String(String::new()),
                                    AsValue::String(icon_label.to_string()),
                                ],
                            )?;
                            self.set_bool(player, &format!("{stat_clip}._visible"), true)?;
                            self.set_bool(
                                player,
                                &format!("{stat_clip}.arrow._visible"),
                                row.compare != HudLootCompareArrow::None,
                            )?;
                        } else {
                            self.invoke_raw(
                                player,
                                &format!("{stat_clip}.SetTopStat"),
                                &[
                                    AsValue::String(String::new()),
                                    AsValue::String(String::new()),
                                    AsValue::String("blank".to_string()),
                                    AsValue::String(String::new()),
                                    AsValue::String("none".to_string()),
                                ],
                            )?;
                            self.set_bool(player, &format!("{stat_clip}.arrow._visible"), false)?;
                            self.set_bool(player, &format!("{stat_clip}._visible"), false)?;
                        }
                    }
                }
                None => {
                    if was_shown {
                        self.goto_and_stop_label(player, Some(HUD_GROUND_LOOT_CARD_OUTER_CLIP), "off")?;
                        self.set_bool(player, "p1.outerequip.equipcard._visible", false)?;
                        self.set_bool(player, "p1.outerequip.equipcard.bkgd._visible", false)?;
                        self.set_bool(player, "p1.outerequip._visible", false)?;
                    }
                }
            }
        }

        self.applied_ground_loot_card = Some(desired);
        Ok(())
    }

    /// Synthesizes and diff-drives the BL2-styled in-world `Weapon_Card` ground loot inspection
    /// popup inside persistent `_root.__ow_weapon_card` (depth `19_100`; zero per-frame MovieClip
    /// allocations, cleanly hidden when `None`, diff-skipped when unchanged; Lane WD-1, **UNVERIFIED** live).
    fn sync_weapon_card_overlay(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_WEAPON_CARD_ROOT_CLIP;
        const CARD_X: f64 = 716.0;
        const CARD_Y: f64 = 200.0;
        const CARD_W: f64 = 344.0;
        const HEADER_H: f64 = 34.0;
        const STAT_TOP_Y: f64 = 62.0;
        const STAT_ROW_H: f64 = 22.0;
        const BAR_X: f64 = 14.0;
        const BAR_W: f64 = 316.0;
        const BAR_H: f64 = 7.0;

        let Some(card) = self.desired_weapon_card.clone().filter(|_| allow_visible) else {
            if self.last.weapon_card_visible == Some(true) && self.last.weapon_card_created {
                let _ = self.set_bool(player, &format!("{ROOT}._visible"), false);
            }
            self.last.weapon_card_visible = Some(false);
            return Ok(());
        };

        if self.last.weapon_card_failed {
            return Ok(());
        }

        let desired_body = AppliedWeaponCardBody::from_sanitized(&card);
        let hold_progress = card.sanitized_hold_progress();
        let desired_hold_permille = (f64::from(hold_progress) * 1000.0).round().clamp(0.0, 1000.0) as u16;
        let body_changed = self.last.weapon_card_body.as_ref() != Some(&desired_body);
        let hold_changed = self.last.weapon_card_hold_permille != Some(desired_hold_permille);
        let vis_changed = self.last.weapon_card_visible != Some(true);

        if !body_changed && !hold_changed && !vis_changed {
            return Ok(());
        }

        if !self.last.weapon_card_created {
            if self
                .invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String(ROOT.to_string()),
                        AsValue::Number(HUD_WEAPON_CARD_ROOT_DEPTH),
                    ],
                )
                .is_err()
                || !self
                    .get_string(player, &format!("{ROOT}._name"))
                    .ok()
                    .flatten()
                    .is_some_and(|n| !n.is_empty())
            {
                self.last.weapon_card_failed = true;
                return Ok(());
            }
            let _ = self.set_number(player, &format!("{ROOT}._x"), CARD_X);
            let _ = self.set_number(player, &format!("{ROOT}._y"), CARD_Y);

            for (child, depth) in [
                ("bg", 1.0),
                ("arrows", 2.0),
                ("hold_track", 3.0),
                ("hold_fill", 4.0),
            ] {
                if self
                    .invoke_raw(
                        player,
                        &format!("{ROOT}.createEmptyMovieClip"),
                        &[AsValue::String(child.to_string()), AsValue::Number(depth)],
                    )
                    .is_err()
                {
                    self.last.weapon_card_failed = true;
                    return Ok(());
                }
            }

            let fields: &[(&str, f64, f64, f64, f64, f64, bool)] = &[
                ("header_tf", 10.0, 12.0, 6.0, 256.0, 28.0, false),
                ("level_tf", 11.0, 268.0, 8.0, 64.0, 24.0, false),
                ("sub_tf", 12.0, 12.0, 38.0, 224.0, 20.0, false),
                ("value_tf", 13.0, 236.0, 38.0, 96.0, 20.0, false),
                ("elem_tf", 30.0, 14.0, 174.0, 316.0, 22.0, false),
                ("flavor_tf", 31.0, 14.0, 198.0, 316.0, 36.0, true),
                ("prompt_tf", 32.0, 14.0, 242.0, 316.0, 24.0, true),
            ];
            for &(name, depth, x, y, w, h, wrap) in fields {
                if self
                    .invoke_raw(
                        player,
                        &format!("{ROOT}.createTextField"),
                        &[
                            AsValue::String(name.to_string()),
                            AsValue::Number(depth),
                            AsValue::Number(x),
                            AsValue::Number(y),
                            AsValue::Number(w),
                            AsValue::Number(h),
                        ],
                    )
                    .is_err()
                {
                    self.last.weapon_card_failed = true;
                    return Ok(());
                }
                let tf = format!("{ROOT}.{name}");
                let _ = self.set_bool(player, &format!("{tf}.embedFonts"), true);
                let _ = self.set_bool(player, &format!("{tf}.html"), true);
                let _ = self.set_string(player, &format!("{tf}.antiAliasType"), "advanced");
                let _ = self.set_bool(player, &format!("{tf}.selectable"), false);
                let _ = self.set_bool(player, &format!("{tf}.multiline"), wrap);
                let _ = self.set_bool(player, &format!("{tf}.wordWrap"), wrap);
                let _ = self.set_bool(player, &format!("{tf}.border"), false);
                let _ = self.set_bool(player, &format!("{tf}.background"), false);
            }

            for i in 0..GROUND_LOOT_CARD_MAX_STAT_ROWS {
                let row_y = STAT_TOP_Y + (i as f64) * STAT_ROW_H;
                for (name, depth, x, w) in [
                    (format!("stat{i}_lbl"), 20.0 + (i as f64) * 2.0, 14.0, 180.0),
                    (format!("stat{i}_val"), 21.0 + (i as f64) * 2.0, 196.0, 110.0),
                ] {
                    if self
                        .invoke_raw(
                            player,
                            &format!("{ROOT}.createTextField"),
                            &[
                                AsValue::String(name.clone()),
                                AsValue::Number(depth),
                                AsValue::Number(x),
                                AsValue::Number(row_y),
                                AsValue::Number(w),
                                AsValue::Number(20.0),
                            ],
                        )
                        .is_err()
                    {
                        self.last.weapon_card_failed = true;
                        return Ok(());
                    }
                    let tf = format!("{ROOT}.{name}");
                    let _ = self.set_bool(player, &format!("{tf}.embedFonts"), true);
                    let _ = self.set_bool(player, &format!("{tf}.html"), true);
                    let _ = self.set_string(player, &format!("{tf}.antiAliasType"), "advanced");
                    let _ = self.set_bool(player, &format!("{tf}.selectable"), false);
                    let _ = self.set_bool(player, &format!("{tf}.multiline"), false);
                    let _ = self.set_bool(player, &format!("{tf}.wordWrap"), false);
                    let _ = self.set_bool(player, &format!("{tf}.border"), false);
                    let _ = self.set_bool(player, &format!("{tf}.background"), false);
                }
            }
            self.last.weapon_card_created = true;
        }

        let has_hold = desired_body.hold_prompt.is_some();

        if body_changed {
            let rarity = ground_loot_rarity_style(desired_body.rarity_tier);
            let stat_count = desired_body.stat_rows.len();
            let mut cur_y = STAT_TOP_Y + (stat_count as f64) * STAT_ROW_H + 4.0;
            let elem_y = if desired_body.element_label.is_some() {
                let y = cur_y;
                cur_y += 24.0;
                Some(y)
            } else {
                None
            };
            let flavor_y = if desired_body.red_flavor_text.is_some() {
                let y = cur_y;
                cur_y += 38.0;
                Some(y)
            } else {
                None
            };
            let divider_y = cur_y + 2.0;
            cur_y += 8.0;
            let prompt_y = cur_y;
            cur_y += 24.0;
            let hold_bar_y = if has_hold {
                let y = cur_y + 2.0;
                cur_y += 14.0;
                Some(y)
            } else {
                None
            };
            let card_h = cur_y + 10.0;

            // 1. Redraw chamfered BL2 card backing & rarity accents inside persistent `bg` clip.
            const CARD_BG_RGB: u32 = 0x0B1522;
            const CARD_BG_ALPHA: f64 = 92.0;
            const CARD_HDR_RGB: u32 = 0x101E2E;
            const CARD_HDR_ALPHA: f64 = 96.0;
            const CARD_GRID_RGB: u32 = 0x060D16;
            const CARD_GRID_ALPHA: f64 = 76.0;
            const CARD_FULL_ALPHA: f64 = 100.0;
            const ARROW_UP_RGB: u32 = 0x3CE854;
            const ARROW_DOWN_RGB: u32 = 0xFF4242;
            const ARROW_NEUTRAL_RGB: u32 = 0x8FA4B8;
            const ARROW_NEUTRAL_ALPHA: f64 = 85.0;
            const HOLD_FALLBACK_RGB: u32 = 0xFFD24C;
            const HOLD_TRACK_RGB: u32 = 0x16283B;
            const HOLD_TRACK_ALPHA: f64 = 92.0;
            const HOLD_FILL_ALPHA: f64 = 98.0;
            let origin = (0.0_f64, 0.0_f64);
            let rect_pts = |x0: f64, y0: f64, x1: f64, y1: f64| [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];

            let bg_clip = format!("{ROOT}.bg");
            self.invoke_raw(player, &format!("{bg_clip}.clear"), &[])?;
            let outer_pts = [
                origin,
                (CARD_W - 10.0, 0.0),
                (CARD_W, 10.0),
                (CARD_W, card_h),
                (10.0, card_h),
                (0.0, card_h - 10.0),
            ];
            self.draw_boss_card_polygon(
                player,
                &bg_clip,
                CARD_BG_RGB,
                CARD_BG_ALPHA,
                Some((1.5, rarity.rgb_u32, 95.0)),
                &outer_pts,
            )?;
            let hdr_pts = [
                (4.0_f64, 4.0_f64),
                (CARD_W - 10.0, 4.0),
                (CARD_W - 2.0, 12.0),
                (CARD_W - 2.0, HEADER_H),
                (4.0, HEADER_H),
            ];
            self.draw_boss_card_polygon(player, &bg_clip, CARD_HDR_RGB, CARD_HDR_ALPHA, None, &hdr_pts)?;
            // Top & left rarity accent bars.
            let top_bar = rect_pts(0.0, 0.0, CARD_W - 10.0, 4.0);
            self.draw_boss_card_polygon(player, &bg_clip, rarity.rgb_u32, CARD_FULL_ALPHA, None, &top_bar)?;
            let left_bar = rect_pts(0.0, 0.0, 4.0, card_h - 10.0);
            self.draw_boss_card_polygon(player, &bg_clip, rarity.rgb_u32, CARD_FULL_ALPHA, None, &left_bar)?;
            if stat_count > 0 {
                let grid_bottom = STAT_TOP_Y + (stat_count as f64) * STAT_ROW_H + 1.0;
                let grid_pts = rect_pts(8.0, STAT_TOP_Y - 2.0, CARD_W - 8.0, grid_bottom);
                self.draw_boss_card_polygon(
                    player,
                    &bg_clip,
                    CARD_GRID_RGB,
                    CARD_GRID_ALPHA,
                    None,
                    &grid_pts,
                )?;
            }
            // Header & prompt horizontal divider strokes.
            self.invoke_raw(
                player,
                &format!("{bg_clip}.lineStyle"),
                &[
                    AsValue::Number(1.0),
                    AsValue::Number(f64::from(rarity.rgb_u32)),
                    AsValue::Number(70.0),
                ],
            )?;
            self.invoke_raw(
                player,
                &format!("{bg_clip}.moveTo"),
                &[AsValue::Number(8.0), AsValue::Number(HEADER_H)],
            )?;
            self.invoke_raw(
                player,
                &format!("{bg_clip}.lineTo"),
                &[AsValue::Number(CARD_W - 8.0), AsValue::Number(HEADER_H)],
            )?;
            self.invoke_raw(
                player,
                &format!("{bg_clip}.lineStyle"),
                &[
                    AsValue::Number(1.0),
                    AsValue::Number(f64::from(0x3B5E7Eu32)),
                    AsValue::Number(65.0),
                ],
            )?;
            self.invoke_raw(
                player,
                &format!("{bg_clip}.moveTo"),
                &[AsValue::Number(10.0), AsValue::Number(divider_y)],
            )?;
            self.invoke_raw(
                player,
                &format!("{bg_clip}.lineTo"),
                &[AsValue::Number(CARD_W - 10.0), AsValue::Number(divider_y)],
            )?;

            // 2. Redraw vector comparison arrows (`+1` green up, `-1` red down, `0` neutral bar).
            let arr_clip = format!("{ROOT}.arrows");
            self.invoke_raw(player, &format!("{arr_clip}.clear"), &[])?;
            for (idx, row) in desired_body.stat_rows.iter().enumerate() {
                let ax = CARD_W - 22.0;
                let ay = STAT_TOP_Y + (idx as f64) * STAT_ROW_H + 10.0;
                if row.compare_delta > 0 {
                    let up_tri = [(ax, ay - 5.5), (ax + 5.5, ay + 4.5), (ax - 5.5, ay + 4.5)];
                    self.draw_boss_card_polygon(
                        player,
                        &arr_clip,
                        ARROW_UP_RGB,
                        CARD_FULL_ALPHA,
                        Some((1.0, 0x082A0E, 95.0)),
                        &up_tri,
                    )?;
                } else if row.compare_delta < 0 {
                    let down_tri = [(ax - 5.5, ay - 4.5), (ax + 5.5, ay - 4.5), (ax, ay + 5.5)];
                    self.draw_boss_card_polygon(
                        player,
                        &arr_clip,
                        ARROW_DOWN_RGB,
                        CARD_FULL_ALPHA,
                        Some((1.0, 0x360808, 95.0)),
                        &down_tri,
                    )?;
                } else {
                    let neutral = rect_pts(ax - 4.5, ay - 1.5, ax + 4.5, ay + 1.5);
                    self.draw_boss_card_polygon(
                        player,
                        &arr_clip,
                        ARROW_NEUTRAL_RGB,
                        ARROW_NEUTRAL_ALPHA,
                        None,
                        &neutral,
                    )?;
                }
            }

            // 3. Populate header, level, manufacturer/type, and cash value TextFields.
            let title_display = if desired_body.title.is_empty() {
                rarity.name
            } else {
                desired_body.title.as_str()
            };
            let header_html = format!(
                "<font face=\"$WillowCompact\" size=\"18\" color=\"{}\"><b>{}</b></font>",
                rarity.hex,
                escape_card_html(title_display)
            );
            self.set_string(player, &format!("{ROOT}.header_tf.htmlText"), &header_html)?;

            if desired_body.required_level > 0 {
                let lvl_html = format!(
                    "<p align=\"right\"><font face=\"$WillowCompact\" size=\"15\" color=\"#D4E6F6\"><b>LV {}</b></font></p>",
                    desired_body.required_level
                );
                self.set_string(player, &format!("{ROOT}.level_tf.htmlText"), &lvl_html)?;
                self.set_bool(player, &format!("{ROOT}.level_tf._visible"), true)?;
            } else {
                self.set_string(player, &format!("{ROOT}.level_tf.htmlText"), "")?;
                self.set_bool(player, &format!("{ROOT}.level_tf._visible"), false)?;
            }

            let sub_text = match (
                desired_body.manufacturer.is_empty(),
                desired_body.item_type.is_empty(),
            ) {
                (false, false) => format!(
                    "{}  |  {}",
                    desired_body.manufacturer.to_ascii_uppercase(),
                    desired_body.item_type.to_ascii_uppercase()
                ),
                (false, true) => desired_body.manufacturer.to_ascii_uppercase(),
                (true, false) => desired_body.item_type.to_ascii_uppercase(),
                (true, true) => rarity.name.to_ascii_uppercase(),
            };
            let sub_html = format!(
                "<font face=\"$WillowBody\" size=\"12\" color=\"#BFD4E8\"><b>{}</b></font>",
                escape_card_html(&sub_text)
            );
            self.set_string(player, &format!("{ROOT}.sub_tf.htmlText"), &sub_html)?;

            if desired_body.cash_value > 0 {
                let val_html = format!(
                    "<p align=\"right\"><font face=\"$WillowCompact\" size=\"13\" color=\"#FFD659\"><b>${}</b></font></p>",
                    desired_body.cash_value
                );
                self.set_string(player, &format!("{ROOT}.value_tf.htmlText"), &val_html)?;
                self.set_bool(player, &format!("{ROOT}.value_tf._visible"), true)?;
            } else {
                self.set_string(player, &format!("{ROOT}.value_tf.htmlText"), "")?;
                self.set_bool(player, &format!("{ROOT}.value_tf._visible"), false)?;
            }

            // 4. Populate up to 5 stat rows and hide unused rows.
            for idx in 0..GROUND_LOOT_CARD_MAX_STAT_ROWS {
                let lbl_tf = format!("{ROOT}.stat{idx}_lbl");
                let val_tf = format!("{ROOT}.stat{idx}_val");
                if let Some(row) = desired_body.stat_rows.get(idx) {
                    let lbl_html = format!(
                        "<font face=\"$WillowBody\" size=\"13\" color=\"#C6D8E8\">{}</font>",
                        escape_card_html(&row.label)
                    );
                    let val_color = if row.compare_delta > 0 {
                        "#68FF82"
                    } else if row.compare_delta < 0 {
                        "#FF6E6E"
                    } else {
                        "#FFFFFF"
                    };
                    let val_html = format!(
                        "<p align=\"right\"><font face=\"$WillowCompact\" size=\"14\" color=\"{val_color}\"><b>{}</b></font></p>",
                        escape_card_html(&row.value_text)
                    );
                    self.set_string(player, &format!("{lbl_tf}.htmlText"), &lbl_html)?;
                    self.set_string(player, &format!("{val_tf}.htmlText"), &val_html)?;
                    self.set_bool(player, &format!("{lbl_tf}._visible"), true)?;
                    self.set_bool(player, &format!("{val_tf}._visible"), true)?;
                } else {
                    self.set_string(player, &format!("{lbl_tf}.htmlText"), "")?;
                    self.set_string(player, &format!("{val_tf}.htmlText"), "")?;
                    self.set_bool(player, &format!("{lbl_tf}._visible"), false)?;
                    self.set_bool(player, &format!("{val_tf}._visible"), false)?;
                }
            }

            // 5. Optional elemental badge & crimson red flavor text.
            if let (Some(ey), Some(elem_lbl)) = (elem_y, desired_body.element_label.as_deref()) {
                let elem_rgb = desired_body.element_rgb.unwrap_or(0xD8E8F8) & 0x00FF_FFFF;
                let elem_html = format!(
                    "<font face=\"$WillowCompact\" size=\"14\" color=\"#{elem_rgb:06X}\"><b>{}</b></font>",
                    escape_card_html(&elem_lbl.to_ascii_uppercase())
                );
                self.set_number(player, &format!("{ROOT}.elem_tf._y"), ey)?;
                self.set_string(player, &format!("{ROOT}.elem_tf.htmlText"), &elem_html)?;
                self.set_bool(player, &format!("{ROOT}.elem_tf._visible"), true)?;
            } else {
                self.set_string(player, &format!("{ROOT}.elem_tf.htmlText"), "")?;
                self.set_bool(player, &format!("{ROOT}.elem_tf._visible"), false)?;
            }

            if let (Some(fy), Some(flavor)) = (flavor_y, desired_body.red_flavor_text.as_deref()) {
                let flavor_html = format!(
                    "<font face=\"$WillowBody\" size=\"13\" color=\"#FF3B3B\"><b>{}</b></font>",
                    escape_card_html(flavor)
                );
                self.set_number(player, &format!("{ROOT}.flavor_tf._y"), fy)?;
                self.set_string(player, &format!("{ROOT}.flavor_tf.htmlText"), &flavor_html)?;
                self.set_bool(player, &format!("{ROOT}.flavor_tf._visible"), true)?;
            } else {
                self.set_string(player, &format!("{ROOT}.flavor_tf.htmlText"), "")?;
                self.set_bool(player, &format!("{ROOT}.flavor_tf._visible"), false)?;
            }

            // 6. Primary + optional Hold-to-Equip prompts & hold bar geometry.
            let mut prompt_html = String::new();
            if !desired_body.primary_prompt.is_empty() {
                let _ = write!(
                    prompt_html,
                    "<font face=\"$WillowCompact\" size=\"14\" color=\"#FFFFFF\"><b>{}</b></font>",
                    escape_card_html(&desired_body.primary_prompt)
                );
            }
            if let Some(ref hp) = desired_body.hold_prompt {
                if !prompt_html.is_empty() {
                    prompt_html.push_str(
                        "<font face=\"$WillowCompact\" size=\"14\" color=\"#6E8AA4\">   |   </font>",
                    );
                }
                let _ = write!(
                    prompt_html,
                    "<font face=\"$WillowCompact\" size=\"14\" color=\"#FFD24C\"><b>{}</b></font>",
                    escape_card_html(hp)
                );
            }
            self.set_number(player, &format!("{ROOT}.prompt_tf._y"), prompt_y)?;
            self.set_string(player, &format!("{ROOT}.prompt_tf.htmlText"), &prompt_html)?;
            self.set_bool(player, &format!("{ROOT}.prompt_tf._visible"), !prompt_html.is_empty())?;

            let track_clip = format!("{ROOT}.hold_track");
            let fill_clip = format!("{ROOT}.hold_fill");
            if let Some(by) = hold_bar_y {
                let fill_rgb = if rarity.tier == 0 {
                    HOLD_FALLBACK_RGB
                } else {
                    rarity.rgb_u32
                };
                let bar_pts = rect_pts(0.0, 0.0, BAR_W, BAR_H);
                self.set_number(player, &format!("{track_clip}._x"), BAR_X)?;
                self.set_number(player, &format!("{track_clip}._y"), by)?;
                self.invoke_raw(player, &format!("{track_clip}.clear"), &[])?;
                self.draw_boss_card_polygon(
                    player,
                    &track_clip,
                    HOLD_TRACK_RGB,
                    HOLD_TRACK_ALPHA,
                    Some((1.0, 0x5A7C9C, 80.0)),
                    &bar_pts,
                )?;
                self.set_bool(player, &format!("{track_clip}._visible"), true)?;

                self.set_number(player, &format!("{fill_clip}._x"), BAR_X)?;
                self.set_number(player, &format!("{fill_clip}._y"), by)?;
                self.invoke_raw(player, &format!("{fill_clip}.clear"), &[])?;
                self.draw_boss_card_polygon(
                    player,
                    &fill_clip,
                    fill_rgb,
                    HOLD_FILL_ALPHA,
                    None,
                    &bar_pts,
                )?;
            } else {
                self.set_bool(player, &format!("{track_clip}._visible"), false)?;
                self.set_bool(player, &format!("{fill_clip}._visible"), false)?;
            }

            // Expose lightweight inspectable metadata on `__ow_weapon_card`.
            self.set_number(player, &format!("{ROOT}.rarityTier"), f64::from(rarity.tier))?;
            self.set_string(player, &format!("{ROOT}.rarityHex"), rarity.hex)?;
            self.set_number(player, &format!("{ROOT}.statCount"), stat_count as f64)?;

            self.last.weapon_card_body = Some(desired_body);
        }

        if body_changed || hold_changed {
            let fill_clip = format!("{ROOT}.hold_fill");
            let fill_visible = has_hold && desired_hold_permille > 0;
            let fill_xscale = f64::from(desired_hold_permille) * 0.1;
            self.set_bool(player, &format!("{fill_clip}._visible"), fill_visible)?;
            self.set_number(player, &format!("{fill_clip}._xscale"), fill_xscale)?;
            self.set_number(
                player,
                &format!("{ROOT}.holdProgress"),
                f64::from(desired_hold_permille) * 0.001,
            )?;
            self.last.weapon_card_hold_permille = Some(desired_hold_permille);
        }

        if vis_changed {
            self.set_bool(player, &format!("{ROOT}._visible"), true)?;
            self.last.weapon_card_visible = Some(true);
        }

        Ok(())
    }

    fn sync_training_text(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        if !self.p1_keys.contains("training") {
            if let Some(tr) = self.active_training.as_mut() {
                tr.opened = true;
                tr.text_pushed = true;
            }
            self.training_closing = false;
            return Ok(());
        }
        if self.training_closing {
            self.goto_and_play_label(player, Some("p1.training"), "out")?;
            self.training_closing = false;
        }
        let Some((title, body, opened, text_pushed)) = self
            .active_training
            .as_ref()
            .map(|t| (t.title.clone(), t.body.clone(), t.opened, t.text_pushed))
        else {
            return Ok(());
        };
        if !opened {
            self.set_bool(player, "p1.training._visible", true)?;
            self.goto_and_play_label(player, Some("p1.training"), "in")?;
            if let Some(tr) = self.active_training.as_mut() {
                tr.opened = true;
            }
        }
        if !text_pushed {
            // Real BL2 `p1.training` is a 17-frame clip whose `title` and `message` EditTexts are
            // placed at frame 11 (after the `"in"` open tween); synthetic 1-frame mock SWFs place
            // them immediately. Wait for frame 11 on multi-frame clips so text writes land cleanly.
            let total_frames = self.get_number(player, "p1.training._totalframes")?;
            let ready_for_text = if total_frames.is_finite() && total_frames >= 11.0 {
                let cur = self.get_number(player, "p1.training._currentframe")?;
                cur.is_finite() && cur >= 11.0
            } else {
                true
            };
            if ready_for_text {
                self.set_text_field(player, "p1.training.title", &title)?;
                self.set_text_field(player, "p1.training.message", &body)?;
                let msg_h = self.get_number(player, "p1.training.message.textHeight")?;
                if msg_h.is_finite() && msg_h > 0.0 {
                    let bg_h = (msg_h + 72.0).max(110.0);
                    self.set_number(player, "p1.training.TrainingBkgd.inner._height", bg_h)?;
                }
                if let Some(tr) = self.active_training.as_mut() {
                    tr.text_pushed = true;
                }
            }
        }
        Ok(())
    }

    fn sync_cash_delta(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        if self.cash_closing {
            if self.p1_keys.contains("slotmachine") {
                self.goto_and_play_label(player, Some("p1.slotmachine"), "out")?;
            }
            self.cash_closing = false;
        }
        let Some((new_balance, delta, pushed)) = self
            .active_cash_delta
            .as_ref()
            .map(|c| (c.new_balance, c.delta, c.pushed))
        else {
            return Ok(());
        };
        if pushed {
            return Ok(());
        }
        if self.p1_keys.contains("slotmachine") {
            self.set_bool(player, "p1.slotmachine._visible", true)?;
            self.goto_and_play_label(player, Some("p1.slotmachine"), "on")?;
            self.invoke_raw(
                player,
                "p1.slotmachine.credits.SetLanguageExt",
                &[AsValue::String("INT".to_string())],
            )?;
            self.invoke_raw(
                player,
                "p1.slotmachine.credits.SetValue",
                &[AsValue::Number(f64::from(new_balance))],
            )?;
        }
        if delta < 0 && self.p1_keys.contains("moneyRemoval") {
            let fee = delta.unsigned_abs();
            let fee_text = format!("-${fee}");
            self.set_bool(player, "p1.moneyRemoval._visible", true)?;
            self.goto_and_play_label(player, Some("p1.moneyRemoval"), "ganked")?;
            self.set_text_field(player, "p1.moneyRemoval.inner.moneyText", &fee_text)?;
        }
        if let Some(cd) = self.active_cash_delta.as_mut() {
            cd.pushed = true;
        }
        Ok(())
    }

    /// Applies the Scaleform 3D cluster-turn layout once after `p1` and `p1.character` have settled
    /// (**UNVERIFIED** `HUD_3D_SCALE = 1.095` stand-in):
    /// - When [`Self::gpu_hud_warp`] is `false` (default): applies `tools/hud_overlay/hud3d.js`'s
    ///   2D affine stand-in to turned child clips (`_yrotation != 0`) and scales `p1` by
    ///   [`HUD_3D_SCALE`] about `(HUD_STAGE_CX, HUD_STAGE_CY)`.
    /// - When [`Self::gpu_hud_warp`] is `true`: follows `tools/hud_overlay/hud_warp.js`'s exact
    ///   flat-canvas contract — scales ONLY `p1` by [`HUD_3D_SCALE`] about `(HUD_STAGE_CX, HUD_STAGE_CY)`
    ///   and leaves turned child clips flat so `UiCompositor`'s GPU 3x3 homography shader performs
    ///   the true 3D perspective warp without double-transforming the HUD.
    pub fn apply_hud_3d_turn(&mut self, player: &mut RuffleMoviePlayer) -> Result<Vec<String>, MovieError> {
        if !self.booted || self.layout_3d_applied {
            return Ok(Vec::new());
        }
        let px = self.get_number(player, "p1._x")?;
        let py = self.get_number(player, "p1._y")?;
        if !px.is_finite() || !py.is_finite() {
            return Ok(Vec::new());
        }
        let p1x = HUD_STAGE_CX + (px - HUD_STAGE_CX) * HUD_3D_SCALE;
        let p1y = HUD_STAGE_CY + (py - HUD_STAGE_CY) * HUD_3D_SCALE;

        let mut turned = Vec::new();
        let was_echo_shifted = self.echo_active;
        if !self.use_gpu_hud_warp {
            // Temporarily restore unshifted baseline `p1.MissionNotifications._y` before projecting
            // turned clips so 3D projection never bakes an active ECHO offset into the baseline.
            if was_echo_shifted
                && self.p1_keys.contains("MissionNotifications")
                && let Some(base_y) = self.mission_notifications_base_y
            {
                self.set_number(player, "p1.MissionNotifications._y", base_y)?;
            }
            let keys: Vec<String> = self.p1_keys.iter().cloned().collect();
            for name in keys {
                // Skip `minimapEcho` because its getBounds includes parked library template icons far to
                // the right (`tools/hud_overlay/minimap.js:184`).
                if name == "minimapEcho" {
                    continue;
                }
                let clip = format!("p1.{name}");
                let angle = self.get_number(player, &format!("{clip}._yrotation"))?;
                if !angle.is_finite() || angle == 0.0 {
                    continue;
                }
                let rot = self.get_number(player, &format!("{clip}._rotation"))?;
                if rot.is_finite() && rot != 0.0 {
                    continue;
                }
                let Some(bounds) = player.get_bounds(self.movie, &clip)? else {
                    continue;
                };
                self.avm_calls_total += 1;
                let x = self.get_number(player, &format!("{clip}._x"))?;
                let y = self.get_number(player, &format!("{clip}._y"))?;
                let xs = self.get_number(player, &format!("{clip}._xscale"))? / 100.0;
                let ys = self.get_number(player, &format!("{clip}._yscale"))? / 100.0;
                if ![x, y, xs, ys].into_iter().all(f64::is_finite) {
                    continue;
                }

                let proj = project_turned_clip(
                    angle,
                    px + x,
                    py + y,
                    xs * bounds.x_min,
                    xs * bounds.x_max,
                );
                if ![proj.x0, proj.y0, proj.sx, proj.sy].into_iter().all(f64::is_finite)
                    || proj.sx <= 0.0
                    || proj.sy <= 0.0
                {
                    continue;
                }
                let next_y = (proj.y0 - p1y) / HUD_3D_SCALE;
                self.set_number(player, &format!("{clip}._x"), (proj.x0 - p1x) / HUD_3D_SCALE)?;
                self.set_number(player, &format!("{clip}._y"), next_y)?;
                self.set_number(
                    player,
                    &format!("{clip}._xscale"),
                    100.0 * xs * proj.sx / HUD_3D_SCALE,
                )?;
                self.set_number(
                    player,
                    &format!("{clip}._yscale"),
                    100.0 * ys * proj.sy / HUD_3D_SCALE,
                )?;
                if name == "MissionNotifications" && next_y.is_finite() {
                    self.mission_notifications_base_y = Some(next_y);
                }
                turned.push(name);
            }
            if was_echo_shifted && self.p1_keys.contains("MissionNotifications") {
                self.echo_active = false;
                self.sync_mission_notifications_echo_offset(player, true)?;
            }
        }

        self.set_number(player, "p1._x", p1x)?;
        self.set_number(player, "p1._y", p1y)?;
        self.set_number(player, "p1._xscale", 100.0 * HUD_3D_SCALE)?;
        self.set_number(player, "p1._yscale", 100.0 * HUD_3D_SCALE)?;
        self.layout_3d_applied = true;
        Ok(turned)
    }

    // -------------------------------------------------------------------------------------------- internal AVM1 helpers

    fn apply_mission_tracker(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tracker: Option<&MissionTrackerState>,
    ) -> Result<(), MovieError> {
        self.pending_mission_bkgd_widths.clear();
        self.mission_notifications_touched = true;
        let mut rows: Vec<(&'static str, Option<&str>)> = Vec::new();
        if let Some(t) = tracker
            && !t.mission.is_empty()
        {
            rows.push(("MissionName", Some(t.mission.as_str())));
            if t.turn_in {
                rows.push(("TurnIn", t.turn_in_label.as_deref()));
            } else {
                for line in &t.lines {
                    let frame = if line.complete {
                        "Complete"
                    } else if line.optional {
                        "Optional"
                    } else {
                        "NotComplete"
                    };
                    rows.push((frame, Some(line.text.as_str())));
                }
            }
        }
        for k in 1..=TRACKER_MODULE_COUNT {
            let module = format!("p1.MissionNotifications.Module{k}");
            match rows.get(k - 1) {
                None => {
                    self.goto_and_stop_label(player, Some(&module), "Off")?;
                }
                Some(&(inner_label, text)) => {
                    let inner = format!("{module}.inner");
                    self.goto_and_stop_label(player, Some(&module), "NoMovement")?;
                    // Flip `inner._visible = true` synchronously (matching `sync_mission_fanfare`)
                    // so `"Off"` -> `"NoMovement"` never hides/flickers for 1 frame waiting for
                    // `Sprite 159`'s queued frame `DoAction`.
                    self.set_bool(player, &format!("{inner}._visible"), true)?;
                    self.goto_and_stop_label(player, Some(&inner), inner_label)?;
                    if let Some(txt) = text {
                        self.apply_mission_module_text(player, &inner, inner_label, txt)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// Configures a right-aligned `p1.MissionNotifications.Module{k}.inner.text` field with
    /// explicit `Sprite 158` HTML styling per `inner_label`, single-line right-anchored sizing
    /// (`autoSize = "right"`, `_xscale`-aware width guard for `TurnIn` at `140%`), and a
    /// scaled `textbkgd._width` floor (lane W5-3; AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** live).
    fn apply_mission_module_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        inner: &str,
        inner_label: &str,
        txt: &str,
    ) -> Result<(), MovieError> {
        let text_field = format!("{inner}.text");
        let html_text = format_mission_module_html(inner_label, txt);
        self.set_bool(player, &format!("{text_field}.multiline"), false)?;
        self.set_bool(player, &format!("{text_field}.wordWrap"), false)?;
        self.set_string(player, &format!("{text_field}.autoSize"), "right")?;
        self.set_bool(player, &format!("{text_field}.html"), true)?;
        self.set_string(player, &format!("{text_field}.htmlText"), &html_text)?;

        let text_w = self.get_number(player, &format!("{text_field}.textWidth"))?;
        if text_w.is_finite() && text_w > 0.0 {
            // `textWidth` is measured in unscaled local TextField pixels, while `_width` and `_x`
            // are in parent (`inner`) coordinates. Accounting for `_xscale` (notably `TurnIn`
            // `EditText 148` at `140%`) avoids falsely triggering manual `_x`/`_width` shifts when
            // `autoSize = "right"` already preserved the right edge at `(textWidth + 4) * sx`.
            let xscale_raw = self.get_number(player, &format!("{text_field}._xscale"))?;
            let sx = if xscale_raw.is_finite() && xscale_raw.abs() > 1.0 {
                xscale_raw.abs() / 100.0
            } else {
                1.0
            };
            let cur_w = self.get_number(player, &format!("{text_field}._width"))?;
            let min_parent_w = (text_w + 2.0) * sx;
            if cur_w.is_finite() && cur_w > 0.0 && cur_w < min_parent_w {
                let target_local_w = text_w + 8.0;
                let target_parent_w = target_local_w * sx;
                let cur_x = self.get_number(player, &format!("{text_field}._x"))?;
                if cur_x.is_finite() {
                    self.set_number(
                        player,
                        &format!("{text_field}._x"),
                        cur_x - (target_parent_w - cur_w),
                    )?;
                }
                self.set_number(player, &format!("{text_field}._width"), target_local_w)?;
            }
            let bkgd_w = text_w * sx + 75.0;
            self.set_number(player, &format!("{inner}.textbkgd._width"), bkgd_w)?;
            self.pending_mission_bkgd_widths
                .push((inner.to_string(), bkgd_w));
        }
        Ok(())
    }

    /// Re-verifies `textbkgd._width` once after `player.advance()` flushes `Sprite 158`'s queued
    /// frame `DoAction` (`textbkgd._width = text.textWidth + 75`) so scaled `TurnIn` (`140%`) or
    /// late-settled text layouts never collapse the background behind the text (**UNVERIFIED** live).
    fn reconcile_mission_bkgd_widths_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        pending: &[(String, f64)],
    ) -> Result<(), MovieError> {
        for (inner, min_bkgd_w) in pending {
            let text_w = self.get_number(player, &format!("{inner}.text.textWidth"))?;
            let xscale_raw = self.get_number(player, &format!("{inner}.text._xscale"))?;
            let sx = if xscale_raw.is_finite() && xscale_raw.abs() > 1.0 {
                xscale_raw.abs() / 100.0
            } else {
                1.0
            };
            let target_w = if text_w.is_finite() && text_w > 0.0 {
                (text_w * sx + 75.0).max(*min_bkgd_w)
            } else {
                *min_bkgd_w
            };
            let cur_bkgd_w = self.get_number(player, &format!("{inner}.textbkgd._width"))?;
            if !cur_bkgd_w.is_finite() || cur_bkgd_w < target_w - 0.5 {
                self.set_number(player, &format!("{inner}.textbkgd._width"), target_w)?;
            }
        }
        Ok(())
    }

    fn apply_bar_target(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: &str,
        target: &BarTarget,
    ) -> Result<(), MovieError> {
        match target {
            BarTarget::Frame(f) => self.goto_and_stop_frame(player, Some(clip), *f),
            BarTarget::Label(label) => self.goto_and_stop_label(player, Some(clip), label),
        }
    }

    fn set_text_field(
        &mut self,
        player: &mut RuffleMoviePlayer,
        field_path: &str,
        text: &str,
    ) -> Result<(), MovieError> {
        if needs_html_text(text) {
            let encoded = encode_html_text(text);
            self.set_string(player, &format!("{field_path}.htmlText"), &encoded)
        } else {
            self.set_string(player, &format!("{field_path}.text"), text)
        }
    }

    fn goto_and_stop_frame(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        frame: u32,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndStop"),
            None => "gotoAndStop".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::Number(f64::from(frame))])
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

    fn goto_and_play_frame(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        frame: u32,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndPlay"),
            None => "gotoAndPlay".to_string(),
        };
        self.invoke_raw(player, &method, &[AsValue::Number(f64::from(frame))])
    }

    fn goto_and_play_label(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip: Option<&str>,
        label: &str,
    ) -> Result<(), MovieError> {
        let method = match clip {
            Some(c) => format!("{c}.gotoAndPlay"),
            None => "gotoAndPlay".to_string(),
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

    fn delete_var(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        let deleted = player.delete_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(deleted)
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

    fn get_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<Option<String>, MovieError> {
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::String(s) => Some(s),
            _ => None,
        })
    }
}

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
    AreaDiscovery,
    ChallengeCompleted,
    EridiumPickup,
}

impl HudToastKind {
    /// Deterministic display priority (`0` = highest: `LevelUp` > `AreaDiscovery` > `ChallengeCompleted` >
    /// `EridiumPickup`; **UNVERIFIED**).
    pub const fn priority_rank(self) -> u8 {
        match self {
            Self::LevelUp => 0,
            Self::AreaDiscovery => 1,
            Self::ChallengeCompleted => 2,
            Self::EridiumPickup => 3,
        }
    }

    /// Own-words default toast header (**UNVERIFIED**).
    pub const fn default_header(self) -> &'static str {
        match self {
            Self::LevelUp => "LEVEL UP!",
            Self::AreaDiscovery => "AREA DISCOVERED",
            Self::ChallengeCompleted => "CHALLENGE COMPLETED",
            Self::EridiumPickup => "ERIDIUM",
        }
    }

    /// Default display duration in seconds (**UNVERIFIED**).
    pub const fn default_duration_sec(self) -> f32 {
        match self {
            Self::LevelUp => 4.0,
            Self::AreaDiscovery => 3.5,
            Self::ChallengeCompleted => 3.5,
            Self::EridiumPickup => 2.2,
        }
    }

    /// Default trailing fade-out window in seconds (**UNVERIFIED**).
    pub const fn default_fade_out_sec(self) -> f32 {
        match self {
            Self::LevelUp | Self::AreaDiscovery | Self::ChallengeCompleted => 0.45,
            Self::EridiumPickup => 0.35,
        }
    }

    /// Accent color hex for toast header styling (**UNVERIFIED**).
    pub const fn accent_color_hex(self) -> &'static str {
        match self {
            Self::LevelUp => "#FFD84D",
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

#[cfg(test)]
mod sl2_down_hud_tests {
    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Builds a minimal synthetic 1-frame SWF with `p1` present and optional `dying1` / `secondwind`
    /// children, so missing-clip safety and FFYL / Second Wind syncing can be verified without game bytes.
    fn build_minimal_p1_swf(include_down_clips: bool) -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        if include_down_clips {
            for clip in ["dying1", "secondwind"] {
                a.init_child_obj(&["p1"], clip);
                a.attach_recorder(&["p1", clip], "gotoAndStop", "frame");
                a.attach_recorder(&["p1", clip], "gotoAndPlay", "playFrame");
            }
            a.init_child_obj(&["p1", "dying1"], "bleedout");
            a.attach_recorder(&["p1", "dying1", "bleedout"], "gotoAndStop", "frame");
            a.init_child_obj(&["p1", "secondwind"], "inner");
            a.init_child_obj(&["p1", "secondwind", "inner"], "text1");
            a.init_child_obj(&["p1", "secondwind", "inner"], "text2");
        }
        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("minimal synthetic SWF must serialize");
        out
    }

    #[test]
    fn bl2_hud_state_defaults_and_ffyl_second_wind_sync_handle_present_and_missing_clips() {
        let def = Bl2HudState::default();
        assert_eq!(def.down_phase, DownPhase::Alive);
        assert_eq!(def.ffyl_remaining_ratio, None);
        assert!(!def.second_wind_active);
        assert_eq!(def.status_toast, None);

        // 1. Movie with `dying1` and `secondwind`: `ffyl_remaining_ratio` overrides `bleedout_remaining`,
        //    and `second_wind_active` rising edge triggers `"go"` once then diff-skips.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.DownClipsPresent",
                build_minimal_p1_swf(true),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut st = Bl2HudState::default();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());

        st.down_phase = DownPhase::Downed;
        st.bleedout_remaining = 1.0;
        st.ffyl_remaining_ratio = Some(0.5);
        st.status_toast = Some("SYNTH MISSION ACCEPTED".to_string());
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.frame").unwrap(),
            AsValue::String("fight".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.dying1.bleedout.frame").unwrap(),
            AsValue::Number(f64::from(bar_frame_down(0.5)))
        );

        // NaN ffyl_remaining_ratio clamps cleanly without panicking.
        st.ffyl_remaining_ratio = Some(f32::NAN);
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.bleedout.frame").unwrap(),
            AsValue::Number(100.0)
        );

        // Second Wind rising edge fires once and diff-skips when held true.
        st.down_phase = DownPhase::Alive;
        st.ffyl_remaining_ratio = None;
        st.second_wind_active = true;
        st.second_wind_text = Some("SECOND WIND!".to_string());
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.dying1.frame").unwrap(),
            AsValue::String("off".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.secondwind.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        let calls_after_sw = driver.avm_calls_total();
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_sw);

        // 2. Movie missing `dying1` and `secondwind` syncs cleanly without error or crash.
        let missing_handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.DownClipsMissing",
                build_minimal_p1_swf(false),
            ))
            .unwrap();
        let mut missing_driver = Bl2HudDriver::new(missing_handle);
        missing_driver.set_apply_3d_turn(false);
        let mut s2 = Bl2HudState::default();
        s2.down_phase = DownPhase::Downed;
        s2.ffyl_remaining_ratio = Some(0.4);
        s2.second_wind_active = true;
        s2.status_toast = Some("MISSION COMPLETE".to_string());
        assert!(missing_driver.tick(&mut player, &s2, 1.0 / 30.0).unwrap());
    }

    /// Builds a minimal synthetic 1-frame SWF with `p1.training`, `p1.slotmachine.credits`, and
    /// `p1.moneyRemoval.inner.moneyText` for deterministic training-text and cash-delta unit tests
    /// (AGENTS.md rule 9; zero game bytes; AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_respawn_notice_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        for clip in ["training", "slotmachine", "moneyRemoval"] {
            a.init_child_obj(&["p1"], clip);
            a.attach_recorder(&["p1", clip], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", clip], "gotoAndStop", "frame");
        }
        a.init_child_obj(&["p1", "training"], "title");
        a.init_child_obj(&["p1", "training"], "message");
        a.init_child_obj(&["p1", "training"], "TrainingBkgd");
        a.init_child_obj(&["p1", "training", "TrainingBkgd"], "inner");

        a.init_child_obj(&["p1", "slotmachine"], "credits");
        a.attach_recorder(&["p1", "slotmachine", "credits"], "SetLanguageExt", "lang");
        a.attach_recorder(&["p1", "slotmachine", "credits"], "SetValue", "val");

        a.init_child_obj(&["p1", "moneyRemoval"], "inner");
        a.init_child_obj(&["p1", "moneyRemoval", "inner"], "moneyText");
        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("respawn notice mock SWF must serialize");
        out
    }

    #[test]
    fn show_training_text_and_cash_delta_drive_native_clips_and_expire_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.RespawnHudClips",
                build_respawn_notice_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());

        // Trigger native Reconstruction training text box (7.0 s) and -$70 cash debit ($1000 -> $930).
        driver.show_training_text("Reconstruction", "Synth station fee $70 charged.", 7.0);
        driver.show_cash_delta(930, -70);
        assert!(driver.active_training_text().is_some());
        assert!(driver.active_cash_delta().is_some());

        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.training.playFrame").unwrap(),
            AsValue::String("in".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.title.text").unwrap(),
            AsValue::String("Reconstruction".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.message.text").unwrap(),
            AsValue::String("Synth station fee $70 charged.".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.playFrame").unwrap(),
            AsValue::String("on".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.lang").unwrap(),
            AsValue::String("INT".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.val").unwrap(),
            AsValue::Number(930.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.playFrame").unwrap(),
            AsValue::String("ganked".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.inner.moneyText.text").unwrap(),
            AsValue::String("-$70".to_string())
        );

        // Steady ticks while active issue ZERO extra AVM1 bridge calls!
        let calls_after_push = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &st, 1.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_push);

        // Advance past cash counter timeout (3.5 s total): slotmachine plays "out", training still active.
        assert!(driver.tick(&mut player, &st, 3.0).unwrap());
        assert_eq!(driver.active_cash_delta(), None);
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.playFrame").unwrap(),
            AsValue::String("out".to_string())
        );
        assert!(driver.active_training_text().is_some());

        // Advance past remaining training duration (7.0 s total): training plays "out" and clears.
        assert!(driver.tick(&mut player, &st, 3.5).unwrap());
        assert_eq!(driver.active_training_text(), None);
        assert_eq!(
            player.get_variable(handle, "p1.training.playFrame").unwrap(),
            AsValue::String("out".to_string())
        );

        // Positive cash delta updates rolling counter without re-triggering red moneyRemoval.
        player
            .set_variable(handle, "p1.moneyRemoval.playFrame", AsValue::String("cleared".to_string()))
            .unwrap();
        driver.show_cash_delta(1200, 270);
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.slotmachine.credits.val").unwrap(),
            AsValue::Number(1200.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.playFrame").unwrap(),
            AsValue::String("cleared".to_string())
        );

        // Invalid / zero duration clears cleanly and missing clips stay crash-free.
        driver.show_training_text("Reconstruction", "Short", 0.0);
        assert_eq!(driver.active_training_text(), None);

        let bare_handle = player
            .load(&MovieDescriptor::new("SynthPkg.BareP1", build_minimal_p1_swf(false)))
            .unwrap();
        let mut bare_driver = Bl2HudDriver::new(bare_handle);
        bare_driver.set_apply_3d_turn(false);
        bare_driver.show_training_text("Reconstruction", "Synth body", 5.0);
        bare_driver.show_cash_delta(500, -35);
        assert!(bare_driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert!(bare_driver.tick(&mut player, &st, 6.0).unwrap());
        assert_eq!(bare_driver.active_training_text(), None);
        assert_eq!(bare_driver.active_cash_delta(), None);
    }

    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_drives_training_text_and_respawn_cash_delta_without_errors() {
        let manifest_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let run_dir = manifest_dir
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .join("local")
            .join("ui")
            .join("run");
        let hud_path = run_dir.join("UI_HUD").join("HUD.swf");
        assert!(hud_path.is_file(), "expected local HUD.swf at {}", hud_path.display());

        let mut player = RuffleMoviePlayer::new_headless();
        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }
        player.register_virtual_assets(virtual_assets).unwrap();
        let bytes = std::fs::read(&hud_path).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();

        for _ in 0..10 {
            if driver.tick(&mut player, &st, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted(), "real HUD.swf must boot cleanly");

        driver.show_training_text("Reconstruction", "Synthetic verification body ($70).", 7.0);
        driver.show_cash_delta(930, -70);
        for _ in 0..15 {
            assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            player.get_variable(handle, "p1.training.title.text").unwrap(),
            AsValue::String("Reconstruction".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.training.message.text").unwrap(),
            AsValue::String("Synthetic verification body ($70).".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.moneyRemoval.inner.moneyText.text").unwrap(),
            AsValue::String("-$70".to_string())
        );

        // Expire both timers cleanly.
        assert!(driver.tick(&mut player, &st, 8.0).unwrap());
        assert_eq!(driver.active_training_text(), None);
        assert_eq!(driver.active_cash_delta(), None);
    }
}

#[cfg(test)]
mod wf5_ground_loot_card_tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Builds a minimal synthetic 1-frame SWF exposing `p1.outerequip`, `p1.outerequip.equipcard`
    /// (`bkgd`, `manufacturer.SetManufacturer`, `stat1..=stat7.SetTopStat` + `.arrow`), and `p1.tools`
    /// so ground-loot card show/hide/diff-skip/sanitization can be verified without game bytes (AGENTS.md rule 9).
    fn build_ground_loot_card_mock_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder_n(&mut self, path: &[&str], method_name: &str, bindings: &[(&str, &str)]) {
                let mut body = MiniAsm::new();
                for &(param, field) in bindings {
                    body.push_str("this");
                    body.op(OP_GET_VAR);
                    body.push_str(field);
                    body.push_str(param);
                    body.op(OP_GET_VAR);
                    body.op(OP_SET_MEMBER);
                }
                body.op(OP_RETURN);

                let params: Vec<&str> = bindings.iter().map(|&(p, _)| p).collect();
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&params, &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        a.init_child_obj(&["p1"], "outerequip");
        a.attach_recorder_n(&["p1", "outerequip"], "gotoAndPlay", &[("f", "playFrame")]);
        a.attach_recorder_n(&["p1", "outerequip"], "gotoAndStop", &[("f", "stopFrame")]);
        a.init_child_obj(&["p1", "outerequip"], "equipcard");
        a.init_child_obj(&["p1", "outerequip", "equipcard"], "bkgd");
        a.init_child_obj(&["p1", "outerequip", "equipcard"], "manufacturer");
        a.attach_recorder_n(
            &["p1", "outerequip", "equipcard", "manufacturer"],
            "SetManufacturer",
            &[("m", "maker"), ("t", "tint")],
        );

        let stat_names = ["stat1", "stat2", "stat3", "stat4", "stat5", "stat6", "stat7"];
        for s in stat_names {
            a.init_child_obj(&["p1", "outerequip", "equipcard"], s);
            a.init_child_obj(&["p1", "outerequip", "equipcard", s], "arrow");
            a.attach_recorder_n(
                &["p1", "outerequip", "equipcard", s],
                "SetTopStat",
                &[
                    ("lbl", "recLabel"),
                    ("val", "recMain"),
                    ("arr", "recArrow"),
                    ("aux", "recAux"),
                    ("ico", "recIcon"),
                ],
            );
        }

        a.init_child_obj(&["p1"], "tools");
        a.init_child_obj(&["p1", "tools"], "use");
        a.attach_recorder_n(&["p1", "tools"], "gotoAndStop", &[("f", "frame")]);
        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("ground-loot mock SWF must serialize");
        out
    }

    #[test]
    fn ground_loot_card_compare_arrows_manufacturer_and_sanitization() {
        assert_eq!(HudLootCompareArrow::Better.frame_label(), "up");
        assert_eq!(HudLootCompareArrow::Worse.frame_label(), "down");
        assert_eq!(HudLootCompareArrow::Equal.frame_label(), "same");
        assert_eq!(HudLootCompareArrow::None.frame_label(), "blank");
        assert_eq!(HudLootCompareArrow::Better.frame_index(), 1);
        assert_eq!(HudLootCompareArrow::Worse.frame_index(), 2);
        assert_eq!(HudLootCompareArrow::Equal.frame_index(), 3);
        assert_eq!(HudLootCompareArrow::None.frame_index(), 4);

        assert_eq!(canonical_manufacturer_label("Jakobs"), "jakobs");
        assert_eq!(canonical_manufacturer_label("S&S Munitions"), "s_and_s");
        assert_eq!(canonical_manufacturer_label("Eridian"), "eridan");
        assert_eq!(canonical_manufacturer_label("Bandit Made"), "bandit");
        assert_eq!(canonical_manufacturer_label("UnknownSynthCorp"), "none");

        let mut raw_rows = Vec::new();
        for i in 0..10 {
            raw_rows.push(HudGroundLootStatRow::new(
                format!("  Damage {i}  "),
                format!("  {i}0  "),
                HudLootCompareArrow::Better,
            ));
        }
        let raw = HudGroundLootCardView {
            title: "  Synth <Repeater> & Co  ".to_string(),
            rarity_name: "  Rare  ".to_string(),
            rarity_color_rgb: [f32::NAN, 1.5, -0.4],
            manufacturer: "  Maliwan  ".to_string(),
            item_kind_label: "  Pistol  ".to_string(),
            level_req: 999,
            value_credits: u32::MAX,
            stat_rows: raw_rows,
            element_label: Some("  Shock  ".to_string()),
            action_prompt: Some("  [E]   Pick   Up  ".to_string()),
        };
        let clean = raw.sanitized();
        assert_eq!(clean.title, "Synth <Repeater> & Co");
        assert_eq!(clean.rarity_name, "Rare");
        assert_eq!(clean.rarity_color_rgb, [0.0, 1.0, 0.0]);
        assert_eq!(clean.rarity_hex_u32(), 0x00FF00);
        assert_eq!(clean.manufacturer_frame_label(), "maliwan");
        assert_eq!(clean.level_req, 99);
        assert_eq!(clean.value_credits, MAX_DISPLAY_CREDITS as u32);
        assert_eq!(clean.stat_rows.len(), MAX_GROUND_LOOT_STAT_ROWS);
        assert_eq!(clean.stat_rows[0].label, "Damage 0");
        assert_eq!(clean.stat_rows[0].value, "00");
        assert_eq!(clean.stat_rows[0].resolved_icon_label(), "weaponDamage");
        assert_eq!(clean.element_icon_label(), Some("elementShock"));
        assert_eq!(clean.action_prompt.as_deref(), Some("[E] Pick Up"));
    }

    #[test]
    fn sync_ground_loot_card_drives_outerequip_stat_rows_arrows_and_hides_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.GroundLootCard",
                build_ground_loot_card_mock_swf(),
            ))
            .unwrap();
        let mut driver: Bl2HudMovieDriver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let st = Bl2HudState::default();

        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(driver.active_ground_loot_card(), None);

        let card = HudGroundLootCardView {
            title: "Synth <Iron> Pistol".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color_rgb: [0.2, 0.5, 1.0],
            manufacturer: "Jakobs".to_string(),
            item_kind_label: "Pistol".to_string(),
            level_req: 8,
            value_credits: 420,
            stat_rows: vec![
                HudGroundLootStatRow::new("Damage", "42", HudLootCompareArrow::Better),
                HudGroundLootStatRow::new("Accuracy", "91.2", HudLootCompareArrow::Worse),
                HudGroundLootStatRow::new("Fire Rate", "4.8", HudLootCompareArrow::Equal),
                HudGroundLootStatRow::new("Reload Speed", "2.1", HudLootCompareArrow::None),
                HudGroundLootStatRow::new("Magazine Size", "6", HudLootCompareArrow::Better),
            ],
            element_label: Some("Fire".to_string()),
            action_prompt: Some("[E] Pick Up".to_string()),
        };

        driver.sync_ground_loot_card(Some(&card));
        assert!(driver.active_ground_loot_card().is_some());
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());

        assert_eq!(
            player.get_variable(handle, "p1.outerequip._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.outerequip.playFrame").unwrap(),
            AsValue::String("in".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.manufacturer.maker")
                .unwrap(),
            AsValue::String("jakobs".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.manufacturer.tint")
                .unwrap(),
            AsValue::Number(f64::from(card.rarity_hex_u32()))
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat1.recArrow")
                .unwrap(),
            AsValue::String("up".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat1.recIcon")
                .unwrap(),
            AsValue::String("weaponDamage".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat2.recArrow")
                .unwrap(),
            AsValue::String("down".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat3.recArrow")
                .unwrap(),
            AsValue::String("same".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat4.recArrow")
                .unwrap(),
            AsValue::String("blank".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat4.arrow._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat6._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.outerequip.equipcard.stat7._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("pickup".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] PICK UP".to_string())
        );

        // Diff-skip: steady tick with unchanged card issues ZERO extra AVM1 calls.
        let calls_after_show = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_show);

        // Hide clears `p1.outerequip` ("off" + _visible = false) and clears `p1.tools`.
        driver.sync_ground_loot_card(None);
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.outerequip.stopFrame").unwrap(),
            AsValue::String("off".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.outerequip._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
        let width = texture.width();
        let height = texture.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let buf_size = u64::from(padded_bpr) * u64::from(height);
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wf5 hud loot card readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("wf5 hud loot card copy"),
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&data[start..start + unpadded_bpr as usize]);
        }
        drop(data);
        staging.unmap();
        rgba
    }

    fn count_region_diff_pixels(
        a: &[u8],
        b: &[u8],
        width: u32,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
    ) -> usize {
        let mut diff = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * width + x) * 4) as usize;
                if a[i..i + 4] != b[i..i + 4] {
                    diff += 1;
                }
            }
        }
        diff
    }

    /// Real-install wgpu verification for Lane WF5:
    /// Loads the real installed `UI_HUD.HUD` (`HUD.swf` + `SharedWillowComponents.swf` + font library),
    /// verifies that `sync_ground_loot_card(Some(&card))` drives `p1.outerequip` / `p1.outerequip.equipcard`
    /// and renders visible comparison-card pixels on `wgpu`, and that `sync_ground_loot_card(None)`
    /// clears every card pixel back to baseline cleanly with 0 wgpu errors.
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk, WillowGame.upk)"]
    fn real_bl2_hud_ground_loot_card_wgpu_pixels_show_and_hide_cleanly() {
        use crate::executor::block_on;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root)
            .expect("Borderlands 2 CookedPCConsole must exist");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host wf5 ground loot card wgpu test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu must succeed");
        player
            .register_virtual_assets(bundle.virtual_assets.clone())
            .expect("register_virtual_assets must succeed");
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf.clone()))
            .expect("UI_HUD/HUD.swf must load");

        let mut driver: Bl2HudMovieDriver = Bl2HudDriver::new(handle);
        let state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted(), "UI_HUD.HUD must boot");
        assert!(driver.is_3d_turn_applied(), "3D turn must apply after prewarm");

        // 1. Baseline frame with ground-loot card hidden.
        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // 2. Show ground-loot comparison card on `p1.outerequip.equipcard`.
        let card = HudGroundLootCardView {
            title: "Synth Iron Revolver".to_string(),
            rarity_name: "Rare".to_string(),
            rarity_color_rgb: [0.22, 0.55, 1.0],
            manufacturer: "Jakobs".to_string(),
            item_kind_label: "Pistol".to_string(),
            level_req: 8,
            value_credits: 540,
            stat_rows: vec![
                HudGroundLootStatRow::new("Damage", "48", HudLootCompareArrow::Better),
                HudGroundLootStatRow::new("Accuracy", "91.4", HudLootCompareArrow::Worse),
                HudGroundLootStatRow::new("Fire Rate", "6.2", HudLootCompareArrow::Equal),
                HudGroundLootStatRow::new("Reload Speed", "1.9", HudLootCompareArrow::None),
                HudGroundLootStatRow::new("Magazine Size", "6", HudLootCompareArrow::Better),
            ],
            element_label: Some("Fire".to_string()),
            action_prompt: Some("[E] Pick Up".to_string()),
        };
        driver.sync_ground_loot_card(Some(&card));
        for _ in 0..10 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        let outer_frame = player
            .get_variable(handle, "p1.outerequip._currentframe")
            .unwrap();
        let outer_vis = player
            .get_variable(handle, "p1.outerequip._visible")
            .unwrap();
        let card_vis = player
            .get_variable(handle, "p1.outerequip.equipcard._visible")
            .unwrap();
        let stat1_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat1.arrow._currentframe")
            .unwrap();
        let stat2_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat2.arrow._currentframe")
            .unwrap();
        let stat3_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat3.arrow._currentframe")
            .unwrap();
        let stat4_arr = player
            .get_variable(handle, "p1.outerequip.equipcard.stat4.arrow._currentframe")
            .unwrap();
        let shown_tex = player.render_to_texture(handle).unwrap();
        let shown_rgba = readback_rgba(&device, &queue, &shown_tex);
        // Right-side card area around `p1.outerequip` (`x ~ 760..1240, y ~ 260..660`).
        let shown_card_diff = count_region_diff_pixels(&base_rgba, &shown_rgba, w, 760, 260, 1240, 660);
        let shown_full_diff = count_region_diff_pixels(&base_rgba, &shown_rgba, w, 0, 0, w, h);

        // 3. Hide ground-loot comparison card and verify pixels clear cleanly back to baseline.
        driver.sync_ground_loot_card(None);
        for _ in 0..5 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let hidden_vis = player
            .get_variable(handle, "p1.outerequip._visible")
            .unwrap();
        let hidden_frame = player
            .get_variable(handle, "p1.outerequip._currentframe")
            .unwrap();
        let hidden_tex = player.render_to_texture(handle).unwrap();
        let hidden_rgba = readback_rgba(&device, &queue, &hidden_tex);
        let hidden_card_residual = count_region_diff_pixels(&base_rgba, &hidden_rgba, w, 760, 260, 1240, 660);

        println!(
            "WF5 wgpu ground-loot card: outer_frame={outer_frame:?} outer_vis={outer_vis:?} card_vis={card_vis:?} arrows=({stat1_arr:?},{stat2_arr:?},{stat3_arr:?},{stat4_arr:?}) shown_card_diff={shown_card_diff} shown_full_diff={shown_full_diff} hidden_frame={hidden_frame:?} hidden_vis={hidden_vis:?} hidden_card_residual={hidden_card_residual}"
        );

        assert_eq!(outer_vis, AsValue::Bool(true));
        assert_eq!(card_vis, AsValue::Bool(true));
        assert_eq!(stat1_arr, AsValue::Number(1.0));
        assert_eq!(stat2_arr, AsValue::Number(2.0));
        assert_eq!(stat3_arr, AsValue::Number(3.0));
        assert_eq!(stat4_arr, AsValue::Number(4.0));
        assert!(
            shown_card_diff > 1500,
            "expected >1500 visible card pixels in right-side region, got {shown_card_diff}"
        );
        assert_eq!(hidden_vis, AsValue::Bool(false));
        assert_eq!(
            hidden_card_residual, 0,
            "expected 0 residual card pixels after hide, got {hidden_card_residual}"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }
}

#[cfg(test)]
mod ui_parity_a_enemy_bar_tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Synthetic 1-frame SWF exposing `p1.ring` (`dangerous`, `health.bar`, `shield`, `npc`, `minibar`)
    /// and `p1.bossModule` (`bossName`, `bossLevel`, `bossBar`, `bossShield`) with zero game bytes
    /// (AGENTS.md rule 9; lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_enemy_boss_bars_mock_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_i32_field(&mut self, path: &[&str], field: &str, value: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(field);
                self.push_i32(value);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // `p1.ring` hierarchy
        a.init_child_obj(&["p1"], "ring");
        a.attach_recorder(&["p1", "ring"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "dangerous");
        a.attach_recorder(&["p1", "ring", "dangerous"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring", "dangerous"], "ename");
        a.set_i32_field(&["p1", "ring", "dangerous", "ename"], "textWidth", 120);
        a.init_child_obj(&["p1", "ring", "dangerous"], "elevel");
        a.init_child_obj(&["p1", "ring", "dangerous"], "TextBkgd");
        a.init_child_obj(&["p1", "ring"], "health");
        a.attach_recorder(&["p1", "ring", "health"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring", "health"], "bar");
        a.attach_recorder(&["p1", "ring", "health", "bar"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "shield");
        a.attach_recorder(&["p1", "ring", "shield"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "ring"], "npc");
        a.init_child_obj(&["p1", "ring"], "minibar");

        // `p1.bossModule` hierarchy
        a.init_child_obj(&["p1"], "bossModule");
        a.init_child_obj(&["p1", "bossModule"], "bossName");
        a.init_child_obj(&["p1", "bossModule"], "bossLevel");
        a.init_child_obj(&["p1", "bossModule"], "bossBar");
        a.attach_recorder(&["p1", "bossModule", "bossBar"], "gotoAndStop", "frame");
        a.init_child_obj(&["p1", "bossModule"], "bossShield");
        a.attach_recorder(&["p1", "bossModule", "bossShield"], "gotoAndStop", "frame");

        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("enemy/boss bar mock SWF must serialize");
        out
    }

    #[test]
    fn enemy_bar_frame_direction_threat_tiers_and_snapshot_forwarding() {
        // Verified `bar_frame_down` direction in `HUD.swf`: frame 1 = 100% full, frame 100 = 0% empty.
        assert_eq!(enemy_bar_frame_down(1.0), 1);
        assert_eq!(enemy_bar_frame_down(0.5), 51);
        assert_eq!(enemy_bar_frame_down(0.001), 99);
        assert_eq!(enemy_bar_frame_down(0.0), 100);
        assert_eq!(enemy_bar_frame_down(-0.5), 100);
        assert_eq!(enemy_bar_frame_down(f32::NAN), 100);

        assert_eq!(EnemyBarHealthKind::Flesh.bar_frame_label(), "enemy");
        assert_eq!(EnemyBarHealthKind::Armor.bar_frame_label(), "armor");
        assert_eq!(EnemyBarHealthKind::Friendly.bar_frame_label(), "friendly");

        assert_eq!(EnemyBarThreatKind::from_level_delta(8, 8), EnemyBarThreatKind::Normal);
        assert_eq!(EnemyBarThreatKind::from_level_delta(10, 8), EnemyBarThreatKind::Normal);
        assert_eq!(EnemyBarThreatKind::from_level_delta(11, 8), EnemyBarThreatKind::Dangerous);
        assert_eq!(EnemyBarThreatKind::from_level_delta(12, 8), EnemyBarThreatKind::Dangerous);
        assert_eq!(EnemyBarThreatKind::from_level_delta(13, 8), EnemyBarThreatKind::Deadly);
        assert_eq!(EnemyBarThreatKind::Normal.text_color_hex(), "#DFFBFF");
        assert_eq!(EnemyBarThreatKind::Friendly.text_color_hex(), "#B4F7A6");

        let target = TargetEnemyHudState {
            display_name: "Synth Marauder".to_string(),
            level: 9,
            health_frac: 0.75,
            shield_frac: 0.4,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        };
        let boss = BossEnemyHudState {
            display_name: "Synth Warlord".to_string(),
            level: 12,
            health_frac: 0.6,
            shield_frac: 0.25,
            has_shield: true,
        };
        let hud_snap = HudSnapshot {
            target_enemy_hud: Some(target.clone()),
            boss_enemy_hud: Some(boss.clone()),
            ..HudSnapshot::default()
        };
        let play_state = Bl2HudState::from_play_snapshots(Some(&hud_snap), None);
        assert_eq!(play_state.target_enemy.as_ref(), Some(&target));
        assert_eq!(play_state.boss_enemy.as_ref(), Some(&boss));

        let snap_state = Bl2HudState::from_snapshots(Some(&hud_snap), None, WeaponFamily::Pistol);
        assert_eq!(snap_state.target_enemy.as_ref(), Some(&target));
        assert_eq!(snap_state.boss_enemy.as_ref(), Some(&boss));
    }

    #[test]
    fn native_ring_and_boss_module_driver_sync_show_hide_threats_fonts_and_diff_skip() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "SynthPkg.EnemyBossBars",
                build_enemy_boss_bars_mock_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // 1. Boot with neither target nor boss: both `p1.ring` and `p1.bossModule` stay hidden.
        let mut st = Bl2HudState::default();
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 2. Show shielded Flesh target enemy (Normal threat).
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth <Raider>".to_string(),
            level: 8,
            health_frac: 0.75,
            shield_frac: 0.50,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("full".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.npc._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.html").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"18\" color=\"#DFFBFF\">Synth &lt;Raider&gt;</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.elevel.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowCompact\" size=\"22\" color=\"#DFFBFF\">08</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.champion._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.TextBkgd._width").unwrap(),
            AsValue::Number(197.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.75)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("enemy".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.50)))
        );

        // Diff-skip: unchanged steady sync issues ZERO extra AVM1 calls.
        let calls_after_show = driver.avm_calls_total();
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_show);

        // 3. Switch to Deadly Armored unshielded enemy (skull + yellow armor bar + shield "none").
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Loader".to_string(),
            level: 15,
            health_frac: 0.40,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Armor,
            threat: EnemyBarThreatKind::Deadly,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::String("deadly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("armor".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 4. Switch to Friendly target (green `#B4F7A6` text & `"friendly"` bar).
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Ally".to_string(),
            level: 8,
            health_frac: 1.0,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Friendly,
            threat: EnemyBarThreatKind::Friendly,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.frame").unwrap(),
            AsValue::String("friendly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar.frame").unwrap(),
            AsValue::String("friendly".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous.ename.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"18\" color=\"#B4F7A6\">Synth Ally</font></p>"
                    .to_string()
            )
        );

        // 5. Hide target enemy: `p1.ring` jumps to `"none"` and `_visible = false`.
        st.target_enemy = None;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );

        // 6. Boss bar (`p1.bossModule`): shielded -> deduplicates matching `p1.ring` -> unshielded -> hidden.
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Boss".to_string(),
            level: 10,
            health_frac: 0.80,
            shield_frac: 0.25,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        st.boss_enemy = Some(BossEnemyHudState {
            display_name: "Synth Boss".to_string(),
            level: 10,
            health_frac: 0.80,
            shield_frac: 0.25,
            has_shield: true,
        });
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false),
            "p1.ring must stay hidden when the aimed enemy is already shown on p1.bossModule"
        );
        st.target_enemy = None;
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossName.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"left\"><font face=\"$WillowCompact\" size=\"21\" color=\"#FFFFFF\">Synth Boss</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossLevel.htmlText").unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowCompact\" size=\"21\" color=\"#FFFFFF\">10</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossBar.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.80)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield.frame").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.25)))
        );

        st.boss_enemy.as_mut().unwrap().shield_frac = 0.0;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._visible").unwrap(),
            AsValue::Bool(false)
        );

        st.boss_enemy = None;
        driver.sync_state(&mut player, &st).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, texture: &wgpu::Texture) -> Vec<u8> {
        let width = texture.width();
        let height = texture.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let buf_size = u64::from(padded_bpr) * u64::from(height);
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ui-parity-a enemy bar readback"),
            size: buf_size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ui-parity-a enemy bar copy"),
        });
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit([encoder.finish()]);
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&data[start..start + unpadded_bpr as usize]);
        }
        drop(data);
        staging.unmap();
        rgba
    }

    fn count_diff_pixels(
        a: &[u8],
        b: &[u8],
        width: u32,
        x0: u32,
        y0: u32,
        x1: u32,
        y1: u32,
    ) -> usize {
        let mut diff = 0usize;
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * width + x) * 4) as usize;
                if a[i..i + 4] != b[i..i + 4] {
                    diff += 1;
                }
            }
        }
        diff
    }

    /// Real-SWF wgpu Ruffle verification for Lane UI-PARITY-A:
    /// Loads `local/ui/run/UI_HUD/HUD.swf` + font library, confirms `p1.ring` and `p1.bossModule`
    /// start hidden on boot, verifies live frame indices & crisp rendered pixels for both clips when
    /// active, and verifies pixels clear cleanly when hidden.
    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_renders_p1_ring_and_boss_module_pixels_cleanly() {
        use crate::executor::block_on;

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let run_dir = manifest_dir
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .join("local")
            .join("ui")
            .join("run");
        let hud_path = run_dir.join("UI_HUD").join("HUD.swf");
        if !hud_path.is_file() {
            eprintln!(
                "skipping real_bl2_hud_swf_renders_p1_ring_and_boss_module_pixels_cleanly: missing {}",
                hud_path.display()
            );
            return;
        }

        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }
        let hud_bytes = std::fs::read(&hud_path).unwrap();

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host ui-parity-a enemy bar wgpu test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu must succeed");
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
            .unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        let mut state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );

        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // Activate both `p1.ring` (Deadly shielded enemy) and `p1.bossModule` (shielded boss).
        state.target_enemy = Some(TargetEnemyHudState {
            display_name: "SYNTH MARAUDER".to_string(),
            level: 14,
            health_frac: 0.65,
            shield_frac: 0.50,
            has_shield: true,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Deadly,
        });
        state.boss_enemy = Some(BossEnemyHudState {
            display_name: "SYNTH BOSS".to_string(),
            level: 12,
            health_frac: 0.75,
            shield_frac: 0.40,
            has_shield: true,
        });
        for _ in 0..4 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._currentframe").unwrap(),
            AsValue::Number(12.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.65)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.health.bar._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.shield._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.50)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.dangerous._currentframe").unwrap(),
            AsValue::Number(3.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossBar._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.75)))
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule.bossShield._currentframe").unwrap(),
            AsValue::Number(f64::from(enemy_bar_frame_down(0.40)))
        );

        let shown_tex = player.render_to_texture(handle).unwrap();
        let shown_rgba = readback_rgba(&device, &queue, &shown_tex);
        // `p1.bossModule` sits at the top edge (`y ~ 0..140`); `p1.ring` sits above crosshair (`y ~ 150..320`).
        let boss_diff = count_diff_pixels(&base_rgba, &shown_rgba, w, 250, 0, 1030, 140);
        let ring_diff = count_diff_pixels(&base_rgba, &shown_rgba, w, 360, 150, 920, 320);
        println!(
            "UI-PARITY-A wgpu real HUD.swf: boss_diff={boss_diff} ring_diff={ring_diff}"
        );
        assert!(
            boss_diff > 500,
            "expected >500 crisp pixels for p1.bossModule, got {boss_diff}"
        );
        assert!(
            ring_diff > 500,
            "expected >500 crisp pixels for p1.ring, got {ring_diff}"
        );

        // Hide both bars and verify clean return to baseline.
        state.target_enemy = None;
        state.boss_enemy = None;
        for _ in 0..3 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bossModule._visible").unwrap(),
            AsValue::Bool(false)
        );
        let hidden_tex = player.render_to_texture(handle).unwrap();
        let hidden_rgba = readback_rgba(&device, &queue, &hidden_tex);
        let residual_boss = count_diff_pixels(&base_rgba, &hidden_rgba, w, 250, 0, 1030, 140);
        let ring_cleared_diff = count_diff_pixels(&shown_rgba, &hidden_rgba, w, 360, 150, 920, 320);
        let residual_ring_upper = count_diff_pixels(&base_rgba, &hidden_rgba, w, 360, 150, 920, 250);
        // Step one more steady frame with both bars hidden: region must remain pixel-identical.
        driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        let steady_tex = player.render_to_texture(handle).unwrap();
        let steady_rgba = readback_rgba(&device, &queue, &steady_tex);
        let steady_ring_diff = count_diff_pixels(&hidden_rgba, &steady_rgba, w, 360, 150, 920, 250);
        println!(
            "UI-PARITY-A wgpu after hide: residual_boss={residual_boss} residual_ring_upper={residual_ring_upper} ring_cleared_diff={ring_cleared_diff} steady_ring_diff={steady_ring_diff}"
        );
        assert_eq!(residual_boss, 0, "expected 0 residual boss bar pixels after hide");
        assert_eq!(residual_ring_upper, 0, "expected 0 residual upper target bar pixels after hide");
        assert!(
            ring_cleared_diff > 500,
            "hiding p1.ring must clear >500 rendered bar pixels, got {ring_cleared_diff}"
        );
        assert_eq!(steady_ring_diff, 0, "expected 0 pixel drift once p1.ring is hidden");

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }

    /// Builds a minimal synthetic 1-frame `p1` SWF with two turned child MovieClips (`p1.health` at
    /// `_yrotation = +25` and `p1.bullets` at `_yrotation = -25`) carrying real vector fills so
    /// `getBounds` is valid for testing [`Bl2HudDriver::apply_hud_3d_turn`] (AGENTS.md rule 9).
    fn build_turned_p1_clusters_swf() -> Vec<u8> {
        use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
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
        let set_prop = |buf: &mut Vec<u8>, path: &[&str], prop: &str, val: i32| {
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, prop);
            push_i32(buf, val);
            buf.push(OP_SET_MEMBER);
        };
        let call_clip_method = |buf: &mut Vec<u8>, path: &[&str], method: &str, args: &[i32]| {
            // AVM1 CallMethod pops arguments in reverse order (first arg on top of stack).
            for &arg in args.iter().rev() {
                push_i32(buf, arg);
            }
            push_i32(buf, args.len() as i32);
            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in path {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method);
            buf.push(OP_CALL_METHOD);
            buf.push(OP_POP);
        };

        let mut a = Vec::new();
        // _root.createEmptyMovieClip("p1", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "p1");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);
        set_prop(&mut a, &["p1"], "_x", 216);
        set_prop(&mut a, &["p1"], "_y", 30);

        for (depth, name, x, y, yrot) in [
            (1, "health", -120, 560, 25),
            (2, "bullets", 760, 560, -25),
        ] {
            push_i32(&mut a, depth);
            push_str(&mut a, name);
            push_i32(&mut a, 2);
            push_str(&mut a, "_root");
            a.push(OP_GET_VAR);
            push_str(&mut a, "p1");
            a.push(OP_GET_MEMBER);
            push_str(&mut a, "createEmptyMovieClip");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            // Draw a 200x40 filled rectangle so `getBounds` returns non-empty local bounds.
            call_clip_method(&mut a, &["p1", name], "beginFill", &[0x00FF_0000, 100]);
            call_clip_method(&mut a, &["p1", name], "moveTo", &[0, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 0]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[200, 40]);
            call_clip_method(&mut a, &["p1", name], "lineTo", &[0, 40]);
            call_clip_method(&mut a, &["p1", name], "endFill", &[]);

            set_prop(&mut a, &["p1", name], "_x", x);
            set_prop(&mut a, &["p1", name], "_y", y);
            set_prop(&mut a, &["p1", name], "_yrotation", yrot);
        }
        a.push(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic turned-p1 SWF must serialize");
        out
    }

    #[test]
    fn apply_hud_3d_turn_gpu_warp_scales_p1_only_while_legacy_affine_turns_children() {
        let swf = build_turned_p1_clusters_swf();
        let expected_p1x = HUD_STAGE_CX + (216.0 - HUD_STAGE_CX) * HUD_3D_SCALE;
        let expected_p1y = HUD_STAGE_CY + (30.0 - HUD_STAGE_CY) * HUD_3D_SCALE;
        let expected_scale = 100.0 * HUD_3D_SCALE;

        let read_num = |player: &mut RuffleMoviePlayer, handle: MovieHandle, path: &str| -> f64 {
            match player.get_variable(handle, path).expect("read variable") {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // 1. Default legacy affine mode (`gpu_hud_warp == false`) keeps existing child clip shrinking/shifting.
        let mut legacy_player = RuffleMoviePlayer::new_headless();
        let legacy_handle = legacy_player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf.clone()))
            .expect("load legacy synthetic HUD");
        let mut legacy_driver = Bl2HudDriver::new(legacy_handle);
        assert!(!legacy_driver.gpu_hud_warp(), "gpu_hud_warp must default to false");
        assert!(legacy_driver.try_boot(&mut legacy_player).expect("boot legacy"));
        let turned_legacy = legacy_driver
            .apply_hud_3d_turn(&mut legacy_player)
            .expect("legacy apply_hud_3d_turn");
        assert!(legacy_driver.is_3d_turn_applied());
        assert_eq!(turned_legacy, vec!["bullets".to_string(), "health".to_string()]);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._x") - expected_p1x).abs() < 0.25);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._y") - expected_p1y).abs() < 0.25);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._xscale") - expected_scale).abs() < 0.1);
        assert!((read_num(&mut legacy_player, legacy_handle, "p1._yscale") - expected_scale).abs() < 0.1);
        assert!(
            (read_num(&mut legacy_player, legacy_handle, "p1.health._xscale") - 100.0).abs() > 1.0,
            "legacy affine mode must shrink turned p1.health._xscale"
        );
        assert!(
            (read_num(&mut legacy_player, legacy_handle, "p1.bullets._xscale") - 100.0).abs() > 1.0,
            "legacy affine mode must shrink turned p1.bullets._xscale"
        );

        // 2. GPU warp mode (`set_gpu_hud_warp(true)`) scales ONLY `p1` by `HUD_3D_SCALE` about stage center
        //    and leaves individual turned child clips completely flat so `Hud3dWarp` does not double-transform.
        let mut gpu_player = RuffleMoviePlayer::new_headless();
        let gpu_handle = gpu_player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .expect("load gpu-warp synthetic HUD");
        let mut gpu_driver = Bl2HudDriver::new(gpu_handle);
        gpu_driver.set_gpu_hud_warp(true);
        assert!(gpu_driver.gpu_hud_warp());
        assert!(gpu_driver.try_boot(&mut gpu_player).expect("boot gpu-warp"));
        let turned_gpu = gpu_driver
            .apply_hud_3d_turn(&mut gpu_player)
            .expect("gpu-warp apply_hud_3d_turn");
        assert!(gpu_driver.is_3d_turn_applied());
        assert!(
            turned_gpu.is_empty(),
            "GPU warp mode must not affine-turn individual child clips, got {turned_gpu:?}"
        );
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._x") - expected_p1x).abs() < 0.25);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._y") - expected_p1y).abs() < 0.25);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._xscale") - expected_scale).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1._yscale") - expected_scale).abs() < 0.1);
        // Child clips remain at exact authored flat position & 100% scale.
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._x") - (-120.0)).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._y") - 560.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._xscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.health._yscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._x") - 760.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._y") - 560.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._xscale") - 100.0).abs() < 0.1);
        assert!((read_num(&mut gpu_player, gpu_handle, "p1.bullets._yscale") - 100.0).abs() < 0.1);
    }
}

#[cfg(test)]
mod story_a1_hud_tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};
    use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

    use super::*;

    /// Synthetic 1-frame `p1` SWF exposing `WorldDiscovery`, `minimapEcho.echo`,
    /// `MissionNotifications.Module1..6`, and `init` (or `bootup`) with AVM1 method recorders
    /// (AGENTS.md rule 9; zero game bytes; AI-assisted (Antigravity / Gemini 4 Neon)).
    fn build_story_hud_swf(use_bootup_alias: bool) -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn init_child_obj(&mut self, parent_path: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent_path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], prop: &str, val: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(prop);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        // _root.createEmptyMovieClip("p1", 1)
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // Unnamed `_root` sibling modeling `UI_HUD/HUD.swf` Sprite 935 placed at depth 664 on `16_9`.
        a.push_i32(664);
        a.push_str("instance2");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);
        a.attach_recorder(&["instance2"], "gotoAndStop", "stopFrame");

        // 1. p1.WorldDiscovery + core HUD modules hidden by `p1.init` Frame 2
        for core_clip in [
            "health",
            "shield",
            "bullets",
            "xpbar",
            "levelClassMod",
            "triggeredSkills",
            "character",
            "grenades",
        ] {
            a.init_child_obj(&["p1"], core_clip);
        }
        a.init_child_obj(&["p1"], "WorldDiscovery");
        a.attach_recorder(&["p1", "WorldDiscovery"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "WorldDiscovery"], "gotoAndStop", "stopFrame");
        a.init_child_obj(&["p1", "WorldDiscovery"], "youHaveDiscovered");
        a.init_child_obj(&["p1", "WorldDiscovery", "youHaveDiscovered"], "discoveredText");
        a.init_child_obj(&["p1", "WorldDiscovery"], "LocationName");
        a.init_child_obj(&["p1", "WorldDiscovery", "LocationName"], "inner");
        a.init_child_obj(&["p1", "WorldDiscovery", "LocationName", "inner"], "DispText");
        a.set_num(
            &["p1", "WorldDiscovery", "LocationName", "inner", "DispText"],
            "_height",
            140,
        );
        a.set_num(
            &["p1", "WorldDiscovery", "LocationName", "inner", "DispText"],
            "textHeight",
            0,
        );

        // 2. p1.minimapEcho + echo + minimap
        a.init_child_obj(&["p1"], "minimapEcho");
        a.init_child_obj(&["p1", "minimapEcho"], "minimap");
        a.init_child_obj(&["p1", "minimapEcho"], "echo");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "name");
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.init_child_obj(&["p1", "minimapEcho", "echo", "avatar"], "avatars");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "avatar", "avatars"],
            "loadMovie",
            "loadedUrl",
        );
        a.init_child_obj(&["p1", "minimapEcho", "echo"], "background");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "background"],
            "gotoAndStop",
            "stopFrame",
        );

        // 3. p1.MissionNotifications.Module1..6
        a.init_child_obj(&["p1"], "MissionNotifications");
        for m in ["Module1", "Module2", "Module3", "Module4", "Module5", "Module6"] {
            a.init_child_obj(&["p1", "MissionNotifications"], m);
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndStop", "stopFrame");
            a.init_child_obj(&["p1", "MissionNotifications", m], "inner");
            a.attach_recorder(
                &["p1", "MissionNotifications", m, "inner"],
                "gotoAndStop",
                "stopFrame",
            );
            a.init_child_obj(&["p1", "MissionNotifications", m, "inner"], "text");
            a.set_num(
                &["p1", "MissionNotifications", m, "inner", "text"],
                "textWidth",
                120,
            );
            a.init_child_obj(&["p1", "MissionNotifications", m, "inner"], "textbkgd");
        }

        // 4. p1.init or p1.bootup
        let boot_clip = if use_bootup_alias { "bootup" } else { "init" };
        a.init_child_obj(&["p1"], boot_clip);
        a.attach_recorder(&["p1", boot_clip], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", boot_clip], "gotoAndStop", "stopFrame");

        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic story HUD SWF must serialize");
        out
    }

    #[test]
    fn validate_echo_portrait_url_accepts_valid_virtual_paths_and_rejects_traversal_and_schemes() {
        assert_eq!(
            validate_echo_portrait_url("UI_HUD_EchoPortraits/Echo-Claptrap.swf").unwrap(),
            "../ui_hud_echoportraits/echo-claptrap.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("../UI_HUD_EchoPortraits/Echo-Jack.swf").unwrap(),
            "../ui_hud_echoportraits/echo-jack.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("/ package/UI_HUD_EchoPortraits/Echo-SirHammerlock").unwrap(),
            "../ui_hud_echoportraits/echo-sirhammerlock.swf"
        );
        assert_eq!(
            validate_echo_portrait_url("/UI_HUD_EchoPortraits/Echo-Markus.swf").unwrap(),
            "../ui_hud_echoportraits/echo-markus.swf"
        );

        for bad in [
            "",
            "   ",
            "../../escape.swf",
            "../ui_hud_echoportraits/../../escape.swf",
            "http://evil.invalid/echo.swf",
            "https://evil.invalid/echo.swf",
            "file:///C:/Windows/System32/echo.swf",
            "C:\\Echo-Jack.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.swf?query=1",
            "UI_HUD_EchoPortraits/Echo-Jack.swf#frag",
            "UI_HUD_EchoPortraits/Echo\0Jack.swf",
            "UI_HUD_EchoPortraits/%2e%2e/escape.swf",
            "UI_HUD_EchoPortraits/Echo-Jack.png",
        ] {
            assert!(
                validate_echo_portrait_url(bad).is_err(),
                "expected invalid portrait URL to be rejected: {bad:?}"
            );
        }
    }

    #[test]
    fn world_discovery_driver_triggers_expands_height_diff_skips_escapes_html_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger first discovery with HTML-sensitive characters.
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "Windshear <Waste> & \"Ice\"".to_string(),
            discovered_label: Some("YOU <DISCOVERED>".to_string()),
            is_first_discovery: true,
            sequence_id: 1,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        let disp_html = match player
            .get_variable(
                handle,
                "p1.WorldDiscovery.LocationName.inner.DispText.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected DispText.htmlText String, got {other:?}"),
        };
        assert!(disp_html.contains("Windshear &lt;Waste&gt; &amp; &quot;Ice&quot;"));
        assert!(!disp_html.contains("<Waste>"));
        let disc_html = match player
            .get_variable(
                handle,
                "p1.WorldDiscovery.youHaveDiscovered.discoveredText.htmlText",
            )
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected discoveredText.htmlText String, got {other:?}"),
        };
        assert!(disc_html.contains("YOU &lt;DISCOVERED&gt;"));
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.WorldDiscovery.LocationName.inner.DispText._height"
                )
                .unwrap(),
            AsValue::Number(170.0)
        );

        // Steady-state frame: 0 extra AVM1 calls.
        let calls_before = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_before);

        // Revisit with new sequence_id: plays `"revisit"`, height stays 170.0 (does not compound!).
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "Liar's Berg".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("revisit".to_string())
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.WorldDiscovery.LocationName.inner.DispText._height"
                )
                .unwrap(),
            AsValue::Number(170.0)
        );

        // Hide cleanly -> `"stop"` + `_visible = false`, then diff-skip 0 extra calls.
        state.world_discovery = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.stopFrame")
                .unwrap(),
            AsValue::String("stop".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        let calls_hidden = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_hidden);
    }

    #[test]
    fn mission_notifications_y_shifts_clear_of_echo_caller_and_restores_baseline() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();

        // Seed synthetic stage coordinates modeling `p1.MissionNotifications`, `p1.minimapEcho`,
        // and `p1.minimapEcho.echo` before `Bl2HudDriver` boots so baseline `_y` is captured.
        const BASE_MISSION_Y: f64 = 131.0;
        const MINIMAP_ECHO_Y: f64 = 74.0;
        const ECHO_LOCAL_Y: f64 = -29.0;
        const ECHO_HEIGHT: f64 = 140.0;
        player
            .set_variable(handle, "p1.MissionNotifications._y", AsValue::Number(BASE_MISSION_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho._y", AsValue::Number(MINIMAP_ECHO_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho._yscale", AsValue::Number(100.0))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._y", AsValue::Number(ECHO_LOCAL_Y))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._yscale", AsValue::Number(100.0))
            .unwrap();
        player
            .set_variable(handle, "p1.minimapEcho.echo._height", AsValue::Number(ECHO_HEIGHT))
            .unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_y = |p: &mut RuffleMoviePlayer| -> f64 {
            match p.get_variable(handle, "p1.MissionNotifications._y").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at p1.MissionNotifications._y, got {other:?}"),
            }
        };

        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC SECTOR CLEAR",
            vec![MissionTrackerLine::new(
                "Clear synthetic targets in Sector 4 (0/3)",
                false,
                false,
            )],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(
            (read_y(&mut player) - BASE_MISSION_Y).abs() < 1e-6,
            "baseline MissionNotifications._y must stay unshifted when ECHO is idle"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.multiline")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.wordWrap")
                .unwrap(),
            AsValue::Bool(false)
        );

        // Activate ECHO caller: MissionNotifications must shift down by at least
        // `HUD_MISSION_TRACKER_ECHO_SHIFT_Y` and clear below `p1.minimapEcho.echo`'s bottom edge.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Relay Operator".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        let shifted_y = read_y(&mut player);
        let echo_bottom = MINIMAP_ECHO_Y + ECHO_LOCAL_Y + ECHO_HEIGHT;
        assert!(
            shifted_y >= BASE_MISSION_Y + HUD_MISSION_TRACKER_ECHO_SHIFT_Y - 1e-6,
            "expected shifted _y >= {}, got {shifted_y}",
            BASE_MISSION_Y + HUD_MISSION_TRACKER_ECHO_SHIFT_Y
        );
        assert!(
            shifted_y >= echo_bottom + HUD_MISSION_TRACKER_ECHO_CLEARANCE_PAD - 1e-6,
            "expected shifted _y ({shifted_y}) clear below echo bottom ({echo_bottom})"
        );

        // Steady-state frame while ECHO stays active emits 0 extra AVM1 calls and does not drift.
        let calls_active = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_active);
        assert!((read_y(&mut player) - shifted_y).abs() < 1e-6);

        // Switching to a second active ECHO caller keeps the shifted position without compounding.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Signal Tech".to_string(),
            portrait_url: None,
            static_interference: true,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert!((read_y(&mut player) - shifted_y).abs() < 1e-6);

        // Hiding ECHO caller cleanly restores exact baseline `_y`.
        state.echo_caller = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert!(
            (read_y(&mut player) - BASE_MISSION_Y).abs() < 1e-6,
            "hiding ECHO must restore exact baseline _y={BASE_MISSION_Y}, got {}",
            read_y(&mut player)
        );
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn world_discovery_driver_auto_expires_after_window_and_retriggers_on_new_sequence() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTHETIC HUB".to_string(),
            discovered_label: None,
            is_first_discovery: true,
            sequence_id: 1,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Still visible before `HUD_WORLD_DISCOVERY_AUTO_EXPIRE_SEC` (3.5 s).
        assert!(driver.tick(&mut player, &state, 2.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Once total elapsed >= 3.5 s, auto-hides even if caller still supplies sequence_id=1.
        assert!(driver.tick(&mut player, &state, 1.6).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.stopFrame")
                .unwrap(),
            AsValue::String("stop".to_string())
        );

        // Subsequent ticks with the same expired sequence_id emit 0 extra AVM1 calls.
        let calls_expired = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 0.5).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_expired);

        // A new discovery sequence_id retriggers cleanly.
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTHETIC OUTPOST".to_string(),
            discovered_label: None,
            is_first_discovery: false,
            sequence_id: 2,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.WorldDiscovery.playFrame")
                .unwrap(),
            AsValue::String("revisit".to_string())
        );
    }

    #[test]
    fn echo_caller_driver_triggers_loads_portrait_toggles_static_rejects_bad_url_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(!state.show_minimap);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        // Activate ECHO caller with HTML-sensitive name and auto portrait resolution (`Claptrap`).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap <Unit> & \"Pal\"".to_string(),
            portrait_url: Some("UI_HUD_EchoPortraits/Echo-Claptrap.swf".to_string()),
            static_interference: false,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar.avatars.loadedUrl")
                .unwrap(),
            AsValue::String("../ui_hud_echoportraits/echo-claptrap.swf".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        let name_html = match player
            .get_variable(handle, "p1.minimapEcho.echo.name.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected echo.name.htmlText String, got {other:?}"),
        };
        assert!(name_html.contains("Claptrap &lt;Unit&gt; &amp; &quot;Pal&quot;"));
        assert!(!name_html.contains("<Unit>"));

        // Unchanged frame emits 0 extra AVM1 calls.
        let calls_after_open = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_open);

        // Update static interference + malicious traversal/scheme portrait URL -> falls back safely to Echo-Generic!
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Handsome Jack".to_string(),
            portrait_url: Some("file:///C:/Windows/../../evil.swf?x=1#y".to_string()),
            static_interference: true,
            active: true,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar.avatars.loadedUrl")
                .unwrap(),
            AsValue::String("../ui_hud_echoportraits/echo-generic.swf".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::String("static".to_string())
        );

        // Hide (`active: false`): plays `"out"` while keeping `echo._visible = true` for the
        // 6-frame `"out"` close animation (`0.25 s` @ 24 fps), then hides `echo._visible = false`
        // and restores `minimapEcho._visible = false` once `"out"` finishes.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Handsome Jack".to_string(),
            portrait_url: None,
            static_interference: false,
            active: false,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("out".to_string())
        );
        assert!(driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(true),
            "p1.minimapEcho.echo must stay visible while its 6-frame 'out' animation plays"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(true),
            "p1.minimapEcho container must stay visible until 'out' completes"
        );
        // After 0.25 s (6 frames @ 24 fps), `"out"` completes and hides both echo and container.
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert!(!driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        let calls_hidden = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_hidden);
    }

    #[test]
    fn mission_fanfare_driver_covers_all_five_kinds_escapes_html_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // 1. Accepted
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "My <First> & \"Best\" Gun".to_string(),
            detail_text: Some("Follow <Claptrap>".to_string()),
            sequence_id: 1,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("MissionName".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string())
        );
        let m1_html = match player
            .get_variable(handle, "p1.MissionNotifications.Module1.inner.text.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected Module1 htmlText String, got {other:?}"),
        };
        assert!(m1_html.contains("My &lt;First&gt; &amp; &quot;Best&quot; Gun"));
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.MissionNotifications.Module1.inner.textbkgd._width"
                )
                .unwrap(),
            AsValue::Number(195.0)
        );

        // Steady frame -> 0 extra AVM1 calls.
        let calls_before = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_before);

        // 2. ObjectiveComplete
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::ObjectiveComplete,
            mission_title: "My First Gun".to_string(),
            detail_text: Some("Open cabinet".to_string()),
            sequence_id: 2,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );

        // 3. ReadyToTurnIn (uses default TURN IN! when detail_text is None)
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::ReadyToTurnIn,
            mission_title: "My First Gun".to_string(),
            detail_text: None,
            sequence_id: 3,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );

        // 4. Completed
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Completed,
            mission_title: "My First Gun".to_string(),
            detail_text: Some("Mission Complete".to_string()),
            sequence_id: 4,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );

        // 5. Failed
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Failed,
            mission_title: "Timed Mission".to_string(),
            detail_text: Some("Time expired".to_string()),
            sequence_id: 5,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Failure".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("Failed".to_string())
        );

        // Clear when no mission tracker is active -> resets Module1..6 to `"Off"` and diff-skips.
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string())
        );
        let calls_cleared = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_cleared);

        // With an active mission tracker, a 1-row fanfare clears Module2..6 cleanly and clearing
        // the fanfare restores the active mission tracker on Module1..6 (then diff-skips at 0 calls).
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Tracker Mission",
            vec![MissionTrackerLine::new("Synth Objective", false, false)],
        ));
        driver.sync_state(&mut player, &state).unwrap();
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Completed,
            mission_title: "Synth Fanfare".to_string(),
            detail_text: None,
            sequence_id: 99,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string()),
            "1-row fanfare must clear unused Module2 so stale tracker rows do not bleed through"
        );
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner.stopFrame")
                .unwrap(),
            AsValue::String("MissionName".to_string()),
            "clearing expired fanfare must restore active mission_tracker on Module1"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string()),
            "clearing expired fanfare must restore active mission_tracker objective on Module2"
        );
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn hud_bootup_driver_stays_off_by_default_triggers_init_and_bootup_diff_skips_and_hides() {
        for (use_bootup_alias, clip_name, expected_play_label) in [
            (false, "init", "health"),
            (true, "bootup", "go"),
        ] {
            let mut player = RuffleMoviePlayer::new_headless();
            let handle = player
                .load(&MovieDescriptor::new(
                    "UI_HUD/HUD.swf",
                    build_story_hud_swf(use_bootup_alias),
                ))
                .unwrap();
            let mut driver = Bl2HudDriver::new(handle);
            driver.set_apply_3d_turn(false);

            let mut state = Bl2HudState::default();
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

            // Boot keeps clip hidden and stopped on `"none"`.
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(false)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.stopFrame"))
                    .unwrap(),
                AsValue::String("none".to_string())
            );
            let calls_idle = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_idle);

            // Trigger Chapter 1 bootup sequence.
            state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(true)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.playFrame"))
                    .unwrap(),
                AsValue::String(expected_play_label.to_string())
            );

            // Steady frame while active -> 0 extra AVM1 calls.
            let calls_active = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_active);

            // Switching to Weapon module enforces the 0.2 s UpdateBootup cooldown (`NATIVE_HUD_BOOTUP.md`),
            // then plays `"weapon"` on real `p1.init` (or `"go"` on synthetic `p1.bootup`) once elapsed.
            if !use_bootup_alias {
                state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 2));
                driver.sync_state(&mut player, &state).unwrap();
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.playFrame")
                        .unwrap(),
                    AsValue::String("health".to_string()),
                    "rapid trigger within 0.2 s cooldown must be deferred"
                );
                driver.tick(&mut player, &state, 0.25).unwrap();
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.playFrame")
                        .unwrap(),
                    AsValue::String("weapon".to_string())
                );
                for (seq, module) in [
                    (3u64, HudBootupModule::Shield),
                    (4, HudBootupModule::Grenade),
                    (5, HudBootupModule::Skills),
                    (6, HudBootupModule::Objective),
                ] {
                    state.hud_bootup = Some(HudBootupHudState::for_module(module, seq));
                    driver.tick(&mut player, &state, 0.25).unwrap();
                    assert_eq!(
                        player
                            .get_variable(handle, "p1.init.playFrame")
                            .unwrap(),
                        AsValue::String(module.frame_label().to_string())
                    );
                }
            }

            // Dropping `active: false` while `hud_booted == true` must NOT force-abort an
            // in-progress bootup animation; it finishes cleanly once its 24 fps ceiling elapses.
            state.hud_bootup = Some(HudBootupHudState {
                active: false,
                sequence_id: 1,
                module: HudBootupModule::Health,
            });
            driver.sync_state(&mut player, &state).unwrap();
            assert!(
                driver.is_hud_bootup_playing(),
                "inactive desired state while hud_booted==true must not abort in-progress bootup"
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(true)
            );
            // Advance past the active module's 24 fps ceiling -> stops at `"none"` and hides.
            let finish_dt = if use_bootup_alias {
                HudBootupModule::Health.duration_sec() + 0.2
            } else {
                HudBootupModule::Objective.duration_sec() + 0.2
            };
            assert!(driver.tick(&mut player, &state, finish_dt).unwrap());
            assert!(!driver.is_hud_bootup_playing());
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}._visible"))
                    .unwrap(),
                AsValue::Bool(false)
            );
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip_name}.stopFrame"))
                    .unwrap(),
                AsValue::String("none".to_string())
            );
            let calls_after_hide = driver.avm_calls_total();
            driver.sync_state(&mut player, &state).unwrap();
            assert_eq!(driver.avm_calls_total(), calls_after_hide);
        }
    }

    #[test]
    fn hud_bootup_end_restores_all_modules_hidden_by_p1_init_frame2() {
        // Synthetic SWF exposing `p1.init` and the HUD modules hidden by real `HUD.swf` `p1.init`
        // Frame 2 (`health`, `shield`, `bullets`, `xpbar`, `levelClassMod`, `triggeredSkills`,
        // `character`, `grenades`, `minimapEcho.minimap`).
        let swf = build_story_hud_swf(false);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD_init_restore.swf", swf))
            .unwrap();
        player.advance(handle, 1.0 / 30.0).unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(driver.try_boot(&mut player).unwrap());

        let mut state = Bl2HudState::default();
        state.weapon_out = false;
        state.shield = None;
        state.max_shield = None;
        state.grenades_max = 0;
        state.show_minimap = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        driver.sync_state(&mut player, &state).unwrap();

        // Simulate `p1.init` Frame 2 ActionScript hiding all 9 HUD modules.
        for path in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.triggeredSkills._visible",
            "p1.character._visible",
            "p1.grenades._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            player.set_variable(handle, path, AsValue::Bool(false)).unwrap();
        }

        // Dropping `state.hud_bootup = None` early must NOT abort `Health`; advancing past its 24 fps
        // `16.0 s` ceiling completes bootup and restores every active HUD module cleanly while
        // unarmed/no-shield stay hidden.
        state.hud_bootup = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert!(driver.is_health_bootup_playing());
        assert!(
            driver
                .sync_after_advance(&mut player, &state, HudBootupModule::Health.duration_sec() + 0.2)
                .unwrap()
        );
        assert!(!driver.is_hud_bootup_playing());

        assert_eq!(player.get_variable(handle, "p1.init._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.xpbar._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.levelClassMod._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.triggeredSkills._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.character._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho.minimap._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.shield._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.bullets._visible").unwrap(), AsValue::Bool(false));
        assert_eq!(player.get_variable(handle, "p1.grenades._visible").unwrap(), AsValue::Bool(false));

        // Steady frame after restore stays zero-AVM-call diff-cached.
        let calls = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls);

        // Acquiring a weapon, shield, and grenades later in the session must restore `_visible`
        // cleanly on `p1.bullets`, `p1.shield`, and `p1.grenades` (with zero steady-state churn).
        state.weapon_out = true;
        state.shield = Some(60.0);
        state.max_shield = Some(60.0);
        state.grenades = 3;
        state.grenades_max = 3;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(player.get_variable(handle, "p1.bullets._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.shield._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.grenades._visible").unwrap(), AsValue::Bool(true));
        let calls_armed = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_armed);

        // Switching directly from an active `"health"` bootup (after resetting PlayedInitFrames for
        // a fresh session) to `"weapon"` after the 0.2 s cooldown without an intermediate `None`
        // must immediately restore core HUD modules before playing `"weapon"`.
        driver.reset_played_init_frames();
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        driver.tick(&mut player, &state, 0.25).unwrap();
        for clip in ["p1.health", "p1.xpbar", "p1.minimapEcho.minimap"] {
            player.set_variable(handle, &format!("{clip}._visible"), AsValue::Bool(false)).unwrap();
        }
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 3));
        driver.tick(&mut player, &state, 0.25).unwrap();
        assert_eq!(player.get_variable(handle, "p1.init.playFrame").unwrap(), AsValue::String("weapon".into()));
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.xpbar._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.minimapEcho.minimap._visible").unwrap(), AsValue::Bool(true));

        // Canonicalization: inactive `Some(HudBootupHudState { active: false, module: Weapon, .. })`
        // followed by `None` must hit the diff-skip fast path with 0 extra AVM1 calls.
        state.hud_bootup = Some(HudBootupHudState {
            active: false,
            sequence_id: 3,
            module: HudBootupModule::Weapon,
        });
        driver.sync_state(&mut player, &state).unwrap();
        let calls_inactive = driver.avm_calls_total();
        state.hud_bootup = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_inactive);
    }

    #[test]
    fn try_boot_suppresses_unnamed_root_sibling_digistruct_particle_clip() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD_root_sibling.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        player.advance(handle, 1.0 / 30.0).unwrap();

        // Before `try_boot`, the unnamed `_root` sibling (`instance2`, modeling Sprite 935 at depth 664) is visible.
        assert_eq!(
            player.get_variable(handle, "instance2._visible").unwrap(),
            AsValue::Bool(true)
        );

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(driver.try_boot(&mut player).unwrap());

        assert_eq!(
            player.get_variable(handle, "instance2._visible").unwrap(),
            AsValue::Bool(false),
            "try_boot must hide unnamed _root sibling Sprite 935 so its 15 Shape 930 boxes cannot stall over center screen"
        );
        assert_eq!(
            player.get_variable(handle, "instance2.stopFrame").unwrap(),
            AsValue::Number(1.0),
            "try_boot must stop unnamed _root sibling on empty Frame 1"
        );
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(true),
            "p1 itself must remain visible"
        );
    }

    fn readback_rgba(device: &wgpu::Device, queue: &wgpu::Queue, tex: &wgpu::Texture) -> Vec<u8> {
        let width = tex.width();
        let height = tex.height();
        let unpadded_bpr = width * 4;
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded_bpr = unpadded_bpr.div_ceil(align) * align;
        let staging = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("story-a1-readback"),
            size: u64::from(padded_bpr) * u64::from(height),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("story-a1-readback-enc"),
        });
        encoder.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &staging,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded_bpr),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let data = slice.get_mapped_range().unwrap();
        let mut rgba = Vec::with_capacity((unpadded_bpr * height) as usize);
        for row in 0..height {
            let start = (row * padded_bpr) as usize;
            rgba.extend_from_slice(&data[start..start + unpadded_bpr as usize]);
        }
        drop(data);
        staging.unmap();
        rgba
    }

    fn count_diff_pixels(a: &[u8], b: &[u8]) -> usize {
        a.chunks_exact(4)
            .zip(b.chunks_exact(4))
            .filter(|(pa, pb)| pa != pb)
            .count()
    }

    /// Real-SWF wgpu Ruffle verification for Lane STORY-A1:
    /// Loads `local/ui/run/UI_HUD/HUD.swf` (+ staged ECHO portraits from BL2 if available),
    /// verifies `WorldDiscovery`, `minimapEcho.echo`, and `MissionNotifications`
    /// (`MissionFeedbackController`) each render non-zero pixels with `0` wgpu validation errors.
    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn real_bl2_hud_swf_renders_world_discovery_echo_caller_and_mission_fanfare_pixels_cleanly() {
        use crate::executor::block_on;

        let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let run_dir = manifest_dir
            .parent()
            .and_then(std::path::Path::parent)
            .unwrap()
            .join("local")
            .join("ui")
            .join("run");
        let hud_path = run_dir.join("UI_HUD").join("HUD.swf");
        if !hud_path.is_file() {
            eprintln!(
                "skipping real_bl2_hud_swf_renders_world_discovery_echo_caller_and_mission_fanfare_pixels_cleanly: missing {}",
                hud_path.display()
            );
            return;
        }

        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }
        let hud_bytes = std::fs::read(&hud_path).unwrap();

        // Opportunistically pull real ECHO portraits from installed BL2 if present.
        if let Some(root) = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            && let Ok(cooked) = ow_core::install::cooked_or_join(&root)
            && let Ok(bundle) = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
        {
            for (k, v) in bundle.virtual_assets {
                if k.to_ascii_lowercase().contains("ui_hud_echoportraits") {
                    virtual_assets.insert(k, v);
                }
            }
        }

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("no GPU or fallback adapter available");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host story-a1 hud wgpu test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");
        let errors = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&errors);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
            if let Ok(mut list) = sink.lock() {
                list.push(e.to_string());
            }
        }));

        let (w, h) = (1280u32, 720u32);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu must succeed");
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", hud_bytes))
            .unwrap();

        let mut driver = Bl2HudDriver::new(handle);
        let mut state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );

        let base_tex = player.render_to_texture(handle).unwrap();
        let base_rgba = readback_rgba(&device, &queue, &base_tex);

        // 1. WorldDiscovery first discovery banner (`"go"`).
        state.world_discovery = Some(WorldDiscoveryHudState {
            area_name: "SYNTH WINDSHEAR WASTE".to_string(),
            discovered_label: Some("YOU HAVE DISCOVERED".to_string()),
            is_first_discovery: true,
            sequence_id: 1,
        });
        for _ in 0..12 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let disc_tex = player.render_to_texture(handle).unwrap();
        let disc_rgba = readback_rgba(&device, &queue, &disc_tex);
        let disc_diff = count_diff_pixels(&base_rgba, &disc_rgba);
        state.world_discovery = None;
        for _ in 0..2 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        // 2. ECHO caller popup (`p1.minimapEcho.echo`, advances past f8 settle frame).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "CLAPTRAP".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        for _ in 0..10 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let echo_tex = player.render_to_texture(handle).unwrap();
        let echo_rgba = readback_rgba(&device, &queue, &echo_tex);
        let echo_diff = count_diff_pixels(&base_rgba, &echo_rgba);
        state.echo_caller = None;
        for _ in 0..2 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }

        // 3. MissionNotifications / MissionFeedbackController fanfare (`Accepted` `"Reveal"`).
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "SYNTH MY FIRST GUN".to_string(),
            detail_text: Some("Follow Claptrap".to_string()),
            sequence_id: 1,
        });
        for _ in 0..16 {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        let mission_tex = player.render_to_texture(handle).unwrap();
        let mission_rgba = readback_rgba(&device, &queue, &mission_tex);
        let mission_diff = count_diff_pixels(&base_rgba, &mission_rgba);

        println!(
            "STORY-A1 wgpu real HUD.swf: world_discovery_diff={disc_diff} echo_caller_diff={echo_diff} mission_fanfare_diff={mission_diff}"
        );
        assert!(
            disc_diff > 500,
            "expected >500 diff pixels for p1.WorldDiscovery, got {disc_diff}"
        );
        assert!(
            echo_diff > 500,
            "expected >500 diff pixels for p1.minimapEcho.echo, got {echo_diff}"
        );
        assert!(
            mission_diff > 500,
            "expected >500 diff pixels for p1.MissionNotifications fanfare, got {mission_diff}"
        );

        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        assert!(
            errors.lock().unwrap().is_empty(),
            "unexpected wgpu errors: {:?}",
            errors.lock().unwrap()
        );
    }

    #[test]
    fn tools_use_prompt_configures_autosize_and_wordwrap_before_setting_desc() {
        // Synthetic 1-frame SWF where `p1.tools` is a real MovieClip with a real child TextField
        // `desc` (`createTextField`, authored with `wordWrap = true`, `autoSize = "none"`),
        // exercising the full `None -> Some -> Some -> None -> Some` lifecycle where `p1.tools.desc`
        // is shadowed by an own String property on every hide/prompt write (AGENTS.md rule 9;
        // lane PERF-4, AI-assisted (Antigravity / Gemini 4 Neon)).
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        fn push_str(buf: &mut Vec<u8>, s: &str) {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            buf.push(OP_PUSH);
            buf.extend_from_slice(&(p.len() as u16).to_le_bytes());
            buf.extend_from_slice(&p);
        }
        fn push_i32(buf: &mut Vec<u8>, v: i32) {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            buf.push(OP_PUSH);
            buf.extend_from_slice(&5u16.to_le_bytes());
            buf.extend_from_slice(&p);
        }
        fn push_bool(buf: &mut Vec<u8>, v: bool) {
            let p = [5u8, u8::from(v)];
            buf.push(OP_PUSH);
            buf.extend_from_slice(&2u16.to_le_bytes());
            buf.extend_from_slice(&p);
        }

        let mut a = Vec::new();
        // _root.createEmptyMovieClip("p1", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "p1");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);

        // _root.p1.createEmptyMovieClip("tools", 1)
        push_i32(&mut a, 1);
        push_str(&mut a, "tools");
        push_i32(&mut a, 2);
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "createEmptyMovieClip");
        a.push(OP_CALL_METHOD);
        a.push(OP_POP);

        // _root.p1.tools.use = {}
        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "tools");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "use");
        push_i32(&mut a, 0);
        a.push(OP_INIT_OBJECT);
        a.push(OP_SET_MEMBER);

        // Helper macro-like bytecode: inside `gotoAndStop(f)`, record `this.frame = f` and
        // recreate a fresh child TextField `desc` with authored `wordWrap = true`, `autoSize = "none"`
        // (matching `UI_HUD.HUD` removing `EditText 572` on frame 1 `"none"` and instantiating a
        // fresh TextField on frames 2..=59).
        let mut body = Vec::new();
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "frame");
        push_str(&mut body, "f");
        body.push(OP_GET_VAR);
        body.push(OP_SET_MEMBER);
        // this.createTextField("desc", 1, 0, 0, 120, 24)
        push_i32(&mut body, 24);
        push_i32(&mut body, 120);
        push_i32(&mut body, 0);
        push_i32(&mut body, 0);
        push_i32(&mut body, 1);
        push_str(&mut body, "desc");
        push_i32(&mut body, 6);
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "createTextField");
        body.push(OP_CALL_METHOD);
        // Store the freshly created TextField DisplayObject in `this.desc_tf` so the test can
        // inspect its real `wordWrap` and `autoSize` properties even after `this["desc"] = text`
        // shadows the DisplayObject name!
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        // Stack has [tf, this, "desc_tf"] -> reorder cleanly by reading `this.createTextField` return via local var.
        // Simpler: drop return, recreate via `tf = this.createTextField(...)` by assigning `this.desc_tf = this.createTextField(...)` directly!
        body.clear();
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "frame");
        push_str(&mut body, "f");
        body.push(OP_GET_VAR);
        body.push(OP_SET_MEMBER);

        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        push_i32(&mut body, 24);
        push_i32(&mut body, 120);
        push_i32(&mut body, 0);
        push_i32(&mut body, 0);
        push_i32(&mut body, 1);
        push_str(&mut body, "desc");
        push_i32(&mut body, 6);
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "createTextField");
        body.push(OP_CALL_METHOD);
        body.push(OP_SET_MEMBER);

        // this.desc_tf.wordWrap = true; this.desc_tf.autoSize = "none";
        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        body.push(OP_GET_MEMBER);
        push_str(&mut body, "wordWrap");
        push_bool(&mut body, true);
        body.push(OP_SET_MEMBER);

        push_str(&mut body, "this");
        body.push(OP_GET_VAR);
        push_str(&mut body, "desc_tf");
        body.push(OP_GET_MEMBER);
        push_str(&mut body, "autoSize");
        push_str(&mut body, "none");
        body.push(OP_SET_MEMBER);
        body.push(OP_RETURN);

        push_str(&mut a, "_root");
        a.push(OP_GET_VAR);
        push_str(&mut a, "p1");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "tools");
        a.push(OP_GET_MEMBER);
        push_str(&mut a, "gotoAndStop");
        let mut fn_hdr = Vec::new();
        fn_hdr.push(0);
        fn_hdr.extend_from_slice(&1u16.to_le_bytes());
        fn_hdr.extend_from_slice(b"f\0");
        fn_hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
        a.push(OP_DEFINE_FUNCTION);
        a.extend_from_slice(&(fn_hdr.len() as u16).to_le_bytes());
        a.extend_from_slice(&fn_hdr);
        a.extend_from_slice(&body);
        a.push(OP_SET_MEMBER);
        a.push(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic tools SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Step 1: Initial boot tick with `use_prompt: None` writes own property `p1.tools["desc"] = ""`
        // (shadowing the DisplayObject child `desc` in Ruffle AVM1).
        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String(String::new())
        );

        // Step 2: Transition `None -> Some("[E] Talk to Claptrap")` must delete the shadowing own
        // String property first so `wordWrap = false` and `autoSize = "left"` mutate the real
        // child TextField (`desc_tf`), then write the bound prompt text.
        state.set_interact_prompt_text(Some("[E] Talk to Claptrap"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("talk".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] TALK".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Step 3: Transition `Some -> Some` (re-shadowed by the previous prompt string!) must
        // delete the own String property again and configure the freshly instantiated TextField.
        state.set_interact_prompt_text(Some("[E] Catch-A-Ride: Deploy Outrunner"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] CATCH-A-RIDE: DEPLOY OUTRUNNER".to_string())
        );

        // Step 4: Transition `Some -> None` hides `p1.tools` and clears `desc`, and a subsequent
        // `None -> Some` re-configures `wordWrap = false` and `autoSize = "left"` on the fresh TextField.
        state.set_interact_prompt_text(None);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.frame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(false)
        );

        state.set_interact_prompt_text(Some("[E] Open Claptrap's Locker"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.wordWrap").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc_tf.autoSize").unwrap(),
            AsValue::String("left".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools.desc").unwrap(),
            AsValue::String("[E] OPEN CLAPTRAP'S LOCKER".to_string())
        );
    }

    #[test]
    fn use_prompt_inference_matches_bl2_icons_and_uppercase_style() {
        // Doors and switches use the pointing-hand `"use"` icon (NOT loot-chest `"open"`) and crisp ALL CAPS.
        let open_door = UsePromptState::infer_from_prompt("[E] Open Door");
        assert_eq!(open_door.frame, "use");
        assert_eq!(open_door.text, "[E] OPEN");

        let close_door = UsePromptState::infer_from_prompt("[E] Close Door");
        assert_eq!(close_door.frame, "use");
        assert_eq!(close_door.text, "[E] CLOSE");

        let breaker = UsePromptState::infer_from_prompt("[E] Flip Breaker");
        assert_eq!(breaker.frame, "use");
        assert_eq!(breaker.text, "[E] FLIP BREAKER");

        // Loot containers keep the chest `"open"` icon with ALL CAPS display text.
        let chest = UsePromptState::infer_from_prompt("[E] Open Gun Cabinet");
        assert_eq!(chest.frame, "open");
        assert_eq!(chest.text, "[E] OPEN GUN CABINET");

        // Locked doors use `"cannotUse"` (frame 14).
        let locked = UsePromptState::infer_from_prompt("[LOCKED] Power Required");
        assert_eq!(locked.frame, "cannotUse");
        assert_eq!(locked.text, "[LOCKED] POWER REQUIRED");

        // NPC talk and Fast Travel match BL2's concise `[E] TALK` and `[E] TRAVEL`.
        let talk = UsePromptState::infer_from_prompt("[E] Talk to Claptrap");
        assert_eq!(talk.frame, "talk");
        assert_eq!(talk.text, "[E] TALK");

        let travel = UsePromptState::infer_from_prompt("[E] Fast Travel");
        assert_eq!(travel.frame, "computer");
        assert_eq!(travel.text, "[E] TRAVEL");
    }

    #[test]
    fn hud_minimap_layout_matches_live_verified_minimap_js_rules() {
        let state = HudMinimapState {
            player_x: 1250.0,
            player_y: 2500.0,
            yaw_deg: 0.0,
            icons: vec![HudMinimapIcon {
                kind: HudMinimapIconKind::Objective,
                x: 1250.0 + 12_000.0,
                y: 2500.0,
            }],
        };
        let static_icons = vec![HudMinimapIcon {
            kind: HudMinimapIconKind::Shop,
            x: 1250.0,
            y: 2500.0 + 1250.0,
        }];
        let layout = compute_hud_minimap_layout(&state, [0.0, 0.0], &static_icons);
        // Scale is 102.4%, yaw 0 -> rotation 0, north sits at top edge (0, -48) + NORTH_OFFSET (-16, -18.8).
        assert!((layout.map_scale - 102.4).abs() < 1e-6);
        assert_eq!(layout.map_rotation, 0.0);
        assert!((layout.north_x - (-16.0)).abs() < 0.06);
        assert!((layout.north_y - (-66.8)).abs() < 0.06);
        // Shop at +1250 uu along +Y -> +10 minimap units on X, visible inside panel.
        assert_eq!(layout.icons.len(), 2);
        let shop = &layout.icons[0];
        assert_eq!(shop.0, "shop0");
        assert_eq!(shop.1, "icon_shop");
        assert!(shop.5, "in-range shop must be visible");
        assert!((shop.3 - 10.0).abs() < 0.06);
        assert!((shop.4 - 0.0).abs() < 0.06);
        // Objective 12,000 uu ahead (+X) clamps to top edge (-48) and scales down:
        // 140 * (1 - (12000 - 6000) / 18000) = 93.33%.
        let obj = &layout.icons[1];
        assert_eq!(obj.0, "objective0");
        assert_eq!(obj.1, "objective clip");
        assert!(obj.5, "objective must stay visible clamped to edge");
        assert!((obj.4 - (-48.0)).abs() < 0.06);
        assert!((obj.6 - 93.33).abs() < 0.02);
    }

    #[test]
    fn native_dialog_subtitle_creates_updates_diff_skips_and_hides() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Setting a subtitle lazily creates both shadow and foreground TextFields with `$WillowBody`.
        state.dialog_subtitle = Some(("Speaker".to_string(), "Synthetic line one.".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_shadow._visible").unwrap(),
            AsValue::Bool(true)
        );
        // Bottom-aligned wide white unbolded `$WillowBody` subtitles with crisp `#000000`
        // outline, NO bold `<b>` wrapping, and NO yellow `#FFE88A` speaker prefix.
        let fg_html = match player.get_variable(handle, "__ow_sub_fg.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_fg.htmlText, got {other:?}"),
        };
        let shadow_html = match player.get_variable(handle, "__ow_sub_shadow.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_shadow.htmlText, got {other:?}"),
        };
        let fg_lower = fg_html.to_ascii_lowercase();
        let sh_lower = shadow_html.to_ascii_lowercase();
        let expected_size = format!("size=\"{SUBTITLE_FONT_SIZE_PX}\"");
        assert!(
            fg_lower.contains("$willowbody")
                && fg_lower.contains(&expected_size)
                && fg_lower.contains("#ffffff")
                && fg_lower.contains(">synthetic line one.<")
                && !fg_lower.contains("<b>"),
            "foreground subtitle HTML must be unbolded white $WillowBody without speaker prefix, got {fg_html:?}"
        );
        assert!(
            sh_lower.contains("$willowbody")
                && sh_lower.contains(&expected_size)
                && sh_lower.contains("#000000")
                && sh_lower.contains(">synthetic line one.<")
                && !sh_lower.contains("<b>"),
            "shadow subtitle HTML must be unbolded black $WillowBody without speaker prefix, got {shadow_html:?}"
        );
        assert!(
            !fg_lower.contains("#ffe88a") && !fg_lower.contains("speaker:") && !sh_lower.contains("speaker:"),
            "subtitle HTML must not render yellow speaker prefix, got fg={fg_html:?}, shadow={shadow_html:?}"
        );
        let plain_text = match player.get_variable(handle, "__ow_sub_fg.text").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String for __ow_sub_fg.text, got {other:?}"),
        };
        assert_eq!(
            plain_text.trim_end_matches('\r'),
            "Synthetic line one.",
            "parsed subtitle TextField plain text must contain only the spoken line"
        );
        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._x, got {other:?}"),
        };
        let sh_x = match player.get_variable(handle, "__ow_sub_shadow._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_shadow._x, got {other:?}"),
        };
        let fg_w = match player.get_variable(handle, "__ow_sub_fg._width").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._width, got {other:?}"),
        };
        let fg_h = match player.get_variable(handle, "__ow_sub_fg._height").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._height, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._y, got {other:?}"),
        };
        let sh_y = match player.get_variable(handle, "__ow_sub_shadow._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_shadow._y, got {other:?}"),
        };
        assert!((fg_x - SUBTITLE_BOX_X).abs() < 0.5, "SUB_X must be {SUBTITLE_BOX_X}, got {fg_x}");
        assert!(
            (sh_x - (SUBTITLE_BOX_X + SUBTITLE_STROKE_OFFSET_PX)).abs() < 0.5,
            "shadow X offset must be +{SUBTITLE_STROKE_OFFSET_PX}, got {sh_x}"
        );
        assert!((fg_w - SUBTITLE_BOX_W).abs() < 0.5, "SUB_W must be {SUBTITLE_BOX_W}, got {fg_w}");
        assert!((fg_h - SUBTITLE_BOX_H).abs() < 0.5, "SUB_H must be {SUBTITLE_BOX_H}, got {fg_h}");
        assert!((fg_y - SUBTITLE_BOX_TOP_Y).abs() < 0.5, "SUB_TOP_Y must be {SUBTITLE_BOX_TOP_Y}, got {fg_y}");
        assert!(
            (sh_y - (SUBTITLE_BOX_TOP_Y + SUBTITLE_STROKE_OFFSET_PX)).abs() < 0.5,
            "shadow Y offset must be +{SUBTITLE_STROKE_OFFSET_PX}, got {sh_y} vs {fg_y}"
        );
        let calls_after_first = driver.avm_calls_total();

        // Identical subtitle on next tick diff-skips with 0 extra AVM1 calls.
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_after_first);

        // Clearing subtitle hides both fields cleanly.
        state.dialog_subtitle = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_shadow._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn native_dialog_subtitle_creates_8_direction_opaque_outline_without_cardinal_gaps() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        state.dialog_subtitle = Some(("Speaker".to_string(), "H I T E O S".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let expected_fields: [(&str, f64, f64); 8] = [
            ("__ow_sub_outline_n", 0.0, -SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_s", 0.0, SUBTITLE_STROKE_CARDINAL_OFFSET_PX),
            ("__ow_sub_outline_w", -SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_e", SUBTITLE_STROKE_CARDINAL_OFFSET_PX, 0.0),
            ("__ow_sub_outline_ul", -SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_ur", SUBTITLE_STROKE_OFFSET_PX, -SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_outline_dl", -SUBTITLE_STROKE_OFFSET_PX, SUBTITLE_STROKE_OFFSET_PX),
            ("__ow_sub_shadow", SUBTITLE_STROKE_OFFSET_PX, SUBTITLE_STROKE_OFFSET_PX),
        ];

        for (name, dx, dy) in expected_fields {
            assert_eq!(
                player.get_variable(handle, &format!("{name}._visible")).unwrap(),
                AsValue::Bool(true),
                "{name} must be visible when subtitle is active"
            );
            let alpha = match player.get_variable(handle, &format!("{name}._alpha")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._alpha, got {other:?}"),
            };
            assert!(
                (alpha - 100.0).abs() < 0.01,
                "{name}._alpha must be 100.0 opaque jet-black (not 94.0), got {alpha}"
            );
            let x = match player.get_variable(handle, &format!("{name}._x")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._x, got {other:?}"),
            };
            let y = match player.get_variable(handle, &format!("{name}._y")).unwrap() {
                AsValue::Number(v) => v,
                other => panic!("expected Number for {name}._y, got {other:?}"),
            };
            assert!(
                (x - (SUBTITLE_BOX_X + dx)).abs() < 0.25,
                "{name}._x must equal {} ({dx:+}), got {x}",
                SUBTITLE_BOX_X + dx
            );
            assert!(
                (y - (SUBTITLE_BOX_TOP_Y + dy)).abs() < 0.25,
                "{name}._y must equal {} ({dy:+}), got {y}",
                SUBTITLE_BOX_TOP_Y + dy
            );
            let html = match player.get_variable(handle, &format!("{name}.htmlText")).unwrap() {
                AsValue::String(s) => s,
                other => panic!("expected String for {name}.htmlText, got {other:?}"),
            };
            assert!(
                html.to_ascii_lowercase().contains("#000000"),
                "{name} must render pure #000000 stroke HTML, got {html:?}"
            );
        }

        // Clearing subtitle hides all 8 outline fields and foreground cleanly.
        state.dialog_subtitle = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        for (name, _, _) in expected_fields {
            assert_eq!(
                player.get_variable(handle, &format!("{name}._visible")).unwrap(),
                AsValue::Bool(false),
                "{name} must hide when subtitle clears"
            );
        }
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    /// Synthetic 1-frame AVM1 SWF for Lane P3-HUD testing: real `_root` + `p1` MovieClips,
    /// pre-ECHO chrome clips (`health`, `shield`, `xpbar`, `levelClassMod`, `character` with
    /// `cooldown.icon.placeholderTexture.loadMovie`, `bullets`, `grenades`, `minimapEcho`,
    /// `MissionNotifications`, `crosshairs`, `tools`), `p1.init`, `p1.ring`, and minimap
    /// `attachMovie` / `toggleFogOfWarBlob` recorders (AGENTS.md rule 9; synthetic fixtures only).
    pub(super) fn build_p3_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_ADD2: u8 = 0x47;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct Asm(Vec<u8>);
        impl Asm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_bool(&mut self, v: bool) {
                let p = [5u8, u8::from(v)];
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&2u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn push_path(&mut self, path: &[&str]) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_path(parent);
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], prop: &str, val: i32) {
                self.push_path(path);
                self.push_str(prop);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn set_bool(&mut self, path: &[&str], prop: &str, val: bool) {
                self.push_path(path);
                self.push_str(prop);
                self.push_bool(val);
                self.op(OP_SET_MEMBER);
            }
            fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                let mut body = Asm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_path(path);
                self.push_str(method);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = Asm::new();
        // _root.createEmptyMovieClip("p1", 1)
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // Core HUD chrome clips (start `_visible = true`)
        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
            "tools",
            "triggeredSkills",
            "radial",
            "init",
            "ring",
        ] {
            a.init_obj(&["p1"], clip);
            a.set_bool(&["p1", clip], "_visible", true);
        }
        a.init_obj(&["p1", "crosshairs"], "outer");
        a.set_bool(&["p1", "crosshairs", "outer"], "_visible", true);
        for m in ["Module1", "Module2", "Module3", "Module4", "Module5", "Module6"] {
            a.init_obj(&["p1", "MissionNotifications"], m);
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "MissionNotifications", m], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "MissionNotifications", m], "inner");
            a.attach_recorder(
                &["p1", "MissionNotifications", m, "inner"],
                "gotoAndStop",
                "stopFrame",
            );
            a.init_obj(&["p1", "MissionNotifications", m, "inner"], "text");
            a.init_obj(&["p1", "MissionNotifications", m, "inner"], "textbkgd");
        }

        // p1.character recorders
        a.attach_recorder(&["p1", "character"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "character"], "cooldown");
        a.attach_recorder(&["p1", "character", "cooldown"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "character", "cooldown"], "icon");
        a.init_obj(&["p1", "character", "cooldown", "icon"], "placeholderTexture");
        a.attach_recorder(
            &["p1", "character", "cooldown", "icon", "placeholderTexture"],
            "loadMovie",
            "loadedUrl",
        );

        // p1.tools
        a.attach_recorder(&["p1", "tools"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "tools"], "use");

        // p1.init (named banner clips + useful unnamed banner wipe + stray `[ ]` bracket & box clips)
        a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "init"], "titleText");
        a.set_bool(&["p1", "init", "titleText"], "_visible", true);
        a.init_obj(&["p1", "init"], "textbkgd");
        a.set_bool(&["p1", "init", "textbkgd"], "_visible", true);
        // Useful unnamed header wipe animation (x=22, y=-123, w=500, h=51, tf=19): MUST stay visible.
        a.init_obj(&["p1", "init"], "instance10");
        a.set_bool(&["p1", "init", "instance10"], "_visible", true);
        a.set_num(&["p1", "init", "instance10"], "_x", 22);
        a.set_num(&["p1", "init", "instance10"], "_y", -123);
        a.set_num(&["p1", "init", "instance10"], "_width", 500);
        a.set_num(&["p1", "init", "instance10"], "_height", 51);
        a.set_num(&["p1", "init", "instance10"], "_totalframes", 19);
        a.attach_recorder(&["p1", "init", "instance10"], "gotoAndStop", "stopFrame");
        // Stray `[ ]` corner bracket (x=530, y=-22, w=5, h=5, tf=48): MUST be suppressed.
        a.init_obj(&["p1", "init"], "instance42");
        a.set_bool(&["p1", "init", "instance42"], "_visible", true);
        a.set_num(&["p1", "init", "instance42"], "_x", 530);
        a.set_num(&["p1", "init", "instance42"], "_y", -22);
        a.set_num(&["p1", "init", "instance42"], "_width", 5);
        a.set_num(&["p1", "init", "instance42"], "_height", 5);
        a.set_num(&["p1", "init", "instance42"], "_totalframes", 48);
        a.attach_recorder(&["p1", "init", "instance42"], "gotoAndStop", "stopFrame");
        // Stray lower `[ ]` module icon box (x=429, y=-49, w=207, h=49, nested instance44): MUST be suppressed.
        a.init_obj(&["p1", "init"], "instance43");
        a.set_bool(&["p1", "init", "instance43"], "_visible", true);
        a.set_num(&["p1", "init", "instance43"], "_x", 429);
        a.set_num(&["p1", "init", "instance43"], "_y", -49);
        a.set_num(&["p1", "init", "instance43"], "_width", 207);
        a.set_num(&["p1", "init", "instance43"], "_height", 49);
        a.set_num(&["p1", "init", "instance43"], "_totalframes", 49);
        a.init_obj(&["p1", "init", "instance43"], "instance44");
        a.attach_recorder(&["p1", "init", "instance43"], "gotoAndStop", "stopFrame");

        // p1.ring
        a.attach_recorder(&["p1", "ring"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "ring"], "gotoAndStop", "stopFrame");
        for sub in ["health", "shield", "dangerous", "npc", "minibar", "champion"] {
            a.init_obj(&["p1", "ring"], sub);
        }
        a.attach_recorder(&["p1", "ring", "health"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "health"], "bar");
        a.attach_recorder(&["p1", "ring", "health", "bar"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "health"], "enemyheal");
        a.attach_recorder(&["p1", "ring", "health", "enemyheal"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "ring", "shield"], "gotoAndStop", "stopFrame");
        a.attach_recorder(&["p1", "ring", "dangerous"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "ring", "dangerous"], "ename");
        a.set_num(&["p1", "ring", "dangerous", "ename"], "textWidth", 100);
        a.init_obj(&["p1", "ring", "dangerous"], "elevel");
        a.init_obj(&["p1", "ring", "dangerous"], "TextBkgd");

        // p1.minimapEcho.minimap with `setMapMovie`, `toggleFogOfWarBlob(blob, uncovered)`,
        // `attachMovie(symbol, name, depth)`, `mapPlaceholder._width = 512`, `DirArrow`, `north`, `flash`.
        a.init_obj(&["p1", "minimapEcho"], "minimap");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "mapPlaceholder");
        a.set_num(&["p1", "minimapEcho", "minimap", "mapPlaceholder"], "_width", 512);
        a.init_obj(&["p1", "minimapEcho", "minimap"], "DirArrow");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "north");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "flash");
        a.init_obj(&["p1", "minimapEcho", "minimap"], "fogState");
        a.set_num(&["p1", "minimapEcho", "minimap"], "fogCalls", 0);
        a.init_obj(&["p1", "minimapEcho", "minimap"], "attachedSymbols");
        a.attach_recorder(&["p1", "minimapEcho", "minimap"], "setMapMovie", "mapUrl");

        // toggleFogOfWarBlob(blob, state): this.fogState[blob] = state; this.fogCalls = this.fogCalls + 1;
        {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogState");
            body.op(OP_GET_MEMBER);
            body.push_str("blob");
            body.op(OP_GET_VAR);
            body.push_str("st");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);

            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogCalls");
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("fogCalls");
            body.op(OP_GET_MEMBER);
            body.push_i32(1);
            body.op(OP_ADD2);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            a.push_path(&["p1", "minimapEcho", "minimap"]);
            a.push_str("toggleFogOfWarBlob");
            a.define_fn(&["blob", "st"], &body.0);
            a.op(OP_SET_MEMBER);
        }

        // attachMovie(symbol, name, depth): this.attachedSymbols[name] = symbol; this[name] = {};
        {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("attachedSymbols");
            body.op(OP_GET_MEMBER);
            body.push_str("name");
            body.op(OP_GET_VAR);
            body.push_str("sym");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);

            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("name");
            body.op(OP_GET_VAR);
            body.push_i32(0);
            body.op(OP_INIT_OBJECT);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            a.push_path(&["p1", "minimapEcho", "minimap"]);
            a.push_str("attachMovie");
            a.define_fn(&["sym", "name", "depth"], &body.0);
            a.op(OP_SET_MEMBER);
        }

        a.op(OP_END);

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&a.0),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic P3 HUD SWF");
        swf_bytes
    }

    #[test]
    fn native_boss_intro_card_lifecycle_hides_p1_staggers_flavor_and_restores() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("Guide".to_string(), "Synthetic warning.".to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_boss_intro_active());
        assert_eq!(player.get_variable(handle, "p1._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );

        // 1. progress = 0.06 (< 0.301): title visible (`$WillowCompact`), flavor hidden, p1 & subtitles hidden.
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BEHEMOTH".to_string(),
            tagline: "HEAVY ARTILLERY TEST UNIT".to_string(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.06,
            freeze_alpha: 0.5,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(false),
            "p1 must be hidden while boss intro title card is active"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(false),
            "subtitles must be hidden while boss intro title card is active"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(false),
            "flavor tagline must stay hidden before progress >= 0.301"
        );
        let title_html = match player
            .get_variable(handle, "__ow_boss_card.title_group.title_fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for title_fg.htmlText, got {other:?}"),
        };
        assert!(
            title_html.contains("$WillowCompact") && title_html.contains("SYNTH BEHEMOTH"),
            "title_fg must render in $WillowCompact, got {title_html:?}"
        );

        // 2. progress = 0.50 (>= 0.301): BOTH title and staggered flavor (`$WillowBody`) visible, p1 still hidden.
        state.boss_intro_card.as_mut().unwrap().progress = 0.50;
        state.boss_intro_card.as_mut().unwrap().freeze_alpha = 1.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(true),
            "flavor tagline must appear once progress >= 0.301"
        );
        let flavor_html = match player
            .get_variable(handle, "__ow_boss_card.flavor_group.flavor_fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for flavor_fg.htmlText, got {other:?}"),
        };
        assert!(
            flavor_html.contains("$WillowBody") && flavor_html.contains("HEAVY ARTILLERY TEST UNIT"),
            "flavor_fg must render in $WillowBody, got {flavor_html:?}"
        );

        // 2b. Empty/whitespace tagline keeps `flavor_group._visible = false` even at `progress = 0.50`,
        //     so ONLY the bold `$WillowCompact` boss title banner renders when no verified tagline is set.
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss_no_tag".to_string(),
            title: "SYNTH WARDEN".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.50,
            freeze_alpha: 1.0,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_boss_card.flavor_group._visible")
                .unwrap(),
            AsValue::Bool(false),
            "empty boss tagline must keep flavor_group hidden even at progress >= 0.301"
        );

        // 3. Clearing `boss_intro_card` to `None` hides `__ow_boss_card` and restores `p1._visible = true` + subtitles.
        state.boss_intro_card = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_boss_intro_active());
        assert_eq!(
            player.get_variable(handle, "__ow_boss_card._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn action_skill_icon_is_gated_until_level_5() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Level 1: `p1.character` hidden and parked on frame 1 (`"none"`), icon NOT loaded.
        let mut state = Bl2HudState::default();
        state.level = 1;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.character.stopFrame").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.character.cooldown.icon.placeholderTexture.loadedUrl"
                )
                .unwrap(),
            AsValue::Undefined
        );

        // Level 4: still gated.
        state.level = 4;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Level 5: unlocked! `p1.character` visible on Maya frame 6 with `AA-Siren.swf` loaded.
        state.level = 5;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.character._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.character.stopFrame").unwrap(),
            AsValue::Number(f64::from(MAYA_CHARACTER_FRAME))
        );
        assert_eq!(
            player
                .get_variable(
                    handle,
                    "p1.character.cooldown.icon.placeholderTexture.loadedUrl"
                )
                .unwrap(),
            AsValue::String(MAYA_SKILL_ICON_PATH.to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.character.cooldown.stopFrame")
                .unwrap(),
            AsValue::Number(100.0)
        );
    }

    #[test]
    fn pre_echo_hud_booted_false_hides_chrome_and_keeps_subtitles_and_interact_prompt() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.show_minimap = true;
        state.dialog_subtitle = Some(("Guide".to_string(), "Synthetic pre-ECHO line.".to_string()));
        state.set_interact_prompt_text(Some("[E] Talk to Guide"));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
        ] {
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip}._visible"))
                    .unwrap(),
                AsValue::Bool(false),
                "pre-ECHO !hud_booted must hide p1.{clip}"
            );
        }
        assert_eq!(
            player.get_variable(handle, "__ow_sub_fg._visible").unwrap(),
            AsValue::Bool(true),
            "world subtitles must stay visible pre-ECHO"
        );
        assert_eq!(
            player.get_variable(handle, "p1.tools._visible").unwrap(),
            AsValue::Bool(true),
            "[E] interact prompt must stay visible pre-ECHO"
        );

        // Boot ECHO HUD -> all active gameplay chrome restores cleanly.
        state.hud_booted = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        for clip in [
            "health",
            "shield",
            "xpbar",
            "levelClassMod",
            "character",
            "bullets",
            "grenades",
            "minimapEcho",
            "MissionNotifications",
            "crosshairs",
        ] {
            assert_eq!(
                player
                    .get_variable(handle, &format!("p1.{clip}._visible"))
                    .unwrap(),
                AsValue::Bool(true),
                "hud_booted = true must restore p1.{clip}"
            );
        }
    }

    #[test]
    fn minimap_attaches_enemy_ally_turnin_newmission_icons_and_drives_progressive_fog() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_minimap_metadata(HudMinimapMetadata {
            movie_url: "../UI_TacticalMap_Synth/Synth_P.swf".to_string(),
            centre_xy: [0.0, 0.0],
            fog_blobs: vec!["SYNTH_PWDA_0".to_string(), "SYNTH_PWDA_1".to_string()],
            static_icons: Vec::new(),
        });

        let mut state = Bl2HudState::default();
        state.show_minimap = true;
        state.uncovered_fog_blobs = Some(BTreeSet::new());
        state.minimap = Some(HudMinimapState {
            player_x: 0.0,
            player_y: 0.0,
            yaw_deg: 0.0,
            icons: vec![
                HudMinimapIcon {
                    kind: HudMinimapIconKind::Enemy,
                    x: 500.0,
                    y: 250.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::Ally,
                    x: -250.0,
                    y: 500.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::TurnIn,
                    x: 15_000.0,
                    y: 0.0,
                },
                HudMinimapIcon {
                    kind: HudMinimapIconKind::NewMission,
                    x: 0.0,
                    y: 15_000.0,
                },
            ],
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Verified `UI_HUD/HUD.swf` ExportAsset linkages attached under expected prefixes.
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.enemy0")
                .unwrap(),
            AsValue::String("enemy dot".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.ally0")
                .unwrap(),
            AsValue::String("coop1".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.turnin0")
                .unwrap(),
            AsValue::String("icon_mission turnin".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.attachedSymbols.newmission0")
                .unwrap(),
            AsValue::String("icon_new mission".to_string())
        );
        // Distant TurnIn and NewMission clamp to panel edge and remain visible.
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.turnin0._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.newmission0._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Initial progressive fog attach initializes BOTH blobs to `false` (2 calls).
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_0")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_1")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(2.0)
        );

        // Steady frame with unchanged fog set issues 0 extra `toggleFogOfWarBlob` calls.
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(2.0)
        );

        // Discovering `SYNTH_PWDA_0` diff-calls ONLY that one blob (`fogCalls` 2 -> 3).
        state
            .uncovered_fog_blobs
            .as_mut()
            .unwrap()
            .insert("SYNTH_PWDA_0".to_string());
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_0")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogState.SYNTH_PWDA_1")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap.fogCalls")
                .unwrap(),
            AsValue::Number(3.0)
        );
    }

    #[test]
    fn hud_bootup_enforces_played_init_frames_dedup_and_auto_dismisses_on_timer() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger Weapon bootup (24 fps ceiling 4.8 s).
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 0.1).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::String("weapon".to_string())
        );

        // At 4.0 s (< 4.8 s 24 fps ceiling), Weapon bootup must STILL be playing (not aborted early).
        assert!(driver.tick(&mut player, &state, 4.0).unwrap());
        assert!(driver.is_hud_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Advance past `Weapon.duration_sec()` (4.8 s) even while caller leaves `hud_bootup` active:
        // `p1.init` must auto-dismiss (`stopFrame == "none"`, `_visible == false`).
        assert!(driver.tick(&mut player, &state, 1.0).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );

        // Re-triggering the already-played `"weapon"` label (even with a new sequence_id) must be
        // deduplicated by `PlayedInitFrames` (`NATIVE_HUD_BOOTUP.md:29-30`).
        state.hud_bootup = None;
        assert!(driver.tick(&mut player, &state, 0.3).unwrap());
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 2));
        assert!(driver.tick(&mut player, &state, 0.3).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false),
            "PlayedInitFrames must deduplicate repeated Weapon bootup on same HUD instance"
        );
    }

    #[test]
    fn target_ring_supports_badass_champion_icon_and_smooth_go_fade_transitions() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_ring_transitions(true);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Aim at a Badass target -> plays `"go"` and shows `p1.ring.champion._visible = true`.
        state.target_enemy_is_badass = true;
        state.target_enemy = Some(TargetEnemyHudState {
            display_name: "Synth Bruiser".to_string(),
            level: 9,
            health_frac: 0.9,
            shield_frac: 0.0,
            has_shield: false,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Dangerous,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring.champion._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Clear target -> plays `"fade"` while keeping `_visible = true`, then hides cleanly after fade duration.
        state.target_enemy = None;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.playFrame").unwrap(),
            AsValue::String("fade".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(true)
        );

        // After fade duration elapses, `p1.ring` settles on `"none"` and `_visible = false`.
        assert!(driver.tick(&mut player, &state, 0.5).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.ring.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.ring._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn boot_hides_radial_wheel_and_p1_init_suppresses_unnamed_bracket_subclips() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // `p1.radial` (weapon-switch D-pad wheel) must be hidden on boot when not opened.
        assert_eq!(
            player.get_variable(handle, "p1.radial._visible").unwrap(),
            AsValue::Bool(false),
            "p1.radial weapon-switch wheel must stay hidden on boot"
        );

        // Trigger Weapon bootup (`p1.init` `"weapon"`): stray `[ ]` corner brackets (`instance42`)
        // and lower `[ ]` icon box (`instance43`) must be stopped and hidden, while unnamed header
        // wipe animation (`instance10`) and named `titleText`/`textbkgd` remain visible.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42._visible")
                .unwrap(),
            AsValue::Bool(false),
            "stray p1.init corner bracket clip must be suppressed"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43._visible")
                .unwrap(),
            AsValue::Bool(false),
            "stray p1.init lower icon box clip must be suppressed"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance10._visible")
                .unwrap(),
            AsValue::Bool(true),
            "useful unnamed p1.init header wipe clip must remain visible"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance10.stopFrame")
                .unwrap(),
            AsValue::Undefined,
            "useful unnamed p1.init header wipe clip must not be stopped"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.titleText._visible")
                .unwrap(),
            AsValue::Bool(true),
            "named p1.init.titleText must remain visible"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.textbkgd._visible")
                .unwrap(),
            AsValue::Bool(true),
            "named p1.init.textbkgd must remain visible"
        );

        // Verify pure geometry classifier across all clip archetypes.
        assert!(is_p1_init_stray_bracket_clip(529.55, -21.9, 4.45, 4.45, Some(48.0), false));
        assert!(is_p1_init_stray_bracket_clip(429.05, -48.85, 206.85, 49.1, Some(49.0), true));
        assert!(!is_p1_init_stray_bracket_clip(21.95, -152.6, 50.0, 51.45, Some(19.0), false));
        assert!(!is_p1_init_stray_bracket_clip(21.95, -122.6, 1089.9, 51.45, Some(19.0), false));
        assert!(!is_p1_init_stray_bracket_clip(655.4, -37.1, 400.95, 21.0, Some(48.0), false));
        assert!(!is_p1_init_stray_bracket_clip(f64::NAN, -22.0, 4.45, 4.45, Some(48.0), false));
    }

    #[test]
    fn subtitle_single_line_65_char_fits_center_band_and_clears_p1_init_warp_and_xp() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // (a) Synthetic 65-char sentence fits on 1 single page/line centered inside x 270..1010, y 530..570.
        let line_65 = "This synthetic opening caption checks sixty five full characters!";
        assert_eq!(line_65.chars().count(), 65);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("SynthGuide".to_string(), line_65.to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        assert_eq!(driver.active_subtitle_page_count(), 1);
        assert_eq!(driver.active_subtitle_page_index(), Some(0));
        assert!(!driver.has_active_subtitle_pagination());

        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._x, got {other:?}"),
        };
        let fg_w = match player.get_variable(handle, "__ow_sub_fg._width").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._width, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._y, got {other:?}"),
        };
        let fg_h = match player.get_variable(handle, "__ow_sub_fg._height").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for __ow_sub_fg._height, got {other:?}"),
        };
        assert!((fg_x - SUBTITLE_BOX_X).abs() < 0.5);
        assert!((fg_w - SUBTITLE_BOX_W).abs() < 0.5);
        assert!(((fg_x + fg_w * 0.5) - 640.0).abs() < 0.5, "subtitle box must be centered at x=640");
        assert!((fg_y - SUBTITLE_BOX_TOP_Y).abs() < 0.5, "SUB_TOP_Y must be {SUBTITLE_BOX_TOP_Y}, got {fg_y}");
        assert!((fg_h - SUBTITLE_BOX_H).abs() < 0.5, "SUB_H must be {SUBTITLE_BOX_H}, got {fg_h}");

        // Bottom-aligned anchor keeps 1-line subtitles at `ref_angel_live.png`'s band and clamps
        // multi-line captions cleanly below `p1.init` (`SUBTITLE_MIN_TOP_Y > 508.0`) and above XP bar.
        let y_1line = subtitle_box_y_for_text_height(29.0);
        let y_2line = subtitle_box_y_for_text_height(58.0);
        let y_3line = subtitle_box_y_for_text_height(87.0);
        assert!((y_1line - 531.0).abs() < 1e-6, "1-line band must be 531.0, got {y_1line}");
        assert!(y_2line >= SUBTITLE_MIN_TOP_Y && y_2line > P1_INIT_CYAN_BAR_BOTTOM_Y);
        assert!(y_3line >= SUBTITLE_MIN_TOP_Y && y_3line + 87.0 < 618.0);

        // Extreme / non-finite heights must NEVER breach `SUBTITLE_MIN_TOP_Y` or turn negative.
        for extreme in [0.0, -1.0, 29.0, 150.0, 700.0, f64::MAX, f64::NAN, f64::INFINITY] {
            let y = subtitle_box_y_for_text_height(extreme);
            assert!(
                y.is_finite() && y >= SUBTITLE_MIN_TOP_Y && y <= SUBTITLE_BOTTOM_Y,
                "subtitle_box_y_for_text_height({extreme}) must stay finite in [{SUBTITLE_MIN_TOP_Y}, {SUBTITLE_BOTTOM_Y}], got {y}"
            );
        }
        assert_eq!(subtitle_box_y_for_text_height(0.0), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(-1.0), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::NAN), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::INFINITY), SUBTITLE_BOX_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(150.0), SUBTITLE_MIN_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(700.0), SUBTITLE_MIN_TOP_Y);
        assert_eq!(subtitle_box_y_for_text_height(f64::MAX), SUBTITLE_MIN_TOP_Y);

        // Using `$WillowBody` measured metrics, centered at x = 640: horizontal glyph span fits
        // inside 270..1010 and vertical 1-line span sits inside y = 530..570.
        let center_x = fg_x + fg_w * 0.5;
        let measured_65ch_w = 662.0_f64;
        let measured_1line_h = SUBTITLE_SINGLE_LINE_HEIGHT_PX;
        let glyph_x0 = center_x - measured_65ch_w * 0.5;
        let glyph_x1 = center_x + measured_65ch_w * 0.5;
        let glyph_y0 = fg_y;
        let glyph_y1 = fg_y + measured_1line_h;
        assert!(
            glyph_x0 >= 270.0 && glyph_x1 <= 1010.0,
            "65-char centered line ({glyph_x0}..{glyph_x1}) must sit inside x 270..1010"
        );
        assert!(
            glyph_y0 >= 530.0 && glyph_y1 <= 570.0,
            "1-line subtitle ({glyph_y0}..{glyph_y1}) must sit inside y 530..570"
        );

        // (c) Minimum top Y clears p1.init's cyan progress strip (<= 508.0), and 1-3 line rendered
        // glyph bottom stays strictly above Hud3dWarp y0 (618.0) and XP bar (661.0).
        assert!(
            SUBTITLE_MIN_TOP_Y > P1_INIT_CYAN_BAR_BOTTOM_Y,
            "subtitle ceiling ({SUBTITLE_MIN_TOP_Y}) must clear p1.init cyan strip (<= {P1_INIT_CYAN_BAR_BOTTOM_Y})"
        );
        let warp = crate::ui::Hud3dWarp::default_bl2_gameplay();
        let warp_bottom_y0 = f64::from(warp.regions()[0].region.stage_rect[1]);
        assert!((warp_bottom_y0 - 618.0).abs() < 0.5);
        let three_line_ink_bottom_y = subtitle_box_y_for_text_height(87.0) + 87.0;
        assert!(
            three_line_ink_bottom_y < warp_bottom_y0,
            "3-line subtitle ink bottom ({three_line_ink_bottom_y}) must stay above Hud3dWarp y0 ({warp_bottom_y0})"
        );
        assert!(
            SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H < HUD_XP_BAR_TOP_Y,
            "full subtitle box bottom ({}) must stay above XP bar ({HUD_XP_BAR_TOP_Y})",
            SUBTITLE_MIN_TOP_Y + SUBTITLE_BOX_H
        );
    }

    #[test]
    fn subtitle_long_260_char_caption_paginates_with_zero_dropped_words_and_advances_over_time() {
        let caption = "Synthetic scout log alpha reports calm winds across the northern glacier shelf today. \
            Relay tower two has restored short-range telemetry along the frozen ridge line for travelers. \
            Proceed carefully past the supply locker before daylight fades over the valley.";
        let normalized = normalize_subtitle_whitespace(caption);
        assert!(
            normalized.chars().count() >= 255 && normalized.chars().count() <= 270,
            "synthetic test caption should be ~260 chars, got {}",
            normalized.chars().count()
        );

        // Pure pagination invariants: clean sentence split, bounded page length, zero dropped words.
        let pages = paginate_subtitle_text(&normalized, SUBTITLE_MAX_PAGE_CHARS);
        assert!(pages.len() >= 2, "260-char caption must split into >= 2 pages, got {pages:?}");
        for page in &pages {
            assert!(
                page.chars().count() <= SUBTITLE_MAX_PAGE_CHARS,
                "page exceeded budget ({} > {SUBTITLE_MAX_PAGE_CHARS}): {page:?}",
                page.chars().count()
            );
        }
        assert_eq!(
            pages.join(" "),
            normalized,
            "pagination must preserve 100% of words in exact order with zero drops"
        );
        assert!(
            pages[0].ends_with('.'),
            "multi-sentence caption should prefer clean sentence boundary, got {:?}",
            pages[0]
        );

        // Clause-boundary, word-boundary, and single-long-token edge cases preserve every word.
        let clause_line = "Synthetic clause alpha stretches past one hundred characters with steady pacing, \
            while synthetic clause beta continues through the icy ridge corridor without a period anywhere inside the full message text";
        let clause_pages = paginate_subtitle_text(clause_line, 120);
        assert!(clause_pages.len() >= 2);
        assert_eq!(clause_pages.join(" "), normalize_subtitle_whitespace(clause_line));
        assert!(clause_pages[0].ends_with(','), "should break at comma clause boundary, got {:?}", clause_pages[0]);

        let unpunctuated = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi omicron pi rho sigma tau upsilon phi chi psi omega";
        let word_pages = paginate_subtitle_text(unpunctuated, 60);
        assert!(word_pages.len() >= 2);
        assert_eq!(word_pages.join(" "), normalize_subtitle_whitespace(unpunctuated));

        let unbreakable = "X".repeat(250);
        assert_eq!(paginate_subtitle_text(&unbreakable, 195), vec![unbreakable]);

        // Proportional timing check.
        let total_dur = 6.0_f32;
        let ends = compute_subtitle_page_end_secs(&pages, total_dur);
        assert_eq!(ends.len(), pages.len());
        assert!((ends[ends.len() - 1] - total_dur).abs() < 1e-4);
        let expected_first_end = total_dur
            * (pages[0].chars().count() as f32
                / pages.iter().map(|p| p.chars().count()).sum::<usize>() as f32);
        assert!(
            (ends[0] - expected_first_end).abs() < 1e-3,
            "first page duration must be proportional to char count: got {}, expected {expected_first_end}",
            ends[0]
        );

        // End-to-end Ruffle driver test: advances across pages over time and displays 100% of words.
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.dialog_subtitle = Some(("SynthScout".to_string(), normalized.clone()));
        state.dialog_subtitle_duration_sec = Some(total_dur);

        assert!(driver.tick(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.active_subtitle_page_count(), pages.len());
        assert_eq!(driver.active_subtitle_page_index(), Some(0));
        assert!(driver.has_active_subtitle_pagination());

        let mut seen_pages = Vec::new();
        let read_sub = |p: &mut RuffleMoviePlayer| -> String {
            match p.get_variable(handle, "__ow_sub_fg.text").unwrap() {
                AsValue::String(s) => s.trim_end_matches('\r').to_string(),
                other => panic!("expected String for __ow_sub_fg.text, got {other:?}"),
            }
        };
        seen_pages.push(read_sub(&mut player));
        assert_eq!(seen_pages[0], pages[0]);

        // Step in 0.25 s increments through the full 6.0 s caption duration.
        for _ in 0..24 {
            assert!(driver.tick(&mut player, &state, 0.25).unwrap());
            let cur = read_sub(&mut player);
            if seen_pages.last().map(String::as_str) != Some(cur.as_str()) {
                seen_pages.push(cur);
            }
        }

        assert_eq!(
            seen_pages, pages,
            "driver must display every paginated segment in order across caption duration"
        );
        assert_eq!(seen_pages.join(" "), normalized);
        assert_eq!(driver.active_subtitle_page_index(), Some(pages.len() - 1));
        assert!(
            !driver.has_active_subtitle_pagination(),
            "final page must clear active pagination flag so HUD returns to idle cadence"
        );

        // Once settled on final page, identical ticks diff-skip with 0 extra AVM1 calls.
        let calls_settled = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 0.25).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_settled);
    }

    #[test]
    fn l6_4_mission_tracker_disables_wordwrap_widens_field_and_preserves_right_anchor() {
        // Synthetic 1-frame SWF with an embedded synthetic `DefineFont3` (`SynthMono`, 100% invented
        // fixed-advance ASCII glyph metrics) and real `createTextField` children inside
        // `p1.MissionNotifications.Module1..6.inner` authored with narrow fixed width
        // (`_x = 180, _width = 108`, right edge `288`), `wordWrap = true`, `multiline = true`,
        // `autoSize = "none"` — verifying that `apply_mission_tracker` disables wrapping,
        // keeps 30-char and 36-char synthetic objectives on one single line without mid-word split,
        // preserves the right edge anchor, and widens `textbkgd._width` (AGENTS.md rule 9;
        // lane L6-4, AI-assisted (Antigravity / Gemini 4 Neon)).
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_NEW_OBJECT: u8 = 0x40;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        fn push_str(out: &mut Vec<u8>, s: &str) {
            out.push(OP_PUSH);
            let len = (1 + s.len() + 1) as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.push(0);
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }
        fn push_i32(out: &mut Vec<u8>, n: i32) {
            out.push(OP_PUSH);
            out.extend_from_slice(&5u16.to_le_bytes());
            out.push(7);
            out.extend_from_slice(&n.to_le_bytes());
        }
        fn push_bool(out: &mut Vec<u8>, b: bool) {
            out.push(OP_PUSH);
            out.extend_from_slice(&2u16.to_le_bytes());
            out.push(5);
            out.push(u8::from(b));
        }
        fn emit_path_get(out: &mut Vec<u8>, path: &[&str]) {
            push_str(out, path[0]);
            out.push(OP_GET_VAR);
            for seg in &path[1..] {
                push_str(out, seg);
                out.push(OP_GET_MEMBER);
            }
        }
        fn emit_create_clip(out: &mut Vec<u8>, parent: &[&str], name: &str, depth: i32) {
            push_i32(out, depth);
            push_str(out, name);
            push_i32(out, 2);
            emit_path_get(out, parent);
            push_str(out, "createEmptyMovieClip");
            out.push(OP_CALL_METHOD);
            out.push(OP_POP);
        }
        fn emit_attach_frame_recorder(out: &mut Vec<u8>, target: &[&str]) {
            let mut body = Vec::new();
            push_str(&mut body, "this");
            body.push(OP_GET_VAR);
            push_str(&mut body, "frame");
            push_str(&mut body, "f");
            body.push(OP_GET_VAR);
            body.push(OP_SET_MEMBER);
            body.push(OP_RETURN);

            emit_path_get(out, target);
            push_str(out, "gotoAndStop");
            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&1u16.to_le_bytes());
            hdr.extend_from_slice(b"f\0");
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
            out.push(OP_DEFINE_FUNCTION);
            out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            out.extend_from_slice(&hdr);
            out.extend_from_slice(&body);
            out.push(OP_SET_MEMBER);
        }

        let mut a = Vec::new();
        // _root.synthFmt = new TextFormat("$WillowBody", 16)
        emit_path_get(&mut a, &["_root"]);
        push_str(&mut a, "synthFmt");
        push_i32(&mut a, 16);
        push_str(&mut a, "$WillowBody");
        push_i32(&mut a, 2);
        push_str(&mut a, "TextFormat");
        a.push(OP_NEW_OBJECT);
        a.push(OP_SET_MEMBER);

        emit_create_clip(&mut a, &["_root"], "p1", 1);
        emit_create_clip(&mut a, &["_root", "p1"], "MissionNotifications", 1);

        for k in 1..=TRACKER_MODULE_COUNT {
            let m = format!("Module{k}");
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications"], &m, k as i32);
            emit_attach_frame_recorder(&mut a, &["_root", "p1", "MissionNotifications", &m]);
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications", &m], "inner", 1);
            emit_attach_frame_recorder(
                &mut a,
                &["_root", "p1", "MissionNotifications", &m, "inner"],
            );

            // Create a real narrow TextField `text` at x=180, w=108 (right edge=288) with
            // `embedFonts = true`, `wordWrap = true`, `multiline = true`, `autoSize = "none"`.
            push_i32(&mut a, 26);
            push_i32(&mut a, 108);
            push_i32(&mut a, 2);
            push_i32(&mut a, 180);
            push_i32(&mut a, 4);
            push_str(&mut a, "text");
            push_i32(&mut a, 6);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "createTextField");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            for (prop, val_bool) in [("embedFonts", true), ("wordWrap", true), ("multiline", true)] {
                emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
                push_str(&mut a, prop);
                push_bool(&mut a, val_bool);
                a.push(OP_SET_MEMBER);
            }
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "autoSize");
            push_str(&mut a, "none");
            a.push(OP_SET_MEMBER);

            // text.setNewTextFormat(_root.synthFmt)
            emit_path_get(&mut a, &["_root", "synthFmt"]);
            push_i32(&mut a, 1);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "setNewTextFormat");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            // Create `textbkgd` mock object with initial `_width = 120`.
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "textbkgd");
            push_i32(&mut a, 0);
            a.push(OP_INIT_OBJECT);
            a.push(OP_SET_MEMBER);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "textbkgd"]);
            push_str(&mut a, "_width");
            push_i32(&mut a, 120);
            a.push(OP_SET_MEMBER);
        }
        a.push(OP_END);

        let synth_glyphs: Vec<swf::Glyph> = (32u16..=126)
            .map(|code| swf::Glyph {
                shape_records: Vec::new(),
                code,
                advance: 12_000,
                bounds: Some(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::new(10_000),
                    y_min: Twips::new(-14_000),
                    y_max: Twips::new(2_000),
                }),
            })
            .collect();
        let synth_font = swf::Font {
            version: 3,
            id: 1,
            name: swf::SwfStr::from_utf8_str("$WillowBody"),
            language: swf::Language::Latin,
            layout: Some(swf::FontLayout {
                ascent: 16_384,
                descent: 4_096,
                leading: 2_048,
                kerning: Vec::new(),
            }),
            glyphs: synth_glyphs,
            flags: swf::FontFlag::HAS_LAYOUT | swf::FontFlag::HAS_WIDE_CODES,
        };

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DefineFont2(Box::new(synth_font)),
            Tag::ExportAssets(vec![swf::ExportedAsset {
                id: 1,
                name: swf::SwfStr::from_utf8_str("$WillowBody"),
            }]),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic mission tracker SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_num = |p: &mut RuffleMoviePlayer, path: &str| -> f64 {
            match p.get_variable(handle, path).unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // Sanity-check that the narrow 108px `wordWrap=true` TextField ACTUALLY wraps our 30-char
        // synthetic objective onto multiple lines before `apply_mission_tracker` runs.
        let obj_30 = "Activate relay breaker panel 7";
        assert_eq!(obj_30.chars().count(), 30);
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.text.text",
                AsValue::String(obj_30.to_string()),
            )
            .unwrap();
        let wrapped_scroll = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text.maxscroll");
        assert!(
            wrapped_scroll > 1.0,
            "narrow 108px wordWrap=true field must wrap 30-char string before fix (maxscroll={wrapped_scroll})"
        );

        // Measure single-line height with a short synthetic baseline first.
        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "Relay Calibration",
            vec![MissionTrackerLine::new("Ping", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        let short_line_h = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text.textHeight");
        assert!(short_line_h > 8.0, "embedded SynthMono font must report non-zero line height, got {short_line_h}");

        // Now apply a 30-char synthetic objective string and a 36-char synthetic objective string.
        let obj_36 = "Calibrate northern relay beacon core";
        assert_eq!(obj_36.chars().count(), 36);
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synthetic Relay Mission",
            vec![
                MissionTrackerLine::new(obj_30, false, false),
                MissionTrackerLine::new(obj_36, false, true),
            ],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        for (module, expected_text) in [("Module2", obj_30), ("Module3", obj_36)] {
            let text_base = format!("p1.MissionNotifications.{module}.inner.text");
            let bkgd_w = format!("p1.MissionNotifications.{module}.inner.textbkgd._width");

            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.wordWrap")).unwrap(),
                AsValue::Bool(false),
                "{module} must disable wordWrap"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.autoSize")).unwrap(),
                AsValue::String("right".to_string()),
                "{module} must anchor autoSize to right"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{text_base}.text")).unwrap(),
                AsValue::String(expected_text.to_string())
            );
            let maxscroll = read_num(&mut player, &format!("{text_base}.maxscroll"));
            assert_eq!(
                maxscroll, 1.0,
                "{module} ({expected_text:?}) must stay single-line (maxscroll=1, got {maxscroll})"
            );
            let th = read_num(&mut player, &format!("{text_base}.textHeight"));
            assert!(
                (th - short_line_h).abs() <= 2.0,
                "{module} ({expected_text:?}) wrapped onto extra lines: textHeight={th} vs 1-line={short_line_h}"
            );
            let tw = read_num(&mut player, &format!("{text_base}.textWidth"));
            let w = read_num(&mut player, &format!("{text_base}._width"));
            let x = read_num(&mut player, &format!("{text_base}._x"));
            assert!(
                tw > 108.0 && w >= tw,
                "{module} must widen beyond narrow 108px box to hold full textWidth={tw}, got _width={w}"
            );
            assert!(
                ((x + w) - 288.0).abs() <= 1.5,
                "{module} must preserve right anchor x+w=288.0 (got x={x}, w={w}, right={})",
                x + w
            );
            let bg = read_num(&mut player, &bkgd_w);
            assert!(
                (bg - (tw + 75.0)).abs() <= 1.0,
                "{module} textbkgd._width must widen to textWidth + 75 (got {bg}, expected {})",
                tw + 75.0
            );
        }
    }

    #[test]
    fn w5_3_sync_state_preserves_active_mission_fanfare_across_tracker_updates_and_restores_on_clear() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_story_hud_swf(false),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Frame 1: Start an `Accepted` mission fanfare alongside an initial mission tracker.
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC OP ONE",
            vec![MissionTrackerLine::new("Reach waypoint Alpha", false, false)],
        ));
        state.mission_fanfare = Some(MissionFanfareHudState {
            kind: MissionFanfareKind::Accepted,
            mission_title: "SYNTHETIC OP ONE".to_string(),
            detail_text: Some("Reach waypoint Alpha".to_string()),
            sequence_id: 10,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        // Clear `stopFrame` sentinel on Module1/Module2 so any accidental `apply_mission_tracker`
        // `"NoMovement"` clobber is immediately detected.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module1.stopFrame",
                AsValue::String("UNTOUCHED".to_string()),
            )
            .unwrap();
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.stopFrame",
                AsValue::String("UNTOUCHED".to_string()),
            )
            .unwrap();

        // Frame 2: Update `mission_tracker` WHILE `mission_fanfare` is still active.
        // Step 10 must NOT clobber `Module1..6` back to `"NoMovement"`.
        state.mission_tracker = Some(MissionTrackerState::new(
            "SYNTHETIC OP ONE",
            vec![
                MissionTrackerLine::new("Reach waypoint Alpha", true, false),
                MissionTrackerLine::new("Flip relay <B> & inspect", false, false),
            ],
        ));
        let calls_before_update = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            calls_before_update,
            "tracker update while fanfare is active must emit 0 AVM1 writes to MissionNotifications"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.playFrame")
                .unwrap(),
            AsValue::String("Reveal".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("UNTOUCHED".to_string()),
            "active fanfare Module1 must not be snapped to NoMovement"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.stopFrame")
                .unwrap(),
            AsValue::String("UNTOUCHED".to_string()),
            "active fanfare Module2 must not be snapped to NoMovement"
        );

        // Frame 3: Fanfare ends (`None`) -> immediately restores the LATEST updated tracker cleanly.
        state.mission_fanfare = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.inner._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("Complete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module3.inner.stopFrame")
                .unwrap(),
            AsValue::String("NotComplete".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module3.inner.text.htmlText")
                .unwrap(),
            AsValue::String(
                "<p align=\"right\"><font face=\"$WillowBody\" size=\"16\" color=\"#DFFBFF\">Flip relay &lt;B&gt; &amp; inspect</font></p>"
                    .to_string()
            )
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module4.stopFrame")
                .unwrap(),
            AsValue::String("Off".to_string())
        );

        // Steady frame -> 0 extra AVM1 calls.
        let calls_restored = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_restored);
    }

    #[test]
    fn w5_3_apply_mission_module_text_styles_all_labels_escapes_html_sets_visible_and_handles_scaled_turnin() {
        // Synthetic SWF with invented fixed-advance `$WillowBody` and `$WillowCompact` fonts,
        // real `createTextField` fields on `Module1..6.inner` (with `Module2` scaled to `140%`
        // `_xscale` to mirror `TurnIn` `EditText 148`), plus `inner._visible` initially `false`.
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        fn push_str(out: &mut Vec<u8>, s: &str) {
            out.push(OP_PUSH);
            let len = (1 + s.len() + 1) as u16;
            out.extend_from_slice(&len.to_le_bytes());
            out.push(0);
            out.extend_from_slice(s.as_bytes());
            out.push(0);
        }
        fn push_i32(out: &mut Vec<u8>, n: i32) {
            out.push(OP_PUSH);
            out.extend_from_slice(&5u16.to_le_bytes());
            out.push(7);
            out.extend_from_slice(&n.to_le_bytes());
        }
        fn push_bool(out: &mut Vec<u8>, b: bool) {
            out.push(OP_PUSH);
            out.extend_from_slice(&2u16.to_le_bytes());
            out.push(5);
            out.push(u8::from(b));
        }
        fn emit_path_get(out: &mut Vec<u8>, path: &[&str]) {
            push_str(out, path[0]);
            out.push(OP_GET_VAR);
            for seg in &path[1..] {
                push_str(out, seg);
                out.push(OP_GET_MEMBER);
            }
        }
        fn emit_create_clip(out: &mut Vec<u8>, parent: &[&str], name: &str, depth: i32) {
            push_i32(out, depth);
            push_str(out, name);
            push_i32(out, 2);
            emit_path_get(out, parent);
            push_str(out, "createEmptyMovieClip");
            out.push(OP_CALL_METHOD);
            out.push(OP_POP);
        }
        fn emit_attach_frame_recorder(out: &mut Vec<u8>, target: &[&str]) {
            let mut body = Vec::new();
            push_str(&mut body, "this");
            body.push(OP_GET_VAR);
            push_str(&mut body, "stopFrame");
            push_str(&mut body, "f");
            body.push(OP_GET_VAR);
            body.push(OP_SET_MEMBER);
            body.push(OP_RETURN);

            emit_path_get(out, target);
            push_str(out, "gotoAndStop");
            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&1u16.to_le_bytes());
            hdr.extend_from_slice(b"f\0");
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());
            out.push(OP_DEFINE_FUNCTION);
            out.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            out.extend_from_slice(&hdr);
            out.extend_from_slice(&body);
            out.push(OP_SET_MEMBER);
        }

        let mut a = Vec::new();
        emit_create_clip(&mut a, &["_root"], "p1", 1);
        emit_create_clip(&mut a, &["_root", "p1"], "MissionNotifications", 1);

        for k in 1..=TRACKER_MODULE_COUNT {
            let m = format!("Module{k}");
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications"], &m, k as i32);
            emit_attach_frame_recorder(&mut a, &["_root", "p1", "MissionNotifications", &m]);
            emit_create_clip(&mut a, &["_root", "p1", "MissionNotifications", &m], "inner", 1);
            emit_attach_frame_recorder(
                &mut a,
                &["_root", "p1", "MissionNotifications", &m, "inner"],
            );

            // Start with `inner._visible = false` (matching Sprite 159 Frame 1 `"Off"`).
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "_visible");
            push_bool(&mut a, false);
            a.push(OP_SET_MEMBER);

            // Create real embedded TextField `text` at x=80, w=208 (right edge=288).
            push_i32(&mut a, 32);
            push_i32(&mut a, 208);
            push_i32(&mut a, 2);
            push_i32(&mut a, 80);
            push_i32(&mut a, 4);
            push_str(&mut a, "text");
            push_i32(&mut a, 6);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "createTextField");
            a.push(OP_CALL_METHOD);
            a.push(OP_POP);

            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "text"]);
            push_str(&mut a, "embedFonts");
            push_bool(&mut a, true);
            a.push(OP_SET_MEMBER);

            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner"]);
            push_str(&mut a, "textbkgd");
            push_i32(&mut a, 0);
            a.push(OP_INIT_OBJECT);
            a.push(OP_SET_MEMBER);
            emit_path_get(&mut a, &["_root", "p1", "MissionNotifications", &m, "inner", "textbkgd"]);
            push_str(&mut a, "_width");
            push_i32(&mut a, 100);
            a.push(OP_SET_MEMBER);
        }
        a.push(OP_END);

        let make_synth_font = |id: u16, name: &'static str| -> swf::Font<'static> {
            let glyphs: Vec<swf::Glyph> = (32u16..=126)
                .map(|code| swf::Glyph {
                    shape_records: Vec::new(),
                    code,
                    advance: 11_000,
                    bounds: Some(Rectangle {
                        x_min: Twips::ZERO,
                        x_max: Twips::new(9_500),
                        y_min: Twips::new(-14_000),
                        y_max: Twips::new(2_000),
                    }),
                })
                .collect();
            swf::Font {
                version: 3,
                id,
                name: swf::SwfStr::from_utf8_str(name),
                language: swf::Language::Latin,
                layout: Some(swf::FontLayout {
                    ascent: 16_384,
                    descent: 4_096,
                    leading: 2_048,
                    kerning: Vec::new(),
                }),
                glyphs,
                flags: swf::FontFlag::HAS_LAYOUT | swf::FontFlag::HAS_WIDE_CODES,
            }
        };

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
            num_frames: 1,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DefineFont2(Box::new(make_synth_font(1, "$WillowBody"))),
            Tag::DefineFont2(Box::new(make_synth_font(2, "$WillowCompact"))),
            Tag::ExportAssets(vec![
                swf::ExportedAsset {
                    id: 1,
                    name: swf::SwfStr::from_utf8_str("$WillowBody"),
                },
                swf::ExportedAsset {
                    id: 2,
                    name: swf::SwfStr::from_utf8_str("$WillowCompact"),
                },
            ]),
            Tag::DoAction(&a),
            Tag::ShowFrame,
        ];
        let mut swf_bytes = Vec::new();
        swf::write_swf(&header, &tags, &mut swf_bytes).expect("synthetic mission style SWF");

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", swf_bytes))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let read_num = |p: &mut RuffleMoviePlayer, path: &str| -> f64 {
            match p.get_variable(handle, path).unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected Number at {path}, got {other:?}"),
            }
        };

        // 1. Check `MissionName`, `NotComplete`, `Complete`, and `Optional` labels with HTML
        //    escaping, synchronous `inner._visible = true`, and exact Sprite 158 styling.
        let mut state = Bl2HudState::default();
        state.mission_tracker = Some(MissionTrackerState::new(
            "OP <ALPHA> & \"ZERO\"",
            vec![
                MissionTrackerLine::new("Open <hatch> & secure", false, false),
                MissionTrackerLine::new("Locate beacon <1>", true, false),
                MissionTrackerLine::new("Scan optional node & log", false, true),
            ],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let expected_rows = [
            (
                "Module1",
                "MissionName",
                "$WillowBody",
                "16",
                "#8BE3F0",
                "OP &lt;ALPHA&gt; &amp; &quot;ZERO&quot;",
            ),
            (
                "Module2",
                "NotComplete",
                "$WillowBody",
                "16",
                "#DFFBFF",
                "Open &lt;hatch&gt; &amp; secure",
            ),
            (
                "Module3",
                "Complete",
                "$WillowBody",
                "16",
                "#DFFBFF",
                "Locate beacon &lt;1&gt;",
            ),
            (
                "Module4",
                "Optional",
                "$WillowBody",
                "16",
                "#B0F5FF",
                "Scan optional node &amp; log",
            ),
        ];
        for (module, expected_frame, font, size, color, escaped_body) in expected_rows {
            let inner = format!("p1.MissionNotifications.{module}.inner");
            assert_eq!(
                player.get_variable(handle, &format!("{inner}._visible")).unwrap(),
                AsValue::Bool(true),
                "{module}.inner._visible must be set synchronously to true"
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.stopFrame")).unwrap(),
                AsValue::String(expected_frame.to_string())
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.text.html")).unwrap(),
                AsValue::Bool(true)
            );
            assert_eq!(
                player.get_variable(handle, &format!("{inner}.text.autoSize")).unwrap(),
                AsValue::String("right".to_string())
            );
            let html = match player
                .get_variable(handle, &format!("{inner}.text.htmlText"))
                .unwrap()
            {
                AsValue::String(s) => s,
                other => panic!("expected htmlText String at {inner}, got {other:?}"),
            };
            let expected_font_upper = font.to_ascii_uppercase();
            assert!(
                html.to_ascii_uppercase().contains(&format!("FACE=\"{expected_font_upper}\""))
                    && html.contains(&format!("SIZE=\"{size}\""))
                    && html.to_ascii_uppercase().contains(&format!("COLOR=\"{color}\""))
                    && html.to_ascii_uppercase().contains("ALIGN=\"RIGHT\"")
                    && html.contains(escaped_body),
                "{module} ({expected_frame}) htmlText mismatch: {html:?}"
            );
        }

        // 2. Check `TurnIn` at `_xscale = 140%` (mirroring `EditText 148` in `Sprite 158`):
        //    right edge must stay anchored, `_width` must hold `(textWidth + 4) * 1.4` without
        //    clipping, `$WillowCompact` 21 px `#00FF00` must be applied, and a simulated
        //    `Sprite 158` `DoAction` collapse of `textbkgd._width` must be restored on next tick.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.text._xscale",
                AsValue::Number(140.0),
            )
            .unwrap();
        let right_before = read_num(&mut player, "p1.MissionNotifications.Module2.inner.text._x")
            + read_num(
                &mut player,
                "p1.MissionNotifications.Module2.inner.text._width",
            );

        let mut turn_in_tracker = MissionTrackerState::new("OP <ALPHA> & \"ZERO\"", Vec::new());
        turn_in_tracker.turn_in = true;
        turn_in_tracker.turn_in_label = Some("TURN IN & COLLECT!".to_string());
        state.mission_tracker = Some(turn_in_tracker);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
                .unwrap(),
            AsValue::String("TurnIn".to_string())
        );
        let turn_in_html = match player
            .get_variable(handle, "p1.MissionNotifications.Module2.inner.text.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected TurnIn htmlText String, got {other:?}"),
        };
        assert!(
            turn_in_html
                .to_ascii_uppercase()
                .contains("FACE=\"$WILLOWCOMPACT\"")
                && turn_in_html.contains("SIZE=\"21\"")
                && turn_in_html.to_ascii_uppercase().contains("COLOR=\"#00FF00\"")
                && turn_in_html.to_ascii_uppercase().contains("ALIGN=\"RIGHT\"")
                && turn_in_html.contains("TURN IN &amp; COLLECT!"),
            "TurnIn htmlText mismatch: {turn_in_html:?}"
        );
        let turn_tw = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text.textWidth",
        );
        let turn_w = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text._width",
        );
        let turn_x = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.text._x",
        );
        let turn_bg = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.textbkgd._width",
        );
        assert!(
            turn_tw > 50.0 && turn_w >= (turn_tw + 2.0) * 1.4,
            "scaled 140% TurnIn _width={turn_w} must hold (textWidth={turn_tw} + 2) * 1.4"
        );
        assert!(
            ((turn_x + turn_w) - right_before).abs() <= 1.5,
            "scaled 140% TurnIn must preserve right anchor {right_before} (got x={turn_x}, w={turn_w}, right={})",
            turn_x + turn_w
        );
        assert!(
            (turn_bg - (turn_tw * 1.4 + 75.0)).abs() <= 1.0,
            "scaled 140% TurnIn textbkgd._width must cover textWidth * 1.4 + 75 (got {turn_bg}, expected {})",
            turn_tw * 1.4 + 75.0
        );

        // Simulate `Sprite 158`'s queued `DoAction` (`textbkgd._width = text.textWidth + 75`)
        // collapsing the background behind the 140%-scaled `TurnIn` text before the next tick.
        player
            .set_variable(
                handle,
                "p1.MissionNotifications.Module2.inner.textbkgd._width",
                AsValue::Number(turn_tw + 75.0),
            )
            .unwrap();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        let restored_bg = read_num(
            &mut player,
            "p1.MissionNotifications.Module2.inner.textbkgd._width",
        );
        assert!(
            (restored_bg - (turn_tw * 1.4 + 75.0)).abs() <= 1.0,
            "post-advance reconcile must restore collapsed TurnIn textbkgd._width (got {restored_bg}, expected {})",
            turn_tw * 1.4 + 75.0
        );
    }

    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk, WillowGame.upk)"]
    fn real_bl2_hud_willowbody_size22_65_char_sentence_fits_single_line_and_clears_p1_init() {
        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .unwrap_or_else(|| {
                PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
            });
        let cooked = ow_core::install::cooked_or_join(&root)
            .expect("Borderlands 2 CookedPCConsole must exist");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");
        let mut player = RuffleMoviePlayer::new_headless();
        player.register_virtual_assets(bundle.virtual_assets).unwrap();
        let handle = player
            .load(&MovieDescriptor::new("UI_HUD/HUD.swf", bundle.hud_swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut state = Bl2HudState::default();
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted());

        let line_65 = "This synthetic opening caption checks sixty five full characters!";
        state.dialog_subtitle = Some(("SynthGuide".to_string(), line_65.to_string()));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        let tw = match player.get_variable(handle, "__ow_sub_fg.textWidth").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textWidth, got {other:?}"),
        };
        let th = match player.get_variable(handle, "__ow_sub_fg.textHeight").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textHeight, got {other:?}"),
        };
        let x0 = 640.0 - tw * 0.5;
        let x1 = 640.0 + tw * 0.5;
        let y0 = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _y, got {other:?}"),
        };
        let y1 = y0 + th;
        assert!(
            x0 >= 270.0 && x1 <= 1010.0,
            "real $WillowBody 65-char line ({x0}..{x1}, tw={tw}) must fit inside x 270..1010"
        );
        assert!(
            th <= 32.0 && y0 >= 530.0 && y1 <= 570.0,
            "real $WillowBody 65-char line must render on 1 single line inside y 530..570 (th={th}, y={y0}..{y1})"
        );
    }

    /// Real-install 1280x720 GPU proof for Phase 1A calibrated unbolded `$WillowBody` subtitles.
    ///
    /// Renders a 92-character synthetic subtitle over a Glacial-blue sky backdrop via real
    /// `UI_HUD/HUD.swf` + `UiCompositor`, saves `local/scratch/phase1a_subtitle_proof.png`, and
    /// verifies 1-line fit (`textHeight <= 32 px`), white glyph height (`~20..=25 px`), crisp
    /// jet-black outline, and zero horizontal/vertical clipping against `ref_angel_live.png`.
    ///
    /// Run with:
    /// `cargo test -p ow-host --release --lib hud_movie::tests::phase1a_real_bl2_hud_92_char_subtitle_gpu_proof -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk) + wgpu adapter"]
    fn phase1a_real_bl2_hud_92_char_subtitle_gpu_proof() {
        use crate::executor::block_on;
        use crate::ui::{Hud3dWarp, UiCompositor, UiScaleMode};
        use ow_ui::movie::MovieDescriptor;
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
        let cooked = ow_core::install::cooked_or_join(&root).expect("BL2 CookedPCConsole");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("GPU adapter required");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("phase1a subtitle proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("wgpu device required");

        let (w, h) = (1280u32, 720u32);
        let (rw, rh) = (w * 2, h * 2);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (rw, rh),
        )
        .expect("new_wgpu");

        let (lifted_hud_swf, _) = crate::ui::lift_swf_small_dark_glow_filters(
            &bundle.hud_swf,
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX,
        )
        .expect("lift_swf_small_dark_glow_filters");
        let desc = MovieDescriptor::new("UI_HUD/HUD.swf", lifted_hud_swf);
        let handle = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets)
            .expect("load real HUD.swf");
        let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_gpu_hud_warp(true);
        driver.set_use_screen_space_vog_overlay(true);

        // Synthetic 92-character caption (`AGENTS.md` Rule 9: zero verbatim game dialogue).
        let line_92 = "Signal relay calibrated cleanly -- stay along the frozen ridge path and I will guide you now";
        assert_eq!(line_92.chars().count(), 92, "synthetic test caption must be exactly 92 chars");

        let mut state = Bl2HudState::default();
        state.health = 10.0;
        state.max_health = 80.0;
        state.shield = None;
        state.max_shield = None;
        state.level = 1;
        state.xp_fraction = 0.0;
        state.weapon_out = false;
        state.dialog_subtitle = Some(("Guide".to_string(), line_92.to_string()));

        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &state, 1.0 / 30.0).expect("HUD tick");
        }

        let tw = match player.get_variable(handle, "__ow_sub_fg.textWidth").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textWidth, got {other:?}"),
        };
        let th = match player.get_variable(handle, "__ow_sub_fg.textHeight").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number textHeight, got {other:?}"),
        };
        let fg_x = match player.get_variable(handle, "__ow_sub_fg._x").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _x, got {other:?}"),
        };
        let fg_y = match player.get_variable(handle, "__ow_sub_fg._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number _y, got {other:?}"),
        };
        let max_scroll = match player.get_variable(handle, "__ow_sub_fg.maxscroll").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number maxscroll, got {other:?}"),
        };
        let fg_html = match player.get_variable(handle, "__ow_sub_fg.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected String htmlText, got {other:?}"),
        };
        assert!(!fg_html.to_ascii_lowercase().contains("<b>"), "subtitle must be unbolded: {fg_html:?}");

        let hud_view = player
            .render_to_texture_view(handle)
            .expect("render HUD.swf to texture");

        // Composite onto Glacial-blue sky backdrop matching `ref_angel_live.png` brightness.
        let fmt = wgpu::TextureFormat::Rgba8UnormSrgb;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("phase1a subtitle proof target"),
            size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: fmt,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[wgpu::TextureFormat::Rgba8Unorm],
        });
        let view = tex.create_view(&Default::default());
        let mut comp = UiCompositor::new(&device, fmt);
        let warp = Hud3dWarp::default_bl2_gameplay();
        let _ = comp.update_hud_warp_uniform(&queue, &warp);
        let warp_bg = comp.create_hud_warp_bind_group(&device, &hud_view);

        let mut enc = device.create_command_encoder(&Default::default());
        drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("clear glacial sky bg"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: 0.14, g: 0.30, b: 0.62, a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        }));
        comp.encode_hud_warp_bind_group(&mut enc, &view, &warp_bg);

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (w * 4).div_ceil(align) * align;
        let rb = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("phase1a subtitle readback"),
            size: u64::from(padded) * u64::from(h),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        enc.copy_texture_to_buffer(
            tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &rb,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        queue.submit([enc.finish()]);
        let slice = rb.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = device.poll(wgpu::PollType::wait_indefinitely());
        rx.recv().unwrap().unwrap();
        let mapped = slice.get_mapped_range().unwrap();
        let mut rgba = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let src_off = (y * padded) as usize;
            let dst_off = (y * w * 4) as usize;
            rgba[dst_off..dst_off + (w * 4) as usize]
                .copy_from_slice(&mapped[src_off..src_off + (w * 4) as usize]);
        }
        drop(mapped);
        rb.unmap();

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        let out_path = repo_root.join("local").join("scratch").join("phase1a_subtitle_proof.png");
        let _ = std::fs::create_dir_all(out_path.parent().unwrap());
        let png = ow_assets::png::encode(w, h, &rgba).expect("encode proof PNG");
        std::fs::write(&out_path, png).expect("write phase1a_subtitle_proof.png");

        // Measure exact rendered white glyph & jet-black outline bounds inside the subtitle band.
        let mut white_x0 = w;
        let mut white_x1 = 0u32;
        let mut white_y0 = h;
        let mut white_y1 = 0u32;
        let mut black_x0 = w;
        let mut black_x1 = 0u32;
        let mut black_y0 = h;
        let mut black_y1 = 0u32;
        let mut min_outline_luma = 255u8;
        for y in 500..615 {
            for x in 40..1240 {
                let idx = ((y * w + x) * 4) as usize;
                let (r, g, b) = (rgba[idx], rgba[idx + 1], rgba[idx + 2]);
                if r > 220 && g > 220 && b > 220 {
                    white_x0 = white_x0.min(x);
                    white_x1 = white_x1.max(x);
                    white_y0 = white_y0.min(y);
                    white_y1 = white_y1.max(y);
                }
                if r < 25 && g < 25 && b < 25 {
                    black_x0 = black_x0.min(x);
                    black_x1 = black_x1.max(x);
                    black_y0 = black_y0.min(y);
                    black_y1 = black_y1.max(y);
                    min_outline_luma = min_outline_luma.min(r.max(g).max(b));
                }
            }
        }
        let white_w = white_x1.saturating_sub(white_x0) + 1;
        let white_h = white_y1.saturating_sub(white_y0) + 1;
        let black_w = black_x1.saturating_sub(black_x0) + 1;
        let black_h = black_y1.saturating_sub(black_y0) + 1;
        eprintln!(
            "PHASE1A SUBTITLE GPU PROOF: saved={} | font_size={} | _x={} _y={} textWidth={} textHeight={} maxscroll={}",
            out_path.display(),
            SUBTITLE_FONT_SIZE_PX,
            fg_x,
            fg_y,
            tw,
            th,
            max_scroll,
        );
        eprintln!(
            "  WHITE glyphs: x={}..{} (w={} px), y={}..{} (h={} px)",
            white_x0, white_x1, white_w, white_y0, white_y1, white_h
        );
        eprintln!(
            "  BLACK outline: x={}..{} (w={} px), y={}..{} (h={} px), min_luma={}",
            black_x0, black_x1, black_w, black_y0, black_y1, black_h, min_outline_luma
        );

        assert!(th > 0.0 && th <= 32.0, "92-char subtitle must fit on 1 single line (textHeight={th} > 32)");
        assert_eq!(max_scroll, 1.0, "subtitle must not scroll/clip (maxscroll={max_scroll})");
        assert!(
            (18..=27).contains(&white_h),
            "white glyph pixel height must match ref_angel_live.png (~20..25 px), got {white_h} px (y={white_y0}..{white_y1})"
        );
        assert!(
            white_x0 >= 80 && white_x1 <= 1200 && white_w >= 700,
            "92-char subtitle must sit cleanly centered without horizontal clipping (x={white_x0}..{white_x1}, w={white_w})"
        );
        assert!(
            min_outline_luma <= 8 && black_y0 < white_y0 && black_y1 > white_y1,
            "crisp jet-black outline must wrap top and bottom of white glyphs (black y={black_y0}..{black_y1}, white y={white_y0}..{white_y1}, min_luma={min_outline_luma})"
        );
    }
}

#[cfg(test)]
mod l7_4_waypoint_and_reload_tests {
    use super::*;
    use ow_ui::movie::MovieDescriptor;
    use ruffle_core::swf::{
        self, Compression, EditText, ExportedAsset, FileAttributes, Fixed8, FrameLabel, Header,
        PlaceObject, PlaceObjectAction, Rectangle, Sprite, SwfStr, Tag, Twips,
    };

    fn place_named(id: u16, depth: u16, name: &'static str) -> Tag<'static> {
        Tag::PlaceObject(Box::new(PlaceObject {
            version: 2,
            action: PlaceObjectAction::Place(id),
            depth,
            matrix: None,
            color_transform: None,
            ratio: None,
            name: Some(SwfStr::from_utf8_str(name)),
            clip_depth: None,
            class_name: None,
            filters: None,
            background_color: None,
            blend_mode: None,
            clip_actions: None,
            has_image: false,
            is_bitmap_cached: None,
            is_visible: None,
            amf_data: None,
        }))
    }

    fn build_synthetic_waypoint_and_reload_swf() -> Vec<u8> {
        let leaf_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let objective_sprite = Tag::DefineSprite(Sprite {
            id: 2,
            num_frames: 1,
            tags: vec![place_named(1, 1, "optional"), Tag::ShowFrame],
        });
        let objective_clip_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 1,
            tags: vec![
                place_named(2, 1, "objective"),
                place_named(1, 2, "above"),
                place_named(1, 3, "below"),
                place_named(1, 4, "edgeArrow"),
                Tag::ShowFrame,
            ],
        });
        let reload_desc_edit_text = Tag::DefineEditText(Box::new(
            EditText::new()
                .with_id(4)
                .with_bounds(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::from_pixels(260.0),
                    y_min: Twips::ZERO,
                    y_max: Twips::from_pixels(28.0),
                })
                .with_initial_text(Some(SwfStr::from_utf8_str("$<StringAliasMap:SynthReload>")))
                .with_is_read_only(true)
                .with_is_selectable(false),
        ));
        let reload_sprite = Tag::DefineSprite(Sprite {
            id: 5,
            num_frames: 4,
            tags: vec![
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("reload"),
                    is_anchor: false,
                }),
                place_named(4, 1, "desc"),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("depleted"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("empty"),
                    is_anchor: false,
                }),
                Tag::ShowFrame,
            ],
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 6,
            num_frames: 1,
            tags: vec![place_named(5, 1, "reload"), Tag::ShowFrame],
        });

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
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            leaf_sprite,
            objective_sprite,
            objective_clip_sprite,
            Tag::ExportAssets(vec![ExportedAsset {
                id: 3,
                name: SwfStr::from_utf8_str(HUD_WORLD_WAYPOINT_SYMBOL),
            }]),
            reload_desc_edit_text,
            reload_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            place_named(6, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic waypoint/reload SWF");
        out
    }

    #[test]
    fn world_waypoint_objective_clip_attaches_drives_children_clamps_scale_and_hides_cleanly() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_waypoint_and_reload_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(driver.is_booted());

        // Idle default (`world_waypoint: None`): repeat sync emits 0 AVM1 calls.
        let calls_idle = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_idle);

        // 1. On-screen optional objective above player with oversized scale (clamps to 0.70 -> 70%).
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 712.5,
            screen_y: 288.0,
            on_screen: true,
            edge_angle_deg: 0.0,
            elevation_sign: 1,
            is_optional: true,
            scale: 1.25,
        });
        driver.sync_state(&mut player, &state).unwrap();

        let obj = "WorldSpaceClip.SubPanel.ow_obj0";
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._name")).unwrap(),
            AsValue::String("ow_obj0".to_string())
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._x")).unwrap(),
            AsValue::Number(712.5)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._y")).unwrap(),
            AsValue::Number(288.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._xscale")).unwrap(),
            AsValue::Number(70.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._yscale")).unwrap(),
            AsValue::Number(70.0)
        );
        assert_eq!(
            player
                .get_variable(handle, &format!("{obj}.objective.optional._visible"))
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.above._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.below._visible")).unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // Repeat identical waypoint emits 0 AVM1 calls.
        let calls_after_on = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_after_on);

        // 2. Off-screen primary objective below player with undersized scale (clamps to 0.35 -> 35%)
        //    and rotated edgeArrow.
        state.world_waypoint = Some(WorldWaypointHudState {
            screen_x: 1232.0,
            screen_y: 410.0,
            on_screen: false,
            edge_angle_deg: 45.0,
            elevation_sign: -1,
            is_optional: false,
            scale: 0.10,
        });
        driver.sync_state(&mut player, &state).unwrap();

        assert_eq!(
            player.get_variable(handle, &format!("{obj}._xscale")).unwrap(),
            AsValue::Number(35.0)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._yscale")).unwrap(),
            AsValue::Number(35.0)
        );
        assert_eq!(
            player
                .get_variable(handle, &format!("{obj}.objective.optional._visible"))
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.above._visible")).unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.below._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._visible")).unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, &format!("{obj}.edgeArrow._rotation")).unwrap(),
            AsValue::Number(45.0)
        );

        // 3. Pre-ECHO (`hud_booted == false`) hides cleanly.
        state.hud_booted = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // 4. Boss intro card hides cleanly even while booted with `world_waypoint = Some`.
        state.hud_booted = true;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(true)
        );
        state.boss_intro_card = Some(BossIntroCardView {
            boss_id: "synth_boss".to_string(),
            title: "SYNTH BOSS".to_string(),
            tagline: String::new(),
            theme: BossIntroCardTheme::ArcticBeast,
            progress: 0.4,
            freeze_alpha: 1.0,
        });
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );

        // 5. Clearing boss intro + clearing waypoint keeps it hidden.
        state.boss_intro_card = None;
        state.world_waypoint = None;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, &format!("{obj}._visible")).unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn reload_prompt_transitions_frames_overwrites_desc_and_parses_synthetic_int() {
        // Synthetic `.int` parsing & `<StringAliasMap:...>` expansion check.
        let int = IntFile::parse_str(
            "[ToolTips]\nToolTipsKB_Reload=\"$<StringAliasMap:Action.Reload> SYNTH RELOAD\"\nToolTipsKB_OutOfAmmo=\"SYNTH DEPLETED\"\n",
        );
        let parsed = HudReloadPromptStrings::from_int_file(&int);
        assert_eq!(parsed.reload, "[R] SYNTH RELOAD");
        assert_eq!(parsed.out_of_ammo, "SYNTH DEPLETED");

        let empty_int = IntFile::parse_str("[Other]\nKey=Value\n");
        let defaults = HudReloadPromptStrings::from_int_file(&empty_int);
        assert_eq!(defaults.reload, HUD_RELOAD_FALLBACK_TEXT);
        assert_eq!(defaults.out_of_ammo, HUD_OUT_OF_AMMO_FALLBACK_TEXT);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_waypoint_and_reload_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 12;
        state.ammo_in_clip = 12;
        state.ammo_reserve = Some(100);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Full clip -> `"none"` (frame 1), hidden.
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Above 25% (`4 / 12 = 33.3%`) -> still `"none"`.
        state.ammo_in_clip = 4;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // At 25% (`3 / 12`) with reserve > 0 -> `"reload"` (frame 2), overwrites unresolved alias!
        state.ammo_in_clip = 3;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String(HUD_RELOAD_FALLBACK_TEXT.to_string())
        );

        // Steady-state diff-gate emits 0 extra AVM1 calls.
        let calls_steady = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(driver.avm_calls_total(), calls_steady);

        // Actively reloading suppresses `p1.reload` back to `"none"`.
        state.reloading = true;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Empty clip + zero reserve -> `"empty"` (frame 4) + `"OUT OF AMMO"`.
        state.reloading = false;
        state.ammo_in_clip = 0;
        state.ammo_reserve = Some(0);
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(4.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string())
        );

        // Custom localized strings apply cleanly.
        driver.set_reload_prompt_strings(parsed);
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc.text").unwrap(),
            AsValue::String("SYNTH DEPLETED".to_string())
        );

        // Pre-ECHO (`!hud_booted`) and `!weapon_out` suppress `p1.reload` cleanly.
        state.hud_booted = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );

        state.hud_booted = true;
        state.weapon_out = false;
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );
    }

    /// Minimal AVM1 bytecode helper emitting `stop()`, optional `desc = <alias_str>`, and optional
    /// `reload._visible = <vis>` for synthetic `p1.reload` queued-`DoAction` tests.
    fn build_synthetic_reload_frame_action(
        assign_desc: Option<&str>,
        reload_visible: Option<bool>,
    ) -> Vec<u8> {
        fn push_action_push(out: &mut Vec<u8>, payload: &[u8]) {
            out.push(0x96); // ActionPush
            let len = u16::try_from(payload.len()).expect("push payload fits u16");
            out.extend_from_slice(&len.to_le_bytes());
            out.extend_from_slice(payload);
        }
        let mut a = vec![0x07]; // ActionStop
        if let Some(val) = assign_desc {
            let mut p = Vec::new();
            p.push(0x00); // String
            p.extend_from_slice(b"desc\0");
            p.push(0x00); // String
            p.extend_from_slice(val.as_bytes());
            p.push(0x00);
            push_action_push(&mut a, &p);
            a.push(0x1d); // ActionSetVariable
        }
        if let Some(vis) = reload_visible {
            let mut p1 = Vec::new();
            p1.push(0x00);
            p1.extend_from_slice(b"reload\0");
            push_action_push(&mut a, &p1);
            a.push(0x1c); // ActionGetVariable
            let mut p2 = Vec::new();
            p2.push(0x00);
            p2.extend_from_slice(b"_visible\0");
            p2.push(0x05); // Boolean
            p2.push(u8::from(vis));
            push_action_push(&mut a, &p2);
            a.push(0x4f); // ActionSetMember
        }
        a.push(0x00); // End
        a
    }

    /// Synthetic SWF mirroring `p1.reload`'s variable-bound HTML `EditText` (`var_name = "desc"`)
    /// and queued `DoAction`s on Frames 2–4 that overwrite `desc` with `$<StringAliasMap:...>` on
    /// the next Ruffle `advance()` tick after `gotoAndStop(label)`.
    fn build_synthetic_reload_doaction_swf() -> Vec<u8> {
        use swf::{
            Compression, EditText, FileAttributes, Fixed8, FrameLabel, Header, PlaceObject,
            PlaceObjectAction, Rectangle, RemoveObject, Sprite, SwfStr, Tag, Twips,
        };
        let place_named = |id: u16, depth: u16, name: &'static str| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: Some(SwfStr::from_utf8_str(name)),
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };
        let place_unnamed = |id: u16, depth: u16| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: None,
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };

        let f1_act = build_synthetic_reload_frame_action(None, Some(false));
        let f2_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_reload>"), Some(true));
        let f3_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_depleted>"), None);
        let f4_act =
            build_synthetic_reload_frame_action(Some("$<StringAliasMap:synth_tip_empty>"), None);

        let keycap_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let var_bound_html_desc = Tag::DefineEditText(Box::new(
            EditText::new()
                .with_id(2)
                .with_bounds(Rectangle {
                    x_min: Twips::ZERO,
                    x_max: Twips::from_pixels(260.0),
                    y_min: Twips::ZERO,
                    y_max: Twips::from_pixels(28.0),
                })
                .with_variable_name(SwfStr::from_utf8_str("desc"))
                .with_initial_text(Some(SwfStr::from_utf8_str("<p align=\"left\"></p>")))
                .with_is_html(true)
                .with_is_read_only(true)
                .with_is_selectable(false),
        ));
        let reload_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 4,
            tags: vec![
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f1_act),
                place_named(1, 1, "reload"),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("reload"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f2_act),
                place_unnamed(2, 3),
                Tag::ShowFrame,
                Tag::RemoveObject(RemoveObject {
                    depth: 1,
                    character_id: None,
                }),
                Tag::RemoveObject(RemoveObject {
                    depth: 3,
                    character_id: None,
                }),
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("depleted"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f3_act),
                place_unnamed(2, 2),
                Tag::ShowFrame,
                Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("empty"),
                    is_anchor: false,
                }),
                Tag::DoAction(&f4_act),
                Tag::ShowFrame,
            ],
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 4,
            num_frames: 1,
            tags: vec![place_named(3, 1, "reload"), Tag::ShowFrame],
        });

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
        let root_stop: [u8; 2] = [0x07, 0x00]; // ActionStop + End
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            keycap_sprite,
            var_bound_html_desc,
            reload_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::DoAction(&root_stop),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            Tag::DoAction(&root_stop),
            place_named(4, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic reload DoAction SWF");
        out
    }

    #[test]
    fn reload_prompt_recovers_after_queued_doaction_overwrites_desc_on_next_tick() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_reload_doaction_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 12;
        state.ammo_in_clip = 12;
        state.ammo_reserve = Some(192);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Enter low-ammo (`1 / 192` -> `"reload"` Frame 2). On the transition tick AND across
        // subsequent `advance()` ticks where Frame 2's queued `DoAction` writes
        // `"$<StringAliasMap:synth_tip_reload>"`, `p1.reload.desc` must remain `"[R] RELOAD"`
        // (never `"$"` or `"$<..."`) and `p1.reload.reload._visible` must stay `true`.
        state.ammo_in_clip = 1;
        for step in 0..6 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            assert_eq!(
                player.get_variable(handle, "p1.reload._currentframe").unwrap(),
                AsValue::Number(2.0),
                "step {step}: p1.reload must stay on frame 2"
            );
            assert_eq!(
                player.get_variable(handle, "p1.reload._visible").unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.reload must stay visible"
            );
            assert_eq!(
                player
                    .get_variable(handle, "p1.reload.reload._visible")
                    .unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.reload.reload keycap clip must stay visible"
            );
            let desc_val = player.get_variable(handle, "p1.reload.desc").unwrap();
            assert_eq!(
                desc_val,
                AsValue::String(HUD_RELOAD_FALLBACK_TEXT.to_string()),
                "step {step}: queued DoAction must not leave '$' or '$<...>' in p1.reload.desc"
            );
        }

        // Transition to `"empty"` (Frame 4) and advance multiple ticks: Frame 4's queued DoAction
        // must likewise never leave `$<StringAliasMap:...>` in `p1.reload.desc`.
        state.ammo_in_clip = 0;
        state.ammo_reserve = Some(0);
        for step in 0..6 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            assert_eq!(
                player.get_variable(handle, "p1.reload._currentframe").unwrap(),
                AsValue::Number(4.0)
            );
            assert_eq!(
                player.get_variable(handle, "p1.reload.desc").unwrap(),
                AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string()),
                "step {step}: empty prompt must keep clean OUT OF AMMO text"
            );
        }

        // Even after the initial reapply window elapses, a late overwrite back to `"$<...>"`
        // must be detected and repaired on the next tick.
        player
            .set_variable(
                handle,
                "p1.reload.desc",
                AsValue::String("$<StringAliasMap:synth_late>".to_string()),
            )
            .unwrap();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc").unwrap(),
            AsValue::String(HUD_OUT_OF_AMMO_FALLBACK_TEXT.to_string())
        );

        // Returning to `"none"` hides `p1.reload`, clears `p1.reload.desc`, and emits 0 extra
        // AVM1 calls on subsequent idle ticks.
        state.reloading = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.reload._currentframe").unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.reload.desc").unwrap(),
            AsValue::String(String::new())
        );
        let calls_idle = driver.avm_calls_total();
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_idle);
    }

    /// Synthetic multi-frame `p1.init` SWF matching the 1-based `"weapon"` frame span
    /// (`F1: "none"`, `F370: "weapon"`, `F435..F448`: synthetic `flyInMarker` representing raw
    /// `DefineShape 892`, `F476`: end stop) plus `p1.bullets`.
    fn build_synthetic_p1_init_weapon_timeline_swf() -> Vec<u8> {
        use swf::{
            Compression, FileAttributes, Fixed8, FrameLabel, Header, PlaceObject,
            PlaceObjectAction, Rectangle, RemoveObject, Sprite, SwfStr, Tag, Twips,
        };
        let place_named = |id: u16, depth: u16, name: &'static str| -> Tag<'static> {
            Tag::PlaceObject(Box::new(PlaceObject {
                version: 2,
                action: PlaceObjectAction::Place(id),
                depth,
                matrix: None,
                color_transform: None,
                ratio: None,
                name: Some(SwfStr::from_utf8_str(name)),
                clip_depth: None,
                class_name: None,
                filters: None,
                background_color: None,
                blend_mode: None,
                clip_actions: None,
                has_image: false,
                is_bitmap_cached: None,
                is_visible: None,
                amf_data: None,
            }))
        };
        let stop_action: [u8; 2] = [0x07, 0x00]; // ActionStop + End

        let leaf_sprite = Tag::DefineSprite(Sprite {
            id: 1,
            num_frames: 1,
            tags: vec![Tag::ShowFrame],
        });
        let mut init_tags: Vec<Tag<'_>> = Vec::with_capacity(500);
        for frame in 1u32..=476 {
            if frame == 1 {
                init_tags.push(Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("none"),
                    is_anchor: false,
                }));
                init_tags.push(Tag::DoAction(&stop_action));
            } else if frame == 370 {
                init_tags.push(Tag::FrameLabel(FrameLabel {
                    label: SwfStr::from_utf8_str("weapon"),
                    is_anchor: false,
                }));
                init_tags.push(place_named(1, 3, "titleText"));
            } else if frame == 435 {
                init_tags.push(place_named(1, 1, "flyInMarker"));
            } else if frame == 449 {
                init_tags.push(Tag::RemoveObject(RemoveObject {
                    depth: 1,
                    character_id: None,
                }));
            } else if frame == 476 {
                init_tags.push(Tag::DoAction(&stop_action));
            }
            init_tags.push(Tag::ShowFrame);
        }
        let init_sprite = Tag::DefineSprite(Sprite {
            id: 2,
            num_frames: 476,
            tags: init_tags,
        });
        let p1_sprite = Tag::DefineSprite(Sprite {
            id: 3,
            num_frames: 1,
            tags: vec![
                place_named(1, 1, "bullets"),
                place_named(2, 2, "init"),
                Tag::ShowFrame,
            ],
        });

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
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            leaf_sprite,
            init_sprite,
            p1_sprite,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("none"),
                is_anchor: false,
            }),
            Tag::DoAction(&stop_action),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: SwfStr::from_utf8_str("16_9"),
                is_anchor: false,
            }),
            Tag::DoAction(&stop_action),
            place_named(3, 10, "p1"),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic p1.init weapon timeline SWF");
        out
    }

    #[test]
    fn hud_bootup_weapon_keeps_progress_bar_and_dismisses_before_shape892_fly_in() {
        // Pure frame-range invariants: Health keeps its multi-stage timeline (`None`), while all
        // five single-module bootups dismiss on entering their trailing raw white fly-in span.
        assert_eq!(HudBootupModule::Health.fly_in_dismiss_frame_range(), None);
        assert_eq!(HudBootupModule::Weapon.fly_in_dismiss_frame_range(), Some((435, 476)));
        assert_eq!(HudBootupModule::Grenade.fly_in_dismiss_frame_range(), Some((566, 596)));
        assert_eq!(HudBootupModule::Skills.fly_in_dismiss_frame_range(), Some((663, 700)));
        assert_eq!(HudBootupModule::Shield.fly_in_dismiss_frame_range(), Some((765, 802)));
        assert_eq!(HudBootupModule::Objective.fly_in_dismiss_frame_range(), Some((876, 918)));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_p1_init_weapon_timeline_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.weapon_out = true;
        state.ammo_clip_size = 7;
        state.ammo_in_clip = 7;
        state.ammo_reserve = Some(192);
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());

        // Trigger Weapon bootup (`"weapon"`, Frame 370) while `p1.bullets` is already visible.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Weapon, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.bullets._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Advance ~0.9 s (27 frames at 30 fps, matching `03_cabinet` / `04_switch`): the clean
        // progress bar (`F370..F434`) must stay visible and intact with no fly-in marker present.
        for _ in 0..27 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true),
            "p1.init weapon progress bar must remain visible around ~0.9 s"
        );
        let mid_frame = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
            AsValue::Number(n) => n,
            other => panic!("expected number for p1.init._currentframe, got {other:?}"),
        };
        assert!(
            (370.0..435.0).contains(&mid_frame),
            "expected mid progress-bar frame in 370..435, got {mid_frame}"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.flyInMarker._name")
                .unwrap(),
            AsValue::Undefined
        );

        // Continue advancing past ~3.4 s (total >100 frames, covering `08_reload` at F435..F448):
        // on EVERY single tick, `p1.init` must never be visible on `F435..=F448` (`flyInMarker`
        // must never be drawn over active `p1.bullets`), and `p1.bullets` must stay visible.
        let mut saw_dismiss = false;
        for step in 0..80 {
            assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
            let vis = player.get_variable(handle, "p1.init._visible").unwrap();
            let frame = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
                AsValue::Number(n) => n,
                other => panic!("expected number for p1.init._currentframe, got {other:?}"),
            };
            if vis == AsValue::Bool(false) {
                saw_dismiss = true;
                assert_eq!(frame, 1.0, "step {step}: dismissed p1.init must sit on frame 1 (none)");
            } else {
                assert!(
                    frame < 434.5,
                    "step {step}: p1.init must not stay visible into Shape 892 fly-in frame {frame}"
                );
                assert_eq!(
                    player
                        .get_variable(handle, "p1.init.flyInMarker._name")
                        .unwrap(),
                    AsValue::Undefined,
                    "step {step}: Shape 892 fly-in marker must never be visible over p1.bullets"
                );
            }
            assert_eq!(
                player.get_variable(handle, "p1.bullets._visible").unwrap(),
                AsValue::Bool(true),
                "step {step}: p1.bullets must stay visible"
            );
        }
        assert!(
            saw_dismiss,
            "p1.init weapon bootup must auto-dismiss cleanly upon reaching F435 fly-in window"
        );
    }
}

#[cfg(test)]
pub(crate) fn build_synthetic_hud_swf_for_bootup_test() -> Vec<u8> {
    story_a1_hud_tests::build_p3_hud_swf()
}

#[cfg(test)]
mod w2_killskill_badges_toasts_tests {
    use super::*;

    #[test]
    fn maya_kill_skills_order_deterministically_dedup_clamp_and_cap_at_five() {
        let raw = vec![
            MayaKillSkillBuff::new(MayaKillSkillKind::BlightPhoenix, 4.0, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Wreck, 6.0, 6.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Accelerate, 2.5, 5.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Inertia, f32::NAN, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Inertia, 3.5, 7.0).with_stacks(2),
            MayaKillSkillBuff::new(MayaKillSkillKind::Fleet, 99.0, 5.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::Elated, 0.0, 5.0), // expired
            MayaKillSkillBuff::new(MayaKillSkillKind::LifeTap, 5.0, 7.0),
            MayaKillSkillBuff::new(MayaKillSkillKind::KineticReflection, 3.0, 7.0),
        ];

        let slots = format_maya_buff_slots(&raw);
        assert_eq!(slots.len(), MAX_HUD_SKILL_BUFF_SLOTS);
        let labels: Vec<&str> = slots.iter().map(|s| s.label.as_str()).collect();
        // Motion -> Harmony deterministic order, capped to first 5 active entries.
        assert_eq!(
            labels,
            vec!["Accelerate", "Fleet", "Inertia", "Kinetic Reflection", "Wreck"]
        );
        assert!((slots[0].clamped_remaining_frac() - 0.5).abs() < 1e-5);
        assert!((slots[1].clamped_remaining_frac() - 1.0).abs() < 1e-5);
        assert_eq!(slots[2].stacks, 2);
        assert!((slots[2].clamped_remaining_frac() - 0.5).abs() < 1e-5);
        assert!(!slots[0].is_debuff);
    }

    #[test]
    fn maya_kill_skill_tracker_ticks_and_evicts_expired_buffs() {
        let mut tracker = MayaKillSkillTracker::new();
        tracker.activate(MayaKillSkillKind::LifeTap, 2.0, 0);
        tracker.activate(MayaKillSkillKind::Wreck, 5.0, 1);
        tracker.activate(MayaKillSkillKind::Fleet, f32::NAN, 0); // ignored cleanly

        assert_eq!(tracker.active_entries().len(), 2);
        tracker.tick(f32::NAN); // ignored cleanly
        tracker.tick(-1.0); // ignored cleanly
        tracker.tick(2.5);

        let slots = tracker.to_hud_buff_slots();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].label, "Wreck");
        assert!((slots[0].clamped_remaining_frac() - 0.5).abs() < 1e-5);
    }

    #[test]
    fn enemy_elemental_badges_respect_priority_and_sanitize_nan() {
        let badges = vec![
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Burning, 0.8),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Electrocuted, 0.5),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Corroding, 0.6),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Slagged, 0.9),
            EnemyElementalStatusBadge::new(EnemyElementalStatusKind::Burning, f32::NAN),
        ];

        let ordered = ordered_enemy_elemental_badges(&badges);
        let kinds: Vec<EnemyElementalStatusKind> = ordered.iter().map(|b| b.kind).collect();
        assert_eq!(
            kinds,
            vec![
                EnemyElementalStatusKind::Slagged,
                EnemyElementalStatusKind::Corroding,
                EnemyElementalStatusKind::Electrocuted,
                EnemyElementalStatusKind::Burning,
            ]
        );
        assert_eq!(
            primary_enemy_elemental_badge(&badges).map(|b| b.kind),
            Some(EnemyElementalStatusKind::Slagged)
        );
        let html = format_enemy_elemental_badge_html(&badges).expect("non-empty html");
        assert!(html.contains("SLAGGED"));
        assert!(html.contains("CORRODING"));
        assert!(html.contains("ELECTROCUTED"));
        assert!(html.contains("BURNING"));
        assert!(html.find("SLAGGED").unwrap() < html.find("BURNING").unwrap());
    }

    #[test]
    fn toast_queue_bounds_capacity_prioritizes_level_up_and_fades_out_cleanly() {
        let mut queue = HudToastQueue::with_capacity(3);
        let id1 = queue.push_eridium(4).expect("first toast active");
        let _id2 = queue.push_eridium(2).expect("second toast queued");
        let _id3 = queue.push_challenge_completed("Synthetic Shot", Some("Rank 1")).expect("third queued");
        assert_eq!(queue.total_len(), 3);

        // Capacity is full (active + 2 queued): Level-Up evicts lowest-priority queued Eridium toast.
        let id_lvl = queue.push_level_up(9).expect("level-up accepted");
        assert_eq!(queue.total_len(), 3);
        assert_eq!(queue.active().unwrap().id, id1);

        // Verify fade-out alpha curve on active Eridium toast (2.2s duration, 0.35s fade).
        queue.tick(1.0);
        assert!((queue.active().unwrap().alpha() - 1.0).abs() < 1e-5);
        queue.tick(1.025); // remaining = 0.175s = half of 0.35s fade
        let mid_alpha = queue.active().unwrap().alpha();
        assert!((mid_alpha - 0.5).abs() < 0.02, "expected ~0.5 fade alpha, got {mid_alpha}");

        // Expire first toast -> Level-Up promotes ahead of Challenge Completed.
        queue.tick(0.5);
        let active = queue.active().expect("level-up promoted");
        assert_eq!(active.id, id_lvl);
        assert_eq!(active.kind, HudToastKind::LevelUp);
        assert_eq!(active.format_plain_text(), "LEVEL UP! - LEVEL 9");

        // Push Area Discovery and check HTML escaping + NaN tick safety.
        queue.push_area_discovery("Synthetic <Outpost>");
        queue.tick(f32::NAN);
        queue.tick(4.1);
        let disc = queue.active().expect("area discovery promoted ahead of challenge");
        assert_eq!(disc.kind, HudToastKind::AreaDiscovery);
        assert!(disc.format_html().contains("Synthetic &lt;Outpost&gt;"));
    }

    #[test]
    fn health_bootup_24fps_survives_early_inactive_no_frame0_flash_and_resets_on_unboot() {
        assert_eq!(HudBootupModule::Health.duration_sec(), 15.35);
        assert_eq!(HudBootupModule::Health.scaled_duration_sec(), 12.39);
        assert_eq!(HudBootupModule::Weapon.duration_sec(), 4.8);
        assert_eq!(HudBootupModule::Grenade.duration_sec(), 5.3);
        assert_eq!(HudBootupModule::Skills.duration_sec(), 4.7);
        assert_eq!(HudBootupModule::Shield.duration_sec(), 4.6);
        assert_eq!(HudBootupModule::Objective.duration_sec(), 5.1);

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Start pre-ECHO (`hud_booted == false`).
        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.show_minimap = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert!(!driver.is_health_bootup_playing());

        // Handover tick: `hud_booted` flips `false -> true` simultaneously with `HudBootupModule::Health`.
        // Frame 0 MUST NOT flash `health`, `xpbar`, `levelClassMod`, `crosshairs`, or `minimapEcho.minimap`!
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_hud_bootup_playing());
        assert!(driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        for clip in [
            "p1.health._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.crosshairs._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(false),
                "{clip} must stay hidden on Frame 0 of Health bootup (no 1-frame chrome pop)"
            );
        }

        // Mid-bootup: caller drops `hud_bootup` early (sim/UI timer drift) AND toggles `show_minimap`
        // while `hud_booted` stays `true`. `p1.init` MUST stay playing and MUST NOT force minimap visible!
        state.hud_bootup = None;
        state.show_minimap = false;
        assert!(driver.sync_after_advance(&mut player, &state, 12.5).unwrap());
        state.show_minimap = true;
        assert!(driver.sync_after_advance(&mut player, &state, 2.0).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "unscaled 24 fps Health bootup must survive past 14.5 s toward 15.35 s ceiling"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.minimap._visible")
                .unwrap(),
            AsValue::Bool(false),
            "sync_state must not force minimap._visible = true while Health bootup is playing"
        );

        // Crossing 15.35 s (+1.2 s -> 15.7 s): `p1.init` completes and restores all HUD modules cleanly.
        assert!(driver.sync_after_advance(&mut player, &state, 1.2).unwrap());
        assert!(!driver.is_hud_bootup_playing());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        for clip in [
            "p1.health._visible",
            "p1.xpbar._visible",
            "p1.levelClassMod._visible",
            "p1.crosshairs._visible",
            "p1.minimapEcho.minimap._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(true),
                "{clip} must restore cleanly once Health bootup finishes"
            );
        }

        // Lifecycle hygiene: `hud_booted` turning `true -> false` resets `played_init_frames`
        // so a reused driver on New Game can replay `HudBootupModule::Health` cleanly!
        state.hud_booted = false;
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 0.3).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "reset_played_init_frames on hud_booted true->false must allow Health bootup replay"
        );
    }

    /// Builds a minimal synthetic SWF with real `MovieClip`s for `p1.minimapEcho.echo`, `p1.xpbar`,
    /// `p1.xpbar.flash`, and `p1.init` (including `titleText.text`, `instance42` corner bracket,
    /// `instance43` lower module icon box, and writable `_currentframe` mock) to test W7-2 fixes.
    fn build_w7_2_synthetic_hud_swf() -> Vec<u8> {
        const OP_END: u8 = 0x00;
        const OP_POP: u8 = 0x17;
        const OP_GET_VAR: u8 = 0x1C;
        const OP_RETURN: u8 = 0x3E;
        const OP_INIT_OBJECT: u8 = 0x43;
        const OP_GET_MEMBER: u8 = 0x4E;
        const OP_SET_MEMBER: u8 = 0x4F;
        const OP_CALL_METHOD: u8 = 0x52;
        const OP_PUSH: u8 = 0x96;
        const OP_DEFINE_FUNCTION: u8 = 0x9B;

        struct MiniAsm(Vec<u8>);
        impl MiniAsm {
            fn new() -> Self {
                Self(Vec::new())
            }
            fn op(&mut self, c: u8) {
                self.0.push(c);
            }
            fn push_str(&mut self, s: &str) {
                let mut p = Vec::with_capacity(s.len() + 2);
                p.push(0);
                p.extend_from_slice(s.as_bytes());
                p.push(0);
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_i32(&mut self, v: i32) {
                let mut p = [0u8; 5];
                p[0] = 7;
                p[1..5].copy_from_slice(&v.to_le_bytes());
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&5u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn push_bool(&mut self, b: bool) {
                let p = [5u8, u8::from(b)];
                self.0.push(OP_PUSH);
                self.0.extend_from_slice(&2u16.to_le_bytes());
                self.0.extend_from_slice(&p);
            }
            fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                self.push_i32(depth);
                self.push_str(name);
                self.push_i32(2);
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str("createEmptyMovieClip");
                self.op(OP_CALL_METHOD);
                self.op(OP_POP);
            }
            fn init_obj(&mut self, parent: &[&str], name: &str) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in parent {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(name);
                self.push_i32(0);
                self.op(OP_INIT_OBJECT);
                self.op(OP_SET_MEMBER);
            }
            fn set_num(&mut self, path: &[&str], prop: &str, val: i32) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(prop);
                self.push_i32(val);
                self.op(OP_SET_MEMBER);
            }
            fn set_bool(&mut self, path: &[&str], prop: &str, val: bool) {
                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(prop);
                self.push_bool(val);
                self.op(OP_SET_MEMBER);
            }
            fn define_fn(&mut self, params: &[&str], body: &[u8]) {
                let mut p = Vec::new();
                p.push(0);
                p.extend_from_slice(&(params.len() as u16).to_le_bytes());
                for name in params {
                    p.extend_from_slice(name.as_bytes());
                    p.push(0);
                }
                p.extend_from_slice(&(body.len() as u16).to_le_bytes());
                self.0.push(OP_DEFINE_FUNCTION);
                self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                self.0.extend_from_slice(&p);
                self.0.extend_from_slice(body);
            }
            fn attach_recorder(&mut self, path: &[&str], method_name: &str, field_name: &str) {
                let mut body = MiniAsm::new();
                body.push_str("this");
                body.op(OP_GET_VAR);
                body.push_str(field_name);
                body.push_str("arg");
                body.op(OP_GET_VAR);
                body.op(OP_SET_MEMBER);
                body.op(OP_RETURN);

                self.push_str("_root");
                self.op(OP_GET_VAR);
                for seg in path {
                    self.push_str(seg);
                    self.op(OP_GET_MEMBER);
                }
                self.push_str(method_name);
                self.define_fn(&["arg"], &body.0);
                self.op(OP_SET_MEMBER);
            }
        }

        let mut a = MiniAsm::new();
        a.create_mc(&[], "p1", 1);
        for clip in ["health", "shield", "bullets", "levelClassMod", "triggeredSkills", "character", "grenades", "crosshairs"] {
            a.init_obj(&["p1"], clip);
        }

        // `p1.xpbar` + `p1.xpbar.flash` with `gotoAndPlay` recorder.
        a.init_obj(&["p1"], "xpbar");
        a.attach_recorder(&["p1", "xpbar"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "xpbar"], "flash");
        a.attach_recorder(&["p1", "xpbar", "flash"], "gotoAndPlay", "playFrame");

        // `p1.minimapEcho` + real `MovieClip` `echo` so `echo.createEmptyMovieClip("__ow_angel_holo", ...)` works.
        a.create_mc(&["p1"], "minimapEcho", 10);
        a.init_obj(&["p1", "minimapEcho"], "minimap");
        a.create_mc(&["p1", "minimapEcho"], "echo", 20);
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "minimapEcho", "echo"], "gotoAndStop", "stopFrame");
        a.init_obj(&["p1", "minimapEcho", "echo"], "name");
        a.set_num(&["p1", "minimapEcho", "echo", "name"], "_y", 112);
        a.set_num(&["p1", "minimapEcho", "echo", "name"], "_height", 24);
        a.init_obj(&["p1", "minimapEcho", "echo"], "avatar");
        a.set_bool(&["p1", "minimapEcho", "echo", "avatar"], "_visible", true);
        a.init_obj(&["p1", "minimapEcho", "echo", "avatar"], "avatars");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "avatar", "avatars"],
            "loadMovie",
            "loadedUrl",
        );
        a.init_obj(&["p1", "minimapEcho", "echo"], "background");
        a.attach_recorder(
            &["p1", "minimapEcho", "echo", "background"],
            "gotoAndStop",
            "stopFrame",
        );

        // `p1.init` mock object with `titleText.text`, corner bracket `instance42`, and F78/F172-style
        // lower module box `instance43` (nested `instance99`), plus writable `_currentframe`.
        a.init_obj(&["p1"], "init");
        a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
        a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
        a.set_num(&["p1", "init"], "_currentframe", 1);
        a.init_obj(&["p1", "init"], "titleText");
        a.init_obj(&["p1", "init", "titleText"], "text");

        a.init_obj(&["p1", "init"], "instance42");
        a.set_num(&["p1", "init", "instance42"], "_x", 530);
        a.set_num(&["p1", "init", "instance42"], "_y", -22);
        a.set_num(&["p1", "init", "instance42"], "_width", 6);
        a.set_num(&["p1", "init", "instance42"], "_height", 6);
        a.set_num(&["p1", "init", "instance42"], "_totalframes", 48);
        a.set_bool(&["p1", "init", "instance42"], "_visible", true);
        a.attach_recorder(&["p1", "init", "instance42"], "gotoAndStop", "stopFrame");

        a.init_obj(&["p1", "init"], "instance43");
        a.set_num(&["p1", "init", "instance43"], "_x", 430);
        a.set_num(&["p1", "init", "instance43"], "_y", -48);
        a.set_num(&["p1", "init", "instance43"], "_width", 206);
        a.set_num(&["p1", "init", "instance43"], "_height", 49);
        a.set_num(&["p1", "init", "instance43"], "_totalframes", 49);
        a.set_bool(&["p1", "init", "instance43"], "_visible", true);
        a.init_obj(&["p1", "init", "instance43"], "instance99");
        a.attach_recorder(&["p1", "init", "instance43"], "gotoAndStop", "stopFrame");

        a.op(OP_END);

        let mut tags = Vec::new();
        // SetBackgroundColor (tag 9)
        tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
        tags.extend_from_slice(&[0u8, 0, 0]);
        // DoAction (tag 12)
        tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
        tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
        tags.extend_from_slice(&a.0);
        // ShowFrame (tag 1) + End (tag 0)
        tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
        tags.extend_from_slice(&0u16.to_le_bytes());

        let mut body = Vec::new();
        body.push(0x00); // minimal 0-bit RECT
        body.extend_from_slice(&((24u16) << 8).to_le_bytes()); // 24 fps
        body.extend_from_slice(&1u16.to_le_bytes()); // 1 frame
        body.extend_from_slice(&tags);

        let total_len = (8 + body.len()) as u32;
        let mut swf = Vec::with_capacity(total_len as usize);
        swf.extend_from_slice(b"FWS");
        swf.push(8);
        swf.extend_from_slice(&total_len.to_le_bytes());
        swf.extend_from_slice(&body);
        swf
    }

    #[test]
    fn w7_2_p1_init_health_bootup_preserves_module_graphics_guards_frame1_handles_f368_and_seeds_title() {
        // Root Cause A pure classifier: Health preserves lower module icon boxes (Sprite 890/895)
        // while still suppressing tiny square corner brackets (Sprite 891); single-module bootups
        // suppress both.
        assert!(is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Health,
            529.55,
            -21.9,
            4.45,
            4.45,
            Some(48.0),
            false,
        ));
        assert!(!is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Health,
            429.05,
            -48.85,
            206.85,
            49.1,
            Some(49.0),
            true,
        ));
        assert!(is_p1_init_stray_bracket_clip_for_module(
            HudBootupModule::Weapon,
            429.05,
            -48.85,
            206.85,
            49.1,
            Some(49.0),
            true,
        ));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_bootup.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Start Health bootup:
        // - Root Cause C: Frame 0 immediately seeds `p1.init.titleText.text.text = "BOOT SEQUENCE INITIATED"`.
        // - Root Cause A: `instance42` (corner bracket) is hidden, `instance43` (F78/F172 box) stays visible!
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.init.titleText.text.text")
                .unwrap(),
            AsValue::String("BOOT SEQUENCE INITIATED".to_string()),
            "Root Cause C: Frame 0 must immediately show BOOT SEQUENCE INITIATED"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance42._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Root Cause A: corner brackets must still be suppressed during Health bootup"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.init.instance43._visible")
                .unwrap(),
            AsValue::Bool(true),
            "Root Cause A: Health/XP module graphics (Sprite 890/895) must remain visible during Health bootup"
        );

        // Root Cause B (low-FPS frame-1 guard): `_currentframe` stays at 1.0 past 0.5 s -> MUST NOT abort!
        assert!(driver.sync_after_advance(&mut player, &state, 0.8).unwrap());
        assert!(
            driver.is_health_bootup_playing(),
            "Root Cause B: must not abort Health bootup when _currentframe has not stepped past 1 yet"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(true)
        );

        // Step past frame 1 (`_currentframe = 78`), latching `bootup_saw_frame_gt_1`, then hit F368 `"none "`:
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(78.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(driver.is_health_bootup_playing());

        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(368.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(
            !driver.is_health_bootup_playing(),
            "Root Cause B: Health bootup must auto-dismiss cleanly at trailing F368"
        );
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.init.stopFrame").unwrap(),
            AsValue::String("none".to_string())
        );

        // Also verify latched `returned_to_none` on a fresh bootup (after reset): once frame >= 2
        // is seen and then returns to 1.0, `p1.init` dismisses cleanly.
        driver.reset_played_init_frames();
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(1.0))
            .unwrap();
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 0.3).unwrap());
        assert!(driver.is_health_bootup_playing());
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(12.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(driver.is_health_bootup_playing());
        player
            .set_variable(handle, "p1.init._currentframe", AsValue::Number(1.0))
            .unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.1).unwrap());
        assert!(
            !driver.is_health_bootup_playing(),
            "latched returned_to_none must dismiss once frame >= 2 was seen and returns to 1"
        );
    }

    #[test]
    fn w7_2_angel_echo_hologram_draws_clear_of_nameplate_pulses_static_and_hides_immediately() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_angel.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        // Explicitly opt into legacy procedural stand-in mode to verify backwards compatibility.
        driver.set_use_screen_space_vog_overlay(false);

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Enter Angel ECHO call with `static_interference: false`:
        // - `__ow_angel_holo` is created and visible inside the portrait window, clear of `echo.name` (`_y = 112`).
        // - `avatar` is hidden so the blank generic green waveform does not bleed behind Angel.
        // - Brief static interference pulses on entry (`"static"`), then clears back to frame `1`.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::String("static".to_string()),
            "Angel entry must briefly trigger ECHO static interference"
        );
        assert!(driver.is_angel_entry_static_active());
        assert!(driver.has_active_transient_animation());

        let holo_bounds = player
            .get_bounds(handle, "p1.minimapEcho.echo.__ow_angel_holo")
            .unwrap()
            .expect("Angel hologram clip must have drawn vector bounds");
        assert!(
            holo_bounds.x_max > holo_bounds.x_min + 20.0
                && holo_bounds.y_max > holo_bounds.y_min + 20.0,
            "Angel hologram must draw visible geometry, got {holo_bounds:?}"
        );
        assert!(
            holo_bounds.y_max <= 112.0,
            "Angel hologram bottom ({:?}) must stay clear above echo.name (_y = 112.0)",
            holo_bounds.y_max
        );

        // After brief entry static window elapses, background settles cleanly back to frame 1.
        assert!(driver.sync_after_advance(&mut player, &state, 0.40).unwrap());
        assert!(!driver.is_angel_entry_static_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.background.stopFrame")
                .unwrap(),
            AsValue::Number(1.0)
        );

        // Switching to another caller immediately hides `__ow_angel_holo` and restores `avatar`.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // Re-enter Angel (case-insensitive) and close ECHO -> `__ow_angel_holo` hides immediately!
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "ANGEL".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "ANGEL".to_string(),
            portrait_url: None,
            static_interference: false,
            active: false,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn w7_2_native_xp_popups_render_willow_compact_above_xpbar_and_xp_gain_flashes_xpbar() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_2_xp.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.xp_fraction = 0.25;
        assert!(state.xp_popups.is_empty());
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Undefined,
            "idle HUD with no XP popups must not allocate __ow_xp_popups"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xpbar.flash.playFrame").unwrap(),
            AsValue::Undefined,
            "initial XP baseline must not flash p1.xpbar.flash"
        );

        // Increase XP and push popups (including invalid + >4 entries to test cap & sanitization).
        state.xp_fraction = 0.42;
        state.xp_popups = vec![
            (0, 0.1),          // invalid amount
            (150, 0.0),        // slot 0: newest, y = 636, alpha = 100
            (80, 0.5),         // slot 1: older, stacked cleanly above
            (40, f32::NAN),    // invalid age
            (25, 0.85),        // slot 2: fading
            (15, 0.90),        // slot 3: 4th valid slot
            (999, 0.2),        // capped out beyond HUD_MAX_XP_POPUPS (4)
        ];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());

        // XP increase triggered `p1.xpbar.flash.gotoAndPlay("go")` + transient animation guard.
        assert_eq!(
            player.get_variable(handle, "p1.xpbar.flash.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert!(driver.has_active_transient_animation());

        // Verify `_root.__ow_xp_popups` fallback (synthetic SWF without native `p1.xp`) renders
        // live-matched `$WillowBody` `"<N>xp"` (white + crisp black shadow, zero `+`, zero space,
        // zero background box) following the live `p1.xp` downward-drop trajectory (`y = 384 -> 618`).
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_xp_popups.slot0.fg.background")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "__ow_xp_popups.slot0.fg.border")
                .unwrap(),
            AsValue::Bool(false)
        );
        let fg_html = match player
            .get_variable(handle, "__ow_xp_popups.slot0.fg.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected fg.htmlText String, got {other:?}"),
        };
        assert!(fg_html.contains("$WillowBody"), "got {fg_html}");
        assert!(fg_html.contains("#FFFFFF"), "got {fg_html}");
        assert!(fg_html.contains("150xp"), "got {fg_html}");
        assert!(!fg_html.contains("+150"), "live BL2 XP omits '+' prefix, got {fg_html}");
        let shadow_html = match player
            .get_variable(handle, "__ow_xp_popups.slot0.shadow.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected shadow.htmlText String, got {other:?}"),
        };
        assert!(shadow_html.contains("#000000"), "got {shadow_html}");
        assert!(shadow_html.contains("150xp"), "got {shadow_html}");

        // Live `p1.xp` hold & downward-drop positions (`y = 384` during `t <= 0.50`, drops to
        // `y = 618` across `0.50..=0.86`, fades smoothly across `0.86..=1.0`).
        let y0 = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!((y0 - 384.0).abs() < 0.2, "age=0 must hold at y=384, got {y0:?}");
        let a3 = match player.get_variable(handle, "__ow_xp_popups.slot3._alpha").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot3._alpha, got {other:?}"),
        };
        assert!(a3 > 0.0 && a3 < 85.0, "age=0.90 must fade smoothly, got {a3:?}");

        // Unchanged popup frame diff-skips (0 extra AVM1 calls).
        let calls_before = driver.avm_calls_total();
        assert!(driver.sync_after_advance(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_before);

        // Single popup aging to 0.75 drops mid-way toward XP bar (`y > 460`), and at 0.95 lands
        // near `y = 618` with low alpha.
        state.xp_popups = vec![(150, 0.75)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        let y_mid = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!(
            y_mid > 450.0 && y_mid < 600.0,
            "age=0.75 must swoop downward toward XP bar, got {y_mid:?}"
        );
        state.xp_popups = vec![(150, 0.95)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        let y_end = match player.get_variable(handle, "__ow_xp_popups.slot0._y").unwrap() {
            AsValue::Number(v) => v,
            other => panic!("expected Number for slot0._y, got {other:?}"),
        };
        assert!(
            (y_end - 618.0).abs() < 0.5,
            "age=0.95 must arrive at XP bar y=618, got {y_end:?}"
        );
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups.slot1._visible").unwrap(),
            AsValue::Bool(false)
        );

        // Clearing popups hides `_root.__ow_xp_popups` cleanly.
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 1.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert!(!driver.has_active_transient_animation());
    }

    #[test]
    fn p5_11_native_p1_xp_callout_formats_lowercase_xp_and_triggers_zero_churn() {
        assert_eq!(format_xp_gain_text(250), "250xp");
        assert_eq!(format_xp_gain_text(1), "1xp");

        // Build synthetic SWF with native `p1.xp.xp.xp` + `p1.xpbar.flash` + `p1.crosshairs.outer`.
        let mut swf_base = build_w7_2_synthetic_hud_swf();
        // Inject `p1.xp` + `p1.crosshairs.outer` cleanly via a dedicated synthetic SWF.
        let _ = &mut swf_base;
        let swf = {
            const OP_END: u8 = 0x00;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_RETURN: u8 = 0x3E;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, c: u8) {
                    self.0.push(c);
                }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0);
                    p.extend_from_slice(s.as_bytes());
                    p.push(0);
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5];
                    p[0] = 7;
                    p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&5u16.to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn create_mc(&mut self, parent: &[&str], name: &str, depth: i32) {
                    self.push_i32(depth);
                    self.push_str(name);
                    self.push_i32(2);
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str("createEmptyMovieClip");
                    self.op(OP_CALL_METHOD);
                    self.op(0x17);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(name);
                    self.push_i32(0);
                    self.op(OP_INIT_OBJECT);
                    self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("this");
                    b.op(OP_GET_VAR);
                    b.push_str(field);
                    b.push_str("arg");
                    b.op(OP_GET_VAR);
                    b.op(OP_SET_MEMBER);
                    b.op(OP_RETURN);

                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in path {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0);
                    p.extend_from_slice(&1u16.to_le_bytes());
                    p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                    self.0.extend_from_slice(&b.0);
                    self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.create_mc(&[], "p1", 1);
            for clip in [
                "health",
                "shield",
                "bullets",
                "levelClassMod",
                "triggeredSkills",
                "character",
                "grenades",
                "MissionNotifications",
            ] {
                a.init_obj(&["p1"], clip);
            }
            a.init_obj(&["p1"], "crosshairs");
            a.init_obj(&["p1", "crosshairs"], "outer");
            a.init_obj(&["p1", "crosshairs", "outer"], "weapon");
            a.attach_recorder(&["p1", "crosshairs", "outer"], "gotoAndStop", "stopFrame");
            a.attach_recorder(&["p1", "crosshairs", "outer", "weapon"], "gotoAndStop", "stopFrame");

            a.init_obj(&["p1"], "xp");
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");

            a.init_obj(&["p1"], "xpbar");
            a.attach_recorder(&["p1", "xpbar"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xpbar"], "flash");
            a.attach_recorder(&["p1", "xpbar", "flash"], "gotoAndPlay", "playFrame");

            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS");
            out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes());
            out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_xp_crosshair.swf",
                swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default();
        state.xp_fraction = 0.20;
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.stopFrame").unwrap(),
            AsValue::String("stop".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 1. Trigger a 250 XP gain: native `p1.xp` plays `"go"` with live-matched `"250xp"`
        //    in `$WillowBody` size 21 `#FFFFFF`, and NEVER allocates `_root.__ow_xp_popups`.
        state.xp_fraction = 0.35;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "__ow_xp_popups._visible").unwrap(),
            AsValue::Undefined,
            "native p1.xp must be used instead of allocating _root.__ow_xp_popups"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        let html = match player
            .get_variable(handle, "p1.xp.xp.xp.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected String for p1.xp.xp.xp.htmlText, got {other:?}"),
        };
        assert!(
            html.contains("$WillowBody")
                && html.contains("size=\"21\"")
                && html.contains("#FFFFFF")
                && html.contains("250xp")
                && !html.contains("+250"),
            "native p1.xp htmlText must match live BL2 '250xp', got {html:?}"
        );
        assert!(driver.has_active_transient_animation());

        // Aging the same popup emits ZERO extra AVM1 calls while `p1.xp` animates natively!
        let calls_after_trigger = driver.avm_calls_total();
        state.xp_popups = vec![(250, 0.45)];
        assert!(driver.sync_after_advance(&mut player, &state, 0.5).unwrap());
        assert_eq!(
            driver.avm_calls_total(),
            calls_after_trigger,
            "aging active native p1.xp popup must emit 0 AVM1 calls"
        );

        // 2. Crosshair ADS & sprint visibility (`ORACLE-LIVE-1` `weapon_ads_rig.json`):
        //    `p1.crosshairs._visible` stays `true`, `p1.crosshairs.outer._visible` toggles false at
        //    ADS (`ads_blend >= 0.85`), scoped ADS, or sprint, and restores cleanly on hipfire!
        driver.set_ads_crosshair_state(0.50, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true),
            "partial ADS (< 0.85) keeps outer crosshair visible"
        );

        driver.set_ads_crosshair_state(0.85, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true),
            "live BL2 keeps p1.crosshairs._visible == true during ADS"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false),
            "full ADS (>= 0.85) must hide p1.crosshairs.outer._visible"
        );

        let calls_ads_idle = driver.avm_calls_total();
        assert!(driver.sync_after_advance(&mut player, &state, 0.0).unwrap());
        assert_eq!(driver.avm_calls_total(), calls_ads_idle);

        // Scoped ADS & sprint both hide `outer`, hipfire restores it cleanly.
        driver.set_ads_crosshair_state(0.0, true, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn p5_11_vog_callers_keep_minimap_echo_idle_by_default_and_preserve_non_vog_portraits() {
        assert!(is_vog_echo_caller("Angel"));
        assert!(is_vog_echo_caller("  ANGEL "));
        assert!(is_vog_echo_caller("Lilith"));
        assert!(!is_vog_echo_caller("Claptrap"));
        assert!(!is_vog_echo_caller("Sir Hammerlock"));
        assert!(!is_vog_echo_caller("Handsome Jack"));
        assert!(!is_vog_echo_caller("Marcus"));
        assert!(!is_vog_echo_caller("Roland"));

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_vog.swf",
                build_w7_2_synthetic_hud_swf(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        assert!(
            driver.use_screen_space_vog_overlay(),
            "screen-space Part_VoG_Echo suppression must default to true"
        );

        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        let calls_idle = driver.avm_calls_total();

        // 1. Angel or Lilith speaking under default `use_screen_space_vog_overlay == true`:
        //    - `p1.minimapEcho.echo` stays completely idle (never plays `"go"`, empty name).
        //    - `__ow_angel_holo` is NEVER allocated or drawn.
        //    - 0 AVM1 calls emitted!
        for vog_name in ["Angel", "ANGEL", "Lilith"] {
            state.echo_caller = Some(EchoCallerHudState {
                caller_name: vog_name.to_string(),
                portrait_url: None,
                static_interference: false,
                active: true,
            });
            assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
            assert_eq!(
                player
                    .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                    .unwrap(),
                AsValue::Undefined,
                "{vog_name}: procedural __ow_angel_holo must never be created under VoG overlay"
            );
            assert_eq!(
                player
                    .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                    .unwrap(),
                AsValue::Undefined,
                "{vog_name}: p1.minimapEcho.echo must remain idle on Frame 1"
            );
            assert_eq!(
                driver.avm_calls_total(),
                calls_idle,
                "{vog_name}: VoG suppression must emit 0 AVM1 churn"
            );
        }

        // 2. Non-VoG caller (`Claptrap`) opens `p1.minimapEcho.echo` with authentic Scaleform portrait.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Claptrap".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("go".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.__ow_angel_holo._visible")
                .unwrap(),
            AsValue::Undefined
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.avatar._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 3. Switching from Claptrap directly to Angel cleanly closes `p1.minimapEcho.echo` (`"out"`).
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo.playFrame")
                .unwrap(),
            AsValue::String("out".to_string())
        );
        assert!(driver.is_echo_closing());
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert!(!driver.is_echo_closing());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn p5_11_health_bootup_completion_tick_restores_crosshair_and_mission_without_stall() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_p5_11_bootup_complete.swf",
                super::build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Start Health bootup on ECHO handover: all HUD bars, mission tracker, and crosshair hidden.
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        for clip in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.grenades._visible",
            "p1.xpbar._visible",
            "p1.crosshairs._visible",
            "p1.crosshairs.outer._visible",
            "p1.MissionNotifications._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(false),
                "{clip} must stay hidden while Health bootup starts"
            );
        }

        // Complete Health bootup on a single completion tick (`>= 16.0 s`): on THAT VERY SAME TICK,
        // `p1.init` dismisses and `crosshairs`, `crosshairs.outer`, `MissionNotifications` (with
        // populated `Module1`), and every equipped bar restore with zero hidden crosshair!
        assert!(driver.sync_after_advance(&mut player, &state, 16.2).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(
            player.get_variable(handle, "p1.init._visible").unwrap(),
            AsValue::Bool(false)
        );
        for clip in [
            "p1.health._visible",
            "p1.shield._visible",
            "p1.bullets._visible",
            "p1.grenades._visible",
            "p1.xpbar._visible",
            "p1.crosshairs._visible",
            "p1.crosshairs.outer._visible",
            "p1.MissionNotifications._visible",
        ] {
            assert_eq!(
                player.get_variable(handle, clip).unwrap(),
                AsValue::Bool(true),
                "{clip} must be visible immediately on the Health bootup completion tick"
            );
        }
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string()),
            "MissionNotifications Module1 must populate on the exact bootup completion tick"
        );

        // Crosshair ADS / sprint parity (`ORACLE-LIVE-1` `weapon_ads_rig.json`):
        // `p1.crosshairs._visible` stays `true` while `p1.crosshairs.outer._visible` hides cleanly
        // on full ADS (`>= 0.85`), scoped zoom, or sprint, and restores cleanly on hipfire.
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        driver.set_ads_crosshair_state(0.0, false, true);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );

        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        let idle_calls = driver.avm_calls_total();
        driver.sync_state(&mut player, &state).unwrap();
        assert_eq!(
            driver.avm_calls_total(),
            idle_calls,
            "idle tick after bootup + hipfire restore must emit zero AVM calls"
        );
    }

    #[test]
    #[ignore = "requires locally converted local/ui/run/UI_HUD/HUD.swf"]
    fn p5_11_real_bl2_hud_xp_bootup_vog_and_crosshair_in_ruffle() {
        let run_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|r| r.join("local").join("ui").join("run"))
            .expect("workspace root");
        let swf_path = run_dir.join("UI_HUD").join("HUD.swf");
        let swf = std::fs::read(&swf_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", swf_path.display()));

        let mut player = RuffleMoviePlayer::new_headless();
        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));

        // Boot real HUD SWF (`HUD_PREWARM_FRAMES` ticks so `16_9` places `p1`).
        for _ in 0..HUD_PREWARM_FRAMES {
            if driver.tick(&mut player, &state, 1.0 / 24.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted(), "real UI_HUD/HUD.swf must boot cleanly");
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp.xp must start hidden at boot"
        );

        // 1. Real `p1.init` `"health"` bootup on ECHO handover: plays smoothly across frames and
        //    restores crosshair + mission tracker cleanly upon reaching F368 `"none"`.
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        let mut max_init_frame = 0.0_f64;
        for _ in 0..420 {
            let _ = driver.tick(&mut player, &state, 1.0 / 24.0).unwrap();
            if let Ok(AsValue::Number(f)) = player.get_variable(handle, "p1.init._currentframe") {
                if f > max_init_frame {
                    max_init_frame = f;
                }
            }
            if !driver.is_health_bootup_playing() {
                break;
            }
        }
        assert!(
            max_init_frame >= 100.0,
            "p1.init health bootup must advance through real subclips (max frame={max_init_frame:?})"
        );
        assert!(
            !driver.is_health_bootup_playing(),
            "p1.init health bootup must complete cleanly"
        );
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );

        // 2. Native `p1.xp` trigger: `"250xp"` text, visible mid-flight, downward drop (`_y` grows),
        //    and returns cleanly to idle `"stop"` after F38.
        state.hud_bootup = None;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        let mut saw_xp_visible = false;
        let mut min_y = f64::INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        let mut saw_xp_text = String::new();
        for step in 1..=50 {
            if step == 38 {
                state.xp_popups.clear();
            }
            let _ = driver.tick(&mut player, &state, 1.0 / 24.0).unwrap();
            if let Ok(AsValue::Bool(true)) = player.get_variable(handle, "p1.xp.xp._visible") {
                saw_xp_visible = true;
                if let Ok(AsValue::Number(y)) = player.get_variable(handle, "p1.xp.xp._y") {
                    min_y = min_y.min(y);
                    max_y = max_y.max(y);
                }
                if saw_xp_text.is_empty()
                    && let Ok(AsValue::String(t)) = player.get_variable(handle, "p1.xp.xp.xp.text")
                {
                    saw_xp_text = t;
                }
            }
        }
        assert!(saw_xp_visible, "real p1.xp.xp must become visible during playback");
        assert_eq!(
            saw_xp_text.trim(),
            "250xp",
            "real p1.xp.xp.xp.text must match live lowercase '250xp'"
        );
        assert!(
            max_y > min_y + 100.0,
            "real p1.xp.xp._y must drop downward toward XP bar (min_y={min_y:?}, max_y={max_y:?})"
        );

        // 3. Angel VoG suppression: default keeps `p1.minimapEcho.echo` idle on frame 1 with zero
        //    `__ow_angel_holo`; non-VoG caller opens `p1.minimapEcho.echo` normally.
        state.echo_caller = Some(EchoCallerHudState {
            caller_name: "Angel".to_string(),
            portrait_url: None,
            static_interference: false,
            active: true,
        });
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._currentframe")
                .unwrap(),
            AsValue::Number(1.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.minimapEcho.echo._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "__ow_angel_holo._visible").unwrap(),
            AsValue::Undefined
        );

        // 4. Crosshair ADS hide + hipfire restore on real SWF.
        state.echo_caller = None;
        driver.set_ads_crosshair_state(0.95, false, false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.crosshairs._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        driver.set_ads_crosshair_state(0.0, false, false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "p1.crosshairs.outer._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn w6_10_native_xp_popup_explicitly_hides_and_rewinds_on_expiry() {
        let xp_swf = {
            const OP_END: u8 = 0x00;
            const OP_POP: u8 = 0x17;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_RETURN: u8 = 0x3E;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, c: u8) {
                    self.0.push(c);
                }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0);
                    p.extend_from_slice(s.as_bytes());
                    p.push(0);
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5];
                    p[0] = 7;
                    p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.0.push(OP_PUSH);
                    self.0.extend_from_slice(&5u16.to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in parent {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(name);
                    self.push_i32(0);
                    self.op(OP_INIT_OBJECT);
                    self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, path: &[&str], method: &str, field: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("this");
                    b.op(OP_GET_VAR);
                    b.push_str(field);
                    b.push_str("arg");
                    b.op(OP_GET_VAR);
                    b.op(OP_SET_MEMBER);
                    b.op(OP_RETURN);

                    self.push_str("_root");
                    self.op(OP_GET_VAR);
                    for seg in path {
                        self.push_str(seg);
                        self.op(OP_GET_MEMBER);
                    }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0);
                    p.extend_from_slice(&1u16.to_le_bytes());
                    p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                    self.0.extend_from_slice(&b.0);
                    self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.push_i32(1);
            a.push_str("p1");
            a.push_i32(2);
            a.push_str("_root");
            a.op(OP_GET_VAR);
            a.push_str("createEmptyMovieClip");
            a.op(OP_CALL_METHOD);
            a.op(OP_POP);

            a.init_obj(&["p1"], "xp");
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");
            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS");
            out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes());
            out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w6_10_xp.swf",
                xp_swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        let mut state = Bl2HudState::default();
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(
            driver.p1_keys.contains("xp"),
            "synthetic HUD SWF provides mock p1.xp clip"
        );

        // Trigger a 200 XP gain: must show `p1.xp` + `p1.xp.xp` without queuing F1 `"stop"` first.
        state.xp_popups = vec![(200, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert!(driver.has_active_transient_animation());

        // Clear popup and step past the animation ceiling (`HUD_NATIVE_XP_POPUP_DURATION_SEC = 2.35 s`):
        // both `p1.xp` and `p1.xp.xp` MUST hide and rewind cleanly to `"stop"` so XP popups can
        // never stick permanently on screen!
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 1.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(true),
            "p1.xp stays visible mid-flight while dropping"
        );
        assert!(
            driver
                .sync_after_advance(&mut player, &state, HUD_NATIVE_XP_POPUP_DURATION_SEC)
                .unwrap()
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp must explicitly hide after expiry so XP popups never stick on screen"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp.xp must explicitly hide after expiry"
        );
        assert_eq!(
            player.get_variable(handle, "p1.xp.stopFrame").unwrap(),
            AsValue::String("stop".to_string()),
            "p1.xp must explicitly rewind to 'stop' after expiry"
        );
    }

    #[test]
    #[ignore = "requires local BL2 UI_HUD/HUD.swf + wgpu adapter; verifies real visible p1.init HUD bootup pixels and pure-white dropping + auto-hiding p1.xp pixels"]
    fn w6_10_real_bl2_hud_bootup_and_xp_popup_wgpu_pixels() {
        use crate::executor::block_on;

        let run_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .map(|r| r.join("local").join("ui").join("run"))
            .expect("workspace root");
        let swf_path = run_dir.join("UI_HUD").join("HUD.swf");
        let swf = std::fs::read(&swf_path)
            .unwrap_or_else(|e| panic!("failed to read {}: {e}", swf_path.display()));
        let mut virtual_assets = std::collections::BTreeMap::new();
        for rel in [
            "SharedWillowComponents/SharedWillowComponents.swf",
            "SharedComponents/ConsoleComponents.swf",
            "gfxfontlib.swf",
            "UI_HUD/gfxfontlib.swf",
            "UI_HUD_AAIcons/AA-Siren.swf",
        ] {
            let full = run_dir.join(rel);
            if full.is_file() {
                virtual_assets.insert(rel.to_string(), std::fs::read(&full).unwrap());
            }
        }

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .ok()
        .or_else(|| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                force_fallback_adapter: true,
                ..Default::default()
            }))
            .ok()
        })
        .expect("GPU or fallback adapter required");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host w6-10 hud bootup & xp pixel test"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("request_device must succeed");

        let (w, h) = (1280u32, 720u32);
        let readback = |tex: &wgpu::Texture| -> Vec<u8> {
            let unpadded = w * 4;
            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = unpadded.div_ceil(align) * align;
            let buf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("w6-10 readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("w6-10 copy"),
            });
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &buf,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = buf.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let mut rgba = Vec::with_capacity((unpadded * h) as usize);
            for row in 0..h {
                let start = (row * padded) as usize;
                rgba.extend_from_slice(&mapped[start..start + unpadded as usize]);
            }
            drop(mapped);
            buf.unmap();
            rgba
        };
        let region_diff = |a: &[u8], b: &[u8], x0: u32, y0: u32, x1: u32, y1: u32| -> usize {
            let mut n = 0usize;
            for y in y0..y1 {
                for x in x0..x1 {
                    let i = ((y * w + x) * 4) as usize;
                    if a[i..i + 4] != b[i..i + 4] {
                        n += 1;
                    }
                }
            }
            n
        };

        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (w, h),
        )
        .expect("new_wgpu");
        player.register_virtual_assets(virtual_assets).unwrap();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(true);
        driver.set_gpu_hud_warp(true);

        // 1. Prewarm matching live `WindowedUiLayer` (`Bl2HudState::from_play_snapshots(None, None)`
        //    with `hud_booted = true`), then enter fresh Glacial pre-ECHO (`hud_booted = false`) so
        //    we verify the exact live `true -> false -> true + Health` transition!
        let prewarm_state = Bl2HudState::from_play_snapshots(None, None);
        for _ in 0..HUD_PREWARM_FRAMES {
            driver.tick(&mut player, &prewarm_state, 1.0 / 30.0).unwrap();
        }
        assert!(driver.is_booted(), "real HUD.swf must boot");
        assert!(driver.is_3d_turn_applied(), "3D turn must settle pre-ECHO");

        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.weapon_out = true;
        state.show_minimap = true;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Reach checkpoint", false, false)],
        ));
        for _ in 0..10 {
            let _ = player.advance(handle, 1.0 / 30.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 30.0)
                .unwrap();
        }
        let pre_echo_rgba = readback(&player.render_to_texture(handle).unwrap());
        let pre_echo_nonzero = pre_echo_rgba.chunks_exact(4).filter(|p| p[3] > 8).count();
        eprintln!("[W6-10 WGPU] pre_echo_nonzero_px={pre_echo_nonzero}");

        // 2. ECHO handover: flip `hud_booted = true` + `hud_bootup = Some(Health)` matching live
        //    `WindowedUiLayer` (first frame `advance_dt = 0.25 s` after idle cache, then 30 Hz!).
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        let dump_dir = std::env::var_os("OW_DUMP_W6_10_PNG_DIR").map(std::path::PathBuf::from);
        let save_png = |name: &str, rgba: &[u8]| {
            if let Some(ref dir) = dump_dir {
                let _ = std::fs::create_dir_all(dir);
                if let Ok(png) = ow_assets::png::encode(w, h, rgba) {
                    let _ = std::fs::write(dir.join(name), png);
                }
            }
        };
        let mut boot_snapshots: Vec<(usize, f64, Vec<u8>)> = Vec::new();
        for step in 0..560usize {
            let dt = if step == 0 { 0.25 } else { 1.0 / 30.0 };
            let _ = player.advance(handle, dt).unwrap();
            let _ = driver.sync_after_advance(&mut player, &state, dt).unwrap();
            if matches!(step, 1 | 25 | 90 | 190 | 310 | 420) {
                let f = match player.get_variable(handle, "p1.init._currentframe").unwrap() {
                    AsValue::Number(v) => v,
                    _ => 0.0,
                };
                let title = player.get_variable(handle, "p1.init.titleText.text.text").ok();
                let rgba = readback(&player.render_to_texture(handle).unwrap());
                let diff_vs_pre = region_diff(&pre_echo_rgba, &rgba, 0, 0, w, h);
                let init_band_diff = region_diff(&pre_echo_rgba, &rgba, 120, 340, 1160, 560);
                eprintln!(
                    "[W6-10 WGPU] boot step={step} p1.init.f={f:?} title={title:?} total_diff={diff_vs_pre} init_band_diff={init_band_diff}"
                );
                if step == 90 {
                    save_png("w6_10_boot_health.png", &rgba);
                } else if step == 310 {
                    save_png("w6_10_boot_xp.png", &rgba);
                }
                boot_snapshots.push((step, f, rgba));
            }
            if step > 5 && !driver.is_health_bootup_playing() {
                eprintln!("[W6-10 WGPU] p1.init completed cleanly at step={step}");
                break;
            }
        }
        assert!(
            !driver.is_health_bootup_playing(),
            "p1.init health bootup must finish cleanly"
        );
        // Verify animated visible pixel changes in the `p1.init` bootup band across frames!
        assert!(boot_snapshots.len() >= 4, "must capture >= 4 bootup snapshots");
        let band_diffs_vs_pre: Vec<usize> = boot_snapshots
            .iter()
            .map(|(_, _, img)| region_diff(&pre_echo_rgba, img, 120, 340, 1160, 560))
            .collect();
        let max_band_px = band_diffs_vs_pre.iter().copied().max().unwrap_or(0);
        assert!(
            max_band_px >= 500,
            "p1.init must visibly render >= 500 animated pixels in center bootup band, got {band_diffs_vs_pre:?}"
        );
        let inter_frame_diff = region_diff(
            &boot_snapshots[0].2,
            &boot_snapshots[2].2,
            120,
            340,
            1160,
            560,
        );
        assert!(
            inter_frame_diff >= 200,
            "p1.init must visibly animate across frames (step {} vs step {} diff={inter_frame_diff})",
            boot_snapshots[0].0,
            boot_snapshots[2].0
        );

        // Settle 2 ticks post-bootup and capture steady active HUD baseline.
        state.hud_bootup = None;
        for _ in 0..3 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 24.0)
                .unwrap();
        }
        let steady_rgba = readback(&player.render_to_texture(handle).unwrap());
        let steady_diff_vs_pre = region_diff(&pre_echo_rgba, &steady_rgba, 0, 0, w, h);
        eprintln!("[W6-10 WGPU] post_boot_active_hud_diff_vs_pre={steady_diff_vs_pre}");
        assert!(
            steady_diff_vs_pre >= 2_000,
            "completed bootup must reveal active HUD chrome, got {steady_diff_vs_pre}"
        );

        // 3. Trigger `"200xp"` popup and verify:
        //    (a) pure crisp WHITE pixels (R>=220, G>=220, B>=220) with ZERO bright yellow pixels!
        //    (b) downward drop motion toward `p1.xpbar` (`max_y > start_y + 80 px`)!
        //    (c) clean auto-hide to 0 diff pixels in the XP popup band after completion!
        state.xp_popups = vec![(200, 0.0)];
        let mut start_cy: Option<f64> = None;
        let mut max_cy = 0.0_f64;
        let mut total_white_px = 0usize;
        let mut total_yellow_px = 0usize;
        for step in 0..48usize {
            if step == 10 {
                state.xp_popups.clear();
            }
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver
                .sync_after_advance(&mut player, &state, 1.0 / 24.0)
                .unwrap();
            if matches!(step, 0 | 2 | 6 | 14 | 18 | 21 | 44) {
                let rgba = readback(&player.render_to_texture(handle).unwrap());
                let mut white_px = 0usize;
                let mut yellow_px = 0usize;
                let mut sum_y = 0.0_f64;
                let mut sum_n = 0usize;
                for y in 300..650u32 {
                    for x in 360..920u32 {
                        let i = ((y * w + x) * 4) as usize;
                        if rgba[i..i + 4] != steady_rgba[i..i + 4] && rgba[i + 3] > 32 {
                            let (r, g, b) = (rgba[i], rgba[i + 1], rgba[i + 2]);
                            if r >= 220 && g >= 220 && b >= 220 {
                                white_px += 1;
                                sum_y += f64::from(y);
                                sum_n += 1;
                            } else if r > 200 && g > 170 && b < 90 {
                                yellow_px += 1;
                            }
                        }
                    }
                }
                let cy = if sum_n > 0 { sum_y / sum_n as f64 } else { 0.0 };
                let xp_f = player.get_variable(handle, "p1.xp._currentframe").ok();
                let xp_vis = player.get_variable(handle, "p1.xp._visible").ok();
                eprintln!(
                    "[W6-10 WGPU] xp step={step} f={xp_f:?} vis={xp_vis:?} white_px={white_px} yellow_px={yellow_px} centroid_y={cy:?}"
                );
                if step == 2 {
                    save_png("w6_10_xp_white.png", &rgba);
                } else if step == 18 {
                    save_png("w6_10_xp_drop.png", &rgba);
                }
                if step < 30 {
                    total_white_px += white_px;
                    total_yellow_px += yellow_px;
                    if sum_n >= 10 {
                        if start_cy.is_none() {
                            start_cy = Some(cy);
                        }
                        if cy > max_cy {
                            max_cy = cy;
                        }
                    }
                } else if step == 44 {
                    let residual = region_diff(&steady_rgba, &rgba, 360, 300, 920, 620);
                    eprintln!("[W6-10 WGPU] xp post-completion residual_px={residual}");
                    assert_eq!(
                        residual, 0,
                        "XP popup must cleanly disappear after completion (residual={residual})"
                    );
                }
            }
        }
        assert!(
            total_white_px >= 40,
            "200xp popup must render crisp pure-white pixels, got {total_white_px}"
        );
        assert_eq!(
            total_yellow_px, 0,
            "200xp popup must NEVER render bright yellow pixels, got {total_yellow_px}"
        );
        let scy = start_cy.expect("must detect white 200xp glyph centroid");
        assert!(
            max_cy > scy + 80.0,
            "200xp popup must drop smoothly downward toward p1.xpbar (start_y={scy:?}, max_y={max_cy:?})"
        );
    }

    #[test]
    fn w7_4_critical_health_warning_and_pre_boot_mission_tracker_suppression() {
        // 1. Critical health predicate boundary checks (`<= 25%` HP while alive).
        assert!(is_critical_health(10.0, 80.0));
        assert!(is_critical_health(25.0, 100.0));
        assert!(is_critical_health(0.1, 100.0));
        assert!(!is_critical_health(25.1, 100.0));
        assert!(!is_critical_health(0.0, 100.0));
        assert!(!is_critical_health(-5.0, 100.0));
        assert!(!is_critical_health(10.0, 0.0));
        assert!(!is_critical_health(f32::NAN, 100.0));

        // 2. Synthetic SWF with `p1.health`, `p1.MissionNotifications.Module1..6`, and `p1.init`.
        let swf = super::build_synthetic_hud_swf_for_bootup_test();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD_w7_4_crit_tracker.swf",
                swf,
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // Pre-ECHO (`hud_booted == false`): mission tracker MUST NOT populate Module1..6 or show,
        // and critical-health warning stays inactive while HUD is unbooted.
        let mut state = Bl2HudState::default().with_hud_booted(false);
        state.health = 10.0;
        state.max_health = 80.0;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Opening Quest",
            vec![MissionTrackerLine::new("Follow guide", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_critical_health_warning_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "pre-ECHO opening must keep MissionNotifications hidden"
        );
        assert_ne!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string()),
            "pre-ECHO opening must not populate MissionNotifications Module1"
        );

        // Boot HUD with mission tracker still locked (`set_mission_tracker_unlocked(false)`):
        // health bar lands on critical frame 75..=99 (`10/80 -> 88`) and activates warning animation,
        // while MissionNotifications stays cleanly suppressed beneath the minimap!
        driver.set_mission_tracker_unlocked(false);
        assert!(!driver.is_mission_tracker_unlocked());
        state.hud_booted = true;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(
            driver.is_critical_health_warning_active(),
            "10/80 HP on booted HUD must activate critical-health warning indicator"
        );
        assert!(
            driver.has_active_transient_animation(),
            "critical-health warning must keep Ruffle advancing the pulsing red triangle sprite"
        );
        assert_eq!(
            driver.last.health_frame,
            Some(bar_frame_down(10.0 / 80.0)),
            "10/80 HP must land inside Sprite 629 red-triangle frame band (67..=99)"
        );
        assert!(
            driver.last.health_frame.is_some_and(|f| (67..=99).contains(&f)),
            "10/80 HP frame must stay in Sprite 629 critical band (67..=99)"
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "locked mission tracker must keep MissionNotifications hidden after health boot"
        );

        // Barely-alive health (`0.1 / 100.0`) clamps to frame 99 (never 100 which removes Sprite 629).
        state.health = 0.1;
        state.max_health = 100.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            driver.last.health_frame,
            Some(99),
            "barely-alive health must stay on frame 99 so red warning triangle stays mounted"
        );
        assert!(driver.is_critical_health_warning_active());

        // Unlocking mission tracker reveals & populates `p1.MissionNotifications.Module1`, and
        // recovering above 25% HP deactivates the critical-health warning cleanly.
        driver.set_mission_tracker_unlocked(true);
        state.health = 65.0;
        state.max_health = 100.0;
        assert!(driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert!(!driver.is_critical_health_warning_active());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications.Module1.stopFrame")
                .unwrap(),
            AsValue::String("NoMovement".to_string())
        );

        // Objective module bootup (`HudBootupModule::Objective`) suppresses MissionNotifications
        // while playing and restores cleanly on completion.
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Objective, 2));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_objective_bootup_playing());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(false),
            "Objective bootup in flight must hide MissionNotifications until ready"
        );
        assert!(driver.sync_after_advance(&mut player, &state, 5.5).unwrap());
        assert!(!driver.is_objective_bootup_playing());
        assert_eq!(
            player
                .get_variable(handle, "p1.MissionNotifications._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    /// Real-install WGPU HUD pixel proof comparing direct non-sRGB sRGB-space Scaleform HUD
    /// compositing (`ORACLE-LIVE-3` `bEnableGammaCorrection = False`) vs legacy linear-space
    /// blending over bright snow `(128, 128, 128)` and `hud_over_bright.png` sky `(58, 98, 160)`,
    /// plus verifying the 8-direction opaque `0/255` subtitle outline has zero cardinal stem gaps.
    ///
    /// Run with:
    /// `cargo test -p ow-host --lib hud_movie::tests::real_bl2_hud_srgb_compositing_and_subtitle_outline_pixel_proof -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore = "requires installed Borderlands 2 packages (Startup.upk)"]
    fn real_bl2_hud_srgb_compositing_and_subtitle_outline_pixel_proof() {
        use crate::executor::block_on;
        use crate::ui::{Hud3dWarp, UiCompositor, UiScaleMode};
        use ow_ui::movie::MovieDescriptor;
        use std::path::PathBuf;

        let root = std::env::var_os("OW_BL2_ROOT")
            .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                [
                    PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"),
                    PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"),
                ]
                .into_iter()
                .find(|p| p.is_dir())
            })
            .expect("Borderlands 2 install not found (set OW_BL2_ROOT or OPENWILLOW_BL2)");
        let cooked = root.join("WillowGame").join("CookedPCConsole");
        let bundle = ow_assets::swf_movie::convert_hud_bundle(&cooked, None)
            .expect("convert_hud_bundle must succeed on local BL2 install");

        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .expect("GPU adapter required");
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("real bl2 hud srgb pixel proof"),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .expect("wgpu device required");

        let (w, h) = (1280u32, 720u32);
        let (rw, rh) = (w * 2, h * 2);
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            (rw, rh),
        )
        .expect("new_wgpu");

        let (lifted_hud_swf, lifted_glow_count) = crate::ui::lift_swf_small_dark_glow_filters(
            &bundle.hud_swf,
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX,
        )
        .expect("lift_swf_small_dark_glow_filters must succeed on real HUD.swf");
        println!(
            "Lifted {lifted_glow_count} small dark outer GlowFilter tags in HUD.swf to blur={} px (UNVERIFIED Ruffle calibration)",
            crate::ui::HUD_RUFFLE_DARK_GLOW_LIFT_BLUR_PX
        );
        assert!(
            lifted_glow_count > 0,
            "expected at least one dark outer blur=2 GlowFilter tag in real HUD.swf"
        );
        let desc = MovieDescriptor::new("UI_HUD/HUD.swf", lifted_hud_swf);
        let handle = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets)
            .expect("load real HUD.swf");
        let _ = player.set_scale_mode(handle, UiScaleMode::ExactFit);

        let mut driver = Bl2HudDriver::new(handle);
        driver.set_gpu_hud_warp(true);
        driver.set_use_screen_space_vog_overlay(true);

        let mut state = Bl2HudState::default();
        state.health = 163_264.0;
        state.max_health = 163_264.0;
        state.shield = Some(49_372.0);
        state.max_shield = Some(49_372.0);
        state.weapon_out = true;
        state.level = 55;
        state.xp_fraction = 0.08;
        state.ammo_in_clip = 54;
        state.ammo_clip_size = 64;
        state.ammo_reserve = Some(914);
        state.grenades = 7;
        state.grenades_max = 9;
        state.class_mod_text = "Legendary Siren".to_string();
        state.dialog_subtitle = Some((
            "Angel".to_string(),
            "H I T E O S - Keep moving forward, Vault Hunter!".to_string(),
        ));

        // Pre-warm past `HUD.swf`'s `"INITIALIZING..."` + boot-in white flare (`45` frames,
        // matching `HUD_PREWARM_FRAMES` in `play/ui_layer.rs`).
        for _ in 0..45 {
            driver
                .tick(&mut player, &state, 1.0 / 30.0)
                .expect("HUD tick");
        }
        let hud_view = player
            .render_to_texture_view(handle)
            .expect("render HUD.swf to texture");

        let srgb_to_lin = |c: u8| -> f64 {
            let s = f64::from(c) / 255.0;
            if s <= 0.04045 {
                s / 12.92
            } else {
                ow_core::num::pow_f64((s + 0.055) / 1.055, 2.4)
            }
        };

        let render_and_read = |bg_srgb: [u8; 3], bg_alpha: f64, use_direct_srgb: bool| -> Vec<u8> {
            let (fmt, view_fmts): (wgpu::TextureFormat, &[wgpu::TextureFormat]) = if use_direct_srgb
            {
                (
                    wgpu::TextureFormat::Rgba8UnormSrgb,
                    &[wgpu::TextureFormat::Rgba8Unorm],
                )
            } else {
                (wgpu::TextureFormat::Rgba8Unorm, &[])
            };
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("hud proof target"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: fmt,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
                view_formats: view_fmts,
            });
            let view = tex.create_view(&Default::default());
            let mut comp = UiCompositor::new(&device, fmt);
            let warp = Hud3dWarp::default_bl2_gameplay();
            let _ = comp.update_hud_warp_uniform(&queue, &warp);
            let warp_bg = comp.create_hud_warp_bind_group(&device, &hud_view);

            let clear = if fmt.is_srgb() {
                wgpu::Color {
                    r: srgb_to_lin(bg_srgb[0]),
                    g: srgb_to_lin(bg_srgb[1]),
                    b: srgb_to_lin(bg_srgb[2]),
                    a: bg_alpha,
                }
            } else {
                wgpu::Color {
                    r: f64::from(bg_srgb[0]) / 255.0,
                    g: f64::from(bg_srgb[1]) / 255.0,
                    b: f64::from(bg_srgb[2]) / 255.0,
                    a: bg_alpha,
                }
            };
            let mut enc = device.create_command_encoder(&Default::default());
            drop(enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear hud proof bg"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            comp.encode_hud_warp_bind_group(&mut enc, &view, &warp_bg);

            let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
            let padded = (w * 4).div_ceil(align) * align;
            let rb = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("hud proof readback"),
                size: u64::from(padded) * u64::from(h),
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            enc.copy_texture_to_buffer(
                tex.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &rb,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(padded),
                        rows_per_image: Some(h),
                    },
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            queue.submit([enc.finish()]);
            let slice = rb.slice(..);
            let (tx, rx) = std::sync::mpsc::channel();
            slice.map_async(wgpu::MapMode::Read, move |r| {
                let _ = tx.send(r);
            });
            let _ = device.poll(wgpu::PollType::wait_indefinitely());
            rx.recv().unwrap().unwrap();
            let mapped = slice.get_mapped_range().unwrap();
            let mut out = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                let src_off = (y * padded) as usize;
                let dst_off = (y * w * 4) as usize;
                out[dst_off..dst_off + (w * 4) as usize]
                    .copy_from_slice(&mapped[src_off..src_off + (w * 4) as usize]);
            }
            drop(mapped);
            rb.unmap();
            out
        };

        let lin_to_srgb_u8 = |lin: f64| -> u8 {
            let c = lin.clamp(0.0, 1.0);
            let s = if c <= 0.003_130_8 {
                c * 12.92
            } else {
                1.055 * ow_core::num::pow_f64(c, 1.0 / 2.4) - 0.055
            };
            (s * 255.0).round().clamp(0.0, 255.0) as u8
        };

        // Render raw premultiplied warped HUD over transparent black to compute the exact
        // legacy linear-space BEFORE reference on the identical rendered frame.
        let raw_hud_rgba = render_and_read([0, 0, 0], 0.0, false);
        let simulate_legacy_linear = |bg_srgb: [u8; 3]| -> Vec<u8> {
            let bg_lin = [
                srgb_to_lin(bg_srgb[0]),
                srgb_to_lin(bg_srgb[1]),
                srgb_to_lin(bg_srgb[2]),
            ];
            let mut out = vec![0u8; raw_hud_rgba.len()];
            for (src, dst) in raw_hud_rgba
                .chunks_exact(4)
                .zip(out.chunks_exact_mut(4))
            {
                let a = f64::from(src[3]) / 255.0;
                for c in 0..3 {
                    let src_lin = if a > 1.0e-5 {
                        let unpremul = (f64::from(src[c]) / 255.0 / a).clamp(0.0, 1.0);
                        let lin = if unpremul <= 0.04045 {
                            unpremul / 12.92
                        } else {
                            ow_core::num::pow_f64((unpremul + 0.055) / 1.055, 2.4)
                        };
                        lin * a
                    } else {
                        0.0
                    };
                    dst[c] = lin_to_srgb_u8(src_lin + bg_lin[c] * (1.0 - a));
                }
                dst[3] = 255;
            }
            out
        };

        let measure = |label: &str, rgba: &[u8]| {
            println!("=== {label} ===");
            for (rname, y0, y1, x0, x1) in [
                ("xpbar_full (625..695, 430..850)", 625u32, 695u32, 430u32, 850u32),
                ("lv_digits  (640..695, 440..660)", 640, 695, 440, 660),
                ("health_bar (600..695, 60..280)", 600, 695, 60, 280),
                ("ammo_bar   (600..695, 1000..1240)", 600, 695, 1000, 1240),
                ("subtitle   (530..610, 200..1080)", 530, 610, 200, 1080),
            ] {
                let mut lumas = Vec::new();
                for y in y0..y1 {
                    for x in x0..x1 {
                        let i = ((y * w + x) * 4) as usize;
                        let l = 0.299 * f32::from(rgba[i])
                            + 0.587 * f32::from(rgba[i + 1])
                            + 0.114 * f32::from(rgba[i + 2]);
                        lumas.push(l);
                    }
                }
                lumas.sort_by(|a, b| a.total_cmp(b));
                let n = lumas.len();
                let p1 = lumas[n / 100];
                let p5 = lumas[(n * 5) / 100];
                let p10 = lumas[(n * 10) / 100];
                let lt10_bp = (lumas.iter().filter(|&&v| v < 10.0).count() * 10_000) / n;
                let lt25_bp = (lumas.iter().filter(|&&v| v < 25.0).count() * 10_000) / n;
                let p1_t = (p1 * 10.0).round() as i32;
                let p5_t = (p5 * 10.0).round() as i32;
                let p10_t = (p10 * 10.0).round() as i32;
                println!(
                    "  {rname:32}: p1={}.{} p5={}.{} p10={}.{} <10={}.{:02}% <25={}.{:02}%",
                    p1_t / 10,
                    p1_t % 10,
                    p5_t / 10,
                    p5_t % 10,
                    p10_t / 10,
                    p10_t % 10,
                    lt10_bp / 100,
                    lt10_bp % 100,
                    lt25_bp / 100,
                    lt25_bp % 100,
                );
            }
        };

        let snow_before = simulate_legacy_linear([128, 128, 128]);
        let sky_before = simulate_legacy_linear([58, 98, 160]);
        let snow_rgba = render_and_read([128, 128, 128], 1.0, true);
        let sky_rgba = render_and_read([58, 98, 160], 1.0, true);
        measure("BEFORE legacy linear blend over bright snow (128,128,128)", &snow_before);
        measure("AFTER  direct sRGB   blend over bright snow (128,128,128)", &snow_rgba);
        measure("BEFORE legacy linear blend over oracle sky  (58,98,160)", &sky_before);
        measure("AFTER  direct sRGB   blend over oracle sky  (58,98,160)", &sky_rgba);

        // Save PNGs under repo-root ignored `local/scratch/w8_2_hud_pixel_proof/` for visual inspection.
        let out_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("local")
            .join("scratch")
            .join("w8_2_hud_pixel_proof");
        if std::fs::create_dir_all(&out_dir).is_ok() {
            if let Ok(png) = ow_assets::png::encode(w, h, &sky_rgba) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_sky_srgb.png"), png);
            }
            if let Ok(png) = ow_assets::png::encode(w, h, &sky_before) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_sky_before_linear.png"), png);
            }
            if let Ok(png) = ow_assets::png::encode(w, h, &snow_rgba) {
                let _ = std::fs::write(out_dir.join("ow_hud_over_snow_srgb.png"), png);
            }
        }

        // Verify XP bar border `p5` hits jet-black (`<= 20.0`, vs `56.0` before in linear space)
        // over bright snow `(128,128,128)` AND over oracle sky `(58,98,160)`.
        let xp_p5 = |rgba: &[u8]| -> f32 {
            let mut lumas = Vec::new();
            for y in 625u32..695 {
                for x in 430u32..850 {
                    let i = ((y * w + x) * 4) as usize;
                    lumas.push(
                        0.299 * f32::from(rgba[i])
                            + 0.587 * f32::from(rgba[i + 1])
                            + 0.114 * f32::from(rgba[i + 2]),
                    );
                }
            }
            lumas.sort_by(|a, b| a.total_cmp(b));
            lumas[(lumas.len() * 5) / 100]
        };
        let snow_xp_p5 = xp_p5(&snow_rgba);
        let sky_xp_p5 = xp_p5(&sky_rgba);
        assert!(
            snow_xp_p5 <= 20.0,
            "p1.xpbar p5 over bright snow (128,128,128) must be <= 20.0 (matching BL2 13.8), got {snow_xp_p5}"
        );
        assert!(
            sky_xp_p5 <= 16.0,
            "p1.xpbar p5 over oracle sky (58,98,160) must be <= 16.0 (matching hud_over_bright 10.9), got {sky_xp_p5}"
        );

        // Verify subtitle 8-direction opaque outline produces solid 0/255 jet-black halo around
        // white glyph pixels in ALL 4 cardinal directions (zero stem gaps): check against
        // `sky_rgba` (where sky background is saturated blue `(58, 98, 160)`, `B - R = +102`,
        // cleanly distinguishable from neutral white-to-black AA pixels where `|B - R| <= 12`).
        let mut white_glyph_pixels = 0usize;
        let mut cardinal_sky_gaps = 0usize;
        let mut sub_jet_black_pixels = 0usize;
        for y in 532u32..600 {
            for x in 200u32..1080 {
                let i = ((y * w + x) * 4) as usize;
                let l = 0.299 * f32::from(sky_rgba[i])
                    + 0.587 * f32::from(sky_rgba[i + 1])
                    + 0.114 * f32::from(sky_rgba[i + 2]);
                if l < 2.0 {
                    sub_jet_black_pixels += 1;
                }
                if l > 235.0 {
                    white_glyph_pixels += 1;
                    // No blue sky pixel (`B - R >= 35`) may touch any white glyph pixel cardinally!
                    for (dx, dy) in [(-1i32, 0), (1, 0), (0, -1), (0, 1)] {
                        let nx = (x as i32 + dx) as u32;
                        let ny = (y as i32 + dy) as u32;
                        let ni = ((ny * w + nx) * 4) as usize;
                        let b_minus_r = i32::from(sky_rgba[ni + 2]) - i32::from(sky_rgba[ni]);
                        if b_minus_r >= 35 {
                            cardinal_sky_gaps += 1;
                        }
                    }
                }
            }
        }
        println!(
            "Subtitle outline check over oracle sky: white_px={white_glyph_pixels}, jet_black_0_px={sub_jet_black_pixels}, cardinal_sky_gaps={cardinal_sky_gaps}"
        );
        assert!(
            white_glyph_pixels > 200,
            "expected rendered subtitle white glyph pixels, got {white_glyph_pixels}"
        );
        assert!(
            sub_jet_black_pixels > 500,
            "expected solid 0/255 jet-black subtitle outline pixels, got {sub_jet_black_pixels}"
        );
        assert_eq!(
            cardinal_sky_gaps, 0,
            "expected 0 cardinal stem gaps touching blue sky"
        );
    }

    #[test]
    fn xp_popup_elastic_frame6_start_stall_kick_f38_recovery_and_bootup_frame2_unstuck() {
        // Synthetic SWF with 38-frame `p1.xp` + 918-frame `p1.init` verifying:
        // 1. Native 38-frame `p1.xp` starts at Frame 6 (elastic 140% pure-white pop-in, zero yellow),
        //    writes ORACLE-LIVE-1 `TEXTFORMAT ... LEADING="6"` `$WillowBody` size 21 `#FFFFFF`,
        //    kicks to Frame 7 if stalled, re-triggers on back-to-back identical kills, and hides cleanly.
        // 2. `p1.init` `"health"` recovers cleanly if stalled on Frame 2 (start frame) without
        //    prematurely revealing core HUD chrome when `hud_booted` flips `false -> true`.
        let swf = {
            const OP_END: u8 = 0x00;
            const OP_POP: u8 = 0x17;
            const OP_GET_VAR: u8 = 0x1C;
            const OP_INIT_OBJECT: u8 = 0x43;
            const OP_GET_MEMBER: u8 = 0x4E;
            const OP_SET_MEMBER: u8 = 0x4F;
            const OP_CALL_METHOD: u8 = 0x52;
            const OP_PUSH: u8 = 0x96;
            const OP_DEFINE_FUNCTION: u8 = 0x9B;

            struct A(Vec<u8>);
            impl A {
                fn op(&mut self, b: u8) { self.0.push(b); }
                fn push_str(&mut self, s: &str) {
                    let mut p = Vec::with_capacity(s.len() + 2);
                    p.push(0); p.extend_from_slice(s.as_bytes()); p.push(0);
                    self.op(OP_PUSH);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p);
                }
                fn push_i32(&mut self, v: i32) {
                    let mut p = [0u8; 5]; p[0] = 7; p[1..5].copy_from_slice(&v.to_le_bytes());
                    self.op(OP_PUSH); self.0.extend_from_slice(&5u16.to_le_bytes()); self.0.extend_from_slice(&p);
                }
                fn init_obj(&mut self, parent: &[&str], name: &str) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(name); self.push_i32(0); self.op(OP_INIT_OBJECT); self.op(OP_SET_MEMBER);
                }
                fn set_i32(&mut self, parent: &[&str], field: &str, v: i32) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(field); self.push_i32(v); self.op(OP_SET_MEMBER);
                }
                fn set_str(&mut self, parent: &[&str], field: &str, v: &str) {
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(field); self.push_str(v); self.op(OP_SET_MEMBER);
                }
                fn attach_recorder(&mut self, parent: &[&str], method: &str, store: &str) {
                    let mut b = A(Vec::new());
                    b.push_str("_root"); b.op(OP_GET_VAR);
                    for seg in parent { b.push_str(seg); b.op(OP_GET_MEMBER); }
                    b.push_str(store); b.push_str("arg"); b.op(OP_GET_VAR); b.op(OP_SET_MEMBER);
                    b.op(OP_END);
                    self.push_str("_root"); self.op(OP_GET_VAR);
                    for seg in parent { self.push_str(seg); self.op(OP_GET_MEMBER); }
                    self.push_str(method);
                    let mut p = Vec::new();
                    p.push(0); p.extend_from_slice(&1u16.to_le_bytes()); p.extend_from_slice(b"arg\0");
                    p.extend_from_slice(&(b.0.len() as u16).to_le_bytes());
                    self.0.push(OP_DEFINE_FUNCTION);
                    self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
                    self.0.extend_from_slice(&p); self.0.extend_from_slice(&b.0); self.op(OP_SET_MEMBER);
                }
            }

            let mut a = A(Vec::new());
            a.push_i32(1); a.push_str("p1"); a.push_i32(2);
            a.push_str("_root"); a.op(OP_GET_VAR); a.push_str("createEmptyMovieClip"); a.op(OP_CALL_METHOD); a.op(OP_POP);

            for clip in ["health", "health_icon", "xpbar", "levelClassMod", "crosshairs", "MissionNotifications"] {
                a.init_obj(&["p1"], clip);
            }
            a.init_obj(&["p1", "crosshairs"], "outer");
            a.init_obj(&["p1"], "xp");
            a.set_i32(&["p1", "xp"], "_totalframes", 38);
            a.set_i32(&["p1", "xp"], "_currentframe", 6);
            a.attach_recorder(&["p1", "xp"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "xp"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "xp"], "xp");
            a.set_str(&["p1", "xp", "xp"], "_name", "xp");
            a.init_obj(&["p1", "xp", "xp"], "xp");

            a.init_obj(&["p1"], "init");
            a.set_i32(&["p1", "init"], "_totalframes", 918);
            a.set_i32(&["p1", "init"], "_currentframe", 2);
            a.attach_recorder(&["p1", "init"], "gotoAndPlay", "playFrame");
            a.attach_recorder(&["p1", "init"], "gotoAndStop", "stopFrame");
            a.init_obj(&["p1", "init"], "titleText");
            a.init_obj(&["p1", "init", "titleText"], "text");
            a.op(OP_END);

            let mut tags = Vec::new();
            tags.extend_from_slice(&((9u16 << 6) | 3).to_le_bytes());
            tags.extend_from_slice(&[0u8, 0, 0]);
            tags.extend_from_slice(&((12u16 << 6) | 0x3F).to_le_bytes());
            tags.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
            tags.extend_from_slice(&a.0);
            tags.extend_from_slice(&(1u16 << 6).to_le_bytes());
            tags.extend_from_slice(&0u16.to_le_bytes());

            let mut body = Vec::new();
            body.push(0x00);
            body.extend_from_slice(&(24u16 << 8).to_le_bytes());
            body.extend_from_slice(&1u16.to_le_bytes());
            body.extend_from_slice(&tags);

            let total_len = (8 + body.len()) as u32;
            let mut out = Vec::with_capacity(total_len as usize);
            out.extend_from_slice(b"FWS"); out.push(8);
            out.extend_from_slice(&total_len.to_le_bytes()); out.extend_from_slice(&body);
            out
        };

        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new("UI_HUD/HUD_xp_bootup_fix.swf", swf))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);

        // 1. Pre-ECHO hidden -> start `Health` bootup while `hud_booted` flips `true`.
        let mut state = Bl2HudState::default().with_hud_booted(false);
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::String("health".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "p1.health._visible").unwrap(),
            AsValue::Bool(false),
            "p1.health must stay hidden while p1.init health bootup is in flight"
        );

        // Simulate `p1.init` stuck on Frame 2 (start_frame) for 0.30 s -> anti-stall kicks to Frame 3!
        assert!(driver.sync_after_advance(&mut player, &state, 0.30).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.init.playFrame").unwrap(),
            AsValue::Number(3.0),
            "p1.init stalled on Frame 2 must kick forward to Frame 3"
        );

        // Advance past F368 -> clean completion restores all HUD chrome including health_icon.
        player.set_variable(handle, "p1.init._currentframe", AsValue::Number(368.0)).unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.10).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert_eq!(player.get_variable(handle, "p1.health._visible").unwrap(), AsValue::Bool(true));
        assert_eq!(player.get_variable(handle, "p1.health_icon._visible").unwrap(), AsValue::Bool(true));

        // 2. Native 38-frame `p1.xp` trigger: starts at Frame 6 (elastic 140% pure-white pop-in).
        state.hud_bootup = None;
        state.xp_popups = vec![(250, 0.0)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(6.0),
            "38-frame native p1.xp must launch at Frame 6 for pure-white elastic pop-in"
        );
        let html = match player.get_variable(handle, "p1.xp.xp.xp.htmlText").unwrap() {
            AsValue::String(s) => s,
            other => panic!("expected htmlText String, got {other:?}"),
        };
        assert!(html.contains("leading=\"6\"") && html.contains("size=\"21\"") && html.contains("250xp"), "got {html}");

        // Stalled on Frame 6 after 0.15 s -> kicks once to Frame 7 so it never freezes.
        assert!(driver.sync_after_advance(&mut player, &state, 0.15).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(7.0),
            "stalled p1.xp on Frame 6 must kick once to Frame 7"
        );

        // Back-to-back identical 250xp kill (queue count rises from 1 -> 2 at age 0.0) re-triggers cleanly.
        player.set_variable(handle, "p1.xp.playFrame", AsValue::Undefined).unwrap();
        state.xp_popups = vec![(250, 0.0), (250, 0.02)];
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp.playFrame").unwrap(),
            AsValue::Number(6.0),
            "back-to-back identical-XP kill must retrigger p1.xp cleanly"
        );

        // Once p1.xp advances to Frame 15 and then wraps past F38 back to Frame 1, it hides immediately.
        player.set_variable(handle, "p1.xp._currentframe", AsValue::Number(15.0)).unwrap();
        assert!(driver.sync_after_advance(&mut player, &state, 0.20).unwrap());
        assert_eq!(player.get_variable(handle, "p1.xp._visible").unwrap(), AsValue::Bool(true));
        player.set_variable(handle, "p1.xp._currentframe", AsValue::Number(1.0)).unwrap();
        state.xp_popups.clear();
        assert!(driver.sync_after_advance(&mut player, &state, 0.10).unwrap());
        assert_eq!(
            player.get_variable(handle, "p1.xp._visible").unwrap(),
            AsValue::Bool(false),
            "p1.xp must hide immediately upon wrapping back to Frame 1"
        );
    }

    #[test]
    fn p1_init_unlocks_mission_tracker_at_f368_and_level_up_triggers_native_swf_banner() {
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&ow_ui::movie::MovieDescriptor::new(
                "UI_HUD/HUD.swf",
                build_synthetic_hud_swf_for_bootup_test(),
            ))
            .unwrap();
        let mut driver = Bl2HudDriver::new(handle);
        driver.set_apply_3d_turn(false);
        driver.set_mission_tracker_unlocked(false);

        let mut state = Bl2HudState::default();
        state.hud_booted = false;
        state.level = 1;
        state.level_up_count = 0;
        state.mission_tracker = Some(MissionTrackerState::new(
            "Synth Mission",
            vec![MissionTrackerLine::new("Follow Claptrap", false, false)],
        ));
        assert!(driver.tick(&mut player, &state, 1.0 / 24.0).unwrap());

        // Opt into 30 fps rate-scaled Health bootup: effective SWF rate scales by 1.25x (30/24 fps)
        // and finishes at 12.39 s aligned with Act 2 end (27.19 s).
        driver.set_use_scaled_health_bootup(true);
        state.hud_booted = true;
        state.hud_bootup = Some(HudBootupHudState::for_module(HudBootupModule::Health, 1));
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 24.0).unwrap());
        assert!(driver.is_health_bootup_playing());
        assert!(!driver.is_mission_tracker_unlocked());
        assert!((driver.effective_swf_advance_dt(1.0) - HUD_BOOTUP_HEALTH_SWF_RATE_SCALE).abs() < 1e-5);

        // A real level-up occurring during Health bootup must be DEFERRED (not swallowed!) and
        // fire cleanly on the exact completion tick.
        state.record_level_up(2);
        assert!(driver.sync_after_advance(&mut player, &state, 0.5).unwrap());
        assert_eq!(driver.level_up_triggers_fired(), 0);

        // Complete at +12.0 s (>= 12.39 s): mission_tracker_unlocked flips AND deferred LEVEL UP! fires!
        assert!(driver.sync_after_advance(&mut player, &state, 12.0).unwrap());
        assert!(!driver.is_health_bootup_playing());
        assert!(
            driver.is_mission_tracker_unlocked(),
            "mission_tracker_unlocked must flip immediately when p1.init completes"
        );
        assert_eq!(
            player.get_variable(handle, "p1.MissionNotifications._visible").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            driver.level_up_triggers_fired(),
            1,
            "level-up recorded during Health bootup must fire on bootup completion instead of being swallowed"
        );
        assert!(driver.has_active_transient_animation());

        // Authentic XP wrap-around single-level advance (2 -> 3 with xp_fraction dropping 0.9 -> 0.1)
        // triggers LEVEL UP!, whereas a save-load level jump (3 -> 25) does NOT fire a spurious banner!
        state.xp_fraction = 0.9;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        state.level = 3;
        state.xp_fraction = 0.1;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(driver.level_up_triggers_fired(), 2);

        state.level = 25;
        state.xp_fraction = 0.0;
        assert!(driver.sync_after_advance(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(
            driver.level_up_triggers_fired(),
            2,
            "save-load level jump (3 -> 25) must NOT trigger spurious LEVEL UP!"
        );

        // Attaching a fresh Bl2HudDriver with an already non-zero level_up_count captures baseline
        // on Frame 0 and NEVER fires a spurious LEVEL UP!.
        let mut fresh_driver = Bl2HudDriver::new(handle);
        fresh_driver.set_apply_3d_turn(false);
        assert!(fresh_driver.tick(&mut player, &state, 1.0 / 30.0).unwrap());
        assert_eq!(fresh_driver.level_up_triggers_fired(), 0);
    }
}
