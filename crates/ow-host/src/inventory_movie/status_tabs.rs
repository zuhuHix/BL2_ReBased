//! Owner: lane A5-STATUSMENU-SKILLS-AND-TABS (`lane/a5-statusmenu-skills-and-tabs`).
//! Multi-tab `UI_StatusMenu.StatusMenu` navigation state (`MissionLog`, `Map`, `Inventory`,
//! `Skills`, `BadassRank`), interactive Maya Skills Tree (`Motion`, `Harmony`, `Cataclysm` +
//! `Phaselock` action skill backed by `ow_skills` tier/grade rules), and lightweight read-only
//! snapshot views for the non-Inventory ECHO tabs.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room implementation built from:
//! - `crates/ow-skills/src/tree.rs` (`TRAINING_LEVEL = 5`, cumulative tier unlock rules, `SkillTree`)
//! - `tools/hud_overlay/inventory.js`, `tools/hud_overlay/skills.js`, `tools/hud_overlay/skill_rules.js`,
//!   `tools/hud_overlay/missions.js`, and `tools/hud_overlay/map.js` (header `nav1..nav5` order and
//!   UI spend gating rules)
//!
//! **Verification status (AGENTS.md rule 7):**
//! - All Scaleform projection coordinates, fallback top-bar tab hitboxes, skill-tree node hitboxes,
//!   and synthetic fallback tree descriptors in this module are **UNVERIFIED** in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived descriptions or stat tables are embedded in this file:
//!   fallback nodes carry short own-words labels only, and installed text is read at runtime via
//!   [`MayaSkillTreeState::from_ow_skill_tree`].

use std::collections::BTreeMap;
use std::fmt;

use ow_assets::challenges::ExtractedChallengeDef;
use ow_assets::skill_tree::{SkillStatLine, SkillTreeBundle};
use ow_object::heap::ObjectSpace;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::value::Value;
use ow_skills::skills::SkillType;
use ow_skills::tree::{SkillTree, TRAINING_LEVEL};

use crate::inventory::{GearSlotKind, InventoryOverlayView};
use crate::pause_movie::VaultHunterClass;
use crate::ui::{ClipBounds, Menu3dTilt};

/// Sentinel tree index returned by `hit_test_skill_node` when the player clicks the top
/// Action Skill (`Phaselock`) plate (`0..3` identify `Motion`, `Harmony`, `Cataclysm`).
pub const ACTION_SKILL_TREE_INDEX: usize = 3;

/// Default points required in a skill tree per tier unlock (`points_in_tree >= tier * 5`),
/// matching Borderlands 2's 5-points-per-tier progression rule (`UNVERIFIED` host projection
/// aligned with `ow_skills::tree::TierDef::points_to_unlock_next`).
pub const POINTS_PER_TIER: u32 = 5;

/// Minimum player level at which the first skill point is granted (`ow_skills::tree::TRAINING_LEVEL`).
pub const SKILL_TRAINING_LEVEL: u32 = TRAINING_LEVEL as u32;

/// Number of Maya skill trees (`Motion`, `Harmony`, `Cataclysm`).
pub const MAYA_TREE_COUNT: usize = 3;

/// The five tabs of Borderlands 2's top ECHO bar (`UI_StatusMenu.StatusMenu` `header.nav1..nav5`),
/// in left-to-right order (`tools/hud_overlay/inventory.js:595-603`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StatusMenuTab {
    /// `header.nav1` — Mission Log (`"missionlog"`).
    MissionLog,
    /// `header.nav2` — Tactical Map (`"map"`).
    Map,
    /// `header.nav3` — Backpack & Equipped Inventory (`"inventory"`).
    #[default]
    Inventory,
    /// `header.nav4` — Character Skill Trees (`"skills"`).
    Skills,
    /// `header.nav5` — Badass Rank & Challenges (`"challenges"`).
    BadassRank,
}

impl StatusMenuTab {
    /// All 5 tabs in left-to-right `header.nav1..nav5` order.
    pub const ALL: [StatusMenuTab; 5] = [
        StatusMenuTab::MissionLog,
        StatusMenuTab::Map,
        StatusMenuTab::Inventory,
        StatusMenuTab::Skills,
        StatusMenuTab::BadassRank,
    ];

    /// Zero-based index (`0..5`) matching `header.nav1..nav5`.
    pub const fn index(self) -> usize {
        match self {
            StatusMenuTab::MissionLog => 0,
            StatusMenuTab::Map => 1,
            StatusMenuTab::Inventory => 2,
            StatusMenuTab::Skills => 3,
            StatusMenuTab::BadassRank => 4,
        }
    }

    /// Converts a zero-based `header.nav` index (`0..5`) back into a [`StatusMenuTab`].
    pub const fn from_index(index: usize) -> Option<Self> {
        match index {
            0 => Some(StatusMenuTab::MissionLog),
            1 => Some(StatusMenuTab::Map),
            2 => Some(StatusMenuTab::Inventory),
            3 => Some(StatusMenuTab::Skills),
            4 => Some(StatusMenuTab::BadassRank),
            _ => None,
        }
    }

    /// Header clip instance name inside `UI_StatusMenu.StatusMenu` (`"nav1"`..`"nav5"`).
    pub const fn nav_clip_name(self) -> &'static str {
        match self {
            StatusMenuTab::MissionLog => "nav1",
            StatusMenuTab::Map => "nav2",
            StatusMenuTab::Inventory => "nav3",
            StatusMenuTab::Skills => "nav4",
            StatusMenuTab::BadassRank => "nav5",
        }
    }

    /// Scaleform frame / variable identifier (`"missionlog"`, `"map"`, `"inventory"`, `"skills"`,
    /// `"challenges"` — `challenges` is UNVERIFIED).
    pub const fn frame_label(self) -> &'static str {
        match self {
            StatusMenuTab::MissionLog => "missionlog",
            StatusMenuTab::Map => "map",
            StatusMenuTab::Inventory => "inventory",
            StatusMenuTab::Skills => "skills",
            StatusMenuTab::BadassRank => "challenges",
        }
    }

    /// Short uppercase display label for host ECHO projections (UNVERIFIED).
    pub const fn title(self) -> &'static str {
        match self {
            StatusMenuTab::MissionLog => "MISSION LOG",
            StatusMenuTab::Map => "MAP",
            StatusMenuTab::Inventory => "INVENTORY",
            StatusMenuTab::Skills => "SKILLS",
            StatusMenuTab::BadassRank => "BADASS RANK",
        }
    }

    /// Cycles cleanly across all 5 tabs with wrap-around for any positive or negative `delta`.
    pub const fn cycle(self, delta: isize) -> Self {
        let len = Self::ALL.len() as isize;
        let step = delta.rem_euclid(len);
        let next = (self.index() as isize + step).rem_euclid(len) as usize;
        Self::ALL[next]
    }

    /// Advances to the next top-bar tab with wrap-around (`Tab` / `E` / `.` shortcut; `UNVERIFIED`).
    pub const fn next(self) -> Self {
        self.cycle(1)
    }

    /// Steps to the previous top-bar tab with wrap-around (`Shift+Tab` / `Q` / `,` shortcut; `UNVERIFIED`).
    pub const fn prev(self) -> Self {
        self.cycle(-1)
    }

    /// True when this tab is [`StatusMenuTab::Inventory`].
    pub const fn is_inventory(self) -> bool {
        matches!(self, StatusMenuTab::Inventory)
    }
}

/// High-level top-bar tab switching action for `UI_StatusMenu.StatusMenu` (`Tab`/`Q`/`E`/`1..5`;
/// `UNVERIFIED` host input abstraction).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StatusMenuTabSwitch {
    /// Step backward one tab (`Q` / `Shift+Tab` / `,`).
    PrevTab,
    /// Step forward one tab (`E` / `Tab` / `.`).
    NextTab,
    /// Jump directly to a specific tab (`1..5` or header click).
    Select(StatusMenuTab),
}

// ------------------------------------------------------------------------------------------------ Maya Skills Tree (UNVERIFIED host UI projection)

/// Failure reason returned when a skill point allocation is refused (`UNVERIFIED` host projection
/// aligned with `ow_skills::tree` and `tools/hud_overlay/skill_rules.js`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillSpendError {
    /// Player has zero unspent skill points available.
    NoSkillPoints,
    /// Action Skill (`Phaselock`) must be unlocked with the first point before tree tiers open.
    ActionSkillLocked,
    /// Target tier requires more points invested in this branch (`points_in_tree < required_points`).
    TierLocked {
        required_points: u32,
        current_points: u32,
    },
    /// Selected skill is already at its maximum rank.
    AlreadyMaxRank { max_rank: u8 },
    /// Selected tree or node index does not exist.
    InvalidSelection,
}

impl fmt::Display for SkillSpendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SkillSpendError::NoSkillPoints => write!(f, "no skill points available"),
            SkillSpendError::ActionSkillLocked => {
                write!(f, "unlock Phaselock first to open skill trees")
            }
            SkillSpendError::TierLocked {
                required_points,
                current_points,
            } => write!(
                f,
                "tier locked ({current_points}/{required_points} points in tree)"
            ),
            SkillSpendError::AlreadyMaxRank { max_rank } => {
                write!(f, "skill already at max rank ({max_rank}/{max_rank})")
            }
            SkillSpendError::InvalidSelection => write!(f, "invalid skill selection"),
        }
    }
}

impl std::error::Error for SkillSpendError {}

/// Single skill node in [`MayaSkillTreeState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillNodeDesc {
    /// Stable node identifier (object name when loaded from packages, or synthetic key in fallback).
    pub id: String,
    /// Short display label (installed `SkillName` when loaded from packages, or own-words fallback).
    pub name: String,
    /// Short own-words summary (or installed package summary at runtime).
    pub summary: String,
    /// Scaleform Flash HTML description (from `SkillTreeAssetNode::description_html`, or fallback summary).
    pub description_html: String,
    /// Scaleform runtime icon SWF URL (e.g. `"/ package/SharedSkillIcons_Siren/Icon_Ward"`), empty on synthetic fallback.
    pub icon_url: String,
    /// Per-grade formatted stat lines indexed by `0..=(max_rank + BONUS_GRADES)` (empty on synthetic fallback).
    pub stats_by_grade: Vec<Vec<SkillStatLine>>,
    /// Zero-based tier row (`0..6`) within its branch (`0` for the Action Skill).
    pub tier: usize,
    /// Zero-based column (`0..3`) within its tier row (`1` = center for capstones / Action Skill).
    pub column: usize,
    /// Maximum investable rank (`1` for Action Skill / game-changers, `5` for standard passives).
    pub max_rank: u8,
    /// Currently invested rank (`0..=max_rank`).
    pub rank: u8,
    /// True for kill-skill hexagonal nodes (visual framing hint; UNVERIFIED).
    pub is_kill_skill: bool,
    /// True only for the top Action Skill (`Phaselock`).
    pub is_action_skill: bool,
}

/// One of Maya's three skill trees (`Motion`, `Harmony`, `Cataclysm`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillBranchDesc {
    /// Display name of the branch (`"Motion"`, `"Harmony"`, `"Cataclysm"`).
    pub name: String,
    /// Accent color in `0xRRGGBB` for host ECHO panel projection (`UNVERIFIED` host palette).
    pub accent_rgb: u32,
    /// Per-tier `PointsToUnlockNextTier` values (from `ow_skills::tree::TierDef`, default `5` per tier).
    pub tier_unlock_steps: Vec<u32>,
    /// Ordered skill nodes belonging to this branch.
    pub nodes: Vec<SkillNodeDesc>,
}

impl SkillBranchDesc {
    /// Total skill points currently invested in this branch across all tiers.
    pub fn points_spent(&self) -> u32 {
        self.nodes.iter().map(|n| u32::from(n.rank)).sum()
    }

    /// Maximum total points that could be invested in this branch.
    pub fn max_points(&self) -> u32 {
        self.nodes.iter().map(|n| u32::from(n.max_rank)).sum()
    }

    /// Cumulative points required in this branch to unlock `tier` (`0` for tier 0, `tier * 5` for
    /// standard 5-points-per-tier trees, or the exact sum of `tier_unlock_steps[..tier]` when
    /// populated from `ow_skills::tree::TreeDef`).
    pub fn tier_required_points(&self, tier: usize) -> u32 {
        if tier == 0 {
            return 0;
        }
        if self.tier_unlock_steps.len() >= tier {
            self.tier_unlock_steps[..tier]
                .iter()
                .copied()
                .fold(0u32, u32::saturating_add)
        } else {
            u32::try_from(tier)
                .unwrap_or(u32::MAX)
                .saturating_mul(POINTS_PER_TIER)
        }
    }

    /// Highest tier index present in this branch (returns `0` if empty).
    pub fn tier_count(&self) -> usize {
        self.nodes
            .iter()
            .map(|n| n.tier + 1)
            .max()
            .unwrap_or(0)
    }
}

/// Interactive Maya Skills Tree UI state (`UNVERIFIED` host UI projection backed by `ow_skills`
/// tier/grade rules).
///
/// Supports both:
/// - Runtime construction from installed package definitions via [`Self::from_ow_skill_tree`], and
/// - Synthetic/fallback Maya 3-tree layout (`Motion`, `Harmony`, `Cataclysm` + `Phaselock`) via
///   [`Self::new_maya_fallback`] / [`Self::with_points`] for unit tests and pre-VM play sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MayaSkillTreeState {
    player_level: u32,
    available_points: u32,
    action_skill: SkillNodeDesc,
    branches: [SkillBranchDesc; MAYA_TREE_COUNT],
    selected_tree: usize,
    cursor_index: usize,
    action_skill_selected: bool,
    overview_mode: bool,
    class_mod_title: String,
    class_mod_bonuses: BTreeMap<String, u8>,
    revision: u64,
}

impl Default for MayaSkillTreeState {
    fn default() -> Self {
        Self::new_maya_fallback(1)
    }
}

impl MayaSkillTreeState {
    /// Builds the synthetic/fallback Maya skill tree descriptor (`Motion`, `Harmony`, `Cataclysm` +
    /// `Phaselock`) with available points derived from `player_level` (`level.saturating_sub(4)` so
    /// level 5 unlocks the 1st point for Phaselock, matching `ow_skills::tree::TRAINING_LEVEL`).
    ///
    /// Uses short own-words labels only (`AGENTS.md` rule 1; **UNVERIFIED** fallback).
    pub fn new_maya_fallback(player_level: u32) -> Self {
        Self::new_for_class_fallback(VaultHunterClass::Siren, player_level)
    }

    /// Builds a clean synthetic 3-branch skill tree descriptor for any of the 6 playable
    /// Borderlands 2 Vault Hunter classes (`Siren`, `Commando`, `Gunzerker`, `Assassin`,
    /// `Mechromancer`, `Psycho`) with available points derived from `player_level`
    /// (`level.saturating_sub(4)` so level 5 unlocks the 1st point for the class Action Skill).
    ///
    /// Uses short own-words labels only (`AGENTS.md` rule 1; **UNVERIFIED** host fallback).
    pub fn new_for_class_fallback(class: VaultHunterClass, player_level: u32) -> Self {
        let level = player_level.max(1);
        let available_points = earned_points_for_level(level);
        Self {
            player_level: level,
            available_points,
            action_skill: fallback_action_skill_for_class(class),
            branches: fallback_branches_for_class(class),
            selected_tree: 0,
            cursor_index: 0,
            action_skill_selected: true,
            overview_mode: false,
            class_mod_title: String::new(),
            class_mod_bonuses: BTreeMap::new(),
            revision: 1,
        }
    }

    /// Builds the fallback Maya skill tree with an explicit starting skill-point pool (convenient
    /// for interactive previews and unit tests; sets `player_level` to at least `TRAINING_LEVEL`).
    pub fn with_points(available_points: u32) -> Self {
        let level = SKILL_TRAINING_LEVEL.max(4u32.saturating_add(available_points));
        let mut state = Self::new_maya_fallback(level);
        state.available_points = available_points;
        state
    }

    /// Builds a [`MayaSkillTreeState`] from a live [`ow_skills::tree::SkillTree`] decoded from
    /// installed game packages, reading branch names, tier unlock requirements (`PointsToUnlockNextTier`),
    /// skill object/display names, max grades, and current grades directly from `tree` and `space`.
    ///
    /// Falls back cleanly for any missing branch slot if `tree` has fewer than 3 child branches.
    pub fn from_ow_skill_tree(tree: &SkillTree, space: &ObjectSpace, player_level: u32) -> Self {
        let level = player_level.max(1);
        let mut action_skill = fallback_phaselock_node();
        if let Some(action_ref) = tree.action_skill() {
            let obj_name = read_object_name(space, action_ref)
                .unwrap_or_else(|| "Phaselock".to_string());
            let display_name = read_string_prop(space, action_ref, "SkillName")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| obj_name.clone());
            let summary = read_string_prop(space, action_ref, "SkillDescription")
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Siren action skill.".to_string());
            let (max_rank, rank) = tree
                .skills()
                .iter()
                .rev()
                .find(|s| s.definition == action_ref)
                .map(|s| (clamp_u8(s.max_grade.max(1)), clamp_u8(s.grade.max(0))))
                .unwrap_or((1, 0));
            action_skill = SkillNodeDesc {
                id: obj_name,
                name: display_name,
                summary: summary.clone(),
                description_html: summary,
                icon_url: String::new(),
                stats_by_grade: Vec::new(),
                tier: 0,
                column: 1,
                max_rank,
                rank: rank.min(max_rank),
                is_kill_skill: false,
                is_action_skill: true,
            };
        }

        let mut branches = fallback_maya_branches();
        let def = tree.def();
        if let Some(root) = def.branches.first() {
            for (slot_idx, &child_idx) in root.children.iter().take(MAYA_TREE_COUNT).enumerate() {
                if let Some(branch_def) = def.branches.get(child_idx) {
                    let branch_name = read_string_prop(space, branch_def.object, "BranchName")
                        .filter(|s| !s.is_empty())
                        .or_else(|| read_object_name(space, branch_def.object))
                        .unwrap_or_else(|| branches[slot_idx].name.clone());
                    let tier_unlock_steps: Vec<u32> = branch_def
                        .tiers
                        .iter()
                        .map(|t| t.points_to_unlock_next.max(0) as u32)
                        .collect();
                    let mut nodes = Vec::new();
                    for (tier_idx, tier_def) in branch_def.tiers.iter().enumerate() {
                        let count = tier_def.skills.len();
                        for (pos, &skill_ref) in tier_def.skills.iter().enumerate() {
                            let obj_name = read_object_name(space, skill_ref)
                                .unwrap_or_else(|| format!("Skill_{slot_idx}_{tier_idx}_{pos}"));
                            let display_name = read_string_prop(space, skill_ref, "SkillName")
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| obj_name.clone());
                            let summary = read_string_prop(space, skill_ref, "SkillDescription")
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| "Installed skill definition.".to_string());
                            let ts = tree
                                .skills()
                                .iter()
                                .rev()
                                .find(|s| s.definition == skill_ref);
                            let max_rank = ts
                                .map(|s| clamp_u8(s.max_grade.max(1)))
                                .unwrap_or(5);
                            let rank = ts
                                .map(|s| clamp_u8(s.grade.max(0)).min(max_rank))
                                .unwrap_or(0);
                            let is_kill_skill = ts.is_some_and(|s| {
                                matches!(s.skill_type, SkillType::Kill)
                            });
                            let column = infer_tier_column(pos, count);
                            nodes.push(SkillNodeDesc {
                                id: obj_name,
                                name: display_name,
                                summary: summary.clone(),
                                description_html: summary,
                                icon_url: String::new(),
                                stats_by_grade: Vec::new(),
                                tier: tier_idx,
                                column,
                                max_rank,
                                rank,
                                is_kill_skill,
                                is_action_skill: false,
                            });
                        }
                    }
                    if !nodes.is_empty() {
                        branches[slot_idx] = SkillBranchDesc {
                            name: branch_name,
                            accent_rgb: branches[slot_idx].accent_rgb,
                            tier_unlock_steps,
                            nodes,
                        };
                    }
                }
            }
        }

        let spent_total: u32 = u32::from(action_skill.rank)
            + branches.iter().map(SkillBranchDesc::points_spent).sum::<u32>();
        let earned = earned_points_for_level(level);
        let available_points = earned.saturating_sub(spent_total);
        let action_selected = action_skill.rank == 0;

        Self {
            player_level: level,
            available_points,
            action_skill,
            branches,
            selected_tree: 0,
            cursor_index: 0,
            action_skill_selected: action_selected,
            overview_mode: false,
            class_mod_title: String::new(),
            class_mod_bonuses: BTreeMap::new(),
            revision: 1,
        }
    }

    /// Builds a [`MayaSkillTreeState`] directly from a pure-Rust extracted
    /// [`ow_assets::skill_tree::SkillTreeBundle`] (`GD_Siren_Streaming_SF.upk` + `Startup.upk` +
    /// `.int` localization), preserving localized descriptions, per-grade stat lines, and Scaleform
    /// icon URLs. Starts with `Phaselock` selected and the middle branch (`1`, Harmony) centered,
    /// matching `tools/hud_overlay/skills.js:28`.
    pub fn from_skill_tree_bundle(bundle: &SkillTreeBundle, player_level: u32) -> Self {
        let level = player_level.max(1);
        let available_points = earned_points_for_level(level);
        let action_max = bundle.action_skill.max_grade.max(1);
        let action_skill = SkillNodeDesc {
            id: bundle.action_skill.id.clone(),
            name: if bundle.action_skill.name.is_empty() {
                "Phaselock".to_string()
            } else {
                bundle.action_skill.name.clone()
            },
            summary: bundle.action_skill.description_html.clone(),
            description_html: bundle.action_skill.description_html.clone(),
            icon_url: bundle.action_skill.icon_url.clone(),
            stats_by_grade: bundle.action_skill.stats_by_grade.clone(),
            tier: 0,
            column: 1,
            max_rank: action_max,
            rank: 0,
            is_kill_skill: bundle.action_skill.kill_skill,
            is_action_skill: true,
        };

        let mut branches = fallback_maya_branches();
        for (slot_idx, asset_branch) in bundle.branches.iter().take(MAYA_TREE_COUNT).enumerate() {
            let tier_unlock_steps: Vec<u32> = asset_branch
                .tiers
                .iter()
                .map(|t| t.points_to_unlock_next)
                .collect();
            let mut nodes = Vec::new();
            for (tier_idx, tier) in asset_branch.tiers.iter().enumerate() {
                for skill in &tier.skills {
                    nodes.push(SkillNodeDesc {
                        id: skill.id.clone(),
                        name: skill.name.clone(),
                        summary: skill.description_html.clone(),
                        description_html: skill.description_html.clone(),
                        icon_url: skill.icon_url.clone(),
                        stats_by_grade: skill.stats_by_grade.clone(),
                        tier: tier_idx,
                        column: usize::from(skill.cell.min(2)),
                        max_rank: skill.max_grade.max(1),
                        rank: 0,
                        is_kill_skill: skill.kill_skill,
                        is_action_skill: false,
                    });
                }
            }
            if !nodes.is_empty() {
                let branch_name = if asset_branch.name.is_empty() {
                    branches[slot_idx].name.clone()
                } else {
                    asset_branch.name.clone()
                };
                branches[slot_idx] = SkillBranchDesc {
                    name: branch_name,
                    accent_rgb: branches[slot_idx].accent_rgb,
                    tier_unlock_steps,
                    nodes,
                };
            }
        }

        Self {
            player_level: level,
            available_points,
            action_skill,
            branches,
            selected_tree: 1,
            cursor_index: 0,
            action_skill_selected: true,
            overview_mode: false,
            class_mod_title: String::new(),
            class_mod_bonuses: BTreeMap::new(),
            revision: 1,
        }
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    /// Monotonic revision incremented on every visible state change (drives O(1) event-driven cache).
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Player level used for default skill-point derivation.
    pub const fn player_level(&self) -> u32 {
        self.player_level
    }

    /// Updates `player_level` and recomputes unspent `available_points` from level progression
    /// (`earned_points_for_level(level) - total_points_spent()`).
    pub fn set_player_level(&mut self, level: u32) {
        let clamped = level.max(1);
        let spent = self.total_points_spent();
        let next_avail = earned_points_for_level(clamped).saturating_sub(spent);
        if self.player_level != clamped || self.available_points != next_avail {
            self.player_level = clamped;
            self.available_points = next_avail;
            self.bump_revision();
        }
    }

    /// Currently unspent skill points.
    pub const fn available_points(&self) -> u32 {
        self.available_points
    }

    /// Explicitly configures unspent skill points (bumps `revision` if changed).
    pub fn set_available_points(&mut self, points: u32) {
        if self.available_points != points {
            self.available_points = points;
            self.bump_revision();
        }
    }

    /// Total skill points currently invested across Action Skill and all 3 trees.
    pub fn total_points_spent(&self) -> u32 {
        u32::from(self.action_skill.rank)
            + self
                .branches
                .iter()
                .map(SkillBranchDesc::points_spent)
                .sum::<u32>()
    }

    /// Points currently invested in tree `tree_idx` (`0` = Motion, `1` = Harmony, `2` = Cataclysm).
    pub fn points_in_tree(&self, tree_idx: usize) -> u32 {
        self.branches
            .get(tree_idx)
            .map(SkillBranchDesc::points_spent)
            .unwrap_or(0)
    }

    /// Action Skill (`Phaselock`) descriptor & current rank.
    pub fn action_skill(&self) -> &SkillNodeDesc {
        &self.action_skill
    }

    /// True once Phaselock has been unlocked (`action_skill.rank >= 1`), opening Tier 0 of all trees.
    pub const fn action_skill_unlocked(&self) -> bool {
        self.action_skill.rank >= 1
    }

    /// Maya's three branches (`[Motion, Harmony, Cataclysm]`).
    pub fn branches(&self) -> &[SkillBranchDesc; MAYA_TREE_COUNT] {
        &self.branches
    }

    #[cfg(test)]
    pub(crate) fn branches_mut(&mut self) -> &mut [SkillBranchDesc; MAYA_TREE_COUNT] {
        &mut self.branches
    }

    /// Active branch index (`0..3`: `0` = Motion, `1` = Harmony, `2` = Cataclysm).
    pub const fn selected_tree(&self) -> usize {
        self.selected_tree
    }

    /// Active node cursor index within `branches[selected_tree].nodes`.
    pub const fn cursor_index(&self) -> usize {
        self.cursor_index
    }

    /// True when focus is currently on the top Action Skill (`Phaselock`) plate.
    pub const fn is_action_skill_selected(&self) -> bool {
        self.action_skill_selected
    }

    /// True when the 3-tree overview view (`Q` toggle) is active.
    pub const fn overview_mode(&self) -> bool {
        self.overview_mode
    }

    /// Alias for [`Self::overview_mode`].
    pub const fn is_overview_mode(&self) -> bool {
        self.overview_mode
    }

    /// Toggles overview mode, bumping `revision`.
    pub fn toggle_overview(&mut self) -> bool {
        self.overview_mode = !self.overview_mode;
        self.bump_revision();
        self.overview_mode
    }

    /// Sets overview mode explicitly, bumping `revision` only when it changes.
    pub fn set_overview_mode(&mut self, enabled: bool) -> bool {
        if self.overview_mode == enabled {
            return false;
        }
        self.overview_mode = enabled;
        self.bump_revision();
        true
    }

    /// Equipped Class Mod display title shown above the class name in `skills.SetCharacter`.
    pub fn class_mod_title(&self) -> &str {
        &self.class_mod_title
    }

    /// Map of `skill_id -> bonus_ranks` granted by the currently equipped Class Mod.
    pub fn class_mod_bonuses(&self) -> &BTreeMap<String, u8> {
        &self.class_mod_bonuses
    }

    /// Bonus ranks granted by the equipped Class Mod to `skill_id` (`0` if none).
    pub fn skill_bonus(&self, skill_id: &str) -> u8 {
        self.class_mod_bonuses.get(skill_id).copied().unwrap_or(0)
    }

    /// Updates equipped Class Mod title and skill-rank bonuses, bumping `revision` ONLY when either
    /// changed (0 idle churn).
    pub fn set_class_mod_context(
        &mut self,
        title: &str,
        bonuses: BTreeMap<String, u8>,
    ) -> bool {
        if self.class_mod_title == title && self.class_mod_bonuses == bonuses {
            return false;
        }
        self.class_mod_title.clear();
        self.class_mod_title.push_str(title);
        self.class_mod_bonuses = bonuses;
        self.bump_revision();
        true
    }

    /// Synchronizes equipped Siren Class Mod title and `"... Skill"` (`+N`) bonuses from
    /// [`InventoryOverlayView`] into this skill tree state, matching skill names case-insensitively
    /// against loaded Maya skill nodes. Revision-guarded (returns `false` with zero churn when unchanged).
    pub fn sync_class_mod_from_inventory(&mut self, view: &InventoryOverlayView) -> bool {
        let Some(card) = view.equipped_gear[GearSlotKind::ClassMod.index()].as_ref() else {
            return self.set_class_mod_context("", BTreeMap::new());
        };
        let title = card.title.trim().to_string();
        let mut bonuses: BTreeMap<String, u8> = BTreeMap::new();
        for stat in &card.stats {
            if stat.display.contains('%') {
                continue;
            }
            let Some(skill_name) = parse_class_mod_skill_label(&stat.label) else {
                continue;
            };
            let bonus = parse_positive_skill_bonus(&stat.display, stat.value);
            if bonus == 0 {
                continue;
            }
            if let Some(matched_id) = self.find_skill_id_by_name(skill_name) {
                let entry = bonuses.entry(matched_id).or_insert(0);
                *entry = entry.saturating_add(bonus);
            }
        }
        self.set_class_mod_context(&title, bonuses)
    }

    fn find_skill_id_by_name(&self, query: &str) -> Option<String> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        for branch in &self.branches {
            for node in &branch.nodes {
                if node.name.eq_ignore_ascii_case(q) || node.id.eq_ignore_ascii_case(q) {
                    return Some(node.id.clone());
                }
                if let Some(tail) = node.id.rsplit('.').next()
                    && tail.eq_ignore_ascii_case(q)
                {
                    return Some(node.id.clone());
                }
            }
        }
        None
    }

    /// Changes the centered branch (`0..3`) without unselecting `Phaselock` when `Phaselock` is
    /// already selected (matching `tools/hud_overlay/skills.js` `arrowLeft` / `arrowRight`).
    /// Returns `true` if `selected_tree` or `cursor_index` changed.
    pub fn focus_tree(&mut self, tree_idx: usize) -> bool {
        if tree_idx >= MAYA_TREE_COUNT {
            return false;
        }
        let max_cursor = self.branches[tree_idx].nodes.len().saturating_sub(1);
        let next_cursor = self.cursor_index.min(max_cursor);
        if self.selected_tree == tree_idx && self.cursor_index == next_cursor {
            return false;
        }
        self.selected_tree = tree_idx;
        self.cursor_index = next_cursor;
        self.bump_revision();
        true
    }

    /// Selects branch `tree_idx` (`0..3`), clamping `cursor_index` to that branch's node count.
    /// Returns `true` if selection state changed.
    pub fn select_tree(&mut self, tree_idx: usize) -> bool {
        if tree_idx >= MAYA_TREE_COUNT {
            return false;
        }
        let max_cursor = self.branches[tree_idx].nodes.len().saturating_sub(1);
        let next_cursor = self.cursor_index.min(max_cursor);
        if self.selected_tree == tree_idx
            && self.cursor_index == next_cursor
            && !self.action_skill_selected
        {
            return false;
        }
        self.selected_tree = tree_idx;
        self.cursor_index = next_cursor;
        self.action_skill_selected = false;
        self.bump_revision();
        true
    }

    /// Cycles the selected tree across `0..3` with wrap-around.
    pub fn cycle_tree(&mut self, delta: isize) -> usize {
        let len = MAYA_TREE_COUNT as isize;
        let step = delta.rem_euclid(len);
        let next = (self.selected_tree as isize + step).rem_euclid(len) as usize;
        let _ = self.select_tree(next);
        self.selected_tree
    }

    /// Moves selection to the Action Skill (`Phaselock`) plate. Returns `true` if changed.
    pub fn select_action_skill(&mut self) -> bool {
        if self.action_skill_selected {
            return false;
        }
        self.action_skill_selected = true;
        self.bump_revision();
        true
    }

    /// Selects node `cursor_index` inside the currently active tree. Returns `true` if changed.
    pub fn select_cursor(&mut self, cursor_index: usize) -> bool {
        let len = self.branches[self.selected_tree].nodes.len();
        if cursor_index >= len {
            return false;
        }
        if !self.action_skill_selected && self.cursor_index == cursor_index {
            return false;
        }
        self.cursor_index = cursor_index;
        self.action_skill_selected = false;
        self.bump_revision();
        true
    }

    /// Selects a specific `(tree_idx, node_idx)` pair (accepting `ACTION_SKILL_TREE_INDEX` for Phaselock).
    /// Returns `true` if selection state changed.
    pub fn select_node(&mut self, tree_idx: usize, node_idx: usize) -> bool {
        if tree_idx == ACTION_SKILL_TREE_INDEX {
            return self.select_action_skill();
        }
        if tree_idx >= MAYA_TREE_COUNT || node_idx >= self.branches[tree_idx].nodes.len() {
            return false;
        }
        if !self.action_skill_selected
            && self.selected_tree == tree_idx
            && self.cursor_index == node_idx
        {
            return false;
        }
        self.selected_tree = tree_idx;
        self.cursor_index = node_idx;
        self.action_skill_selected = false;
        self.bump_revision();
        true
    }

    /// Moves the cursor within the active tree by `delta`, stepping up onto Action Skill when moving
    /// above node `0` and down from Action Skill onto node `0`.
    pub fn move_cursor(&mut self, delta: isize) -> bool {
        if delta == 0 {
            return false;
        }
        let len = self.branches[self.selected_tree].nodes.len();
        if len == 0 {
            return false;
        }
        if self.action_skill_selected {
            if delta > 0 {
                return self.select_cursor(0);
            }
            return false;
        }
        let next = (self.cursor_index as isize).saturating_add(delta);
        if next < 0 {
            self.select_action_skill()
        } else {
            let clamped = (next as usize).min(len - 1);
            self.select_cursor(clamped)
        }
    }

    /// Points required in `tree_idx` to unlock `tier` (`tier * 5` for Maya's standard trees).
    pub fn tier_required_points(&self, tree_idx: usize, tier: usize) -> u32 {
        self.branches
            .get(tree_idx)
            .map(|b| b.tier_required_points(tier))
            .unwrap_or_else(|| {
                u32::try_from(tier)
                    .unwrap_or(u32::MAX)
                    .saturating_mul(POINTS_PER_TIER)
            })
    }

    /// True when `tier` of `tree_idx` is currently unlocked:
    /// requires Phaselock unlocked (`action_skill.rank >= 1`) AND `points_in_tree >= tier_required_points`.
    pub fn is_tier_unlocked(&self, tree_idx: usize, tier: usize) -> bool {
        if !self.action_skill_unlocked() || tree_idx >= MAYA_TREE_COUNT {
            return false;
        }
        self.points_in_tree(tree_idx) >= self.tier_required_points(tree_idx, tier)
    }

    /// Checks whether 1 skill point can currently be invested into `(tree_idx, node_idx)`
    /// (use `ACTION_SKILL_TREE_INDEX` for Phaselock).
    pub fn can_allocate_node(
        &self,
        tree_idx: usize,
        node_idx: usize,
    ) -> Result<(), SkillSpendError> {
        if tree_idx == ACTION_SKILL_TREE_INDEX {
            if self.action_skill.rank >= self.action_skill.max_rank {
                return Err(SkillSpendError::AlreadyMaxRank {
                    max_rank: self.action_skill.max_rank,
                });
            }
            if self.available_points == 0 {
                return Err(SkillSpendError::NoSkillPoints);
            }
            return Ok(());
        }
        let Some(branch) = self.branches.get(tree_idx) else {
            return Err(SkillSpendError::InvalidSelection);
        };
        let Some(node) = branch.nodes.get(node_idx) else {
            return Err(SkillSpendError::InvalidSelection);
        };
        if node.rank >= node.max_rank {
            return Err(SkillSpendError::AlreadyMaxRank {
                max_rank: node.max_rank,
            });
        }
        if self.available_points == 0 {
            return Err(SkillSpendError::NoSkillPoints);
        }
        if !self.action_skill_unlocked() {
            return Err(SkillSpendError::ActionSkillLocked);
        }
        let required_points = branch.tier_required_points(node.tier);
        let current_points = branch.points_spent();
        if current_points < required_points {
            return Err(SkillSpendError::TierLocked {
                required_points,
                current_points,
            });
        }
        Ok(())
    }

    /// Spends 1 skill point to unlock the Action Skill (`Phaselock`). Returns the new rank.
    pub fn allocate_action_skill(&mut self) -> Result<u8, SkillSpendError> {
        self.can_allocate_node(ACTION_SKILL_TREE_INDEX, 0)?;
        self.action_skill.rank += 1;
        self.available_points -= 1;
        self.bump_revision();
        Ok(self.action_skill.rank)
    }

    /// Spends 1 skill point on `(tree_idx, node_idx)` (accepts `ACTION_SKILL_TREE_INDEX` for Phaselock).
    /// Returns the skill's new rank and bumps `revision`.
    pub fn allocate_node(
        &mut self,
        tree_idx: usize,
        node_idx: usize,
    ) -> Result<u8, SkillSpendError> {
        if tree_idx == ACTION_SKILL_TREE_INDEX {
            return self.allocate_action_skill();
        }
        self.can_allocate_node(tree_idx, node_idx)?;
        let node = &mut self.branches[tree_idx].nodes[node_idx];
        node.rank += 1;
        let new_rank = node.rank;
        self.available_points -= 1;
        self.bump_revision();
        Ok(new_rank)
    }

    /// Spends 1 skill point on the currently selected skill (Action Skill or active tree cursor).
    pub fn allocate_selected(&mut self) -> Result<u8, SkillSpendError> {
        if self.action_skill_selected {
            self.allocate_action_skill()
        } else {
            self.allocate_node(self.selected_tree, self.cursor_index)
        }
    }

    /// Respec: refunds every invested skill point across Phaselock and all three trees back into
    /// `available_points`. Returns the total points refunded and bumps `revision` if non-zero.
    pub fn refund_all(&mut self) -> u32 {
        let refunded = self.total_points_spent();
        if refunded == 0 {
            return 0;
        }
        self.action_skill.rank = 0;
        for branch in &mut self.branches {
            for node in &mut branch.nodes {
                node.rank = 0;
            }
        }
        self.available_points = self.available_points.saturating_add(refunded);
        self.action_skill_selected = true;
        self.bump_revision();
        refunded
    }

    /// Returns the currently highlighted skill node (Phaselock or active branch node).
    pub fn selected_skill_desc(&self) -> Option<&SkillNodeDesc> {
        if self.action_skill_selected {
            Some(&self.action_skill)
        } else {
            self.branches
                .get(self.selected_tree)
                .and_then(|b| b.nodes.get(self.cursor_index))
        }
    }

    /// Returns `(current_points_in_tree, required_points)` when the currently selected skill sits
    /// in a locked tier (`None` if unlocked or Action Skill is selected).
    pub fn selected_tier_lock(&self) -> Option<(u32, u32)> {
        if self.action_skill_selected {
            return None;
        }
        let branch = self.branches.get(self.selected_tree)?;
        let node = branch.nodes.get(self.cursor_index)?;
        let req = branch.tier_required_points(node.tier);
        let cur = branch.points_spent();
        (cur < req).then_some((cur, req))
    }

    /// Display name of the currently focused branch (`Motion`, `Harmony`, `Cataclysm`, etc.).
    pub fn selected_branch_name(&self) -> Option<&str> {
        self.branches.get(self.selected_tree).map(|b| b.name.as_str())
    }

    /// Additional points required in `tree_idx` to unlock `tier` (`0` if already met).
    pub fn tier_points_needed(&self, tree_idx: usize, tier: usize) -> u32 {
        self.tier_required_points(tree_idx, tier)
            .saturating_sub(self.points_in_tree(tree_idx))
    }

    /// Hit-tests `1280x720` stage coordinates `(stage_x, stage_y)` against the Action Skill plate
    /// and all skill tree nodes projected by `tilt`. Returns `Some((ACTION_SKILL_TREE_INDEX, 0))`
    /// for Phaselock or `Some((tree_idx, node_idx))` for a tree node.
    pub fn hit_test_skill_node_with_tilt(
        &self,
        stage_x: f32,
        stage_y: f32,
        tilt: Menu3dTilt,
    ) -> Option<(usize, usize)> {
        if !stage_x.is_finite() || !stage_y.is_finite() {
            return None;
        }
        let action_rect = project_movie_rect(tilt, action_skill_movie_rect());
        if point_in_rect(stage_x, stage_y, action_rect) {
            return Some((ACTION_SKILL_TREE_INDEX, 0));
        }
        for (tree_idx, branch) in self.branches.iter().enumerate() {
            for (node_idx, node) in branch.nodes.iter().enumerate() {
                let rect = project_movie_rect(
                    tilt,
                    skill_node_movie_rect(tree_idx, node.tier, node.column),
                );
                if point_in_rect(stage_x, stage_y, rect) {
                    return Some((tree_idx, node_idx));
                }
            }
        }
        None
    }
}

/// Derives earned skill points from player level (`TRAINING_LEVEL = 5` grants the 1st point).
pub const fn earned_points_for_level(player_level: u32) -> u32 {
    player_level.saturating_sub(SKILL_TRAINING_LEVEL.saturating_sub(1))
}

fn clamp_u8(v: i32) -> u8 {
    v.clamp(0, i32::from(u8::MAX)) as u8
}

fn infer_tier_column(pos: usize, count: usize) -> usize {
    match count {
        0 | 1 => 1,
        2 => {
            if pos == 0 {
                0
            } else {
                2
            }
        }
        _ => pos.min(2),
    }
}

fn read_object_name(space: &ObjectSpace, obj: ObjRef) -> Option<String> {
    let entry = space.heap.get(obj).ok()?;
    Some(space.names.text(entry.name).into_owned())
}

fn read_string_prop(space: &ObjectSpace, obj: ObjRef, prop_name: &str) -> Option<String> {
    let entry = space.heap.get(obj).ok()?;
    let prop = space.prop(entry.class, prop_name)?;
    match space.read(obj, PropAddr::scalar(prop)).ok()? {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

fn fallback_phaselock_node() -> SkillNodeDesc {
    fallback_action_skill_for_class(VaultHunterClass::Siren)
}

fn fallback_action_skill_for_class(class: VaultHunterClass) -> SkillNodeDesc {
    let summary =
        "Action skill placeholder (load installed packages for full skill text).".to_string();
    let id = match class {
        VaultHunterClass::Siren => "Siren_ActionSkill_Phaselock",
        VaultHunterClass::Commando => "Commando_ActionSkill_SabreTurret",
        VaultHunterClass::Gunzerker => "Gunzerker_ActionSkill_Gunzerking",
        VaultHunterClass::Assassin => "Assassin_ActionSkill_Decepti0n",
        VaultHunterClass::Mechromancer => "Mechromancer_ActionSkill_Deathtrap",
        VaultHunterClass::Psycho => "Psycho_ActionSkill_BuzzAxeRampage",
    };
    SkillNodeDesc {
        id: id.to_string(),
        name: class.action_skill_name().to_string(),
        summary: summary.clone(),
        description_html: summary,
        icon_url: String::new(),
        stats_by_grade: Vec::new(),
        tier: 0,
        column: 1,
        max_rank: 1,
        rank: 0,
        is_kill_skill: false,
        is_action_skill: true,
    }
}

fn fallback_branches_for_class(class: VaultHunterClass) -> [SkillBranchDesc; MAYA_TREE_COUNT] {
    if class == VaultHunterClass::Siren {
        return fallback_maya_branches();
    }
    let preview = class.podium_preview();
    let accents: [u32; MAYA_TREE_COUNT] = match class {
        VaultHunterClass::Siren => [0x3CA8E8, 0x4ED47A, 0xE8683C],
        VaultHunterClass::Commando => [0x4CB858, 0xE0A838, 0x3C98D8],
        VaultHunterClass::Gunzerker => [0x48C060, 0x4CA0E8, 0xE85838],
        VaultHunterClass::Assassin => [0x48C868, 0x4CA0E8, 0xE84848],
        VaultHunterClass::Mechromancer => [0x4ED47A, 0x48A8E8, 0xE85868],
        VaultHunterClass::Psycho => [0x4ED47A, 0x48A8E8, 0xE84838],
    };
    let class_prefix = class.class_title().to_ascii_lowercase();
    std::array::from_fn(|idx| {
        let name = preview.skill_trees[idx];
        let slug: String = name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        fallback_tree(name, &format!("{class_prefix}_{slug}"), accents[idx])
    })
}

fn fallback_tree(name: &str, key_prefix: &str, accent_rgb: u32) -> SkillBranchDesc {
    // 6-tier synthetic Maya tree layout (own-words placeholders only; AGENTS.md rule 1).
    let layout: &[(usize, usize, u8, bool, &str)] = &[
        (0, 0, 5, false, "I-A"),
        (0, 2, 5, false, "I-B"),
        (1, 0, 5, false, "II-A"),
        (1, 2, 5, true, "II-B"),
        (2, 0, 5, false, "III-A"),
        (2, 1, 1, false, "III-B"),
        (2, 2, 5, false, "III-C"),
        (3, 0, 5, false, "IV-A"),
        (3, 2, 5, true, "IV-B"),
        (4, 1, 5, false, "V-A"),
        (5, 1, 1, false, "VI Capstone"),
    ];
    let nodes = layout
        .iter()
        .enumerate()
        .map(|(i, &(tier, column, max_rank, is_kill_skill, tag))| {
            let summary = format!(
                "{name} tier {} placeholder (load installed packages for game text).",
                tier + 1
            );
            SkillNodeDesc {
                id: format!("{key_prefix}_t{tier}_n{i}"),
                name: format!("{name} {tag}"),
                summary: summary.clone(),
                description_html: summary,
                icon_url: String::new(),
                stats_by_grade: Vec::new(),
                tier,
                column,
                max_rank,
                rank: 0,
                is_kill_skill,
                is_action_skill: false,
            }
        })
        .collect();
    SkillBranchDesc {
        name: name.to_string(),
        accent_rgb,
        tier_unlock_steps: vec![POINTS_PER_TIER; 5]
            .into_iter()
            .chain(std::iter::once(0))
            .collect(),
        nodes,
    }
}

fn fallback_maya_branches() -> [SkillBranchDesc; MAYA_TREE_COUNT] {
    [
        fallback_tree("Motion", "motion", 0x3CA8E8),
        fallback_tree("Harmony", "harmony", 0x4ED47A),
        fallback_tree("Cataclysm", "cataclysm", 0xE8683C),
    ]
}

// ------------------------------------------------------------------------------------------------ Read-only Tab Views

/// Single objective line inside [`MissionLogTabView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionObjectiveView {
    pub label: String,
    pub completed: bool,
    pub optional: bool,
    pub progress: Option<(u32, u32)>,
}

/// Summary row for a mission listed in [`MissionLogTabView`].
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionEntryView {
    pub title: String,
    pub level: u32,
    pub completed: bool,
    pub tracked: bool,
}

/// Minimum tactical map scale percentage (`StatusMenuMapGFxObject.MinScale`; UNVERIFIED).
pub const MAP_MIN_ZOOM_PERCENT: f32 = 135.0;

/// Maximum tactical map scale percentage (`StatusMenuMapGFxObject.MaxScale`; UNVERIFIED).
pub const MAP_MAX_ZOOM_PERCENT: f32 = 395.0;

/// Per-step tactical map zoom multiplier (`tools/hud_overlay/map.js`; UNVERIFIED).
pub const MAP_ZOOM_STEP_FACTOR: f32 = 1.2;

/// Active sub-panel focus on the Badass Rank / Challenges (`header.nav5`, `"challenges"`) screen
/// (`ChallengesBasePanel.SetActivePanelByName("Badass" | "Challenges")`; UNVERIFIED).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChallengesSubPanel {
    /// Left panel (`challenges.badassPanel` — Badass Rank, Tokens, Bonus Stats).
    #[default]
    Badass,
    /// Right panel (`challenges.challengesPanel` — Challenge list & description).
    Challenges,
}

impl ChallengesSubPanel {
    /// Exact Scaleform panel identifier passed to `challenges.SetActivePanelByName`.
    pub const fn as_panel_name(self) -> &'static str {
        match self {
            ChallengesSubPanel::Badass => "Badass",
            ChallengesSubPanel::Challenges => "Challenges",
        }
    }

    /// Toggles between `Badass` and `Challenges`.
    pub const fn toggled(self) -> Self {
        match self {
            ChallengesSubPanel::Badass => ChallengesSubPanel::Challenges,
            ChallengesSubPanel::Challenges => ChallengesSubPanel::Badass,
        }
    }
}

/// Lightweight read-only snapshot for the `MissionLog` (`header.nav1`) ECHO tab.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissionLogTabView {
    pub active_mission_title: String,
    pub active_mission_summary: String,
    pub active_mission_level: u32,
    pub active_mission_reward_xp: u32,
    pub active_mission_reward_credits: u32,
    pub objectives: Vec<MissionObjectiveView>,
    pub tracked_missions: Vec<MissionEntryView>,
    pub player_level: u32,
    pub xp_percent: u8,
}

impl MissionLogTabView {
    /// Returns the index of the currently tracked mission entry, if any.
    pub fn tracked_index(&self) -> Option<usize> {
        self.tracked_missions.iter().position(|m| m.tracked)
    }

    /// Returns the entry at `index`, clamped safely to `tracked_missions`.
    pub fn selected_entry(&self, index: usize) -> Option<&MissionEntryView> {
        self.tracked_missions.get(index)
    }
}

/// Single landmark pin inside [`MapTabView`].
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapLandmarkView {
    pub label: String,
    pub kind: String,
    pub position: [f32; 3],
}

/// Lightweight read-only snapshot for the `Map` (`header.nav2`) ECHO tab.
#[derive(Debug, Clone, PartialEq)]
pub struct MapTabView {
    pub map_name: String,
    pub player_position: [f32; 3],
    pub compass_heading_deg: f32,
    pub zoom_percent: f32,
    pub landmarks: Vec<MapLandmarkView>,
}

impl MapTabView {
    /// Replaces any non-finite (`NaN`/`Inf`) floating-point coordinates, heading, or zoom with
    /// deterministic finite defaults so equality checks and `EventDriven` UI caching never churn
    /// on `NaN != NaN`.
    pub fn sanitized(mut self) -> Self {
        let finite_or = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        for c in &mut self.player_position {
            *c = finite_or(*c, 0.0);
        }
        self.compass_heading_deg = finite_or(self.compass_heading_deg, 0.0);
        self.zoom_percent = finite_or(self.zoom_percent, 135.0);
        for lm in &mut self.landmarks {
            for c in &mut lm.position {
                *c = finite_or(*c, 0.0);
            }
        }
        self
    }
}

impl Default for MapTabView {
    fn default() -> Self {
        Self {
            map_name: String::new(),
            player_position: [0.0; 3],
            compass_heading_deg: 0.0,
            zoom_percent: 135.0,
            landmarks: Vec::new(),
        }
    }
}

/// Single Badass Rank stat bonus row (percentage stored in integer tenths, e.g. `15` = `+1.5%`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BadassStatBonusView {
    pub stat_name: String,
    pub bonus_percent_tenths: i32,
}

/// Single Badass Challenge row displayed inside `challenges.challengesPanel.listPanel` (`header.nav5`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ChallengeRowView {
    pub title: String,
    pub category: String,
    pub description: String,
    pub current_tier: u8,
    pub max_tiers: u8,
    pub progress: u32,
    pub goal: u32,
    pub reward_points: u32,
    pub completed: bool,
}

/// Lightweight read-only snapshot for the `BadassRank` (`header.nav5`) ECHO tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadassRankTabView {
    pub badass_rank: u32,
    pub badass_tokens: u32,
    pub bonus_stats_enabled: bool,
    pub stat_bonuses: Vec<BadassStatBonusView>,
    pub challenges_completed: u32,
    pub challenges_total: u32,
    pub challenges: Vec<ChallengeRowView>,
}

impl Default for BadassRankTabView {
    fn default() -> Self {
        Self {
            badass_rank: 0,
            badass_tokens: 0,
            bonus_stats_enabled: true,
            stat_bonuses: Vec::new(),
            challenges_completed: 0,
            challenges_total: 0,
            challenges: Vec::new(),
        }
    }
}

impl BadassRankTabView {
    /// Toggles `bonus_stats_enabled` and returns the updated state (`[Q]` on the Badass Rank tab).
    pub fn toggle_bonus_stats(&mut self) -> bool {
        self.bonus_stats_enabled = !self.bonus_stats_enabled;
        self.bonus_stats_enabled
    }

    /// Populates `challenges` from runtime-extracted [`ExtractedChallengeDef`] entries (read from
    /// installed `Startup.upk` via `ow_assets::challenges`) and sets `challenges_total` to the
    /// extracted challenge count.
    pub fn with_extracted_challenges(&mut self, defs: &[ExtractedChallengeDef]) -> &mut Self {
        self.challenges = defs
            .iter()
            .map(|def| {
                let first = def.levels.first();
                let max_tiers = def.levels.len().clamp(1, usize::from(u8::MAX)) as u8;
                ChallengeRowView {
                    title: def.name.clone(),
                    category: def.category.clone(),
                    description: def.description.clone(),
                    current_tier: 0,
                    max_tiers,
                    progress: 0,
                    goal: first.map_or(1, |l| l.goal_value.max(1)),
                    reward_points: first.map_or(1, |l| l.reward_points),
                    completed: false,
                }
            })
            .collect();
        self.challenges_total = self.challenges.len() as u32;
        self.challenges_completed = self.challenges.iter().filter(|c| c.completed).count() as u32;
        self
    }
}

// ------------------------------------------------------------------------------------------------ StatusMenuTabState

/// Combined multi-tab state for `UI_StatusMenu.StatusMenu` owned by [`crate::play::ui_layer::WindowedUiLayer`]
/// and pushed into [`crate::inventory_movie::Bl2InventoryDriver`] and the native tab drivers.
#[derive(Debug, Clone, PartialEq)]
pub struct StatusMenuTabState {
    active_tab: StatusMenuTab,
    pub skills: MayaSkillTreeState,
    mission_log: MissionLogTabView,
    mission_selected_index: usize,
    mission_scroll_seq: u64,
    mission_scroll_delta: i32,
    map: MapTabView,
    map_pan_steps: [i32; 2],
    map_legend_visible: bool,
    badass_rank: BadassRankTabView,
    challenges_panel: ChallengesSubPanel,
    challenge_selected_index: usize,
    revision: u64,
}

impl Default for StatusMenuTabState {
    fn default() -> Self {
        Self {
            active_tab: StatusMenuTab::Inventory,
            skills: MayaSkillTreeState::default(),
            mission_log: MissionLogTabView::default(),
            mission_selected_index: 0,
            mission_scroll_seq: 0,
            mission_scroll_delta: 0,
            map: MapTabView::default(),
            map_pan_steps: [0, 0],
            map_legend_visible: false,
            badass_rank: BadassRankTabView::default(),
            challenges_panel: ChallengesSubPanel::Badass,
            challenge_selected_index: 0,
            revision: 1,
        }
    }
}

impl StatusMenuTabState {
    /// Currently active StatusMenu tab (defaults to [`StatusMenuTab::Inventory`]).
    pub const fn active_tab(&self) -> StatusMenuTab {
        self.active_tab
    }

    /// Switches to `tab`. Returns `true` and bumps `revision` only when `tab` changed.
    pub fn set_active_tab(&mut self, tab: StatusMenuTab) -> bool {
        if self.active_tab == tab {
            return false;
        }
        self.active_tab = tab;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Cycles the active tab by `delta` with wrap-around across all 5 tabs.
    pub fn cycle_tab(&mut self, delta: isize) -> StatusMenuTab {
        let next = self.active_tab.cycle(delta);
        let _ = self.set_active_tab(next);
        next
    }

    /// Applies a [`StatusMenuTabSwitch`] (`PrevTab` / `NextTab` / `Select`), bumping `revision`
    /// only when the active tab actually changes (zero idle churn; `UNVERIFIED`).
    pub fn apply_tab_switch(&mut self, action: StatusMenuTabSwitch) -> bool {
        let target = match action {
            StatusMenuTabSwitch::PrevTab => self.active_tab.prev(),
            StatusMenuTabSwitch::NextTab => self.active_tab.next(),
            StatusMenuTabSwitch::Select(tab) => tab,
        };
        self.set_active_tab(target)
    }

    /// Read-only snapshot of the Mission Log tab (`header.nav1`).
    pub fn mission_log(&self) -> &MissionLogTabView {
        &self.mission_log
    }

    /// Replaces the Mission Log tab snapshot, bumping `revision` only when it differs.
    pub fn set_mission_log(&mut self, view: MissionLogTabView) -> bool {
        if self.mission_log == view {
            return false;
        }
        self.mission_log = view;
        if self.mission_log.tracked_missions.is_empty() {
            self.mission_selected_index = 0;
        } else if self.mission_selected_index >= self.mission_log.tracked_missions.len() {
            self.mission_selected_index = self.mission_log.tracked_missions.len() - 1;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Selected mission index inside `mission_log.tracked_missions` (`0` when empty).
    pub const fn mission_selected_index(&self) -> usize {
        self.mission_selected_index
    }

    /// Monotonic scroll sequence and latest line-scroll delta (`-3` = PageUp, `+3` = PageDown)
    /// for `missions.missionSummary.description.scroll`.
    pub const fn mission_description_scroll(&self) -> (u64, i32) {
        (self.mission_scroll_seq, self.mission_scroll_delta)
    }

    /// Moves the Mission Log selection cursor by `delta` (`-1` up, `+1` down), clamping at list
    /// ends. Returns `true` and bumps `revision` only when selection changed.
    pub fn move_mission_selection(&mut self, delta: isize) -> bool {
        let len = self.mission_log.tracked_missions.len();
        if len == 0 || delta == 0 {
            return false;
        }
        let next = (self.mission_selected_index as isize)
            .saturating_add(delta)
            .clamp(0, (len - 1) as isize) as usize;
        self.select_mission_index(next)
    }

    /// Selects mission entry `index` inside `mission_log.tracked_missions`. Returns `true` and
    /// bumps `revision` only when selection changed.
    pub fn select_mission_index(&mut self, index: usize) -> bool {
        let len = self.mission_log.tracked_missions.len();
        if len == 0 || index >= len || self.mission_selected_index == index {
            return false;
        }
        self.mission_selected_index = index;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Marks the currently selected mission in `mission_log.tracked_missions` as tracked (clearing
    /// `tracked` on other rows) and updates `active_mission_title` / `active_mission_level`.
    /// Returns `true` and bumps `revision` only when tracking state changed.
    pub fn track_selected_mission(&mut self) -> bool {
        let len = self.mission_log.tracked_missions.len();
        if len == 0 {
            return false;
        }
        let idx = self.mission_selected_index.min(len - 1);
        if self.mission_log.tracked_missions[idx].completed {
            return false;
        }
        let mut changed = false;
        for (i, entry) in self.mission_log.tracked_missions.iter_mut().enumerate() {
            let want = i == idx;
            if entry.tracked != want {
                entry.tracked = want;
                changed = true;
            }
        }
        let title = self.mission_log.tracked_missions[idx].title.clone();
        let level = self.mission_log.tracked_missions[idx].level;
        if self.mission_log.active_mission_title != title {
            self.mission_log.active_mission_title = title;
            changed = true;
        }
        if self.mission_log.active_mission_level != level {
            self.mission_log.active_mission_level = level;
            changed = true;
        }
        if changed {
            self.revision = self.revision.wrapping_add(1);
        }
        changed
    }

    /// Queues a description scroll delta (in lines; negative = PageUp, positive = PageDown),
    /// accumulating into the cumulative scroll counter so multi-tick wheel bursts within one frame
    /// coalesce without dropping ticks, and bumps `revision` so `Bl2MissionsDriver` updates
    /// `missions.missionSummary.description.scroll`.
    pub fn scroll_mission_description(&mut self, lines: i32) -> bool {
        if lines == 0 {
            return false;
        }
        self.mission_scroll_seq = self.mission_scroll_seq.wrapping_add(1);
        self.mission_scroll_delta = self.mission_scroll_delta.saturating_add(lines);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Read-only snapshot of the Tactical Map tab (`header.nav2`).
    pub fn map(&self) -> &MapTabView {
        &self.map
    }

    /// Replaces the Map tab snapshot (sanitizing any non-finite floats first), bumping `revision`
    /// only when it differs.
    pub fn set_map(&mut self, view: MapTabView) -> bool {
        let view = view.sanitized();
        if self.map == view {
            return false;
        }
        self.map = view;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Updates live player position, compass heading, and map name in [`MapTabView`] while
    /// preserving the user's current `zoom_percent` and `landmarks`. Bumps `revision` ONLY when a
    /// field actually changed (0 idle churn).
    pub fn set_map_live_pose(
        &mut self,
        map_name: String,
        player_position: [f32; 3],
        compass_heading_deg: f32,
    ) -> bool {
        let next = MapTabView {
            map_name,
            player_position,
            compass_heading_deg,
            zoom_percent: self.map.zoom_percent,
            landmarks: self.map.landmarks.clone(),
        }
        .sanitized();
        if self.map == next {
            return false;
        }
        self.map = next;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Replaces the dynamic landmark pins (e.g. active sequential mission objective / turn-in
    /// diamonds) on [`MapTabView`] while preserving player pose, heading, map name, and zoom.
    /// Bumps `revision` ONLY when `landmarks` actually changed (0 idle churn).
    pub fn set_map_landmarks(&mut self, landmarks: Vec<MapLandmarkView>) -> bool {
        let next = MapTabView {
            map_name: self.map.map_name.clone(),
            player_position: self.map.player_position,
            compass_heading_deg: self.map.compass_heading_deg,
            zoom_percent: self.map.zoom_percent,
            landmarks,
        }
        .sanitized();
        if self.map == next {
            return false;
        }
        self.map = next;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Zooms the tactical map by `steps` (`+1` = zoom in by `1.2x`, `-1` = zoom out by `1/1.2x`),
    /// clamped to `135.0..=395.0`. Returns `true` and bumps `revision` only when `zoom_percent` changed.
    pub fn zoom_map_steps(&mut self, steps: i32) -> bool {
        if steps == 0 {
            return false;
        }
        let current = if self.map.zoom_percent.is_finite() {
            self.map.zoom_percent.clamp(MAP_MIN_ZOOM_PERCENT, MAP_MAX_ZOOM_PERCENT)
        } else {
            MAP_MIN_ZOOM_PERCENT
        };
        let clamped_steps = steps.clamp(-16, 16);
        let mut scaled = current;
        for _ in 0..clamped_steps.unsigned_abs() {
            if clamped_steps > 0 {
                scaled *= MAP_ZOOM_STEP_FACTOR;
            } else {
                scaled /= MAP_ZOOM_STEP_FACTOR;
            }
        }
        let next = scaled.clamp(MAP_MIN_ZOOM_PERCENT, MAP_MAX_ZOOM_PERCENT);
        if !next.is_finite() || (next - current).abs() < 1.0e-3 {
            return false;
        }
        self.map.zoom_percent = next;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Cumulative integer tactical map pan steps `[dx, dy]` (`+dx` = pan right / view shifts right,
    /// `+dy` = pan down / view shifts down) consumed incrementally by [`crate::map_movie::Bl2MapDriver`].
    pub const fn map_pan_steps(&self) -> [i32; 2] {
        self.map_pan_steps
    }

    /// Applies an integer pan step `(dx, dy)` (`dx != 0 || dy != 0`) and bumps `revision`.
    pub fn pan_map_steps(&mut self, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return false;
        }
        self.map_pan_steps[0] = self.map_pan_steps[0].saturating_add(dx);
        self.map_pan_steps[1] = self.map_pan_steps[1].saturating_add(dy);
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// True when the tactical map legend (`[Q]`) is toggled open.
    pub const fn map_legend_visible(&self) -> bool {
        self.map_legend_visible
    }

    /// Toggles the tactical map legend (`[Q]`) and bumps `revision`. Returns the new visibility.
    pub fn toggle_map_legend(&mut self) -> bool {
        self.map_legend_visible = !self.map_legend_visible;
        self.revision = self.revision.wrapping_add(1);
        self.map_legend_visible
    }

    /// Read-only snapshot of the Badass Rank tab (`header.nav5`).
    pub fn badass_rank(&self) -> &BadassRankTabView {
        &self.badass_rank
    }

    /// Replaces the Badass Rank tab snapshot, bumping `revision` only when it differs.
    pub fn set_badass_rank(&mut self, view: BadassRankTabView) -> bool {
        if self.badass_rank == view {
            return false;
        }
        self.badass_rank = view;
        if self.badass_rank.challenges.is_empty() {
            self.challenge_selected_index = 0;
        } else if self.challenge_selected_index >= self.badass_rank.challenges.len() {
            self.challenge_selected_index = self.badass_rank.challenges.len() - 1;
        }
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Selected challenge index inside `badass_rank.challenges` (`0` when empty).
    pub const fn challenge_selected_index(&self) -> usize {
        self.challenge_selected_index
    }

    /// Selects challenge entry `index` inside `badass_rank.challenges`. Returns `true` and bumps
    /// `revision` only when selection changed.
    pub fn select_challenge_index(&mut self, index: usize) -> bool {
        let len = self.badass_rank.challenges.len();
        if len == 0 || index >= len || self.challenge_selected_index == index {
            return false;
        }
        self.challenge_selected_index = index;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Moves the Challenges list selection cursor by `delta` (`-1` up, `+1` down), clamping at
    /// list ends. Returns `true` and bumps `revision` only when selection changed.
    pub fn move_challenge_selection(&mut self, delta: isize) -> bool {
        let len = self.badass_rank.challenges.len();
        if len == 0 || delta == 0 {
            return false;
        }
        let next = (self.challenge_selected_index as isize)
            .saturating_add(delta)
            .clamp(0, (len - 1) as isize) as usize;
        self.select_challenge_index(next)
    }

    /// Toggles `badass_rank.bonus_stats_enabled` (`[Q]` on Tab 5) and bumps `revision`.
    /// Returns the new enabled state.
    pub fn toggle_badass_bonus_stats(&mut self) -> bool {
        let next = self.badass_rank.toggle_bonus_stats();
        self.revision = self.revision.wrapping_add(1);
        next
    }

    /// Currently focused sub-panel on the Badass Rank / Challenges (`header.nav5`) screen.
    pub const fn challenges_panel(&self) -> ChallengesSubPanel {
        self.challenges_panel
    }

    /// Switches focused sub-panel on Tab 5 (`"Badass"` vs `"Challenges"`), bumping `revision` only
    /// when changed.
    pub fn set_challenges_panel(&mut self, panel: ChallengesSubPanel) -> bool {
        if self.challenges_panel == panel {
            return false;
        }
        self.challenges_panel = panel;
        self.revision = self.revision.wrapping_add(1);
        true
    }

    /// Toggles focused sub-panel on Tab 5 between `Badass` and `Challenges`, bumping `revision`.
    pub fn toggle_challenges_panel(&mut self) -> ChallengesSubPanel {
        let next = self.challenges_panel.toggled();
        let _ = self.set_challenges_panel(next);
        next
    }

    /// Monotonic revision of tab switches and read-only tab view snapshots.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Combined deterministic revision key incorporating both tab/view updates and `skills.revision()`.
    pub const fn combined_revision(&self) -> (u64, u64) {
        (self.revision, self.skills.revision())
    }
}

// ------------------------------------------------------------------------------------------------ Deterministic Hit-Testing Geometry (UNVERIFIED)

/// Fallback `1280x720` stage hitbox for top-bar `header.nav1..nav5` when live Scaleform clip bounds
/// have not been measured (e.g. headless synthetic SWF mocks; **UNVERIFIED** host coordinates).
pub const fn default_nav_tab_rect(tab: StatusMenuTab) -> [f32; 4] {
    const TAB_LEFT: f32 = 340.0;
    const TAB_TOP: f32 = 28.0;
    const TAB_WIDTH: f32 = 112.0;
    const TAB_GAP: f32 = 8.0;
    const TAB_HEIGHT: f32 = 44.0;
    let x0 = TAB_LEFT + (tab.index() as f32) * (TAB_WIDTH + TAB_GAP);
    [x0, TAB_TOP, x0 + TAB_WIDTH, TAB_TOP + TAB_HEIGHT]
}

/// Hit-tests `1280x720` stage coordinates against [`default_nav_tab_rect`] for all 5 tabs.
pub fn hit_test_default_tab_bar(stage_x: f32, stage_y: f32) -> Option<StatusMenuTab> {
    if !stage_x.is_finite() || !stage_y.is_finite() {
        return None;
    }
    for tab in StatusMenuTab::ALL {
        if point_in_rect(stage_x, stage_y, default_nav_tab_rect(tab)) {
            return Some(tab);
        }
    }
    None
}

/// Movie-space (`1280x720`) rect of the top Phaselock Action Skill plate (`UNVERIFIED` host layout).
pub const fn action_skill_movie_rect() -> [f32; 4] {
    [470.0, 96.0, 770.0, 148.0]
}

/// Movie-space (`1280x720`) rect of skill tree column container `tree_idx` (`0..3`, `UNVERIFIED`).
pub const fn skill_tree_panel_movie_rect(tree_idx: usize) -> [f32; 4] {
    const LEFT: f32 = 420.0;
    const TOP: f32 = 160.0;
    const WIDTH: f32 = 250.0;
    const GAP: f32 = 16.0;
    const HEIGHT: f32 = 474.0;
    let x0 = LEFT + (tree_idx as f32) * (WIDTH + GAP);
    [x0, TOP, x0 + WIDTH, TOP + HEIGHT]
}

/// Movie-space (`1280x720`) rect of the left-side Skill Info Box (`UNVERIFIED` host layout).
pub const fn skill_info_box_movie_rect() -> [f32; 4] {
    [110.0, 160.0, 398.0, 560.0]
}

/// Movie-space (`1280x720`) rect of one skill node cell `(tree_idx, tier, column)` (`UNVERIFIED`).
pub const fn skill_node_movie_rect(tree_idx: usize, tier: usize, column: usize) -> [f32; 4] {
    let panel = skill_tree_panel_movie_rect(tree_idx);
    const PAD_X: f32 = 16.0;
    const HEADER_H: f32 = 42.0;
    const CELL_W: f32 = 66.0;
    const CELL_H: f32 = 58.0;
    const GAP_X: f32 = 10.0;
    const GAP_Y: f32 = 12.0;
    let col = if column > 2 { 2 } else { column };
    let x0 = panel[0] + PAD_X + (col as f32) * (CELL_W + GAP_X);
    let y0 = panel[1] + HEADER_H + (tier as f32) * (CELL_H + GAP_Y);
    [x0, y0, x0 + CELL_W, y0 + CELL_H]
}

/// Projects a movie-space `[x0, y0, x1, y1]` rect through `tilt` into `1280x720` screen AABB space.
pub fn project_movie_rect(tilt: Menu3dTilt, rect: [f32; 4]) -> [f32; 4] {
    tilt.project_rect_f32(ClipBounds {
        x_min: f64::from(rect[0]),
        y_min: f64::from(rect[1]),
        x_max: f64::from(rect[2]),
        y_max: f64::from(rect[3]),
    })
}

/// Inclusive AABB point containment test for `[x0, y0, x1, y1]` rects.
pub fn point_in_rect(x: f32, y: f32, rect: [f32; 4]) -> bool {
    x.is_finite()
        && y.is_finite()
        && x >= rect[0]
        && x <= rect[2]
        && y >= rect[1]
        && y <= rect[3]
}

/// Normalizes physical window pointer coordinates `(px, py)` in `viewport` into `1280x720` stage space.
pub fn viewport_to_stage(px: f32, py: f32, viewport: (u32, u32)) -> Option<(f32, f32)> {
    if viewport.0 == 0 || viewport.1 == 0 || !px.is_finite() || !py.is_finite() {
        return None;
    }
    let sx = px * (crate::inventory_movie::STATUS_MENU_STAGE_WIDTH as f32 / viewport.0 as f32);
    let sy = py * (crate::inventory_movie::STATUS_MENU_STAGE_HEIGHT as f32 / viewport.1 as f32);
    if !sx.is_finite() || !sy.is_finite() {
        return None;
    }
    Some((sx, sy))
}

/// Parses a Class Mod stat row label ending with `" Skill"` (case-insensitive, e.g.
/// `"Suspension Skill"` -> `Some("Suspension")`).
fn parse_class_mod_skill_label(label: &str) -> Option<&str> {
    let trimmed = label.trim();
    const SUFFIX: &str = " skill";
    if trimmed.len() <= SUFFIX.len() {
        return None;
    }
    let split = trimmed.len() - SUFFIX.len();
    if !trimmed.is_char_boundary(split) {
        return None;
    }
    if trimmed[split..].eq_ignore_ascii_case(SUFFIX) {
        let name = trimmed[..split].trim();
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

/// Parses a positive integer bonus rank from a Class Mod stat display string (e.g. `"+2"`) or
/// numeric value (`2.0`).
fn parse_positive_skill_bonus(display: &str, value: f32) -> u8 {
    let cleaned = display.trim().trim_start_matches('+').trim();
    if let Ok(parsed) = cleaned.parse::<u8>() {
        return parsed;
    }
    if value.is_finite() && value >= 1.0 {
        return (value.round() as i64).clamp(1, i64::from(u8::MAX)) as u8;
    }
    0
}

/// Formats a compass heading in degrees (`0..360`) into a short 8-way cardinal abbreviation.
pub fn compass_cardinal(heading_deg: f32) -> &'static str {
    if !heading_deg.is_finite() {
        return "N";
    }
    let deg = heading_deg.rem_euclid(360.0);
    match ((deg + 22.5) / 45.0).floor() as i32 % 8 {
        0 => "N",
        1 => "NE",
        2 => "E",
        3 => "SE",
        4 => "S",
        5 => "SW",
        6 => "W",
        _ => "NW",
    }
}

#[cfg(test)]
mod status_tabs_landmark_tests {
    use super::*;

    #[test]
    fn set_map_landmarks_updates_map_tab_and_deduplicates_revision() {
        let mut tabs = StatusMenuTabState::default();
        let rev0 = tabs.revision();
        let marker = MapLandmarkView {
            label: "Follow Claptrap".to_string(),
            kind: "objective".to_string(),
            position: [120.0, -45.0, 0.0],
        };
        assert!(tabs.set_map_landmarks(vec![marker.clone()]));
        let rev1 = tabs.revision();
        assert!(rev1 > rev0);
        assert_eq!(tabs.map.landmarks.len(), 1);
        assert_eq!(tabs.map.landmarks[0].label, "Follow Claptrap");
        assert_eq!(tabs.map.landmarks[0].kind, "objective");

        // Identical update must not bump revision (zero steady-state churn).
        assert!(!tabs.set_map_landmarks(vec![marker]));
        assert_eq!(tabs.revision(), rev1);
    }

    #[test]
    fn tab_switch_next_prev_and_all_six_class_skill_trees_stay_deterministic() {
        let mut tabs = StatusMenuTabState::default();
        assert_eq!(tabs.active_tab(), StatusMenuTab::Inventory);
        let rev0 = tabs.revision();

        // NextTab / PrevTab step cleanly with wrap-around across all 5 tabs.
        assert!(tabs.apply_tab_switch(StatusMenuTabSwitch::NextTab));
        assert_eq!(tabs.active_tab(), StatusMenuTab::Skills);
        assert!(tabs.apply_tab_switch(StatusMenuTabSwitch::NextTab));
        assert_eq!(tabs.active_tab(), StatusMenuTab::BadassRank);
        assert!(tabs.apply_tab_switch(StatusMenuTabSwitch::NextTab));
        assert_eq!(tabs.active_tab(), StatusMenuTab::MissionLog);
        assert!(tabs.apply_tab_switch(StatusMenuTabSwitch::PrevTab));
        assert_eq!(tabs.active_tab(), StatusMenuTab::BadassRank);
        assert!(tabs.revision() > rev0);

        // Selecting the already-active tab is a zero-churn no-op.
        let rev_same = tabs.revision();
        assert!(!tabs.apply_tab_switch(StatusMenuTabSwitch::Select(StatusMenuTab::BadassRank)));
        assert_eq!(tabs.revision(), rev_same);

        // All 6 Vault Hunter classes construct clean 3-branch synthetic trees with matching names.
        for class in VaultHunterClass::ALL {
            let preview = class.podium_preview();
            let tree = MayaSkillTreeState::new_for_class_fallback(class, 10);
            assert_eq!(tree.action_skill().name, class.action_skill_name());
            assert_eq!(tree.available_points(), 6);
            assert_eq!(tree.branches()[0].name, preview.skill_trees[0]);
            assert_eq!(tree.branches()[1].name, preview.skill_trees[1]);
            assert_eq!(tree.branches()[2].name, preview.skill_trees[2]);
            assert_eq!(tree.tier_points_needed(0, 1), POINTS_PER_TIER);
        }
    }
}
