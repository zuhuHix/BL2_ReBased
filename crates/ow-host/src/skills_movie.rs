//! Owner: lane SK2-NATIVE-BL2-SKILLS-MOVIE-PARITY (`lane/sk2-native-bl2-skills-movie-parity`);
//! extended by lane W1-MAYA-SKILLS (`lane/w1-maya-skills-3-tree-parity`).
//! Native Borderlands 2 Scaleform `UI_StatusMenu.StatusMenu` `"skills"` frame driver for
//! `ow-host --play` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::skill_tree::SkillTreeBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room Rust port built from:
//! - `tools/hud_overlay/skills.js` (Scaleform AVM1 interface for `UI_StatusMenu.StatusMenu`
//!   `"skills"` frame: `SetCharacter`, `SetSkillPoints`, `SetAllSkillIconsInvisible`, `SetTreeName`,
//!   `SetCellVisible`, `SetBranchProgression`, `PROGRESS_FRAMES`, `Cell.SetState`, `loadMovie`,
//!   `overclocked._visible`, `$WillowBody` `13px` rank text, `ActiveAbility.BackgroundState` +
//!   untinted `owIcon`, `BubbleSortBranchDepths`, `TweenBranch` 2D perspective projection,
//!   `SKILLS_LAYOUT`, `PLATE_HOME`, `applyInfoCard`, `[Q]` overview mode, `getBounds` hit-testing,
//!   and ~7.24-degree 3D tilt)
//! - `tools/hud_overlay/skill_info.js` (`InformationBox.SetInfo` HTML builder)
//! - `tools/hud_overlay/menu3d.js` (`FOCAL_LENGTH = 1229.0` perspective projection)
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - All Scaleform clip paths, layout fits (`SKILLS_LAYOUT`, `PLATE_HOME`, `CARD_Y_STRETCH`,
//!   `PLATE_UP`, `PERSPECTIVE = 13200`, `TREE_STRETCH_Y = 1.07`, `PROJECTION = (-209, 12)`,
//!   `OVERVIEW_POSES`, `OVERVIEW_SHIFT`, `PROGRESS_FRAMES`), host default hex colours
//!   (`#FF9A1F`, `#4CE05A`, `#8A929A`, `#33FFFF`, `#E6F2FA`), `overclocked` outline gating,
//!   and Ruffle 0.7.1 presentation rules in this module are **UNVERIFIED** in the running game
//!   (derived from static captures, converted movie probes, and our clean-room JS prototype).
//! - Per `AGENTS.md` rule 1, no game-derived descriptions, stat tables, or colour tables are
//!   embedded in this file; all localized text, icons, portraits, and stat lines come at runtime
//!   from the player's installed Borderlands 2 packages via `ow_assets::skill_tree`.

use std::collections::BTreeMap;
use std::path::Path;

use ow_assets::skill_tree::{SkillStatLine, SkillTreeBundle, SkillTreeStrings, VaultHunterId};
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::inventory_movie::status_tabs::{
    ACTION_SKILL_TREE_INDEX, MAYA_TREE_COUNT, MayaSkillTreeState, POINTS_PER_TIER,
    SKILL_TRAINING_LEVEL, SkillBranchDesc, SkillNodeDesc, SkillSpendError, StatusMenuTab,
    point_in_rect,
};
use crate::inventory_movie::escape_flash_html;
use crate::pause_movie::VaultHunterClass;
use crate::skill_effects::{LiveMayaSkillModifiers, MayaSkillId, SkillEffectModifiers};
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification records cited by this module.
pub const SKILLS_MOVIE_RECORD: &str =
    "tools/hud_overlay/skills.js; tools/hud_overlay/skill_info.js; tools/hud_overlay/skill_nav.js; tools/hud_overlay/skill_rules.js; tools/hud_overlay/menu3d.js; docs/verification/SKILL_TREE_NAVIGATION.md";

/// Maximum pre-warm frames stepped at 30 fps while booting `StatusMenu.swf` into `"skills"`
/// (`UNVERIFIED` host bound).
pub const SKILLS_PREWARM_FRAMES: u32 = 32;

/// Default Y-axis 3D tilt in degrees for `skills` when a synthetic mock omits `skills._yrotation`
/// (`tools/hud_overlay/menu3d.js:2`; UNVERIFIED).
pub const DEFAULT_SKILLS_Y_ROTATION_DEG: f64 = 7.24;

/// Default settle frames stepped after a branch switch, selection change, or overview toggle so
/// `TweenBranch` (`0.3 s` = 9 frames at 30 fps) and `TweenZPos` (`0.2 s` = 6 frames) finish
/// smoothly before `WindowedUiLayer` returns to 0-render idle caching (`UNVERIFIED` host choice).
pub const SKILLS_TRANSITION_SETTLE_FRAMES: u8 = 12;

// ------------------------------------------------------------------------------------------------ layout & colour constants (UNVERIFIED)

/// `ProgressBackground` frame at the bottom of each tier row (`tools/hud_overlay/skills.js:255`; UNVERIFIED).
pub const PROGRESS_FRAMES: [u32; 6] = [173, 333, 490, 646, 815, 962];

/// 2D Z-projection constants fitted to a real-game capture (`tools/hud_overlay/skills.js:335-339`; UNVERIFIED).
const PERSPECTIVE: f64 = 13_200.0;
const TREE_STRETCH_Y: f64 = 1.07;
const PROJECTION_X: f64 = -209.0;
const PROJECTION_Y: f64 = 12.0;

/// Placement fits measured on a 1280x720 capture (`tools/hud_overlay/skills.js:510-528`; UNVERIFIED).
const HEADER_SCALE: f64 = 1.02;
const HEADER_DY: f64 = 5.0;
const HEADER_CENTRE_X: f64 = 707.0;
const TREES_DX: f64 = 130.0;
const TREES_DY: f64 = 25.0;
const HINT_DX: f64 = 137.0;
const HINT_DY: f64 = 56.0;

const CARD_LEFT: f64 = 210.0;
const CARD_TOP: f64 = 146.0;
const CARD_WIDTH: f64 = 315.0;
const CARD_BOUNDS_SHARE: f64 = 0.867;
const CARD_INSET_LEFT: f64 = 0.0685;
const CARD_INSET_TOP: f64 = 0.0106;
const CARD_Y_STRETCH: f64 = 1.045;
/// Minimum vertical scale ratio (`1.0` = full authored `DescriptionBkgd._yscale`; **UNVERIFIED** visual polish)
/// enforced on `infoWrapper.DescriptionBkgd._yscale` so multi-line descriptions like `Ward` sit cleanly
/// inside the bottom yellow border with breathing room without stretching text or overlapping the Siren portrait.
const CARD_BKGD_MIN_Y_RATIO: f64 = 1.0;
const PLATE_UP: f64 = 22.0;

const PLATE_HOME_X: f64 = 15.85;
const PLATE_HOME_Y: f64 = -238.45;
const PLATE_DX: f64 = 15.0;
const PLATE_DY: f64 = -4.0;
const PLATE_SCALE_X: f64 = 103.0;
const PLATE_SCALE_Y: f64 = 128.0;
const PLATE_DEPTH: f64 = 1040.0;

/// `[Q]` Overview poses (`tools/hud_overlay/skills.js:40-42`; UNVERIFIED).
const OVERVIEW_LOCKED_ALPHA: f64 = 55.0;
const OVERVIEW_SHIFT_X: f64 = 9.0;
const OVERVIEW_SHIFT_Y: f64 = 7.0;

#[derive(Debug, Clone, Copy)]
struct OverviewPose {
    x: f64,
    y: f64,
    sx: f64,
    sy: f64,
}

const OVERVIEW_POSES: [OverviewPose; 3] = [
    OverviewPose { x: -283.0, y: 16.0, sx: 98.6, sy: 92.7 },
    OverviewPose { x: -31.0, y: 17.6, sx: 90.0, sy: 89.7 },
    OverviewPose { x: 206.3, y: 18.7, sx: 85.5, sy: 86.9 },
];

/// Info box font & leading (`SIZE="16"`, `LEADING="-1"`, `FACE="$WillowBody"`, confirmed in live
/// `Borderlands2.exe` `StatusMenuExGFxMovie` `SkillDescription.htmlText` via `bl-sdk`, 2026-12-11).
const DESCRIPTION_SIZE: u32 = 16;
const DESCRIPTION_LEADING: i32 = -1;

/// Live `skills` clip scale percent observed on `Borderlands2.exe` `StatusMenuExGFxMovie`
/// Frame 10 (`_xscale = 93.0, _yscale = 93.0`, 2026-12-11).
pub const SKILLS_STAGE_SCALE_PCT: f64 = 93.0;

/// Footer tooltip line leading confirmed in live `Borderlands2.exe` `StatusMenuExGFxMovie`
/// Frame 10 (`LEADING="-2"`, 2026-12-11).
const SKILL_TOOLTIP_LEADING: i32 = -2;

/// Hex colours for `InformationBox.SetInfo`, grade badges, and footer tooltips:
/// - `SKILL_COLOR_MAXED` (`#00FF00` bright green matching live `Borderlands2.exe`
///   `09_real_status_skills.png` `Cooldown: 13 seconds` and `tabs_live.json`, 2026-12-12) and
///   `SKILL_TOOLTIP_HEX` (`#A4E8F3`, `SIZE="15"`, `LEADING="-2"`, 2026-12-11).
/// - `SKILL_COLOR_CURRENT`, `SKILL_COLOR_LOCKED`, `SKILL_COLOR_CLASS_MOD`, and grade badge colours
///   remain `UNVERIFIED` host defaults.
pub const SKILL_COLOR_CURRENT: &str = "#FF9A1F";
pub const SKILL_COLOR_MAXED: &str = "#00FF00";
pub const SKILL_COLOR_LOCKED: &str = "#8A929A";
pub const SKILL_COLOR_CLASS_MOD: &str = "#33FFFF";
/// Highlight colour for tier-lock requirement hints inside `InformationBox.SetInfo` (`UNVERIFIED`).
pub const SKILL_COLOR_TIER_LOCK_HINT: &str = "#FF6B6B";
const SKILL_GRADE_DEFAULT_HEX: &str = "E6F2FA";
const SKILL_GRADE_BONUS_HEX: &str = "33FFFF";
const SKILL_TOOLTIP_HEX: &str = "#A4E8F3";

/// Minimum Quick-Change respec cash fee when at least one skill point is invested (`UNVERIFIED`).
pub const RESPEC_MIN_CASH_COST: u32 = 25;
/// Maximum Quick-Change respec cash fee clamp (`UNVERIFIED`).
pub const RESPEC_MAX_CASH_COST: u32 = 50_000;
/// Level-squared multiplier for modest Quick-Change respec fee (`UNVERIFIED`).
pub const RESPEC_LEVEL_COST_FACTOR: u32 = 5;

/// Maps a host [`VaultHunterClass`] to its [`ow_assets::skill_tree::VaultHunterId`] across all
/// six playable Borderlands 2 classes (`UNVERIFIED`).
pub const fn vault_hunter_id_for_class(class: VaultHunterClass) -> VaultHunterId {
    match class {
        VaultHunterClass::Siren => VaultHunterId::Siren,
        VaultHunterClass::Commando => VaultHunterId::Commando,
        VaultHunterClass::Gunzerker => VaultHunterId::Gunzerker,
        VaultHunterClass::Assassin => VaultHunterId::Assassin,
        VaultHunterClass::Mechromancer => VaultHunterId::Mechromancer,
        VaultHunterClass::Psycho => VaultHunterId::Psycho,
    }
}

// ------------------------------------------------------------------------------------------------ public types

/// Static localized metadata extracted from [`SkillTreeBundle`] for [`Bl2SkillsDriver`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillsMovieMetadata {
    pub class_name: String,
    pub points_title: String,
    pub portrait_url: String,
    pub strings: SkillTreeStrings,
}

impl SkillsMovieMetadata {
    /// Extracts lightweight display metadata and strings from `bundle` (without cloning SWF bytes).
    pub fn from_bundle(bundle: &SkillTreeBundle) -> Self {
        Self {
            class_name: bundle.class_name.clone(),
            points_title: bundle.points_title.clone(),
            portrait_url: bundle.portrait_url.clone(),
            strings: bundle.strings.clone(),
        }
    }

    /// Clean synthetic metadata used when installed game packages are unavailable (tests / offline fallback).
    pub fn synthetic_default() -> Self {
        Self::synthetic_for_class(VaultHunterClass::Siren)
    }

    /// Clean synthetic metadata for any of the 6 playable Borderlands 2 Vault Hunter classes
    /// (`UNVERIFIED` host fallback; zero game-derived descriptions).
    pub fn synthetic_for_class(class: VaultHunterClass) -> Self {
        let mut strings = SkillTreeStrings::default();
        strings.next_level = "Next Level".to_string();
        strings.spend_point = "[Enter] Spend Point".to_string();
        strings.overview = "[Q] Toggle Overview".to_string();
        strings.close = "[Escape] Close".to_string();
        strings.class_mod_bonus = "+%n %s from Class Mod".to_string();
        strings.class_mod_untrained = "(Requires at least 1 point invested)".to_string();
        strings.point_singular = "point".to_string();
        strings.point_plural = "points".to_string();
        Self {
            class_name: class.class_title().to_ascii_uppercase(),
            points_title: "SKILL POINTS".to_string(),
            portrait_url: String::new(),
            strings,
        }
    }
}

/// Runtime-loaded Maya Skills UI assets: localized metadata, interactive 3-branch tree state,
/// and converted virtual icon/portrait SWF textures (loaded dynamically from installed BL2 packages
/// when available, or clean synthetic fallback for tests; `AGENTS.md` rules 1 & 9).
#[derive(Debug, Clone)]
pub struct LoadedSkillsRuntime {
    pub metadata: SkillsMovieMetadata,
    pub tree: MayaSkillTreeState,
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    pub is_from_installed_packages: bool,
}

impl LoadedSkillsRuntime {
    /// Builds runtime Skills assets directly from an extracted [`SkillTreeBundle`].
    pub fn from_bundle(bundle: &SkillTreeBundle, player_level: u32) -> Self {
        Self {
            metadata: SkillsMovieMetadata::from_bundle(bundle),
            tree: MayaSkillTreeState::from_skill_tree_bundle(bundle, player_level),
            virtual_assets: bundle.virtual_assets.clone(),
            is_from_installed_packages: true,
        }
    }

    /// Builds a clean synthetic 3-branch (`Motion`, `Harmony`, `Cataclysm`) Skills runtime with zero
    /// game-derived payloads for tests and package-free fallback sessions.
    pub fn synthetic_fallback(player_level: u32) -> Self {
        Self::synthetic_fallback_for_class(VaultHunterClass::Siren, player_level)
    }

    /// Computes live [`SkillEffectModifiers`] from the current [`MayaSkillTreeState`].
    pub fn live_skill_modifiers(&self) -> SkillEffectModifiers {
        LiveMayaSkillModifiers::from_skill_tree(&self.tree)
    }

    /// Syncs `target` with the current [`MayaSkillTreeState`], returning `true` when modifiers
    /// or tree revision changed.
    pub fn sync_skill_modifiers(&self, target: &mut SkillEffectModifiers) -> bool {
        sync_skill_modifiers_from_tree(&self.tree, target)
    }

    /// Dispatches a [`SkillsInputAction`] against `self.tree` and immediately synchronizes
    /// `target` with the updated skill tree, returning `(outcome, modifiers_changed)`.
    pub fn handle_input_and_sync_modifiers(
        &mut self,
        action: SkillsInputAction,
        target: &mut SkillEffectModifiers,
    ) -> (SkillsNavOutcome, bool) {
        let outcome = handle_skills_input(&mut self.tree, action);
        let synced = sync_skill_modifiers_from_tree(&self.tree, target);
        (outcome, synced)
    }

    /// Builds a clean synthetic 3-branch Skills runtime for any of the 6 playable Borderlands 2
    /// Vault Hunter classes with zero game-derived payloads (`UNVERIFIED` host fallback).
    pub fn synthetic_fallback_for_class(class: VaultHunterClass, player_level: u32) -> Self {
        let mut tree = MayaSkillTreeState::new_for_class_fallback(class, player_level);
        // Center on middle branch (1) with Action Skill selected, matching `tools/hud_overlay/skills.js:28`.
        let _ = tree.focus_tree(1);
        let _ = tree.select_action_skill();
        Self {
            metadata: SkillsMovieMetadata::synthetic_for_class(class),
            tree,
            virtual_assets: BTreeMap::new(),
            is_from_installed_packages: false,
        }
    }

    /// Loads cooked localized Siren skill names, descriptions, per-grade stat lines, and converted
    /// icon/portrait SWFs dynamically from `cooked_dir` (and optional `loc_dir`), falling back
    /// cleanly to [`Self::synthetic_fallback`] if packages are absent or unreadable.
    pub fn load_from_installed_or_fallback(
        cooked_dir: Option<&Path>,
        loc_dir: Option<&Path>,
        player_level: u32,
    ) -> Self {
        Self::load_for_class_or_fallback(VaultHunterClass::Siren, cooked_dir, loc_dir, player_level)
    }

    /// Loads cooked localized skill names, descriptions, per-grade stat lines, and converted
    /// icon/portrait SWFs dynamically for any of the 6 playable Vault Hunter classes from
    /// `cooked_dir` (and optional `loc_dir`), falling back cleanly to
    /// [`Self::synthetic_fallback_for_class`] if packages are absent or unreadable (`UNVERIFIED`).
    pub fn load_for_class_or_fallback(
        class: VaultHunterClass,
        cooked_dir: Option<&Path>,
        loc_dir: Option<&Path>,
        player_level: u32,
    ) -> Self {
        if let Some(dir) = cooked_dir
            && dir.is_dir()
            && let Ok(bundle) = ow_assets::skill_tree::extract_vault_hunter_skill_tree_bundle(
                dir,
                loc_dir,
                vault_hunter_id_for_class(class),
            )
        {
            return Self::from_bundle(&bundle, player_level);
        }
        Self::synthetic_fallback_for_class(class, player_level)
    }
}

/// Directional input matching `SkillTreeGFxObject.Navigate` (`0 = Up`, `1 = Down`, `2 = Left`, `3 = Right`;
/// `docs/verification/SKILL_TREE_NAVIGATION.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillsNavDirection {
    Up = 0,
    Down = 1,
    Left = 2,
    Right = 3,
}

/// Unified keyboard & controller actions for the `UI_StatusMenu` `"skills"` screen
/// (`docs/verification/SKILL_TREE_NAVIGATION.md`; `UNVERIFIED` host mapping).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SkillsInputAction {
    NavUp,
    NavDown,
    NavLeft,
    NavRight,
    PrevBranch,
    NextBranch,
    SpendPoint,
    RespecAll,
    ToggleOverview,
}

/// Result of dispatching a [`SkillsInputAction`] against [`MayaSkillTreeState`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillsNavOutcome {
    Moved,
    BranchSwitched(usize),
    Spent { new_rank: u8 },
    SpendRefused(SkillSpendError),
    Respecced { refunded_points: u32 },
    OverviewToggled(bool),
    Ignored,
}

/// Per-tier lock and progression visual snapshot for one branch (`0/5/10/15/20/25` cumulative gate).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TierLockVisual {
    pub tier: usize,
    pub required_points: u32,
    pub points_spent: u32,
    pub unlocked: bool,
    pub overview_alpha: f64,
    pub progress_frame: u32,
}

/// Reason why a hovered or selected skill node cannot currently accept a skill point (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TierLockReason {
    /// Player has not reached Level 5 (`SKILL_TRAINING_LEVEL`) to earn their first skill point.
    LevelTooLow {
        current_level: u32,
        required_level: u32,
    },
    /// Class Action Skill must be unlocked first (1 point) before branch tiers open.
    ActionSkillRequired {
        action_skill_name: String,
    },
    /// Target tier requires additional invested points in `tree_name`.
    NeedBranchPoints {
        tree_name: String,
        tier: usize,
        current_points: u32,
        required_points: u32,
        points_needed: u32,
    },
}

/// Human-readable tier-lock progress preview shown in the skill info box when hovering a locked
/// node (`UNVERIFIED` host UI polish).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TierLockPreview {
    pub reason: TierLockReason,
    /// Clear requirement hint (e.g. `"Need 3 more points in Motion to unlock"`).
    pub message: String,
}

/// Formats a tier-lock point-progress hint (`"Need N more point(s) in <Tree> to unlock"`), or
/// returns `None` once `current_points >= required_points` (`UNVERIFIED`).
pub fn format_tier_lock_progress(
    tree_name: &str,
    current_points: u32,
    required_points: u32,
) -> Option<String> {
    if current_points >= required_points {
        return None;
    }
    let needed = required_points - current_points;
    let unit = if needed == 1 { "point" } else { "points" };
    let tree = tree_name.trim();
    if tree.is_empty() {
        Some(format!("Need {needed} more {unit} in this tree to unlock"))
    } else {
        Some(format!("Need {needed} more {unit} in {tree} to unlock"))
    }
}

/// Computes the [`TierLockPreview`] explaining why `(branch_idx, node_idx)` is currently locked,
/// or `None` if the node's tier (or Action Skill) is already unlocked (`UNVERIFIED`).
pub fn tier_lock_preview_for_node(
    skills: &MayaSkillTreeState,
    branch_idx: usize,
    node_idx: usize,
) -> Option<TierLockPreview> {
    if branch_idx == ACTION_SKILL_TREE_INDEX {
        if !skills.action_skill_unlocked()
            && skills.player_level() < SKILL_TRAINING_LEVEL
            && skills.available_points() == 0
        {
            let current_level = skills.player_level();
            let action_name = skills.action_skill().name.as_str();
            return Some(TierLockPreview {
                reason: TierLockReason::LevelTooLow {
                    current_level,
                    required_level: SKILL_TRAINING_LEVEL,
                },
                message: format!(
                    "Reach Level {SKILL_TRAINING_LEVEL} to unlock {action_name} (currently Level {current_level})"
                ),
            });
        }
        return None;
    }

    let branch = skills.branches().get(branch_idx)?;
    let node = branch.nodes.get(node_idx)?;

    if !skills.action_skill_unlocked() {
        let action_name = skills.action_skill().name.clone();
        if skills.player_level() < SKILL_TRAINING_LEVEL && skills.available_points() == 0 {
            let current_level = skills.player_level();
            return Some(TierLockPreview {
                reason: TierLockReason::LevelTooLow {
                    current_level,
                    required_level: SKILL_TRAINING_LEVEL,
                },
                message: format!(
                    "Reach Level {SKILL_TRAINING_LEVEL} and unlock {action_name} to open {}",
                    branch.name
                ),
            });
        }
        return Some(TierLockPreview {
            reason: TierLockReason::ActionSkillRequired {
                action_skill_name: action_name.clone(),
            },
            message: format!("Unlock {action_name} first (1 point) to open {}", branch.name),
        });
    }

    let required_points = branch.tier_required_points(node.tier);
    let current_points = branch.points_spent();
    if current_points < required_points {
        let points_needed = required_points - current_points;
        let message = format_tier_lock_progress(&branch.name, current_points, required_points)
            .unwrap_or_default();
        return Some(TierLockPreview {
            reason: TierLockReason::NeedBranchPoints {
                tree_name: branch.name.clone(),
                tier: node.tier,
                current_points,
                required_points,
                points_needed,
            },
            message,
        });
    }

    None
}

/// Computes the additional points needed in `branch` to unlock `tier` (`0` once already unlocked;
/// saturating & overflow-safe; `UNVERIFIED`).
pub fn points_needed_for_tier(branch: &SkillBranchDesc, tier: usize) -> u32 {
    branch
        .tier_required_points(tier)
        .saturating_sub(branch.points_spent())
}

/// Computes the [`TierLockPreview`] for whichever skill node (Action Skill or tree cell) is
/// currently highlighted in `skills`, or `None` when unlocked (`UNVERIFIED`).
pub fn selected_tier_lock_preview(skills: &MayaSkillTreeState) -> Option<TierLockPreview> {
    if skills.is_action_skill_selected() {
        tier_lock_preview_for_node(skills, ACTION_SKILL_TREE_INDEX, 0)
    } else {
        tier_lock_preview_for_node(skills, skills.selected_tree(), skills.cursor_index())
    }
}

/// Computes Quick-Change skill-tree respec refund & modest level-scaled cash cost:
/// returns `(refunded_points, cash_cost)` where `(0, 0)` is returned when `invested_points == 0`
/// (`UNVERIFIED` host stand-in formula).
pub const fn compute_respec_refund(invested_points: u32, player_level: u32) -> (u32, u32) {
    if invested_points == 0 {
        return (0, 0);
    }
    let lvl = if player_level < 1 {
        1u64
    } else if player_level > 80 {
        80u64
    } else {
        player_level as u64
    };
    let raw = lvl * lvl * (RESPEC_LEVEL_COST_FACTOR as u64);
    let cost = if raw < RESPEC_MIN_CASH_COST as u64 {
        RESPEC_MIN_CASH_COST
    } else if raw > RESPEC_MAX_CASH_COST as u64 {
        RESPEC_MAX_CASH_COST
    } else {
        raw as u32
    };
    (invested_points, cost)
}

/// Snapshot of a pending or simulated Quick-Change skill-tree respec (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RespecSummary {
    pub invested_points: u32,
    pub refunded_points: u32,
    pub cash_cost: u32,
    pub player_cash: u32,
    pub can_afford: bool,
}

impl RespecSummary {
    /// Computes the respec summary for `skills` against the player's current `player_cash`.
    pub fn for_tree(skills: &MayaSkillTreeState, player_cash: u32) -> Self {
        Self::from_invested(
            skills.total_points_spent(),
            skills.player_level(),
            player_cash,
        )
    }

    /// Single-call pure builder from raw `(invested_points, player_level, player_cash)` counts
    /// for Quick-Change Respec UI panels (`UNVERIFIED`).
    pub const fn from_invested(invested_points: u32, player_level: u32, player_cash: u32) -> Self {
        let (refunded_points, cash_cost) = compute_respec_refund(invested_points, player_level);
        let can_afford = player_cash >= cash_cost;
        Self {
            invested_points,
            refunded_points,
            cash_cost,
            player_cash,
            can_afford,
        }
    }

    /// True when at least one point is invested and the player can afford the respec fee.
    pub const fn can_respec(&self) -> bool {
        self.refunded_points > 0 && self.can_afford
    }

    /// Concise Flash-escaped `$WillowBody` HTML status line for Quick-Change Respec panels
    /// (`UNVERIFIED` host markup).
    pub fn format_panel_html(&self) -> String {
        let color = if self.refunded_points == 0 {
            SKILL_COLOR_LOCKED
        } else if !self.can_afford {
            SKILL_COLOR_TIER_LOCK_HINT
        } else {
            SKILL_COLOR_CURRENT
        };
        format!(
            "<font face=\"$WillowBody\" size=\"14\" color=\"{color}\">{}</font>",
            escape_flash_html(&self.prompt_text())
        )
    }

    /// Concise prompt or refusal string suitable for the Skills footer bar (`UNVERIFIED`).
    pub fn prompt_text(&self) -> String {
        if self.refunded_points == 0 {
            "No skill points invested to respec".to_string()
        } else if !self.can_afford {
            format!(
                "Respec requires ${} (have ${})",
                self.cash_cost, self.player_cash
            )
        } else {
            let unit = if self.refunded_points == 1 {
                "point"
            } else {
                "points"
            };
            format!(
                "Respec {} {unit} for ${}? [Enter] Confirm   [Escape] Cancel",
                self.refunded_points, self.cash_cost
            )
        }
    }
}

/// Two-step confirmation state machine for Quick-Change skill respec (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RespecConfirmState {
    #[default]
    Idle,
    AwaitingConfirm(RespecSummary),
}

impl RespecConfirmState {
    /// Requests a respec confirmation for `skills` and `player_cash`. Transitions to
    /// [`Self::AwaitingConfirm`] only when points are invested and affordable; returns the summary.
    pub fn request(&mut self, skills: &MayaSkillTreeState, player_cash: u32) -> RespecSummary {
        let summary = RespecSummary::for_tree(skills, player_cash);
        if summary.can_respec() {
            *self = RespecConfirmState::AwaitingConfirm(summary);
        } else {
            *self = RespecConfirmState::Idle;
        }
        summary
    }

    /// Cancels any pending respec confirmation. Returns `true` if state transitioned to `Idle`.
    pub fn cancel(&mut self) -> bool {
        if matches!(self, RespecConfirmState::AwaitingConfirm(_)) {
            *self = RespecConfirmState::Idle;
            true
        } else {
            false
        }
    }

    /// Executes the pending respec, re-validating invested points and cash affordability before
    /// deducting `cash_cost` and refunding all points. Returns `Some(executed_summary)` on success.
    pub fn confirm(
        &mut self,
        skills: &mut MayaSkillTreeState,
        player_cash: &mut u32,
    ) -> Option<RespecSummary> {
        if !matches!(self, RespecConfirmState::AwaitingConfirm(_)) {
            return None;
        }
        *self = RespecConfirmState::Idle;
        let summary = RespecSummary::for_tree(skills, *player_cash);
        if !summary.can_respec() {
            return None;
        }
        *player_cash = player_cash.saturating_sub(summary.cash_cost);
        let _ = skills.set_overview_mode(false);
        let actual_refunded = skills.refund_all();
        let _ = skills.select_action_skill();
        Some(RespecSummary {
            refunded_points: actual_refunded,
            player_cash: *player_cash,
            ..summary
        })
    }

    /// Returns the pending [`RespecSummary`] when awaiting confirmation.
    pub const fn pending(&self) -> Option<RespecSummary> {
        match *self {
            RespecConfirmState::Idle => None,
            RespecConfirmState::AwaitingConfirm(s) => Some(s),
        }
    }

    /// True while awaiting user confirmation of a skill respec.
    pub const fn is_awaiting_confirm(&self) -> bool {
        matches!(self, RespecConfirmState::AwaitingConfirm(_))
    }
}

/// Formats a live skill rank badge (`"N/5"`, `"N/1"`, or boosted Class Mod `"M/5"` clamped to
/// `MAX_BOOSTED_SKILL_RANK = 11`) and reports whether the cyan `overclocked` Class Mod highlight
/// applies (only when `rank >= 1 && effective_rank > rank`).
pub fn format_rank_badge(rank: u8, bonus: u8, max_rank: u8) -> (String, bool) {
    let badge = evaluate_rank_badge(rank, bonus, max_rank);
    (badge.text, badge.is_boosted)
}

/// Structured live effective-rank display for a skill cell, including crisp cyan/blue Class Mod
/// boost tint (`#33FFFF`) when `invested_rank >= 1 && bonus > 0` (`#1368` base `>= 1` rule;
/// `UNVERIFIED` host UI styling).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRankBadgeDisplay {
    pub text: String,
    pub invested_rank: u8,
    pub active_bonus: u8,
    pub effective_rank: u8,
    pub max_rank: u8,
    pub is_boosted: bool,
    /// Hex colour without leading `#` (`"33FFFF"` cyan/blue when boosted, `"E6F2FA"` default).
    pub hex_color: &'static str,
}

/// Evaluates a skill cell's live effective-rank badge (`e.g. "8/5"` in crisp cyan/blue tint when
/// boosted above invested rank via Class Mod, enforcing the `#1368` base `>= 1` rule and clamping
/// effective rank to `MAX_BOOSTED_SKILL_RANK` = 11; `UNVERIFIED`).
pub fn evaluate_rank_badge(rank: u8, bonus: u8, max_rank: u8) -> SkillRankBadgeDisplay {
    let max_display = max_rank.max(1);
    let rank_cap = if max_display == 1 {
        1
    } else {
        crate::skill_effects::MAX_BOOSTED_SKILL_RANK
    };
    let active_bonus = if rank >= 1 && max_display > 1 { bonus } else { 0 };
    let effective_rank = rank.saturating_add(active_bonus).min(rank_cap);
    let is_boosted = rank >= 1 && effective_rank > rank;
    let hex_color = if is_boosted {
        SKILL_GRADE_BONUS_HEX
    } else {
        SKILL_GRADE_DEFAULT_HEX
    };
    SkillRankBadgeDisplay {
        text: format!("{effective_rank}/{max_display}"),
        invested_rank: rank,
        active_bonus: effective_rank.saturating_sub(rank),
        effective_rank,
        max_rank: max_display,
        is_boosted,
        hex_color,
    }
}

/// Formats a skill cell's live effective-rank badge as Scaleform Flash HTML, tinting Class Mod
/// boosted ranks (e.g. `8/5`) in crisp cyan/blue (`#33FFFF`) only when `rank >= 1 && bonus > 0`
/// (`UNVERIFIED` host UI polish).
pub fn format_rank_badge_html(rank: u8, bonus: u8, max_rank: u8) -> String {
    let badge = evaluate_rank_badge(rank, bonus, max_rank);
    if badge.is_boosted {
        format!("<font color='#{}'><b>{}</b></font>", badge.hex_color, badge.text)
    } else {
        format!("<font color='#{}'>{}</font>", badge.hex_color, badge.text)
    }
}

/// Formats a plain-text `+COM` boosted-rank breakdown (`"5 + 6 = 11/5"` when `base_rank >= 1`
/// and `com_bonus > 0`, enforcing `MAX_BOOSTED_SKILL_RANK = 11` and the `#1368` base `>= 1` rule;
/// `UNVERIFIED` host tooltip formatter).
pub fn format_com_boosted_rank_plain(base_rank: u8, com_bonus: u8, max_rank: u8) -> String {
    let max_display = max_rank.max(1);
    if base_rank == 0 {
        if com_bonus > 0 {
            return format!("0/{max_display} (+{com_bonus} inactive; invest 1 point)");
        }
        return format!("0/{max_display}");
    }
    if max_display == 1 {
        return "1/1".to_string();
    }
    if com_bonus == 0 {
        return format!("{base_rank}/{max_display}");
    }
    let total = base_rank
        .saturating_add(com_bonus)
        .min(crate::skill_effects::MAX_BOOSTED_SKILL_RANK);
    let active_com = total.saturating_sub(base_rank);
    if active_com == 0 {
        format!("{base_rank}/{max_display}")
    } else {
        format!("{base_rank} + {active_com} = {total}/{max_display}")
    }
}

/// Formats a Scaleform Flash HTML `+COM` boosted-rank tooltip accented with `#33FFFF` cyan when
/// Class Mod points are active (`e.g. <font color='#33FFFF'>5 + 6 = 11/5</font>`; `UNVERIFIED`).
pub fn format_com_boosted_rank_tooltip(base_rank: u8, com_bonus: u8, max_rank: u8) -> String {
    let max_display = max_rank.max(1);
    let plain = format_com_boosted_rank_plain(base_rank, com_bonus, max_display);
    if base_rank >= 1 && max_display > 1 && com_bonus > 0 {
        let total = base_rank
            .saturating_add(com_bonus)
            .min(crate::skill_effects::MAX_BOOSTED_SKILL_RANK);
        if total > base_rank {
            return format!(
                "<font color='{SKILL_COLOR_CLASS_MOD}'><b>{}</b></font>",
                escape_flash_html(&plain)
            );
        }
    }
    if base_rank == 0 && com_bonus > 0 {
        return format!(
            "<font color='{SKILL_COLOR_LOCKED}'>0/{max_display}</font> <font color='{SKILL_COLOR_CLASS_MOD}'>(+{com_bonus} inactive; invest 1 point)</font>"
        );
    }
    let color = if base_rank >= max_display {
        SKILL_COLOR_MAXED
    } else if base_rank > 0 {
        SKILL_COLOR_CURRENT
    } else {
        "#E6F2FA"
    };
    format!(
        "<font color='{color}'>{}</font>",
        escape_flash_html(&plain)
    )
}

/// Live Maya Phaselock cooldown/duration summary card ready for tooltip or panel rendering
/// (`UNVERIFIED` host UI card).
#[derive(Debug, Clone, PartialEq)]
pub struct PhaselockSummaryCard {
    pub title: &'static str,
    pub duration_sec: f32,
    pub base_duration_sec: f32,
    pub cooldown_sec: f32,
    pub base_cooldown_sec: f32,
    pub thoughtlock_active: bool,
    pub active_augments: Vec<&'static str>,
    pub plain_summary: String,
    pub flash_html: String,
}

fn format_tenths_sec(value: f32) -> String {
    let safe = if value.is_finite() {
        value.clamp(0.0, 999.9)
    } else {
        0.0
    };
    let tenths = (safe * 10.0 + 0.5) as u32;
    format!("{}.{}s", tenths / 10, tenths % 10)
}

/// Builds a live [`PhaselockSummaryCard`] from `skills`, collecting effective duration, cooldown,
/// active augments, plain summary, and Flash HTML (`UNVERIFIED`).
pub fn build_phaselock_summary_card(skills: &MayaSkillTreeState) -> PhaselockSummaryCard {
    compute_phaselock_preview_summary(skills).build_card()
}

/// Live Maya Phaselock cooldown/duration and active-augment preview summary computed directly from
/// [`MayaSkillTreeState`] (`UNVERIFIED` host UI summary).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhaselockPreviewSummary {
    pub label: &'static str,
    pub base_duration_sec: f32,
    pub effective_duration_sec: f32,
    pub base_cooldown_sec: f32,
    pub effective_cooldown_sec: f32,
    pub thoughtlock_active: bool,
    pub converge_active: bool,
    pub helios_rank: u8,
    pub ruin_active: bool,
    pub sweet_release_rank: u8,
    pub sub_sequence_rank: u8,
    pub cloud_kill_active: bool,
}

impl PhaselockPreviewSummary {
    /// Single-call builder computing Maya's live Phaselock preview summary from `skills`
    /// (`UNVERIFIED`).
    pub fn for_tree(skills: &MayaSkillTreeState) -> Self {
        compute_phaselock_preview_summary(skills)
    }

    /// Ordered labels for active Phaselock augment skills (`UNVERIFIED`).
    pub fn active_augment_labels(&self) -> Vec<&'static str> {
        let mut augments = Vec::new();
        if self.converge_active {
            augments.push("Converge");
        }
        if self.helios_rank > 0 {
            augments.push("Helios");
        }
        if self.ruin_active {
            augments.push("Ruin");
        }
        if self.sweet_release_rank > 0 {
            augments.push("Sweet Release");
        }
        if self.sub_sequence_rank > 0 {
            augments.push("Sub-Sequence");
        }
        if self.cloud_kill_active {
            augments.push("Cloud Kill");
        }
        augments
    }

    /// Formats a concise Flash HTML preview line from this summary (`UNVERIFIED`).
    pub fn format_html(&self) -> String {
        let dur_changed = self.effective_duration_sec.is_finite()
            && self.base_duration_sec.is_finite()
            && (self.effective_duration_sec - self.base_duration_sec).abs() > 0.05;
        let cd_changed = self.effective_cooldown_sec.is_finite()
            && self.base_cooldown_sec.is_finite()
            && (self.effective_cooldown_sec - self.base_cooldown_sec).abs() > 0.05;
        let dur_color = if dur_changed {
            SKILL_COLOR_CLASS_MOD
        } else {
            SKILL_COLOR_MAXED
        };
        let cd_color = if cd_changed {
            SKILL_COLOR_CLASS_MOD
        } else {
            SKILL_COLOR_MAXED
        };
        let dur_str = format_tenths_sec(self.effective_duration_sec);
        let cd_str = format_tenths_sec(self.effective_cooldown_sec);
        let mut line = format!(
            "{}: <font color='{dur_color}'>{dur_str}</font> duration | <font color='{cd_color}'>{cd_str}</font> cooldown",
            self.label
        );
        let augments = self.active_augment_labels();
        if !augments.is_empty() {
            line.push_str(&format!(
                "\n<font color='{SKILL_COLOR_CLASS_MOD}'>Active: {}</font>",
                augments.join(", ")
            ));
        }
        line
    }

    /// Builds a complete [`PhaselockSummaryCard`] from this summary without recomputing modifiers
    /// (`UNVERIFIED`).
    pub fn build_card(&self) -> PhaselockSummaryCard {
        let duration_sec = if self.effective_duration_sec.is_finite() {
            self.effective_duration_sec.clamp(0.0, 999.9)
        } else {
            0.0
        };
        let cooldown_sec = if self.effective_cooldown_sec.is_finite() {
            self.effective_cooldown_sec.clamp(0.0, 999.9)
        } else {
            0.0
        };
        let active_augments = self.active_augment_labels();
        let dur_str = format_tenths_sec(duration_sec);
        let cd_str = format_tenths_sec(cooldown_sec);
        let plain_summary = if active_augments.is_empty() {
            format!("{}: {} duration | {} cooldown", self.label, dur_str, cd_str)
        } else {
            format!(
                "{}: {} duration | {} cooldown [{}]",
                self.label,
                dur_str,
                cd_str,
                active_augments.join(", ")
            )
        };
        PhaselockSummaryCard {
            title: self.label,
            duration_sec,
            base_duration_sec: self.base_duration_sec,
            cooldown_sec,
            base_cooldown_sec: self.base_cooldown_sec,
            thoughtlock_active: self.thoughtlock_active,
            active_augments,
            plain_summary,
            flash_html: self.format_html(),
        }
    }

    /// True when any augment, Thoughtlock, duration, or cooldown modification is active.
    pub fn is_modified(&self) -> bool {
        let dur_changed = self.effective_duration_sec.is_finite()
            && self.base_duration_sec.is_finite()
            && (self.effective_duration_sec - self.base_duration_sec).abs() > 0.05;
        let cd_changed = self.effective_cooldown_sec.is_finite()
            && self.base_cooldown_sec.is_finite()
            && (self.effective_cooldown_sec - self.base_cooldown_sec).abs() > 0.05;
        self.thoughtlock_active
            || dur_changed
            || cd_changed
            || !self.active_augment_labels().is_empty()
    }
}

/// Computes Maya's live Phaselock duration, cooldown, and active augment preview directly from
/// `skills` (`UNVERIFIED` host UI summary).
pub fn compute_phaselock_preview_summary(skills: &MayaSkillTreeState) -> PhaselockPreviewSummary {
    let mods = LiveMayaSkillModifiers::from_skill_tree(skills);
    let base_duration_sec = crate::loadout::PHASELOCK_DURATION_SECONDS;
    let base_cooldown_sec = crate::loadout::PHASELOCK_COOLDOWN_SECONDS;
    let effective_duration_sec = mods.phaselock_duration(base_duration_sec);
    let effective_cooldown_sec = mods.phaselock_cooldown(base_cooldown_sec);
    let thoughtlock_active = mods.thoughtlock_active();
    PhaselockPreviewSummary {
        label: if thoughtlock_active {
            "Thoughtlock"
        } else {
            "Phaselock"
        },
        base_duration_sec,
        effective_duration_sec,
        base_cooldown_sec,
        effective_cooldown_sec,
        thoughtlock_active,
        converge_active: mods.effective_rank(MayaSkillId::Converge) > 0,
        helios_rank: mods.effective_rank(MayaSkillId::Helios),
        ruin_active: mods.effective_rank(MayaSkillId::Ruin) > 0,
        sweet_release_rank: mods.effective_rank(MayaSkillId::SweetRelease),
        sub_sequence_rank: mods.effective_rank(MayaSkillId::SubSequence),
        cloud_kill_active: mods.effective_rank(MayaSkillId::CloudKill) > 0,
    }
}

/// Formats a concise Flash HTML preview of Maya's live Phaselock duration & cooldown (highlighting
/// modified values in crisp cyan/green) plus active capstone/gamechanger tags (`UNVERIFIED`).
pub fn format_phaselock_preview_html(skills: &MayaSkillTreeState) -> String {
    compute_phaselock_preview_summary(skills).format_html()
}

/// Returns `true` when the player currently has at least one unspent skill point (`UNVERIFIED`).
pub fn has_unspent_points(skills: &MayaSkillTreeState) -> bool {
    skills.available_points() > 0
}

/// Formats an unspent skill point notification badge (`"1 UNSPENT POINT"` / `"N UNSPENT POINTS"`),
/// returning `None` when `available_points == 0` (`UNVERIFIED` host UI badge wording).
pub fn format_unspent_points_badge(available_points: u32) -> Option<String> {
    match available_points {
        0 => None,
        1 => Some("1 UNSPENT POINT".to_string()),
        n => Some(format!("{n} UNSPENT POINTS")),
    }
}

/// Computes the Scaleform `Cell.SetState` label (`"disabled"`, `"enabled"`, `"some"`, `"maxed"`,
/// prefixed with `"KillSkill_"` for kill skills; `tools/hud_overlay/skills.js:285-288`; `UNVERIFIED`).
pub fn cell_visual_state(node: &SkillNodeDesc, tier_unlocked: bool) -> String {
    let status = if node.rank >= node.max_rank {
        "maxed"
    } else if node.rank > 0 {
        "some"
    } else if tier_unlocked {
        "enabled"
    } else {
        "disabled"
    };
    if node.is_kill_skill {
        format!("KillSkill_{status}")
    } else {
        status.to_string()
    }
}

/// Computes tier-lock visual states across all tiers (`0..tier_count`, cumulative `0/5/10/15/20/25`
/// gates) for `branch_idx` (`0 = Motion`, `1 = Harmony`, `2 = Cataclysm`).
pub fn branch_tier_lock_visuals(
    skills: &MayaSkillTreeState,
    branch_idx: usize,
) -> Vec<TierLockVisual> {
    let Some(branch) = skills.branches().get(branch_idx) else {
        return Vec::new();
    };
    let tier_count = branch.tier_count();
    let spent = branch.points_spent();
    let progress_frame = branch_progress_frame(skills, branch_idx);
    (0..tier_count)
        .map(|tier| {
            let required_points = branch.tier_required_points(tier);
            let unlocked = skills.is_tier_unlocked(branch_idx, tier);
            TierLockVisual {
                tier,
                required_points,
                points_spent: spent,
                unlocked,
                overview_alpha: if unlocked { 100.0 } else { OVERVIEW_LOCKED_ALPHA },
                progress_frame,
            }
        })
        .collect()
}

/// Grid-aware directional navigation matching `docs/verification/SKILL_TREE_NAVIGATION.md` and
/// `tools/hud_overlay/skill_nav.js`:
/// - Ignored while Overview mode (`[Q]`) is active.
/// - `Up` / `Down`: treats Action Skill (`Phaselock`) as centered at column `1` above tier `0`;
///   moves one adjacent tier at a time, picking the occupied cell closest to the current column
///   and breaking equal distances toward the lower-numbered column (`0 < 1 < 2`); returns to
///   Action Skill when moving `Up` from tier `0`; stops cleanly at tree edges and missing rows.
///   (Four `Down` presses from Action Skill on Harmony reach tier 3, col 1 as observed in D6b;
///   tie-breaks and edges remain `UNVERIFIED`.)
/// - `Left` / `Right`: steps to the nearest occupied cell in the same tier if one exists; at a
///   branch edge (or on Action Skill), shifts to the adjacent branch (`Motion <-> Harmony <-> Cataclysm`)
///   without wrapping (`UNVERIFIED` horizontal edge policy).
pub fn navigate_skills_tree(skills: &mut MayaSkillTreeState, dir: SkillsNavDirection) -> bool {
    if skills.is_overview_mode() {
        return false;
    }
    let branch_idx = skills.selected_tree().min(MAYA_TREE_COUNT - 1);

    match dir {
        SkillsNavDirection::Up | SkillsNavDirection::Down => {
            let branch = &skills.branches()[branch_idx];
            let tier_count = branch.tier_count();
            if tier_count == 0 {
                return false;
            }
            let (from_action, current_tier, current_col) = if skills.is_action_skill_selected() {
                (true, -1isize, 1usize)
            } else if let Some(node) = branch.nodes.get(skills.cursor_index()) {
                (false, node.tier as isize, node.column)
            } else {
                (true, -1isize, 1usize)
            };

            let delta = match dir {
                SkillsNavDirection::Down => 1isize,
                SkillsNavDirection::Up => -1isize,
                _ => 0,
            };
            let next_tier = current_tier + delta;
            if next_tier < -1 {
                return false;
            }
            if next_tier == -1 {
                return if from_action {
                    false
                } else {
                    skills.select_action_skill()
                };
            }
            let target_tier = next_tier as usize;
            if target_tier >= tier_count {
                return false;
            }
            let Some(best_idx) = nearest_node_in_tier(&branch.nodes, target_tier, current_col) else {
                return false;
            };
            skills.select_node(branch_idx, best_idx)
        }
        SkillsNavDirection::Left => {
            if skills.is_action_skill_selected() {
                return if branch_idx > 0 {
                    skills.focus_tree(branch_idx - 1)
                } else {
                    false
                };
            }
            let branch = &skills.branches()[branch_idx];
            let Some(cur) = branch.nodes.get(skills.cursor_index()) else {
                return false;
            };
            let cur_tier = cur.tier;
            let cur_col = cur.column;
            if let Some(left_idx) = branch
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.tier == cur_tier && n.column < cur_col)
                .max_by_key(|(_, n)| n.column)
                .map(|(i, _)| i)
            {
                return skills.select_node(branch_idx, left_idx);
            }
            if branch_idx == 0 {
                return false;
            }
            let next_branch = branch_idx - 1;
            let target_nodes = &skills.branches()[next_branch].nodes;
            if let Some(best_idx) = rightmost_node_in_tier(target_nodes, cur_tier)
                .or_else(|| nearest_node_any_tier(target_nodes, cur_tier, 2))
            {
                skills.select_node(next_branch, best_idx)
            } else {
                skills.focus_tree(next_branch)
            }
        }
        SkillsNavDirection::Right => {
            if skills.is_action_skill_selected() {
                return if branch_idx + 1 < MAYA_TREE_COUNT {
                    skills.focus_tree(branch_idx + 1)
                } else {
                    false
                };
            }
            let branch = &skills.branches()[branch_idx];
            let Some(cur) = branch.nodes.get(skills.cursor_index()) else {
                return false;
            };
            let cur_tier = cur.tier;
            let cur_col = cur.column;
            if let Some(right_idx) = branch
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.tier == cur_tier && n.column > cur_col)
                .min_by_key(|(_, n)| n.column)
                .map(|(i, _)| i)
            {
                return skills.select_node(branch_idx, right_idx);
            }
            if branch_idx + 1 >= MAYA_TREE_COUNT {
                return false;
            }
            let next_branch = branch_idx + 1;
            let target_nodes = &skills.branches()[next_branch].nodes;
            if let Some(best_idx) = leftmost_node_in_tier(target_nodes, cur_tier)
                .or_else(|| nearest_node_any_tier(target_nodes, cur_tier, 0))
            {
                skills.select_node(next_branch, best_idx)
            } else {
                skills.focus_tree(next_branch)
            }
        }
    }
}

fn nearest_node_in_tier(nodes: &[SkillNodeDesc], tier: usize, target_col: usize) -> Option<usize> {
    let mut best: Option<(usize, usize, usize)> = None;
    for (idx, node) in nodes.iter().enumerate() {
        if node.tier != tier {
            continue;
        }
        let dist = node.column.abs_diff(target_col);
        let replace = match best {
            None => true,
            Some((_, best_dist, best_col)) => {
                dist < best_dist || (dist == best_dist && node.column < best_col)
            }
        };
        if replace {
            best = Some((idx, dist, node.column));
        }
    }
    best.map(|(idx, _, _)| idx)
}

fn leftmost_node_in_tier(nodes: &[SkillNodeDesc], tier: usize) -> Option<usize> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.tier == tier)
        .min_by_key(|(_, n)| n.column)
        .map(|(i, _)| i)
}

fn rightmost_node_in_tier(nodes: &[SkillNodeDesc], tier: usize) -> Option<usize> {
    nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.tier == tier)
        .max_by_key(|(_, n)| n.column)
        .map(|(i, _)| i)
}

fn nearest_node_any_tier(
    nodes: &[SkillNodeDesc],
    target_tier: usize,
    target_col: usize,
) -> Option<usize> {
    let mut best: Option<(usize, usize, usize, usize)> = None;
    for (idx, node) in nodes.iter().enumerate() {
        let tdist = node.tier.abs_diff(target_tier);
        let cdist = node.column.abs_diff(target_col);
        let replace = match best {
            None => true,
            Some((_, best_td, best_cd, best_col)) => {
                tdist < best_td
                    || (tdist == best_td
                        && (cdist < best_cd || (cdist == best_cd && node.column < best_col)))
            }
        };
        if replace {
            best = Some((idx, tdist, cdist, node.column));
        }
    }
    best.map(|(idx, _, _, _)| idx)
}

/// Dispatches a keyboard or controller [`SkillsInputAction`] against `skills`, matching
/// `docs/verification/SKILL_TREE_NAVIGATION.md` (arrows/spend/branch-step ignored in overview;
/// exiting overview via `ToggleOverview` returns focus to the Action Skill as observed in D20;
/// `RespecAll` refunds all points and re-focuses the Action Skill).
pub fn handle_skills_input(
    skills: &mut MayaSkillTreeState,
    action: SkillsInputAction,
) -> SkillsNavOutcome {
    match action {
        SkillsInputAction::NavUp => {
            if navigate_skills_tree(skills, SkillsNavDirection::Up) {
                SkillsNavOutcome::Moved
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::NavDown => {
            if navigate_skills_tree(skills, SkillsNavDirection::Down) {
                SkillsNavOutcome::Moved
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::NavLeft => {
            if navigate_skills_tree(skills, SkillsNavDirection::Left) {
                SkillsNavOutcome::Moved
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::NavRight => {
            if navigate_skills_tree(skills, SkillsNavDirection::Right) {
                SkillsNavOutcome::Moved
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::PrevBranch => {
            if skills.is_overview_mode() {
                return SkillsNavOutcome::Ignored;
            }
            let cur = skills.selected_tree();
            if cur > 0 && skills.focus_tree(cur - 1) {
                SkillsNavOutcome::BranchSwitched(cur - 1)
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::NextBranch => {
            if skills.is_overview_mode() {
                return SkillsNavOutcome::Ignored;
            }
            let cur = skills.selected_tree();
            if cur + 1 < MAYA_TREE_COUNT && skills.focus_tree(cur + 1) {
                SkillsNavOutcome::BranchSwitched(cur + 1)
            } else {
                SkillsNavOutcome::Ignored
            }
        }
        SkillsInputAction::SpendPoint => {
            if skills.is_overview_mode() {
                return SkillsNavOutcome::Ignored;
            }
            match skills.allocate_selected() {
                Ok(new_rank) => SkillsNavOutcome::Spent { new_rank },
                Err(err) => SkillsNavOutcome::SpendRefused(err),
            }
        }
        SkillsInputAction::RespecAll => {
            let _ = skills.set_overview_mode(false);
            let refunded_points = skills.refund_all();
            let _ = skills.select_action_skill();
            SkillsNavOutcome::Respecced { refunded_points }
        }
        SkillsInputAction::ToggleOverview => {
            let now_overview = skills.toggle_overview();
            if !now_overview {
                // D20 capture review (`SKILL_TREE_NAVIGATION.md`): exiting Q overview returns focus
                // cleanly to the Action Skill plate.
                let _ = skills.select_action_skill();
            }
            SkillsNavOutcome::OverviewToggled(now_overview)
        }
    }
}

/// Forward sync (`skills_movie` -> `skill_effects`): recomputes [`SkillEffectModifiers`] from
/// `skills` and updates `target`, returning `true` if any modifier or revision changed.
pub fn sync_skill_modifiers_from_tree(
    skills: &MayaSkillTreeState,
    target: &mut SkillEffectModifiers,
) -> bool {
    target.sync_from_tree(skills)
}

/// Reverse sync (`skill_effects` -> `skills_movie`): atomically applies a `(MayaSkillId, rank)`
/// build and `phaselock_unlocked` state onto `skills` using real [`MayaSkillTreeState`] allocation
/// gates (available points, Phaselock unlock, 5-points-per-tier unlock, and per-skill max rank),
/// returning the freshly synchronized [`SkillEffectModifiers`].
///
/// If any allocation violates tree rules, `skills` is rolled back untouched and the
/// [`SkillSpendError`] is returned (`UNVERIFIED` host bidirectional sync).
pub fn apply_maya_ranks_to_tree(
    skills: &mut MayaSkillTreeState,
    phaselock_unlocked: bool,
    ranks: &[(MayaSkillId, u8)],
) -> Result<SkillEffectModifiers, SkillSpendError> {
    let snapshot = skills.clone();
    let _ = skills.set_overview_mode(false);
    let _ = skills.refund_all();

    if phaselock_unlocked {
        if let Err(err) = skills.allocate_action_skill() {
            *skills = snapshot;
            return Err(err);
        }
    }

    let mut ordered: Vec<(u8, usize, u8, MayaSkillId, u8)> = ranks
        .iter()
        .copied()
        .filter(|&(_, rank)| rank > 0)
        .map(|(skill, rank)| {
            let spec = skill.spec();
            (spec.tier, spec.branch.index(), spec.column, skill, rank)
        })
        .collect();
    ordered.sort_by_key(|&(tier, branch, col, skill, _)| (tier, branch, col, skill));

    for (_, branch_idx, _, skill, target_rank) in ordered {
        let spec = skill.spec();
        let node_idx = skills
            .branches()
            .get(branch_idx)
            .and_then(|b| {
                b.nodes
                    .iter()
                    .position(|n| MayaSkillId::from_node_id_or_name(&n.id, &n.name) == Some(skill))
                    .or_else(|| {
                        b.nodes.iter().position(|n| {
                            n.tier == usize::from(spec.tier) && n.column == usize::from(spec.column)
                        })
                    })
            });
        let Some(node_idx) = node_idx else {
            *skills = snapshot;
            return Err(SkillSpendError::InvalidSelection);
        };
        if !skills.select_node(branch_idx, node_idx) && skills.is_action_skill_selected() {
            *skills = snapshot;
            return Err(SkillSpendError::InvalidSelection);
        }
        for _ in 0..target_rank {
            if let Err(err) = skills.allocate_selected() {
                *skills = snapshot;
                return Err(err);
            }
        }
    }

    Ok(LiveMayaSkillModifiers::from_skill_tree(skills))
}

/// Interactive hit-test targets sampled via `getBounds(_root)` and projected through [`Menu3dTilt`]
/// into `1280x720` stage space.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillsHitTarget {
    /// Top `skills.ActiveAbility` (`Phaselock`) plate.
    ActionSkill,
    /// One visible skill cell in the active branch (`skills.Tree{b+1}.SkillRow{t+1}.Cell{c+1}`).
    SkillNode { tree_idx: usize, node_idx: usize },
    /// Left carousel arrow (`skills.arrowLeft`).
    PrevBranch,
    /// Right carousel arrow (`skills.arrowRight`).
    NextBranch,
    /// Top-bar ECHO navigation tab (`header.nav1..nav5`).
    NavTab(StatusMenuTab),
    /// Header close button (`header.pcCloseButton`).
    CloseButton,
}

/// One projected `1280x720` stage-space hitbox sampled from the live `StatusMenu` `"skills"` frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkillsHitRect {
    pub target: SkillsHitTarget,
    pub screen_rect: [f32; 4],
}

/// Canonical display name for each of Maya's 30 tree skills (`UNVERIFIED` object labels).
pub const fn maya_skill_display_name(skill_id: MayaSkillId) -> &'static str {
    match skill_id {
        MayaSkillId::Ward => "Ward",
        MayaSkillId::Accelerate => "Accelerate",
        MayaSkillId::Suspension => "Suspension",
        MayaSkillId::KineticReflection => "Kinetic Reflection",
        MayaSkillId::Fleet => "Fleet",
        MayaSkillId::Converge => "Converge",
        MayaSkillId::Inertia => "Inertia",
        MayaSkillId::Quicken => "Quicken",
        MayaSkillId::SubSequence => "Sub-Sequence",
        MayaSkillId::Thoughtlock => "Thoughtlock",
        MayaSkillId::MindsEye => "Mind's Eye",
        MayaSkillId::SweetRelease => "Sweet Release",
        MayaSkillId::Restoration => "Restoration",
        MayaSkillId::Wreck => "Wreck",
        MayaSkillId::Elated => "Elated",
        MayaSkillId::Res => "Res",
        MayaSkillId::Recompense => "Recompense",
        MayaSkillId::Sustenance => "Sustenance",
        MayaSkillId::LifeTap => "Life Tap",
        MayaSkillId::Scorn => "Scorn",
        MayaSkillId::Flicker => "Flicker",
        MayaSkillId::Foresight => "Foresight",
        MayaSkillId::Immolate => "Immolate",
        MayaSkillId::Helios => "Helios",
        MayaSkillId::ChainReaction => "Chain Reaction",
        MayaSkillId::CloudKill => "Cloud Kill",
        MayaSkillId::Backdraft => "Backdraft",
        MayaSkillId::BlightPhoenix => "Blight Phoenix",
        MayaSkillId::Reaper => "Reaper",
        MayaSkillId::Ruin => "Ruin",
    }
}

/// Clean own-words mechanical summary for each of Maya's 30 Motion / Harmony / Cataclysm skills
/// (zero verbatim Gearbox text; `UNVERIFIED` host descriptions).
pub const fn maya_skill_own_words_summary(skill_id: MayaSkillId) -> &'static str {
    match skill_id {
        MayaSkillId::Ward => "Raises shield capacity and reduces shield recharge delay.",
        MayaSkillId::Accelerate => "Increases gun damage and bullet velocity.",
        MayaSkillId::Suspension => "Extends active Phaselock hold duration.",
        MayaSkillId::KineticReflection => {
            "Kill skill: deflects incoming bullets toward nearby enemies and lowers bullet damage taken."
        }
        MayaSkillId::Fleet => "Boosts movement speed while shields are depleted.",
        MayaSkillId::Converge => {
            "Gamechanger: Phaselock pulls nearby enemies inward with a singularity burst."
        }
        MayaSkillId::Inertia => {
            "Kill skill: regenerates shields and speeds up weapon reloads briefly."
        }
        MayaSkillId::Quicken => "Improves Phaselock cooldown recovery rate.",
        MayaSkillId::SubSequence => {
            "Gives Phaselock a chance to jump to another enemy after the held target dies."
        }
        MayaSkillId::Thoughtlock => {
            "Capstone: Phaselock turns targets into temporary allies that draw enemy fire."
        }
        MayaSkillId::MindsEye => "Boosts critical hit damage and melee damage.",
        MayaSkillId::SweetRelease => {
            "Killing a Phaselocked enemy spawns healing orbs for Maya and allies."
        }
        MayaSkillId::Restoration => {
            "Increases maximum health and lets shots heal friendly targets."
        }
        MayaSkillId::Wreck => {
            "Increases fire rate and gun damage while an enemy is Phaselocked."
        }
        MayaSkillId::Elated => {
            "Regenerates health for the team while Phaselock is active."
        }
        MayaSkillId::Res => {
            "Gamechanger: Phaselock instantly revives a downed ally at range."
        }
        MayaSkillId::Recompense => {
            "Has a chance to return health damage back to the attacker."
        }
        MayaSkillId::Sustenance => "Provides continuous health regeneration.",
        MayaSkillId::LifeTap => {
            "Kill skill: grants brief life steal on weapon damage dealt."
        }
        MayaSkillId::Scorn => {
            "Capstone: melee override throws a slow slag orb that weakens nearby foes."
        }
        MayaSkillId::Flicker => "Improves elemental status effect chance on guns.",
        MayaSkillId::Foresight => "Increases magazine size and reload speed.",
        MayaSkillId::Immolate => "Adds bonus fire damage while in Fight For Your Life.",
        MayaSkillId::Helios => {
            "Triggers a fiery blast around targets when Phaselock locks onto them."
        }
        MayaSkillId::ChainReaction => {
            "Gives shots a chance to ricochet toward another enemy while Phaselock is active."
        }
        MayaSkillId::CloudKill => {
            "Gamechanger: hitting an enemy releases a lingering corrosive acid cloud."
        }
        MayaSkillId::Backdraft => {
            "Adds fire damage to melee attacks and emits a fire nova when shields break."
        }
        MayaSkillId::BlightPhoenix => {
            "Kill skill: surrounds Maya with a short-range fire and corrosive aura."
        }
        MayaSkillId::Reaper => {
            "Increases gun damage against targets above half health."
        }
        MayaSkillId::Ruin => {
            "Capstone: Phaselock applies slag, electrocute, and corrode bursts simultaneously."
        }
    }
}

/// Generates deterministic rank-scaled own-words `SkillStatLine` entries for grades `0..=max_rank`
/// across all 30 Maya skills (zero verbatim Gearbox text; `UNVERIFIED` host stand-in values).
pub fn maya_skill_fallback_stats_by_grade(skill_id: MayaSkillId) -> Vec<Vec<SkillStatLine>> {
    let spec = skill_id.spec();
    let max_rank = usize::from(spec.max_rank.max(1));
    let line = |before: &str, number: String, after: &str| SkillStatLine {
        before: before.to_string(),
        number,
        after: after.to_string(),
    };
    (0..=max_rank)
        .map(|rank| {
            let r = rank as i32;
            match skill_id {
                MayaSkillId::Ward => vec![
                    line("Shield Capacity: +", format!("{}", r * 5), "%"),
                    line("Shield Recharge Delay: -", format!("{}", r * 8), "%"),
                ],
                MayaSkillId::Accelerate => vec![
                    line("Gun Damage: +", format!("{}", r * 3), "%"),
                    line("Bullet Speed: +", format!("{}", r * 4), "%"),
                ],
                MayaSkillId::Suspension => {
                    vec![line("Phaselock Duration: +", format!("{}.{}", r / 2, (r % 2) * 5), "s")]
                }
                MayaSkillId::KineticReflection => vec![
                    line("Bullet Deflect: ", format!("{}", r * 20), "%"),
                    line("Bullet Damage Reduction: ", format!("{}", r * 10), "%"),
                ],
                MayaSkillId::Fleet => {
                    vec![line("Movement Speed (No Shield): +", format!("{}", r * 10), "%")]
                }
                MayaSkillId::Converge => vec![line("Pull Burst: ", "Active".to_string(), "")],
                MayaSkillId::Inertia => vec![
                    line("Shield Regen: +", format!("{}", r), "%/s"),
                    line("Reload Speed: +", format!("{}", r * 10), "%"),
                ],
                MayaSkillId::Quicken => {
                    vec![line("Cooldown Rate: +", format!("{}", r * 6), "%")]
                }
                MayaSkillId::SubSequence => {
                    vec![line("Jump Chance: ", format!("{}", r * 20), "%")]
                }
                MayaSkillId::Thoughtlock => vec![line("Ally Control: ", "Active".to_string(), "")],
                MayaSkillId::MindsEye => vec![
                    line("Critical Hit Damage: +", format!("{}", r * 5), "%"),
                    line("Melee Damage: +", format!("{}", r * 6), "%"),
                ],
                MayaSkillId::SweetRelease => {
                    vec![line("Healing Orbs: ", format!("{}", r), " per kill")]
                }
                MayaSkillId::Restoration => vec![
                    line("Maximum Health: +", format!("{}", r * 3), "%"),
                    line("Ally Shot Heal: ", format!("{}", r * 6), "%"),
                ],
                MayaSkillId::Wreck => vec![
                    line("Fire Rate (Active): +", format!("{}", r * 10), "%"),
                    line("Gun Damage (Active): +", format!("{}", r * 6), "%"),
                ],
                MayaSkillId::Elated => {
                    vec![line("Team Health Regen (Active): +", format!("{}", r), "%/s")]
                }
                MayaSkillId::Res => vec![line("Ranged Revive: ", "Active".to_string(), "")],
                MayaSkillId::Recompense => {
                    vec![line("Reflect Chance: ", format!("{}", r * 10), "%")]
                }
                MayaSkillId::Sustenance => {
                    let tenths = r * 4;
                    vec![line(
                        "Health Regen: +",
                        format!("{}.{}", tenths / 10, tenths % 10),
                        "%/s",
                    )]
                }
                MayaSkillId::LifeTap => {
                    let tenths = r * 6;
                    vec![line(
                        "Life Steal: ",
                        format!("{}.{}", tenths / 10, tenths % 10),
                        "%",
                    )]
                }
                MayaSkillId::Scorn => vec![line("Slag Orb Cooldown: ", "18s".to_string(), "")],
                MayaSkillId::Flicker => {
                    vec![line("Elemental Effect Chance: +", format!("{}", r * 6), "%")]
                }
                MayaSkillId::Foresight => vec![
                    line("Magazine Size: +", format!("{}", r * 4), "%"),
                    line("Reload Speed: +", format!("{}", r * 5), "%"),
                ],
                MayaSkillId::Immolate => {
                    vec![line("Fire Damage (FFYL): +", format!("{}", r * 10), "%")]
                }
                MayaSkillId::Helios => {
                    vec![line("Burst Damage Tier: ", format!("{}", r), "")]
                }
                MayaSkillId::ChainReaction => {
                    vec![line("Ricochet Chance (Active): ", format!("{}", r * 8), "%")]
                }
                MayaSkillId::CloudKill => vec![line("Corrosive Cloud: ", "Active".to_string(), "")],
                MayaSkillId::Backdraft => {
                    vec![line("Fire Melee & Nova Tier: ", format!("{}", r), "")]
                }
                MayaSkillId::BlightPhoenix => {
                    vec![line("Aura Damage Tier: ", format!("{}", r), "")]
                }
                MayaSkillId::Reaper => {
                    vec![line("Gun Damage (>50% HP): +", format!("{}", r * 8), "%")]
                }
                MayaSkillId::Ruin => {
                    vec![line("Elemental Nova: ", "Slag + Shock + Corrode".to_string(), "")]
                }
            }
        })
        .collect()
}

/// Builds the exact 30-skill Maya (`Motion`, `Harmony`, `Cataclysm`, 10 skills each)
/// [`SkillNodeDesc`] arrays with `1/1` capstones & gamechangers and rank-scaled own-words
/// tooltips (zero verbatim Gearbox text; `UNVERIFIED`).
pub fn build_maya_30_skill_branches() -> [Vec<SkillNodeDesc>; MAYA_TREE_COUNT] {
    std::array::from_fn(|branch_idx| {
        let mut nodes: Vec<SkillNodeDesc> = MayaSkillId::ALL
            .into_iter()
            .filter_map(|skill_id| {
                let spec = skill_id.spec();
                if spec.branch.index() != branch_idx {
                    return None;
                }
                let summary = maya_skill_own_words_summary(skill_id).to_string();
                let name = maya_skill_display_name(skill_id).to_string();
                Some(SkillNodeDesc {
                    id: format!("Siren_{:?}_{:?}", spec.branch, skill_id),
                    name,
                    summary: summary.clone(),
                    description_html: summary,
                    icon_url: String::new(),
                    stats_by_grade: maya_skill_fallback_stats_by_grade(skill_id),
                    tier: usize::from(spec.tier),
                    column: usize::from(spec.column),
                    max_rank: spec.max_rank,
                    rank: 0,
                    is_kill_skill: spec.is_kill_skill(),
                    is_action_skill: false,
                })
            })
            .collect();
        nodes.sort_by_key(|node| (node.tier, node.column, node.name.clone()));
        nodes
    })
}

/// Pure 2D perspective-projected branch tween target (`tools/hud_overlay/skills.js:340-350`; UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BranchTweenPose {
    pub x: f64,
    pub y: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub alpha: f64,
}

/// Computes the 2D-projected carousel pose for branch offset `offset = branch_idx - selected_branch`
/// (`tools/hud_overlay/skills.js:340-350`; **UNVERIFIED**).
pub fn branch_tween_pose(offset: i32) -> BranchTweenPose {
    let off = f64::from(offset);
    let abs_off = off.abs();
    let x = 15.0 + 380.0 * off;
    let y = 17.0;
    let z = -5500.0 * abs_off;
    let f = PERSPECTIVE / (PERSPECTIVE - z);
    let scale = 100.0 * f;
    BranchTweenPose {
        x: PROJECTION_X + (x - PROJECTION_X) * f,
        y: PROJECTION_Y + (y - PROJECTION_Y) * f,
        scale_x: scale,
        scale_y: scale * TREE_STRETCH_Y,
        alpha: 100.0 - 15.0 * abs_off,
    }
}

/// Computes `SetBranchProgression` frame (`1..=962`) for `branch_idx` (`tools/hud_overlay/skills.js:255-271`;
/// **UNVERIFIED**).
pub fn branch_progress_frame(skills: &MayaSkillTreeState, branch_idx: usize) -> u32 {
    if !skills.action_skill_unlocked() {
        return 1;
    }
    let Some(branch) = skills.branches().get(branch_idx) else {
        return 1;
    };
    let tier_count = branch.tier_count();
    if tier_count == 0 {
        return 1;
    }
    let spent = branch.points_spent();
    let mut required = 0u32;
    for k in 0..tier_count {
        let step = branch
            .tier_unlock_steps
            .get(k)
            .copied()
            .unwrap_or(POINTS_PER_TIER);
        let next = required.saturating_add(step);
        let here = PROGRESS_FRAMES[k.min(PROGRESS_FRAMES.len() - 1)];
        if k + 1 == tier_count || spent < next {
            if k + 1 == tier_count || next <= required {
                return here;
            }
            let toward = PROGRESS_FRAMES[(k + 1).min(PROGRESS_FRAMES.len() - 1)];
            let raw_frac = f64::from(spent.saturating_sub(required))
                / f64::from(next.saturating_sub(required));
            let frac = if raw_frac.is_finite() {
                raw_frac.clamp(0.0, 1.0)
            } else {
                0.0
            };
            return (f64::from(here) + f64::from(toward.saturating_sub(here)) * frac).round() as u32;
        }
        required = next;
    }
    1
}

/// Builds Scaleform Flash HTML for `InformationBox.SetInfo` matching `tools/hud_overlay/skill_info.js`
/// (current grade stats, italic *Next Level* `size="15"` preview, locked grey tint, and cyan
/// Class Mod bonus note; host default hex colours are **UNVERIFIED**).
pub fn skill_info_html(
    skill: &SkillNodeDesc,
    locked: bool,
    bonus: u8,
    strings: &SkillTreeStrings,
) -> String {
    fn lines_for_grade(stats: &[Vec<SkillStatLine>], grade: usize) -> &[SkillStatLine] {
        if stats.is_empty() {
            &[]
        } else {
            &stats[grade.min(stats.len() - 1)]
        }
    }

    let grade = skill.rank;
    let stats = &skill.stats_by_grade;
    let mut blocks: Vec<String> = Vec::new();

    if grade > 0 {
        // Green only when trained grade is maxed; Class Mod bonuses past max stay orange if base < max.
        let colour = if grade >= skill.max_rank {
            SKILL_COLOR_MAXED
        } else {
            SKILL_COLOR_CURRENT
        };
        let eff_grade = if skill.max_rank <= 1 {
            usize::from(grade.min(1))
        } else {
            usize::from(crate::skill_effects::effective_skill_rank_with_com(grade, bonus))
        };
        let current = lines_for_grade(stats, eff_grade);
        if !current.is_empty() {
            let formatted: Vec<String> = current
                .iter()
                .map(|line| {
                    format!(
                        "{}<font color='{colour}'>{}</font>{}",
                        escape_flash_html(&line.before),
                        escape_flash_html(&line.number),
                        escape_flash_html(&line.after),
                    )
                })
                .collect();
            blocks.push(formatted.join("\n"));
        }
    }

    if grade < skill.max_rank {
        let next_cap = if skill.max_rank <= 1 {
            1usize
        } else {
            usize::from(crate::skill_effects::MAX_BOOSTED_SKILL_RANK)
        };
        let next_grade = (usize::from(grade)
            + 1
            + if locked { 0 } else { usize::from(bonus) })
        .min(next_cap);
        let next = lines_for_grade(stats, next_grade);
        if !next.is_empty() {
            let colour = if locked {
                SKILL_COLOR_LOCKED
            } else {
                SKILL_COLOR_CURRENT
            };
            let text: Vec<String> = next
                .iter()
                .map(|line| {
                    // For Action Skills (e.g. Phaselock `Cooldown: 13 seconds`), keep the numeric
                    // cooldown highlighted in bright green matching `09_real_status_skills.png`.
                    if skill.is_action_skill && !locked && !line.number.is_empty() {
                        let before = line.before.strip_prefix(' ').unwrap_or(line.before.as_str());
                        format!(
                            "{}<font color='{SKILL_COLOR_MAXED}'>{}</font>{}",
                            escape_flash_html(before),
                            escape_flash_html(&line.number),
                            escape_flash_html(&line.after),
                        )
                    } else {
                        let combined = format!("{}{}{}", line.before, line.number, line.after);
                        let trimmed = combined
                            .strip_prefix(' ')
                            .unwrap_or(combined.as_str());
                        escape_flash_html(trimmed)
                    }
                })
                .collect();
            let next_label = if strings.next_level.is_empty() {
                "Next Level"
            } else {
                strings.next_level.as_str()
            };
            blocks.push(format!(
                "<font size=\"15\" color=\"{colour}\"><i>{}\n{}</i></font>",
                escape_flash_html(next_label),
                text.join("\n")
            ));
        }
    }

    let desc = if !skill.description_html.is_empty() {
        skill.description_html.clone()
    } else if !skill.summary.is_empty() {
        escape_flash_html(&skill.summary)
    } else if let Some(skill_id) = MayaSkillId::from_node_id_or_name(&skill.id, &skill.name) {
        escape_flash_html(maya_skill_own_words_summary(skill_id))
    } else {
        String::new()
    };
    let mut parts = Vec::with_capacity(1 + blocks.len());
    parts.push(desc);
    parts.extend(blocks);
    let mut html = parts.join("\n\n");

    if locked {
        html = format!("<font color=\"{SKILL_COLOR_LOCKED}\">{html}</font>");
    }

    if bonus > 0 {
        let tmpl = if strings.class_mod_bonus.is_empty() {
            "+%n %s from Class Mod"
        } else {
            strings.class_mod_bonus.as_str()
        };
        let pt_label = if bonus == 1 {
            if strings.point_singular.is_empty() {
                "point"
            } else {
                strings.point_singular.as_str()
            }
        } else if strings.point_plural.is_empty() {
            "points"
        } else {
            strings.point_plural.as_str()
        };
        let mut note = tmpl
            .replace("%n", &bonus.to_string())
            .replace("%s", pt_label);
        if grade == 0 {
            let untrained = if strings.class_mod_untrained.is_empty() {
                "(Requires at least 1 point invested)"
            } else {
                strings.class_mod_untrained.as_str()
            };
            note.push('\n');
            note.push_str(untrained);
        }
        html.push_str(&format!(
            "\n\n<font color='{SKILL_COLOR_CLASS_MOD}'>{}</font>",
            escape_flash_html(&note)
        ));
    }

    html
}

/// Builds Scaleform Flash HTML for `InformationBox.SetInfo` using [`skill_info_html`] and appends
/// a highlighted tier-lock progress preview line (e.g. `"Need 3 more points in Motion to unlock"`)
/// whenever `lock_preview` is `Some` (`UNVERIFIED` host UI polish).
pub fn skill_info_html_with_lock_preview(
    skill: &SkillNodeDesc,
    locked: bool,
    bonus: u8,
    strings: &SkillTreeStrings,
    lock_preview: Option<&TierLockPreview>,
) -> String {
    let mut html = skill_info_html(skill, locked, bonus, strings);
    if let Some(preview) = lock_preview
        && !preview.message.is_empty()
    {
        html.push_str(&format!(
            "\n\n<font color='{SKILL_COLOR_TIER_LOCK_HINT}'>{}</font>",
            escape_flash_html(&preview.message)
        ));
    }
    html
}

/// Builds Scaleform Flash HTML for `InformationBox.SetInfo` with boosted effective-rank highlight
/// (`e.g. Rank: 8/5` in crisp cyan `#33FFFF` when `skill.rank >= 1 && bonus > 0`), tier-lock hint,
/// and live Maya Phaselock cooldown/duration preview summary (`UNVERIFIED` host UI polish).
pub fn skill_info_html_with_phaselock_preview(
    skill: &SkillNodeDesc,
    locked: bool,
    bonus: u8,
    strings: &SkillTreeStrings,
    lock_preview: Option<&TierLockPreview>,
    skills: &MayaSkillTreeState,
) -> String {
    let mut html = skill_info_html_with_lock_preview(skill, locked, bonus, strings, lock_preview);
    let badge = evaluate_rank_badge(skill.rank, bonus, skill.max_rank);
    if badge.is_boosted {
        html.push_str(&format!(
            "\n\nEffective Rank: {}",
            format_rank_badge_html(skill.rank, bonus, skill.max_rank)
        ));
    }
    let show_phaselock_preview = skill.is_action_skill
        || matches!(
            MayaSkillId::from_node_id_or_name(&skill.id, &skill.name),
            Some(
                MayaSkillId::Suspension
                    | MayaSkillId::Quicken
                    | MayaSkillId::Converge
                    | MayaSkillId::Helios
                    | MayaSkillId::Ruin
                    | MayaSkillId::SubSequence
                    | MayaSkillId::Thoughtlock
                    | MayaSkillId::SweetRelease
                    | MayaSkillId::CloudKill
            )
        );
    if show_phaselock_preview {
        html.push_str(&format!("\n\n{}", format_phaselock_preview_html(skills)));
    }
    html
}

/// Replaces any unexpanded `<StringAliasMap:...>` token in a localized tooltip string with
/// `fallback_key` (or falls back to `default_label` if empty) so Flash HTML never strips key hints.
fn format_tooltip_with_key(raw: &str, fallback_key: &str, default_label: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return default_label.to_string();
    }
    let mut out = String::with_capacity(trimmed.len() + fallback_key.len());
    let mut rest = trimmed;
    let mut replaced_any = false;
    while let Some((before, after)) = rest.split_once("<StringAliasMap:") {
        out.push_str(before);
        if let Some((_, tail)) = after.split_once('>') {
            out.push_str(fallback_key);
            rest = tail;
            replaced_any = true;
        } else {
            out.push_str("<StringAliasMap:");
            out.push_str(after);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    if !replaced_any && !out.contains('[') {
        format!("{fallback_key} {out}")
    } else {
        out
    }
}

/// Deterministic FNV-1a 64-bit hash over `class_mod_title` + `class_mod_bonuses`.
pub fn hash_class_mod_context(skills: &MayaSkillTreeState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, byte: u8| {
        *h ^= u64::from(byte);
        *h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    for &b in skills.class_mod_title().as_bytes() {
        mix(&mut h, b);
    }
    mix(&mut h, 0xff);
    for (id, &bonus) in skills.class_mod_bonuses() {
        for &b in id.as_bytes() {
            mix(&mut h, b);
        }
        mix(&mut h, 0xfe);
        mix(&mut h, bonus);
    }
    h
}

// ------------------------------------------------------------------------------------------------ Bl2SkillsDriver

#[derive(Debug, Clone, PartialEq, Eq)]
struct SelectedClip {
    cell_path: String,
    highlight_path: String,
    kill_skill: bool,
}

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native `UI_StatusMenu.StatusMenu`
/// `"skills"` frame running inside [`RuffleMoviePlayer`].
pub struct Bl2SkillsDriver {
    movie: MovieHandle,
    meta: SkillsMovieMetadata,
    booted: bool,
    entered_skills: bool,
    populated: bool,
    needs_repopulate: bool,
    boot_ticks: u32,
    has_real_layout: bool,
    tilt: Menu3dTilt,
    wrapper_home_y: Option<f64>,
    bkgd_home_yscale: Option<f64>,
    last_sync_key: Option<(u64, u64, RespecConfirmState)>,
    last_class_mod_title: Option<String>,
    last_points: Option<u32>,
    last_selected_branch: Option<usize>,
    last_overview: Option<bool>,
    selected_clip: Option<SelectedClip>,
    displayed_progress: [Option<u32>; MAYA_TREE_COUNT],
    displayed_cell_states: BTreeMap<String, String>,
    displayed_cell_badges: BTreeMap<String, (bool, String)>,
    /// Cells whose `Cell.SetState` recently transitioned: Ruffle AVM1 defers `gotoAndStop`
    /// frame materialization until the next `player.advance(...)`, which instantiates the new
    /// frame's `points` TextField with Flash's authoring `"12/12"` placeholder. Re-pushing the
    /// cached badge across the next 2 settle ticks guarantees `"0/5"` / `"N/5"` wins cleanly.
    pending_badge_repush: BTreeMap<String, (bool, String)>,
    pending_badge_repush_passes: u8,
    displayed_cell_alphas: BTreeMap<String, u16>,
    displayed_action_state: Option<u8>,
    displayed_action_badge: Option<String>,
    last_info_key: Option<(String, String)>,
    last_tooltip_html: Option<String>,
    respec_confirm: RespecConfirmState,
    action_ow_icon_created: bool,
    hovered_nav_tab: Option<usize>,
    hit_rects: Vec<SkillsHitRect>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
    last_skill_modifiers: SkillEffectModifiers,
}

impl Bl2SkillsDriver {
    /// Creates a new driver bound to a loaded `UI_StatusMenu/StatusMenu.swf` [`MovieHandle`] and
    /// extracted [`SkillTreeBundle`] metadata.
    pub fn new(movie: MovieHandle, bundle: &SkillTreeBundle) -> Self {
        Self::from_metadata(movie, SkillsMovieMetadata::from_bundle(bundle))
    }

    /// Creates a new driver from explicit [`SkillsMovieMetadata`] (useful for synthetic tests).
    pub fn from_metadata(movie: MovieHandle, meta: SkillsMovieMetadata) -> Self {
        Self {
            movie,
            meta,
            booted: false,
            entered_skills: false,
            populated: false,
            needs_repopulate: false,
            boot_ticks: 0,
            has_real_layout: false,
            tilt: Menu3dTilt::from_movie_pose(DEFAULT_SKILLS_Y_ROTATION_DEG, 640.0, 360.0),
            wrapper_home_y: None,
            bkgd_home_yscale: None,
            last_sync_key: None,
            last_class_mod_title: None,
            last_points: None,
            last_selected_branch: None,
            last_overview: None,
            selected_clip: None,
            displayed_progress: [None; MAYA_TREE_COUNT],
            displayed_cell_states: BTreeMap::new(),
            displayed_cell_badges: BTreeMap::new(),
            pending_badge_repush: BTreeMap::new(),
            pending_badge_repush_passes: 0,
            displayed_cell_alphas: BTreeMap::new(),
            displayed_action_state: None,
            displayed_action_badge: None,
            last_info_key: None,
            last_tooltip_html: None,
            respec_confirm: RespecConfirmState::Idle,
            action_ow_icon_created: false,
            hovered_nav_tab: None,
            hit_rects: Vec::new(),
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
            last_skill_modifiers: SkillEffectModifiers::default(),
        }
    }

    /// Latest [`SkillEffectModifiers`] synchronized from the active [`MayaSkillTreeState`].
    pub const fn live_skill_modifiers(&self) -> &SkillEffectModifiers {
        &self.last_skill_modifiers
    }

    /// Underlying [`MovieHandle`] driven by this Skills driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once `_root.gotoAndStop("skills")` has run and `skills.Tree1..Tree3` have initialized
    /// and been populated.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Current stage-space 3D ECHO perspective tilt (`skills._yrotation` ~ 7.24 deg, `_x`, `_y`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// True while booting or while `TweenBranch`/`TweenZPos`/icon loads are settling. Once `false`,
    /// `WindowedUiLayer` reuses the cached GPU texture indefinitely at 0 Ruffle renders/frame.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Forces at least `frames` additional settle renders (e.g. after header hover change).
    pub fn bump_settle_frames(&mut self, frames: u8) {
        self.settle_frames_remaining = self.settle_frames_remaining.max(frames);
    }

    /// Currently projected `1280x720` stage-space hit targets sampled from `getBounds(_root)`.
    pub fn hit_rects(&self) -> &[SkillsHitRect] {
        &self.hit_rects
    }

    /// Currently hovered header navigation tab index (`0..5`), if any.
    pub const fn hovered_nav_tab(&self) -> Option<usize> {
        self.hovered_nav_tab
    }

    /// Replaces the localized display metadata (e.g. after loading installed package strings) and
    /// forces the next sync to re-push character, points title, and info-box HTML cleanly.
    pub fn set_metadata(&mut self, meta: SkillsMovieMetadata) {
        if self.meta != meta {
            self.meta = meta;
            self.last_sync_key = None;
            self.last_class_mod_title = None;
            self.last_info_key = None;
            self.last_tooltip_html = None;
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
    }

    /// Re-initializes the driver for a Vault Hunter class switch (any of the 6 BL2 classes),
    /// clearing cached per-cell visuals and scheduling a clean repopulation of `SetCharacter`,
    /// `SetTreeName`, and `SetCellVisible` on the next sync (`UNVERIFIED`).
    pub fn reset_for_class_switch(&mut self, meta: SkillsMovieMetadata) {
        self.meta = meta;
        self.needs_repopulate = true;
        self.last_sync_key = None;
        self.last_class_mod_title = None;
        self.last_points = None;
        self.last_selected_branch = None;
        self.last_overview = None;
        self.selected_clip = None;
        self.displayed_progress = [None; MAYA_TREE_COUNT];
        self.displayed_cell_states.clear();
        self.displayed_cell_badges.clear();
        self.pending_badge_repush.clear();
        self.pending_badge_repush_passes = 0;
        self.displayed_cell_alphas.clear();
        self.displayed_action_state = None;
        self.displayed_action_badge = None;
        self.last_info_key = None;
        self.last_tooltip_html = None;
        self.respec_confirm = RespecConfirmState::Idle;
        self.last_skill_modifiers = SkillEffectModifiers::default();
        self.settle_frames_remaining = self.settle_frames_remaining.max(SKILLS_TRANSITION_SETTLE_FRAMES);
    }

    /// Current two-step Quick-Change respec confirmation state (`UNVERIFIED`).
    pub const fn respec_confirm(&self) -> RespecConfirmState {
        self.respec_confirm
    }

    /// Opens (or evaluates) a Quick-Change respec confirmation prompt against `player_cash`.
    /// When points are invested and affordable, surfaces the confirmation banner in the Skills
    /// footer on the next sync (`UNVERIFIED`).
    pub fn request_respec_confirm(
        &mut self,
        skills: &MayaSkillTreeState,
        player_cash: u32,
    ) -> RespecSummary {
        let prev = self.respec_confirm;
        let summary = self.respec_confirm.request(skills, player_cash);
        if self.respec_confirm != prev {
            self.last_tooltip_html = None;
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
        }
        summary
    }

    /// Cancels a pending respec confirmation prompt. Returns `true` if a prompt was active.
    pub fn cancel_respec_confirm(&mut self) -> bool {
        if self.respec_confirm.cancel() {
            self.last_tooltip_html = None;
            self.settle_frames_remaining = self.settle_frames_remaining.max(2);
            true
        } else {
            false
        }
    }

    /// Confirms a pending Quick-Change respec, deducts `cash_cost` from `player_cash`, refunds all
    /// invested points, and immediately diff-pushes the updated tree into the booted movie
    /// (`UNVERIFIED`).
    pub fn confirm_respec_and_sync(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &mut MayaSkillTreeState,
        player_cash: &mut u32,
    ) -> Result<Option<RespecSummary>, MovieError> {
        let executed = self.respec_confirm.confirm(skills, player_cash);
        if executed.is_some() {
            self.last_tooltip_html = None;
            let _ = self.last_skill_modifiers.sync_from_tree(skills);
            if self.booted {
                let _ = self.sync_after_advance(player, skills)?;
            }
        }
        Ok(executed)
    }

    /// Dispatches a keyboard or controller [`SkillsInputAction`] against `skills` and immediately
    /// diff-pushes any resulting selection, spend, respec, branch, or overview transition into the
    /// booted `StatusMenu` movie.
    pub fn apply_input_and_sync(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &mut MayaSkillTreeState,
        action: SkillsInputAction,
    ) -> Result<SkillsNavOutcome, MovieError> {
        let outcome = handle_skills_input(skills, action);
        let _ = self.last_skill_modifiers.sync_from_tree(skills);
        if self.booted && !matches!(outcome, SkillsNavOutcome::Ignored | SkillsNavOutcome::SpendRefused(_)) {
            let _ = self.sync_after_advance(player, skills)?;
        }
        Ok(outcome)
    }

    /// Performs a full respec (`refund_all`), exits overview mode if active, returns focus to
    /// `Phaselock`, and immediately syncs the booted `StatusMenu` movie so locked tier badges and
    /// progression bars reset cleanly.
    pub fn sync_respec_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &mut MayaSkillTreeState,
    ) -> Result<u32, MovieError> {
        match self.apply_input_and_sync(player, skills, SkillsInputAction::RespecAll)? {
            SkillsNavOutcome::Respecced { refunded_points } => Ok(refunded_points),
            _ => Ok(0),
        }
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against live projected `getBounds`
    /// targets in reverse stacking order (close button / header nav / arrows / skill cells above
    /// `ActiveAbility`).
    pub fn hit_test(&self, stage_x: f32, stage_y: f32) -> Option<SkillsHitTarget> {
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

    /// Drives header tab hover frames (`header.nav1..nav5`, skipping `Skills` = `nav4` which stays
    /// `"selected"`). Returns `true` if hover state changed.
    pub fn set_hovered_nav_tab(
        &mut self,
        player: &mut RuffleMoviePlayer,
        tab_index: Option<usize>,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            return Ok(false);
        }
        let next = tab_index.filter(|&i| i < 5 && i != StatusMenuTab::Skills.index());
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
    /// `skills`. Returns `Ok(true)` once booted and synced.
    pub fn tick(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
        delta_seconds: f32,
    ) -> Result<bool, MovieError> {
        let _ = player.advance(self.movie, delta_seconds)?;
        self.sync_after_advance(player, skills)
    }

    /// Completes boot if needed and diff-pushes `skills` after the caller has already advanced the
    /// movie once (used by [`crate::play::ui_layer::WindowedUiLayer`]).
    ///
    /// When already booted, settled (`settle_frames_remaining == 0`), and
    /// `(skills.revision(), hash_class_mod_context(skills))` is unchanged, issues **0 AVM1 calls**.
    pub fn sync_after_advance(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.try_boot(player, skills)?;
        }
        if !self.booted {
            return Ok(false);
        }

        if self.needs_repopulate {
            self.populate_once(player, skills)?;
            self.needs_repopulate = false;
        }

        let sync_key = (
            skills.revision(),
            hash_class_mod_context(skills),
            self.respec_confirm,
        );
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
            let is_initial = self.last_sync_key.is_none();
            let _ = self.last_skill_modifiers.sync_from_tree(skills);
            // Always pass `immediate = false` to `TweenBranch` (matching `skills.js:491`) so
            // Scaleform's `TweenBranch` executes cleanly on initial populate as well as transitions.
            let transition_triggered = self.sync_state_inner(player, skills, false)?;
            self.last_sync_key = Some(sync_key);
            if is_initial || transition_triggered {
                self.settle_frames_remaining =
                    self.settle_frames_remaining.max(SKILLS_TRANSITION_SETTLE_FRAMES);
            } else {
                self.settle_frames_remaining = self.settle_frames_remaining.max(2);
            }
            if self.has_real_layout {
                self.refresh_hit_targets(player, skills)?;
            }
            return Ok(true);
        }

        // Settling an active tween (`TweenBranch` / `TweenZPos` / icon `loadMovie` / deferred
        // `Cell.SetState` timeline frame materialization).
        if frame_advanced {
            if self.pending_badge_repush_passes > 0 && !self.pending_badge_repush.is_empty() {
                let pending: Vec<(String, bool, String)> = self
                    .pending_badge_repush
                    .iter()
                    .map(|(cell, (overclocked, badge))| (cell.clone(), *overclocked, badge.clone()))
                    .collect();
                for (cell, overclocked, badge) in pending {
                    self.set_bool(player, &format!("{cell}.overclocked._visible"), overclocked)?;
                    if !badge.is_empty() {
                        let colour = overclocked.then_some(SKILL_GRADE_BONUS_HEX);
                        self.set_grade_text(player, &format!("{cell}.points"), &badge, colour)?;
                    } else if !matches!(
                        player.get_variable(self.movie, &format!("{cell}.points"))?,
                        AsValue::Undefined
                    ) {
                        self.set_string(player, &format!("{cell}.points.htmlText"), "")?;
                    }
                }
                self.pending_badge_repush_passes = self.pending_badge_repush_passes.saturating_sub(1);
                if self.pending_badge_repush_passes == 0 {
                    self.pending_badge_repush.clear();
                }
            }
            self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
            if self.settle_frames_remaining == 0 {
                // Guarantee CLIK `Tween` animations (which read wall-clock `getTimer()`) reach
                // their exact target pose even in fast release builds before `apply_info_card`
                // and `getBounds` sampling freeze the cached texture.
                self.finish_all_tweens(player);
            }
            if self.has_real_layout {
                self.update_3d_tilt(player)?;
                if !skills.is_overview_mode() {
                    self.apply_info_card(player)?;
                } else {
                    self.apply_plate(player)?;
                }
                if self.settle_frames_remaining == 0 {
                    self.refresh_hit_targets(player, skills)?;
                }
            }
        }
        Ok(true)
    }

    /// Runs the boot sequence for `UI_StatusMenu.StatusMenu` `"skills"` frame:
    /// 1. Waits until `_framesloaded >= _totalframes`.
    /// 2. Calls `_root.gotoAndStop("skills")`.
    /// 3. Waits until `skills.Tree1._x`, `skills.Tree2._x`, `skills.Tree3._x` are finite numbers.
    /// 4. Populates character/points/layout/branches/highlights/info card and marks `booted = true`.
    pub fn try_boot(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<bool, MovieError> {
        if self.booted {
            return Ok(true);
        }
        self.boot_ticks = self.boot_ticks.saturating_add(1);
        let total = self.get_number(player, "_totalframes")?;
        let loaded = self.get_number(player, "_framesloaded")?;
        if !total.is_finite() || total <= 0.0 || !loaded.is_finite() || loaded < total {
            if self.boot_ticks < SKILLS_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu skills movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        if !self.entered_skills {
            // Keep `header.icon4` (Missions diamond) enabled when entering Frame 10 (`"skills"`).
            let _ = self.set_bool(player, "bMissionLogEnabled", true);
            self.goto_and_stop_label(player, None, "skills")?;
            self.entered_skills = true;
        }

        let skills_tf = self.get_number(player, "skills._totalframes")?;
        let skills_cf = self.get_number(player, "skills._currentframe")?;
        let multi_frame_skills = skills_tf.is_finite() && skills_tf > 1.0;
        if multi_frame_skills && (!skills_cf.is_finite() || skills_cf < skills_tf) {
            if self.boot_ticks < SKILLS_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu skills clip did not reach its final frame within boot budget"
                    .to_string(),
            ));
        }

        let t1 = self.get_number(player, "skills.Tree1._x")?;
        let t2 = self.get_number(player, "skills.Tree2._x")?;
        let t3 = self.get_number(player, "skills.Tree3._x")?;
        if !(t1.is_finite() && t2.is_finite() && t3.is_finite()) {
            if self.boot_ticks < SKILLS_PREWARM_FRAMES {
                return Ok(false);
            }
            return Err(MovieError::Backend(
                "StatusMenu skills frame did not initialize skills.Tree1..Tree3 within boot budget"
                    .to_string(),
            ));
        }
        if multi_frame_skills {
            // Wait until Tree1..Tree3 have also reached their final timeline frame so `TweenBranch`
            // and `SetCharacter` portrait clips are never overwritten by opening intro frames.
            for tree in ["skills.Tree1", "skills.Tree2", "skills.Tree3"] {
                let tf = self.get_number(player, &format!("{tree}._totalframes"))?;
                let cf = self.get_number(player, &format!("{tree}._currentframe"))?;
                if tf.is_finite()
                    && tf > 1.0
                    && (!cf.is_finite() || cf < tf)
                    && self.boot_ticks < SKILLS_PREWARM_FRAMES
                {
                    return Ok(false);
                }
            }
        }

        // Finish any opening CLIK tweens on `skills`, its trees, `ActiveAbility`, and
        // `InformationBox` deterministically via `tweenEnd(true)` before `populate_once` measures
        // bounds (fast release builds step prewarm frames in <50 ms wall-clock time while CLIK
        // tweens advance by `getTimer()`).
        self.finish_all_tweens(player);
        if !self.populated {
            self.populate_once(player, skills)?;
            self.populated = true;
        }
        self.booted = true;
        Ok(true)
    }

    fn finish_all_tweens(&mut self, player: &mut RuffleMoviePlayer) {
        for clip in [
            "skills",
            "skills.Tree1",
            "skills.Tree2",
            "skills.Tree3",
            "skills.ActiveAbility",
            "skills.InformationBox",
            "skills.InformationBox.infoWrapper",
        ] {
            let _ = self.invoke_raw(player, &format!("{clip}.tweenEnd"), &[AsValue::Bool(true)]);
        }
        if let Some(selected) = self.selected_clip.clone()
            && selected.cell_path != "skills.ActiveAbility"
        {
            let _ = self.invoke_raw(
                player,
                &format!("{}.tweenEnd", selected.cell_path),
                &[AsValue::Bool(true)],
            );
        }
    }

    // -------------------------------------------------------------------------------------------- populate & layout

    fn populate_once(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<(), MovieError> {
        // 1. Character plate, initial points, clear default movie placeholder cells.
        self.invoke_raw(
            player,
            "skills.SetCharacter",
            &[
                AsValue::String(skills.class_mod_title().to_string()),
                AsValue::String(self.meta.class_name.clone()),
                AsValue::String(self.meta.portrait_url.clone()),
            ],
        )?;
        if !self.meta.portrait_url.is_empty() {
            let _ = self.invoke_raw(
                player,
                "skills.InformationBox.portrait.container.loadMovie",
                &[AsValue::String(self.meta.portrait_url.clone())],
            );
        }
        self.last_class_mod_title = Some(skills.class_mod_title().to_string());

        self.invoke_raw(
            player,
            "skills.SetSkillPoints",
            &[AsValue::Number(f64::from(skills.available_points()))],
        )?;
        self.last_points = Some(skills.available_points());

        self.invoke_raw(player, "skills.SetAllSkillIconsInvisible", &[])?;

        // 2. Apply SKILLS_LAYOUT, highlight header.nav4 (`Skills`), read 3D tilt, fit plate + info card.
        self.apply_skills_layout(player)?;

        // 3. Populate tree names, visible cells, and reset all Highlight clips to `"up"`.
        for (branch_idx, branch) in skills.branches().iter().enumerate() {
            self.invoke_raw(
                player,
                "skills.SetTreeName",
                &[
                    AsValue::Number(branch_idx as f64),
                    AsValue::String(branch.name.clone()),
                ],
            )?;
            for node in &branch.nodes {
                self.invoke_raw(
                    player,
                    "skills.SetCellVisible",
                    &[
                        AsValue::Number(branch_idx as f64),
                        AsValue::Number(node.tier as f64),
                        AsValue::Number(node.column as f64),
                    ],
                )?;
                let hl = Self::highlight_path(branch_idx, node.tier, node.column);
                let _ = self.goto_and_stop_label(player, Some(&hl), "up");
            }
        }
        let _ = self.goto_and_stop_label(player, Some("skills.ActiveAbility.highlight"), "up");

        let points_title = if self.meta.points_title.is_empty() {
            "SKILL POINTS"
        } else {
            self.meta.points_title.as_str()
        };
        self.invoke_raw(
            player,
            "skills.InformationBox.SetRemainingPointsTitle",
            &[AsValue::String(points_title.to_string())],
        )?;
        Ok(())
    }

    fn apply_skills_layout(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.set_bool(player, "ring._visible", false)?;

        self.set_number(player, "header._xscale", HEADER_SCALE * 100.0)?;
        self.set_number(player, "header._yscale", HEADER_SCALE * 100.0)?;
        if let Some(hb) = self.read_bounds_root(player, "header")? {
            self.has_real_layout = true;
            self.move_clip(
                player,
                "header",
                None,
                HEADER_CENTRE_X - (hb.x_min + hb.x_max) * 0.5,
                HEADER_DY,
            )?;
        }

        // Keep Missions tab enabled and highlight `header.nav4` (`Skills`) cleanly as glowing yellow.
        let _ = self.set_bool(player, "bMissionLogEnabled", true);
        let _ = self.goto_and_stop_label(player, Some("header"), "skills");
        for candidate in StatusMenuTab::ALL {
            let frame = if candidate == StatusMenuTab::Skills {
                "selected"
            } else {
                "up"
            };
            let clip = format!("header.{}", candidate.nav_clip_name());
            let _ = self.goto_and_stop_label(player, Some(&clip), frame);
        }
        let _ = self.set_string(player, "activeTab", StatusMenuTab::Skills.frame_label());

        self.move_clip(player, "skills", None, TREES_DX, TREES_DY)?;
        // Apply live `StatusMenuExGFxMovie` Frame 10 `skills` clip scale (`93.0`, 2026-12-11).
        self.set_number(player, "skills._xscale", SKILLS_STAGE_SCALE_PCT)?;
        self.set_number(player, "skills._yscale", SKILLS_STAGE_SCALE_PCT)?;
        self.move_clip(player, "tooltips", None, HINT_DX, HINT_DY)?;

        self.update_3d_tilt(player)?;
        self.apply_info_card(player)?;
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = self.get_number(player, "skills._yrotation")?;
        let ox = self.get_number(player, "skills._x")?;
        let oy = self.get_number(player, "skills._y")?;
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_SKILLS_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() { ox } else { 640.0 };
        let y = if oy.is_finite() { oy } else { 360.0 };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn apply_plate(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let raw_scale = self.get_number(player, "skills._xscale")?;
        let scale = if raw_scale.is_finite() && raw_scale.abs() > 1.0e-3 {
            raw_scale / 100.0
        } else {
            1.0
        };
        let plate = "skills.ActiveAbility";
        self.set_number(player, &format!("{plate}._x"), PLATE_HOME_X + PLATE_DX / scale)?;
        self.set_number(player, &format!("{plate}._y"), PLATE_HOME_Y + PLATE_DY / scale)?;
        self.set_number(player, &format!("{plate}._xscale"), PLATE_SCALE_X)?;
        self.set_number(player, &format!("{plate}._yscale"), PLATE_SCALE_Y)?;
        let depth = self.invoke_number(player, &format!("{plate}.getDepth"), &[])?;
        if !depth.is_finite() || (depth - PLATE_DEPTH).abs() > 0.5 {
            self.invoke_raw(
                player,
                &format!("{plate}.swapDepths"),
                &[AsValue::Number(PLATE_DEPTH)],
            )?;
        }
        Ok(())
    }

    fn apply_info_card(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.apply_plate(player)?;
        let info = "skills.InformationBox";
        let wrapper = "skills.InformationBox.infoWrapper";
        let bkgd = "skills.InformationBox.infoWrapper.DescriptionBkgd";

        if self.wrapper_home_y.is_none() {
            let y = self.get_number(player, &format!("{wrapper}._y"))?;
            if y.is_finite() {
                self.wrapper_home_y = Some(y);
            }
        }
        if let Some(home_y) = self.wrapper_home_y {
            let info_ys = self.get_number(player, &format!("{info}._yscale"))?;
            let skills_xs = self.get_number(player, "skills._xscale")?;
            let iy = if info_ys.is_finite() && info_ys.abs() > 1.0e-3 {
                info_ys / 100.0
            } else {
                1.0
            };
            let sx = if skills_xs.is_finite() && skills_xs.abs() > 1.0e-3 {
                skills_xs / 100.0
            } else {
                1.0
            };
            let unit = iy * sx;
            if unit.is_finite() && unit.abs() > 1.0e-3 {
                self.set_number(player, &format!("{wrapper}._y"), home_y + PLATE_UP / unit)?;
            }
        }

        // Keep `DescriptionBkgd._yscale` at least at its authored home scale (UNVERIFIED visual polish)
        // so 6+ line descriptions like `Ward` sit cleanly inside the bottom yellow border with breathing
        // room without distorting font glyphs or shifting the Siren portrait plate below into the footer.
        let bkgd_ys_path = format!("{bkgd}._yscale");
        let cur_bkgd_ys = self.get_number(player, &bkgd_ys_path)?;
        if self.bkgd_home_yscale.is_none() && cur_bkgd_ys.is_finite() && cur_bkgd_ys > 1.0 {
            self.bkgd_home_yscale = Some(cur_bkgd_ys);
        }
        if let Some(home_ys) = self.bkgd_home_yscale {
            let min_ys = home_ys * CARD_BKGD_MIN_Y_RATIO;
            if !cur_bkgd_ys.is_finite() || cur_bkgd_ys + 0.5 < min_ys {
                self.set_number(player, &bkgd_ys_path, min_ys)?;
            }
        }

        let Some(b) = self.read_bounds_root(player, bkgd)? else {
            return Ok(());
        };
        if !b.width().is_finite() || b.width() <= 0.0 {
            return Ok(());
        }
        self.has_real_layout = true;
        let (mr_x, _) = self.tilt.to_movie(CARD_LEFT + CARD_WIDTH, CARD_TOP);
        let (ml_x, _) = self.tilt.to_movie(CARD_LEFT, CARD_TOP);
        let movie_width = mr_x - ml_x;
        let bounds_width = movie_width / CARD_BOUNDS_SHARE;
        if !bounds_width.is_finite() || bounds_width <= 0.0 {
            return Ok(());
        }
        if (b.width() - bounds_width).abs() > 1.5 {
            let factor = bounds_width / b.width();
            if !(factor > 0.3 && factor < 4.0) {
                return Ok(());
            }
            let cur_xs = self.get_number(player, &format!("{info}._xscale"))?;
            let cur_ys = self.get_number(player, &format!("{info}._yscale"))?;
            if cur_xs.is_finite() && cur_ys.is_finite() {
                self.set_number(player, &format!("{info}._xscale"), cur_xs * factor)?;
                self.set_number(
                    player,
                    &format!("{info}._yscale"),
                    cur_ys * factor * CARD_Y_STRETCH,
                )?;
            }
        }
        let Some(f) = self.read_bounds_root(player, bkgd)? else {
            return Ok(());
        };
        let (tl_x, tl_y) = self.tilt.to_movie(CARD_LEFT, CARD_TOP);
        let dx = tl_x - CARD_INSET_LEFT * bounds_width - f.x_min;
        let dy = tl_y - CARD_INSET_TOP * bounds_width - f.y_min;
        if dx.is_finite() && dy.is_finite() && (dx.abs() > 1.0 || dy.abs() > 1.0) {
            self.move_clip(player, info, Some("skills"), dx, dy)?;
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- state sync

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
        immediate: bool,
    ) -> Result<bool, MovieError> {
        let mut transition_triggered = false;

        // 1. Character Class Mod title & skill point counter.
        if self.last_class_mod_title.as_deref() != Some(skills.class_mod_title()) {
            self.invoke_raw(
                player,
                "skills.SetCharacter",
                &[
                    AsValue::String(skills.class_mod_title().to_string()),
                    AsValue::String(self.meta.class_name.clone()),
                    AsValue::String(self.meta.portrait_url.clone()),
                ],
            )?;
            if !self.meta.portrait_url.is_empty() {
                let _ = self.invoke_raw(
                    player,
                    "skills.InformationBox.portrait.container.loadMovie",
                    &[AsValue::String(self.meta.portrait_url.clone())],
                );
            }
            self.last_class_mod_title = Some(skills.class_mod_title().to_string());
        }

        if self.last_points != Some(skills.available_points()) {
            self.invoke_raw(
                player,
                "skills.SetSkillPoints",
                &[AsValue::Number(f64::from(skills.available_points()))],
            )?;
            self.last_points = Some(skills.available_points());
        }

        // 2. Render branch progress bars, cell states, icon SWFs, Class Mod cyan overclocked badges,
        //    and ActiveAbility BackgroundState + untinted `owIcon`.
        self.render_ranks(player, skills)?;

        // 3. Overview toggle vs 3D branch carousel.
        let overview = skills.is_overview_mode();
        let selected_branch = skills.selected_tree().min(MAYA_TREE_COUNT - 1);
        let overview_changed = self.last_overview != Some(overview);
        let branch_changed = self.last_selected_branch != Some(selected_branch);

        if overview_changed {
            self.set_bool(player, "skills.InformationBox._visible", !overview)?;
            self.set_bool(player, "skills.arrowLeft._visible", !overview)?;
            self.set_bool(player, "skills.arrowRight._visible", !overview)?;
            transition_triggered = true;
        }

        if overview_changed || branch_changed {
            if overview {
                self.update_overview(player, selected_branch, immediate)?;
            } else {
                self.update_branch(player, selected_branch, immediate)?;
            }
            self.last_overview = Some(overview);
            self.last_selected_branch = Some(selected_branch);
            transition_triggered = true;
        }

        // 4. Cell alpha dimming for locked tiers in Overview mode (`_alpha = 55`, else `100`),
        //    diff-skipped per cell so cursor moves never rewrite unchanged `_alpha` properties.
        for (branch_idx, branch) in skills.branches().iter().enumerate() {
            for node in &branch.nodes {
                let open = skills.is_tier_unlocked(branch_idx, node.tier);
                let cell = Self::cell_path(branch_idx, node.tier, node.column);
                let alpha = if overview && !open {
                    OVERVIEW_LOCKED_ALPHA
                } else {
                    100.0
                };
                let alpha_tenths = (alpha * 10.0).round() as u16;
                if self.displayed_cell_alphas.get(&cell).copied() != Some(alpha_tenths) {
                    self.set_number(player, &format!("{cell}._alpha"), alpha)?;
                    self.displayed_cell_alphas.insert(cell, alpha_tenths);
                }
            }
        }

        // 5. Selection highlight (`over` / `over_KillSkill` + `TweenZPos(200, 0.2)`), InfoBox, tooltips.
        let sel_changed = self.sync_selection(player, skills, overview)?;
        transition_triggered |= sel_changed;

        self.sync_tooltips(player, skills, overview)?;
        Ok(transition_triggered)
    }

    fn render_ranks(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<(), MovieError> {
        for (branch_idx, branch) in skills.branches().iter().enumerate() {
            let frame = branch_progress_frame(skills, branch_idx);
            if self.displayed_progress[branch_idx] != Some(frame) {
                self.invoke_raw(
                    player,
                    "skills.SetBranchProgression",
                    &[AsValue::Number(branch_idx as f64), AsValue::Number(f64::from(frame))],
                )?;
                self.displayed_progress[branch_idx] = Some(frame);
            }

            for node in &branch.nodes {
                let open = skills.is_tier_unlocked(branch_idx, node.tier);
                let state = cell_visual_state(node, open);
                let is_disabled = !open && node.rank == 0;
                let cell = Self::cell_path(branch_idx, node.tier, node.column);
                let cell_state_changed =
                    self.displayed_cell_states.get(&cell).map(String::as_str) != Some(state.as_str());
                if cell_state_changed {
                    self.invoke_raw(
                        player,
                        &format!("{cell}.SetState"),
                        &[AsValue::String(state.clone())],
                    )?;
                    if !node.icon_url.is_empty() {
                        self.invoke_raw(
                            player,
                            &format!("{cell}.iconContainer.loadMovie"),
                            &[AsValue::String(node.icon_url.clone())],
                        )?;
                    }
                    self.displayed_cell_states.insert(cell.clone(), state);
                    // `SetState` can reset internal cell child clips; force badge re-push.
                    self.displayed_cell_badges.remove(&cell);
                }

                // Class Mod bonuses apply once at least 1 skill point is invested.
                let raw_bonus = skills.skill_bonus(&node.id);
                let (badge_text, overclocked) = format_rank_badge(node.rank, raw_bonus, node.max_rank);
                let target_badge = if is_disabled {
                    String::new()
                } else {
                    badge_text
                };
                let next_badge_key = (overclocked, target_badge);
                if cell_state_changed {
                    self.pending_badge_repush
                        .insert(cell.clone(), next_badge_key.clone());
                    self.pending_badge_repush_passes = 2;
                } else {
                    self.pending_badge_repush.remove(&cell);
                }
                if self.displayed_cell_badges.get(&cell) != Some(&next_badge_key) {
                    self.set_bool(player, &format!("{cell}.overclocked._visible"), overclocked)?;
                    if !next_badge_key.1.is_empty() {
                        let colour = overclocked.then_some(SKILL_GRADE_BONUS_HEX);
                        self.set_grade_text(
                            player,
                            &format!("{cell}.points"),
                            &next_badge_key.1,
                            colour,
                        )?;
                    } else if !matches!(
                        player.get_variable(self.movie, &format!("{cell}.points"))?,
                        AsValue::Undefined
                    ) {
                        // Clear any stale badge left behind when a tier re-locks after a respec,
                        // WITHOUT writing to a missing `{cell}.points` on frame `"disabled"` (which
                        // in Ruffle AVM1 would auto-create a dummy Object that permanently shadows
                        // the real Flash `points` TextField once `SetState("enabled")` runs).
                        self.set_string(player, &format!("{cell}.points.htmlText"), "")?;
                    }
                    self.displayed_cell_badges.insert(cell, next_badge_key);
                }
            }
        }

        // ActiveAbility (`Phaselock`) plate: frames 1..=4 + untinted `owIcon` for frames > 1.
        let action = skills.action_skill();
        let grade = action.rank.min(action.max_rank);
        let points = skills.available_points();
        let action_state: u8 = if grade >= action.max_rank {
            4
        } else if grade > 0 {
            3
        } else if points > 0 {
            2
        } else {
            1
        };
        let action_bg = "skills.ActiveAbility.BackgroundState";
        if self.displayed_action_state != Some(action_state) {
            self.invoke_raw(
                player,
                &format!("{action_bg}.gotoAndStop"),
                &[AsValue::Number(f64::from(action_state))],
            )?;
            let tinted = format!("{action_bg}.iconContainer");
            let plain = format!("{action_bg}.owIcon");
            if action_state > 1 && !self.action_ow_icon_created {
                self.invoke_raw(
                    player,
                    &format!("{action_bg}.createEmptyMovieClip"),
                    &[AsValue::String("owIcon".to_string()), AsValue::Number(6.0)],
                )?;
                for key in ["_x", "_y", "_xscale", "_yscale"] {
                    let val = self.get_number(player, &format!("{tinted}.{key}"))?;
                    if val.is_finite() {
                        self.set_number(player, &format!("{plain}.{key}"), val)?;
                    }
                }
                self.action_ow_icon_created = true;
            }
            let use_plain = action_state > 1;
            self.set_bool(player, &format!("{tinted}._visible"), !use_plain)?;
            if self.action_ow_icon_created {
                self.set_bool(player, &format!("{plain}._visible"), use_plain)?;
            }
            let target = if use_plain { &plain } else { &tinted };
            if !action.icon_url.is_empty() {
                self.invoke_raw(
                    player,
                    &format!("{target}.loadMovie"),
                    &[AsValue::String(action.icon_url.clone())],
                )?;
            }
            self.displayed_action_state = Some(action_state);
            self.displayed_action_badge = None;
        }
        let target_action_badge = if grade > 0 || points > 0 {
            format_rank_badge(grade, 0, action.max_rank).0
        } else {
            String::new()
        };
        if self.displayed_action_badge.as_deref() != Some(target_action_badge.as_str()) {
            if !target_action_badge.is_empty() {
                self.set_grade_text(
                    player,
                    &format!("{action_bg}.points"),
                    &target_action_badge,
                    None,
                )?;
            } else if !matches!(
                player.get_variable(self.movie, &format!("{action_bg}.points"))?,
                AsValue::Undefined
            ) {
                self.set_string(player, &format!("{action_bg}.points.htmlText"), "")?;
            }
            self.displayed_action_badge = Some(target_action_badge);
        }
        Ok(())
    }

    fn update_branch(
        &mut self,
        player: &mut RuffleMoviePlayer,
        selected_branch: usize,
        immediate: bool,
    ) -> Result<(), MovieError> {
        self.invoke_raw(
            player,
            "skills.BubbleSortBranchDepths",
            &[AsValue::Number((selected_branch + 1) as f64)],
        )?;
        for i in 0..MAYA_TREE_COUNT {
            let pose = branch_tween_pose(i as i32 - selected_branch as i32);
            self.invoke_raw(
                player,
                "skills.TweenBranch",
                &[
                    AsValue::Number((i + 1) as f64),
                    AsValue::Bool(immediate),
                    AsValue::Number(0.3),
                    AsValue::Number(pose.x),
                    AsValue::Number(pose.y),
                    AsValue::Number(0.0),
                    AsValue::Number(pose.scale_x),
                    AsValue::Number(pose.scale_y),
                    AsValue::Number(pose.alpha),
                ],
            )?;
            // Tree left of the selected one sits behind the Siren plate in BL2.
            self.set_bool(
                player,
                &format!("skills.Tree{}.TreeName._visible", i + 1),
                i >= selected_branch,
            )?;
        }
        Ok(())
    }

    fn update_overview(
        &mut self,
        player: &mut RuffleMoviePlayer,
        selected_branch: usize,
        immediate: bool,
    ) -> Result<(), MovieError> {
        self.invoke_raw(
            player,
            "skills.BubbleSortBranchDepths",
            &[AsValue::Number((selected_branch + 1) as f64)],
        )?;
        for (i, pose) in OVERVIEW_POSES.iter().enumerate() {
            self.invoke_raw(
                player,
                "skills.TweenBranch",
                &[
                    AsValue::Number((i + 1) as f64),
                    AsValue::Bool(immediate),
                    AsValue::Number(0.3),
                    AsValue::Number(pose.x + OVERVIEW_SHIFT_X),
                    AsValue::Number(pose.y + OVERVIEW_SHIFT_Y),
                    AsValue::Number(0.0),
                    AsValue::Number(pose.sx),
                    AsValue::Number(pose.sy),
                    AsValue::Number(100.0),
                ],
            )?;
            self.set_bool(
                player,
                &format!("skills.Tree{}.TreeName._visible", i + 1),
                true,
            )?;
        }
        Ok(())
    }

    fn sync_selection(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
        overview: bool,
    ) -> Result<bool, MovieError> {
        if overview {
            let mut changed = false;
            if let Some(prev) = self.selected_clip.take() {
                let _ = self.goto_and_stop_label(player, Some(&prev.highlight_path), "up");
                if prev.cell_path != "skills.ActiveAbility" {
                    self.invoke_raw(
                        player,
                        &format!("{}.TweenZPos", prev.cell_path),
                        &[AsValue::Number(0.0), AsValue::Number(0.2)],
                    )?;
                }
                changed = true;
            }
            self.apply_plate(player)?;
            return Ok(changed);
        }

        let (next_clip, selected_node, locked, bonus) = if skills.is_action_skill_selected() {
            (
                SelectedClip {
                    cell_path: "skills.ActiveAbility".to_string(),
                    highlight_path: "skills.ActiveAbility.highlight".to_string(),
                    kill_skill: skills.action_skill().is_kill_skill,
                },
                skills.action_skill(),
                false,
                0u8,
            )
        } else {
            let b_idx = skills.selected_tree().min(MAYA_TREE_COUNT - 1);
            let branch = &skills.branches()[b_idx];
            if let Some(node) = branch.nodes.get(skills.cursor_index()) {
                let locked = !skills.is_tier_unlocked(b_idx, node.tier);
                let bonus = skills.skill_bonus(&node.id);
                (
                    SelectedClip {
                        cell_path: Self::cell_path(b_idx, node.tier, node.column),
                        highlight_path: Self::highlight_path(b_idx, node.tier, node.column),
                        kill_skill: node.is_kill_skill,
                    },
                    node,
                    locked,
                    bonus,
                )
            } else {
                (
                    SelectedClip {
                        cell_path: "skills.ActiveAbility".to_string(),
                        highlight_path: "skills.ActiveAbility.highlight".to_string(),
                        kill_skill: skills.action_skill().is_kill_skill,
                    },
                    skills.action_skill(),
                    false,
                    0u8,
                )
            }
        };

        let mut clip_changed = false;
        if self.selected_clip.as_ref() != Some(&next_clip) {
            if let Some(prev) = self.selected_clip.take() {
                let _ = self.goto_and_stop_label(player, Some(&prev.highlight_path), "up");
                if prev.cell_path != "skills.ActiveAbility" {
                    self.invoke_raw(
                        player,
                        &format!("{}.TweenZPos", prev.cell_path),
                        &[AsValue::Number(0.0), AsValue::Number(0.2)],
                    )?;
                }
            }
            let hl_frame = if next_clip.kill_skill {
                "over_KillSkill"
            } else {
                "over"
            };
            let _ = self.goto_and_stop_label(player, Some(&next_clip.highlight_path), hl_frame);
            if next_clip.cell_path != "skills.ActiveAbility" {
                self.invoke_raw(
                    player,
                    &format!("{}.TweenZPos", next_clip.cell_path),
                    &[AsValue::Number(200.0), AsValue::Number(0.2)],
                )?;
            }
            self.selected_clip = Some(next_clip);
            clip_changed = true;
        }

        // Re-assert plate + info card fit and populate `InformationBox.SetInfo` + `$WillowBody` name.
        let lock_preview = selected_tier_lock_preview(skills);
        let body_html = skill_info_html_with_lock_preview(
            selected_node,
            locked,
            bonus,
            &self.meta.strings,
            lock_preview.as_ref(),
        );
        let wrapped_desc = format!(
            "<textformat leading=\"{DESCRIPTION_LEADING}\"><font face=\"$WillowBody\" size=\"{DESCRIPTION_SIZE}\">{body_html}</font></textformat>"
        );
        let next_info_key = (selected_node.name.clone(), wrapped_desc);
        if clip_changed || self.last_info_key.as_ref() != Some(&next_info_key) {
            self.apply_info_card(player)?;
            self.invoke_raw(
                player,
                "skills.InformationBox.SetInfo",
                &[
                    AsValue::String(next_info_key.0.clone()),
                    AsValue::String(next_info_key.1.clone()),
                ],
            )?;
            // Re-assert the `DescriptionBkgd._yscale` floor immediately after `SetInfo` so there is
            // zero 1-frame shrink flash before the next settle tick (`UNVERIFIED` visual polish).
            if let Some(home_ys) = self.bkgd_home_yscale {
                let bkgd_ys_path = "skills.InformationBox.infoWrapper.DescriptionBkgd._yscale";
                let cur_bkgd_ys = self.get_number(player, bkgd_ys_path)?;
                let min_ys = home_ys * CARD_BKGD_MIN_Y_RATIO;
                if !cur_bkgd_ys.is_finite() || cur_bkgd_ys + 0.5 < min_ys {
                    self.set_number(player, bkgd_ys_path, min_ys)?;
                }
            }
            let escaped_name = escape_flash_html(&next_info_key.0);
            self.set_string(
                player,
                "skills.InformationBox.infoWrapper.SkillName.htmlText",
                &format!("<font face=\"$WillowBody\">{escaped_name}</font>"),
            )?;
            self.last_info_key = Some(next_info_key);
        }
        Ok(clip_changed)
    }

    fn sync_tooltips(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
        overview: bool,
    ) -> Result<(), MovieError> {
        let html = if let Some(summary) = self.respec_confirm.pending() {
            let prompt = escape_flash_html(&summary.prompt_text());
            format!(
                "<textformat leading=\"{SKILL_TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"{SKILL_COLOR_CURRENT}\">{prompt}</font></p></textformat>"
            )
        } else {
            let can_spend = if overview {
                false
            } else if skills.is_action_skill_selected() {
                skills
                    .can_allocate_node(ACTION_SKILL_TREE_INDEX, 0)
                    .is_ok()
            } else {
                skills
                    .can_allocate_node(skills.selected_tree(), skills.cursor_index())
                    .is_ok()
            };

            let spend_label = format_tooltip_with_key(
                &self.meta.strings.spend_point,
                "[Enter]",
                "[Enter] Spend Point",
            );
            let overview_label = format_tooltip_with_key(
                &self.meta.strings.overview,
                "[Q]",
                "[Q] Toggle Overview",
            );
            let close_label = format_tooltip_with_key(
                &self.meta.strings.close,
                "[Escape]",
                "[Escape] Close",
            )
            .replace("[Esc]", "[Escape]");

            let mut tips: Vec<&str> = Vec::with_capacity(3);
            if can_spend {
                tips.push(spend_label.as_str());
            }
            tips.push(overview_label.as_str());
            tips.push(close_label.as_str());

            let escaped_tips: Vec<String> = tips.into_iter().map(escape_flash_html).collect();
            format!(
                "<textformat leading=\"{SKILL_TOOLTIP_LEADING}\"><p align=\"center\"><font face=\"$WillowBody\" size=\"15\" color=\"{SKILL_TOOLTIP_HEX}\">{}</font></p></textformat>",
                escaped_tips.join("    ")
            )
        };
        if self.last_tooltip_html.as_deref() == Some(html.as_str()) {
            return Ok(());
        }
        self.set_bool(player, "tooltips.tooltips.html", true)?;
        self.set_string(player, "tooltips.tooltips.htmlText", &html)?;
        self.last_tooltip_html = Some(html);
        Ok(())
    }

    fn set_grade_text(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
        colour_override: Option<&str>,
    ) -> Result<(), MovieError> {
        let color_hex = match colour_override {
            Some(c) => c.to_string(),
            None => {
                let raw = self.get_number(player, &format!("{path}.textColor"))?;
                if raw.is_finite() && raw > 0.0 {
                    format!("{:06x}", (raw as u32) & 0x00FF_FFFF)
                } else {
                    SKILL_GRADE_DEFAULT_HEX.to_string()
                }
            }
        };
        self.set_bool(player, &format!("{path}.html"), true)?;
        self.set_string(
            player,
            &format!("{path}.htmlText"),
            &format!("<font face=\"$WillowBody\" size=\"13\" color=\"#{color_hex}\">{value}</font>"),
        )
    }

    // -------------------------------------------------------------------------------------------- getBounds hit-testing

    /// Samples `getBounds(_root)` across `ActiveAbility`, active branch skill cells, carousel arrows,
    /// header nav tabs, and close button, projecting each through `self.tilt` into `1280x720` stage
    /// space (`tools/hud_overlay/skills.js:394-426`).
    pub fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        skills: &MayaSkillTreeState,
    ) -> Result<(), MovieError> {
        self.hit_rects.clear();
        let overview = skills.is_overview_mode();

        if !overview {
            // ActiveAbility goes first so skill cells stack ABOVE it (reverse-checked in `hit_test`).
            if let Some(b) = self.read_bounds_root(player, "skills.ActiveAbility")? {
                self.hit_rects.push(SkillsHitRect {
                    target: SkillsHitTarget::ActionSkill,
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
            let b_idx = skills.selected_tree().min(MAYA_TREE_COUNT - 1);
            for (node_idx, node) in skills.branches()[b_idx].nodes.iter().enumerate() {
                let cell = Self::cell_path(b_idx, node.tier, node.column);
                if let Some(b) = self.read_bounds_root(player, &cell)? {
                    self.hit_rects.push(SkillsHitRect {
                        target: SkillsHitTarget::SkillNode {
                            tree_idx: b_idx,
                            node_idx,
                        },
                        screen_rect: self.tilt.project_rect_f32(b),
                    });
                }
            }
            if let Some(b) = self.read_bounds_root(player, "skills.arrowLeft")? {
                self.hit_rects.push(SkillsHitRect {
                    target: SkillsHitTarget::PrevBranch,
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
            if let Some(b) = self.read_bounds_root(player, "skills.arrowRight")? {
                self.hit_rects.push(SkillsHitRect {
                    target: SkillsHitTarget::NextBranch,
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }

        for tab in StatusMenuTab::ALL {
            let path = format!("header.{}", tab.nav_clip_name());
            if let Some(b) = self.read_bounds_root(player, &path)? {
                self.hit_rects.push(SkillsHitRect {
                    target: SkillsHitTarget::NavTab(tab),
                    screen_rect: self.tilt.project_rect_f32(b),
                });
            }
        }
        if let Some(b) = self.read_bounds_root(player, "header.pcCloseButton")? {
            self.hit_rects.push(SkillsHitRect {
                target: SkillsHitTarget::CloseButton,
                screen_rect: self.tilt.project_rect_f32(b),
            });
        }
        Ok(())
    }

    // -------------------------------------------------------------------------------------------- clip path & AVM1 helpers

    fn cell_path(branch_idx: usize, tier_idx: usize, col: usize) -> String {
        format!(
            "skills.Tree{}.SkillRow{}.Cell{}",
            branch_idx + 1,
            tier_idx + 1,
            col + 1
        )
    }

    fn highlight_path(branch_idx: usize, tier_idx: usize, col: usize) -> String {
        format!(
            "skills.Tree{}.SkillRow{}.Highlight{}",
            branch_idx + 1,
            tier_idx + 1,
            col + 1
        )
    }

    fn move_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        parent: Option<&str>,
        dx: f64,
        dy: f64,
    ) -> Result<(), MovieError> {
        let parent_scale = match parent {
            Some(p) => {
                let raw = self.get_number(player, &format!("{p}._xscale"))?;
                if raw.is_finite() && raw.abs() > 1.0e-3 {
                    raw / 100.0
                } else {
                    1.0
                }
            }
            None => {
                let raw = self.get_number(player, "_xscale")?;
                if raw.is_finite() && raw.abs() > 1.0e-3 {
                    raw / 100.0
                } else {
                    1.0
                }
            }
        };
        let cur_x = self.get_number(player, &format!("{path}._x"))?;
        let cur_y = self.get_number(player, &format!("{path}._y"))?;
        if cur_x.is_finite() {
            self.set_number(player, &format!("{path}._x"), cur_x + dx / parent_scale)?;
        }
        if cur_y.is_finite() {
            self.set_number(player, &format!("{path}._y"), cur_y + dy / parent_scale)?;
        }
        Ok(())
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

    fn invoke_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<f64, MovieError> {
        let val = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(match val {
            AsValue::Number(n) => n,
            _ => f64::NAN,
        })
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

    /// Builds a synthetic 2-frame StatusMenu SWF with a `"skills"` frame label and AVM1 recording
    /// stubs on `_root.skills`, `skills.InformationBox`, `skills.ActiveAbility`, and
    /// `skills.Tree1..Tree3` (`AGENTS.md` rule 9: synthetic fixtures only).
    fn build_synthetic_skills_status_menu_swf() -> Vec<u8> {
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
        // Defines `parent.method_name = function(a, b, c) { _root[log_field] = a; }` (or stores `arg_idx`).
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
            header_payload.push(0); // anonymous function name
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

        let mut frame1_asm = Vec::new();
        frame1_asm.push(OP_STOP);
        frame1_asm.push(OP_END);

        let mut skills_asm = Vec::new();
        init_child(&mut skills_asm, &[], "ring");
        init_child(&mut skills_asm, &[], "header");
        for nav in ["nav1", "nav2", "nav3", "nav4", "nav5", "pcCloseButton"] {
            init_child(&mut skills_asm, &["header"], nav);
        }
        init_child(&mut skills_asm, &[], "tooltips");
        init_child(&mut skills_asm, &["tooltips"], "tooltips");
        init_child(&mut skills_asm, &[], "skills");
        set_num(&mut skills_asm, &["skills"], "_x", 640);
        set_num(&mut skills_asm, &["skills"], "_y", 360);
        set_num(&mut skills_asm, &["skills"], "_xscale", 100);
        set_num(&mut skills_asm, &["skills"], "_yscale", 100);
        init_child(&mut skills_asm, &["skills"], "arrowLeft");
        init_child(&mut skills_asm, &["skills"], "arrowRight");

        init_child(&mut skills_asm, &["skills"], "ActiveAbility");
        init_child(&mut skills_asm, &["skills", "ActiveAbility"], "highlight");
        init_child(&mut skills_asm, &["skills", "ActiveAbility"], "BackgroundState");
        init_child(
            &mut skills_asm,
            &["skills", "ActiveAbility", "BackgroundState"],
            "iconContainer",
        );
        init_child(
            &mut skills_asm,
            &["skills", "ActiveAbility", "BackgroundState"],
            "points",
        );

        init_child(&mut skills_asm, &["skills"], "InformationBox");
        init_child(&mut skills_asm, &["skills", "InformationBox"], "infoWrapper");
        init_child(
            &mut skills_asm,
            &["skills", "InformationBox", "infoWrapper"],
            "SkillName",
        );

        for t in ["Tree1", "Tree2", "Tree3"] {
            init_child(&mut skills_asm, &["skills"], t);
            set_num(&mut skills_asm, &["skills", t], "_x", 0);
            init_child(&mut skills_asm, &["skills", t], "TreeName");
            for r in ["SkillRow1", "SkillRow2", "SkillRow3", "SkillRow4", "SkillRow5", "SkillRow6"] {
                init_child(&mut skills_asm, &["skills", t], r);
                for c in ["Cell1", "Cell2", "Cell3"] {
                    init_child(&mut skills_asm, &["skills", t, r], c);
                    init_child(&mut skills_asm, &["skills", t, r, c], "overclocked");
                    init_child(&mut skills_asm, &["skills", t, r, c], "points");
                    init_child(&mut skills_asm, &["skills", t, r, c], "iconContainer");
                    define_setter_fn(
                        &mut skills_asm,
                        &["skills", t, r, c],
                        "SetState",
                        &["st"],
                        &[("last_cell_state", "st")],
                    );
                }
                for h in ["Highlight1", "Highlight2", "Highlight3"] {
                    init_child(&mut skills_asm, &["skills", t, r], h);
                }
            }
        }

        // Recording methods on `_root.skills` and `_root.skills.InformationBox`.
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "SetCharacter",
            &["cm", "cls", "port"],
            &[
                ("rec_cm", "cm"),
                ("rec_cls", "cls"),
                ("rec_port", "port"),
            ],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "SetSkillPoints",
            &["pts"],
            &[("rec_pts", "pts")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "SetTreeName",
            &["idx", "nm"],
            &[("rec_last_tree_name", "nm")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "SetCellVisible",
            &["b", "t", "c"],
            &[("rec_last_cell_b", "b")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "SetBranchProgression",
            &["b", "fr"],
            &[("rec_prog_b", "b"), ("rec_prog_fr", "fr")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "BubbleSortBranchDepths",
            &["b"],
            &[("rec_bubble", "b")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills"],
            "TweenBranch",
            &["b", "imm", "dur", "x", "y", "z", "sx", "sy", "a"],
            &[("rec_tween_b", "b"), ("rec_tween_x", "x")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills", "InformationBox"],
            "SetInfo",
            &["nm", "desc"],
            &[("rec_info_name", "nm"), ("rec_info_desc", "desc")],
        );
        define_setter_fn(
            &mut skills_asm,
            &["skills", "InformationBox"],
            "SetRemainingPointsTitle",
            &["t"],
            &[("rec_pts_title", "t")],
        );

        skills_asm.push(OP_STOP);
        skills_asm.push(OP_END);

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
        let skills_label = SwfStr::from_utf8_str("skills");
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&frame1_asm),
            Tag::ShowFrame,
            Tag::FrameLabel(FrameLabel {
                label: skills_label,
                is_anchor: false,
            }),
            Tag::DoAction(&skills_asm),
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic skills SWF must serialize");
        out
    }

    #[test]
    fn skill_info_html_renders_current_next_locked_and_class_mod_note() {
        let mut node = SkillNodeDesc {
            id: "Synth.SkillA".to_string(),
            name: "Synth Skill".to_string(),
            summary: "Improves shield capacity.".to_string(),
            description_html: "Improves shield capacity.".to_string(),
            icon_url: String::new(),
            stats_by_grade: vec![
                vec![],
                vec![SkillStatLine {
                    before: "Capacity: ".to_string(),
                    number: "+5%".to_string(),
                    after: "".to_string(),
                }],
                vec![SkillStatLine {
                    before: "Capacity: ".to_string(),
                    number: "+10%".to_string(),
                    after: "".to_string(),
                }],
                vec![SkillStatLine {
                    before: "Capacity: ".to_string(),
                    number: "+15%".to_string(),
                    after: "".to_string(),
                }],
                vec![SkillStatLine {
                    before: "Capacity: ".to_string(),
                    number: "+20%".to_string(),
                    after: "".to_string(),
                }],
            ],
            tier: 0,
            column: 0,
            max_rank: 2,
            rank: 0,
            is_kill_skill: false,
            is_action_skill: false,
        };
        let mut strings = SkillTreeStrings::default();
        strings.next_level = "Next Level".to_string();
        strings.class_mod_bonus = "+%n %s from Class Mod".to_string();
        strings.class_mod_untrained = "(Untrained)".to_string();
        strings.point_singular = "point".to_string();
        strings.point_plural = "points".to_string();

        // Locked, rank 0, bonus 2 -> grey locked wrapper, next level uses grade 1 (ignores bonus while locked), cyan untrained note.
        let locked_html = skill_info_html(&node, true, 2, &strings);
        assert!(locked_html.starts_with(&format!("<font color=\"{SKILL_COLOR_LOCKED}\">")));
        assert!(locked_html.contains("<i>Next Level\nCapacity: +5%</i>"));
        assert!(locked_html.contains("+2 points from Class Mod\n(Untrained)"));
        assert!(locked_html.contains(SKILL_COLOR_CLASS_MOD));

        // Unlocked, rank 1 (< max 2), bonus 2 -> current uses grade 1+2=3 (+15%, orange), next uses 1+1+2=4 (+20%).
        node.rank = 1;
        let partial_html = skill_info_html(&node, false, 2, &strings);
        assert!(partial_html.contains(&format!("<font color='{SKILL_COLOR_CURRENT}'>+15%</font>")));
        assert!(partial_html.contains("<i>Next Level\nCapacity: +20%</i>"));
        assert!(!partial_html.contains("(Untrained)"));

        // Maxed, rank 2 == max 2, bonus 1 -> current uses grade 2+1=3 (+15%, green), no Next Level block.
        node.rank = 2;
        let maxed_html = skill_info_html(&node, false, 1, &strings);
        assert!(maxed_html.contains(&format!("<font color='{SKILL_COLOR_MAXED}'>+15%</font>")));
        assert!(!maxed_html.contains("Next Level"));
        assert!(maxed_html.contains("+1 point from Class Mod"));

        // Action Skill (`Phaselock`, 1/1): green cooldown numeric highlight + no redundant Next Level line.
        let phaselock = SkillNodeDesc {
            id: "Synth_ActionSkill".to_string(),
            name: "Synth Action".to_string(),
            summary: "Action skill.".to_string(),
            description_html: "Action skill.".to_string(),
            icon_url: String::new(),
            stats_by_grade: vec![
                vec![SkillStatLine {
                    before: "Cooldown: ".to_string(),
                    number: "13".to_string(),
                    after: " seconds".to_string(),
                }],
                vec![SkillStatLine {
                    before: "Cooldown: ".to_string(),
                    number: "13".to_string(),
                    after: " seconds".to_string(),
                }],
            ],
            tier: 0,
            column: 1,
            max_rank: 1,
            rank: 1,
            is_kill_skill: false,
            is_action_skill: true,
        };
        let pl_unlocked = skill_info_html(&phaselock, false, 0, &strings);
        assert!(
            pl_unlocked.contains(&format!(
                "Cooldown: <font color='{SKILL_COLOR_MAXED}'>13</font> seconds"
            )),
            "expected green cooldown number: {pl_unlocked}"
        );
        assert!(
            !pl_unlocked.contains("Next Level"),
            "unlocked 1/1 Phaselock must omit Next Level: {pl_unlocked}"
        );

        // Action Skill (`rank: 0, max_rank: 1`): green cooldown when unlocked vs locked.
        let mut pl_zero = phaselock;
        pl_zero.rank = 0;
        let pl_zero_unlocked = skill_info_html(&pl_zero, false, 0, &strings);
        assert!(
            pl_zero_unlocked.contains(&format!(
                "Cooldown: <font color='{SKILL_COLOR_MAXED}'>13</font> seconds"
            )),
            "expected green cooldown for rank 0 unlocked action skill: {pl_zero_unlocked}"
        );
        let pl_zero_locked = skill_info_html(&pl_zero, true, 0, &strings);
        assert!(
            !pl_zero_locked.contains(SKILL_COLOR_MAXED),
            "locked rank 0 action skill must not highlight cooldown green: {pl_zero_locked}"
        );
    }

    #[test]
    fn synthetic_skills_driver_boots_populates_syncs_overview_class_mod_and_diff_skips() {
        let swf = build_synthetic_skills_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic skills SWF");

        let mut strings = SkillTreeStrings::default();
        strings.next_level = "Next Level".to_string();
        strings.spend_point = "[Enter] Spend Point".to_string();
        strings.overview = "[Q] Toggle Overview".to_string();
        strings.close = "[Esc] Close".to_string();
        strings.class_mod_bonus = "+%n %s from Class Mod".to_string();
        strings.class_mod_untrained = "(Requires 1 point)".to_string();
        strings.point_singular = "point".to_string();
        strings.point_plural = "points".to_string();
        let meta = SkillsMovieMetadata {
            class_name: "SIREN".to_string(),
            points_title: "SKILL POINTS".to_string(),
            portrait_url: "/ package/UI_CharacterPortraits/Siren".to_string(),
            strings,
        };
        let mut driver = Bl2SkillsDriver::from_metadata(handle, meta);
        let mut skills = MayaSkillTreeState::with_points(6);

        // Boot & initial sync.
        let mut booted = false;
        for _ in 0..8 {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() {
                booted = true;
                break;
            }
        }
        assert!(booted && driver.is_booted(), "driver must boot on synthetic skills SWF");
        assert!(
            (driver.menu_tilt().y_rotation_deg - DEFAULT_SKILLS_Y_ROTATION_DEG as f32).abs() < 0.01,
            "synthetic mock without _yrotation must fall back to 7.24 deg tilt"
        );
        assert_eq!(
            player.get_variable(handle, "rec_cls").unwrap(),
            AsValue::String("SIREN".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pts").unwrap(),
            AsValue::Number(6.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_pts_title").unwrap(),
            AsValue::String("SKILL POINTS".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "ring._visible").unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player.get_variable(handle, "rec_info_name").unwrap(),
            AsValue::String("Phaselock".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "skills._xscale").unwrap(),
            AsValue::Number(SKILLS_STAGE_SCALE_PCT)
        );
        assert_eq!(
            player.get_variable(handle, "skills._yscale").unwrap(),
            AsValue::Number(SKILLS_STAGE_SCALE_PCT)
        );
        match player
            .get_variable(handle, "tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(
                    s.contains("[Enter] Spend Point    [Q] Toggle Overview    [Escape] Close"),
                    "expected live skills footer tooltip, got {s}"
                );
                assert!(s.contains(SKILL_TOOLTIP_HEX));
                assert!(s.contains("size=\"15\""));
                assert!(s.contains("leading=\"-2\""));
            }
            other => panic!("expected skills tooltip htmlText string, got {other:?}"),
        }

        // Step settle frames to completion, then verify 0-AVM-call diff-skipping on idle frames!
        for _ in 0..usize::from(SKILLS_TRANSITION_SETTLE_FRAMES) + 2 {
            let _ = driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(driver.sync_after_advance(&mut player, &skills).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "identical settled skills state must issue 0 AVM1 calls"
        );

        // Unlock Phaselock, invest 1 point in Motion Tier 0 node 0, and attach a Class Mod +2 bonus.
        assert_eq!(skills.allocate_action_skill(), Ok(1));
        assert!(skills.select_node(0, 0));
        assert_eq!(skills.allocate_selected(), Ok(1));
        let skill0_id = skills.branches()[0].nodes[0].id.clone();
        let mut bonuses = BTreeMap::new();
        bonuses.insert(skill0_id, 2u8);
        assert!(skills.set_class_mod_context("Chrono Binder", bonuses));

        assert!(driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_cm").unwrap(),
            AsValue::String("Chrono Binder".to_string())
        );
        assert_eq!(
            player.get_variable(handle, "rec_pts").unwrap(),
            AsValue::Number(4.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.Tree1.SkillRow1.Cell1.overclocked._visible")
                .unwrap(),
            AsValue::Bool(true),
            "Class Mod bonus on trained skill must enable cyan overclocked outline"
        );
        match player
            .get_variable(handle, "skills.Tree1.SkillRow1.Cell1.points.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("3/5"), "expected boosted 3/5 grade text, got {s}");
                assert!(
                    s.to_ascii_lowercase().contains("#33ffff"),
                    "expected cyan #33ffff grade text, got {s}"
                );
            }
            other => panic!("expected htmlText string, got {other:?}"),
        }

        // Toggle Overview mode (`[Q]`): hides InformationBox & arrows, dims locked cells to alpha 55.
        assert!(skills.toggle_overview());
        assert!(driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap());
        assert_eq!(
            player
                .get_variable(handle, "skills.InformationBox._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.arrowLeft._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.Tree1.SkillRow2.Cell1._alpha")
                .unwrap(),
            AsValue::Number(OVERVIEW_LOCKED_ALPHA)
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.Tree1.TreeName._visible")
                .unwrap(),
            AsValue::Bool(true)
        );
    }

    #[test]
    fn skills_r1_regressions_html_escaping_and_unloaded_boot_budget() {
        // 1. Low #4: `skill_info_html` escapes `<`, `>`, and `&` in stat lines, next_label,
        //    fallback summary, and Class Mod notes.
        let node = SkillNodeDesc {
            id: "Synth.Escape".to_string(),
            name: "Escape".to_string(),
            summary: "Shields < 50% & rising > 0".to_string(),
            description_html: String::new(),
            icon_url: String::new(),
            stats_by_grade: vec![
                Vec::new(),
                vec![SkillStatLine {
                    before: "Grade1 ".to_string(),
                    number: "+5%".to_string(),
                    after: "".to_string(),
                }],
                vec![SkillStatLine {
                    before: "A < B & ".to_string(),
                    number: "+10%".to_string(),
                    after: " > C".to_string(),
                }],
                vec![SkillStatLine {
                    before: "Next < ".to_string(),
                    number: "+20%".to_string(),
                    after: " & >".to_string(),
                }],
            ],
            tier: 0,
            column: 0,
            max_rank: 5,
            rank: 1,
            is_kill_skill: false,
            is_action_skill: false,
        };
        let mut strings = SkillTreeStrings::default();
        strings.next_level = "Next <Level> & Up".to_string();
        strings.class_mod_bonus = "+%n %s <CM & Co>".to_string();
        strings.point_singular = "pt".to_string();
        strings.point_plural = "pts".to_string();
        // rank 1 + bonus 1 -> current uses grade 2 ("A < B & "), next uses grade 3 ("Next < ").
        let html = skill_info_html(&node, false, 1, &strings);
        assert!(html.contains("Shields &lt; 50% &amp; rising &gt; 0"));
        assert!(html.contains("A &lt; B &amp; "));
        assert!(html.contains(" &gt; C"));
        assert!(html.contains("Next &lt;Level&gt; &amp; Up"));
        assert!(html.contains("Next &lt; +20% &amp; &gt;"));
        assert!(html.contains("+1 pt &lt;CM &amp; Co&gt;"));

        // 2. Medium #2: `try_boot` enforces `SKILLS_PREWARM_FRAMES` when a broken movie never
        //    finishes loading frames (`frame_count == 0` -> `_totalframes <= 0`) or lacks `skills.Tree1`.
        let swf_zero_frames = build_minimal_empty_swf_for_boot_budget_test(0);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_StatusMenu/ZeroFrames.swf",
                swf_zero_frames,
            ))
            .expect("load 0-frame minimal SWF");
        let mut driver = Bl2SkillsDriver::from_metadata(handle, SkillsMovieMetadata::default());
        let skills = MayaSkillTreeState::with_points(5);
        let mut saw_err = false;
        for _ in 0..=SKILLS_PREWARM_FRAMES + 2 {
            match driver.tick(&mut player, &skills, 1.0 / 30.0) {
                Ok(false) => {}
                Ok(true) => panic!("0-frame SWF must not boot"),
                Err(_) => {
                    saw_err = true;
                    break;
                }
            }
        }
        assert!(
            saw_err,
            "driver must fail cleanly after SKILLS_PREWARM_FRAMES when _totalframes == 0"
        );
        assert!(!driver.is_booted());
    }

    #[test]
    fn skills_navigation_matches_d6b_vertical_tier_rules_horizontal_branches_and_overview_gate() {
        // Synthetic 3-branch Maya runtime centered on Harmony (branch 1) with Phaselock selected.
        let mut runtime = LoadedSkillsRuntime::synthetic_fallback(35);
        assert!(!runtime.is_from_installed_packages);
        assert_eq!(runtime.metadata.class_name, "SIREN");
        assert_eq!(runtime.tree.selected_tree(), 1);
        assert!(runtime.tree.is_action_skill_selected());

        // Replace Harmony's tiers with Maya's exact column occupancy shape (synthetic IDs only):
        // T0: {0, 2}, T1: {0, 2}, T2: {0, 1, 2}, T3: {1}, T4: {1}, T5: {1}.
        // Observed D6b check (SKILL_TREE_NAVIGATION.md): four Down presses from Action Skill on
        // middle branch land on tier 3, column 1!
        let skills = &mut runtime.tree;
        assert_eq!(skills.branches()[0].name, "Motion");
        assert_eq!(skills.branches()[1].name, "Harmony");
        assert_eq!(skills.branches()[2].name, "Cataclysm");

        // Configure Harmony Tier 3 to single center node at column 1 to verify D6b 4-Down destination.
        skills.branches_mut()[1].nodes = vec![
            SkillNodeDesc {
                id: "h_t0_c0".into(), name: "H0A".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 0, column: 0, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t0_c2".into(), name: "H0B".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 0, column: 2, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t1_c0".into(), name: "H1A".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 1, column: 0, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t1_c2".into(), name: "H1B".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 1, column: 2, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t2_c0".into(), name: "H2A".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 2, column: 0, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t2_c1".into(), name: "H2B".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 2, column: 1, max_rank: 1, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t2_c2".into(), name: "H2C".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 2, column: 2, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t3_c1".into(), name: "H3Center".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 3, column: 1, max_rank: 5, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t4_c1".into(), name: "H4Kill".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 4, column: 1, max_rank: 5, rank: 0, is_kill_skill: true, is_action_skill: false,
            },
            SkillNodeDesc {
                id: "h_t5_c1".into(), name: "H5Cap".into(), summary: String::new(),
                description_html: String::new(), icon_url: String::new(), stats_by_grade: vec![],
                tier: 5, column: 1, max_rank: 1, rank: 0, is_kill_skill: false, is_action_skill: false,
            },
        ];

        // Up from Action Skill stops at top edge.
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavUp), SkillsNavOutcome::Ignored);

        // Four Down presses from Action Skill (virtual col 1):
        // Down 1 -> Tier 0 tie {0, 2} breaks to col 0; Down 2 -> T1 col 0; Down 3 -> T2 col 0; Down 4 -> T3 col 1!
        for _ in 0..4 {
            assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Moved);
        }
        let landed = skills.selected_skill_desc().expect("selected node");
        assert_eq!((landed.tier, landed.column, landed.id.as_str()), (3, 1, "h_t3_c1"));

        // Two more Downs reach Capstone (tier 5, col 1); another Down stops at bottom edge.
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Moved);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Moved);
        assert_eq!(skills.selected_skill_desc().unwrap().tier, 5);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Ignored);

        // Navigate back up to Tier 0, then one more Up returns to Action Skill.
        for _ in 0..5 {
            assert_eq!(handle_skills_input(skills, SkillsInputAction::NavUp), SkillsNavOutcome::Moved);
        }
        assert_eq!(skills.selected_skill_desc().unwrap().tier, 0);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavUp), SkillsNavOutcome::Moved);
        assert!(skills.is_action_skill_selected());

        // Horizontal intra-tier & cross-branch navigation: Down into Harmony T0 col 0, Right -> T0 col 2,
        // Right again -> switches into Cataclysm (branch 2) T0 leftmost col 0; Left -> back to Harmony T0 col 2!
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Moved);
        assert_eq!(skills.selected_skill_desc().unwrap().column, 0);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavRight), SkillsNavOutcome::Moved);
        assert_eq!(skills.selected_skill_desc().unwrap().column, 2);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavRight), SkillsNavOutcome::Moved);
        assert_eq!(skills.selected_tree(), 2);
        assert_eq!(skills.selected_skill_desc().unwrap().column, 0);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavLeft), SkillsNavOutcome::Moved);
        assert_eq!(skills.selected_tree(), 1);
        assert_eq!(skills.selected_skill_desc().unwrap().column, 2);

        // Overview mode ignores arrows & SpendPoint, and exiting Overview returns focus to Action Skill (D20).
        assert_eq!(
            handle_skills_input(skills, SkillsInputAction::ToggleOverview),
            SkillsNavOutcome::OverviewToggled(true)
        );
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavDown), SkillsNavOutcome::Ignored);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::NavLeft), SkillsNavOutcome::Ignored);
        assert_eq!(handle_skills_input(skills, SkillsInputAction::SpendPoint), SkillsNavOutcome::Ignored);
        assert_eq!(
            handle_skills_input(skills, SkillsInputAction::ToggleOverview),
            SkillsNavOutcome::OverviewToggled(false)
        );
        assert!(skills.is_action_skill_selected());
    }

    #[test]
    fn skills_movie_tier_lock_visuals_rank_badges_and_respec_state_sync() {
        let swf = build_synthetic_skills_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .expect("load synthetic skills SWF");

        let mut driver = Bl2SkillsDriver::from_metadata(handle, SkillsMovieMetadata::synthetic_default());
        let mut skills = MayaSkillTreeState::with_points(30);

        for _ in 0..8 {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());

        // Before Phaselock unlock: all 6 Motion tiers are locked and progress frame == 1.
        let pre_tiers = branch_tier_lock_visuals(&skills, 0);
        assert_eq!(pre_tiers.len(), 6);
        assert!(pre_tiers.iter().all(|t| !t.unlocked && t.progress_frame == 1));
        assert_eq!(
            pre_tiers.iter().map(|t| t.required_points).collect::<Vec<_>>(),
            vec![0, 5, 10, 15, 20, 25]
        );

        // Unlock Phaselock via SpendPoint input action -> ActionSkill 1/1, Motion Tier 0 unlocked.
        assert_eq!(
            driver
                .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                .unwrap(),
            SkillsNavOutcome::Spent { new_rank: 1 }
        );
        assert!(skills.action_skill_unlocked());
        assert_eq!(branch_progress_frame(&skills, 0), PROGRESS_FRAMES[0]);

        // Invest 4 points in Motion Tier 0 -> Tier 1 MUST remain locked (boundary 4 -> locked).
        assert!(skills.select_node(0, 0));
        for expected_rank in 1u8..=4 {
            assert_eq!(
                driver
                    .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                    .unwrap(),
                SkillsNavOutcome::Spent { new_rank: expected_rank }
            );
        }
        let at_4 = branch_tier_lock_visuals(&skills, 0);
        assert!(at_4[0].unlocked);
        assert!(!at_4[1].unlocked, "tier 1 must remain locked at 4 branch points");
        assert!(at_4[1].progress_frame > PROGRESS_FRAMES[0] && at_4[1].progress_frame < PROGRESS_FRAMES[1]);
        assert!(skills.select_node(0, 2)); // Tier 1 node
        assert_eq!(
            driver
                .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                .unwrap(),
            SkillsNavOutcome::SpendRefused(SkillSpendError::TierLocked {
                required_points: 5,
                current_points: 4,
            })
        );

        // 5th point in Tier 0 unlocks Tier 1 cleanly (boundary 5 -> unlocked)!
        assert!(skills.select_node(0, 0));
        assert_eq!(
            driver
                .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                .unwrap(),
            SkillsNavOutcome::Spent { new_rank: 5 }
        );
        let at_5 = branch_tier_lock_visuals(&skills, 0);
        assert!(at_5[1].unlocked, "tier 1 must unlock at exactly 5 branch points");
        assert_eq!(at_5[1].progress_frame, PROGRESS_FRAMES[1]);

        // Spend 1 point in Tier 1 node 2 -> live rank badge renders "1/5".
        assert!(skills.select_node(0, 2));
        assert_eq!(
            driver
                .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                .unwrap(),
            SkillsNavOutcome::Spent { new_rank: 1 }
        );
        match player
            .get_variable(handle, "skills.Tree1.SkillRow2.Cell1.points.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("1/5"), "expected 1/5 badge, got {s}"),
            other => panic!("expected String htmlText, got {other:?}"),
        }

        // Format badge helper checks N/5, N/1, and Class Mod boost gating.
        assert_eq!(format_rank_badge(0, 3, 5), ("0/5".to_string(), false));
        assert_eq!(format_rank_badge(2, 3, 5), ("5/5".to_string(), true));
        assert_eq!(format_rank_badge(1, 0, 1), ("1/1".to_string(), false));

        // Respec refunds all 7 spent points (1 Phaselock + 5 T0 + 1 T1), re-locks Tier 1,
        // resets progress bar to frame 1, returns focus to Phaselock, and clears stale Tier 1 badge!
        let refunded = driver.sync_respec_state(&mut player, &mut skills).unwrap();
        assert_eq!(refunded, 7);
        assert_eq!(skills.available_points(), 30);
        assert!(!skills.action_skill_unlocked());
        assert!(skills.is_action_skill_selected());
        assert_eq!(branch_progress_frame(&skills, 0), 1);
        assert_eq!(
            player.get_variable(handle, "rec_pts").unwrap(),
            AsValue::Number(30.0)
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.Tree1.SkillRow2.Cell1.points.htmlText")
                .unwrap(),
            AsValue::String(String::new()),
            "respec must clear stale rank badge on re-locked tier cell"
        );
    }

    #[test]
    fn tier_lock_progress_preview_explains_level_action_skill_and_branch_point_requirements() {
        // Pure point-progress formatter handles singular, plural, empty tree name, and unlocked tiers.
        assert_eq!(
            format_tier_lock_progress("Motion", 4, 5),
            Some("Need 1 more point in Motion to unlock".to_string())
        );
        assert_eq!(
            format_tier_lock_progress("Harmony", 2, 5),
            Some("Need 3 more points in Harmony to unlock".to_string())
        );
        assert_eq!(
            format_tier_lock_progress("", 0, 5),
            Some("Need 5 more points in this tree to unlock".to_string())
        );
        assert_eq!(format_tier_lock_progress("Cataclysm", 5, 5), None);
        assert_eq!(format_tier_lock_progress("Cataclysm", 12, 10), None);

        // Level < 5 with 0 points -> LevelTooLow preview on both Action Skill and branch cells.
        let mut lv3 = MayaSkillTreeState::new_maya_fallback(3);
        let lv3_action = selected_tier_lock_preview(&lv3).expect("lv3 action skill must show lock preview");
        assert_eq!(
            lv3_action.reason,
            TierLockReason::LevelTooLow {
                current_level: 3,
                required_level: SKILL_TRAINING_LEVEL,
            }
        );
        assert!(lv3_action.message.contains("Level 5"));
        assert!(lv3.select_node(0, 0));
        let lv3_node = selected_tier_lock_preview(&lv3).expect("lv3 branch node must show lock preview");
        assert!(matches!(lv3_node.reason, TierLockReason::LevelTooLow { .. }));

        // Level 15 (11 points) before unlocking Action Skill -> ActionSkillRequired on branch node.
        let mut skills = MayaSkillTreeState::new_maya_fallback(15);
        assert!(selected_tier_lock_preview(&skills).is_none()); // Action skill itself is unlockable!
        assert!(skills.select_node(0, 0));
        let pre_action = selected_tier_lock_preview(&skills).expect("pre-action branch node must preview requirement");
        assert_eq!(
            pre_action.reason,
            TierLockReason::ActionSkillRequired {
                action_skill_name: "Phaselock".to_string(),
            }
        );
        assert!(pre_action.message.contains("Phaselock"));
        assert!(pre_action.message.contains("Motion"));

        // Unlock Phaselock -> Tier 0 unlocked (`None`), Tier 1 needs 5 more points in Motion.
        assert_eq!(skills.allocate_action_skill(), Ok(1));
        assert!(selected_tier_lock_preview(&skills).is_none());
        assert!(skills.select_node(0, 2)); // Tier 1 node
        let t1_need5 = selected_tier_lock_preview(&skills).expect("tier 1 locked at 0 pts");
        assert_eq!(
            t1_need5.reason,
            TierLockReason::NeedBranchPoints {
                tree_name: "Motion".to_string(),
                tier: 1,
                current_points: 0,
                required_points: 5,
                points_needed: 5,
            }
        );
        assert_eq!(t1_need5.message, "Need 5 more points in Motion to unlock");

        // Invest 4 points in Motion Tier 0 -> Tier 1 preview updates to singular "1 more point".
        assert!(skills.select_node(0, 0));
        for _ in 0..4 {
            assert!(skills.allocate_selected().is_ok());
        }
        assert!(skills.select_node(0, 2));
        let t1_need1 = selected_tier_lock_preview(&skills).expect("tier 1 locked at 4 pts");
        assert_eq!(t1_need1.message, "Need 1 more point in Motion to unlock");

        // Info box HTML helper appends highlighted lock hint without breaking locked wrapper.
        let node = skills.selected_skill_desc().unwrap();
        let strings = SkillsMovieMetadata::synthetic_default().strings;
        let html = skill_info_html_with_lock_preview(node, true, 0, &strings, Some(&t1_need1));
        assert!(html.starts_with(&format!("<font color=\"{SKILL_COLOR_LOCKED}\">")));
        assert!(html.contains("Need 1 more point in Motion to unlock"));
        assert!(html.contains(SKILL_COLOR_TIER_LOCK_HINT));

        // 5th point unlocks Tier 1 -> preview clears to None!
        assert!(skills.select_node(0, 0));
        assert_eq!(skills.allocate_selected(), Ok(5));
        assert!(skills.select_node(0, 2));
        assert!(selected_tier_lock_preview(&skills).is_none());
    }

    #[test]
    fn respec_refund_cost_and_two_step_confirm_flow_with_driver_sync() {
        // 0 invested points -> (0, 0) at every level.
        assert_eq!(compute_respec_refund(0, 1), (0, 0));
        assert_eq!(compute_respec_refund(0, 50), (0, 0));
        assert_eq!(compute_respec_refund(0, 80), (0, 0));

        // Modest level-scaled Quick-Change respec cost scales monotonically and clamps safely.
        let (r1, c1) = compute_respec_refund(3, 1);
        let (r5, c5) = compute_respec_refund(3, 5);
        let (r20, c20) = compute_respec_refund(10, 20);
        let (r80, c80) = compute_respec_refund(40, 80);
        let (r_max, c_max) = compute_respec_refund(40, u32::MAX);
        assert_eq!((r1, r5, r20, r80, r_max), (3, 3, 10, 40, 40));
        assert!(c1 >= RESPEC_MIN_CASH_COST);
        assert!(c1 < c5 && c5 < c20 && c20 < c80);
        assert_eq!(c80, c_max, "levels above 80 must clamp cleanly without overflow");
        assert!(c80 <= RESPEC_MAX_CASH_COST);

        // Drive two-step confirmation through Bl2SkillsDriver on synthetic SWF.
        let swf = build_synthetic_skills_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/RespecConfirm.swf", swf))
            .expect("load synthetic skills SWF");
        let mut driver = Bl2SkillsDriver::from_metadata(handle, SkillsMovieMetadata::synthetic_default());
        let mut skills = MayaSkillTreeState::new_maya_fallback(12); // Lv 12 -> 8 points, cost 720
        for _ in 0..8 {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());

        // Nothing invested yet -> request stays Idle.
        let empty_req = driver.request_respec_confirm(&skills, 5_000);
        assert!(!empty_req.can_respec());
        assert!(!driver.respec_confirm().is_awaiting_confirm());

        // Invest 3 points (Action Skill + 2 in Motion T0).
        assert_eq!(skills.allocate_action_skill(), Ok(1));
        assert_eq!(skills.allocate_node(0, 0), Ok(1));
        assert_eq!(skills.allocate_node(0, 0), Ok(2));

        // Insufficient cash refuses confirmation cleanly.
        let poor_req = driver.request_respec_confirm(&skills, 10);
        assert!(!poor_req.can_afford);
        assert!(!poor_req.can_respec());
        assert!(!driver.respec_confirm().is_awaiting_confirm());
        assert!(poor_req.prompt_text().contains("requires $"));

        // Sufficient cash enters AwaitingConfirm and surfaces confirmation prompt in movie tooltips.
        let mut cash = 2_000u32;
        let ok_req = driver.request_respec_confirm(&skills, cash);
        assert!(ok_req.can_respec());
        assert_eq!(ok_req.refunded_points, 3);
        assert!(driver.respec_confirm().is_awaiting_confirm());
        assert!(driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap());
        match player
            .get_variable(handle, "tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("Respec 3 points"), "expected respec confirm prompt, got {s}");
                assert!(s.contains("[Enter] Confirm"), "got {s}");
            }
            other => panic!("expected tooltip htmlText string, got {other:?}"),
        }

        // Cancel returns cleanly to Idle without spending cash or refunding points.
        assert!(driver.cancel_respec_confirm());
        assert!(!driver.respec_confirm().is_awaiting_confirm());
        assert_eq!(skills.total_points_spent(), 3);
        assert_eq!(cash, 2_000);

        // Request again and confirm -> deducts cash_cost, refunds all 3 points, syncs movie to 8 pts.
        let req2 = driver.request_respec_confirm(&skills, cash);
        assert!(req2.can_respec());
        let executed = driver
            .confirm_respec_and_sync(&mut player, &mut skills, &mut cash)
            .unwrap()
            .expect("confirmed respec must execute");
        assert_eq!(executed.refunded_points, 3);
        assert_eq!(cash, 2_000 - executed.cash_cost);
        assert_eq!(skills.available_points(), 8);
        assert_eq!(skills.total_points_spent(), 0);
        assert!(!driver.respec_confirm().is_awaiting_confirm());
        assert_eq!(
            player.get_variable(handle, "rec_pts").unwrap(),
            AsValue::Number(8.0)
        );
    }

    #[test]
    fn all_six_vault_hunter_class_trees_switch_cleanly_with_zero_idle_churn() {
        let swf = build_synthetic_skills_status_menu_swf();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/AllSixClasses.swf", swf))
            .expect("load synthetic skills SWF");

        let mut runtime = LoadedSkillsRuntime::synthetic_fallback_for_class(VaultHunterClass::Siren, 20);
        let mut driver = Bl2SkillsDriver::from_metadata(handle, runtime.metadata.clone());
        for _ in 0..8 {
            if driver.tick(&mut player, &runtime.tree, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());

        for class in VaultHunterClass::ALL {
            let preview = class.podium_preview();
            runtime = LoadedSkillsRuntime::synthetic_fallback_for_class(class, 20);
            assert_eq!(runtime.metadata.class_name, class.class_title().to_ascii_uppercase());
            assert_eq!(runtime.tree.action_skill().name, class.action_skill_name());
            assert_eq!(runtime.tree.branches()[0].name, preview.skill_trees[0]);
            assert_eq!(runtime.tree.branches()[1].name, preview.skill_trees[1]);
            assert_eq!(runtime.tree.branches()[2].name, preview.skill_trees[2]);
            assert_eq!(runtime.tree.available_points(), 16);

            // Also verify package-absent loader falls back cleanly for every class.
            let loaded_fallback = LoadedSkillsRuntime::load_for_class_or_fallback(class, None, None, 20);
            assert!(!loaded_fallback.is_from_installed_packages);
            assert_eq!(loaded_fallback.metadata.class_name, runtime.metadata.class_name);

            driver.reset_for_class_switch(runtime.metadata.clone());
            assert!(driver.tick(&mut player, &runtime.tree, 1.0 / 30.0).unwrap());
            assert_eq!(
                player.get_variable(handle, "rec_cls").unwrap(),
                AsValue::String(class.class_title().to_ascii_uppercase())
            );
            assert_eq!(
                player.get_variable(handle, "rec_last_tree_name").unwrap(),
                AsValue::String(preview.skill_trees[2].to_string())
            );
            assert_eq!(
                player.get_variable(handle, "rec_info_name").unwrap(),
                AsValue::String(class.action_skill_name().to_string())
            );
        }

        // Step through settle frames, then verify strictly 0 AVM1 calls on idle ticks.
        for _ in 0..usize::from(SKILLS_TRANSITION_SETTLE_FRAMES) + 3 {
            let _ = driver.tick(&mut player, &runtime.tree, 1.0 / 30.0).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..8 {
            assert!(driver.tick(&mut player, &runtime.tree, 1.0 / 30.0).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "settled Skills driver must issue 0 AVM1 calls across unchanged idle ticks"
        );
    }

    fn build_minimal_empty_swf_for_boot_budget_test(frame_count: u16) -> Vec<u8> {
        let mut body = Vec::new();
        // RECT: 1-bit signed coords (0,0,0,0) => 1 byte.
        body.push(0x00);
        // Frame rate 30.0 fps (8.8 fixed point), frame count.
        body.extend_from_slice(&[0x00, 30]);
        body.extend_from_slice(&frame_count.to_le_bytes());
        // ShowFrame (tag 1, len 0) + End (tag 0, len 0).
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

    /// Real-install GPU visual proof: boots Borderlands 2's real `UI_StatusMenu.StatusMenu`
    /// `"skills"` frame + real `extract_siren_skill_tree_bundle(&cooked, None)` on `wgpu`, unlocks
    /// Phaselock, invests 2 points in Motion, renders BOTH normal view and `[Q]` overview mode to
    /// `local/p1/skills_proof/01_skills_normal.png` and `02_skills_overview.png`, and asserts 0
    /// `wgpu` validation errors, non-empty rendered pixels, and > 10 live `getBounds` hit targets.
    #[test]
    #[ignore = "reads installed Borderlands 2 packages and renders offscreen on GPU"]
    fn real_install_bl2_skills_movie_visual_proof() {
        use std::path::PathBuf;
        use std::sync::{Arc, Mutex};

        let cooked = std::env::var_os("BL2_COOKED")
            .map(PathBuf::from)
            .filter(|p| p.is_dir())
            .or_else(|| {
                let candidates = [
                    PathBuf::from(
                        r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                    PathBuf::from(
                        r"D:\SteamLibrary\steamapps\common\Borderlands 2\WillowGame\CookedPCConsole",
                    ),
                ];
                candidates.into_iter().find(|p| p.is_dir())
            });
        let Some(cooked) = cooked else {
            panic!("BL2 CookedPCConsole directory not found (set BL2_COOKED)");
        };
        let loc_dir = cooked
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());

        let status_bundle =
            ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc_dir.as_deref())
                .expect("convert_status_menu_bundle_with_loc must succeed");
        let skill_bundle =
            ow_assets::skill_tree::extract_siren_skill_tree_bundle(&cooked, loc_dir.as_deref())
                .expect("extract_siren_skill_tree_bundle must succeed");

        let mut merged_assets = status_bundle.virtual_assets;
        merged_assets.extend(skill_bundle.virtual_assets.clone());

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
            label: Some("ow-host real skills visual proof"),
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
                merged_assets,
            )
            .expect("load StatusMenu.swf with merged skill virtual assets");
        let _ = player.set_scale_mode(handle, crate::ui::UiScaleMode::ExactFit);

        let mut driver = Bl2SkillsDriver::new(handle, &skill_bundle);
        let mut skills = MayaSkillTreeState::from_skill_tree_bundle(&skill_bundle, 10);
        assert!(skills.available_points() >= 3);
        assert_eq!(skills.allocate_action_skill(), Ok(1));
        assert!(skills.select_node(0, 0));
        assert_eq!(skills.allocate_selected(), Ok(1));
        assert_eq!(skills.allocate_selected(), Ok(2));

        // Boot & settle normal view (Motion focused with 2 points spent + Phaselock unlocked).
        for _ in 0..SKILLS_PREWARM_FRAMES {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames()
            {
                break;
            }
        }
        assert!(driver.is_booted(), "real StatusMenu skills frame must boot");
        let normal_hits = driver.hit_rects().len();
        eprintln!(
            "SKILLS_PROOF normal: tilt={:?}, hit_targets={}, avm_calls={}",
            driver.menu_tilt(),
            normal_hits,
            driver.avm_calls_total(),
        );
        assert!(
            normal_hits > 10,
            "expected > 10 real getBounds hit targets, got {normal_hits}"
        );

        let render_png = |device: &wgpu::Device,
                          queue: &wgpu::Queue,
                          compositor: &mut crate::ui::UiCompositor,
                          player: &mut RuffleMoviePlayer,
                          tilt: Menu3dTilt,
                          out_path: &PathBuf| {
            let tex = player
                .render_to_texture(handle)
                .expect("render_to_texture must succeed");
            let tex_view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            let rgba = crate::anim::arms::capture_with(device, queue, format, (w, h), &mut |encoder, target| {
                // Dark Sanctuary-like backdrop clear so transparent ECHO frame reads crisply.
                {
                    let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("skills-proof-clear"),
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
                    device,
                    queue,
                    encoder,
                    target,
                    &tex_view,
                    tilt,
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
                "expected rich rendered Skills pixels (>20000), got {non_bg_pixels}"
            );
            if let Some(parent) = out_path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let encoded = ow_assets::png::encode(w, h, &rgba).expect("png::encode must succeed");
            std::fs::write(out_path, encoded).expect("write PNG must succeed");
            non_bg_pixels
        };

        let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..");
        let proof_dir = repo_root.join("local").join("p1").join("skills_proof");
        let p_normal = proof_dir.join("01_skills_normal.png");
        let px_normal = render_png(
            &device,
            &queue,
            &mut compositor,
            &mut player,
            driver.menu_tilt(),
            &p_normal,
        );
        eprintln!("wrote {} ({px_normal} bright pixels)", p_normal.display());

        // Toggle [Q] Overview mode, settle TweenBranch, and render overview PNG.
        assert!(skills.toggle_overview());
        for _ in 0..24 {
            let _ = driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap();
            if !driver.needs_settle_frames() {
                break;
            }
        }
        let p_overview = proof_dir.join("02_skills_overview.png");
        let px_overview = render_png(
            &device,
            &queue,
            &mut compositor,
            &mut player,
            driver.menu_tilt(),
            &p_overview,
        );
        eprintln!("wrote {} ({px_overview} bright pixels)", p_overview.display());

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

    #[test]
    #[ignore = "verifies initial default Skills open (Phaselock selected) against real StatusMenu.swf"]
    fn real_install_bl2_skills_default_initial_open_layout() {
        use std::path::PathBuf;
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
            .expect("BL2 CookedPCConsole not found");
        let loc_dir = cooked
            .parent()
            .and_then(|parent| ow_core::install::resolve(parent, "Localization/INT").ok().flatten())
            .filter(|dir| dir.is_dir());
        let status_bundle =
            ow_assets::swf_movie::convert_status_menu_bundle_with_loc(&cooked, loc_dir.as_deref())
                .unwrap();
        let skill_bundle =
            ow_assets::skill_tree::extract_siren_skill_tree_bundle(&cooked, loc_dir.as_deref())
                .unwrap();
        let mut merged_assets = status_bundle.virtual_assets;
        merged_assets.extend(skill_bundle.virtual_assets.clone());
        let rewritten = crate::ui::rewrite_swf_stage_rect(
            &status_bundle.status_menu_swf,
            crate::inventory_movie::STATUS_MENU_STAGE_WIDTH as u32,
            crate::inventory_movie::STATUS_MENU_STAGE_HEIGHT as u32,
        )
        .unwrap();
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", rewritten),
                merged_assets,
            )
            .unwrap();
        let mut driver = Bl2SkillsDriver::new(handle, &skill_bundle);
        let mut skills = MayaSkillTreeState::from_skill_tree_bundle(&skill_bundle, 8);
        for _ in 0..SKILLS_PREWARM_FRAMES {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() && !driver.needs_settle_frames()
            {
                break;
            }
        }
        assert!(driver.is_booted());
        assert!(
            !driver.needs_settle_frames(),
            "Skills driver must finish settling within SKILLS_PREWARM_FRAMES"
        );
        // Verify spending 1 point on Phaselock unlocks Tier-1 cells with live "0/5" badges
        // (never shadowed by a dummy Object leaving Flash's "12/12" placeholder visible).
        let spend_out = driver
            .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
            .unwrap();
        assert_eq!(spend_out, SkillsNavOutcome::Spent { new_rank: 1 });
        for _ in 0..4 {
            let _ = driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap();
        }
        assert_eq!(
            player
                .get_variable(handle, "skills.Tree2.SkillRow1.Cell1.points.text")
                .unwrap(),
            AsValue::String("0/5".to_string()),
            "unlocked Tier-1 Cell1.points.text must be live '0/5' (not Flash '12/12')"
        );
        assert_eq!(
            player
                .get_variable(handle, "skills.ActiveAbility.BackgroundState.points.text")
                .unwrap(),
            AsValue::String("1/1".to_string()),
            "ActiveAbility.BackgroundState.points.text must be '1/1'"
        );
        let ab = player
            .get_bounds_in(handle, "skills.ActiveAbility", "_root")
            .unwrap()
            .expect("ActiveAbility bounds must exist");
        let bg = player
            .get_bounds_in(
                handle,
                "skills.InformationBox.infoWrapper.DescriptionBkgd",
                "_root",
            )
            .unwrap()
            .expect("DescriptionBkgd bounds must exist");
        assert!(ab.width() > 200.0 && ab.y_min < 200.0, "ActiveAbility drifted/shrunk: {ab:?}");
        assert!(bg.width() > 200.0 && bg.x_min < 500.0, "DescriptionBkgd drifted/shrunk: {bg:?}");
    }

    #[test]
    fn wave6_set_state_repush_overwrites_flash_placeholder_12_of_12_after_advance() {
        let mut player = RuffleMoviePlayer::new_headless();
        let swf = build_synthetic_skills_status_menu_swf();
        let handle = player
            .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", swf))
            .unwrap();
        let mut driver = Bl2SkillsDriver::from_metadata(handle, SkillsMovieMetadata::synthetic_default());
        let mut skills = MayaSkillTreeState::with_points(8);
        for _ in 0..8 {
            if driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap() {
                break;
            }
        }
        assert!(driver.is_booted());

        // Spend 1 point to unlock Phaselock -> Tier 1 cells transition "disabled" -> "enabled".
        assert_eq!(
            driver
                .apply_input_and_sync(&mut player, &mut skills, SkillsInputAction::SpendPoint)
                .unwrap(),
            SkillsNavOutcome::Spent { new_rank: 1 }
        );
        // Simulate Ruffle AVM1 materializing the new "enabled" frame's `points` TextField with
        // Flash's authoring "12/12" placeholder right after `SetState`.
        player
            .set_variable(
                handle,
                "skills.Tree1.SkillRow1.Cell1.points.htmlText",
                AsValue::String("12/12".to_string()),
            )
            .unwrap();
        // Next settle tick must re-push the live "0/5" badge over the "12/12" placeholder.
        assert!(driver.tick(&mut player, &skills, 1.0 / 30.0).unwrap());
        match player
            .get_variable(handle, "skills.Tree1.SkillRow1.Cell1.points.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(
                    s.contains("0/5") && !s.contains("12/12"),
                    "settle re-push must replace Flash '12/12' placeholder with '0/5', got {s}"
                );
            }
            other => panic!("expected String htmlText, got {other:?}"),
        }
    }
}
