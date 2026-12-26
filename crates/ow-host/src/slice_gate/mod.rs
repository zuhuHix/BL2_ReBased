//! Owner: lane SLICE-GATE-HOST. Command: `ow-host --slice-gate [--cooked <dir> | --game <dir>] [--windowed]
//! [--past-errors] [--ui-swf <path>...]`, the playable host proof of the 14 vertical-slice links
//! (`docs/verification/SLICE_GATE.md`, `docs/rust-port/SLICE_RUN_PLAN.md` Step 7) in `ParityMode::Off`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Decision `2026-12-07-12` (`host-slice-gate-14-links`).
//!
//! **Maintainer-approved fixture scope (2026-12-07, UNVERIFIED in the running game):**
//! - Reuses headless `--slice-gate`'s labelled port-fixture fight-area spawn (`FIGHT_AREA`), fixed starting weapon
//!   loadout (`EQUIP_WEAPON`), and clean Off world setups (`ow_combat::run`, `ow_mission::slice`, `ow_inventory`,
//!   `ow_assets::movement`) until save files (D9) and Sanctuary population scripts land.
//! - Wires every link through `ow-host`'s real playable host stack (`PlayWorld`, `Mover`, `CollisionWorld`,
//!   `HostAiRuntime`, `Gun::step_combat`, `resolve_equipped_weapon`, `HostInteract`, `DownController`,
//!   `RespawnHandoff`, `PawnLayer` + `WorldPawnSnapshot` + `LootMarker`, `ArmsAction`, `HudSnapshot`,
//!   `HeadlessUiHost` / `RuffleMoviePlayer` + `UiCompositor`, and in `--windowed` mode `PlayDrawer` on `winit` +
//!   `wgpu`).
//! - Every port fixture and harness input is transparently recorded in each row's `harness` array and `scope` string
//!   (`harness input: ...`, `PORT FIXTURE`, `UNVERIFIED`, AGENTS.md rule 7).
//!
//! **Output & exit codes:**
//! - Strictly 14 JSON lines on **stdout** (one per link in `tools/check_slice_gate.py`'s order, with driver
//!   `"host-play"`), graded by `tools/check_slice_run_off.py` (`14 ok, 0 notyet, 0 error` under `strict`).
//! - Human-readable per-link step summary (`links ok P/14`, `step share X`, UI movie & windowed GPU render counts) on
//!   **stderr** only.
//! - Exit `0` when all 14 links are `ok` under `strict` grading (`0 notyet, 0 error`); `2` when 0 `error` and any
//!   `notyet`; `1` otherwise (including any `error`, `past-errors` grading, `ParityMode::Reference` refusal, or
//!   missing install).

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use ow_core::fmt::json_quote;
use ow_core::{Missing, NotYet, ParityMode};
use ow_ui::movie::MovieDescriptor;
use ow_vm::error::VmError;
use ow_vm::interp::on_vm_stack;
use ruffle_core::swf::{self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips};

use crate::play::ui_layer::load_movie_descriptor;
use crate::{REQUIRED_PACKAGES, find_install};

pub mod drivers;
pub mod windowed;
pub mod worlds;

#[cfg(test)]
mod tests;

/// Driver name emitted on every `ow-host --slice-gate` JSON row (accepted by `tools/check_slice_run_off.py`).
pub const HOST_DRIVER: &str = "host-play";

/// Record cited by host slice-gate `NotYet` refusals and documentation.
pub const RECORD: &str = "docs/rust-port/SLICE_RUN_PLAN.md; lane SLICE-GATE-HOST";

/// Exit code when zero links errored but at least one link stopped on `NotYet`.
pub const EXIT_NOT_YET: u8 = 2;

/// Logical path used for the minimal in-memory synthetic HUD SWF when `--ui-swf` is omitted.
pub const SYNTHETIC_HUD_SWF_PATH: &str = "ow_host_synthetic_hud.swf";

/// Environment variable checked first when auto-discovering the Borderlands 2 install.
pub const INSTALL_ENV_VAR: &str = "OPENWILLOW_BL2";

/// Default simulation step budget for automated headless first-hour slice checks
/// (**UNVERIFIED** host automation guard against infinite loops).
pub const DEFAULT_SLICE_STEP_BUDGET: u64 = 10_000;

/// Strict upper bound on simulation step budgets accepted by [`clamp_step_budget`]
/// (**UNVERIFIED** host automation guard against runaway/overflowing runs).
pub const MAX_SLICE_STEP_BUDGET: u64 = 100_000;

/// Clamps a requested headless simulation step budget into `1..=MAX_SLICE_STEP_BUDGET`
/// (`0` selects [`DEFAULT_SLICE_STEP_BUDGET`]; **UNVERIFIED** host automation guard).
pub const fn clamp_step_budget(requested: u64) -> u64 {
    if requested == 0 {
        DEFAULT_SLICE_STEP_BUDGET
    } else if requested > MAX_SLICE_STEP_BUDGET {
        MAX_SLICE_STEP_BUDGET
    } else {
        requested
    }
}

/// Canonical first-hour chapters tracked by [`FirstHourSliceChecklist`]
/// (**UNVERIFIED** host headless readiness summary; `AGENTS.md` rules 1 & 7).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FirstHourChapter {
    /// Chapter 1: Windshear Waste (`Glacial_P`).
    Chapter1Glacial,
    /// Chapter 2: Southern Shelf (`SouthernShelf_P`).
    Chapter2SouthernShelf,
    /// Chapter 3: Three Horns Divide (`Ice_P`).
    Chapter3ThreeHorns,
    /// Chapter 4: Sanctuary vertical slice (`Sanctuary_P`).
    Chapter4Sanctuary,
}

impl FirstHourChapter {
    /// All four first-hour chapters in campaign order.
    pub const ALL: [FirstHourChapter; 4] = [
        Self::Chapter1Glacial,
        Self::Chapter2SouthernShelf,
        Self::Chapter3ThreeHorns,
        Self::Chapter4Sanctuary,
    ];

    /// 0-based index into [`FirstHourSliceChecklist::chapters`].
    pub const fn index(self) -> usize {
        match self {
            Self::Chapter1Glacial => 0,
            Self::Chapter2SouthernShelf => 1,
            Self::Chapter3ThreeHorns => 2,
            Self::Chapter4Sanctuary => 3,
        }
    }

    /// 1-based chapter number (`1..=4`).
    pub const fn number(self) -> u8 {
        (self.index() as u8) + 1
    }

    /// Cooked package map key for this chapter.
    pub const fn map_key(self) -> &'static str {
        match self {
            Self::Chapter1Glacial => "Glacial_P",
            Self::Chapter2SouthernShelf => "SouthernShelf_P",
            Self::Chapter3ThreeHorns => "Ice_P",
            Self::Chapter4Sanctuary => "Sanctuary_P",
        }
    }

    /// Short own-words chapter label (zero verbatim game prose; `AGENTS.md` rule 1).
    pub const fn label(self) -> &'static str {
        match self {
            Self::Chapter1Glacial => "Chapter 1: Glacial_P opening",
            Self::Chapter2SouthernShelf => "Chapter 2: SouthernShelf_P progression",
            Self::Chapter3ThreeHorns => "Chapter 3: Ice_P transition",
            Self::Chapter4Sanctuary => "Chapter 4: Sanctuary_P living slice",
        }
    }
}

/// Strictly typed pass/fail diagnostic entry for one chapter of [`FirstHourSliceChecklist`]
/// (**UNVERIFIED** host headless readiness summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChapterReadinessEntry {
    pub chapter: FirstHourChapter,
    pub passed: bool,
    pub step_count: u64,
    pub step_budget: u64,
    pub within_budget: bool,
    pub detail: String,
    pub blockers: Vec<String>,
}

/// Multi-chapter headless verification summary across Chapters 1-4 (`Glacial_P`,
/// `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`) with bounded step budgets and optional
/// [`crate::sanctuary_slice::SanctuaryLivingSliceCheck`] detail (**UNVERIFIED** host summary).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourSliceChecklist {
    pub step_budget: u64,
    pub chapters: [ChapterReadinessEntry; 4],
    pub sanctuary_living: Option<crate::sanctuary_slice::SanctuaryLivingSliceCheck>,
}

impl Default for FirstHourSliceChecklist {
    fn default() -> Self {
        Self::new(DEFAULT_SLICE_STEP_BUDGET)
    }
}

impl FirstHourSliceChecklist {
    /// Creates a pending checklist with `step_budget` clamped via [`clamp_step_budget`].
    pub fn new(step_budget: u64) -> Self {
        let clamped = clamp_step_budget(step_budget);
        let chapters = FirstHourChapter::ALL.map(|chapter| ChapterReadinessEntry {
            chapter,
            passed: false,
            step_count: 0,
            step_budget: clamped,
            within_budget: true,
            detail: "not evaluated".to_string(),
            blockers: Vec::new(),
        });
        Self {
            step_budget: clamped,
            chapters,
            sanctuary_living: None,
        }
    }

    /// Records the result for `chapter`, failing strictly if `step_count > self.step_budget`.
    pub fn set_chapter_result(
        &mut self,
        chapter: FirstHourChapter,
        passed: bool,
        step_count: u64,
        detail: impl Into<String>,
        mut blockers: Vec<String>,
    ) {
        let within_budget = step_count <= self.step_budget;
        if !within_budget {
            blockers.push(format!(
                "step budget exceeded ({step_count} > {})",
                self.step_budget
            ));
        }
        let effective_passed = passed && within_budget && blockers.is_empty();
        self.chapters[chapter.index()] = ChapterReadinessEntry {
            chapter,
            passed: effective_passed,
            step_count,
            step_budget: self.step_budget,
            within_budget,
            detail: detail.into(),
            blockers,
        };
    }

    /// Attaches a [`crate::sanctuary_slice::SanctuaryLivingSliceCheck`] and updates
    /// [`FirstHourChapter::Chapter4Sanctuary`] from its strictly typed diagnostics.
    pub fn set_sanctuary_living(
        &mut self,
        check: crate::sanctuary_slice::SanctuaryLivingSliceCheck,
        step_count: u64,
    ) {
        let blockers: Vec<String> = check
            .evaluate()
            .into_iter()
            .filter(|r| !r.passed)
            .map(|r| format!("{}: {}", r.item.id(), r.detail))
            .collect();
        let passed = check.all_passed();
        let detail = check.summary_line();
        self.sanctuary_living = Some(check);
        self.set_chapter_result(
            FirstHourChapter::Chapter4Sanctuary,
            passed,
            step_count,
            detail,
            blockers,
        );
    }

    /// Builder variant of [`Self::set_sanctuary_living`].
    pub fn with_sanctuary_living(
        mut self,
        check: crate::sanctuary_slice::SanctuaryLivingSliceCheck,
        step_count: u64,
    ) -> Self {
        self.set_sanctuary_living(check, step_count);
        self
    }

    /// Returns the diagnostic entry for `chapter`.
    pub fn chapter(&self, chapter: FirstHourChapter) -> &ChapterReadinessEntry {
        &self.chapters[chapter.index()]
    }

    /// Number of chapters currently passing within the configured step budget.
    pub fn passed_count(&self) -> usize {
        self.chapters.iter().filter(|c| c.passed && c.within_budget).count()
    }

    /// Total number of tracked first-hour chapters (`4`).
    pub const fn total_count(&self) -> usize {
        FirstHourChapter::ALL.len()
    }

    /// True if every chapter stayed within `self.step_budget`.
    pub fn all_within_budget(&self) -> bool {
        self.chapters.iter().all(|c| c.within_budget)
    }

    /// True when all 4 chapters passed within budget and any attached
    /// [`crate::sanctuary_slice::SanctuaryLivingSliceCheck`] also passed.
    pub fn all_passed(&self) -> bool {
        self.chapters.iter().all(|c| c.passed && c.within_budget)
            && self.sanctuary_living.as_ref().is_none_or(|s| s.all_passed())
    }

    /// Chapters that have not passed (or exceeded the step budget), in campaign order.
    pub fn failing_chapters(&self) -> Vec<FirstHourChapter> {
        self.chapters
            .iter()
            .filter(|c| !c.passed || !c.within_budget)
            .map(|c| c.chapter)
            .collect()
    }

    /// Formats deterministic own-words summary lines labeled `UNVERIFIED` (`AGENTS.md` rule 7).
    pub fn summary_lines(&self) -> Vec<String> {
        let mut lines = Vec::with_capacity(self.chapters.len() + 2);
        lines.push(format!(
            "FirstHourSliceChecklist: {}/{} chapters ok (budget={}, within_budget={}, UNVERIFIED)",
            self.passed_count(),
            self.total_count(),
            self.step_budget,
            self.all_within_budget()
        ));
        for entry in &self.chapters {
            let status = if entry.passed && entry.within_budget {
                "ok"
            } else {
                "fail"
            };
            lines.push(format!(
                "  ch{} {}: {} (steps {}/{}) — {}",
                entry.chapter.number(),
                entry.chapter.map_key(),
                status,
                entry.step_count,
                entry.step_budget,
                entry.detail
            ));
        }
        lines
    }
}

/// Configuration for `ow-host --slice-gate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub game: Option<PathBuf>,
    pub cooked: Option<PathBuf>,
    pub windowed: bool,
    pub grading: Grading,
    pub ui_swfs: Vec<PathBuf>,
    pub vsync: bool,
    pub size: Option<(u32, u32)>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            game: None,
            cooked: None,
            windowed: false,
            grading: Grading::Strict,
            ui_swfs: Vec::new(),
            vsync: true,
            size: None,
        }
    }
}

/// How error lines are graded (matching `tools/check_slice_run_off.py`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grading {
    Strict,
    PastErrors,
}

impl Grading {
    pub fn name(self) -> &'static str {
        match self {
            Grading::Strict => "strict",
            Grading::PastErrors => "past-errors",
        }
    }
}

/// A link's graded outcome.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Ok,
    NotYet,
    Error,
}

impl Outcome {
    pub fn name(self) -> &'static str {
        match self {
            Outcome::Ok => "ok",
            Outcome::NotYet => "notyet",
            Outcome::Error => "error",
        }
    }
}

/// Where a non-`ok` link stopped.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Stop {
    pub step: String,
    pub native: String,
    pub record: String,
    pub text: String,
}

/// What makes a link `ok` once its steps ran without a stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    Row(&'static str),
    Status(u8),
    Steps,
    Driver(&'static str),
}

/// One link specification of the 14-link vertical slice gate.
#[derive(Debug, Clone, Copy)]
pub struct LinkSpec {
    pub name: &'static str,
    pub steps: &'static [&'static str],
    pub needs: &'static [&'static str],
    pub evidence: Evidence,
    pub scope: &'static str,
}

const fn link(
    name: &'static str,
    steps: &'static [&'static str],
    needs: &'static [&'static str],
    evidence: Evidence,
    scope: &'static str,
) -> LinkSpec {
    LinkSpec {
        name,
        steps,
        needs,
        evidence,
        scope,
    }
}

/// The 14 vertical-slice links in `tools/check_slice_gate.py`'s exact order.
pub const LINKS: [LinkSpec; 14] = [
    link(
        "spawn_maya",
        &["maya:8", "players:1"],
        &[],
        Evidence::Driver("Maya spawned in Off combat world and synced to ow-host HudSnapshot + Ruffle HUD movie"),
        "PORT FIXTURE (UNVERIFIED): mission bridge player from class defaults (no map bring-up); ow-host HUD snapshot \
         and Ruffle movie initialized and synced",
    ),
    link(
        "reach_fight_area",
        &["load", "spawn", "walk", "fight_area"],
        &[],
        Evidence::Driver(
            "H4 Sanctuary walk passed (!fell_through && !stuck) through PlayWorld Mover + CollisionWorld, Maya and \
             placed dummy inside PORT FIXTURE fight area, dynamic pawn snapshot synced",
        ),
        "PORT FIXTURE (UNVERIFIED): H4 SANCTUARY_SCRIPT through ow-host PlayWorld Mover + Sanctuary CollisionWorld; \
         target dummy placed in labelled port-fixture FIGHT_AREA via ow_world spawn, not Sanctuary population",
    ),
    link(
        "kill_enemy",
        &["spawn:baby:6", "hit:{baby}:9999::Bullet"],
        &["spawn_maya"],
        Evidence::Row("kill."),
        "PORT FIXTURE (UNVERIFIED): ow-host Gun::step_combat ray-vs-pawn + ArmsAction::Fire paired with ow_combat::run \
         lethal hit (kill. row) and PawnPoseState::Dead snapshot sync",
    ),
    link(
        "enemy_attacks_maya",
        &["spawn:adult:7", "swing:{adult}:melee"],
        &["spawn_maya"],
        Evidence::Row("ratio."),
        "PORT FIXTURE (UNVERIFIED): ow-host HostAiRuntime awareness/LOS registration + enemy melee swing (ratio. row) \
         and HUD health/shield sync into Ruffle movie",
    ),
    link(
        "loot_drop_on_kill",
        &[],
        &["kill_enemy"],
        Evidence::Row("loot."),
        "PORT FIXTURE (UNVERIFIED): death loot roll rows added by link 3's kill + ow-host PawnLayer LootMarker \
         snapshot sync",
    ),
    link(
        "pick_up_gun",
        &["make", "touch", "key"],
        &[],
        Evidence::Driver("weapon acquired into Maya's InvManager.InventoryChain via ow-host HostInteract and pickup destroyed"),
        "PORT FIXTURE (UNVERIFIED): fixed starting weapon EQUIP_WEAPON pickup driven through ow-host HostInteract \
         (touch_pickup + take_pickup) on installed packages, not link 5's drop",
    ),
    link(
        "pick_up_aimed_not_nearest",
        &["make", "touch", "look", "key"],
        &[],
        Evidence::Driver("aimed gun acquired via ow-host HostInteract (select_aimed_pickup + aim_pickup + take_pickup) and decoy untouched"),
        "PORT FIXTURE (UNVERIFIED): link 6 with nearer off-axis decoy driven through ow-host HostInteract aimed \
         pickup targeting and PickupSomething on installed packages",
    ),
    link(
        "equip_gun",
        &["make", "init", "bases", "equip", "unequip"],
        &[],
        Evidence::Driver(
            "equip added external records, ow-host resolve_equipped_weapon + Gun loaded active firing block into HUD, \
             unequip removed all records, 0 error lines",
        ),
        "PORT FIXTURE (UNVERIFIED): fixed starting weapon EQUIP_WEAPON phases (init, bases, equip, unequip) + \
         ow-host resolve_equipped_weapon / Gun firing block + HUD ammo snapshot sync",
    ),
    link(
        "phaselock_enemy",
        &["spawn", "cast"],
        &[],
        Evidence::Driver(
            "ow-host HostInteract::cast_phaselock + ArmsAction::PhaselockCast lifted target (LiftedPawn == target, \
             CurrentState == EPLS_Intro)",
        ),
        "PORT FIXTURE (UNVERIFIED): installed LiftActionSkill.OnActionSkillStarted driven via ow-host HostInteract \
         with spawned Maya pawn, controller and AI pawn + Ruffle HUD phaselock sync",
    ),
    link(
        "mission_accept",
        &["stage:8", "player:8:21000", "use", "accept", "tick:0.02", "tick:0.1", "tick:0.5", "tick:1"],
        &[],
        Evidence::Status(1),
        "PORT FIXTURE (UNVERIFIED): Fire mission (M_RockPaperGenocide_Fire, Sanctuary_Dynamic.upk) driven through \
         ow-host FireMissionSlice with Ruffle HUD variable sync (status Active)",
    ),
    link(
        "mission_objective",
        &["range", "tick:1", "spawn", "tick:1", "hit:fire", "tick:0.02", "tick:2.5", "tick:1"],
        &["mission_accept"],
        Evidence::Status(2),
        "PORT FIXTURE (UNVERIFIED): Fire mission range, dummy spawn and fire hit driven through ow-host \
         FireMissionSlice with Ruffle HUD variable sync (status ReadyToTurnIn)",
    ),
    link(
        "mission_turn_in",
        &["use", "turnin", "tick:0.1", "tick:1", "confirmreward", "close"],
        &["mission_objective"],
        Evidence::Status(3),
        "PORT FIXTURE (UNVERIFIED): Fire mission turn-in, reward confirm and screen close driven through ow-host \
         FireMissionSlice with Ruffle HUD variable sync (status Complete)",
    ),
    link(
        "go_down",
        &["cash:3000", "swing:{adult}:melee", "tick:2.1", "swing:{adult}:melee", "swing:{adult}:melee"],
        &["enemy_attacks_maya"],
        Evidence::Row("down.total."),
        "PORT FIXTURE (UNVERIFIED): scripted swings down Maya (down.total. row) + ow-host DownController FFYL \
         constraints (eye 28.0, crawl 0.25, fire on, jump/sprint off) synced to Ruffle HUD",
    ),
    link(
        "bleed_out_respawn",
        &["bleed:50"],
        &["go_down"],
        Evidence::Row("down.respawn_health."),
        "PORT FIXTURE (UNVERIFIED): bleed-out and respawn (down.respawn_health. row) + ow-host RespawnHandoff \
         apply_to_mover + lift_out_of_solid restoring DownPhase::Alive and Ruffle HUD",
    ),
];

/// One JSON row emitted by `ow-host --slice-gate` (matches `tools/check_slice_run_off.py`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub n: usize,
    pub link: &'static str,
    pub result: Outcome,
    pub driver: &'static str,
    pub steps: Vec<String>,
    pub stop: Option<Stop>,
    pub blocked_by: Option<&'static str>,
    pub grading: Grading,
    pub after_errors_in: Option<&'static str>,
    pub error_lines: Vec<(String, String)>,
    pub stopped: bool,
    pub scope: &'static str,
    pub harness: Vec<String>,
}

impl Row {
    /// Serializes this row as one compact JSON object line for `tools/check_slice_run_off.py`.
    pub fn json(&self) -> String {
        let steps = self.steps.iter().map(|s| json_quote(s)).collect::<Vec<_>>().join(",");
        let stop = match &self.stop {
            None => "null".to_string(),
            Some(s) => format!(
                "{{\"step\":{},\"native\":{},\"record\":{},\"text\":{}}}",
                json_quote(&s.step),
                json_quote(&s.native),
                json_quote(&s.record),
                json_quote(&s.text)
            ),
        };
        let blocked = self.blocked_by.map_or_else(|| "null".to_string(), json_quote);
        let after = self.after_errors_in.map_or_else(|| "null".to_string(), json_quote);
        let lines = self
            .error_lines
            .iter()
            .map(|(step, text)| format!("{{\"step\":{},\"text\":{}}}", json_quote(step), json_quote(text)))
            .collect::<Vec<_>>()
            .join(",");
        let harness = self.harness.iter().map(|h| json_quote(h)).collect::<Vec<_>>().join(",");
        format!(
            "{{\"n\":{},\"link\":{},\"grading\":{},\"result\":{},\"driver\":{},\"steps\":[{}],\"stop\":{},\
             \"blocked_by\":{},\"after_errors_in\":{},\"error_lines\":[{}],\"scope\":{},\"harness\":[{}]}}",
            self.n,
            json_quote(self.link),
            json_quote(self.grading.name()),
            json_quote(self.result.name()),
            json_quote(self.driver),
            steps,
            stop,
            blocked,
            after,
            lines,
            json_quote(self.scope),
            harness,
        )
    }
}

/// Raw execution state collected for one link before final grading.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Ran {
    pub steps: Vec<String>,
    pub stop: Option<(Outcome, Stop)>,
    pub error_lines: Vec<(String, String)>,
    pub new_rows: Vec<String>,
    pub evident: bool,
    pub harness: Vec<String>,
}

/// Summary of headless Ruffle UI activity during a host slice-gate run.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct UiRunStats {
    pub movies_loaded: usize,
    pub headless_frames_stepped: u64,
    pub hud_sync_updates: u64,
    pub synthetic_hud_used: bool,
}

/// Summary of windowed GPU rendering during `ow-host --slice-gate --windowed`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WindowedStats {
    pub presented_frames: u64,
    pub skipped_frames: u64,
    pub ui_wgpu_active: bool,
    pub ui_compositor_frames: u64,
    pub adapter_name: Option<String>,
    pub draw_calls: usize,
    pub window_error: Option<String>,
}

/// Full output of a host slice-gate run (rows + stderr telemetry).
#[derive(Debug, Clone)]
pub struct GateOutput {
    pub rows: Vec<Row>,
    pub ui: UiRunStats,
    pub windowed: Option<WindowedStats>,
}

/// Fallible variant of [`synthetic_hud_swf`] returning an error instead of panicking.
pub fn try_synthetic_hud_swf() -> Result<MovieDescriptor, String> {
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
    let tags = [Tag::FileAttributes(FileAttributes::empty()), Tag::ShowFrame];
    let mut bytes = Vec::new();
    swf::write_swf(&header, &tags, &mut bytes)
        .map_err(|e| format!("synthetic HUD SWF serialization failed: {e}"))?;
    Ok(MovieDescriptor::new(SYNTHETIC_HUD_SWF_PATH, bytes))
}

/// Builds a minimal valid uncompressed AVM1 `FWS` v9 SWF in memory (zero game bytes, AGENTS.md rule 9)
/// so Ruffle's HUD movie player and `UiCompositor` run even when `--ui-swf` is omitted.
pub fn synthetic_hud_swf() -> MovieDescriptor {
    match try_synthetic_hud_swf() {
        Ok(movie) => movie,
        Err(err) => {
            eprintln!("ow-host --slice-gate: {err}");
            MovieDescriptor::new(SYNTHETIC_HUD_SWF_PATH, Vec::new())
        }
    }
}

/// Loads user-supplied `--ui-swf` descriptors, or returns the single minimal synthetic HUD SWF when empty.
pub fn resolve_ui_movies(paths: &[PathBuf]) -> Result<(Vec<MovieDescriptor>, bool), String> {
    if paths.is_empty() {
        return Ok((vec![try_synthetic_hud_swf()?], true));
    }
    let mut out = Vec::with_capacity(paths.len());
    for p in paths {
        out.push(load_movie_descriptor(p)?);
    }
    Ok((out, false))
}

/// Validates that `cooked` is a directory holding `REQUIRED_PACKAGES` (`Core.upk`, `Engine.upk`, `WillowGame.upk`).
pub fn validate_cooked_dir(cooked: &Path) -> Result<PathBuf, String> {
    if !cooked.is_dir() {
        return Err(format!("{} is not a folder", cooked.display()));
    }
    for name in REQUIRED_PACKAGES {
        let pkg = ow_core::install::resolve_or_join(cooked, name).map_err(|e| e.to_string())?;
        if !pkg.is_file() {
            return Err(format!("missing {} (the original game must be installed, AGENTS.md rule 11)", pkg.display()));
        }
    }
    Ok(cooked.to_path_buf())
}

/// Resolves the Borderlands 2 `CookedPCConsole` folder from `--cooked`, `--game`, or auto-discovery via `find_install`.
pub fn discover_cooked(game: Option<&Path>, cooked: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(dir) = cooked {
        return validate_cooked_dir(dir);
    }
    if let Some(root) = game {
        return find_install(root).map(|i| i.cooked).map_err(|e| e.to_string());
    }
    if let Ok(env_root) = std::env::var(INSTALL_ENV_VAR)
        && !env_root.trim().is_empty()
    {
        return find_install(Path::new(env_root.trim()))
            .map(|i| i.cooked)
            .map_err(|e| format!("{INSTALL_ENV_VAR}={env_root:?}: {e}"));
    }
    for candidate in default_install_candidates() {
        if let Ok(install) = find_install(&candidate) {
            return Ok(install.cooked);
        }
    }
    Err("could not locate a Borderlands 2 install via find_install; pass --cooked <dir>, --game <install>, or set \
         OPENWILLOW_BL2 (AGENTS.md rule 11)"
        .to_string())
}

fn default_install_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        out.push(PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2"));
        out.push(PathBuf::from(r"C:\Program Files\Steam\steamapps\common\Borderlands 2"));
        out.push(PathBuf::from(r"D:\SteamLibrary\steamapps\common\Borderlands 2"));
        out.push(PathBuf::from(r"E:\SteamLibrary\steamapps\common\Borderlands 2"));
    }
    #[cfg(not(windows))]
    {
        if let Ok(home) = std::env::var("HOME") {
            let h = PathBuf::from(home);
            out.push(h.join(".local/share/Steam/steamapps/common/Borderlands 2"));
            out.push(h.join(".steam/steam/steamapps/common/Borderlands 2"));
            out.push(h.join("Library/Application Support/Steam/steamapps/common/Borderlands 2"));
        }
    }
    out
}

fn missing_phrases() -> [String; 4] {
    [
        Missing::NotRead.to_string(),
        Missing::NotPorted.to_string(),
        "which is not built yet".to_string(),
        "blocked on real-game question".to_string(),
    ]
}

/// Classifies a stop text recorded at `step` into `NotYet` or `Error` (matching `ow-cli`'s `slice_gate::classify`).
pub fn classify(step: &str, text: &str) -> (Outcome, Stop) {
    let mut stop = Stop {
        step: step.to_string(),
        text: text.to_string(),
        ..Stop::default()
    };
    for phrase in missing_phrases() {
        let Some(at) = text.find(&phrase) else {
            continue;
        };
        let head = &text[..at];
        let head = match head.rfind(": needs ") {
            Some(i) if phrase.starts_with("which") => &head[..i],
            _ => head,
        };
        stop.native = head.trim_end().trim_end_matches(':').to_string();
        if let Some(see) = text[at..].find("(see ") {
            let rest = &text[at + see + 5..];
            stop.record = rest[..rest.rfind(')').unwrap_or(rest.len())].to_string();
        }
        return (Outcome::NotYet, stop);
    }
    if let Some(at) = text.find("unbound native ") {
        stop.native = text[at + 15..]
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_string();
    }
    (Outcome::Error, stop)
}

/// Classifies a typed `VmError` by its variant (`VmError::NotYet` -> `Outcome::NotYet`, everything else -> `Error`).
pub fn classify_error(step: &str, e: &VmError) -> (Outcome, Stop) {
    let text = ow_combat::hit::access::error_text(e);
    match e {
        VmError::NotYet(n) => (Outcome::NotYet, stop_of_not_yet(step, n)),
        VmError::UnboundNative(key) => (
            Outcome::Error,
            Stop {
                step: step.to_string(),
                native: key.clone(),
                text,
                ..Stop::default()
            },
        ),
        _ => (
            Outcome::Error,
            Stop {
                step: step.to_string(),
                text,
                ..Stop::default()
            },
        ),
    }
}

/// Converts a typed `NotYet` into a [`Stop`].
pub fn stop_of_not_yet(step: &str, n: &NotYet) -> Stop {
    Stop {
        step: step.to_string(),
        native: n.what.to_string(),
        record: n.record.to_string(),
        text: n.to_string(),
    }
}

/// Grades a typed `VmError` strictly by variant (`NotYet` stays `NotYet`; other errors keep unbound-native parsing).
pub fn typed_stop(step: &str, e: &VmError) -> (Outcome, Stop) {
    if let VmError::NotYet(n) = e {
        return (Outcome::NotYet, stop_of_not_yet(step, n));
    }
    let text = ow_combat::hit::access::error_text(e);
    let (_, stop) = classify(step, &text);
    (Outcome::Error, stop)
}

fn evidence_text(e: Evidence) -> String {
    match e {
        Evidence::Row(prefix) => format!("the combat report has no {prefix}* row"),
        Evidence::Status(s) => format!("the Fire mission's status is not {s}"),
        Evidence::Steps => "none needed".into(),
        Evidence::Driver(what) => format!("the host driver's own check: {what}"),
    }
}

/// Grades the 14 links from `ran` and the `evident` predicate, propagating `blocked_by` and `after_errors_in`.
pub fn grade_rows(ran: &[Option<Ran>], grading: Grading, evident: impl Fn(usize) -> bool) -> Vec<Row> {
    let mut out: Vec<Row> = Vec::with_capacity(LINKS.len());
    for (i, l) in LINKS.iter().enumerate() {
        let mut row = Row {
            n: i + 1,
            link: l.name,
            result: Outcome::Ok,
            driver: HOST_DRIVER,
            steps: Vec::new(),
            stop: None,
            blocked_by: None,
            grading,
            after_errors_in: None,
            error_lines: Vec::new(),
            stopped: false,
            scope: l.scope,
            harness: Vec::new(),
        };
        let blocker = l.needs.iter().find_map(|need| {
            out.iter()
                .find(|r| r.link == *need && r.result != Outcome::Ok && r.stopped)
                .map(|r| (r.link, r.result, r.stop.clone()))
        });
        if let Some((name, result, stop)) = blocker {
            row.result = result;
            row.stop = stop;
            row.blocked_by = Some(name);
            row.stopped = true;
            out.push(row);
            continue;
        }
        row.after_errors_in = l.needs.iter().find_map(|need| {
            out.iter()
                .find(|r| r.link == *need && r.result != Outcome::Ok)
                .map(|r| r.link)
        });
        match ran.get(i).cloned().flatten() {
            None => {
                row.result = Outcome::Error;
                row.stopped = true;
                row.stop = Some(Stop {
                    text: "the host driver did not run this link".into(),
                    ..Stop::default()
                });
            }
            Some(r) => {
                row.steps = r.steps;
                row.error_lines = r.error_lines;
                row.harness = r.harness;
                if let Some((result, stop)) = r.stop {
                    row.result = result;
                    row.stop = Some(stop);
                    row.stopped = true;
                } else if let Some((step, text)) = row.error_lines.first() {
                    let (result, stop) = classify(step, text);
                    row.result = result;
                    row.stop = Some(stop);
                    row.stopped = grading == Grading::Strict;
                } else if !evident(i) {
                    row.result = Outcome::Error;
                    row.stopped = true;
                    row.stop = Some(Stop {
                        step: row.steps.last().cloned().unwrap_or_default(),
                        text: format!("no stop, but no evidence: {}", evidence_text(l.evidence)),
                        ..Stop::default()
                    });
                }
            }
        }
        out.push(row);
    }
    out
}

/// Checks whether link `i` has its required evidence.
pub fn evident(i: usize, ran: &[Option<Ran>], status: &[u8]) -> bool {
    let Some(spec) = LINKS.get(i) else {
        return false;
    };
    match spec.evidence {
        Evidence::Row(prefix) => ran
            .get(i)
            .and_then(Option::as_ref)
            .is_some_and(|r| r.new_rows.iter().any(|k| k.starts_with(prefix))),
        Evidence::Status(s) => status.get(i) == Some(&s),
        Evidence::Steps => true,
        Evidence::Driver(_) => ran
            .get(i)
            .and_then(Option::as_ref)
            .is_some_and(|r| r.evident),
    }
}

/// Exit code for graded rows:
/// - `0` when all 14 rows are `ok` under `strict` grading (`0 notyet, 0 error`);
/// - `2` when 0 rows are `error` and at least one row is `notyet`;
/// - `1` otherwise (any `error`, non-`strict` grading, or wrong row count).
pub fn exit_code(rows: &[Row]) -> u8 {
    if rows.len() != LINKS.len() {
        return 1;
    }
    if rows.iter().any(|r| r.result == Outcome::Error) {
        return 1;
    }
    if rows.iter().any(|r| r.result == Outcome::NotYet) {
        return EXIT_NOT_YET;
    }
    if rows.iter().all(|r| r.grading == Grading::Strict && r.result == Outcome::Ok) {
        0
    } else {
        1
    }
}

/// `(passed, total)` steps for `row` (for stderr reporting only).
pub fn step_counts(row: &Row) -> (usize, usize) {
    let total = LINKS
        .iter()
        .find(|l| l.name == row.link)
        .map_or(row.steps.len(), |l| l.steps.len());
    let stop = row.stop.as_ref().map(|s| s.step.as_str());
    let passed = match row.grading {
        Grading::Strict => {
            let stopped_last = stop.is_some() && row.steps.last().map(String::as_str) == stop;
            row.steps.len() - usize::from(stopped_last)
        }
        Grading::PastErrors => row
            .steps
            .iter()
            .filter(|s| Some(s.as_str()) != stop && !row.error_lines.iter().any(|(e, _)| e == *s))
            .count(),
    };
    (passed.min(total), total)
}

/// Fractional step share for one row (`1.0` for an `ok` zero-step link, `0.0` otherwise).
pub fn step_share(row: &Row) -> f64 {
    match step_counts(row) {
        (_, 0) => f64::from(u8::from(row.result == Outcome::Ok)),
        (passed, total) => passed as f64 / total as f64,
    }
}

/// Human-readable report lines printed to **stderr** (stdout carries ONLY the 14 JSON lines).
pub fn step_report(rows: &[Row], ui: &UiRunStats, windowed: Option<&WindowedStats>) -> Vec<String> {
    let mut lines: Vec<String> = rows
        .iter()
        .map(|r| {
            let (passed, total) = step_counts(r);
            format!("link {} {}: {}, steps {passed}/{total}", r.n, r.link, r.result.name())
        })
        .collect();
    let n = rows.len();
    let ok = rows.iter().filter(|r| r.result == Outcome::Ok).count();
    let notyet = rows.iter().filter(|r| r.result == Outcome::NotYet).count();
    let err = rows.iter().filter(|r| r.result == Outcome::Error).count();
    let sum: f64 = rows.iter().map(step_share).sum();
    let pct = if n == 0 { 0.0 } else { 100.0 * sum / n as f64 };
    lines.push(format!("links ok {ok}/{n} (notyet {notyet}, error {err})"));
    let (sum, pct) = (ow_core::fmt::fmt_f(sum, 3), ow_core::fmt::fmt_f(pct, 1));
    lines.push(format!("step share X = {sum}/{n} = {pct}%"));
    lines.push(format!(
        "host ui: {} movie(s) (synthetic={}), {} headless frame(s) stepped, {} HUD sync update(s)",
        ui.movies_loaded, ui.synthetic_hud_used, ui.headless_frames_stepped, ui.hud_sync_updates
    ));
    if let Some(w) = windowed {
        lines.push(format!(
            "host windowed gpu: presented {} frame(s), skipped {}, draw calls {}, ui_wgpu={}, ui_compositor_frames={}, adapter={}",
            w.presented_frames,
            w.skipped_frames,
            w.draw_calls,
            w.ui_wgpu_active,
            w.ui_compositor_frames,
            w.adapter_name.as_deref().unwrap_or("none"),
        ));
        if let Some(err) = &w.window_error {
            lines.push(format!("host windowed error: {err}"));
        }
    }
    lines
}

/// Checks `ParityMode` invariance before running any host slice-gate work (write-free refusal for `Reference`).
pub fn check_parity_mode(mode: ParityMode) -> Result<(), String> {
    if mode != ParityMode::Off {
        return Err("ow-host: --slice-gate runs in ParityMode::Off only (Reference behaviour unchanged)".to_string());
    }
    Ok(())
}

/// CLI entry point for `ow-host --slice-gate` (headless or `--windowed`).
pub fn run(config: &Config, mode: ParityMode) -> ExitCode {
    if let Err(msg) = check_parity_mode(mode) {
        eprintln!("{msg}");
        return ExitCode::from(1);
    }
    let cooked = match discover_cooked(config.game.as_deref(), config.cooked.as_deref()) {
        Ok(dir) => dir,
        Err(e) => {
            eprintln!("ow-host --slice-gate refuses to start: {e}");
            return ExitCode::from(1);
        }
    };
    let (ui_movies, synthetic_hud) = match resolve_ui_movies(&config.ui_swfs) {
        Ok(pair) => pair,
        Err(e) => {
            eprintln!("ow-host --slice-gate: {e}");
            return ExitCode::from(2);
        }
    };
    let output = if config.windowed {
        match windowed::run_windowed(&cooked, config, ui_movies, synthetic_hud) {
            Ok(out) => out,
            Err(e) => {
                eprintln!("ow-host --slice-gate --windowed: {e}");
                return ExitCode::from(1);
            }
        }
    } else {
        let grading = config.grading;
        let cooked_clone = cooked.clone();
        match on_vm_stack(move || {
            drivers::run_all_links(&cooked_clone, grading, &ui_movies, synthetic_hud, None, None)
        }) {
            Ok(out) => out,
            Err(e) => {
                eprintln!("ow-host --slice-gate: the VM thread failed: {e}");
                return ExitCode::from(1);
            }
        }
    };

    // Stdout holds strictly the 14 JSON rows, one per line.
    let mut stdout_buf = String::new();
    for r in &output.rows {
        let _ = writeln!(stdout_buf, "{}", r.json());
    }
    let _ = std::io::stdout().lock().write_all(stdout_buf.as_bytes());
    let _ = std::io::stdout().lock().flush();

    // Human-readable summary and render telemetry go to stderr only.
    for line in step_report(&output.rows, &output.ui, output.windowed.as_ref()) {
        eprintln!("{line}");
    }

    let window_failed = output
        .windowed
        .as_ref()
        .is_some_and(|w| w.window_error.is_some() || w.presented_frames == 0);
    if window_failed {
        ExitCode::from(1)
    } else {
        ExitCode::from(exit_code(&output.rows))
    }
}
