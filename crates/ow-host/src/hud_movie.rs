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
//!     pickups, `"guns"` frame 8 for equip prompts, `"open"` for doors/close/loot, `"talk"` for turn-in/accept).
//!   - Non-Siren Vault Hunter action-skill HUD frames & icons (`Commando`/`soldier` frame 2, `Gunzerker`/`merc`
//!     frame 3, `Assassin`/`assassin` frame 4, DLC `Mechromancer`/`Psycho` on generic `aa` frame 6),
//!     `p1.activeAbility` non-Siren labels (`soldier_action` 5, `assassin_action` 7, `merc_action` 9, `dlc` 11),
//!     kill-skill buff slots (`p1.triggeredSkills.rush1..5`, labels `triggeredSkills` / `flaskBuff` / `none`,
//!     100-frame downward `cooldown` veil), and shield-break pulse (`p1.shielddown` `"go"`): frame labels and
//!     clip geometry were inspected in `UI_HUD.HUD`, but live in-game parity is **UNVERIFIED**.

use std::collections::BTreeSet;
use std::fmt::Write as _;

use ow_core::num::{cos_f64, sin_f64, tan_f64};
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::down::DownPhase;
use crate::loadout::WeaponFamily;
use crate::sim::{HudSnapshot, LoadoutHudView};
use crate::ui::RuffleMoviePlayer;

#[cfg(test)]
mod tests;

/// Clean-room verification records cited by this module.
pub const HUD_RECORD: &str =
    "docs/verification/HUD_PARITY.md; docs/verification/ACTION_SKILL_HUD.md";

/// Maya's live `p1.character` frame in BL2 (`docs/verification/ACTION_SKILL_HUD.md`).
pub const MAYA_CHARACTER_FRAME: u32 = 6;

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
];

// ------------------------------------------------------------------------------------------------ pure formulas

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

/// Maps a `0.0..=1.0` XP progress fraction to `p1.xpbar` frame `1..=100` (frame `N` is `N%` full).
pub fn xp_frame(fill: f32) -> u32 {
    let clamped = clamp01(fill);
    let frame = (clamped * 100.0).round() as u32;
    frame.clamp(1, 100)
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
        let action = strip_leading_keycap(&normalized);
        let upper = action.to_ascii_uppercase();
        let frame = classify_use_prompt_frame(&upper);
        Self::new(frame, normalized)
    }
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

fn classify_use_prompt_frame(upper_action: &str) -> &'static str {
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

    // 3. Open / Close / Chest / Door.
    if contains_word(upper_action, "OPEN")
        || contains_word(upper_action, "CLOSE")
        || contains_word(upper_action, "LOOT")
    {
        return "open";
    }

    // 4. Shop / Vendor (`CONTROLS.md:156`).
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

    // 5. Fast Travel / Terminal (`01_real_fast_travel_station.png` shows `p1.tools` frame 11 `"computer"`).
    if upper_action.contains("TRAVEL")
        || contains_word(upper_action, "COMPUTER")
        || contains_word(upper_action, "TERMINAL")
    {
        return "computer";
    }

    // 6. Default generic interaction (`CONTROLS.md:157`).
    "use"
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
        }
    }
}

impl Bl2HudState {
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

#[derive(Debug, Clone, Default)]
struct AppliedHudCache {
    class_icon: Option<HudVaultHunterIcon>,
    character_frame: Option<u32>,
    skill_icon_path: Option<String>,
    health_frame: Option<u32>,
    health_text: Option<String>,
    shield_bar: Option<BarTarget>,
    shield_text: Option<String>,
    bullets_bar: Option<BarTarget>,
    ammo_text: Option<String>,
    weapon_outer: Option<u32>,
    weapon_spread: Option<u32>,
    weapon_ammo_icon: Option<u32>,
    grenades_bar: Option<BarTarget>,
    grenade_text: Option<String>,
    xp_frame: Option<u32>,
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
    use_prompt: Option<Option<UsePromptState>>,
    hit_count: Option<u32>,
    level_up_count: Option<u32>,
    show_minimap: Option<bool>,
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
    post_boot_seconds: f32,
    p1_keys: BTreeSet<String>,
    last: AppliedHudCache,
    skill_class_overlay: Option<Bl2HudSkillClassOverlay>,
    active_training: Option<ActiveTrainingText>,
    training_closing: bool,
    active_cash_delta: Option<ActiveCashDelta>,
    cash_closing: bool,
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
            post_boot_seconds: 0.0,
            p1_keys: BTreeSet::new(),
            last: AppliedHudCache::default(),
            skill_class_overlay: None,
            active_training: None,
            training_closing: false,
            active_cash_delta: None,
            cash_closing: false,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] owned/driven by this HUD driver.
    pub fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_framesloaded >= _totalframes`, `_root` has entered `"16_9"`, and `p1._name == "p1"`.
    pub fn is_booted(&self) -> bool {
        self.booted
    }

    /// True once the Scaleform 3D cluster-turn 2D approximation (`hud3d.js`) has been applied to `p1`.
    pub fn is_3d_turn_applied(&self) -> bool {
        self.layout_3d_applied
    }

    /// Enables or disables the 2D 3D-cluster-turn approximation (`true` by default).
    pub fn set_apply_3d_turn(&mut self, enabled: bool) {
        self.apply_3d_turn = enabled;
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

    /// Advances the HUD movie by `delta_seconds`, completes the boot sequence if needed, and diff-pushes
    /// `state` into `p1.*` clips. Returns `Ok(true)` once booted and synced, `Ok(false)` while still
    /// waiting for movie boot.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &Bl2HudState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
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
        }
        self.sync_state(player, state)?;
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

        // Cache direct child names of `p1` so we only touch clips that actually exist in the movie.
        let keys = player.list_keys(self.movie, "p1")?;
        self.avm_calls_total += 1;
        self.p1_keys = keys.into_iter().collect();

        for clip in BOOT_HIDDEN_CLIPS {
            if self.p1_keys.contains(*clip) {
                self.set_bool(player, &format!("p1.{clip}._visible"), false)?;
            }
        }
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
        if self.last.character_frame != Some(char_frame) {
            self.goto_and_stop_frame(player, Some("p1.character"), char_frame)?;
            self.last.character_frame = Some(char_frame);
            // Changing character frame resets `p1.character.cooldown` state, so invalidate icon & cooldown cache.
            self.last.skill_icon_path = None;
            self.last.skill_cooldown_frame = None;
        }
        self.last.class_icon = Some(effective_class_icon);

        // 2. Class action-skill icon (`UI_HUD_AAIcons/AA-<Class>.swf` or DLC `AAIcon-*`).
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

        // 3. Health bar & rounded integer text (`HUD_PARITY.md`).
        let hp_fill = if state.max_health.is_finite() && state.max_health > 0.0 {
            state.health / state.max_health
        } else {
            0.0
        };
        let hp_frame = bar_frame_down(hp_fill);
        if self.last.health_frame != Some(hp_frame) {
            self.goto_and_stop_frame(player, Some("p1.health"), hp_frame)?;
            self.last.health_frame = Some(hp_frame);
        }
        let hp_text = format_rounded_pool(state.health);
        if self.last.health_text.as_deref() != Some(hp_text.as_str()) {
            self.set_text_field(player, "p1.health.health_disp", &hp_text)?;
            self.last.health_text = Some(hp_text);
        }

        // 4. Shield bar & rounded integer text (`"none"` when no shield equipped).
        let (sh_target, sh_text) = match (state.shield, state.max_shield) {
            (Some(sh), Some(max_sh)) if max_sh.is_finite() && max_sh > 0.0 => (
                BarTarget::Frame(bar_frame_down(sh / max_sh)),
                Some(format_rounded_pool(sh)),
            ),
            _ => (BarTarget::Label("none"), None),
        };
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
            }
            self.last.second_wind_count = self.last.second_wind_count.max(state.second_wind_count);
        }
        self.last.second_wind_active = state.second_wind_active;

        // 10. Mission tracker (`p1.MissionNotifications.Module1..6`).
        if self.last.mission_tracker.as_ref() != Some(&state.mission_tracker) {
            self.apply_mission_tracker(player, state.mission_tracker.as_ref())?;
            self.last.mission_tracker = Some(state.mission_tracker.clone());
        }

        // 11. Interaction / use prompt (`p1.tools` + bound `desc` variable).
        if self.last.use_prompt.as_ref() != Some(&state.use_prompt) {
            if self.p1_keys.contains("tools") {
                match state.use_prompt.as_ref() {
                    Some(prompt)
                        if !prompt.frame.trim().is_empty()
                            && !prompt.frame.eq_ignore_ascii_case("none") =>
                    {
                        self.goto_and_stop_label(player, Some("p1.tools"), &prompt.frame)?;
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
            self.last.use_prompt = Some(state.use_prompt.clone());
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
                }
                self.last.hit_count = Some(state.hit_count);
            }
            _ => {}
        }
        match self.last.level_up_count {
            None => {
                self.last.level_up_count = Some(state.level_up_count);
            }
            Some(prev) if state.level_up_count > prev => {
                self.goto_and_stop_label(player, Some("p1.levelup"), "stop")?;
                self.goto_and_play_label(player, Some("p1.levelup"), "go")?;
                self.last.level_up_count = Some(state.level_up_count);
            }
            _ => {}
        }

        // 13. Minimap visibility toggle (hide until a tactical map movie is wired).
        if self.last.show_minimap != Some(state.show_minimap) && self.p1_keys.contains("minimapEcho")
        {
            self.set_bool(player, "p1.minimapEcho._visible", state.show_minimap)?;
            self.last.show_minimap = Some(state.show_minimap);
        }

        // 14. Native BL2 ECHO training text box (`p1.training`) & cash delta (`p1.slotmachine` + `p1.moneyRemoval`).
        self.sync_training_text(player)?;
        self.sync_cash_delta(player)?;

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

    /// Applies the Scaleform 3D cluster-turn 2D stand-in (`tools/hud_overlay/hud3d.js`, **UNVERIFIED**)
    /// once after `p1` and `p1.character` have settled.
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
            self.set_number(player, &format!("{clip}._x"), (proj.x0 - p1x) / HUD_3D_SCALE)?;
            self.set_number(player, &format!("{clip}._y"), (proj.y0 - p1y) / HUD_3D_SCALE)?;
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
            turned.push(name);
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
                    self.goto_and_stop_label(player, Some(&module), "NoMovement")?;
                    self.goto_and_stop_label(player, Some(&format!("{module}.inner")), inner_label)?;
                    if let Some(txt) = text {
                        self.set_text_field(player, &format!("{module}.inner.text"), txt)?;
                    }
                }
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
