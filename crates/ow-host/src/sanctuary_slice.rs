//! Owner: lane SL1-SANCTUARY-MISSION-LOOP (`lane/sl1-sanctuary-fire-mission-interactive`).
//! Self-contained interactive Sanctuary Fire Mission lifecycle and firing-range combat controller
//! for `ow-host --play` (Wave 1 building block ready for Wave 2 wiring into `PlayWorld` and
//! `main.rs`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Clean-room host controller built from:
//! - `ow_assets::mission_log::ExtractedMissionDef` (runtime extraction of mission text, rewards,
//!   and objectives from the player's own installed Borderlands 2 packages; zero game prose is
//!   hardcoded in this module, `AGENTS.md` rule 1)
//! - `ow_mission::interactive::PLAYER_INTERACTION_DISTANCE` (`350 uu`)
//! - `crate::inventory_movie::status_tabs::{MissionLogTabView, MissionEntryView, MissionObjectiveView, MapLandmarkView}`
//! - `crate::hud_movie::{MissionTrackerState, MissionTrackerLine}`
//! - `crate::anim::pawns::{WorldPawnSnapshot, PawnRole, PawnPoseState}`
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Every host stand-in rule in this module is **UNVERIFIED** in the running game:
//!   - Default fallback giver/range coordinates and firing-range sphere radius (`260 uu`).
//!   - Giver aim cone cosine threshold (`GIVER_AIM_CONE_COS = 0.88`, ~28.4 deg half-angle).
//!   - Neutral own-words fallback labels used only when no `ExtractedMissionDef` is supplied.
//!   - `require_fire` defaulting to `false` (softlock-safe fallback with fire-bonus tracking).
//!   - Reward loot-drop offset (`60 uu` toward Maya from the mission giver).
//!   - Range target dummy and hostile skirmisher HP, attack interval, damage, range, and strict
//!     combatant cap (`MAX_SANCTUARY_RANGE_COMBATANTS = 16`).
//!   - `WorldPawnSnapshot` class/archetype mapping (`WillowGame.WillowAIPawn`, `PawnRole::Enemy`).

use ow_assets::mission_log::ExtractedMissionDef;
use ow_core::num::{atan2_f64, round_half_even, sqrt_f64, trunc_i64_wrap_i32};
use ow_core::units::Rotator;
use ow_mission::interactive::PLAYER_INTERACTION_DISTANCE;

use crate::anim::pawns::{PawnPoseState, PawnRole, WorldPawnSnapshot};
use crate::frame::{HALF_TURN, normalize_axis, rotator_axes};
use crate::hud_movie::{MissionTrackerLine, MissionTrackerState};
use crate::inventory_movie::status_tabs::{
    MapLandmarkView, MissionEntryView, MissionLogTabView, MissionObjectiveView,
};
use crate::world::PawnActor;

/// Map landmark view consumed by `MapTabView::landmarks` and `Bl2MapDriver` (supports `"eligible"`,
/// `"objective"`, and `"turnin"` frame kinds).
pub type MapLandmark = MapLandmarkView;

/// Object path of Sanctuary's Fire Mission in `Startup.upk` (`GD_Z1_RockPaperGenocide`).
pub const SANCTUARY_FIRE_MISSION_PATH: &str = "GD_Z1_RockPaperGenocide.M_RockPaperGenocide_Fire";

/// Default mission giver name used in aim prompts and map markers (NPC name only; `AGENTS.md` rule 1).
pub const DEFAULT_GIVER_NAME: &str = "Marcus";

/// Neutral own-words fallback title used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_TITLE: &str = "Training Mission";

/// Neutral own-words fallback summary used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_SUMMARY: &str =
    "Complete the weapon dealer's firing-range training exercise.";

/// Neutral own-words fallback description used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_MISSION_DESCRIPTION: &str =
    "Speak with the weapon dealer, enter the firing range, defeat the range target, and report back.";

/// Neutral own-words fallback turn-in description used only when no [`ExtractedMissionDef`] is provided (`UNVERIFIED`).
pub const FALLBACK_TURN_IN_DESCRIPTION: &str =
    "Return to the weapon dealer to turn in the training mission.";

/// Neutral own-words fallback objective 1 label (`UNVERIFIED`).
pub const FALLBACK_GO_TO_RANGE_LABEL: &str = "Enter Firing Range";

/// Neutral own-words fallback objective 2 label (`UNVERIFIED`).
pub const FALLBACK_KILL_TARGET_LABEL: &str = "Defeat Range Target";

/// Interaction range against the mission giver in Unreal units (`ow_mission::interactive::PLAYER_INTERACTION_DISTANCE`).
pub const GIVER_INTERACTION_DISTANCE_UU: f64 = PLAYER_INTERACTION_DISTANCE as f64;

/// Narrow aim-cone cosine threshold (~28.4 deg half-angle) toward the mission giver (`UNVERIFIED` host stand-in).
pub const GIVER_AIM_CONE_COS: f64 = 0.88;

/// Default firing-range trigger sphere radius in Unreal units (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_RADIUS_UU: f64 = 260.0;

/// Default reward loot-drop offset in front of the mission giver in Unreal units (`UNVERIFIED` host stand-in).
pub const REWARD_DROP_FORWARD_OFFSET_UU: f64 = 60.0;

/// Default fallback mission giver position (`[0, 0, 0]`; real `Sanctuary_P` coordinates are supplied
/// by `main.rs` via [`SanctuaryFireMissionState::set_giver_location`]; `UNVERIFIED`).
pub const DEFAULT_GIVER_LOCATION: [f64; 3] = [0.0, 0.0, 0.0];

/// Default fallback firing-range zone center (`UNVERIFIED`; supplied at runtime via
/// [`SanctuaryFireMissionState::set_range_zone`]).
pub const DEFAULT_RANGE_CENTER: [f64; 3] = [600.0, 0.0, 0.0];

/// Strict upper bound on simultaneous Sanctuary firing-range combatants (`UNVERIFIED` host guard).
pub const MAX_SANCTUARY_RANGE_COMBATANTS: usize = 16;

/// Default actor path for the Sanctuary firing-range target dummy (`UNVERIFIED` host stand-in).
pub const RANGE_TARGET_DUMMY_ID: &str = "SanctuarySlice.RangeTargetDummy";

/// Default display name for the Sanctuary firing-range target dummy (`UNVERIFIED` host stand-in).
pub const RANGE_TARGET_DUMMY_NAME: &str = "Range Target Dummy";

/// Default actor path for the optional hostile firing-range skirmisher (`UNVERIFIED` host stand-in).
pub const RANGE_SKIRMISHER_ID: &str = "SanctuarySlice.RangeSkirmisher";

/// Default display name for the optional hostile firing-range skirmisher (`UNVERIFIED` host stand-in).
pub const RANGE_SKIRMISHER_NAME: &str = "Range Skirmisher";

/// Default HP for [`RANGE_TARGET_DUMMY_ID`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_DUMMY_HP: f64 = 120.0;

/// Default HP for [`RANGE_SKIRMISHER_ID`] (`UNVERIFIED` host stand-in).
pub const DEFAULT_RANGE_SKIRMISHER_HP: f64 = 150.0;

/// Default hostile skirmisher attack cadence in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC: f32 = 1.6;

/// Default hostile skirmisher damage per shot (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_DAMAGE: f32 = 18.0;

/// Default hostile skirmisher engagement range in Unreal units (`UNVERIFIED` host stand-in).
pub const DEFAULT_SKIRMISHER_ATTACK_RANGE_UU: f64 = 1400.0;

/// Maximum per-step delta clamped inside [`SanctuaryRangeCombatState::step`] (`UNVERIFIED` host guard).
const MAX_COMBAT_STEP_DT_SEC: f32 = 0.25;

// ------------------------------------------------------------------------------------------------ Geometry & float helpers

fn all_finite_v3(v: [f64; 3]) -> bool {
    v[0].is_finite() && v[1].is_finite() && v[2].is_finite()
}

fn sanitize_v3(v: [f64; 3], fallback: [f64; 3]) -> [f64; 3] {
    if all_finite_v3(v) { v } else { fallback }
}

fn sanitize_positive_f64(v: f64, fallback: f64) -> f64 {
    if v.is_finite() && v > 0.0 { v } else { fallback }
}

fn sanitize_positive_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v > 0.0 { v } else { fallback }
}

fn sanitize_non_negative_f32(v: f32, fallback: f32) -> f32 {
    if v.is_finite() && v >= 0.0 {
        v
    } else {
        fallback
    }
}

fn v3_to_f32(v: [f64; 3]) -> [f32; 3] {
    let f = [v[0] as f32, v[1] as f32, v[2] as f32];
    if f[0].is_finite() && f[1].is_finite() && f[2].is_finite() {
        f
    } else {
        [0.0, 0.0, 0.0]
    }
}

fn distance_v3(a: [f64; 3], b: [f64; 3]) -> Option<f64> {
    if !all_finite_v3(a) || !all_finite_v3(b) {
        return None;
    }
    let dx = b[0] - a[0];
    let dy = b[1] - a[1];
    let dz = b[2] - a[2];
    let sq = dx * dx + dy * dy + dz * dz;
    if !sq.is_finite() {
        return None;
    }
    Some(sqrt_f64(sq))
}

fn yaw_rad_to_rotator(yaw_rad: f32) -> Rotator {
    if !yaw_rad.is_finite() {
        return Rotator::default();
    }
    let units = round_half_even(f64::from(yaw_rad) * (HALF_TURN / std::f64::consts::PI));
    let yaw = normalize_axis(trunc_i64_wrap_i32(units));
    Rotator::new(0, yaw, 0)
}

// ------------------------------------------------------------------------------------------------ Part 1: Mission Lifecycle

/// Discrete lifecycle stages for Sanctuary's interactive Fire Mission vertical slice (`UNVERIFIED`
/// host state machine).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SanctuaryFireMissionStage {
    /// Available from the mission giver (`eligible` map marker, `"Accept Mission"` aim prompt).
    #[default]
    NotStarted,
    /// Accepted; player must enter the firing range zone (`objective` map marker).
    GoToRange,
    /// Player reached the range; defeat the range target (`objective` map marker).
    KillTargetWithFire,
    /// Range target defeated; return to the mission giver (`turnin` map marker, `"Turn In Mission"`).
    ReadyToTurnIn,
    /// Turned in and rewarded.
    Complete,
}

/// Outcome returned by [`SanctuaryFireMissionState::try_interact`] when the player interacts with
/// the mission giver within [`GIVER_INTERACTION_DISTANCE_UU`] and [`GIVER_AIM_CONE_COS`].
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryMissionInteraction {
    pub accepted: bool,
    pub completed: bool,
    pub reward_xp: u32,
    pub reward_credits: u32,
    pub reward_drop_pos: Option<[f64; 3]>,
    pub status_toast: String,
}

/// Interactive Sanctuary Fire Mission state controller (`UNVERIFIED` host stand-in).
///
/// Consumes an optional [`ExtractedMissionDef`] extracted at runtime from the player's installed
/// Borderlands 2 packages, falling back to neutral own-words host labels when absent so zero game
/// prose is hardcoded in tracked code (`AGENTS.md` rule 1).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryFireMissionState {
    definition: Option<ExtractedMissionDef>,
    stage: SanctuaryFireMissionStage,
    giver_name: String,
    giver_location: [f64; 3],
    range_center: [f64; 3],
    range_radius: f64,
    tracked: bool,
    /// When `false` (default), both incendiary and non-elemental kills advance `KillTargetWithFire`
    /// so the player is never softlocked without a fire weapon; fire kills still record
    /// [`Self::fire_bonus_achieved`]. When `true`, only `was_fire == true` kills advance the stage.
    require_fire: bool,
    fire_bonus_achieved: bool,
    player_level: u32,
    player_xp_percent: u8,
    revision: u64,
}

impl Default for SanctuaryFireMissionState {
    fn default() -> Self {
        Self::from_definition(None)
    }
}

impl SanctuaryFireMissionState {
    /// Constructs a new mission controller with explicit world coordinates for the mission giver
    /// and firing range zone.
    pub fn new(
        definition: Option<ExtractedMissionDef>,
        giver_location: [f64; 3],
        range_center: [f64; 3],
        range_radius: f64,
    ) -> Self {
        Self {
            definition,
            stage: SanctuaryFireMissionStage::NotStarted,
            giver_name: DEFAULT_GIVER_NAME.to_string(),
            giver_location: sanitize_v3(giver_location, DEFAULT_GIVER_LOCATION),
            range_center: sanitize_v3(range_center, DEFAULT_RANGE_CENTER),
            range_radius: sanitize_positive_f64(range_radius, DEFAULT_RANGE_RADIUS_UU),
            tracked: true,
            require_fire: false,
            fire_bonus_achieved: false,
            player_level: 8,
            player_xp_percent: 0,
            revision: 1,
        }
    }

    /// Constructs a new mission controller from an optional [`ExtractedMissionDef`] using neutral
    /// fallback coordinates (overridable via [`Self::set_giver_location`] and
    /// [`Self::set_range_zone`]).
    pub fn from_definition(definition: Option<ExtractedMissionDef>) -> Self {
        Self::new(
            definition,
            DEFAULT_GIVER_LOCATION,
            DEFAULT_RANGE_CENTER,
            DEFAULT_RANGE_RADIUS_UU,
        )
    }

    /// Sets the mission giver's world location `[X, Y, Z]` (uu), ignoring non-finite inputs.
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

    /// Sets the firing range trigger zone (`center` uu, positive `radius` uu), ignoring non-finite
    /// or non-positive inputs.
    pub fn set_range_zone(&mut self, center: [f64; 3], radius: f64) -> &mut Self {
        if all_finite_v3(center) && radius.is_finite() && radius > 0.0 {
            if self.range_center != center || self.range_radius != radius {
                self.range_center = center;
                self.range_radius = radius;
                self.bump_revision();
            }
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

    /// Sets whether the mission is currently tracked on the HUD and Mission Log.
    pub fn set_tracked(&mut self, tracked: bool) -> &mut Self {
        if self.tracked != tracked {
            self.tracked = tracked;
            self.bump_revision();
        }
        self
    }

    /// Whether [`Self::on_range_target_killed`] strictly requires an incendiary (`was_fire`) kill.
    pub const fn require_fire(&self) -> bool {
        self.require_fire
    }

    /// Sets whether [`Self::on_range_target_killed`] strictly requires an incendiary (`was_fire`) kill.
    pub fn set_require_fire(&mut self, require_fire: bool) -> &mut Self {
        if self.require_fire != require_fire {
            self.require_fire = require_fire;
            self.bump_revision();
        }
        self
    }

    /// Builder variant of [`Self::set_require_fire`].
    pub fn with_require_fire(mut self, require_fire: bool) -> Self {
        self.set_require_fire(require_fire);
        self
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

    /// Current mission lifecycle stage.
    pub const fn stage(&self) -> SanctuaryFireMissionStage {
        self.stage
    }

    /// Monotonically increasing revision bumped on every state mutation (for 0-render idle UI caching).
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// True if the mission is currently tracked.
    pub const fn tracked(&self) -> bool {
        self.tracked
    }

    /// Mission giver world coordinates `[X, Y, Z]` (uu).
    pub const fn giver_location(&self) -> [f64; 3] {
        self.giver_location
    }

    /// Firing range zone center `[X, Y, Z]` (uu).
    pub const fn range_center(&self) -> [f64; 3] {
        self.range_center
    }

    /// Firing range zone radius (uu).
    pub const fn range_radius(&self) -> f64 {
        self.range_radius
    }

    /// True when the range target kill used incendiary / fire damage.
    pub const fn fire_bonus_achieved(&self) -> bool {
        self.fire_bonus_achieved
    }

    /// Underlying extracted mission definition, when supplied.
    pub fn definition(&self) -> Option<&ExtractedMissionDef> {
        self.definition.as_ref()
    }

    /// Active mission title (from [`ExtractedMissionDef::name`] or [`FALLBACK_MISSION_TITLE`]).
    pub fn mission_title(&self) -> &str {
        self.definition
            .as_ref()
            .map(|d| d.name.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(FALLBACK_MISSION_TITLE)
    }

    /// Mission level (from [`ExtractedMissionDef::level`], fallback `1`).
    pub fn mission_level(&self) -> u32 {
        self.definition
            .as_ref()
            .map(|d| d.level.max(1))
            .unwrap_or(1)
    }

    /// Reward XP granted on turn-in (from [`ExtractedMissionDef::xp`], fallback `0`).
    pub fn reward_xp(&self) -> u32 {
        self.definition.as_ref().map_or(0, |d| d.xp)
    }

    /// Reward credits granted on turn-in (from [`ExtractedMissionDef::credits`], fallback `0`).
    pub fn reward_credits(&self) -> u32 {
        self.definition.as_ref().map_or(0, |d| d.credits)
    }

    fn mission_summary_for_stage(&self) -> &str {
        if self.stage == SanctuaryFireMissionStage::ReadyToTurnIn {
            if let Some(turn_in) = self
                .definition
                .as_ref()
                .and_then(|d| d.turn_in_description.as_deref())
                .filter(|s| !s.is_empty())
            {
                return turn_in;
            }
            if self.definition.is_none() {
                return FALLBACK_TURN_IN_DESCRIPTION;
            }
        }
        if let Some(def) = self.definition.as_ref() {
            if !def.summary.is_empty() {
                return def.summary.as_str();
            }
            if !def.description.is_empty() {
                return def.description.as_str();
            }
        }
        FALLBACK_MISSION_SUMMARY
    }

    fn go_to_range_label(&self) -> &str {
        if let Some(def) = self.definition.as_ref()
            && def.objectives.len() >= 2
        {
            let obj = &def.objectives[0];
            if !obj.progress_message.is_empty() {
                return obj.progress_message.as_str();
            }
            if !obj.name.is_empty() {
                return obj.name.as_str();
            }
        }
        FALLBACK_GO_TO_RANGE_LABEL
    }

    fn kill_target_label(&self) -> &str {
        if let Some(def) = self.definition.as_ref() {
            let candidate = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(obj) = candidate {
                if !obj.progress_message.is_empty() {
                    return obj.progress_message.as_str();
                }
                if !obj.name.is_empty() {
                    return obj.name.as_str();
                }
            }
        }
        FALLBACK_KILL_TARGET_LABEL
    }

    fn kill_target_count(&self) -> u32 {
        if let Some(def) = self.definition.as_ref() {
            let candidate = if def.objectives.len() >= 2 {
                Some(&def.objectives[1])
            } else {
                def.objectives.first()
            };
            if let Some(obj) = candidate {
                return obj.count.max(1);
            }
        }
        1
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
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

    /// Produces a read-only [`MissionLogTabView`] snapshot for `Bl2MissionsDriver` /
    /// `StatusMenuTab::MissionLog`.
    pub fn to_mission_log_view(&self) -> MissionLogTabView {
        if self.stage == SanctuaryFireMissionStage::NotStarted {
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

        let range_done = !matches!(
            self.stage,
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::GoToRange
        );
        let kill_done = matches!(
            self.stage,
            SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
        );
        let completed = self.stage == SanctuaryFireMissionStage::Complete;
        let kill_count = self.kill_target_count();

        let mut objectives = vec![MissionObjectiveView {
            label: self.go_to_range_label().to_string(),
            completed: range_done,
            optional: false,
            progress: Some((u32::from(range_done), 1)),
        }];
        if range_done {
            objectives.push(MissionObjectiveView {
                label: self.kill_target_label().to_string(),
                completed: kill_done,
                optional: false,
                progress: Some((if kill_done { kill_count } else { 0 }, kill_count)),
            });
        }
        if matches!(
            self.stage,
            SanctuaryFireMissionStage::ReadyToTurnIn | SanctuaryFireMissionStage::Complete
        ) {
            objectives.push(MissionObjectiveView {
                label: format!("Turn In to {}", self.giver_name),
                completed,
                optional: false,
                progress: Some((u32::from(completed), 1)),
            });
        }

        let title = self.mission_title().to_string();
        let level = self.mission_level();

        MissionLogTabView {
            active_mission_title: title.clone(),
            active_mission_summary: self.mission_summary_for_stage().to_string(),
            active_mission_level: level,
            active_mission_reward_xp: self.reward_xp(),
            active_mission_reward_credits: self.reward_credits(),
            objectives,
            tracked_missions: vec![MissionEntryView {
                title,
                level,
                completed,
                tracked: self.tracked && !completed,
            }],
            player_level: self.player_level,
            xp_percent: self.player_xp_percent,
        }
    }

    /// Produces the top-right HUD mission tracker state for `Bl2HudDriver` while the mission is
    /// active (`GoToRange`, `KillTargetWithFire`, or `ReadyToTurnIn`) and tracked.
    pub fn to_hud_tracker(&self) -> Option<MissionTrackerState> {
        if !self.tracked {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::Complete => None,
            SanctuaryFireMissionStage::GoToRange => Some(MissionTrackerState::new(
                self.mission_title(),
                vec![MissionTrackerLine::new(self.go_to_range_label(), false, false)],
            )),
            SanctuaryFireMissionStage::KillTargetWithFire => {
                let mut lines = vec![
                    MissionTrackerLine::new(self.go_to_range_label(), true, false),
                    MissionTrackerLine::new(self.kill_target_label(), false, false),
                ];
                if !self.require_fire {
                    lines.push(MissionTrackerLine::new(
                        "Bonus: Use incendiary damage",
                        false,
                        true,
                    ));
                }
                Some(MissionTrackerState::new(self.mission_title(), lines))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                let mut state = MissionTrackerState::new(
                    self.mission_title(),
                    vec![
                        MissionTrackerLine::new(self.go_to_range_label(), true, false),
                        MissionTrackerLine::new(self.kill_target_label(), true, false),
                    ],
                );
                state.turn_in = true;
                Some(state)
            }
        }
    }

    /// Produces dynamic tactical-map landmarks for `Bl2MapDriver` / `MapTabView`:
    /// - `NotStarted` -> `"eligible"` at the mission giver
    /// - `GoToRange` / `KillTargetWithFire` -> `"objective"` at the firing range
    /// - `ReadyToTurnIn` -> `"turnin"` at the mission giver
    /// - `Complete` -> empty
    pub fn map_landmarks(&self) -> Vec<MapLandmark> {
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => vec![MapLandmarkView {
                label: self.giver_name.clone(),
                kind: "eligible".to_string(),
                position: v3_to_f32(self.giver_location),
            }],
            SanctuaryFireMissionStage::GoToRange => vec![MapLandmarkView {
                label: self.go_to_range_label().to_string(),
                kind: "objective".to_string(),
                position: v3_to_f32(self.range_center),
            }],
            SanctuaryFireMissionStage::KillTargetWithFire => vec![MapLandmarkView {
                label: self.kill_target_label().to_string(),
                kind: "objective".to_string(),
                position: v3_to_f32(self.range_center),
            }],
            SanctuaryFireMissionStage::ReadyToTurnIn => vec![MapLandmarkView {
                label: self.giver_name.clone(),
                kind: "turnin".to_string(),
                position: v3_to_f32(self.giver_location),
            }],
            SanctuaryFireMissionStage::Complete => Vec::new(),
        }
    }

    /// Returns the contextual interaction prompt when Maya is within [`GIVER_INTERACTION_DISTANCE_UU`]
    /// (`350 uu`) and aiming within [`GIVER_AIM_CONE_COS`] of the mission giver.
    pub fn aim_prompt(&self, eye: [f64; 3], rot: Rotator) -> Option<String> {
        if self.stage == SanctuaryFireMissionStage::Complete {
            return None;
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => Some("Accept Mission".to_string()),
            SanctuaryFireMissionStage::GoToRange
            | SanctuaryFireMissionStage::KillTargetWithFire => {
                Some(format!("Talk to {}", self.giver_name))
            }
            SanctuaryFireMissionStage::ReadyToTurnIn => Some("Turn In Mission".to_string()),
            SanctuaryFireMissionStage::Complete => None,
        }
    }

    /// Attempts to interact with the mission giver (`NotStarted -> GoToRange` accept,
    /// `ReadyToTurnIn -> Complete` turn-in with rewards, or active reminder toast while in progress).
    pub fn try_interact(
        &mut self,
        eye: [f64; 3],
        rot: Rotator,
    ) -> Option<SanctuaryMissionInteraction> {
        if self.stage == SanctuaryFireMissionStage::Complete {
            return None;
        }
        if !self.is_aiming_at_giver(eye, rot) {
            return None;
        }
        match self.stage {
            SanctuaryFireMissionStage::NotStarted => {
                self.stage = SanctuaryFireMissionStage::GoToRange;
                self.fire_bonus_achieved = false;
                self.bump_revision();
                Some(SanctuaryMissionInteraction {
                    accepted: true,
                    completed: false,
                    reward_xp: 0,
                    reward_credits: 0,
                    reward_drop_pos: None,
                    status_toast: format!("Mission Accepted: {}", self.mission_title()),
                })
            }
            SanctuaryFireMissionStage::GoToRange => Some(SanctuaryMissionInteraction {
                accepted: false,
                completed: false,
                reward_xp: 0,
                reward_credits: 0,
                reward_drop_pos: None,
                status_toast: format!("Objective: {}", self.go_to_range_label()),
            }),
            SanctuaryFireMissionStage::KillTargetWithFire => Some(SanctuaryMissionInteraction {
                accepted: false,
                completed: false,
                reward_xp: 0,
                reward_credits: 0,
                reward_drop_pos: None,
                status_toast: format!("Objective: {}", self.kill_target_label()),
            }),
            SanctuaryFireMissionStage::ReadyToTurnIn => {
                self.stage = SanctuaryFireMissionStage::Complete;
                self.bump_revision();
                let reward_xp = self.reward_xp();
                let reward_credits = self.reward_credits();
                let drop_pos = self.compute_reward_drop_pos(eye);
                let bonus_note = if self.fire_bonus_achieved {
                    " [Incendiary Bonus]"
                } else {
                    ""
                };
                let status_toast = if reward_credits > 0 {
                    format!(
                        "Mission Complete: {} (+{} XP, +${}){}",
                        self.mission_title(),
                        reward_xp,
                        reward_credits,
                        bonus_note
                    )
                } else {
                    format!(
                        "Mission Complete: {} (+{} XP){}",
                        self.mission_title(),
                        reward_xp,
                        bonus_note
                    )
                };
                Some(SanctuaryMissionInteraction {
                    accepted: false,
                    completed: true,
                    reward_xp,
                    reward_credits,
                    reward_drop_pos: Some(drop_pos),
                    status_toast,
                })
            }
            SanctuaryFireMissionStage::Complete => None,
        }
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

    /// Updates player position and advances `GoToRange -> KillTargetWithFire` once Maya enters the
    /// firing range trigger zone. Returns `true` if the stage advanced.
    pub fn on_player_position(&mut self, loc: [f64; 3]) -> bool {
        if self.stage != SanctuaryFireMissionStage::GoToRange {
            return false;
        }
        let Some(dist) = distance_v3(loc, self.range_center) else {
            return false;
        };
        if dist <= self.range_radius {
            self.stage = SanctuaryFireMissionStage::KillTargetWithFire;
            self.bump_revision();
            true
        } else {
            false
        }
    }

    /// Records a firing-range target kill and advances `KillTargetWithFire -> ReadyToTurnIn`.
    ///
    /// When [`Self::require_fire`] is `false` (default), both incendiary and non-elemental kills
    /// advance the mission so Maya is never softlocked without a fire weapon, while `was_fire`
    /// records [`Self::fire_bonus_achieved`]. When `require_fire` is `true`, non-fire kills return
    /// `false` without advancing.
    pub fn on_range_target_killed(&mut self, was_fire: bool) -> bool {
        if self.stage != SanctuaryFireMissionStage::KillTargetWithFire {
            return false;
        }
        if self.require_fire && !was_fire {
            return false;
        }
        self.fire_bonus_achieved = was_fire;
        self.stage = SanctuaryFireMissionStage::ReadyToTurnIn;
        self.bump_revision();
        true
    }

    /// Directly forces a stage transition for scripted `--play-script` verification.
    pub fn force_stage(&mut self, stage: SanctuaryFireMissionStage) {
        if self.stage != stage {
            self.stage = stage;
            if matches!(
                stage,
                SanctuaryFireMissionStage::NotStarted
                    | SanctuaryFireMissionStage::GoToRange
                    | SanctuaryFireMissionStage::KillTargetWithFire
            ) {
                self.fire_bonus_achieved = false;
            }
            self.bump_revision();
        }
    }
}

// ------------------------------------------------------------------------------------------------ Part 2: Range Combatants

/// One hostile attack emitted by an alive hostile [`SanctuaryRangeCombatant`] during
/// [`SanctuaryRangeCombatState::step`] for Wave 2 routing into `HostPlayDownRuntime`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeHostileAttack {
    pub source_id: String,
    pub source_name: String,
    pub damage: f32,
}

/// Kill event returned by [`SanctuaryRangeCombatState::apply_damage_by_path`] when a combatant's
/// HP crosses `<= 0.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct RangeKillEvent {
    pub path: String,
    pub name: String,
    pub location: [f64; 3],
    pub was_fire: bool,
    pub spawn_loot_drop: bool,
}

/// One interactive firing-range combatant (`RangeTargetDummy` or hostile `RangeSkirmisher`;
/// `UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct SanctuaryRangeCombatant {
    pub id: String,
    pub name: String,
    pub location: [f64; 3],
    pub yaw_rad: f32,
    pub hp: f64,
    pub max_hp: f64,
    pub alive: bool,
    pub hostile: bool,
    pub attack_cooldown_sec: f32,
    pub attack_interval_sec: f32,
    pub attack_damage: f32,
    pub attack_range_uu: f64,
    pub loot_dropped: bool,
}

impl SanctuaryRangeCombatant {
    /// Creates a non-hostile firing-range target dummy at `location` (`UNVERIFIED` host defaults).
    pub fn new_target_dummy(location: [f64; 3]) -> Self {
        Self {
            id: RANGE_TARGET_DUMMY_ID.to_string(),
            name: RANGE_TARGET_DUMMY_NAME.to_string(),
            location: sanitize_v3(location, DEFAULT_RANGE_CENTER),
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_DUMMY_HP,
            max_hp: DEFAULT_RANGE_DUMMY_HP,
            alive: true,
            hostile: false,
            attack_cooldown_sec: 0.0,
            attack_interval_sec: 0.0,
            attack_damage: 0.0,
            attack_range_uu: 0.0,
            loot_dropped: false,
        }
    }

    /// Creates a hostile firing-range skirmisher at `location` (`UNVERIFIED` host defaults).
    pub fn new_hostile_skirmisher(location: [f64; 3]) -> Self {
        Self {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: sanitize_v3(location, DEFAULT_RANGE_CENTER),
            yaw_rad: 0.0,
            hp: DEFAULT_RANGE_SKIRMISHER_HP,
            max_hp: DEFAULT_RANGE_SKIRMISHER_HP,
            alive: true,
            hostile: true,
            attack_cooldown_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_interval_sec: DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            attack_damage: DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            attack_range_uu: DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            loot_dropped: false,
        }
    }

    /// Sanitizes every numeric field in place so non-finite or out-of-range values never poison
    /// rendering, hit detection, or damage loops.
    pub fn sanitized(mut self) -> Self {
        self.location = sanitize_v3(self.location, DEFAULT_RANGE_CENTER);
        self.yaw_rad = if self.yaw_rad.is_finite() {
            self.yaw_rad
        } else {
            0.0
        };
        let fallback_hp = if self.hostile {
            DEFAULT_RANGE_SKIRMISHER_HP
        } else {
            DEFAULT_RANGE_DUMMY_HP
        };
        self.max_hp = sanitize_positive_f64(self.max_hp, fallback_hp);
        self.hp = if self.hp.is_finite() {
            self.hp.clamp(0.0, self.max_hp)
        } else if self.alive {
            self.max_hp
        } else {
            0.0
        };
        if !self.alive || self.hp <= 0.0 {
            self.alive = false;
            self.hp = 0.0;
        }
        if self.hostile {
            self.attack_interval_sec = sanitize_positive_f32(
                self.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            self.attack_cooldown_sec = sanitize_non_negative_f32(
                self.attack_cooldown_sec,
                self.attack_interval_sec,
            );
            self.attack_damage = sanitize_positive_f32(
                self.attack_damage,
                DEFAULT_SKIRMISHER_ATTACK_DAMAGE,
            );
            self.attack_range_uu = sanitize_positive_f64(
                self.attack_range_uu,
                DEFAULT_SKIRMISHER_ATTACK_RANGE_UU,
            );
        } else {
            self.attack_interval_sec = 0.0;
            self.attack_cooldown_sec = 0.0;
            self.attack_damage = 0.0;
            self.attack_range_uu = 0.0;
        }
        self
    }

    /// Remaining health fraction in `0.0..=1.0` (`0.0` when dead or invalid).
    pub fn health_fraction(&self) -> f32 {
        if !self.alive || !self.hp.is_finite() || !self.max_hp.is_finite() || self.max_hp <= 0.0 {
            return 0.0;
        }
        (self.hp / self.max_hp).clamp(0.0, 1.0) as f32
    }

    /// Emits a [`WorldPawnSnapshot`] (`PawnRole::Enemy`, `PawnPoseState::Alive` or `Dead`) suitable
    /// for `PawnLayer` rendering and `HostTargetRegistry` hit registration.
    pub fn to_pawn_snapshot(&self) -> WorldPawnSnapshot {
        let archetype = if self.hostile {
            Some("SanctuarySlice.Archetype_RangeSkirmisher".to_string())
        } else {
            Some("SanctuarySlice.Archetype_RangeTargetDummy".to_string())
        };
        let actor = PawnActor {
            path: self.id.clone(),
            class: "WillowGame.WillowAIPawn".to_string(),
            archetype,
            location: v3_to_f32(self.location),
            rotation: yaw_rad_to_rotator(self.yaw_rad),
        };
        WorldPawnSnapshot::from_actor(actor)
            .with_role(PawnRole::Enemy)
            .with_pose_state(if self.alive {
                PawnPoseState::Alive
            } else {
                PawnPoseState::Dead
            })
            .with_visible(self.alive)
    }
}

/// Manages interactive Sanctuary firing-range targets and optional hostile skirmishers (`UNVERIFIED`
/// host stand-in).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SanctuaryRangeCombatState {
    combatants: Vec<SanctuaryRangeCombatant>,
    revision: u64,
}

impl SanctuaryRangeCombatState {
    /// Creates a new combat state populated with the default [`RANGE_TARGET_DUMMY_ID`] at
    /// `range_target_loc`.
    pub fn new(range_target_loc: [f64; 3]) -> Self {
        let mut state = Self {
            combatants: Vec::new(),
            revision: 1,
        };
        state.spawn_target_dummy(range_target_loc);
        state
    }

    /// Creates an empty combat state with no initial combatants.
    pub fn empty() -> Self {
        Self {
            combatants: Vec::new(),
            revision: 1,
        }
    }

    /// All currently tracked combatants (alive and dead).
    pub fn combatants(&self) -> &[SanctuaryRangeCombatant] {
        &self.combatants
    }

    /// Monotonically increasing revision bumped on combatant spawn/damage/kill.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Spawns (or respawns if already present by `id`) a sanitized combatant, enforcing
    /// [`MAX_SANCTUARY_RANGE_COMBATANTS`]. Returns `false` if `id` is empty or the cap is reached
    /// for a new combatant.
    pub fn spawn_combatant(&mut self, combatant: SanctuaryRangeCombatant) -> bool {
        if combatant.id.trim().is_empty() {
            return false;
        }
        let clean = combatant.sanitized();
        if let Some(existing) = self.combatants.iter_mut().find(|c| c.id == clean.id) {
            *existing = clean;
            self.bump_revision();
            return true;
        }
        if self.combatants.len() >= MAX_SANCTUARY_RANGE_COMBATANTS {
            return false;
        }
        self.combatants.push(clean);
        self.bump_revision();
        true
    }

    /// Spawns or resets [`RANGE_TARGET_DUMMY_ID`] at `location`.
    pub fn spawn_target_dummy(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_target_dummy(location))
    }

    /// Spawns or resets the hostile [`RANGE_SKIRMISHER_ID`] at `location`.
    pub fn spawn_hostile_skirmisher(&mut self, location: [f64; 3]) -> bool {
        self.spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(location))
    }

    /// Convenience Wave 2 hook: when `stage` enters [`SanctuaryFireMissionStage::KillTargetWithFire`],
    /// ensures [`RANGE_TARGET_DUMMY_ID`] is alive at `target_loc` and optionally spawns
    /// [`RANGE_SKIRMISHER_ID`] at `skirmisher_loc`.
    pub fn on_mission_stage_changed(
        &mut self,
        stage: SanctuaryFireMissionStage,
        target_loc: [f64; 3],
        skirmisher_loc: Option<[f64; 3]>,
    ) {
        if stage == SanctuaryFireMissionStage::KillTargetWithFire {
            let dummy_alive = self
                .combatants
                .iter()
                .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
            if !dummy_alive {
                self.spawn_target_dummy(target_loc);
            }
            if let Some(loc) = skirmisher_loc {
                let skirmisher_alive = self
                    .combatants
                    .iter()
                    .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive);
                if !skirmisher_alive {
                    self.spawn_hostile_skirmisher(loc);
                }
            }
        }
    }

    /// Steps hostile combatant orientation and attack cadence by `dt` seconds.
    ///
    /// - Non-finite or non-positive `dt`, or non-finite `player_loc`, are ignored safely.
    /// - Alive hostile combatants face `player_loc` and tick `attack_cooldown_sec` while
    ///   `player_alive` and within `attack_range_uu`, emitting finite positive
    ///   [`RangeHostileAttack`] events.
    pub fn step(
        &mut self,
        dt: f32,
        player_loc: [f64; 3],
        player_alive: bool,
    ) -> Vec<RangeHostileAttack> {
        if !dt.is_finite() || dt <= 0.0 || !all_finite_v3(player_loc) {
            return Vec::new();
        }
        let step_dt = dt.min(MAX_COMBAT_STEP_DT_SEC);
        let mut attacks = Vec::new();

        for c in &mut self.combatants {
            if !c.alive || !c.hostile || !all_finite_v3(c.location) {
                continue;
            }
            let dx = player_loc[0] - c.location[0];
            let dy = player_loc[1] - c.location[1];
            let horiz_sq = dx * dx + dy * dy;
            if horiz_sq.is_finite() && horiz_sq > 1.0e-8 {
                let yaw = atan2_f64(dy, dx) as f32;
                if yaw.is_finite() {
                    c.yaw_rad = yaw;
                }
            }

            if !player_alive {
                continue;
            }

            let Some(dist) = distance_v3(c.location, player_loc) else {
                continue;
            };
            let range = sanitize_positive_f64(c.attack_range_uu, 0.0);
            if dist > range {
                continue;
            }

            let interval = sanitize_positive_f32(
                c.attack_interval_sec,
                DEFAULT_SKIRMISHER_ATTACK_INTERVAL_SEC,
            );
            if !c.attack_cooldown_sec.is_finite() {
                c.attack_cooldown_sec = interval;
            }
            c.attack_cooldown_sec -= step_dt;
            if c.attack_cooldown_sec <= 0.0 {
                c.attack_cooldown_sec = interval;
                if c.attack_damage.is_finite() && c.attack_damage > 0.0 {
                    attacks.push(RangeHostileAttack {
                        source_id: c.id.clone(),
                        source_name: c.name.clone(),
                        damage: c.attack_damage,
                    });
                }
            }
        }

        attacks
    }

    /// Applies positive finite `damage` to an alive combatant matching `path` (`id`).
    ///
    /// Returns `Some(RangeKillEvent)` when HP crosses `<= 0.0` (setting `spawn_loot_drop = true`
    /// once per life and marking `loot_dropped = true`).
    pub fn apply_damage_by_path(
        &mut self,
        path: &str,
        damage: f64,
        was_fire: bool,
    ) -> Option<RangeKillEvent> {
        if !damage.is_finite() || damage <= 0.0 {
            return None;
        }
        let target = self
            .combatants
            .iter_mut()
            .find(|c| c.alive && c.id == path)?;
        if !target.hp.is_finite() {
            target.hp = sanitize_positive_f64(target.max_hp, DEFAULT_RANGE_DUMMY_HP);
        }
        target.hp = (target.hp - damage).max(0.0);
        let kill_event = if target.hp <= 0.0 {
            target.alive = false;
            let spawn_loot_drop = !target.loot_dropped;
            target.loot_dropped = true;
            Some(RangeKillEvent {
                path: target.id.clone(),
                name: target.name.clone(),
                location: target.location,
                was_fire,
                spawn_loot_drop,
            })
        } else {
            None
        };
        self.bump_revision();
        kill_event
    }

    /// Emits [`WorldPawnSnapshot`]s for every tracked combatant (`PawnRole::Enemy`,
    /// `PawnPoseState::Alive` / `Dead`) so `PawnLayer` and `HostTargetRegistry` can render and hit
    /// them cleanly in 3D.
    pub fn to_pawn_snapshots(&self) -> Vec<WorldPawnSnapshot> {
        self.combatants
            .iter()
            .map(SanctuaryRangeCombatant::to_pawn_snapshot)
            .collect()
    }

    /// Emits `(path, hp, max_hp)` rows matching `HostTargetRegistry::sync_from_vm_snapshots` and
    /// HUD enemy health-bar readouts.
    pub fn pawn_health_table(&self) -> Vec<(String, f32, f32)> {
        self.combatants
            .iter()
            .map(|c| {
                let raw_max = sanitize_positive_f64(c.max_hp, 1.0) as f32;
                let max_hp = if raw_max.is_finite() && raw_max > 0.0 {
                    raw_max
                } else {
                    1.0
                };
                let hp = if c.alive && c.hp.is_finite() {
                    (c.hp.clamp(0.0, f64::from(max_hp))) as f32
                } else {
                    0.0
                };
                (c.id.clone(), hp, max_hp)
            })
            .collect()
    }
}

// ------------------------------------------------------------------------------------------------ Unit tests

#[cfg(test)]
mod tests {
    use super::*;
    use ow_assets::mission_log::ExtractedObjectiveDef;

    fn synthetic_mission_def() -> ExtractedMissionDef {
        ExtractedMissionDef {
            id: "SynthGroup.M_RangeDrill".to_string(),
            name: "Synthetic Range Drill".to_string(),
            summary: "Verify target calibration at the courtyard range.".to_string(),
            description: "Speak with the range officer, enter the lane, and clear the dummy."
                .to_string(),
            turn_in_description: Some("Report back to the range officer for payout.".to_string()),
            teaser: Some("Range drill open.".to_string()),
            level: 8,
            xp: 395,
            credits: 120,
            objectives: vec![
                ExtractedObjectiveDef {
                    name: "ObjGoRange".to_string(),
                    progress_message: "Step into calibration lane".to_string(),
                    count: 1,
                    optional: false,
                },
                ExtractedObjectiveDef {
                    name: "ObjHitDummy".to_string(),
                    progress_message: "Destroy range dummy".to_string(),
                    count: 1,
                    optional: false,
                },
            ],
        }
    }

    #[test]
    fn full_mission_lifecycle_views_landmarks_prompts_and_rewards() {
        let giver = [1000.0, 2000.0, 100.0];
        let range = [1800.0, 2000.0, 100.0];
        let mut mission = SanctuaryFireMissionState::new(Some(synthetic_mission_def()), giver, range, 200.0);
        mission.set_player_progression(8, 45);
        let rev0 = mission.revision();

        // 1. NotStarted: hidden from active Mission Log & HUD tracker; Marcus shows eligible landmark.
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::NotStarted);
        let log0 = mission.to_mission_log_view();
        assert!(log0.tracked_missions.is_empty());
        assert_eq!(log0.player_level, 8);
        assert_eq!(log0.xp_percent, 45);
        assert!(mission.to_hud_tracker().is_none());
        let lm0 = mission.map_landmarks();
        assert_eq!(lm0.len(), 1);
        assert_eq!(lm0[0].kind, "eligible");
        assert_eq!(lm0[0].position, [1000.0, 2000.0, 100.0]);

        // Aim checks: out of range (> 350 uu) returns None.
        let far_eye = [600.0, 2000.0, 100.0]; // 400 uu away along -X
        assert_eq!(mission.aim_prompt(far_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(far_eye, Rotator::default()), None);

        // Aim checks: in range (200 uu away) but looking 180 deg away returns None.
        let near_eye = [800.0, 2000.0, 100.0]; // +X points directly at giver
        let away_rot = Rotator::new(0, 32768, 0);
        assert_eq!(mission.aim_prompt(near_eye, away_rot), None);
        assert_eq!(mission.try_interact(near_eye, away_rot), None);

        // Aim checks: in range and facing +X (toward giver) shows "Accept Mission".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Accept Mission")
        );

        // 2. Accept: NotStarted -> GoToRange.
        let accept = mission
            .try_interact(near_eye, Rotator::default())
            .expect("accept interaction must succeed");
        assert!(accept.accepted);
        assert!(!accept.completed);
        assert_eq!(accept.reward_xp, 0);
        assert_eq!(accept.reward_credits, 0);
        assert!(accept.reward_drop_pos.is_none());
        assert!(accept.status_toast.contains("Synthetic Range Drill"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::GoToRange);
        assert!(mission.revision() > rev0);

        // Active prompt at Marcus during GoToRange is "Talk to Marcus".
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Talk to Marcus")
        );
        let reminder = mission
            .try_interact(near_eye, Rotator::default())
            .expect("talking mid-mission returns reminder");
        assert!(!reminder.accepted && !reminder.completed);

        // HUD tracker & Map landmark during GoToRange.
        let hud1 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud1.mission, "Synthetic Range Drill");
        assert!(!hud1.turn_in);
        assert_eq!(hud1.lines.len(), 1);
        assert_eq!(hud1.lines[0].text, "Step into calibration lane");
        assert!(!hud1.lines[0].complete);

        let lm1 = mission.map_landmarks();
        assert_eq!(lm1.len(), 1);
        assert_eq!(lm1[0].kind, "objective");
        assert_eq!(lm1[0].position, [1800.0, 2000.0, 100.0]);

        // 3. Enter range zone: outside does not advance; inside transitions GoToRange -> KillTargetWithFire.
        assert!(!mission.on_player_position([1500.0, 2000.0, 100.0]));
        assert!(!mission.on_player_position([f64::NAN, 2000.0, 100.0]));
        let rev1 = mission.revision();
        assert!(mission.on_player_position([1700.0, 2000.0, 100.0]));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.revision() > rev1);

        let hud2 = mission.to_hud_tracker().expect("HUD tracker active");
        assert_eq!(hud2.lines.len(), 3); // GoToRange done + KillTarget + optional fire bonus hint
        assert!(hud2.lines[0].complete);
        assert!(!hud2.lines[1].complete);
        assert!(hud2.lines[2].optional);

        // 4. Kill target with fire: KillTargetWithFire -> ReadyToTurnIn.
        let rev2 = mission.revision();
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());
        assert!(mission.revision() > rev2);

        let hud3 = mission.to_hud_tracker().expect("HUD tracker turn-in");
        assert!(hud3.turn_in);
        assert!(hud3.lines.iter().all(|l| l.complete));

        let lm3 = mission.map_landmarks();
        assert_eq!(lm3.len(), 1);
        assert_eq!(lm3[0].kind, "turnin");
        assert_eq!(lm3[0].position, [1000.0, 2000.0, 100.0]);

        let log3 = mission.to_mission_log_view();
        assert_eq!(
            log3.active_mission_summary,
            "Report back to the range officer for payout."
        );
        assert_eq!(log3.tracked_missions.len(), 1);
        assert!(!log3.tracked_missions[0].completed);
        assert!(log3.tracked_missions[0].tracked);
        assert_eq!(log3.active_mission_reward_xp, 395);
        assert_eq!(log3.active_mission_reward_credits, 120);

        // 5. Turn in at Marcus: ReadyToTurnIn -> Complete with XP, credits, and reward drop pos.
        assert_eq!(
            mission.aim_prompt(near_eye, Rotator::default()).as_deref(),
            Some("Turn In Mission")
        );
        let rev3 = mission.revision();
        let turn_in = mission
            .try_interact(near_eye, Rotator::default())
            .expect("turn-in must succeed");
        assert!(!turn_in.accepted);
        assert!(turn_in.completed);
        assert_eq!(turn_in.reward_xp, 395);
        assert_eq!(turn_in.reward_credits, 120);
        let drop_pos = turn_in.reward_drop_pos.expect("reward drop pos must exist");
        assert!(all_finite_v3(drop_pos));
        assert!(drop_pos[0] < giver[0] && drop_pos[0] > near_eye[0]);
        assert!(turn_in.status_toast.contains("+395 XP"));
        assert!(turn_in.status_toast.contains("+$120"));
        assert!(turn_in.status_toast.contains("[Incendiary Bonus]"));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::Complete);
        assert!(mission.revision() > rev3);

        // 6. Complete: no prompt, no interact, no HUD tracker, no map landmarks, completed Mission Log entry.
        assert_eq!(mission.aim_prompt(near_eye, Rotator::default()), None);
        assert_eq!(mission.try_interact(near_eye, Rotator::default()), None);
        assert!(mission.to_hud_tracker().is_none());
        assert!(mission.map_landmarks().is_empty());
        let log4 = mission.to_mission_log_view();
        assert_eq!(log4.tracked_missions.len(), 1);
        assert!(log4.tracked_missions[0].completed);
        assert!(!log4.tracked_missions[0].tracked);
    }

    #[test]
    fn fallback_labels_and_require_fire_gating_and_force_stage() {
        let mut mission = SanctuaryFireMissionState::from_definition(None)
            .with_giver_location([100.0, 0.0, 0.0])
            .with_range_zone([400.0, 0.0, 0.0], 150.0);
        assert_eq!(mission.mission_title(), FALLBACK_MISSION_TITLE);
        assert_eq!(mission.mission_level(), 1);
        assert_eq!(mission.reward_xp(), 0);
        assert!(!mission.require_fire);

        // Default require_fire = false allows non-elemental kills so Maya cannot softlock.
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(!mission.fire_bonus_achieved());

        // When require_fire = true, non-fire kills do not advance; fire kills do.
        mission.set_require_fire(true);
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.on_range_target_killed(false));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert_eq!(mission.stage(), SanctuaryFireMissionStage::ReadyToTurnIn);
        assert!(mission.fire_bonus_achieved());

        // Untracking hides the HUD tracker without losing stage.
        mission.set_tracked(false);
        assert!(mission.to_hud_tracker().is_none());
        mission.set_tracked(true);
        assert!(mission.to_hud_tracker().is_some());
    }

    #[test]
    fn range_combatants_damage_kill_loot_drop_and_pawn_snapshots() {
        let target_loc = [1850.0, 2050.0, 100.0];
        let mut combat = SanctuaryRangeCombatState::new(target_loc);
        assert_eq!(combat.combatants().len(), 1);
        assert_eq!(combat.combatants()[0].id, RANGE_TARGET_DUMMY_ID);
        assert_eq!(combat.combatants()[0].health_fraction(), 1.0);

        let snaps0 = combat.to_pawn_snapshots();
        assert_eq!(snaps0.len(), 1);
        assert_eq!(snaps0[0].actor.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(snaps0[0].role, PawnRole::Enemy);
        assert_eq!(snaps0[0].pose_state, PawnPoseState::Alive);
        assert_eq!(snaps0[0].visible, Some(true));

        // Partial damage lowers HP without killing.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, false).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);
        assert!(combat.combatants()[0].alive);

        // Non-finite / non-positive damage ignored safely.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, f64::NAN, true).is_none());
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, -25.0, true).is_none());
        assert!((combat.combatants()[0].hp - 70.0).abs() < 1.0e-6);

        // Lethal fire damage kills dummy and emits loot-drop event once.
        let kill = combat
            .apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 90.0, true)
            .expect("lethal damage must emit RangeKillEvent");
        assert_eq!(kill.path, RANGE_TARGET_DUMMY_ID);
        assert_eq!(kill.name, RANGE_TARGET_DUMMY_NAME);
        assert_eq!(kill.location, target_loc);
        assert!(kill.was_fire);
        assert!(kill.spawn_loot_drop);
        assert!(!combat.combatants()[0].alive);
        assert_eq!(combat.combatants()[0].health_fraction(), 0.0);

        // Further damage on dead combatant produces no duplicate kill.
        assert!(combat.apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 50.0, true).is_none());

        // Snapshot updates cleanly to Dead and hidden.
        let snaps1 = combat.to_pawn_snapshots();
        assert_eq!(snaps1[0].pose_state, PawnPoseState::Dead);
        assert_eq!(snaps1[0].visible, Some(false));
        let health_tbl = combat.pawn_health_table();
        assert_eq!(health_tbl[0].0, RANGE_TARGET_DUMMY_ID);
        assert_eq!(health_tbl[0].1, 0.0);
        assert_eq!(health_tbl[0].2, DEFAULT_RANGE_DUMMY_HP as f32);
    }

    #[test]
    fn hostile_skirmisher_cadence_facing_suppression_cap_and_nan_sanitization() {
        let mut combat = SanctuaryRangeCombatState::empty();
        // Inject dirty NaN/Inf combatant fields and verify sanitization.
        assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
            id: RANGE_SKIRMISHER_ID.to_string(),
            name: RANGE_SKIRMISHER_NAME.to_string(),
            location: [f64::NAN, f64::INFINITY, 0.0],
            yaw_rad: f32::NAN,
            hp: f64::NAN,
            max_hp: -10.0,
            alive: true,
            hostile: true,
            attack_cooldown_sec: 0.4,
            attack_interval_sec: 0.5,
            attack_damage: 22.0,
            attack_range_uu: 500.0,
            loot_dropped: false,
        }));
        let s = &combat.combatants()[0];
        assert_eq!(s.location, DEFAULT_RANGE_CENTER);
        assert_eq!(s.max_hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert_eq!(s.hp, DEFAULT_RANGE_SKIRMISHER_HP);
        assert!(s.yaw_rad.is_finite());

        // Out-of-range player suppresses attacks while still facing player.
        let far_player = [DEFAULT_RANGE_CENTER[0] + 1000.0, DEFAULT_RANGE_CENTER[1], 0.0];
        assert!(combat.step(0.25, far_player, true).is_empty());
        assert!(combat.step(0.25, far_player, true).is_empty());

        // Dead player suppresses attacks even in range.
        let near_player = [DEFAULT_RANGE_CENTER[0], DEFAULT_RANGE_CENTER[1] + 200.0, 0.0];
        assert!(combat.step(0.25, near_player, false).is_empty());
        assert!(combat.step(0.25, near_player, false).is_empty());

        // Non-finite dt / player_loc are ignored cleanly.
        assert!(combat.step(f32::NAN, near_player, true).is_empty());
        assert!(combat.step(-0.1, near_player, true).is_empty());
        assert!(combat.step(0.2, [f64::INFINITY, 0.0, 0.0], true).is_empty());

        // Alive player in range (+Y from skirmisher): faces +PI/2 and fires after cooldown expires.
        assert!(combat.step(0.2, near_player, true).is_empty());
        let expected_yaw = std::f32::consts::FRAC_PI_2;
        assert!((combat.combatants()[0].yaw_rad - expected_yaw).abs() < 1.0e-4);
        let hits = combat.step(0.25, near_player, true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source_id, RANGE_SKIRMISHER_ID);
        assert_eq!(hits[0].damage, 22.0);
        assert!(hits[0].damage.is_finite() && hits[0].damage > 0.0);

        // Enforce strict MAX_SANCTUARY_RANGE_COMBATANTS cap.
        for i in 1..MAX_SANCTUARY_RANGE_COMBATANTS {
            assert!(combat.spawn_combatant(SanctuaryRangeCombatant {
                id: format!("SanctuarySlice.Extra_{i}"),
                ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
            }));
        }
        assert_eq!(combat.combatants().len(), MAX_SANCTUARY_RANGE_COMBATANTS);
        assert!(!combat.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.Overflow".to_string(),
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
    }

    #[test]
    fn review_regressions_require_fire_force_stage_and_health_table_f32_clamping() {
        let mut mission = SanctuaryFireMissionState::from_definition(Some(synthetic_mission_def()));
        assert!(!mission.require_fire());
        let rev0 = mission.revision();
        mission.set_require_fire(true);
        assert!(mission.require_fire());
        assert!(mission.revision() > rev0);

        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(mission.on_range_target_killed(true));
        assert!(mission.fire_bonus_achieved());
        mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
        assert!(!mission.fire_bonus_achieved());

        let dead = SanctuaryRangeCombatant {
            alive: false,
            hp: 50.0,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }
        .sanitized();
        assert!(!dead.alive);
        assert_eq!(dead.hp, 0.0);

        let mut extreme = SanctuaryRangeCombatState::empty();
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.HugeHp".to_string(),
            max_hp: f64::MAX,
            hp: f64::MAX,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        assert!(extreme.spawn_combatant(SanctuaryRangeCombatant {
            id: "SanctuarySlice.TinyHp".to_string(),
            max_hp: 1.0e-300,
            hp: 1.0e-300,
            ..SanctuaryRangeCombatant::new_target_dummy([0.0, 0.0, 0.0])
        }));
        let tbl = extreme.pawn_health_table();
        assert_eq!(tbl.len(), 2);
        assert!(tbl[0].1.is_finite() && tbl[0].2.is_finite() && tbl[0].2 == 1.0);
        assert!(tbl[1].1.is_finite() && tbl[1].2.is_finite() && tbl[1].2 == 1.0);
    }
}
