//! Owner: lane H1. The boundary between the simulation and the host (architecture 3.9 and decision D18).
//!
//! AI-assisted (Claude Code).
//!
//! The simulation (`ow_world::World` and the `Vm` inside it) is `!Send` on purpose (D18): it is created and stepped
//! on one thread. The host talks to it only through the message types here, which are `Send`: the host's
//! [`HostCommand`]s go in, a [`Snapshot`] comes out, and the renderer draws from the snapshot alone. Today the
//! simulation runs on the event-loop thread (one [`Simulation::step`] per frame); moving it to a side thread later
//! changes only `ow-host`, because nothing else crosses this boundary.
//!
//! H1 has no world to load yet, so [`StubWorld`] stands in: it counts steps and time and returns a fixed clear
//! colour. Scene loading (H2) replaces it with a `World`-backed implementation of [`Simulation`].

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use ow_core::DetMap;
use ow_core::units::Rotator;
use ow_ui::movie::AsValue;

use crate::anim::arms::ArmsAction;
use crate::anim::pawns::WorldPawnSnapshot;
use crate::audio::DialogLineRequest;
use crate::audio::cues::PlayAudioCue;
use crate::doors::{DoorAudioCue, DoorTransformUpdate};
use crate::down::{DownCameraOverlay, DownPhase, STANDING_EYE_HEIGHT};
use crate::early_campaign::StoryWorldSfxEvent;
use crate::fast_travel_station::BiomeAtmosphereHint;
use crate::hud_movie::{
    Bl2HudSkillClassOverlay, BossEnemyHudState, EchoCallerHudState, HudBootupHudState,
    MissionFanfareHudState, MissionTrackerState, TargetEnemyHudState, WorldDiscoveryHudState,
};
use crate::inventory::{InventoryDragTarget, InventoryOverlayView};
use crate::inventory_movie::{BadassRankTabView, MissionLogTabView, StatusMenuTab};
use crate::loadout::{LoadoutSlot, WeaponFamily};
use crate::loot::{LootBeamVisual, LootPickup3dVisual, LootTransformUpdate};
use crate::overlay::{
    BossIntroCardView, DialogSubtitleView, DirectionalDamageArc, FloatingDamageView,
    HitmarkerOverlayState, LevelUpBannerState, MinimapOverlayState, OverheadEnemyBarView,
    ScopeOverlayState, XpPopupEntry,
};
use crate::pause_movie::{FrontEndMenuState, PauseMenuState};
use crate::postprocess::DownPostProcessParams;
use crate::sanctuary_slice::NpcWorldMarker;
use crate::skill_effects::{ActionSkillArchetype, DeployedActorState};
use crate::story_actors::StoryActorDrawInstance;
use crate::vehicles::VehicleRenderProxy;
use crate::vendors::VendorOverlayView;
use crate::vfx::{PhaselockOrb, VfxElement};
use crate::viewmodel::CombatViewmodelPose;

/// What the host tells the simulation, in the order it happened since the last step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum HostCommand {
    /// The drawable area is now `width` by `height` physical pixels (either may be 0 while minimised).
    Resized { width: u32, height: u32 },
    /// The window was asked to close; this is the last step.
    CloseRequested,
    /// The player's input since the last step (lane H4-PLAY, `crate::play`).
    Play(PlayInput),
    /// Wave-2 gameplay action presses (`E` interact, `R` reload, `F` action skill / Phaselock) since the last step
    /// (lane H-PLAY-SYNC).
    PlayActions(PlayActions),
}

/// One-shot audio cue emitted for interactive Sanctuary loot containers, pickups, and vending machines
/// (consumed by Track 2 Wwise audio wiring; lane I2, **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorldAudioCue {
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
    /// Maya pressed Phaselock (`F`) with no valid hostile enemy target in view (lane F2; UNVERIFIED).
    PhaselockMiss,
    /// Inventory / ECHO StatusMenu opened (lane INV2; UNVERIFIED).
    InventoryOpen,
    /// Inventory / ECHO StatusMenu closed (lane INV2; UNVERIFIED).
    InventoryClose,
    /// Weapon or gear equipped / swapped in Inventory (lane INV2; UNVERIFIED).
    InventoryEquip,
    /// Item dropped from Inventory into the 3D world (lane INV2; UNVERIFIED).
    InventoryDrop,
}

/// Typed mouse interaction command emitted by `PlayDrawer`'s hit-tester and delivered to `PlayWorld`
/// via `ActionBridge` while the Inventory / Inspect overlay is open (lane P5; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InventoryMouseCommand {
    /// Hover over Equipped cell `0..8`.
    HoverEquipped(usize),
    /// Hover over Backpack row `row_idx`.
    HoverBackpackRow(usize),
    /// Click or double-click (`<= 350ms`) on Equipped cell `0..8`.
    ClickEquipped { slot: usize, double_click: bool },
    /// Click or double-click (`<= 350ms`) on Backpack row `row_idx`.
    ClickBackpackRow { row_idx: usize, double_click: bool },
    /// Click on a cell's Favorite star hitbox (`item_id`).
    ToggleFavorite(u64),
    /// Click on a cell's Trash/Junk X hitbox (`item_id`).
    ToggleJunk(u64),
    /// Completed LMB drag-and-drop transfer between Equipped slots and Backpack.
    DragDrop {
        source: InventoryDragTarget,
        dest: InventoryDragTarget,
    },
    /// Scroll the backpack list by `delta_rows` (`-1` up, `+1` down) via mouse wheel or scroll buttons.
    ScrollBackpack(i32),
    /// Click on the Backpack `SORT` button (`+1` forward, `-1` backward).
    SortCycle(i32),
    /// Click on the header Close `X` button.
    Close,
    /// Right-click while Inventory is open: cancels an active transfer or toggles Compare mode.
    RightClick,
    /// LMB drag delta while 3D Inspect mode is active (in tenths of a degree).
    InspectOrbit {
        dyaw_tenths: i32,
        dpitch_tenths: i32,
    },
    /// Mouse wheel zoom delta while 3D Inspect mode is active (in thousandths of zoom multiplier).
    InspectZoom { delta_thousandths: i32 },
    /// Mouse click on one of the 5 StatusMenu top-bar tabs (`Mission|Map|Inventory|Skills|Badass`; lane A6, UNVERIFIED).
    SelectStatusTab(StatusMenuTab),
}

/// Typed `UI_StatusMenu` multi-tab and Maya Skills Tree actions emitted across the `Send`
/// simulation/host boundary (lane A6; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusMenuAction {
    /// Switch the active `UI_StatusMenu` tab (`MissionLog`, `Map`, `Inventory`, `Skills`, `BadassRank`).
    SetTab(StatusMenuTab),
    /// Cycle Maya's active skill tree (`-1` left, `+1` right) while on the `Skills` tab.
    SkillCycleTree(i8),
    /// Select an explicit Maya skill tree (`0` = Motion, `1` = Harmony, `2` = Cataclysm).
    SkillSelectTree(u8),
    /// Move the Maya Skills Tree cursor vertically (`-1` up toward Phaselock, `+1` down).
    SkillMoveCursor(i8),
    /// Allocate 1 skill point on the selected skill (or unlock Phaselock).
    SkillSpend,
    /// Refund all invested skill points (`R` / `skill_respec`).
    SkillRespec,
    /// Toggle 3-tree Overview mode (`Q` / `skill_overview`) on the Skills tab (lane SK2; UNVERIFIED).
    SkillToggleOverview,
    /// Pan the Tactical Map by integer steps (`dx`: left/right, `dy`: up/down; lane SM3; UNVERIFIED).
    MapPan { dx: i8, dy: i8 },
    /// Zoom the Tactical Map by integer steps (`+1` = zoom in, `-1` = zoom out; lane SM3; UNVERIFIED).
    MapZoom(i8),
    /// Toggle the Tactical Map legend (`Q`; lane SM3; UNVERIFIED).
    MapToggleLegend,
    /// Move Mission Log selection cursor (`-1` up, `+1` down; lane SM3; UNVERIFIED).
    MissionMoveSelection(i8),
    /// Track the currently selected mission in Mission Log (`Enter`; lane SM3; UNVERIFIED).
    MissionTrackSelected,
    /// Scroll the Mission Log description box by lines (`-3` PageUp, `+3` PageDown; lane SM3; UNVERIFIED).
    MissionScrollDescription(i8),
    /// Toggle Badass Rank Bonus Stats enabled/disabled (`Q`; lane SM3; UNVERIFIED).
    BadassToggleBonusStats,
    /// Switch active sub-panel on the Challenges / Badass Rank screen (`Left`/`Right`; lane SM3; UNVERIFIED).
    ChallengesTogglePanel,
    /// Move Challenges list selection cursor (`-1` up, `+1` down, page jumps; Wave 2; UNVERIFIED).
    ChallengesMoveSelection(i8),
}

/// One-shot Wave-2 gameplay action presses gathered since the last step (lane H-PLAY-SYNC, extended by G4/I2/P5).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayActions {
    /// Interact / use (`E`) was pressed since the last step.
    pub interact: bool,
    /// Reload (`R`) was pressed since the last step.
    pub reload: bool,
    /// Action skill / Phaselock (`F`) was pressed since the last step (also toggles 3D Inspect in Inventory).
    pub phaselock: bool,
    /// Direct 1-based weapon slot selection (`1`..=`4`) pressed since the last step (lane G4).
    pub slot_select: Option<u8>,
    /// Relative weapon slot cycle delta from mouse wheel since the last step (lane G4).
    pub slot_cycle: i32,
    /// Vendor/UI vertical selection delta (`-1` up via `W`/`ArrowUp`, `+1` down via `S`/`ArrowDown`; lane I2).
    pub ui_nav: i32,
    /// Inventory horizontal 2×2 spatial navigation delta (`-1` left via `A`/`ArrowLeft`, `+1` right via `D`/`ArrowRight`; lane P5).
    pub ui_nav_x: i32,
    /// Vendor/UI tab toggle (`Tab`, `A`/`D`, or `ArrowLeft`/`ArrowRight`; lane I2).
    pub ui_tab_toggle: bool,
    /// Vendor/UI confirm press (`Enter`; lane I2).
    pub ui_confirm: bool,
    /// Vendor/UI cancel/close press (`Escape`; lane I2).
    pub ui_cancel: bool,
    /// Inventory toggle press (`I`, or `Tab` when vendor menu is not open; lane INV2).
    pub ui_inventory_toggle: bool,
    /// Inventory panel switch (`A`/`D` or `ArrowLeft`/`ArrowRight`; legacy toggle fallback when `ui_nav_x == 0`; lane INV2).
    pub ui_panel_switch: bool,
    /// Inventory compare toggle (`C`; lane INV2).
    pub ui_compare: bool,
    /// Inventory backpack sort cycle (`PageDown` -> `+1`, `PageUp` -> `-1`; lane INV2/P5).
    pub ui_sort: i32,
    /// Inventory drop selected item (`Q` / `G`; lane INV2/P5).
    pub ui_drop: bool,
    /// Inventory non-destructive unequip (`U` / `Delete` / `Backspace`; lane P5).
    pub ui_unequip: bool,
    /// Inventory 3D Inspect mode toggle (`F`; lane P5).
    pub ui_inspect: bool,
    /// Inventory 3D Inspect keyboard zoom delta (`+` -> `+1`, `-` -> `-1`; lane P5).
    pub ui_zoom: i32,
    /// Inventory toggle Favorite mark (`V`; lane INV2).
    pub ui_mark_fav: bool,
    /// Inventory toggle Junk mark (`T` / `X`; lane INV2/P5).
    pub ui_mark_junk: bool,
    /// Direct StatusMenu tab hotkey (`KeyK`=Skills, `KeyM`=Map, `KeyL`=MissionLog, `KeyB`=BadassRank; lane A6, UNVERIFIED).
    pub ui_status_tab_hotkey: Option<StatusMenuTab>,
    /// StatusMenu tab cycle delta (`[`/`,`: `-1`, `]`/`.`: `+1`; lane A6, UNVERIFIED).
    pub ui_status_tab_cycle: i32,
    /// Spacebar confirm for Skills tab allocation without affecting Inventory/Vendor (lane A6, UNVERIFIED).
    pub ui_skill_confirm: bool,
    /// `KeyQ` overview toggle on the Skills tab without mutating Inventory Drop (lane SK2, UNVERIFIED).
    pub ui_skill_overview: bool,
    /// Grenade throw (`G`) pressed since the last step when no modal menu is open (lane WD-INT; UNVERIFIED).
    pub grenade_throw: bool,
    /// Melee strike (`V`) pressed since the last step when no modal menu is open (lane WD-INT; UNVERIFIED).
    pub melee: bool,
    /// Optional explicit Aim Down Sights (`RMB`) hold override (`Some(true)` = aiming, `Some(false)` = hip;
    /// `None` preserves existing `ActionBridge` / `set_ads_held` state; lane WD-INT, UNVERIFIED).
    pub ads_held: Option<bool>,
}

impl PlayActions {
    /// Constructs a [`PlayActions`] message with the three Wave-2 action flags (`slot_select: None`, `slot_cycle: 0`).
    pub const fn new(interact: bool, reload: bool, phaselock: bool) -> Self {
        Self {
            interact,
            reload,
            phaselock,
            slot_select: None,
            slot_cycle: 0,
            ui_nav: 0,
            ui_nav_x: 0,
            ui_tab_toggle: false,
            ui_confirm: false,
            ui_cancel: false,
            ui_inventory_toggle: false,
            ui_panel_switch: false,
            ui_compare: false,
            ui_sort: 0,
            ui_drop: false,
            ui_unequip: false,
            ui_inspect: false,
            ui_zoom: 0,
            ui_mark_fav: false,
            ui_mark_junk: false,
            ui_status_tab_hotkey: None,
            ui_status_tab_cycle: 0,
            ui_skill_confirm: false,
            ui_skill_overview: false,
            grenade_throw: false,
            melee: false,
            ads_held: None,
        }
    }

    /// True when any action press, weapon-slot change, vendor UI, inventory UI, or StatusMenu press is set.
    pub const fn any(&self) -> bool {
        self.interact
            || self.reload
            || self.phaselock
            || self.slot_select.is_some()
            || self.slot_cycle != 0
            || self.ui_nav != 0
            || self.ui_nav_x != 0
            || self.ui_tab_toggle
            || self.ui_confirm
            || self.ui_cancel
            || self.ui_inventory_toggle
            || self.ui_panel_switch
            || self.ui_compare
            || self.ui_sort != 0
            || self.ui_drop
            || self.ui_unequip
            || self.ui_inspect
            || self.ui_zoom != 0
            || self.ui_mark_fav
            || self.ui_mark_junk
            || self.ui_status_tab_hotkey.is_some()
            || self.ui_status_tab_cycle != 0
            || self.ui_skill_confirm
            || self.ui_skill_overview
            || self.grenade_throw
            || self.melee
            || self.ads_held.is_some()
    }
}

/// The player's input gathered by the host since the last step: the keys held now, the presses since the last step,
/// and the view turn in whole rotator units (65,536 per turn). The host turns mouse pixels into rotator units, so
/// the message carries no float and the simulation never sees a pixel.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PlayInput {
    pub forward: bool,
    pub back: bool,
    pub left: bool,
    pub right: bool,
    /// The fly camera's up and down (E and Q) and its fast key (Shift).
    pub up: bool,
    pub down: bool,
    pub fast: bool,
    /// Jump was pressed since the last step.
    pub jump: bool,
    /// The fly camera was toggled (F1) since the last step.
    pub toggle_fly: bool,
    /// The trigger (left mouse) is held (lane H4-WEAPON).
    pub fire: bool,
    /// Turn since the last step, rotator units: yaw right positive, pitch up positive.
    pub yaw: i32,
    pub pitch: i32,
}

/// Where the view is: an eye position in uu (Z-up) and a rotation, for the renderer to build its matrices from
/// through `crate::frame`.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewPose {
    pub eye: [f32; 3],
    pub rotation: Rotator,
    /// The view is the debugging fly camera, not the pawn's eye.
    pub fly: bool,
}

/// What the simulation gives the host after a step: everything the renderer may read.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Snapshot {
    /// Steps taken so far, this one included.
    pub step: u64,
    /// Simulated time so far: the sum of the real frame times the host passed in.
    pub sim_time: Duration,
    /// The drawable size the simulation last heard of.
    pub viewport: (u32, u32),
    /// The colour the frame is cleared to, linear RGBA. On an sRGB surface (the host asks for one when the adapter
    /// offers it, `crate::gpu`) the hardware encodes it, so the presented clear looks lighter than these numbers
    /// read as sRGB bytes would.
    pub clear: [f64; 4],
    /// The view to draw from, when the simulation has one (the play mode); `None` leaves the drawer's own camera.
    pub view: Option<ViewPose>,
    /// The simulation has nothing more to do (a scripted play run reached its script's end): the host stops.
    pub finished: bool,
    /// The last shot of the play mode's weapon, for the overlay (lane H4-WEAPON).
    pub shot: Option<ShotView>,
    /// The loaded world's placed pawns as its last tick left them, when the play mode runs on a world (lane
    /// H-WORLD); the drawer places their meshes from these and never writes back.
    pub pawns: Option<Vec<crate::world::PawnActor>>,
    /// One-shot first-person arms action triggered during this frame's steps (lane H-PLAY-SYNC; host stand-in,
    /// UNVERIFIED in game).
    pub arms_action: Option<ArmsAction>,
    /// Rich world pawn and loot-marker snapshots (role, alive/downed/dead pose state, visibility) for
    /// `PawnLayer::sync_snapshots` (lane H-PLAY-SYNC).
    pub pawn_snapshots: Option<Vec<WorldPawnSnapshot>>,
    /// Gameplay HUD summary (health, shield, ammo, down phase, interact prompt, mission/Phaselock state, world
    /// tick/halt status; lane H-PLAY-SYNC).
    pub hud: Option<HudSnapshot>,
    /// Headless or windowed Ruffle UI movie state (loaded handles, callback counts, watched ActionScript
    /// variables; lane H-PLAY-SYNC).
    pub ui: Option<UiSnapshot>,
    /// Non-fatal gameplay stops (`NotYet` refusals or subsystem errors) observed on this frame without swallowing
    /// (lane H-PLAY-SYNC).
    pub diagnostics: Vec<GameplayStop>,
    /// Currently equipped 0-based weapon slot index when Maya's 4-slot loadout is active (lane G4; UNVERIFIED).
    pub active_weapon_slot: Option<usize>,
    /// Camera-space first-person weapon/arms feel offset `(pos_uu, [pitch, yaw, roll]_rad)` from `WeaponFeel`
    /// (lane G4; UNVERIFIED).
    pub weapon_feel_offset: ([f32; 3], [f32; 3]),
    /// Newly fired projectile/pellet VFX endpoints from this frame's steps (lane G4; UNVERIFIED).
    pub shot_vfx: Vec<ShotVfxEvent>,
    /// Active 3D Phaselock orb for `VfxState::set_phaselock_orb` (lane G4; UNVERIFIED).
    pub phaselock_orb: Option<PhaselockOrb>,
    /// Compact active weapon + Phaselock HUD summary for first-person rendering (lane G4; UNVERIFIED).
    pub loadout_hud: Option<LoadoutHudView>,
    /// Dynamic door world-matrix & collision state updates emitted during this frame's steps (lane I1; UNVERIFIED).
    pub door_updates: Vec<DoorTransformUpdate>,
    /// One-shot door open/close audio cues emitted during this frame's steps (lane I1; UNVERIFIED).
    pub door_audio_cues: Vec<DoorAudioCue>,
    /// Active interaction prompt banner shown in lower-center screen (merging aimed door prompt and
    /// `hud.target_prompt`; lane I1; UNVERIFIED).
    pub interact_prompt: Option<String>,
    /// One-shot audio cues for chests, loot pickups, and vending machines emitted on this frame (lane I2; UNVERIFIED).
    pub world_audio_cues: Vec<WorldAudioCue>,
    /// Dynamic GPU placement transform updates for animated placed loot containers (lane I2; UNVERIFIED).
    pub loot_transform_updates: Vec<LootTransformUpdate>,
    /// Active 3D Borderlands vertical rarity light beams for spawned ground pickups (lane I2; UNVERIFIED).
    pub loot_beams: Vec<LootBeamVisual>,
    /// Active interactive vendor shop overlay view while shopping, or `None` during normal play (lane I2; UNVERIFIED).
    pub vendor_ui: Option<VendorOverlayView>,
    /// Active interactive inventory & backpack overlay view while open, or `None` during normal play (zero-clone
    /// `Arc` cached by `InventoryState::revision`; lanes INV2/P2/P5, UNVERIFIED).
    pub inventory_ui: Option<Arc<InventoryOverlayView>>,
    /// Monotonic revision counter incremented whenever Maya's 4-slot loadout changes (pickup/buy/sell) so
    /// `PlayDrawer` rebuilds changed 3D Gestalt weapon slots seamlessly (lane I2; UNVERIFIED).
    pub loadout_revision: u64,
    /// Updated loadout slots sent ONLY on frames where `loadout_revision` advanced so `PlayDrawer` can rebuild
    /// changed 3D Gestalt weapons without per-frame cloning overhead (lane I2; UNVERIFIED).
    pub loadout_slots_sync: Option<Vec<LoadoutSlot>>,
    /// Updated Mission Log tab view emitted by the interactive Sanctuary slice controller when its revision
    /// advances (`None` when unchanged or no Sanctuary slice mission is attached; lane SL3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub mission_log_view: Option<MissionLogTabView>,
    /// Active top-right HUD mission tracker payload from the interactive Sanctuary slice controller
    /// (lane SL3; **UNVERIFIED** host stand-in).
    pub mission_tracker: Option<MissionTrackerState>,
    /// Live interactive play down/respawn phase (`DownPhase::Alive` by default; lane SL3; **UNVERIFIED**).
    pub down_phase: DownPhase,
    /// Remaining FFYL bleed-out fraction in `0.0..=1.0` while `down_phase == DownPhase::Downed`, or `None`
    /// otherwise (lane SL3; **UNVERIFIED**).
    pub ffyl_remaining_ratio: Option<f32>,
    /// True while the Second Wind flash banner is active (lane SL3; **UNVERIFIED**).
    pub second_wind_active: bool,
    /// Optional top-center transient status toast text (mission accepted/completed, FFYL, Second Wind, New-U;
    /// lane SL3; **UNVERIFIED**).
    pub status_toast: Option<String>,
    /// Optional FFYL sub-prompt override (e.g. `"HOLD [E] TO GIVE UP"` with progress bar while holding Give Up;
    /// `None` preserves native Scaleform `"Get a Kill to Revive!"`; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub injured_tip: Option<String>,
    /// Progressive GPU post-process parameters for FFYL / Bleed-Out / Death Cam / New-U / Second Wind
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub down_post_process: DownPostProcessParams,
    /// Camera eye-height, Dutch roll, and 3rd-person death camera pull-back overlay for the current down phase
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub down_camera: DownCameraOverlay,
    /// Active interactive Pause Menu state when open, or `None` during normal play (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub pause_menu: Option<PauseMenuState>,
    /// Updated Badass Rank / Challenges tab view populated from extracted `Startup.upk` `ChallengeDefinition`
    /// exports (`Some` only when revision advances; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub badass_rank_view: Option<BadassRankTabView>,
    /// World-space floating combat damage numbers emitted by live elemental combat (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub floating_damage: Vec<FloatingDamageView>,
    /// World-space overhead enemy health/shield/status bars for live combatants (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub enemy_health_bars: Vec<OverheadEnemyBarView>,
    /// Optional translucent bottom-center NPC dialog subtitle banner (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub dialog_subtitle: Option<DialogSubtitleView>,
    /// Active native Front-End Main Menu / Character Select state when open (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub front_end_menu: Option<FrontEndMenuState>,
    /// Explicit one-shot Wwise gameplay audio cues (crit, hit, kill, mission, skill, fast travel;
    /// lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub extra_audio_cues: Vec<PlayAudioCue>,
    /// Elemental VFX hint for the active weapon's shot tracers/muzzle/sparks (lane WAB-INT,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub vfx_element_hint: Option<VfxElement>,
    /// One-shot expanding elemental nova bursts `(center_world, element, radius_uu)` for Helios,
    /// Ruin, and status effects (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub elemental_bursts: Vec<([f32; 3], VfxElement, f32)>,
    /// Live rotating Borderlands-style minimap state (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub minimap: Option<MinimapOverlayState>,
    /// Reticle hitmarker confirmation state around screen center (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub hitmarker: Option<HitmarkerOverlayState>,
    /// Directional incoming-damage warning arcs around the reticle ring (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub directional_damage: Vec<DirectionalDamageArc>,
    /// Floating `+XP` kill/mission popups near the bottom-center XP bar (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub xp_popups: Vec<XpPopupEntry>,
    /// Celebratory `"LEVEL UP!"` banner state across upper-center screen (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub level_up_banner: Option<LevelUpBannerState>,
    /// First-person ADS / melee / grenade viewmodel pose weights (lane WD-INT / WD1; **UNVERIFIED** host stand-in).
    pub combat_viewmodel_pose: CombatViewmodelPose,
    /// Native `UI_HUD.HUD` 6-Vault-Hunter class icon, active drain, buff slots, and shield-break pulse
    /// (lane WD-INT / WD7; **UNVERIFIED** host stand-in for non-Siren classes).
    pub hud_skill_class: Option<Bl2HudSkillClassOverlay>,
    /// Live thrown grenade render samples `(pos, element, is_child)` (lane WD-INT / WD1; **UNVERIFIED** host stand-in).
    pub active_grenades: Vec<([f32; 3], VfxElement, bool)>,
    /// Smoothly interpolated ADS horizontal FOV in degrees (`None` when hip-firing; lane WD-INT / WD1; **UNVERIFIED**).
    pub effective_fov_deg: Option<f32>,
    /// Current / maximum player grenade counts `(current, max)` for live HUD synchronization (lane WD-INT; **UNVERIFIED**).
    pub grenade_counts: Option<(u32, u32)>,
    /// Active full-screen magnifying scope optic overlay state (`None` when hip-firing, iron-sighting, or modal open;
    /// lane WE-INT / WE2; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
    pub scope_overlay: Option<ScopeOverlayState>,
    /// True when the 1st-person arms + weapon viewmodel should be hidden (Front-End menu or magnifying scope zoom;
    /// lane WE-INT / WE1; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
    pub hide_viewmodel_for_scope: bool,
    /// True when the hip-fire crosshair should be suppressed while aiming down sights
    /// (`ads_state.should_hide_hip_crosshair()`; lane WE-INT / WE1; **UNVERIFIED** host stand-in presentation).
    pub hide_hip_crosshair: bool,
    /// Live Front-End `Menumap` 3rd-person Vault Hunter podium placement `(feet_world_uu, rotation)` for
    /// `PlayDrawer::draw_world` (`None` during live play or when no `MenuStageLayout` is attached; lane WE-INT / WE3;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
    pub menu_podium_avatar: Option<([f32; 3], Rotator)>,
    /// Ground-loot comparison item card shown via native `UI_HUD.HUD` (`p1.outerequip.equipcard`) while
    /// aiming at a ground pickup (lane WFG-INT / WF5; AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in presentation).
    pub ground_loot_card: Option<crate::hud_movie::HudGroundLootCardView>,
    /// Active Vault Hunter class displayed on `Menumap`'s live 3D `PlayerStandIn_2` podium (defaults to
    /// `VaultHunterClass::Siren`; lane WFG-INT / WF2; AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub active_podium_class: crate::pause_movie::VaultHunterClass,
    /// Active Wwise zone music track (`None`, `Menumap`, `Sanctuary`, `Combat`; lane WFG-INT / WF3;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub zone_music_track: crate::audio::cues::ZoneMusicTrack,
    /// Fast Travel blue warp-tunnel opacity in `0.0..=1.0` driven by `FastTravelWarpState` before
    /// cross-map `MapTransitionRequest` handoff (lane WFG-INT / WG1; AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub fast_travel_warp_alpha: f32,
    /// Animated 3D loot-chest lid kinematic transform updates from `LootContainerRegistry::collect_transform_updates`
    /// (lane WFG-INT / WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub loot_container_updates: Vec<crate::interact::LootContainerTransformUpdate>,
    /// One-shot transient GPU muzzle/elemental flash dynamic light `(world_pos_uu, linear_rgb)` emitted on
    /// frames a weapon fires (lane WFG-INT / WF4; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub muzzle_light_flash: Option<([f32; 3], [f32; 3])>,
    /// Optional non-Sanctuary biome atmosphere lighting/fog tint hint (`None` on `Sanctuary_P` and `Menumap`
    /// so hub & title screen visuals stay byte-identical; lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub biome_atmosphere: Option<BiomeAtmosphereHint>,
    /// World-space campaign NPC `!`/`?` markers for the active map from `CampaignMissionRunner`
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub campaign_npc_markers: Vec<NpcWorldMarker>,
    /// Active campaign mission tracker `(title, objective_lines)` from `CampaignMissionRunner`
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub campaign_tracker_lines: Option<(String, Vec<String>)>,
    /// Deployed Action Skill world actor (Axton Sabre Turret, Zer0 Decoy, or Gaige Deathtrap) from
    /// `skill_effects::ActionSkillRuntime::deployed_actor()` for 3D digistruct proxy rendering
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub deployed_actor: Option<(ActionSkillArchetype, DeployedActorState)>,
    /// Procedural 3D render proxies for all Catch-A-Ride vehicles deployed on the active map
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub vehicle_proxies: Vec<VehicleRenderProxy>,
    /// Compact driving HUD readout while seated in a Catch-A-Ride vehicle, or `None` on foot
    /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub driving_vehicle_hud: Option<DrivingVehicleHudSnapshot>,
    /// Native `p1.WorldDiscovery` zone arrival banner state (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub world_discovery: Option<WorldDiscoveryHudState>,
    /// Native `p1.minimapEcho.echo` ECHO caller portrait popup state (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub echo_caller: Option<EchoCallerHudState>,
    /// Optional `.bik` movie stem (e.g. `"VO_Ep2_Pt1_01_echo_Angel"`) for the active Angel/Lilith
    /// VoG ECHO transmission (`PlayDrawer` streams live Bink 2 frames when available; **UNVERIFIED**).
    pub echo_vog_movie: Option<String>,
    /// Native `p1.MissionNotifications` mission acceptance/update/completion fanfare state
    /// (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub mission_fanfare: Option<MissionFanfareHudState>,
    /// Native `p1.init` Chapter 1 ECHO HUD digistruct bootup state (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub hud_bootup: Option<HudBootupHudState>,
    /// Graphic-novel freeze-frame boss intro splash card overlay view (lane STORY-C3, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub boss_intro_card: Option<BossIntroCardView>,
    /// Visible cooked 3D opening-campaign story NPCs, enemies, and bosses for `StoryActorLayer`
    /// (lane STORY-C3, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub story_actors: Vec<StoryActorDrawInstance>,
    /// Queued Wwise ECHO / NPC voice-over dialog requests emitted this step (lane STORY-C3,
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub story_dialog_requests: Vec<DialogLineRequest>,
    /// 3D-spatialized one-shot Wwise world SFX events emitted by the opening campaign controller
    /// this step (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub story_world_sfx_events: Vec<StoryWorldSfxEvent>,
    /// True when the player is actively sprinting (drives unarmed `1st_Person_Unarmed.Sprint` hands).
    pub player_sprinting: bool,
    /// True once the ECHO HUD has booted (always `true` outside fresh pre-ECHO `Glacial_P`).
    pub hud_booted: bool,
    /// One-shot Maya Phaselock & 3-tree capstone 3D VFX events drained from `skill_effects::ActionSkillRuntime`
    /// and host Phaselock (`spawn_phaselock_cast_fx`, `spawn_phaselock_miss_fizzle`, `spawn_converge_pull`,
    /// `spawn_helios_flare`, `spawn_cloud_kill`, `spawn_ruin_burst`, `spawn_sweet_release_orbs`;
    /// lane W3-INTEGRATION-HOST, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub maya_vfx_events: Vec<MayaVfxEvent>,
    /// Visible 3D world dropped & perched container loot pickups for `WorldPickupMeshLayer`
    /// (lane W5-INT / W5-5; **UNVERIFIED** host presentation).
    pub loot_pickups_3d: Vec<LootPickup3dVisual>,
    /// Opening Chapter 1 `Glacial_P` fade-from-white overlay opacity in `0.0..=1.0` (`SeqAct_CameraFade_2`,
    /// `5.0 s`; lane W5-INT / W5-4; **UNVERIFIED**).
    pub opening_fade_from_white_alpha: f32,
    /// True while Claptrap's eye is missing during Chapter 1's `BLINDSIDED` beat (`ToggleEyeOff` -> eye return;
    /// lane W5-INT / W5-4; **UNVERIFIED**).
    pub claptrap_blinded: bool,
    /// Active equipped weapon manufacturer name (e.g. `"Dahl"`, `"Maliwan"`) for per-manufacturer native
    /// reload clips and `PlayerViewOffset` lookup (lane W5-INT / W5-2; **UNVERIFIED**).
    pub active_weapon_manufacturer: Option<String>,
    /// Active equipped weapon's effective reload duration in seconds for native reload clip time-scaling
    /// (lane W5-INT / W5-2; **UNVERIFIED**).
    pub active_reload_duration_secs: Option<f32>,
    /// Smoothed Aim Down Sights blend weight in `0.0..=1.0` driving native `Sight_Idle` / `Sight_Walk_F`
    /// blending (lane W5-INT / W5-2; **UNVERIFIED**).
    pub active_ads_blend: f32,
    /// Grounded horizontal walk speed blend in `0.0..=1.0` driving native `Sight_Idle` -> `Sight_Walk_F`
    /// blending while aiming (lane W5-INT / W5-2; **UNVERIFIED**).
    pub active_walk_blend: f32,
    /// Active cooked Matinee director camera cut (`CameraActor` pose, `FOVAngle`, `Fade`, and
    /// `ColorScale`) driving cinematic camera override in [`crate::play::PlayDrawer`]
    /// (lane W6B-INT-WIRE-ALL; **UNVERIFIED** host handoff).
    pub matinee_director_camera: Option<crate::world::matinee::DirectorCameraState>,
    /// Active cooked Eye-Rip Matinee RGB color scale override for Wave G2-2 `PlayDrawer`
    /// (`None` outside the Eye-Rip cutscene; **UNVERIFIED**).
    pub eye_rip_color_scale: Option<[f32; 3]>,
    /// True while Claptrap's shelter ceiling rotating fan is hidden during the Eye-Rip ambush
    /// (`SeqAct_ToggleHidden`; **UNVERIFIED**).
    pub hide_rotating_fan: bool,
    /// True while Claptrap's eye-socket sparks VFX should emit after `ToggleEyeOff` (`UNVERIFIED`).
    pub eye_sparks_active: bool,
    /// True when cooked Matinee `AkEvent` authority is active for Eye-Rip audio so `PlayDrawer`
    /// avoids double-firing procedural fallback cues (**UNVERIFIED**).
    pub has_cooked_eye_rip_audio_authority: bool,
    /// Sky-visibility outdoor weather exposure in `0.0..=1.0` (`0.0` under shelter roof, `1.0` open sky;
    /// **UNVERIFIED**).
    pub weather_exposure: f32,
    /// Active floor material/mesh [`crate::audio::FootstepSurface`] derived from `Mover::ground_source()`
    /// (**UNVERIFIED**).
    pub footstep_surface: crate::audio::FootstepSurface,
    /// Monotonic gameplay level-up counter incremented on real level-ups for native `Bl2HudState`
    /// `p1.levelup` triggers (**UNVERIFIED**).
    pub level_up_count: u32,
    /// True while the Pause -> Options submenu is open inside the Pause Menu (**UNVERIFIED**).
    pub pause_options_open: bool,
    /// Live Pause -> Options submenu state when `pause_options_open` is true (**UNVERIFIED**).
    pub pause_options_menu: Option<crate::pause_movie::OptionsMenuState>,
    /// World-space `(pos_uu, yaw_rad)` of dropped 3D `ClaptrapEye` quest pickup after Knuckle Dragger
    /// defeat and before pickup (**UNVERIFIED**).
    pub claptrap_eye_pickup_pose: Option<([f32; 3], f32)>,
    /// Optional per-actor pose/clock/combat-role/held-prop overrides for `StoryActorLayer`
    /// (`(actor_id, StoryActorPoseOverride)`; **UNVERIFIED**).
    pub story_actor_pose_overrides: Vec<(String, crate::story_actors::StoryActorPoseOverride)>,
}

/// One-shot Maya Siren Phaselock & 3-tree capstone 3D VFX dispatch event forwarded across the
/// `Send` [`Snapshot`] boundary to [`crate::vfx::VfxState`] (lane W3-INTEGRATION-HOST, AI-assisted
/// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub enum MayaVfxEvent {
    PhaselockCast {
        center: [f32; 3],
        radius_uu: f32,
    },
    PhaselockMiss {
        position: [f32; 3],
        forward: [f32; 3],
    },
    ConvergePull {
        center: [f32; 3],
        pull_radius_uu: f32,
        pulled_positions: Vec<[f32; 3]>,
    },
    HeliosFlare {
        center: [f32; 3],
        radius_uu: f32,
    },
    CloudKill {
        center: [f32; 3],
        radius_uu: f32,
        duration_sec: f32,
    },
    RuinBurst {
        center: [f32; 3],
        radius_uu: f32,
    },
    SweetReleaseOrbs {
        origin: [f32; 3],
        target: [f32; 3],
        orb_count: usize,
    },
}

/// Compact driving telemetry HUD snapshot emitted while the player is driving a Catch-A-Ride vehicle
/// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct DrivingVehicleHudSnapshot {
    pub chassis_label: String,
    pub turret_label: String,
    pub speed_uu: f32,
    pub boost_fuel: f32,
    pub boost_active: bool,
    pub health: f32,
    pub max_health: f32,
}

fn default_down_camera() -> DownCameraOverlay {
    DownCameraOverlay {
        eye_height_uu: STANDING_EYE_HEIGHT,
        roll_radians: 0.0,
        pull_back_uu: 0.0,
        pull_up_uu: 0.0,
        orbit_yaw_radians: 0.0,
    }
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            step: 0,
            sim_time: Duration::ZERO,
            viewport: (0, 0),
            clear: STUB_CLEAR,
            view: None,
            finished: false,
            shot: None,
            pawns: None,
            arms_action: None,
            pawn_snapshots: None,
            hud: None,
            ui: None,
            diagnostics: Vec::new(),
            active_weapon_slot: None,
            weapon_feel_offset: ([0.0; 3], [0.0; 3]),
            shot_vfx: Vec::new(),
            phaselock_orb: None,
            loadout_hud: None,
            door_updates: Vec::new(),
            door_audio_cues: Vec::new(),
            interact_prompt: None,
            world_audio_cues: Vec::new(),
            loot_transform_updates: Vec::new(),
            loot_beams: Vec::new(),
            vendor_ui: None,
            inventory_ui: None,
            loadout_revision: 0,
            loadout_slots_sync: None,
            mission_log_view: None,
            mission_tracker: None,
            down_phase: DownPhase::Alive,
            ffyl_remaining_ratio: None,
            second_wind_active: false,
            status_toast: None,
            injured_tip: None,
            down_post_process: DownPostProcessParams::default(),
            down_camera: default_down_camera(),
            pause_menu: None,
            badass_rank_view: None,
            floating_damage: Vec::new(),
            enemy_health_bars: Vec::new(),
            dialog_subtitle: None,
            front_end_menu: None,
            extra_audio_cues: Vec::new(),
            vfx_element_hint: None,
            elemental_bursts: Vec::new(),
            minimap: None,
            hitmarker: None,
            directional_damage: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            combat_viewmodel_pose: CombatViewmodelPose::default(),
            hud_skill_class: None,
            active_grenades: Vec::new(),
            effective_fov_deg: None,
            grenade_counts: None,
            scope_overlay: None,
            hide_viewmodel_for_scope: false,
            hide_hip_crosshair: false,
            menu_podium_avatar: None,
            ground_loot_card: None,
            active_podium_class: crate::pause_movie::VaultHunterClass::Siren,
            zone_music_track: crate::audio::cues::ZoneMusicTrack::None,
            fast_travel_warp_alpha: 0.0,
            loot_container_updates: Vec::new(),
            muzzle_light_flash: None,
            biome_atmosphere: None,
            campaign_npc_markers: Vec::new(),
            campaign_tracker_lines: None,
            deployed_actor: None,
            vehicle_proxies: Vec::new(),
            driving_vehicle_hud: None,
            world_discovery: None,
            echo_caller: None,
            echo_vog_movie: None,
            mission_fanfare: None,
            hud_bootup: None,
            boss_intro_card: None,
            story_actors: Vec::new(),
            story_dialog_requests: Vec::new(),
            story_world_sfx_events: Vec::new(),
            player_sprinting: false,
            hud_booted: true,
            maya_vfx_events: Vec::new(),
            loot_pickups_3d: Vec::new(),
            opening_fade_from_white_alpha: 0.0,
            claptrap_blinded: false,
            active_weapon_manufacturer: None,
            active_reload_duration_secs: None,
            active_ads_blend: 0.0,
            active_walk_blend: 0.0,
            matinee_director_camera: None,
            eye_rip_color_scale: None,
            hide_rotating_fan: false,
            eye_sparks_active: false,
            has_cooked_eye_rip_audio_authority: false,
            weather_exposure: 1.0,
            footstep_surface: crate::audio::FootstepSurface::Concrete,
            level_up_count: 0,
            pause_options_open: false,
            pause_options_menu: None,
            claptrap_eye_pickup_pose: None,
            story_actor_pose_overrides: Vec::new(),
        }
    }
}

/// One newly fired pellet's world endpoint and optional hit normal for spawning muzzle flash, tracer, and impact
/// spark 3D VFX in `PlayDrawer` (lane G4; **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotVfxEvent {
    /// World-space end point of the bullet ray (hit point or max-range point, uu).
    pub end_point: [f32; 3],
    /// World-space surface normal if the pellet struck geometry or a pawn.
    pub hit_normal: Option<[f32; 3]>,
    /// Active weapon family (scales muzzle flash intensity/size).
    pub weapon_family: WeaponFamily,
    /// True on the first pellet of a trigger pull so multi-pellet shotguns spawn one muzzle flash + N tracers.
    pub primary_pellet: bool,
}

/// Compact first-person weapon loadout + Phaselock HUD data sent over the `Send` snapshot boundary (lanes G4/U4;
/// **UNVERIFIED**).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LoadoutHudView {
    pub slot_index: usize,
    pub slot_count: usize,
    pub title: String,
    pub manufacturer: String,
    pub weapon_type: String,
    pub weapon_family: WeaponFamily,
    pub rarity_name: String,
    pub rarity_color: [f32; 3],
    pub ammo_in_clip: Option<i32>,
    pub ammo_clip_size: Option<i32>,
    pub ammo_reserve: Option<i32>,
    pub reloading: bool,
    pub crosshair_bloom: f32,
    pub phaselock_label: String,
    pub phaselock: PhaselockHudState,
}

/// Active Phaselock status surfaced on [`HudSnapshot`] (lane H-PLAY-SYNC, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PhaselockHudState {
    pub active_target: Option<String>,
    pub state_name: Option<String>,
    pub lifted: bool,
    pub on_cooldown: bool,
    pub duration_seconds: Option<f32>,
    pub cooldown_remaining: Option<f32>,
    pub cooldown_max: Option<f32>,
}

/// Plain-data gameplay HUD state carried across the `Send` snapshot boundary (lane H-PLAY-SYNC; host stand-in,
/// UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct HudSnapshot {
    pub health: Option<f32>,
    pub max_health: Option<f32>,
    pub shield: Option<f32>,
    pub max_shield: Option<f32>,
    /// Live player experience level read from `WillowPlayerReplicationInfo.ExpLevel` (`None` when unavailable;
    /// **UNVERIFIED** host read).
    pub exp_level: Option<i32>,
    pub ammo_in_clip: Option<i32>,
    pub ammo_clip_size: Option<i32>,
    pub ammo_total: Option<i32>,
    pub reloading: bool,
    pub down_phase: DownPhase,
    pub bleedout_remaining: f32,
    pub target_prompt: Option<String>,
    pub interact_status: Option<String>,
    pub mission_status: Option<String>,
    pub phaselock: Option<PhaselockHudState>,
    pub active_arms_action: Option<ArmsAction>,
    pub world_ticks: u64,
    pub world_halted: Option<String>,
    /// Active aimed or recently-damaged enemy target bar for native `UI_HUD.HUD` `p1.ring`
    /// (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host gating).
    pub target_enemy_hud: Option<TargetEnemyHudState>,
    /// Active engaged boss bar for native `UI_HUD.HUD` `p1.bossModule`
    /// (lane UI-PARITY-A, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host gating).
    pub boss_enemy_hud: Option<BossEnemyHudState>,
}

/// One loaded Ruffle movie's status in [`UiSnapshot`] (lane H-PLAY-SYNC).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovieStatus {
    pub handle: u64,
    pub path: String,
    pub paused: bool,
    pub frames_stepped: u64,
}

/// Plain-data Ruffle UI state carried across the `Send` snapshot boundary (lane H-PLAY-SYNC, UNVERIFIED in game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct UiSnapshot {
    pub backend_wgpu: bool,
    pub movies: Vec<MovieStatus>,
    pub total_callbacks: u64,
    pub last_step_callbacks: u64,
    pub post_widget_init_due: bool,
    /// Watched ActionScript variables (`path -> value`), in deterministic sorted order.
    pub variables: DetMap<String, AsValue>,
    /// Last non-fatal UI error or `NotYet` notice, if any.
    pub last_error: Option<String>,
}

/// One non-fatal subsystem stop (`NotYet` or error) surfaced on [`Snapshot::diagnostics`] without swallowing.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameplayStop {
    pub step: u64,
    pub subsystem: String,
    pub not_yet: bool,
    pub partial_writes: bool,
    pub message: String,
}

/// The last shot, as the overlay draws it: where it hit and how long ago.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShotView {
    /// The impact point, uu, when the ray hit something.
    pub impact: Option<[f32; 3]>,
    /// Simulation steps since it fired (0: on this frame's last step).
    pub age_steps: u64,
    /// It fired during this frame's steps.
    pub this_frame: bool,
    /// Its damage is a number (else `NotYet`).
    pub damage_known: bool,
}

/// Why a step failed. The host stops the frame loop and exits with an error.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SimError {
    pub message: String,
}

impl fmt::Display for SimError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "simulation step failed: {}", self.message)
    }
}

impl std::error::Error for SimError {}

/// One simulation the host can step, on the thread that owns it.
pub trait Simulation {
    /// Applies `commands`, advances by `real_dt` and returns what to draw.
    fn step(&mut self, commands: &[HostCommand], real_dt: Duration) -> Result<Snapshot, SimError>;
}

/// The clear colour of the stub world: a dark blue-grey, so a presented frame is told apart from a black window.
pub const STUB_CLEAR: [f64; 4] = [0.05, 0.07, 0.10, 1.0];

/// Stands in for the world until H2: no objects, no packages read.
#[derive(Debug, Clone, Default)]
pub struct StubWorld {
    step: u64,
    sim_time: Duration,
    viewport: (u32, u32),
}

impl StubWorld {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Simulation for StubWorld {
    fn step(&mut self, commands: &[HostCommand], real_dt: Duration) -> Result<Snapshot, SimError> {
        for command in commands {
            if let HostCommand::Resized { width, height } = *command {
                self.viewport = (width, height);
            }
        }
        self.step = self.step.saturating_add(1);
        self.sim_time = self.sim_time.saturating_add(real_dt);
        Ok(Snapshot {
            step: self.step,
            sim_time: self.sim_time,
            viewport: self.viewport,
            clear: STUB_CLEAR,
            view: None,
            finished: false,
            shot: None,
            pawns: None,
            arms_action: None,
            pawn_snapshots: None,
            hud: None,
            ui: None,
            diagnostics: Vec::new(),
            active_weapon_slot: None,
            weapon_feel_offset: ([0.0; 3], [0.0; 3]),
            shot_vfx: Vec::new(),
            phaselock_orb: None,
            loadout_hud: None,
            door_updates: Vec::new(),
            door_audio_cues: Vec::new(),
            interact_prompt: None,
            world_audio_cues: Vec::new(),
            loot_transform_updates: Vec::new(),
            loot_beams: Vec::new(),
            vendor_ui: None,
            inventory_ui: None,
            loadout_revision: 0,
            loadout_slots_sync: None,
            mission_log_view: None,
            mission_tracker: None,
            down_phase: DownPhase::Alive,
            ffyl_remaining_ratio: None,
            second_wind_active: false,
            status_toast: None,
            injured_tip: None,
            down_post_process: DownPostProcessParams::default(),
            down_camera: default_down_camera(),
            pause_menu: None,
            badass_rank_view: None,
            floating_damage: Vec::new(),
            enemy_health_bars: Vec::new(),
            dialog_subtitle: None,
            front_end_menu: None,
            extra_audio_cues: Vec::new(),
            vfx_element_hint: None,
            elemental_bursts: Vec::new(),
            minimap: None,
            hitmarker: None,
            directional_damage: Vec::new(),
            xp_popups: Vec::new(),
            level_up_banner: None,
            combat_viewmodel_pose: CombatViewmodelPose::default(),
            hud_skill_class: None,
            active_grenades: Vec::new(),
            effective_fov_deg: None,
            grenade_counts: None,
            scope_overlay: None,
            hide_viewmodel_for_scope: false,
            hide_hip_crosshair: false,
            menu_podium_avatar: None,
            ground_loot_card: None,
            active_podium_class: crate::pause_movie::VaultHunterClass::Siren,
            zone_music_track: crate::audio::cues::ZoneMusicTrack::None,
            fast_travel_warp_alpha: 0.0,
            loot_container_updates: Vec::new(),
            muzzle_light_flash: None,
            biome_atmosphere: None,
            campaign_npc_markers: Vec::new(),
            campaign_tracker_lines: None,
            deployed_actor: None,
            vehicle_proxies: Vec::new(),
            driving_vehicle_hud: None,
            world_discovery: None,
            echo_caller: None,
            echo_vog_movie: None,
            mission_fanfare: None,
            hud_bootup: None,
            boss_intro_card: None,
            story_actors: Vec::new(),
            story_dialog_requests: Vec::new(),
            story_world_sfx_events: Vec::new(),
            player_sprinting: false,
            hud_booted: true,
            maya_vfx_events: Vec::new(),
            loot_pickups_3d: Vec::new(),
            opening_fade_from_white_alpha: 0.0,
            claptrap_blinded: false,
            active_weapon_manufacturer: None,
            active_reload_duration_secs: None,
            active_ads_blend: 0.0,
            active_walk_blend: 0.0,
            matinee_director_camera: None,
            ..Snapshot::default()
        })
    }
}

/// Clamps a `Duration` frame step safely against `max_dt` (returns `Duration::ZERO` when
/// `max_dt` is zero; **UNVERIFIED** host guard).
pub fn clamp_step_dt(real_dt: Duration, max_dt: Duration) -> Duration {
    real_dt.min(max_dt)
}

/// Sanitizes an `f32` simulation delta against non-finite (`NaN`/`±inf`), negative, or
/// excessively large values (**UNVERIFIED** host guard).
pub fn sanitize_dt_secs(dt_sec: f32, max_dt_sec: f32) -> f32 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 || !max_dt_sec.is_finite() || max_dt_sec <= 0.0 {
        return 0.0;
    }
    dt_sec.min(max_dt_sec)
}

// The message types must stay `Send` (D18): checked at compile time.
const _: fn() = || {
    fn is_send<T: Send>() {}
    is_send::<HostCommand>();
    is_send::<PlayActions>();
    is_send::<Snapshot>();
    is_send::<HudSnapshot>();
    is_send::<UiSnapshot>();
    is_send::<GameplayStop>();
    is_send::<ShotVfxEvent>();
    is_send::<LoadoutHudView>();
    is_send::<DoorTransformUpdate>();
    is_send::<DoorAudioCue>();
    is_send::<WorldAudioCue>();
    is_send::<LootBeamVisual>();
    is_send::<LootPickup3dVisual>();
    is_send::<LootTransformUpdate>();
    is_send::<MayaVfxEvent>();
    is_send::<VendorOverlayView>();
    is_send::<InventoryOverlayView>();
    is_send::<InventoryMouseCommand>();
    is_send::<StatusMenuTab>();
    is_send::<StatusMenuAction>();
    is_send::<MissionLogTabView>();
    is_send::<MissionTrackerState>();
    is_send::<BadassRankTabView>();
    is_send::<DownPostProcessParams>();
    is_send::<DownCameraOverlay>();
    is_send::<PauseMenuState>();
    is_send::<FrontEndMenuState>();
    is_send::<FloatingDamageView>();
    is_send::<OverheadEnemyBarView>();
    is_send::<DialogSubtitleView>();
    is_send::<PlayAudioCue>();
    is_send::<VfxElement>();
    is_send::<MinimapOverlayState>();
    is_send::<HitmarkerOverlayState>();
    is_send::<DirectionalDamageArc>();
    is_send::<XpPopupEntry>();
    is_send::<LevelUpBannerState>();
    is_send::<CombatViewmodelPose>();
    is_send::<Bl2HudSkillClassOverlay>();
    is_send::<TargetEnemyHudState>();
    is_send::<BossEnemyHudState>();
    is_send::<ScopeOverlayState>();
    is_send::<BiomeAtmosphereHint>();
    is_send::<NpcWorldMarker>();
    is_send::<ActionSkillArchetype>();
    is_send::<DeployedActorState>();
    is_send::<VehicleRenderProxy>();
    is_send::<DrivingVehicleHudSnapshot>();
    is_send::<WorldDiscoveryHudState>();
    is_send::<EchoCallerHudState>();
    is_send::<MissionFanfareHudState>();
    is_send::<HudBootupHudState>();
    is_send::<BossIntroCardView>();
    is_send::<StoryActorDrawInstance>();
    is_send::<crate::story_actors::StoryActorPoseOverride>();
    is_send::<crate::audio::FootstepSurface>();
    is_send::<DialogLineRequest>();
    is_send::<SimError>();
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_counts_steps_and_time() {
        let mut world = StubWorld::new();
        let a = world.step(&[], Duration::from_millis(16)).unwrap();
        let b = world.step(&[], Duration::from_millis(17)).unwrap();
        assert_eq!((a.step, b.step), (1, 2));
        assert_eq!(b.sim_time, Duration::from_millis(33));
        assert_eq!(b.clear, STUB_CLEAR);
    }

    #[test]
    fn the_stub_keeps_the_last_resize() {
        let mut world = StubWorld::new();
        let commands = [
            HostCommand::Resized { width: 640, height: 480 },
            HostCommand::Resized { width: 800, height: 600 },
        ];
        assert_eq!(world.step(&commands, Duration::ZERO).unwrap().viewport, (800, 600));
        assert_eq!(world.step(&[HostCommand::CloseRequested], Duration::ZERO).unwrap().viewport, (800, 600));
    }
}
