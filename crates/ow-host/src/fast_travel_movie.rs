//! Owner: lane P1-FAST-TRAVEL-STATION-AND-MENU (extended by WG1-MULTIMAP-FAST-TRAVEL-STREAMING).
//! Native Borderlands 2 Scaleform `UI_FastTravelStation.FastTravelStation` movie driver for
//! `ow-host` over embedded Ruffle 0.7.1 (`crate::ui::RuffleMoviePlayer`) using
//! `ow_assets::swf_movie::FastTravelSwfBundle`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Built cleanly from direct local observation of
//! `UI_FastTravelStation.FastTravelStation` extracted from `Sanctuary_P.upk`:
//! - Stage: `950x665`, 24 fps, 11 frames. Root frame labels: `"intro"` (2), `"teleport"` (3),
//!   `"registration"` (4), `"outro"` (6).
//! - Root frame 3 (`"teleport"`): places `teleport` (`FastTravelClip`, `_yrotation = 6.0`) and
//!   `sway` (`sway - missions`), plus `ring` (`ring of unification`), and triggers CLIK `tweenFrom`
//!   intro tweens on `teleport.listPanel`, `teleport.locationMissions`, and `teleport.maps`
//!   (`_z = -20000`, `_alpha = 0`). Calling `tweenEnd(true)` on those clips during boot/sync
//!   prevents release builds from freezing mid-tween.
//! - `teleport` (`FastTravelClip`):
//!   - `fastTravelTab` (`EditText`): header (`FAST TRAVEL`).
//!   - `listPanel` (`LocationListPanel` / `ScrollingList`): `header` (`EditText`), 13 visible
//!     rows `sel1..sel13` (`LocationListItemRenderer` with `textField`, `focusIndicator`,
//!     `currentLocationAndWaypoint`), `selectedIndex`, `scrollPosition`, `moreUp`, `moreDown`,
//!     `pcSortButton`, `training`.
//!   - `locationMissions` (`LocationMissions`): `headerText` (`EditText`), `line1..line4`
//!     (`EllipsisTextBox`), `missionIcon1..missionIcon4` (frames `"turnIn"`, `"new"`,
//!     `"inProgress"`, `"inprogressMission"`, `"more"`, `"none"`), `bkgd` (`tweenTo` on resize).
//!   - `maps` (`MapLocations`): `bkgd2` and Pandora map location blob clips (`MapLocationBlob`:
//!     `markAsCurrentLocation`, `markAsCurrentWaypoint`, `selected`, `disabled`) plus
//!     `setSelectedMapLocation(name)` and `setCurrentWaypointLocation(name)`.
//!   - `tooltips.tooltips` (`EditText`): footer tooltip bar (`#A4E8F3`, `SIZE="15"`).
//!   - `pcCloseButton` (`closeButton`): close button.
//!   - AS2 methods: `setLocationData(displayNames, outpostNames, currentIdx, waypointIdx)`,
//!     `cacheLocationMissionData(locationIdx, missionNames, missionTypes)`,
//!     `setSortMode(sortMode, header)`.
//!
//! **Verification status (`AGENTS.md` rule 7):**
//! - Clip hierarchy, frame labels, `_yrotation = 6.0`, `missionIconNames` indices `0..=5`, and
//!   AS2 method names were observed directly on the installed `UI_FastTravelStation.FastTravelStation`
//!   SWF.
//! - All host presentation/layout calibrations (ring opacity `32`, fallback stage hit rects,
//!   tooltip HTML formatting, alphabetical display ordering, pointer hover/click mapping, and
//!   `tweenEnd(true)` forcing) are **UNVERIFIED** in the running game.
//! - Per `AGENTS.md` rule 1, no game-derived location names, mission prose, or SWF bytes are
//!   embedded in this module; all locations and missions are supplied at runtime via
//!   [`FastTravelMenuState`], and unit tests use clean-room synthetic SWFs only (rule 9).

use std::collections::{BTreeMap, BTreeSet};

use ow_core::DetMap;
use ow_ui::movie::{AsValue, MovieError, MovieHandle, MoviePlayer};

use crate::fast_travel_station::{
    InstalledTravelDestination, MapBiomeKind, MapZoneProfile, is_known_map_zone,
    map_story_order_rank, map_zone_profile_for,
};
use crate::inventory_movie::escape_flash_html;
use crate::inventory_movie::status_tabs::point_in_rect;
use crate::ui::{ClipBounds, Menu3dTilt, RuffleMoviePlayer};

/// Clean-room verification record note for this module.
pub const FAST_TRAVEL_MOVIE_RECORD: &str =
    "observed UI_FastTravelStation.FastTravelStation clip hierarchy & FastTravelClip AS2 API; UNVERIFIED in running game";

/// Reference stage width in pixels matching `FastTravelStation.swf` (`950x665`).
pub const FAST_TRAVEL_STAGE_WIDTH: f64 = 950.0;

/// Reference stage height in pixels matching `FastTravelStation.swf` (`950x665`).
pub const FAST_TRAVEL_STAGE_HEIGHT: f64 = 665.0;

/// Maximum pre-warm frames stepped at 24 fps while booting `FastTravelStation.swf`
/// (`UNVERIFIED` host bound).
pub const FAST_TRAVEL_PREWARM_FRAMES: u32 = 32;

/// Default settle frames stepped after boot or state changes before returning to 0-render idle
/// caching (`UNVERIFIED` host choice).
pub const FAST_TRAVEL_SETTLE_FRAMES: u8 = 4;

/// Default Y-axis 3D tilt in degrees (`teleport._yrotation = 6` observed in root frame 3 DoAction;
/// `UNVERIFIED` in the running game).
pub const DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG: f64 = 6.0;

/// Number of visible location rows (`sel1..sel13`) in `LocationListPanel`.
pub const FAST_TRAVEL_VISIBLE_ROWS: usize = 13;

/// Maximum mission lines (`line1..line4`) in `LocationMissions`.
pub const FAST_TRAVEL_MAX_MISSION_LINES: usize = 4;

/// Opacity (`_alpha`) applied to the decorative background `ring` (`UNVERIFIED` host calibration).
const FAST_TRAVEL_RING_ALPHA: f64 = 32.0;

/// Stage-space scale (%) and `(dx, dy)` offset applied to `teleport` on boot so the Pandora map
/// panel clears the 3rd-person profile Vault Hunter on the right (`x ~ 0.895`) matching
/// `02_real_fast_travel_menu.png` (`UNVERIFIED` host layout calibration).
const FAST_TRAVEL_TELEPORT_SCALE_PCT: f64 = 86.0;
const FAST_TRAVEL_TELEPORT_SHIFT_X: f64 = -46.0;
const FAST_TRAVEL_TELEPORT_SHIFT_Y: f64 = 36.0;

/// Universal footer tooltip colour and size (`#A4E8F3` at `SIZE="15"`, matching StatusMenu /
/// Vendor / Pause menus; layout inside `FastTravelStation` remains `UNVERIFIED`).
const TOOLTIP_COLOR: &str = "#A4E8F3";
const TOOLTIP_SIZE: u32 = 15;

/// Fallback `950x665` stage-space hitboxes used only when a synthetic mock SWF has no vector
/// geometry for `getBounds(_root)` (`UNVERIFIED` host layout calibration).
const FALLBACK_LIST_X0: f32 = 60.0;
const FALLBACK_LIST_X1: f32 = 360.0;
const FALLBACK_LIST_Y0: f32 = 135.0;
const FALLBACK_LIST_ROW_PITCH: f32 = 24.0;
const FALLBACK_LIST_ROW_HEIGHT: f32 = 21.0;
const FALLBACK_SORT_RECT: [f32; 4] = [318.0, 96.0, 360.0, 124.0];
const FALLBACK_CLOSE_RECT: [f32; 4] = [855.0, 42.0, 905.0, 82.0];

// ------------------------------------------------------------------------------------------------ state & action types

/// Sorting mode for the Fast Travel location list (`FastTravelClip.SORT_GAME = 0`,
/// `FastTravelClip.SORT_ALPHABETICAL = 1`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelSortMode {
    GameOrder,
    Alphabetical,
}

impl FastTravelSortMode {
    /// Observed Scaleform constant (`SORT_GAME = 0`, `SORT_ALPHABETICAL = 1`).
    pub const fn swf_code(self) -> f64 {
        match self {
            FastTravelSortMode::GameOrder => 0.0,
            FastTravelSortMode::Alphabetical => 1.0,
        }
    }

    /// Toggles between [`Self::GameOrder`] and [`Self::Alphabetical`].
    pub const fn toggled(self) -> Self {
        match self {
            FastTravelSortMode::GameOrder => FastTravelSortMode::Alphabetical,
            FastTravelSortMode::Alphabetical => FastTravelSortMode::GameOrder,
        }
    }

    /// Concise list-panel sort indicator appended to the list header (`UNVERIFIED` wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelSortMode::GameOrder => "LOCATIONS",
            FastTravelSortMode::Alphabetical => "LOCATIONS (A-Z)",
        }
    }
}

/// Extended host-side Fast Travel browse/sort ordering covering Story Order, Alphabetical, and
/// Active Missions (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Kept as a companion enum to [`FastTravelSortMode`] so existing callers that match exhaustively
/// on Scaleform's 2-state `SORT_GAME` / `SORT_ALPHABETICAL` enum remain 100% source-compatible.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelBrowseSort {
    /// Campaign progression order (known BL2 maps ordered by progression; synthetic entries keep index order).
    StoryOrder,
    /// Case-insensitive alphabetical order by destination display name.
    Alphabetical,
    /// Destinations with active / turn-in missions first, then story order.
    ActiveMissions,
}

impl FastTravelBrowseSort {
    /// Cycles through `StoryOrder -> Alphabetical -> ActiveMissions -> StoryOrder`.
    pub const fn next(self) -> Self {
        match self {
            FastTravelBrowseSort::StoryOrder => FastTravelBrowseSort::Alphabetical,
            FastTravelBrowseSort::Alphabetical => FastTravelBrowseSort::ActiveMissions,
            FastTravelBrowseSort::ActiveMissions => FastTravelBrowseSort::StoryOrder,
        }
    }

    /// Concise display label for host UI tooltips (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelBrowseSort::StoryOrder => "Story Order",
            FastTravelBrowseSort::Alphabetical => "Alphabetical",
            FastTravelBrowseSort::ActiveMissions => "Active Missions",
        }
    }

    /// Concise list-panel header suffix (`UNVERIFIED` host wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelBrowseSort::StoryOrder => "LOCATIONS (STORY)",
            FastTravelBrowseSort::Alphabetical => "LOCATIONS (A-Z)",
            FastTravelBrowseSort::ActiveMissions => "LOCATIONS (MISSIONS)",
        }
    }

    /// Maps this browse sort mode to the closest Scaleform [`FastTravelSortMode`].
    pub const fn to_swf_sort_mode(self) -> FastTravelSortMode {
        match self {
            FastTravelBrowseSort::StoryOrder | FastTravelBrowseSort::ActiveMissions => {
                FastTravelSortMode::GameOrder
            }
            FastTravelBrowseSort::Alphabetical => FastTravelSortMode::Alphabetical,
        }
    }

    /// Converts a Scaleform [`FastTravelSortMode`] into the corresponding browse sort mode.
    pub const fn from_swf_sort_mode(mode: FastTravelSortMode) -> Self {
        match mode {
            FastTravelSortMode::GameOrder => FastTravelBrowseSort::StoryOrder,
            FastTravelSortMode::Alphabetical => FastTravelBrowseSort::Alphabetical,
        }
    }
}

/// Vertical-slice 4-mode Fast Travel sort order (`StoryOrder`, `SanctuaryFirst`, `Alphabetical`,
/// `DiscoveredFirst`; **UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum FastTravelSliceSortMode {
    #[default]
    StoryOrder,
    SanctuaryFirst,
    Alphabetical,
    DiscoveredFirst,
}

impl FastTravelSliceSortMode {
    /// Deterministic 4-state cycle: `StoryOrder -> SanctuaryFirst -> Alphabetical -> DiscoveredFirst -> StoryOrder`.
    pub const fn next(self) -> Self {
        match self {
            FastTravelSliceSortMode::StoryOrder => FastTravelSliceSortMode::SanctuaryFirst,
            FastTravelSliceSortMode::SanctuaryFirst => FastTravelSliceSortMode::Alphabetical,
            FastTravelSliceSortMode::Alphabetical => FastTravelSliceSortMode::DiscoveredFirst,
            FastTravelSliceSortMode::DiscoveredFirst => FastTravelSliceSortMode::StoryOrder,
        }
    }

    /// Concise display label (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelSliceSortMode::StoryOrder => "Story Order",
            FastTravelSliceSortMode::SanctuaryFirst => "Sanctuary First",
            FastTravelSliceSortMode::Alphabetical => "Alphabetical",
            FastTravelSliceSortMode::DiscoveredFirst => "Discovered First",
        }
    }

    /// Concise list-panel header suffix (`UNVERIFIED` host wording).
    pub const fn header_suffix(self) -> &'static str {
        match self {
            FastTravelSliceSortMode::StoryOrder => "LOCATIONS (STORY)",
            FastTravelSliceSortMode::SanctuaryFirst => "LOCATIONS (SANCTUARY)",
            FastTravelSliceSortMode::Alphabetical => "LOCATIONS (A-Z)",
            FastTravelSliceSortMode::DiscoveredFirst => "LOCATIONS (DISCOVERED)",
        }
    }

    /// Maps to Scaleform's 2-state [`FastTravelSortMode`].
    pub const fn to_swf_sort_mode(self) -> FastTravelSortMode {
        match self {
            FastTravelSliceSortMode::Alphabetical => FastTravelSortMode::Alphabetical,
            FastTravelSliceSortMode::StoryOrder
            | FastTravelSliceSortMode::SanctuaryFirst
            | FastTravelSliceSortMode::DiscoveredFirst => FastTravelSortMode::GameOrder,
        }
    }
}

/// Core vertical-slice maps `(map_stem, station_id, display_name)` covered seamlessly by the
/// Fast Travel UI (`Glacial_P`, `SouthernShelf_P`, `Ice_P`, `Sanctuary_P`; **UNVERIFIED** host list).
pub const VERTICAL_SLICE_MAPS: [(&str, &str, &str); 4] = [
    ("Glacial_P", "WindshearWaste", "Windshear Waste"),
    ("SouthernShelf_P", "SouthernShelf", "Liar's Berg"),
    ("Ice_P", "ThreeHornsDivide", "Three Horns - Divide"),
    ("Sanctuary_P", "Sanctuary", "Sanctuary"),
];

/// Default Fast Travel warp countdown duration in seconds (`UNVERIFIED` host stand-in).
pub const DEFAULT_WARP_COUNTDOWN_SECONDS: f32 = 3.0;

/// Maximum clamped Fast Travel warp countdown duration in seconds (`UNVERIFIED` host bound).
pub const MAX_WARP_COUNTDOWN_SECONDS: f32 = 30.0;

/// Opacity (`_alpha`) applied to locked / undiscovered Fast Travel rows (`UNVERIFIED` host polish).
const FAST_TRAVEL_LOCKED_ROW_ALPHA: f64 = 48.0;

/// Visual & selection status badge for a Fast Travel destination (`UNVERIFIED` host projection).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FastTravelDestinationStatus {
    /// Player is already standing at this map (disabled from self-travel; `"CURRENT LOCATION"` tag).
    CurrentLocation,
    /// Station is discovered and travelable (selectable for warp).
    Discovered,
    /// Station is undiscovered or outbound-only (badged `"LOCKED"` & non-selectable).
    Locked,
}

impl FastTravelDestinationStatus {
    /// True only when this destination can be departed to ([`Self::Discovered`]).
    pub const fn is_travel_selectable(self) -> bool {
        matches!(self, FastTravelDestinationStatus::Discovered)
    }

    /// True when departing to this destination is blocked (`CurrentLocation` or `Locked`).
    pub const fn is_disabled(self) -> bool {
        !self.is_travel_selectable()
    }

    /// Uppercase badge text for tooltips and overlays (`UNVERIFIED` host wording).
    pub const fn badge_tag(self) -> &'static str {
        match self {
            FastTravelDestinationStatus::CurrentLocation => "CURRENT LOCATION",
            FastTravelDestinationStatus::Discovered => "DISCOVERED",
            FastTravelDestinationStatus::Locked => "LOCKED",
        }
    }

    /// Compact suffix appended to formatted location row labels (`UNVERIFIED` host wording).
    pub const fn row_suffix(self) -> &'static str {
        match self {
            FastTravelDestinationStatus::CurrentLocation => " [CURRENT LOCATION]",
            FastTravelDestinationStatus::Discovered => "",
            FastTravelDestinationStatus::Locked => " [LOCKED]",
        }
    }

    /// Presentation tint (`0xRRGGBB`; `UNVERIFIED` host palette).
    pub const fn color_hex(self) -> u32 {
        match self {
            FastTravelDestinationStatus::CurrentLocation => 0xFFD100,
            FastTravelDestinationStatus::Discovered => 0xE6F2FA,
            FastTravelDestinationStatus::Locked => 0x788896,
        }
    }

    /// Scaleform row `_alpha` percent (`48.0` dimmed for locked entries, `100.0` otherwise; `UNVERIFIED`).
    pub const fn row_alpha(self) -> f64 {
        match self {
            FastTravelDestinationStatus::Locked => FAST_TRAVEL_LOCKED_ROW_ALPHA,
            FastTravelDestinationStatus::CurrentLocation
            | FastTravelDestinationStatus::Discovered => 100.0,
        }
    }
}

/// Refusal reason returned when attempting to Fast Travel to a non-selectable destination
/// (`UNVERIFIED` host guard).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FastTravelTravelRefusal {
    /// Player is already standing at this destination (`"CURRENT LOCATION"`).
    CurrentLocation,
    /// Destination has not been discovered yet.
    Locked,
    /// Station is one-way outbound-only and cannot receive warps.
    SendOnly,
}

/// Priority mission-objective badge rendered beside a Fast Travel destination row (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FastTravelMissionBadge {
    /// Highest-priority Scaleform mission icon (`TurnIn` > `InProgressPlot` > `InProgress` > `New` > `More`).
    pub icon: FastTravelMissionIcon,
    /// True when this destination holds the player's currently tracked mission waypoint.
    pub is_tracked_waypoint: bool,
    /// Number of missions listed at this destination.
    pub mission_count: usize,
    /// Compact indicator tag (`"[TRACKED]"`, `"[TRACKED - TURN IN]"`, `"[TURN IN]"`, `"[MISSION]"`, etc.).
    pub indicator_tag: &'static str,
    /// RGB highlight color (`0xRRGGBB`).
    pub color_hex: u32,
}

/// Campaign progression chapter grouping bucket for Fast Travel stations (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FastTravelChapter {
    /// Opening glacier & Southern Shelf arc (`Glacial_P`, `SouthernShelf_P`, `Cove_P`).
    PrologueFrozenFrontier,
    /// Three Horns & Sanctuary hub arc (`Ice_P`, `Sanctuary_P`, `IceCanyon_P`, `Frost_P`).
    SanctuaryAndThreeHorns,
    /// Mid-game Pandora campaign zones (`Dam_P`, `TundraExpress_P`, `Interlude_P`, `Fridge_P`, etc.).
    MidPandoraCampaign,
    /// Late-game Hyperion push zones (`Grass_P`, `HyperionCity_P`, `Fyrestone_P`, etc.).
    LateHyperionPush,
    /// DLC, arena, or unrecognized synthetic zones.
    OtherAndDlc,
}

impl FastTravelChapter {
    /// Uppercase chapter header label (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            FastTravelChapter::PrologueFrozenFrontier => "CHAPTER I: FROZEN FRONTIER",
            FastTravelChapter::SanctuaryAndThreeHorns => "CHAPTER II: SANCTUARY & THREE HORNS",
            FastTravelChapter::MidPandoraCampaign => "CHAPTER III: PANDORA FRONTIER",
            FastTravelChapter::LateHyperionPush => "CHAPTER IV: HYPERION PUSH",
            FastTravelChapter::OtherAndDlc => "OTHER / EXPANSIONS",
        }
    }

    /// Maps a [`map_story_order_rank`] value into a deterministic campaign chapter bucket (`UNVERIFIED`).
    pub const fn from_story_rank(rank: u16) -> Self {
        match rank {
            1..=35 => FastTravelChapter::PrologueFrozenFrontier,
            36..=75 => FastTravelChapter::SanctuaryAndThreeHorns,
            76..=145 => FastTravelChapter::MidPandoraCampaign,
            146..=65534 => FastTravelChapter::LateHyperionPush,
            _ => FastTravelChapter::OtherAndDlc,
        }
    }
}

/// One deterministic chapter group of Fast Travel location indices (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelChapterGroup {
    pub chapter: FastTravelChapter,
    pub label: &'static str,
    pub location_indices: Vec<usize>,
}

/// Station discovery and send-only metadata wrapping [`FastTravelLocationEntry`] without changing
/// its public fields (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelStationMeta {
    pub entry: FastTravelLocationEntry,
    pub discovered: bool,
    /// True for one-way outbound-only stations (cannot be selected as a warp destination).
    pub send_only: bool,
    /// Monotonic discovery sequence for deterministic [`FastTravelSliceSortMode::DiscoveredFirst`] ordering.
    pub discovery_order: u32,
}

impl FastTravelStationMeta {
    pub fn new(entry: FastTravelLocationEntry) -> Self {
        Self {
            entry,
            discovered: true,
            send_only: false,
            discovery_order: 0,
        }
    }

    pub fn with_discovered(mut self, discovered: bool) -> Self {
        self.discovered = discovered;
        self
    }

    pub fn with_send_only(mut self, send_only: bool) -> Self {
        self.send_only = send_only;
        self
    }

    pub fn with_discovery_order(mut self, order: u32) -> Self {
        self.discovery_order = order;
        self
    }

    /// True when this station should appear in the destination list (`discovered && !send_only`).
    pub const fn is_travelable_destination(&self) -> bool {
        self.discovered && !self.send_only
    }

    /// Resolves this station's [`FastTravelDestinationStatus`] badge (`CurrentLocation`,
    /// `Discovered`, or `Locked`; `UNVERIFIED`).
    pub const fn destination_status(&self) -> FastTravelDestinationStatus {
        self.entry.destination_status(self.discovered, self.send_only)
    }

    /// Validates whether the player can depart to this station, refusing `CurrentLocation`,
    /// `SendOnly`, and undiscovered `Locked` stations (`UNVERIFIED`).
    pub const fn can_travel_to(&self) -> Result<(), FastTravelTravelRefusal> {
        if self.entry.is_current {
            Err(FastTravelTravelRefusal::CurrentLocation)
        } else if self.send_only {
            Err(FastTravelTravelRefusal::SendOnly)
        } else if !self.discovered {
            Err(FastTravelTravelRefusal::Locked)
        } else {
            Ok(())
        }
    }

    /// True when this station represents Sanctuary (`Sanctuary_P` / `"Sanctuary"`).
    pub fn is_sanctuary(&self) -> bool {
        is_sanctuary_destination(&self.entry)
    }

    /// Builds a [`FastTravelStationMeta`] from a runtime cooked [`InstalledTravelDestination`].
    pub fn from_installed_destination(
        dest: &InstalledTravelDestination,
        discovered: bool,
        send_only: bool,
        discovery_order: u32,
    ) -> Self {
        Self {
            entry: FastTravelLocationEntry::from_installed_destination(dest),
            discovered,
            send_only,
            discovery_order,
        }
    }
}

/// Phase of the Fast Travel warp-countdown / cancel UI banner (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub enum FastTravelWarpBannerPhase {
    Idle,
    CountingDown {
        target_id: String,
        target_display_name: String,
        target_outpost: String,
        remaining_seconds: f32,
        total_seconds: f32,
    },
    ReadyToWarp {
        target_id: String,
        target_display_name: String,
        target_outpost: String,
    },
    Cancelled {
        target_display_name: String,
    },
}

/// Explicit Fast Travel warp-countdown & cancel UI banner state machine, strictly safe against
/// `NaN`, `±Inf`, and negative `dt` inputs (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct FastTravelWarpBannerState {
    pub phase: FastTravelWarpBannerPhase,
}

impl Default for FastTravelWarpBannerState {
    fn default() -> Self {
        Self::idle()
    }
}

impl FastTravelWarpBannerState {
    pub const fn idle() -> Self {
        Self {
            phase: FastTravelWarpBannerPhase::Idle,
        }
    }

    /// Begins a warp countdown to the given destination, sanitizing non-finite or `<= 0` durations.
    pub fn begin(
        target_id: impl Into<String>,
        target_display_name: impl Into<String>,
        target_outpost: impl Into<String>,
        duration_seconds: f32,
    ) -> Self {
        let total = if duration_seconds.is_finite() && duration_seconds > 0.0 {
            duration_seconds.clamp(0.1, MAX_WARP_COUNTDOWN_SECONDS)
        } else {
            DEFAULT_WARP_COUNTDOWN_SECONDS
        };
        Self {
            phase: FastTravelWarpBannerPhase::CountingDown {
                target_id: target_id.into(),
                target_display_name: target_display_name.into(),
                target_outpost: target_outpost.into(),
                remaining_seconds: total,
                total_seconds: total,
            },
        }
    }

    /// Begins a warp countdown from a [`FastTravelLocationEntry`], returning `None` if the player
    /// is already standing in that map.
    pub fn begin_from_location(loc: &FastTravelLocationEntry, duration_seconds: f32) -> Option<Self> {
        if loc.is_current {
            return None;
        }
        Some(Self::begin(
            loc.id.clone(),
            loc.display_name.clone(),
            loc.outpost_name.clone(),
            duration_seconds,
        ))
    }

    /// Advances the warp countdown by `dt_seconds`. Ignores `NaN`, `±Inf`, and `dt <= 0.0`.
    /// Returns `true` on the tick that transitions from `CountingDown` into `ReadyToWarp`.
    pub fn tick(&mut self, dt_seconds: f32) -> bool {
        if !dt_seconds.is_finite() || dt_seconds <= 0.0 {
            return false;
        }
        let next_ready = match &mut self.phase {
            FastTravelWarpBannerPhase::CountingDown {
                target_id,
                target_display_name,
                target_outpost,
                remaining_seconds,
                ..
            } => {
                let next = (*remaining_seconds - dt_seconds).max(0.0);
                *remaining_seconds = next;
                if next <= 0.0 {
                    Some((
                        target_id.clone(),
                        target_display_name.clone(),
                        target_outpost.clone(),
                    ))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((target_id, target_display_name, target_outpost)) = next_ready {
            self.phase = FastTravelWarpBannerPhase::ReadyToWarp {
                target_id,
                target_display_name,
                target_outpost,
            };
            true
        } else {
            false
        }
    }

    /// Cancels an active or ready warp, transitioning into [`FastTravelWarpBannerPhase::Cancelled`].
    pub fn cancel(&mut self) -> bool {
        let cancelled_name = match &self.phase {
            FastTravelWarpBannerPhase::CountingDown {
                target_display_name,
                ..
            }
            | FastTravelWarpBannerPhase::ReadyToWarp {
                target_display_name,
                ..
            } => Some(target_display_name.clone()),
            _ => None,
        };
        if let Some(target_display_name) = cancelled_name {
            self.phase = FastTravelWarpBannerPhase::Cancelled {
                target_display_name,
            };
            true
        } else {
            false
        }
    }

    /// Resets the banner back to [`FastTravelWarpBannerPhase::Idle`].
    pub fn reset(&mut self) {
        self.phase = FastTravelWarpBannerPhase::Idle;
    }

    /// True while a countdown is running or warp is ready to execute.
    pub const fn is_active(&self) -> bool {
        matches!(
            self.phase,
            FastTravelWarpBannerPhase::CountingDown { .. }
                | FastTravelWarpBannerPhase::ReadyToWarp { .. }
        )
    }

    /// True once the countdown reached zero and warp is ready.
    pub const fn is_ready(&self) -> bool {
        matches!(self.phase, FastTravelWarpBannerPhase::ReadyToWarp { .. })
    }

    /// Normalized completion progress in `[0.0, 1.0]` (strictly finite).
    pub fn progress_fraction(&self) -> f32 {
        match &self.phase {
            FastTravelWarpBannerPhase::Idle | FastTravelWarpBannerPhase::Cancelled { .. } => 0.0,
            FastTravelWarpBannerPhase::ReadyToWarp { .. } => 1.0,
            FastTravelWarpBannerPhase::CountingDown {
                remaining_seconds,
                total_seconds,
                ..
            } => {
                if !total_seconds.is_finite() || *total_seconds <= 0.0 || !remaining_seconds.is_finite() {
                    return 0.0;
                }
                (1.0 - (*remaining_seconds / *total_seconds)).clamp(0.0, 1.0)
            }
        }
    }

    /// Plain-text warp banner suitable for the Fast Travel footer or status banner (`UNVERIFIED`).
    pub fn banner_text(&self) -> Option<String> {
        match &self.phase {
            FastTravelWarpBannerPhase::Idle => None,
            FastTravelWarpBannerPhase::CountingDown {
                target_display_name,
                remaining_seconds,
                ..
            } => {
                let secs = if remaining_seconds.is_finite() && *remaining_seconds > 0.0 {
                    remaining_seconds.ceil().clamp(1.0, 99.0) as u32
                } else {
                    0
                };
                Some(format!(
                    "TRAVELING TO {target_display_name} IN {secs}s ([Escape] Cancel)"
                ))
            }
            FastTravelWarpBannerPhase::ReadyToWarp {
                target_display_name,
                ..
            } => Some(format!("ENGAGING FAST TRAVEL: {target_display_name}")),
            FastTravelWarpBannerPhase::Cancelled {
                target_display_name,
            } => Some(format!("FAST TRAVEL CANCELLED ({target_display_name})")),
        }
    }

    /// Flash-escaped `$WillowBody` HTML banner for the active warp phase (`UNVERIFIED`).
    pub fn banner_html(&self) -> Option<String> {
        let text = self.banner_text()?;
        let color = match self.phase {
            FastTravelWarpBannerPhase::CountingDown { .. } => "#FFD100",
            FastTravelWarpBannerPhase::ReadyToWarp { .. } => "#66FF00",
            FastTravelWarpBannerPhase::Cancelled { .. } => "#FF6666",
            FastTravelWarpBannerPhase::Idle => TOOLTIP_COLOR,
        };
        Some(format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{color}\">{}</font></p>",
            escape_flash_html(&text)
        ))
    }
}

fn normalize_map_key(raw: &str) -> String {
    let trimmed = raw.trim();
    let stem = trimmed
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(trimmed);
    let no_ext = stem
        .strip_suffix(".upk")
        .or_else(|| stem.strip_suffix(".UPK"))
        .unwrap_or(stem);
    let no_p = no_ext
        .strip_suffix("_P")
        .or_else(|| no_ext.strip_suffix("_p"))
        .unwrap_or(no_ext);
    no_p.to_ascii_lowercase()
}

fn is_sanctuary_destination(loc: &FastTravelLocationEntry) -> bool {
    normalize_map_key(&loc.outpost_name) == "sanctuary"
        || normalize_map_key(&loc.id) == "sanctuary"
        || loc.display_name.trim().eq_ignore_ascii_case("sanctuary")
}

/// Builds the vertical-slice destination catalog (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`) merged with any additional runtime-supplied cooked station rows (`UNVERIFIED`).
pub fn build_vertical_slice_stations(
    current_map: &str,
    discovered_maps: &[&str],
    cooked_rows: &[InstalledTravelDestination],
) -> Vec<FastTravelStationMeta> {
    let current_key = normalize_map_key(current_map);
    let discovered_keys: Vec<String> = discovered_maps
        .iter()
        .map(|m| normalize_map_key(m))
        .collect();
    let is_discovered_key = |key: &str| -> bool {
        (!current_key.is_empty() && key == current_key)
            || discovered_keys.iter().any(|d| d == key)
    };

    let mut stations = Vec::new();
    let mut seen_keys: Vec<String> = Vec::new();
    let mut order_counter: u32 = 0;

    for (map_stem, station_id, display_name) in VERTICAL_SLICE_MAPS {
        let key = normalize_map_key(map_stem);
        let cooked_match = cooked_rows
            .iter()
            .find(|c| normalize_map_key(&c.map_package_name) == key);
        let profile = map_zone_profile_for(map_stem);
        let is_current = !current_key.is_empty() && key == current_key;
        let discovered = is_discovered_key(&key);
        let entry = if let Some(c) = cooked_match {
            FastTravelLocationEntry::from_installed_destination(c).with_current(is_current)
        } else {
            FastTravelLocationEntry {
                id: station_id.to_string(),
                display_name: display_name.to_string(),
                outpost_name: map_stem.to_string(),
                category: profile.biome.label().to_string(),
                is_current,
                is_waypoint: false,
                missions: Vec::new(),
            }
        };
        stations.push(
            FastTravelStationMeta::new(entry)
                .with_discovered(discovered)
                .with_discovery_order(order_counter),
        );
        seen_keys.push(key);
        order_counter = order_counter.saturating_add(1);
    }

    // Merge any additional runtime-supplied cooked stations without duplicating map stems.
    for cooked in cooked_rows {
        let key = normalize_map_key(&cooked.map_package_name);
        if key.is_empty() || seen_keys.iter().any(|s| s == &key) {
            continue;
        }
        let is_current = cooked.is_current_map || (!current_key.is_empty() && key == current_key);
        let discovered = cooked.installed && (is_discovered_key(&key) || discovered_maps.is_empty());
        let entry =
            FastTravelLocationEntry::from_installed_destination(cooked).with_current(is_current);
        stations.push(
            FastTravelStationMeta::new(entry)
                .with_discovered(discovered)
                .with_discovery_order(order_counter),
        );
        seen_keys.push(key);
        order_counter = order_counter.saturating_add(1);
    }

    stations
}

/// Returns indices of stations that are both discovered and not send-only (`UNVERIFIED`).
pub fn filter_travelable_stations(stations: &[FastTravelStationMeta]) -> Vec<usize> {
    stations
        .iter()
        .enumerate()
        .filter_map(|(idx, st)| st.is_travelable_destination().then_some(idx))
        .collect()
}

/// Deterministically filters and sorts [`FastTravelStationMeta`] indices by [`FastTravelSliceSortMode`]
/// (`UNVERIFIED` host stand-in).
pub fn sort_station_indices(
    stations: &[FastTravelStationMeta],
    mode: FastTravelSliceSortMode,
    include_undiscovered: bool,
    include_send_only: bool,
) -> Vec<usize> {
    let mut indices: Vec<usize> = stations
        .iter()
        .enumerate()
        .filter_map(|(idx, st)| {
            if !include_undiscovered && !st.discovered {
                return None;
            }
            if !include_send_only && st.send_only {
                return None;
            }
            Some(idx)
        })
        .collect();

    match mode {
        FastTravelSliceSortMode::StoryOrder => {
            indices.sort_by(|&a, &b| {
                let la = &stations[a].entry;
                let lb = &stations[b].entry;
                la.story_order_rank()
                    .cmp(&lb.story_order_rank())
                    .then_with(|| {
                        la.display_name
                            .to_ascii_lowercase()
                            .cmp(&lb.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::SanctuaryFirst => {
            indices.sort_by(|&a, &b| {
                let sa = &stations[a];
                let sb = &stations[b];
                sb.is_sanctuary()
                    .cmp(&sa.is_sanctuary())
                    .then_with(|| sb.entry.is_current.cmp(&sa.entry.is_current))
                    .then_with(|| sa.entry.story_order_rank().cmp(&sb.entry.story_order_rank()))
                    .then_with(|| {
                        sa.entry
                            .display_name
                            .to_ascii_lowercase()
                            .cmp(&sb.entry.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::Alphabetical => {
            indices.sort_by(|&a, &b| {
                let da = stations[a].entry.display_name.to_ascii_lowercase();
                let db = stations[b].entry.display_name.to_ascii_lowercase();
                da.cmp(&db).then_with(|| a.cmp(&b))
            });
        }
        FastTravelSliceSortMode::DiscoveredFirst => {
            indices.sort_by(|&a, &b| {
                let sa = &stations[a];
                let sb = &stations[b];
                sb.discovered
                    .cmp(&sa.discovered)
                    .then_with(|| sa.discovery_order.cmp(&sb.discovery_order))
                    .then_with(|| sa.entry.story_order_rank().cmp(&sb.entry.story_order_rank()))
                    .then_with(|| {
                        sa.entry
                            .display_name
                            .to_ascii_lowercase()
                            .cmp(&sb.entry.display_name.to_ascii_lowercase())
                    })
                    .then_with(|| a.cmp(&b))
            });
        }
    }
    indices
}

/// Builds a [`FastTravelMenuState`] from `stations`, filtering out undiscovered & send-only rows
/// and applying `sort_mode` deterministically (`UNVERIFIED` host helper).
pub fn fast_travel_menu_state_from_stations(
    stations: &[FastTravelStationMeta],
    sort_mode: FastTravelSliceSortMode,
    open: bool,
    status_note: Option<String>,
) -> FastTravelMenuState {
    let ordered = sort_station_indices(stations, sort_mode, false, false);
    let locations: Vec<FastTravelLocationEntry> = ordered
        .into_iter()
        .map(|idx| stations[idx].entry.clone())
        .collect();
    let selected = locations
        .iter()
        .position(|l| l.is_current)
        .unwrap_or(0);
    FastTravelMenuState {
        open,
        selected,
        sort_mode: sort_mode.to_swf_sort_mode(),
        category_header: sort_mode.header_suffix().to_string(),
        locations,
        status_note,
    }
}

/// Builds a [`FastTravelMenuState`] that retains locked/undiscovered stations for visual preview
/// alongside the set of locked station IDs (ready to pass to
/// [`Bl2FastTravelMovieDriver::set_locked_location_ids`]; `UNVERIFIED`).
pub fn fast_travel_menu_state_from_stations_with_locked(
    stations: &[FastTravelStationMeta],
    sort_mode: FastTravelSliceSortMode,
    open: bool,
    status_note: Option<String>,
) -> (FastTravelMenuState, BTreeSet<String>) {
    let ordered = sort_station_indices(stations, sort_mode, true, true);
    let mut locations = Vec::with_capacity(ordered.len());
    let mut locked_ids = BTreeSet::new();
    for idx in ordered {
        let st = &stations[idx];
        if st.destination_status() == FastTravelDestinationStatus::Locked {
            locked_ids.insert(st.entry.id.clone());
        }
        locations.push(st.entry.clone());
    }
    let selected = locations
        .iter()
        .position(|l| l.is_current)
        .or_else(|| locations.iter().position(|l| !locked_ids.contains(&l.id)))
        .unwrap_or(0);
    let state = FastTravelMenuState {
        open,
        selected,
        sort_mode: sort_mode.to_swf_sort_mode(),
        category_header: sort_mode.header_suffix().to_string(),
        locations,
        status_note,
    };
    (state, locked_ids)
}

/// Evaluates a guarded travel confirmation on `stations[index]`, refusing `CurrentLocation`,
/// `Locked`, and `SendOnly` entries (`UNVERIFIED`).
pub fn activate_station_guarded(
    stations: &[FastTravelStationMeta],
    index: usize,
) -> Result<FastTravelAction, FastTravelTravelRefusal> {
    let Some(st) = stations.get(index) else {
        return Err(FastTravelTravelRefusal::Locked);
    };
    st.can_travel_to()?;
    Ok(FastTravelAction::Travel {
        location_index: index,
        location_id: st.entry.id.clone(),
        outpost_name: st.entry.outpost_name.clone(),
        display_name: st.entry.display_name.clone(),
    })
}

/// Advances selection across `stations` by `delta` (`+1` down, `-1` up), skipping `Locked`
/// entries so keyboard focus only lands on unlocked (`CurrentLocation` or `Discovered`) stations.
/// Returns `None` if every entry is locked or `stations` is empty (`UNVERIFIED`).
pub fn move_selection_skipping_locked(
    stations: &[FastTravelStationMeta],
    current: usize,
    delta: i32,
) -> Option<usize> {
    let len = stations.len();
    if len == 0 {
        return None;
    }
    let selectable: Vec<usize> = stations
        .iter()
        .enumerate()
        .filter_map(|(i, st)| {
            (st.destination_status() != FastTravelDestinationStatus::Locked).then_some(i)
        })
        .collect();
    if selectable.is_empty() {
        return None;
    }
    if delta == 0 {
        return if selectable.contains(&current) {
            Some(current)
        } else {
            selectable.first().copied()
        };
    }
    let pos = selectable
        .iter()
        .position(|&i| i == current)
        .unwrap_or(0) as i64;
    let next_pos = (pos + i64::from(delta)).rem_euclid(selectable.len() as i64) as usize;
    Some(selectable[next_pos])
}

/// Classifies `loc` into a deterministic [`FastTravelChapter`] progression bucket (`UNVERIFIED`).
pub fn classify_destination_chapter(loc: &FastTravelLocationEntry) -> FastTravelChapter {
    FastTravelChapter::from_story_rank(loc.story_order_rank())
}

/// Groups `stations` into deterministic [`FastTravelChapterGroup`] buckets in campaign progression
/// order, optionally excluding `Locked` stations (`UNVERIFIED`).
pub fn group_stations_by_chapter(
    stations: &[FastTravelStationMeta],
    include_locked: bool,
) -> Vec<FastTravelChapterGroup> {
    let mut grouped: BTreeMap<FastTravelChapter, Vec<usize>> = BTreeMap::new();
    for (idx, st) in stations.iter().enumerate() {
        if !include_locked && st.destination_status() == FastTravelDestinationStatus::Locked {
            continue;
        }
        let chapter = classify_destination_chapter(&st.entry);
        grouped.entry(chapter).or_default().push(idx);
    }
    grouped
        .into_iter()
        .map(|(chapter, location_indices)| FastTravelChapterGroup {
            chapter,
            label: chapter.label(),
            location_indices,
        })
        .collect()
}

/// Mission icon type index inside `FastTravelClip.missionIconNames` (`0..=5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelMissionIcon {
    /// `0` -> `"turnIn"` (`#66FF00`)
    TurnIn,
    /// `1` -> `"new"` (`#97B8BD`)
    New,
    /// `2` -> `"inProgress"` (`#D27E02`)
    InProgress,
    /// `3` -> `"inprogressMission"` (`#D27E02`)
    InProgressPlot,
    /// `4` -> `"more"` (`#6699CC`)
    More,
    /// `5` -> `"none"` (`#FFFFFF`)
    None,
}

impl FastTravelMissionIcon {
    /// Observed index into `FastTravelClip.missionIconNames` / `missionTextColors`.
    pub const fn swf_index(self) -> f64 {
        match self {
            FastTravelMissionIcon::TurnIn => 0.0,
            FastTravelMissionIcon::New => 1.0,
            FastTravelMissionIcon::InProgress => 2.0,
            FastTravelMissionIcon::InProgressPlot => 3.0,
            FastTravelMissionIcon::More => 4.0,
            FastTravelMissionIcon::None => 5.0,
        }
    }

    /// Observed `missionIcon1..4` frame label inside `LocationMissions`.
    pub const fn frame_label(self) -> &'static str {
        match self {
            FastTravelMissionIcon::TurnIn => "turnIn",
            FastTravelMissionIcon::New => "new",
            FastTravelMissionIcon::InProgress => "inProgress",
            FastTravelMissionIcon::InProgressPlot => "inprogressMission",
            FastTravelMissionIcon::More => "more",
            FastTravelMissionIcon::None => "none",
        }
    }

    /// Observed `FastTravelClip.missionTextColors` RGB integer (`0xRRGGBB`).
    pub const fn text_color(self) -> u32 {
        match self {
            FastTravelMissionIcon::TurnIn => 0x66FF00,
            FastTravelMissionIcon::New => 0x97B8BD,
            FastTravelMissionIcon::InProgress => 0xD27E02,
            FastTravelMissionIcon::InProgressPlot => 0xD27E02,
            FastTravelMissionIcon::More => 0x6699CC,
            FastTravelMissionIcon::None => 0xFFFFFF,
        }
    }
}

/// One mission shown in the bottom-left `WHILE YOU'RE THERE...` panel for a location.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelMissionEntry {
    pub title: String,
    pub icon: FastTravelMissionIcon,
}

/// One discovered Fast Travel destination supplied at runtime to [`FastTravelMenuState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelLocationEntry {
    /// Logical destination identifier (e.g. station def path or map identifier).
    pub id: String,
    /// Localized display name shown in the `LOCATIONS` list.
    pub display_name: String,
    /// Map location clip name inside `teleport.maps` (e.g. `"Sanctuary"`).
    pub outpost_name: String,
    /// Optional campaign / DLC grouping header.
    pub category: String,
    /// True when the player is currently standing at this location (shows current-location diamond).
    pub is_current: bool,
    /// True when the player's currently tracked mission points to this location.
    pub is_waypoint: bool,
    /// Active or undiscovered missions at this location (shown in `locationMissions`).
    pub missions: Vec<FastTravelMissionEntry>,
}

impl FastTravelLocationEntry {
    /// Builds a [`FastTravelLocationEntry`] from a discovered [`InstalledTravelDestination`],
    /// populating `category` from the map's [`MapBiomeKind`] label (`UNVERIFIED` host helper;
    /// lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn from_installed_destination(dest: &InstalledTravelDestination) -> Self {
        let profile = map_zone_profile_for(&dest.map_package_name);
        Self {
            id: dest.station_id.clone(),
            display_name: dest.display_name.clone(),
            outpost_name: dest.map_package_name.clone(),
            category: profile.biome.label().to_string(),
            is_current: dest.is_current_map,
            is_waypoint: false,
            missions: Vec::new(),
        }
    }

    /// Builder helper setting whether the player is currently standing in this map.
    pub fn with_current(mut self, is_current: bool) -> Self {
        self.is_current = is_current;
        self
    }

    /// Builder helper setting whether the tracked mission points to this destination.
    pub fn with_waypoint(mut self, is_waypoint: bool) -> Self {
        self.is_waypoint = is_waypoint;
        self
    }

    /// Builder helper overriding the destination's grouping category label.
    pub fn with_category(mut self, category: impl Into<String>) -> Self {
        self.category = category.into();
        self
    }

    /// Builder helper attaching active / turn-in missions at this destination.
    pub fn with_missions(mut self, missions: Vec<FastTravelMissionEntry>) -> Self {
        self.missions = missions;
        self
    }

    /// Active-location badge accessor (`true` when this entry matches the player's current map).
    pub const fn is_current_map(&self) -> bool {
        self.is_current
    }

    /// Active-location badge text when [`Self::is_current_map`] is true (`UNVERIFIED` host wording).
    pub const fn active_location_badge(&self) -> Option<&'static str> {
        if self.is_current {
            Some("CURRENT LOCATION")
        } else {
            None
        }
    }

    /// Resolves this entry's [`FastTravelDestinationStatus`] given discovery and send-only flags
    /// (`UNVERIFIED`).
    pub const fn destination_status(
        &self,
        discovered: bool,
        send_only: bool,
    ) -> FastTravelDestinationStatus {
        if self.is_current {
            FastTravelDestinationStatus::CurrentLocation
        } else if !discovered || send_only {
            FastTravelDestinationStatus::Locked
        } else {
            FastTravelDestinationStatus::Discovered
        }
    }

    /// Resolves the highest-priority active-mission / tracked-waypoint indicator badge for this
    /// destination, or `None` when it has neither the tracked waypoint nor listed missions
    /// (`UNVERIFIED`).
    pub fn mission_badge(&self) -> Option<FastTravelMissionBadge> {
        resolve_destination_mission_badge(self)
    }

    /// Resolves the [`MapZoneProfile`] for this destination from `outpost_name`, falling back to
    /// `id` and `display_name` (`UNVERIFIED` host stand-in).
    pub fn zone_profile(&self) -> MapZoneProfile {
        if !self.outpost_name.trim().is_empty() && is_known_map_zone(&self.outpost_name) {
            return map_zone_profile_for(&self.outpost_name);
        }
        if !self.id.trim().is_empty() && is_known_map_zone(&self.id) {
            return map_zone_profile_for(&self.id);
        }
        if !self.display_name.trim().is_empty() && is_known_map_zone(&self.display_name) {
            return map_zone_profile_for(&self.display_name);
        }
        let fallback_key = if !self.outpost_name.trim().is_empty() {
            self.outpost_name.as_str()
        } else if !self.id.trim().is_empty() {
            self.id.as_str()
        } else {
            self.display_name.as_str()
        };
        map_zone_profile_for(fallback_key)
    }

    /// High-level biome classification for this destination (`UNVERIFIED`).
    pub fn biome(&self) -> MapBiomeKind {
        self.zone_profile().biome
    }

    /// Formatted biome/zone subtitle metadata, including the active-location badge when the player
    /// is currently in this map (`UNVERIFIED` host wording).
    pub fn zone_subtitle(&self) -> String {
        let base = self.zone_profile().subtitle();
        match self.active_location_badge() {
            Some(badge) => format!("{base} • {badge}"),
            None => base,
        }
    }

    /// True when this destination has one or more active or turn-in missions listed.
    pub fn has_active_missions(&self) -> bool {
        !self.missions.is_empty()
    }

    /// Number of listed missions at this destination.
    pub fn active_mission_count(&self) -> usize {
        self.missions.len()
    }

    /// True when any mission at this destination is ready to turn in.
    pub fn has_turn_in_mission(&self) -> bool {
        self.missions
            .iter()
            .any(|m| m.icon == FastTravelMissionIcon::TurnIn)
    }

    fn story_order_rank(&self) -> u16 {
        let r_outpost = map_story_order_rank(&self.outpost_name);
        if r_outpost != u16::MAX {
            return r_outpost;
        }
        let r_id = map_story_order_rank(&self.id);
        if r_id != u16::MAX {
            return r_id;
        }
        map_story_order_rank(&self.display_name)
    }
}

/// Action emitted when the player confirms a Fast Travel destination or clicks a control.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelAction {
    /// Travel to the selected destination.
    Travel {
        location_index: usize,
        location_id: String,
        outpost_name: String,
        display_name: String,
    },
    /// Player confirmed the location they are already standing in.
    AlreadyHere {
        location_index: usize,
        location_id: String,
    },
    /// Sort mode toggled via `[Q]` or `pcSortButton`.
    ToggleSort(FastTravelSortMode),
    /// Close the Fast Travel menu (`[Escape]` or `pcCloseButton`).
    Close,
}

/// Plain-data Fast Travel Menu state synchronized into [`Bl2FastTravelMovieDriver`].
///
/// Contains zero hardcoded game prose; callers supply discovered locations and missions at runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelMenuState {
    pub open: bool,
    pub selected: usize,
    pub sort_mode: FastTravelSortMode,
    pub category_header: String,
    pub locations: Vec<FastTravelLocationEntry>,
    pub status_note: Option<String>,
}

impl Default for FastTravelMenuState {
    fn default() -> Self {
        Self {
            open: false,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: String::new(),
            locations: Vec::new(),
            status_note: None,
        }
    }
}

impl FastTravelMenuState {
    /// Moves [`Self::selected`] by `delta` (`-1` up, `+1` down) in visible display order
    /// ([`Self::display_order_indices`]) with wrap-around via `rem_euclid`.
    pub fn move_selection(&mut self, delta: i32) {
        let order = self.display_order_indices();
        if order.is_empty() {
            self.selected = 0;
            return;
        }
        let len = order.len() as i64;
        let cur_idx = self.selected.min(self.locations.len().saturating_sub(1));
        let pos = order.iter().position(|&idx| idx == cur_idx).unwrap_or(0) as i64;
        let next_pos = (pos + i64::from(delta)).rem_euclid(len) as usize;
        self.selected = order[next_pos];
    }

    /// Toggles [`Self::sort_mode`] between game order and alphabetical order.
    pub fn toggle_sort(&mut self) -> FastTravelSortMode {
        self.sort_mode = self.sort_mode.toggled();
        self.sort_mode
    }

    /// Cycles [`Self::sort_mode`] and clamps [`Self::selected`] safely against [`Self::locations`]
    /// (`UNVERIFIED` host helper; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn cycle_sort_mode(&mut self) -> FastTravelSortMode {
        self.sort_mode = self.sort_mode.toggled();
        if self.locations.is_empty() {
            self.selected = 0;
        } else if self.selected >= self.locations.len() {
            self.selected = self.locations.len() - 1;
        }
        self.sort_mode
    }

    /// Returns the currently selected [`FastTravelLocationEntry`], clamping safely if `locations`
    /// shrank.
    pub fn selected_location(&self) -> Option<&FastTravelLocationEntry> {
        if self.locations.is_empty() {
            return None;
        }
        let idx = self.selected.min(self.locations.len() - 1);
        self.locations.get(idx)
    }

    /// Returns the [`MapZoneProfile`] of the currently selected destination, or `None` when the
    /// location list is empty (`UNVERIFIED` host helper; lane WG1).
    pub fn selected_destination_profile(&self) -> Option<MapZoneProfile> {
        self.selected_location()
            .map(FastTravelLocationEntry::zone_profile)
    }

    /// Returns the formatted biome/zone subtitle (with active-location badge when current) for
    /// the currently selected destination (`UNVERIFIED` host helper).
    pub fn selected_zone_subtitle(&self) -> Option<String> {
        self.selected_location()
            .map(FastTravelLocationEntry::zone_subtitle)
    }

    /// Returns the destination marked as the player's current map, if any.
    pub fn current_location(&self) -> Option<&FastTravelLocationEntry> {
        self.locations.iter().find(|loc| loc.is_current_map())
    }

    /// True when the currently selected destination is the map the player is already standing in.
    pub fn is_selected_current_map(&self) -> bool {
        self.selected_location()
            .is_some_and(FastTravelLocationEntry::is_current_map)
    }

    /// Activates the currently selected destination, returning [`FastTravelAction::AlreadyHere`]
    /// if the player is already there or [`FastTravelAction::Travel`] otherwise.
    pub fn activate_selected(&self) -> Option<FastTravelAction> {
        if self.locations.is_empty() {
            return None;
        }
        let idx = self.selected.min(self.locations.len() - 1);
        let loc = self.locations.get(idx)?;
        if loc.is_current {
            Some(FastTravelAction::AlreadyHere {
                location_index: idx,
                location_id: loc.id.clone(),
            })
        } else {
            Some(FastTravelAction::Travel {
                location_index: idx,
                location_id: loc.id.clone(),
                outpost_name: loc.outpost_name.clone(),
                display_name: loc.display_name.clone(),
            })
        }
    }

    /// Returns the indices into [`Self::locations`] in the display order dictated by
    /// [`Self::sort_mode`].
    pub fn display_order_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        if self.sort_mode == FastTravelSortMode::Alphabetical {
            indices.sort_by(|&a, &b| {
                let da = self.locations[a].display_name.to_ascii_lowercase();
                let db = self.locations[b].display_name.to_ascii_lowercase();
                da.cmp(&db).then_with(|| a.cmp(&b))
            });
        }
        indices
    }

    /// Returns deterministic indices into [`Self::locations`] sorted by an extended
    /// [`FastTravelBrowseSort`] mode (`StoryOrder`, `Alphabetical`, or `ActiveMissions`;
    /// **UNVERIFIED** host helper, lane WG1).
    pub fn display_order_indices_for(&self, sort: FastTravelBrowseSort) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        match sort {
            FastTravelBrowseSort::StoryOrder => {
                indices.sort_by(|&a, &b| {
                    let ra = self.locations[a].story_order_rank();
                    let rb = self.locations[b].story_order_rank();
                    ra.cmp(&rb).then_with(|| a.cmp(&b))
                });
            }
            FastTravelBrowseSort::Alphabetical => {
                indices.sort_by(|&a, &b| {
                    let da = self.locations[a].display_name.to_ascii_lowercase();
                    let db = self.locations[b].display_name.to_ascii_lowercase();
                    da.cmp(&db).then_with(|| a.cmp(&b))
                });
            }
            FastTravelBrowseSort::ActiveMissions => {
                indices.sort_by(|&a, &b| {
                    let la = &self.locations[a];
                    let lb = &self.locations[b];
                    lb.has_active_missions()
                        .cmp(&la.has_active_missions())
                        .then_with(|| lb.has_turn_in_mission().cmp(&la.has_turn_in_mission()))
                        .then_with(|| lb.active_mission_count().cmp(&la.active_mission_count()))
                        .then_with(|| lb.is_waypoint.cmp(&la.is_waypoint))
                        .then_with(|| la.story_order_rank().cmp(&lb.story_order_rank()))
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
        }
        indices
    }

    /// Reorders [`Self::locations`] in-place according to `sort`, keeping [`Self::selected`]
    /// anchored to the same destination and syncing [`Self::sort_mode`] for Scaleform
    /// (`UNVERIFIED` host helper; lane WG1).
    pub fn apply_browse_sort(&mut self, sort: FastTravelBrowseSort) {
        if self.locations.is_empty() {
            self.selected = 0;
            self.sort_mode = sort.to_swf_sort_mode();
            return;
        }
        let prev_selected = self.selected.min(self.locations.len() - 1);
        let order = self.display_order_indices_for(sort);
        let new_selected = order
            .iter()
            .position(|&idx| idx == prev_selected)
            .unwrap_or(0);
        let old = std::mem::take(&mut self.locations);
        let mut slots: Vec<Option<FastTravelLocationEntry>> = old.into_iter().map(Some).collect();
        self.locations = order
            .into_iter()
            .filter_map(|idx| slots.get_mut(idx).and_then(Option::take))
            .collect();
        self.selected = new_selected.min(self.locations.len().saturating_sub(1));
        self.sort_mode = sort.to_swf_sort_mode();
    }

    /// Filters [`Self::display_order_indices`] case-insensitively against `query` matching
    /// destination `display_name`, `outpost_name`, `category`, or biome label (`UNVERIFIED`).
    pub fn search_indices(&self, query: &str) -> Vec<usize> {
        let needle = query.trim().to_ascii_lowercase();
        let order = self.display_order_indices();
        if needle.is_empty() {
            return order;
        }
        order
            .into_iter()
            .filter(|&idx| {
                let loc = &self.locations[idx];
                loc.display_name.to_ascii_lowercase().contains(&needle)
                    || loc.outpost_name.to_ascii_lowercase().contains(&needle)
                    || loc.category.to_ascii_lowercase().contains(&needle)
                    || loc.biome().label().to_ascii_lowercase().contains(&needle)
            })
            .collect()
    }

    /// Deterministically groups [`Self::display_order_indices`] by [`MapBiomeKind`] (`UNVERIFIED`).
    pub fn group_indices_by_biome(&self) -> Vec<(MapBiomeKind, Vec<usize>)> {
        let mut groups: DetMap<MapBiomeKind, Vec<usize>> = DetMap::new();
        for idx in self.display_order_indices() {
            let biome = self.locations[idx].biome();
            groups.entry(biome).or_default().push(idx);
        }
        groups.into_iter().collect()
    }

    /// Deterministically groups [`Self::display_order_indices`] into ordered
    /// [`FastTravelChapterGroup`] campaign chapter buckets (`UNVERIFIED` host grouping).
    pub fn group_indices_by_chapter(&self) -> Vec<FastTravelChapterGroup> {
        let mut groups: BTreeMap<FastTravelChapter, Vec<usize>> = BTreeMap::new();
        for idx in self.display_order_indices() {
            let chapter = classify_destination_chapter(&self.locations[idx]);
            groups.entry(chapter).or_default().push(idx);
        }
        groups
            .into_iter()
            .map(|(chapter, location_indices)| FastTravelChapterGroup {
                chapter,
                label: chapter.label(),
                location_indices,
            })
            .collect()
    }

    /// Returns deterministic indices into [`Self::locations`] ordered by [`FastTravelSliceSortMode`]
    /// (`StoryOrder`, `SanctuaryFirst`, `Alphabetical`, `DiscoveredFirst`; `UNVERIFIED`).
    pub fn display_order_indices_for_slice(&self, sort: FastTravelSliceSortMode) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.locations.len()).collect();
        match sort {
            FastTravelSliceSortMode::StoryOrder => {
                indices.sort_by(|&a, &b| {
                    let la = &self.locations[a];
                    let lb = &self.locations[b];
                    la.story_order_rank()
                        .cmp(&lb.story_order_rank())
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::SanctuaryFirst => {
                indices.sort_by(|&a, &b| {
                    let la = &self.locations[a];
                    let lb = &self.locations[b];
                    is_sanctuary_destination(lb)
                        .cmp(&is_sanctuary_destination(la))
                        .then_with(|| lb.is_current.cmp(&la.is_current))
                        .then_with(|| la.story_order_rank().cmp(&lb.story_order_rank()))
                        .then_with(|| {
                            la.display_name
                                .to_ascii_lowercase()
                                .cmp(&lb.display_name.to_ascii_lowercase())
                        })
                        .then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::Alphabetical => {
                indices.sort_by(|&a, &b| {
                    let da = self.locations[a].display_name.to_ascii_lowercase();
                    let db = self.locations[b].display_name.to_ascii_lowercase();
                    da.cmp(&db).then_with(|| a.cmp(&b))
                });
            }
            FastTravelSliceSortMode::DiscoveredFirst => {
                // Entries in `FastTravelMenuState::locations` are discovered; preserve discovery
                // arrival order deterministically.
            }
        }
        indices
    }

    /// Reorders [`Self::locations`] in-place according to `sort`, keeping [`Self::selected`]
    /// anchored to the same destination and updating [`Self::sort_mode`] and [`Self::category_header`]
    /// (`UNVERIFIED` host helper).
    pub fn apply_slice_sort(&mut self, sort: FastTravelSliceSortMode) {
        if self.locations.is_empty() {
            self.selected = 0;
            self.sort_mode = sort.to_swf_sort_mode();
            self.category_header = sort.header_suffix().to_string();
            return;
        }
        let prev_selected = self.selected.min(self.locations.len() - 1);
        let order = self.display_order_indices_for_slice(sort);
        let new_selected = order
            .iter()
            .position(|&idx| idx == prev_selected)
            .unwrap_or(0);
        let old = std::mem::take(&mut self.locations);
        let mut slots: Vec<Option<FastTravelLocationEntry>> = old.into_iter().map(Some).collect();
        self.locations = order
            .into_iter()
            .filter_map(|idx| slots.get_mut(idx).and_then(Option::take))
            .collect();
        self.selected = new_selected.min(self.locations.len().saturating_sub(1));
        self.sort_mode = sort.to_swf_sort_mode();
        self.category_header = sort.header_suffix().to_string();
    }
}

/// Interactive click / hover target inside `UI_FastTravelStation.FastTravelStation`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelClickTarget {
    /// A row in `teleport.listPanel` (`location_index` into `state.locations`).
    LocationRow(usize),
    /// A Pandora world-map pin in `teleport.maps` (`location_index` into `state.locations`).
    MapPin(usize),
    /// The sort toggle button (`teleport.listPanel.pcSortButton`).
    SortButton,
    /// The close button (`teleport.pcCloseButton`).
    CloseButton,
}

/// One projected `950x665` stage-space hitbox tracked by [`Bl2FastTravelMovieDriver`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FastTravelHitRect {
    pub target: FastTravelClickTarget,
    pub screen_rect: [f32; 4],
}

/// Diagnostic summary of clips discovered during [`Bl2FastTravelMovieDriver::boot`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FastTravelBootReport {
    pub has_teleport: bool,
    pub has_list_panel: bool,
    pub has_location_missions: bool,
    pub has_maps: bool,
    pub has_tooltips: bool,
    pub has_close_button: bool,
    pub has_sort_button: bool,
}

// ------------------------------------------------------------------------------------------------ pure formatting helpers

/// Formats the universal `#A4E8F3` `SIZE="15"` footer tooltip HTML bar for `teleport.tooltips.tooltips`
/// (`UNVERIFIED` host wording).
pub fn format_fast_travel_tooltip_html(status_note: Option<&str>) -> String {
    let base = "[Enter] Travel   [Escape] Close   [Q] Sort";
    let bar = match status_note.filter(|s| !s.trim().is_empty()) {
        Some(note) => format!("{note}   |   {base}"),
        None => base.to_string(),
    };
    format!(
        "<p align=\"center\"><font face=\"$WillowBody\" size=\"{TOOLTIP_SIZE}\" color=\"{TOOLTIP_COLOR}\">{}</font></p>",
        escape_flash_html(&bar)
    )
}

/// Formats the left-panel list header (`teleport.listPanel.header`) from category & sort mode
/// (`UNVERIFIED` host layout).
pub fn format_fast_travel_list_header(category: &str, sort_mode: FastTravelSortMode) -> String {
    let cat = category.trim();
    if cat.is_empty() {
        sort_mode.header_suffix().to_string()
    } else if sort_mode == FastTravelSortMode::Alphabetical {
        format!("{cat} (A-Z)")
    } else {
        cat.to_string()
    }
}

/// Formats a location row label with an explicit `[CURRENT]` badge when the player is standing in
/// that map (`UNVERIFIED` host wording).
pub fn format_fast_travel_location_label(loc: &FastTravelLocationEntry) -> String {
    if loc.is_current {
        format!("{} [CURRENT]", loc.display_name)
    } else {
        loc.display_name.clone()
    }
}

/// Resolves the highest-priority mission-objective / tracked-waypoint indicator badge for `loc`
/// (`TurnIn` > `InProgressPlot` > `InProgress` > `New` > `More`; `UNVERIFIED`).
pub fn resolve_destination_mission_badge(
    loc: &FastTravelLocationEntry,
) -> Option<FastTravelMissionBadge> {
    let icon_priority = |icon: FastTravelMissionIcon| -> u8 {
        match icon {
            FastTravelMissionIcon::TurnIn => 5,
            FastTravelMissionIcon::InProgressPlot => 4,
            FastTravelMissionIcon::InProgress => 3,
            FastTravelMissionIcon::New => 2,
            FastTravelMissionIcon::More => 1,
            FastTravelMissionIcon::None => 0,
        }
    };
    let best_icon = loc
        .missions
        .iter()
        .map(|m| m.icon)
        .filter(|&icon| icon != FastTravelMissionIcon::None)
        .max_by_key(|&icon| icon_priority(icon));

    if !loc.is_waypoint && best_icon.is_none() {
        return None;
    }
    let icon = best_icon.unwrap_or(FastTravelMissionIcon::InProgressPlot);
    let indicator_tag = match (loc.is_waypoint, icon) {
        (true, FastTravelMissionIcon::TurnIn) => "[TRACKED - TURN IN]",
        (true, _) => "[TRACKED]",
        (false, FastTravelMissionIcon::TurnIn) => "[TURN IN]",
        (false, FastTravelMissionIcon::InProgressPlot | FastTravelMissionIcon::InProgress) => {
            "[MISSION]"
        }
        (false, FastTravelMissionIcon::New) => "[NEW MISSION]",
        (false, FastTravelMissionIcon::More | FastTravelMissionIcon::None) => "[MISSIONS]",
    };
    let color_hex = if loc.is_waypoint && icon != FastTravelMissionIcon::TurnIn {
        0xFFD100
    } else {
        icon.text_color()
    };
    Some(FastTravelMissionBadge {
        icon,
        is_tracked_waypoint: loc.is_waypoint,
        mission_count: loc.missions.len(),
        indicator_tag,
        color_hex,
    })
}

/// Formats a Fast Travel destination row label combining active-mission indicator badge and
/// [`FastTravelDestinationStatus`] tag (`[CURRENT LOCATION]` / `[LOCKED]`; `UNVERIFIED`).
pub fn format_fast_travel_location_badge_label(
    loc: &FastTravelLocationEntry,
    status: FastTravelDestinationStatus,
) -> String {
    let mut out = loc.display_name.clone();
    if status != FastTravelDestinationStatus::Locked
        && let Some(badge) = resolve_destination_mission_badge(loc)
    {
        out.push(' ');
        out.push_str(badge.indicator_tag);
    }
    out.push_str(status.row_suffix());
    out
}

/// Formats the `#A4E8F3` `SIZE="15"` footer tooltip HTML bar taking destination status
/// (`CurrentLocation`, `Locked`, tracked mission) and optional `status_note` override into account
/// (`UNVERIFIED` host wording).
pub fn format_fast_travel_status_tooltip_html(
    loc: Option<&FastTravelLocationEntry>,
    status: Option<FastTravelDestinationStatus>,
    status_note: Option<&str>,
) -> String {
    if let Some(note) = status_note.filter(|s| !s.trim().is_empty()) {
        return format_fast_travel_tooltip_html(Some(note));
    }
    let derived = match (loc, status) {
        (_, Some(FastTravelDestinationStatus::CurrentLocation)) => {
            Some("CURRENT LOCATION (Self-travel disabled)".to_string())
        }
        (_, Some(FastTravelDestinationStatus::Locked)) => {
            Some("LOCKED (Undiscovered station)".to_string())
        }
        (Some(entry), _) => resolve_destination_mission_badge(entry).and_then(|b| {
            if b.is_tracked_waypoint {
                let first_title = entry
                    .missions
                    .first()
                    .map(|m| m.title.as_str())
                    .unwrap_or("Active Objective");
                Some(format!("{} {first_title}", b.indicator_tag))
            } else {
                None
            }
        }),
        _ => None,
    };
    format_fast_travel_tooltip_html(derived.as_deref())
}

/// Formats the left-panel list header for a [`FastTravelSliceSortMode`] (`UNVERIFIED` host wording).
pub fn format_fast_travel_list_header_for_slice(
    category: &str,
    sort: FastTravelSliceSortMode,
) -> String {
    let cat = category.trim();
    if cat.is_empty() {
        sort.header_suffix().to_string()
    } else {
        format!("{cat} ({})", sort.label())
    }
}

/// Computes the top scroll index for a list of `row_count` items with `visible_rows` slots keeping
/// `selected` visible (`UNVERIFIED`).
pub fn fast_travel_scroll_top(
    row_count: usize,
    selected: usize,
    previous_top: usize,
    visible_rows: usize,
) -> usize {
    if visible_rows == 0 || row_count == 0 {
        return 0;
    }
    let max_top = row_count.saturating_sub(visible_rows);
    let mut top = previous_top.min(max_top);
    let sel = selected.min(row_count.saturating_sub(1));
    if sel < top {
        top = sel;
    } else if sel >= top.saturating_add(visible_rows) {
        top = sel.saturating_add(1).saturating_sub(visible_rows);
    }
    top
}

fn hash_fast_travel_state(state: &FastTravelMenuState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &[u8::from(state.open)]);
    mix(&mut h, &(state.selected as u64).to_le_bytes());
    mix(
        &mut h,
        &[match state.sort_mode {
            FastTravelSortMode::GameOrder => 0,
            FastTravelSortMode::Alphabetical => 1,
        }],
    );
    mix(&mut h, state.category_header.as_bytes());
    mix(&mut h, &[0xff]);
    mix(&mut h, &(state.locations.len() as u64).to_le_bytes());
    for loc in &state.locations {
        mix(&mut h, loc.id.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.display_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.outpost_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.category.as_bytes());
        mix(&mut h, &[u8::from(loc.is_current), u8::from(loc.is_waypoint)]);
        mix(&mut h, &(loc.missions.len() as u64).to_le_bytes());
        for m in &loc.missions {
            mix(&mut h, m.title.as_bytes());
            mix(&mut h, &[m.icon.swf_index() as u8]);
        }
    }
    if let Some(ref note) = state.status_note {
        mix(&mut h, &[1]);
        mix(&mut h, note.as_bytes());
    } else {
        mix(&mut h, &[0]);
    }
    h
}

fn hash_location_catalog(state: &FastTravelMenuState) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, &(state.locations.len() as u64).to_le_bytes());
    for loc in &state.locations {
        mix(&mut h, loc.id.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.display_name.as_bytes());
        mix(&mut h, &[0xfe]);
        mix(&mut h, loc.outpost_name.as_bytes());
        mix(&mut h, &[u8::from(loc.is_current), u8::from(loc.is_waypoint)]);
        mix(&mut h, &(loc.missions.len() as u64).to_le_bytes());
        for m in &loc.missions {
            mix(&mut h, m.title.as_bytes());
            mix(&mut h, &[m.icon.swf_index() as u8]);
        }
    }
    h
}

// ------------------------------------------------------------------------------------------------ Bl2FastTravelMovieDriver

/// Stateful diff-pushing Scaleform driver for Borderlands 2's native
/// `UI_FastTravelStation.FastTravelStation` menu running inside [`RuffleMoviePlayer`].
pub struct Bl2FastTravelMovieDriver {
    movie: MovieHandle,
    booted: bool,
    boot_report: FastTravelBootReport,
    tilt: Menu3dTilt,
    scroll_top: usize,
    hovered: Option<FastTravelClickTarget>,
    hit_rects: Vec<FastTravelHitRect>,
    /// Visible row slot (`0..FAST_TRAVEL_VISIBLE_ROWS`) for each `LocationRow` entry in
    /// [`Self::hit_rects`], so `hit_test` always resolves live `state.display_order_indices()`
    /// even after a sort toggle or list shrink before the next `sync_state`.
    hit_row_slots: Vec<Option<usize>>,
    last_catalog_hash: Option<u64>,
    last_sort_mode: Option<FastTravelSortMode>,
    last_state_hash: Option<u64>,
    last_open: Option<bool>,
    intro_tweens_settled: bool,
    clip_presence_cache: BTreeMap<String, bool>,
    last_header_label: Option<String>,
    last_tooltip_html: Option<String>,
    last_selected_map_outpost: Option<String>,
    last_waypoint_map_outpost: Option<String>,
    locked_location_ids: BTreeSet<String>,
    warp_banner: FastTravelWarpBannerState,
    slice_sort_mode: Option<FastTravelSliceSortMode>,
    settle_frames_remaining: u8,
    last_frames_stepped: u64,
    avm_calls_total: u64,
}

impl Bl2FastTravelMovieDriver {
    /// Creates a new driver bound to a loaded `UI_FastTravelStation/FastTravelStation.swf`
    /// [`MovieHandle`].
    pub fn new(movie: MovieHandle) -> Self {
        Self {
            movie,
            booted: false,
            boot_report: FastTravelBootReport::default(),
            tilt: Menu3dTilt::from_movie_pose(
                DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG,
                FAST_TRAVEL_STAGE_WIDTH * 0.5,
                FAST_TRAVEL_STAGE_HEIGHT * 0.5,
            ),
            scroll_top: 0,
            hovered: None,
            hit_rects: Vec::new(),
            hit_row_slots: Vec::new(),
            last_catalog_hash: None,
            last_sort_mode: None,
            last_state_hash: None,
            last_open: None,
            intro_tweens_settled: false,
            clip_presence_cache: BTreeMap::new(),
            last_header_label: None,
            last_tooltip_html: None,
            last_selected_map_outpost: None,
            last_waypoint_map_outpost: None,
            locked_location_ids: BTreeSet::new(),
            warp_banner: FastTravelWarpBannerState::idle(),
            slice_sort_mode: None,
            settle_frames_remaining: 0,
            last_frames_stepped: 0,
            avm_calls_total: 0,
        }
    }

    /// Underlying [`MovieHandle`] driven by this Fast Travel driver.
    pub const fn movie(&self) -> MovieHandle {
        self.movie
    }

    /// True once [`Self::boot`] has succeeded.
    pub const fn is_booted(&self) -> bool {
        self.booted
    }

    /// Clip availability detected during [`Self::boot`].
    pub const fn boot_report(&self) -> FastTravelBootReport {
        self.boot_report
    }

    /// Current stage-space 3D perspective tilt (`teleport._yrotation`, default `6.0 deg`).
    pub const fn menu_tilt(&self) -> Menu3dTilt {
        self.tilt
    }

    /// True while booting or settling before returning to 0-render idle caching.
    pub const fn needs_settle_frames(&self) -> bool {
        !self.booted || self.settle_frames_remaining > 0
    }

    /// Cumulative AVM1 bridge calls issued by this driver (used by diff-skip unit tests).
    pub const fn avm_calls_total(&self) -> u64 {
        self.avm_calls_total
    }

    /// Currently projected `950x665` stage-space hitboxes.
    pub fn hit_rects(&self) -> &[FastTravelHitRect] {
        &self.hit_rects
    }

    /// Most recently hovered interactive target from [`Self::pointer_move`].
    pub const fn hovered_target(&self) -> Option<FastTravelClickTarget> {
        self.hovered
    }

    /// Current warp-countdown / cancel banner state (`UNVERIFIED` host UI state).
    pub fn warp_banner(&self) -> &FastTravelWarpBannerState {
        &self.warp_banner
    }

    /// Updates the active warp-countdown / cancel banner state, forcing a diff sync if its banner
    /// text changed (`UNVERIFIED`).
    pub fn set_warp_banner(&mut self, banner: FastTravelWarpBannerState) {
        if self.warp_banner != banner {
            self.warp_banner = banner;
            self.last_state_hash = None;
        }
    }

    /// Advances the active warp countdown by `dt_seconds` (safe against `NaN`/`±Inf`/negative `dt`).
    /// Returns `true` when the countdown finishes and transitions to `ReadyToWarp`.
    pub fn tick_warp_banner(&mut self, dt_seconds: f32) -> bool {
        let prev_text = self.warp_banner.banner_text();
        let ready = self.warp_banner.tick(dt_seconds);
        if self.warp_banner.banner_text() != prev_text {
            self.last_state_hash = None;
        }
        ready
    }

    /// Cancels an active warp countdown and surfaces the cancel banner on next sync (`UNVERIFIED`).
    pub fn cancel_warp_banner(&mut self) -> bool {
        let cancelled = self.warp_banner.cancel();
        if cancelled {
            self.last_state_hash = None;
        }
        cancelled
    }

    /// Optional active 4-mode [`FastTravelSliceSortMode`] tracked on this driver (`UNVERIFIED`).
    pub const fn slice_sort_mode(&self) -> Option<FastTravelSliceSortMode> {
        self.slice_sort_mode
    }

    /// Sets the active 4-mode [`FastTravelSliceSortMode`] (`UNVERIFIED`).
    pub fn set_slice_sort_mode(&mut self, mode: Option<FastTravelSliceSortMode>) {
        if self.slice_sort_mode != mode {
            self.slice_sort_mode = mode;
            self.last_state_hash = None;
        }
    }

    /// Cycles the driver's [`FastTravelSliceSortMode`] deterministically through all 4 modes
    /// (`StoryOrder -> SanctuaryFirst -> Alphabetical -> DiscoveredFirst -> StoryOrder`).
    pub fn cycle_slice_sort_mode(&mut self) -> FastTravelSliceSortMode {
        let next = self
            .slice_sort_mode
            .map_or(FastTravelSliceSortMode::StoryOrder, FastTravelSliceSortMode::next);
        self.slice_sort_mode = Some(next);
        self.last_state_hash = None;
        next
    }

    /// Replaces the set of locked/undiscovered location IDs that display a dimmed `"LOCKED"`
    /// badge and cannot be activated by pointer click. Invalidates the diff cache ONLY when the
    /// set actually changes (zero idle churn; `UNVERIFIED`).
    pub fn set_locked_location_ids(&mut self, ids: BTreeSet<String>) {
        if self.locked_location_ids != ids {
            self.locked_location_ids = ids;
            self.last_state_hash = None;
        }
    }

    /// Currently locked/undiscovered location IDs tracked by this driver (`UNVERIFIED`).
    pub fn locked_location_ids(&self) -> &BTreeSet<String> {
        &self.locked_location_ids
    }

    /// True when `location_id` is currently marked locked/undiscovered on this driver.
    pub fn is_location_locked(&self, location_id: &str) -> bool {
        self.locked_location_ids.contains(location_id)
    }

    /// Resolves the [`FastTravelDestinationStatus`] badge for `loc` under this driver's lock set
    /// (`UNVERIFIED`).
    pub fn destination_status_for(&self, loc: &FastTravelLocationEntry) -> FastTravelDestinationStatus {
        let locked = self.is_location_locked(&loc.id);
        loc.destination_status(!locked, false)
    }

    /// Boots `FastTravelStation.swf` safely within [`FAST_TRAVEL_PREWARM_FRAMES`], jumps to the
    /// `"teleport"` frame (frame 3), forces all CLIK intro tweens to completion via
    /// `tweenEnd(true)` so release builds never freeze mid-tween, softens `ring`, hides
    /// `listPanel.training`, and probes all clips gracefully without panicking if optional clips
    /// are absent in synthetic mocks.
    pub fn boot(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<FastTravelBootReport, MovieError> {
        if self.booted {
            return Ok(self.boot_report);
        }

        let mut loaded_ok = false;
        for _ in 0..FAST_TRAVEL_PREWARM_FRAMES {
            let total = self.get_number(player, "_totalframes")?;
            let loaded = self.get_number(player, "_framesloaded")?;
            if total.is_finite() && total > 0.0 && loaded.is_finite() && loaded >= total {
                loaded_ok = true;
                break;
            }
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
        }
        if !loaded_ok {
            return Err(MovieError::Backend(
                "FastTravelStation movie did not finish loading frames within boot budget"
                    .to_string(),
            ));
        }

        // Advance to frame `"teleport"` (frame 3 in real `FastTravelStation.swf`).
        let total = self.get_number(player, "_totalframes")?;
        if total.is_finite() && total >= 3.0 {
            let _ = self.invoke_raw(
                player,
                "gotoAndStop",
                &[AsValue::String("teleport".to_string())],
            );
            let _ = player.advance(self.movie, 1.0 / 24.0)?;
            if !self.clip_exists(player, "teleport")? {
                let _ = self.invoke_raw(player, "gotoAndStop", &[AsValue::Number(3.0)]);
                let _ = player.advance(self.movie, 1.0 / 24.0)?;
            }
        }

        let has_teleport = self.clip_exists(player, "teleport")?;
        let has_list_panel = has_teleport && self.clip_exists(player, "teleport.listPanel")?;
        let has_location_missions =
            has_teleport && self.clip_exists(player, "teleport.locationMissions")?;
        let has_maps = has_teleport && self.clip_exists(player, "teleport.maps")?;
        let has_tooltips = has_teleport
            && (self.clip_exists(player, "teleport.tooltips.tooltips")?
                || self.clip_exists(player, "teleport.tooltips")?);
        let has_close_button =
            has_teleport && self.clip_exists(player, "teleport.pcCloseButton")?;
        let has_sort_button =
            has_list_panel && self.clip_exists(player, "teleport.listPanel.pcSortButton")?;

        if self.clip_exists(player, "ring")? {
            let _ = self.set_number(player, "ring._alpha", FAST_TRAVEL_RING_ALPHA);
        }
        if has_list_panel && self.clip_exists(player, "teleport.listPanel.training")? {
            let _ = self.set_bool(player, "teleport.listPanel.training._visible", false);
        }
        if has_teleport {
            self.finish_intro_tweens(player)?;
            // Scale and shift `teleport` slightly left so the Pandora map clears 3rd-person Maya
            // standing in profile on the right (`02_real_fast_travel_menu.png`; UNVERIFIED).
            let cur_x = self.get_number(player, "teleport._x")?;
            let cur_y = self.get_number(player, "teleport._y")?;
            if cur_x.is_finite() && cur_y.is_finite() {
                let _ = self.set_number(player, "teleport._xscale", FAST_TRAVEL_TELEPORT_SCALE_PCT);
                let _ = self.set_number(player, "teleport._yscale", FAST_TRAVEL_TELEPORT_SCALE_PCT);
                let _ = self.set_number(player, "teleport._x", cur_x + FAST_TRAVEL_TELEPORT_SHIFT_X);
                let _ = self.set_number(player, "teleport._y", cur_y + FAST_TRAVEL_TELEPORT_SHIFT_Y);
            }
            // Initialize header labels only when empty or unresolved `$<StringAliasMap:...>`
            // placeholders remain, preserving any `.int` localization already resolved into the SWF.
            if self.clip_exists(player, "teleport.fastTravelTab")?
                && self.needs_placeholder_fallback(player, "teleport.fastTravelTab.text")?
            {
                let _ = self.set_string(player, "teleport.fastTravelTab.text", "FAST TRAVEL");
            }
            if has_location_missions
                && self.clip_exists(player, "teleport.locationMissions.headerText")?
                && self.needs_placeholder_fallback(
                    player,
                    "teleport.locationMissions.headerText.text",
                )?
            {
                let _ = self.set_string(
                    player,
                    "teleport.locationMissions.headerText.text",
                    "WHILE YOU'RE THERE...",
                );
            }
        }

        self.boot_report = FastTravelBootReport {
            has_teleport,
            has_list_panel,
            has_location_missions,
            has_maps,
            has_tooltips,
            has_close_button,
            has_sort_button,
        };
        self.update_3d_tilt(player)?;
        self.intro_tweens_settled = true;
        self.booted = true;
        self.settle_frames_remaining = FAST_TRAVEL_SETTLE_FRAMES;
        self.last_frames_stepped = player.frames_stepped(self.movie).unwrap_or(0);
        Ok(self.boot_report)
    }

    /// Diff-pushes `state` into the booted `UI_FastTravelStation.FastTravelStation` movie.
    ///
    /// Returns `Ok(true)` when state changed and was pushed into AVM1, or `Ok(false)` when
    /// skipped via diff-caching (issuing **0 AVM1 calls** once settled).
    pub fn sync_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<bool, MovieError> {
        if !self.booted {
            self.boot(player)?;
        }

        let mut state_hash = hash_fast_travel_state(state);
        if let Some(banner) = self.warp_banner.banner_text() {
            for &b in banner.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
        if let Some(mode) = self.slice_sort_mode {
            let tag = match mode {
                FastTravelSliceSortMode::StoryOrder => 11u8,
                FastTravelSliceSortMode::SanctuaryFirst => 12u8,
                FastTravelSliceSortMode::Alphabetical => 13u8,
                FastTravelSliceSortMode::DiscoveredFirst => 14u8,
            };
            state_hash ^= u64::from(tag);
            state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        state_hash ^= self.locked_location_ids.len() as u64;
        state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        for locked_id in &self.locked_location_ids {
            for &b in locked_id.as_bytes() {
                state_hash ^= u64::from(b);
                state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
            state_hash ^= 0xfdu64;
            state_hash = state_hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let state_changed = self.last_state_hash != Some(state_hash);
        if !state_changed && self.settle_frames_remaining == 0 {
            return Ok(false);
        }

        let stepped = player
            .frames_stepped(self.movie)
            .unwrap_or(self.last_frames_stepped);
        let frame_advanced = stepped != self.last_frames_stepped;
        self.last_frames_stepped = stepped;

        if !state_changed {
            if frame_advanced {
                self.settle_frames_remaining = self.settle_frames_remaining.saturating_sub(1);
                if self.settle_frames_remaining == 0 {
                    if self.boot_report.has_teleport {
                        self.finish_intro_tweens(player)?;
                    }
                    self.update_3d_tilt(player)?;
                    self.refresh_hit_targets(player, state)?;
                }
            }
            return Ok(false);
        }

        self.sync_state_inner(player, state)?;
        self.last_state_hash = Some(state_hash);
        self.settle_frames_remaining = FAST_TRAVEL_SETTLE_FRAMES;
        self.update_3d_tilt(player)?;
        self.refresh_hit_targets(player, state)?;
        Ok(true)
    }

    /// Hit-tests normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]` without
    /// mutating `state`.
    pub fn hit_test(
        &self,
        norm_x: f32,
        norm_y: f32,
        state: &FastTravelMenuState,
    ) -> Option<FastTravelClickTarget> {
        if !state.open
            || !norm_x.is_finite()
            || !norm_y.is_finite()
            || !(0.0..=1.0).contains(&norm_x)
            || !(0.0..=1.0).contains(&norm_y)
        {
            return None;
        }
        let stage_x = norm_x * (FAST_TRAVEL_STAGE_WIDTH as f32);
        let stage_y = norm_y * (FAST_TRAVEL_STAGE_HEIGHT as f32);

        if !self.hit_rects.is_empty() {
            let order = state.display_order_indices();
            for (i, hit) in self.hit_rects.iter().enumerate().rev() {
                if !point_in_rect(stage_x, stage_y, hit.screen_rect) {
                    continue;
                }
                match hit.target {
                    FastTravelClickTarget::LocationRow(cached_idx) => {
                        let resolved = self
                            .hit_row_slots
                            .get(i)
                            .and_then(|s| *s)
                            .map_or(Some(cached_idx), |slot| {
                                order.get(self.scroll_top.saturating_add(slot)).copied()
                            });
                        if let Some(loc_idx) = resolved
                            && loc_idx < state.locations.len()
                        {
                            return Some(FastTravelClickTarget::LocationRow(loc_idx));
                        }
                    }
                    FastTravelClickTarget::MapPin(loc_idx) => {
                        if loc_idx < state.locations.len() {
                            return Some(FastTravelClickTarget::MapPin(loc_idx));
                        }
                    }
                    other => return Some(other),
                }
            }
            return None;
        }

        // Fallback deterministic stage rects when queried before first sync.
        if point_in_rect(stage_x, stage_y, FALLBACK_CLOSE_RECT) {
            return Some(FastTravelClickTarget::CloseButton);
        }
        if point_in_rect(stage_x, stage_y, FALLBACK_SORT_RECT) {
            return Some(FastTravelClickTarget::SortButton);
        }
        let order = state.display_order_indices();
        let visible = order.len().min(FAST_TRAVEL_VISIBLE_ROWS);
        for (slot, &loc_idx) in order.iter().take(visible).enumerate() {
            let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
            let rect = [
                FALLBACK_LIST_X0,
                y0,
                FALLBACK_LIST_X1,
                y0 + FALLBACK_LIST_ROW_HEIGHT,
            ];
            if point_in_rect(stage_x, stage_y, rect) {
                return Some(FastTravelClickTarget::LocationRow(loc_idx));
            }
        }
        None
    }

    /// Updates mouse hover state for normalized viewport coordinates `(norm_x, norm_y)` in
    /// `[0.0, 1.0]`. Hovering a location row or Pandora world-map pin moves `state.selected` to
    /// that location so the yellow highlight bar and mission summary follow the cursor.
    pub fn pointer_move(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelClickTarget> {
        let target = self.hit_test(norm_x, norm_y, state);
        self.hovered = target;
        match target {
            Some(FastTravelClickTarget::LocationRow(idx))
            | Some(FastTravelClickTarget::MapPin(idx))
                if idx < state.locations.len() =>
            {
                state.selected = idx;
            }
            _ => {}
        }
        target
    }

    /// Handles a mouse click at normalized viewport coordinates `(norm_x, norm_y)` in `[0.0, 1.0]`.
    pub fn pointer_click(
        &mut self,
        norm_x: f32,
        norm_y: f32,
        state: &mut FastTravelMenuState,
    ) -> Option<FastTravelAction> {
        let target = self.hit_test(norm_x, norm_y, state)?;
        self.hovered = Some(target);
        match target {
            FastTravelClickTarget::LocationRow(idx) | FastTravelClickTarget::MapPin(idx) => {
                if idx >= state.locations.len() {
                    return None;
                }
                if self.is_location_locked(&state.locations[idx].id) {
                    return None;
                }
                state.selected = idx;
                state.activate_selected()
            }
            FastTravelClickTarget::SortButton => {
                let next = state.toggle_sort();
                Some(FastTravelAction::ToggleSort(next))
            }
            FastTravelClickTarget::CloseButton => {
                state.open = false;
                Some(FastTravelAction::Close)
            }
        }
    }

    // -------------------------------------------------------------------------------------------- internal sync

    fn sync_state_inner(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<(), MovieError> {
        let reopened = self.last_open != Some(state.open);
        if reopened {
            if self.boot_report.has_teleport {
                let _ = self.set_bool(player, "teleport._visible", state.open);
            }
            if self.clip_exists_cached(player, "ring")? {
                let _ = self.set_bool(player, "ring._visible", state.open);
            }
            self.last_open = Some(state.open);
            if state.open {
                self.intro_tweens_settled = false;
            }
        }
        if !state.open {
            return Ok(());
        }

        // Force CLIK intro tweens to end on boot / reopen so panels never freeze transparent in release.
        if self.boot_report.has_teleport && !self.intro_tweens_settled {
            self.finish_intro_tweens(player)?;
            self.intro_tweens_settled = true;
        }

        let order = state.display_order_indices();
        let selected_idx = if state.locations.is_empty() {
            0
        } else {
            state.selected.min(state.locations.len() - 1)
        };
        let display_selected = order
            .iter()
            .position(|&i| i == selected_idx)
            .unwrap_or(0);
        let current_idx = state
            .locations
            .iter()
            .position(|l| l.is_current)
            .map_or(-1.0, |i| i as f64);
        let waypoint_idx = state
            .locations
            .iter()
            .position(|l| l.is_waypoint)
            .map_or(-1.0, |i| i as f64);

        // 1. Push full location catalog + cached missions when the catalog changed.
        let catalog_hash = hash_location_catalog(state);
        if self.last_catalog_hash != Some(catalog_hash) && self.boot_report.has_teleport {
            let display_names: Vec<AsValue> = state
                .locations
                .iter()
                .map(|l| AsValue::String(l.display_name.clone()))
                .collect();
            let outpost_names: Vec<AsValue> = state
                .locations
                .iter()
                .map(|l| AsValue::String(l.outpost_name.clone()))
                .collect();
            let _ = self.invoke_raw(
                player,
                "teleport.setLocationData",
                &[
                    AsValue::Array(display_names),
                    AsValue::Array(outpost_names),
                    AsValue::Number(current_idx),
                    AsValue::Number(waypoint_idx),
                ],
            );

            for (loc_idx, loc) in state.locations.iter().enumerate() {
                let mission_names: Vec<AsValue> = loc
                    .missions
                    .iter()
                    .take(FAST_TRAVEL_MAX_MISSION_LINES)
                    .map(|m| AsValue::String(m.title.clone()))
                    .collect();
                let mission_types: Vec<AsValue> = loc
                    .missions
                    .iter()
                    .take(FAST_TRAVEL_MAX_MISSION_LINES)
                    .map(|m| AsValue::Number(m.icon.swf_index()))
                    .collect();
                let _ = self.invoke_raw(
                    player,
                    "teleport.cacheLocationMissionData",
                    &[
                        AsValue::Number(loc_idx as f64),
                        AsValue::Array(mission_names),
                        AsValue::Array(mission_types),
                    ],
                );
            }
            self.last_catalog_hash = Some(catalog_hash);
            self.last_sort_mode = None;
            self.last_selected_map_outpost = None;
            self.last_waypoint_map_outpost = None;
        }

        // 2. Sync sort mode & `LOCATIONS` header.
        let header_label =
            format_fast_travel_list_header(&state.category_header, state.sort_mode);
        if self.last_sort_mode != Some(state.sort_mode) && self.boot_report.has_teleport {
            let _ = self.invoke_raw(
                player,
                "teleport.setSortMode",
                &[
                    AsValue::Number(state.sort_mode.swf_code()),
                    AsValue::String(header_label.clone()),
                ],
            );
            self.last_sort_mode = Some(state.sort_mode);
            self.last_header_label = None;
        }
        if self.boot_report.has_list_panel
            && self.last_header_label.as_deref() != Some(header_label.as_str())
            && self.clip_exists_cached(player, "teleport.listPanel.header")?
        {
            let _ = self.set_html_text(
                player,
                "teleport.listPanel.header",
                &format!(
                    "<font face=\"$WillowCompact\" size=\"18\" color=\"#E6F2FA\">{}</font>",
                    escape_flash_html(&header_label)
                ),
            );
            self.last_header_label = Some(header_label);
        }

        // 3. Sync `LocationListPanel` selection, scroll window, and current-location / locked markers.
        if self.boot_report.has_list_panel {
            self.scroll_top = fast_travel_scroll_top(
                order.len(),
                display_selected,
                self.scroll_top,
                FAST_TRAVEL_VISIBLE_ROWS,
            );
            let _ = self.set_number(
                player,
                "teleport.listPanel.scrollPosition",
                self.scroll_top as f64,
            );
            if !order.is_empty() {
                let _ = self.set_number(
                    player,
                    "teleport.listPanel.selectedIndex",
                    display_selected as f64,
                );
            }
            if self.clip_exists_cached(player, "teleport.listPanel.training")? {
                let _ = self.set_bool(player, "teleport.listPanel.training._visible", false);
            }
            let has_up = self.scroll_top > 0;
            let has_down = self.scroll_top.saturating_add(FAST_TRAVEL_VISIBLE_ROWS) < order.len();
            if self.clip_exists_cached(player, "teleport.listPanel.moreUp")? {
                let _ = self.set_bool(player, "teleport.listPanel.moreUp._visible", has_up);
            }
            if self.clip_exists_cached(player, "teleport.listPanel.moreDown")? {
                let _ = self.set_bool(player, "teleport.listPanel.moreDown._visible", has_down);
            }

            // Directly reinforce `sel1..sel13` current-location, waypoint, and locked alpha states
            // for both real Scaleform clips and synthetic mocks.
            for slot in 0..FAST_TRAVEL_VISIBLE_ROWS {
                let sel_clip = format!("teleport.listPanel.sel{}", slot + 1);
                if !self.clip_exists_cached(player, &sel_clip)? {
                    continue;
                }
                let disp_idx = self.scroll_top + slot;
                if let Some(&loc_idx) = order.get(disp_idx)
                    && let Some(loc) = state.locations.get(loc_idx)
                {
                    let status = self.destination_status_for(loc);
                    let _ = self.set_bool(player, &format!("{sel_clip}._visible"), true);
                    let _ = self.set_number(player, &format!("{sel_clip}._alpha"), status.row_alpha());
                    let _ = self.invoke_raw(
                        player,
                        &format!("{sel_clip}.markAsCurrentLocation"),
                        &[AsValue::Bool(status == FastTravelDestinationStatus::CurrentLocation)],
                    );
                    let _ = self.invoke_raw(
                        player,
                        &format!("{sel_clip}.markAsCurrentWaypoint"),
                        &[AsValue::Bool(
                            status != FastTravelDestinationStatus::Locked && loc.is_waypoint,
                        )],
                    );
                } else {
                    let _ = self.set_bool(player, &format!("{sel_clip}._visible"), false);
                    let _ = self.invoke_raw(
                        player,
                        &format!("{sel_clip}.markAsCurrentLocation"),
                        &[AsValue::Bool(false)],
                    );
                    let _ = self.invoke_raw(
                        player,
                        &format!("{sel_clip}.markAsCurrentWaypoint"),
                        &[AsValue::Bool(false)],
                    );
                }
            }
        }

        // 4. Sync bottom-left `WHILE YOU'RE THERE...` panel (`teleport.locationMissions`).
        if self.boot_report.has_location_missions {
            let selected_loc = state.locations.get(selected_idx);
            let missions = selected_loc.map_or(&[][..], |l| l.missions.as_slice());
            let has_missions = !missions.is_empty();
            let _ = self.set_bool(player, "teleport.locationMissions._visible", has_missions);
            if has_missions {
                if self.clip_exists_cached(player, "teleport.locationMissions.headerText")?
                    && self.needs_placeholder_fallback(
                        player,
                        "teleport.locationMissions.headerText.text",
                    )?
                {
                    let _ = self.set_string(
                        player,
                        "teleport.locationMissions.headerText.text",
                        "WHILE YOU'RE THERE...",
                    );
                }
                for slot in 0..FAST_TRAVEL_MAX_MISSION_LINES {
                    let line_clip = format!("teleport.locationMissions.line{}", slot + 1);
                    let icon_clip = format!("teleport.locationMissions.missionIcon{}", slot + 1);
                    if let Some(m) = missions.get(slot) {
                        if self.clip_exists_cached(player, &line_clip)? {
                            let _ = self.set_bool(player, &format!("{line_clip}._visible"), true);
                            let _ = self.set_string(player, &format!("{line_clip}.text"), &m.title);
                            let _ = self.set_number(
                                player,
                                &format!("{line_clip}.textColor"),
                                f64::from(m.icon.text_color()),
                            );
                        }
                        if self.clip_exists_cached(player, &icon_clip)? {
                            let _ = self.set_bool(player, &format!("{icon_clip}._visible"), true);
                            let _ = self.invoke_raw(
                                player,
                                &format!("{icon_clip}.gotoAndStop"),
                                &[AsValue::String(m.icon.frame_label().to_string())],
                            );
                        }
                    } else {
                        if self.clip_exists_cached(player, &line_clip)? {
                            let _ = self.set_bool(player, &format!("{line_clip}._visible"), false);
                            let _ = self.set_string(player, &format!("{line_clip}.text"), "");
                        }
                        if self.clip_exists_cached(player, &icon_clip)? {
                            let _ = self.invoke_raw(
                                player,
                                &format!("{icon_clip}.gotoAndStop"),
                                &[AsValue::String("none".to_string())],
                            );
                        }
                    }
                }
                let _ = self.invoke_raw(
                    player,
                    "teleport.locationMissions.bkgd.tweenEnd",
                    &[AsValue::Bool(true)],
                );
            }
        }

        // 5. Sync right-hand Pandora world map (`teleport.maps`) pins & selected highlight.
        if self.boot_report.has_maps {
            for (loc_idx, loc) in state.locations.iter().enumerate() {
                if loc.outpost_name.is_empty() {
                    continue;
                }
                let pin_path = format!("teleport.maps.{}", loc.outpost_name);
                if self.clip_exists_cached(player, &pin_path)? {
                    let status = self.destination_status_for(loc);
                    let is_locked = status == FastTravelDestinationStatus::Locked;
                    let is_sel = loc_idx == selected_idx && !is_locked;
                    let _ = self.set_bool(player, &format!("{pin_path}.disabled"), is_locked);
                    let _ = self.set_bool(player, &format!("{pin_path}.selected"), is_sel);
                    let _ = self.invoke_raw(
                        player,
                        &format!("{pin_path}.markAsCurrentLocation"),
                        &[AsValue::Bool(status == FastTravelDestinationStatus::CurrentLocation)],
                    );
                    let _ = self.invoke_raw(
                        player,
                        &format!("{pin_path}.markAsCurrentWaypoint"),
                        &[AsValue::Bool(!is_locked && loc.is_waypoint)],
                    );
                }
            }
            if let Some(sel_loc) = state.locations.get(selected_idx)
                && !sel_loc.outpost_name.is_empty()
                && self.last_selected_map_outpost.as_deref() != Some(sel_loc.outpost_name.as_str())
            {
                let _ = self.invoke_raw(
                    player,
                    "teleport.maps.setSelectedMapLocation",
                    &[AsValue::String(sel_loc.outpost_name.clone())],
                );
                self.last_selected_map_outpost = Some(sel_loc.outpost_name.clone());
            }
            if let Some(wp_loc) = state.locations.iter().find(|l| l.is_waypoint)
                && !wp_loc.outpost_name.is_empty()
                && self.last_waypoint_map_outpost.as_deref() != Some(wp_loc.outpost_name.as_str())
            {
                let _ = self.invoke_raw(
                    player,
                    "teleport.maps.setCurrentWaypointLocation",
                    &[AsValue::String(wp_loc.outpost_name.clone())],
                );
                self.last_waypoint_map_outpost = Some(wp_loc.outpost_name.clone());
            }
        }

        // 6. Universal `#A4E8F3` `SIZE="15"` footer tooltip bar (`teleport.tooltips.tooltips`),
        // prioritizing any active warp-countdown / cancel banner, then status_note, then
        // CurrentLocation / Locked / tracked-mission badge context.
        if self.boot_report.has_tooltips {
            let banner_text = self.warp_banner.banner_text();
            let effective_note = banner_text
                .as_deref()
                .or(state.status_note.as_deref());
            let selected_loc = state.locations.get(selected_idx);
            let selected_status = selected_loc.map(|l| self.destination_status_for(l));
            let tip_html =
                format_fast_travel_status_tooltip_html(selected_loc, selected_status, effective_note);
            if self.last_tooltip_html.as_deref() != Some(tip_html.as_str()) {
                if self.clip_exists_cached(player, "teleport.tooltips.tooltips")? {
                    let _ = self.set_html_text(player, "teleport.tooltips.tooltips", &tip_html);
                } else {
                    let _ = self.set_html_text(player, "teleport.tooltips", &tip_html);
                }
                self.last_tooltip_html = Some(tip_html);
            }
        }

        Ok(())
    }

    /// Forces all CLIK `Tween` instances on `FastTravelStation.swf`'s `"teleport"` frame to end
    /// immediately (`tweenEnd(true)`) and guarantees panels sit at full opacity (`_alpha = 100`)
    /// so release builds never freeze mid-tween (`UNVERIFIED` Ruffle workaround).
    fn finish_intro_tweens(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        for clip in [
            "teleport",
            "teleport.listPanel",
            "teleport.locationMissions",
            "teleport.locationMissions.bkgd",
            "teleport.maps",
            "teleport.tooltips",
        ] {
            if self.clip_exists(player, clip)? {
                let _ = self.invoke_raw(
                    player,
                    &format!("{clip}.tweenEnd"),
                    &[AsValue::Bool(true)],
                );
                let alpha = self.get_number(player, &format!("{clip}._alpha"))?;
                if alpha.is_finite() && alpha < 99.0 {
                    let _ = self.set_number(player, &format!("{clip}._alpha"), 100.0);
                }
            }
        }
        Ok(())
    }

    fn update_3d_tilt(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        let yrot = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._yrotation")?
        } else {
            f64::NAN
        };
        let ox = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._x")?
        } else {
            f64::NAN
        };
        let oy = if self.boot_report.has_teleport {
            self.get_number(player, "teleport._y")?
        } else {
            f64::NAN
        };
        let deg = if yrot.is_finite() && yrot.abs() > 0.01 {
            yrot
        } else {
            DEFAULT_FAST_TRAVEL_Y_ROTATION_DEG
        };
        let x = if ox.is_finite() && ox.abs() > 0.01 {
            ox
        } else {
            FAST_TRAVEL_STAGE_WIDTH * 0.5
        };
        let y = if oy.is_finite() && oy.abs() > 0.01 {
            oy
        } else {
            FAST_TRAVEL_STAGE_HEIGHT * 0.5
        };
        self.tilt = Menu3dTilt::from_movie_pose(deg, x, y);
        Ok(())
    }

    fn refresh_hit_targets(
        &mut self,
        player: &mut RuffleMoviePlayer,
        state: &FastTravelMenuState,
    ) -> Result<(), MovieError> {
        self.hit_rects.clear();
        self.hit_row_slots.clear();
        if !state.open {
            return Ok(());
        }

        // 1. Visible location rows (`sel1..sel13`).
        let order = state.display_order_indices();
        let end = self
            .scroll_top
            .saturating_add(FAST_TRAVEL_VISIBLE_ROWS)
            .min(order.len());
        let mut pushed_live_rows = false;
        if self.boot_report.has_list_panel {
            for (slot, disp_idx) in (self.scroll_top..end).enumerate() {
                let loc_idx = order[disp_idx];
                let sel_clip = format!("teleport.listPanel.sel{}", slot + 1);
                if let Some(b) = self.read_bounds_root(player, &sel_clip)?
                    && b.width() > 12.0
                    && b.height() > 6.0
                {
                    let rect = self.tilt.project_rect_f32(b);
                    self.hit_rects.push(FastTravelHitRect {
                        target: FastTravelClickTarget::LocationRow(loc_idx),
                        screen_rect: rect,
                    });
                    self.hit_row_slots.push(Some(slot));
                    pushed_live_rows = true;
                }
            }
        }
        if !pushed_live_rows {
            for (slot, disp_idx) in (self.scroll_top..end).enumerate() {
                let loc_idx = order[disp_idx];
                let y0 = FALLBACK_LIST_Y0 + (slot as f32) * FALLBACK_LIST_ROW_PITCH;
                self.hit_rects.push(FastTravelHitRect {
                    target: FastTravelClickTarget::LocationRow(loc_idx),
                    screen_rect: [
                        FALLBACK_LIST_X0,
                        y0,
                        FALLBACK_LIST_X1,
                        y0 + FALLBACK_LIST_ROW_HEIGHT,
                    ],
                });
                self.hit_row_slots.push(Some(slot));
            }
        }

        // 2. Pandora world-map pins (`teleport.maps.<outpost>`).
        if self.boot_report.has_maps {
            for (loc_idx, loc) in state.locations.iter().enumerate() {
                if loc.outpost_name.is_empty() {
                    continue;
                }
                let pin_path = format!("teleport.maps.{}", loc.outpost_name);
                if let Some(b) = self.read_bounds_root(player, &pin_path)?
                    && b.width() > 4.0
                    && b.height() > 4.0
                {
                    let rect = self.tilt.project_rect_f32(b);
                    self.hit_rects.push(FastTravelHitRect {
                        target: FastTravelClickTarget::MapPin(loc_idx),
                        screen_rect: rect,
                    });
                    self.hit_row_slots.push(None);
                }
            }
        }

        // 3. Sort button (`teleport.listPanel.pcSortButton`).
        let sort_rect = if self.boot_report.has_sort_button
            && let Some(b) = self.read_bounds_root(player, "teleport.listPanel.pcSortButton")?
            && b.width() > 4.0
            && b.height() > 4.0
        {
            self.tilt.project_rect_f32(b)
        } else {
            FALLBACK_SORT_RECT
        };
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::SortButton,
            screen_rect: sort_rect,
        });
        self.hit_row_slots.push(None);

        // 4. Close button (`teleport.pcCloseButton`).
        let close_rect = if self.boot_report.has_close_button
            && let Some(b) = self.read_bounds_root(player, "teleport.pcCloseButton")?
            && b.width() > 4.0
            && b.height() > 4.0
        {
            self.tilt.project_rect_f32(b)
        } else {
            FALLBACK_CLOSE_RECT
        };
        self.hit_rects.push(FastTravelHitRect {
            target: FastTravelClickTarget::CloseButton,
            screen_rect: close_rect,
        });
        self.hit_row_slots.push(None);

        Ok(())
    }

    // -------------------------------------------------------------------------------------------- AVM1 helpers

    fn needs_placeholder_fallback(
        &mut self,
        player: &mut RuffleMoviePlayer,
        text_path: &str,
    ) -> Result<bool, MovieError> {
        let cur = player.get_variable(self.movie, text_path)?;
        self.avm_calls_total += 1;
        Ok(match cur {
            AsValue::String(s) => s.trim().is_empty() || s.contains("$<"),
            _ => true,
        })
    }

    fn clip_exists_cached(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        if let Some(&exists) = self.clip_presence_cache.get(path) {
            return Ok(exists);
        }
        let exists = self.clip_exists(player, path)?;
        self.clip_presence_cache.insert(path.to_string(), exists);
        Ok(exists)
    }

    fn clip_exists(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        let name = player.get_variable(self.movie, &format!("{path}._name"))?;
        self.avm_calls_total += 1;
        if let AsValue::String(s) = name
            && !s.is_empty()
        {
            return Ok(true);
        }
        let x = player.get_variable(self.movie, &format!("{path}._x"))?;
        self.avm_calls_total += 1;
        if let AsValue::Number(n) = x
            && n.is_finite()
        {
            return Ok(true);
        }
        let val = player.get_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(!matches!(val, AsValue::Undefined | AsValue::Null))
    }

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

    /// Clean-room synthetic mock SWF mirroring `UI_FastTravelStation.FastTravelStation` (`950x665`,
    /// 3 frames, `ring`, `teleport`, `listPanel`, `sel1..sel4`, `locationMissions`, `maps`,
    /// `tooltips.tooltips`, `pcCloseButton`) (AGENTS.md rule 9 — zero game payloads).
    fn build_synthetic_fast_travel_swf(include_panels: bool) -> Vec<u8> {
        use ruffle_core::swf::{
            self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips,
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
        let define_recorder = |buf: &mut Vec<u8>,
                               parent: &[&str],
                               method_name: &str,
                               params: &[&str],
                               stores: &[(&str, &str)]| {
            let mut body = Vec::new();
            for &(dst, param) in stores {
                push_str(&mut body, "_root");
                body.push(OP_GET_VAR);
                push_str(&mut body, dst);
                push_str(&mut body, param);
                body.push(OP_GET_VAR);
                body.push(OP_SET_MEMBER);
            }
            body.push(OP_END);

            let mut hdr = Vec::new();
            hdr.push(0);
            hdr.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for p in params {
                hdr.extend_from_slice(p.as_bytes());
                hdr.push(0);
            }
            hdr.extend_from_slice(&(body.len() as u16).to_le_bytes());

            push_str(buf, "_root");
            buf.push(OP_GET_VAR);
            for seg in parent {
                push_str(buf, seg);
                buf.push(OP_GET_MEMBER);
            }
            push_str(buf, method_name);
            buf.push(OP_DEFINE_FUNCTION);
            buf.extend_from_slice(&(hdr.len() as u16).to_le_bytes());
            buf.extend_from_slice(&hdr);
            buf.extend_from_slice(&body);
            buf.push(OP_SET_MEMBER);
        };

        let mut asm = Vec::new();
        init_child(&mut asm, &[], "ring");
        init_child(&mut asm, &[], "teleport");
        set_num(&mut asm, &["teleport"], "_yrotation", 6);
        set_num(&mut asm, &["teleport"], "_x", 475);
        set_num(&mut asm, &["teleport"], "_y", 332);
        set_num(&mut asm, &["teleport"], "_alpha", 100);
        init_child(&mut asm, &["teleport"], "fastTravelTab");
        init_child(&mut asm, &["teleport"], "tooltips");
        init_child(&mut asm, &["teleport", "tooltips"], "tooltips");
        init_child(&mut asm, &["teleport"], "pcCloseButton");

        define_recorder(
            &mut asm,
            &["teleport"],
            "tweenEnd",
            &["jump"],
            &[("rec_tween_ended", "jump")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "setLocationData",
            &["names", "outposts", "cur", "wp"],
            &[("rec_cur_idx", "cur"), ("rec_wp_idx", "wp")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "setSortMode",
            &["mode", "hdr"],
            &[("rec_sort_mode", "mode"), ("rec_sort_hdr", "hdr")],
        );
        define_recorder(
            &mut asm,
            &["teleport"],
            "cacheLocationMissionData",
            &["idx", "mnames", "mtypes"],
            &[("rec_last_mission_loc", "idx")],
        );

        if include_panels {
            init_child(&mut asm, &["teleport"], "listPanel");
            set_num(&mut asm, &["teleport", "listPanel"], "_alpha", 0);
            init_child(&mut asm, &["teleport", "listPanel"], "header");
            init_child(&mut asm, &["teleport", "listPanel"], "training");
            init_child(&mut asm, &["teleport", "listPanel"], "moreUp");
            init_child(&mut asm, &["teleport", "listPanel"], "moreDown");
            init_child(&mut asm, &["teleport", "listPanel"], "pcSortButton");
            define_recorder(
                &mut asm,
                &["teleport", "listPanel"],
                "tweenEnd",
                &["jump"],
                &[("rec_list_tween_ended", "jump")],
            );
            for slot in 1..=4 {
                let sname = format!("sel{slot}");
                init_child(&mut asm, &["teleport", "listPanel"], &sname);
                define_recorder(
                    &mut asm,
                    &["teleport", "listPanel", &sname],
                    "markAsCurrentLocation",
                    &["v"],
                    &[],
                );
                define_recorder(
                    &mut asm,
                    &["teleport", "listPanel", &sname],
                    "markAsCurrentWaypoint",
                    &["v"],
                    &[],
                );
            }

            init_child(&mut asm, &["teleport"], "locationMissions");
            init_child(&mut asm, &["teleport", "locationMissions"], "headerText");
            init_child(&mut asm, &["teleport", "locationMissions"], "bkgd");
            define_recorder(
                &mut asm,
                &["teleport", "locationMissions", "bkgd"],
                "tweenEnd",
                &["jump"],
                &[],
            );
            for slot in 1..=4 {
                let l = format!("line{slot}");
                let i = format!("missionIcon{slot}");
                init_child(&mut asm, &["teleport", "locationMissions"], &l);
                init_child(&mut asm, &["teleport", "locationMissions"], &i);
                define_recorder(
                    &mut asm,
                    &["teleport", "locationMissions", &i],
                    "gotoAndStop",
                    &["lbl"],
                    &[],
                );
            }

            init_child(&mut asm, &["teleport"], "maps");
            define_recorder(
                &mut asm,
                &["teleport", "maps"],
                "setSelectedMapLocation",
                &["outpost"],
                &[("rec_selected_map", "outpost")],
            );
            define_recorder(
                &mut asm,
                &["teleport", "maps"],
                "setCurrentWaypointLocation",
                &["outpost"],
                &[("rec_wp_map", "outpost")],
            );
            for pin in ["SynthAlpha", "SynthBeta", "SynthHub"] {
                init_child(&mut asm, &["teleport", "maps"], pin);
                define_recorder(
                    &mut asm,
                    &["teleport", "maps", pin],
                    "markAsCurrentLocation",
                    &["v"],
                    &[],
                );
                define_recorder(
                    &mut asm,
                    &["teleport", "maps", pin],
                    "markAsCurrentWaypoint",
                    &["v"],
                    &[],
                );
            }
        }

        asm.push(OP_STOP);
        asm.push(OP_END);

        let header = Header {
            compression: Compression::None,
            version: 9,
            stage_size: Rectangle {
                x_min: Twips::ZERO,
                x_max: Twips::from_pixels(950.0),
                y_min: Twips::ZERO,
                y_max: Twips::from_pixels(665.0),
            },
            frame_rate: Fixed8::from_f32(24.0),
            num_frames: 3,
        };
        let tags = vec![
            Tag::FileAttributes(FileAttributes::empty()),
            Tag::DoAction(&asm),
            Tag::ShowFrame,
            Tag::ShowFrame,
            Tag::ShowFrame,
        ];
        let mut out = Vec::new();
        swf::write_swf(&header, &tags, &mut out).expect("synthetic fast travel SWF must serialize");
        out
    }

    fn sample_menu_state() -> FastTravelMenuState {
        FastTravelMenuState {
            open: true,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Synth Campaign".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "loc_alpha".to_string(),
                    display_name: "Outpost Zebra".to_string(),
                    outpost_name: "SynthAlpha".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: true,
                    missions: vec![FastTravelMissionEntry {
                        title: "Calibrate Relay <01>".to_string(),
                        icon: FastTravelMissionIcon::InProgressPlot,
                    }],
                },
                FastTravelLocationEntry {
                    id: "loc_beta".to_string(),
                    display_name: "Canyon Alpha".to_string(),
                    outpost_name: "SynthBeta".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "loc_hub".to_string(),
                    display_name: "Central Hub".to_string(),
                    outpost_name: "SynthHub".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: true,
                    is_waypoint: false,
                    missions: vec![FastTravelMissionEntry {
                        title: "Turn In Report".to_string(),
                        icon: FastTravelMissionIcon::TurnIn,
                    }],
                },
            ],
            status_note: None,
        }
    }

    #[test]
    fn fast_travel_state_selection_wrap_sort_and_activation() {
        let mut state = sample_menu_state();
        assert_eq!(state.selected, 0);
        assert_eq!(
            state.activate_selected(),
            Some(FastTravelAction::Travel {
                location_index: 0,
                location_id: "loc_alpha".to_string(),
                outpost_name: "SynthAlpha".to_string(),
                display_name: "Outpost Zebra".to_string(),
            })
        );

        // Wrap backwards 0 -> 2 (current location -> AlreadyHere).
        state.move_selection(-1);
        assert_eq!(state.selected, 2);
        assert_eq!(
            state.activate_selected(),
            Some(FastTravelAction::AlreadyHere {
                location_index: 2,
                location_id: "loc_hub".to_string(),
            })
        );

        // Toggle sort -> alphabetical orders Canyon Alpha (1), Central Hub (2), Outpost Zebra (0).
        assert_eq!(state.toggle_sort(), FastTravelSortMode::Alphabetical);
        assert_eq!(state.display_order_indices(), vec![1, 2, 0]);
        // `selected` is currently 2 (middle of [1, 2, 0]); stepping +1 must go to 0, then wrap to 1.
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        state.move_selection(1);
        assert_eq!(state.selected, 1);
        // Stepping -1 from 1 wraps backwards to 0 in alphabetical order.
        state.move_selection(-1);
        assert_eq!(state.selected, 0);

        // Empty list stays safe.
        state.locations.clear();
        state.move_selection(1);
        assert_eq!(state.selected, 0);
        assert_eq!(state.activate_selected(), None);
    }

    #[test]
    fn synthetic_fast_travel_driver_boots_ends_tweens_syncs_and_diff_skips() {
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/FastTravelStation.swf",
                swf,
            ))
            .expect("load synthetic fast travel SWF");

        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("fast travel boot");
        assert!(driver.is_booted());
        assert!(report.has_teleport);
        assert!(report.has_list_panel);
        assert!(report.has_location_missions);
        assert!(report.has_maps);
        assert!(report.has_tooltips);
        assert!(report.has_close_button);
        assert!(report.has_sort_button);

        // Intro tweens must be ended immediately & alpha restored to 100.
        assert_eq!(
            player.get_variable(handle, "rec_tween_ended").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player.get_variable(handle, "rec_list_tween_ended").unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel._alpha")
                .unwrap(),
            AsValue::Number(100.0)
        );
        assert!((driver.menu_tilt().y_rotation_deg - 6.0).abs() < 0.01);

        let mut state = sample_menu_state();
        assert!(driver.sync_state(&mut player, &state).unwrap());

        assert_eq!(
            player.get_variable(handle, "rec_cur_idx").unwrap(),
            AsValue::Number(2.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_wp_idx").unwrap(),
            AsValue::Number(0.0)
        );
        assert_eq!(
            player.get_variable(handle, "rec_selected_map").unwrap(),
            AsValue::String("SynthAlpha".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.locationMissions.line1.text")
                .unwrap(),
            AsValue::String("Calibrate Relay <01>".to_string())
        );
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("#A4E8F3"), "got {s}");
                assert!(s.contains("[Enter] Travel"), "got {s}");
                assert!(s.contains("[Escape] Close"), "got {s}");
                assert!(s.contains("[Q] Sort"), "got {s}");
            }
            other => panic!("expected tooltip htmlText, got {other:?}"),
        }

        // Settle and verify 0 AVM1 calls while idle.
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert!(!driver.needs_settle_frames());
        let calls_settled = driver.avm_calls_total();
        for _ in 0..5 {
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            calls_settled,
            "idle settled fast travel driver must issue 0 AVM1 calls"
        );

        // Selection change pushes updated map pin & hides missions for empty-mission location.
        state.move_selection(1);
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert_eq!(
            player.get_variable(handle, "rec_selected_map").unwrap(),
            AsValue::String("SynthBeta".to_string())
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.locationMissions._visible")
                .unwrap(),
            AsValue::Bool(false)
        );
    }

    #[test]
    fn pointer_move_and_click_hit_rows_sort_close_and_reject_oob() {
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/FastTravelStation.swf",
                swf,
            ))
            .expect("load synthetic fast travel SWF");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let mut state = sample_menu_state();
        driver.sync_state(&mut player, &state).unwrap();

        // Hover row 1 -> updates `state.selected = 1`.
        let row1_x = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let row1_y = (FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_move(row1_x, row1_y, &mut state),
            Some(FastTravelClickTarget::LocationRow(1))
        );
        assert_eq!(state.selected, 1);

        // Click row 1 -> returns Travel action for loc_beta.
        assert_eq!(
            driver.pointer_click(row1_x, row1_y, &mut state),
            Some(FastTravelAction::Travel {
                location_index: 1,
                location_id: "loc_beta".to_string(),
                outpost_name: "SynthBeta".to_string(),
                display_name: "Canyon Alpha".to_string(),
            })
        );

        // Click sort button -> toggles Alphabetical.
        let sort_x =
            (0.5 * (FALLBACK_SORT_RECT[0] + FALLBACK_SORT_RECT[2])) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let sort_y =
            (0.5 * (FALLBACK_SORT_RECT[1] + FALLBACK_SORT_RECT[3])) / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(sort_x, sort_y, &mut state),
            Some(FastTravelAction::ToggleSort(FastTravelSortMode::Alphabetical))
        );
        assert_eq!(state.sort_mode, FastTravelSortMode::Alphabetical);

        // Click close button -> closes menu and returns Close.
        let close_x = (0.5 * (FALLBACK_CLOSE_RECT[0] + FALLBACK_CLOSE_RECT[2]))
            / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let close_y = (0.5 * (FALLBACK_CLOSE_RECT[1] + FALLBACK_CLOSE_RECT[3]))
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(close_x, close_y, &mut state),
            Some(FastTravelAction::Close)
        );
        assert!(!state.open);

        // Closed menu & non-finite coords return None.
        assert_eq!(driver.pointer_click(row1_x, row1_y, &mut state), None);
        assert_eq!(driver.pointer_move(f32::NAN, 0.5, &mut state), None);
    }

    #[test]
    fn fast_travel_driver_handles_partial_mock_gracefully() {
        let swf = build_synthetic_fast_travel_swf(false);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/Partial.swf",
                swf,
            ))
            .expect("load partial SWF");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("partial SWF must boot");
        assert!(report.has_teleport);
        assert!(!report.has_list_panel);
        assert!(!report.has_maps);
        let state = sample_menu_state();
        assert!(driver.sync_state(&mut player, &state).unwrap());
    }

    #[test]
    fn multi_map_zone_metadata_browse_sorting_search_and_biome_grouping() {
        use crate::fast_travel_station::resolve_travel_map_package;

        let sanctuary_dest =
            resolve_travel_map_package("GD_FastTravelStations.Sanctuary", "Sanctuary", None)
                .expect("Sanctuary must resolve");
        let glacial_dest =
            resolve_travel_map_package("GD_FastTravelStations.WindshearWaste", "Glacial_P", None)
                .expect("Glacial_P must resolve");
        let dust_dest =
            resolve_travel_map_package("GD_FastTravelStations.Interlude", "Interlude_P", None)
                .expect("Interlude_P must resolve");
        let dam_dest =
            resolve_travel_map_package("GD_FastTravelStations.Dam", "Dam_P", None)
                .expect("Dam_P must resolve");

        let sanctuary_entry = FastTravelLocationEntry::from_installed_destination(&sanctuary_dest)
            .with_current(true)
            .with_missions(vec![FastTravelMissionEntry {
                title: "Synth Turn-In".to_string(),
                icon: FastTravelMissionIcon::TurnIn,
            }]);
        let glacial_entry = FastTravelLocationEntry::from_installed_destination(&glacial_dest);
        let dust_entry = FastTravelLocationEntry::from_installed_destination(&dust_dest)
            .with_waypoint(true)
            .with_missions(vec![
                FastTravelMissionEntry {
                    title: "Synth Objective A".to_string(),
                    icon: FastTravelMissionIcon::InProgress,
                },
                FastTravelMissionEntry {
                    title: "Synth Objective B".to_string(),
                    icon: FastTravelMissionIcon::New,
                },
            ]);
        let dam_entry = FastTravelLocationEntry::from_installed_destination(&dam_dest);

        // Verify active-location badge, biome metadata, and subtitles.
        assert!(sanctuary_entry.is_current_map());
        assert_eq!(sanctuary_entry.active_location_badge(), Some("CURRENT LOCATION"));
        assert_eq!(sanctuary_entry.biome(), MapBiomeKind::SanctuaryHub);
        assert!(sanctuary_entry.zone_subtitle().contains("Safe Hub"));
        assert!(sanctuary_entry.zone_subtitle().contains("CURRENT LOCATION"));

        assert!(!dust_entry.is_current_map());
        assert_eq!(dust_entry.active_location_badge(), None);
        assert_eq!(dust_entry.biome(), MapBiomeKind::AridBadlands);
        assert!(dust_entry.zone_subtitle().contains("Arid Badlands"));
        assert!(dust_entry.zone_subtitle().contains("Lv."));

        // Deliberately unsorted initial order: [The Dust (0), Bloodshot Stronghold (1), Sanctuary (2), Windshear Waste (3)].
        let mut state = FastTravelMenuState {
            open: true,
            selected: 2,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Pandora".to_string(),
            locations: vec![dust_entry, dam_entry, sanctuary_entry, glacial_entry],
            status_note: None,
        };

        // Selected destination profile & current-map guard.
        let sel_profile = state
            .selected_destination_profile()
            .expect("selected Sanctuary profile");
        assert_eq!(sel_profile.map_stem, "Sanctuary_P");
        assert_eq!(sel_profile.biome, MapBiomeKind::SanctuaryHub);
        assert!(sel_profile.is_safe_hub);
        assert!(state.is_selected_current_map());
        assert_eq!(
            state.current_location().map(|l| l.outpost_name.as_str()),
            Some("Sanctuary_P")
        );
        assert!(
            state
                .selected_zone_subtitle()
                .is_some_and(|s| s.contains("CURRENT LOCATION"))
        );

        // Browse sort cycling covers StoryOrder -> Alphabetical -> ActiveMissions -> StoryOrder.
        let s0 = FastTravelBrowseSort::StoryOrder;
        let s1 = s0.next();
        let s2 = s1.next();
        let s3 = s2.next();
        assert_eq!(s1, FastTravelBrowseSort::Alphabetical);
        assert_eq!(s2, FastTravelBrowseSort::ActiveMissions);
        assert_eq!(s3, FastTravelBrowseSort::StoryOrder);

        // StoryOrder: Glacial (3) -> Sanctuary (2) -> Dam (1) -> Interlude (0).
        assert_eq!(
            state.display_order_indices_for(FastTravelBrowseSort::StoryOrder),
            vec![3, 2, 1, 0]
        );
        // ActiveMissions: Sanctuary (2, TurnIn) -> The Dust (0, 2 missions) -> Glacial (3, story 10) -> Dam (1, story 80).
        assert_eq!(
            state.display_order_indices_for(FastTravelBrowseSort::ActiveMissions),
            vec![2, 0, 3, 1]
        );

        // apply_browse_sort reorders in-place while keeping `selected` anchored on Sanctuary.
        state.apply_browse_sort(FastTravelBrowseSort::StoryOrder);
        assert_eq!(
            state.selected_location().map(|l| l.outpost_name.as_str()),
            Some("Sanctuary_P")
        );
        assert_eq!(state.selected, 1);
        assert_eq!(state.sort_mode, FastTravelSortMode::GameOrder);

        // cycle_sort_mode toggles Scaleform sort mode cleanly.
        assert_eq!(state.cycle_sort_mode(), FastTravelSortMode::Alphabetical);
        assert_eq!(state.cycle_sort_mode(), FastTravelSortMode::GameOrder);

        // Search matches by biome label, display name, or outpost name (case-insensitive).
        let arid = state.search_indices("arid badlands");
        assert_eq!(arid.len(), 1);
        assert_eq!(state.locations[arid[0]].outpost_name, "Interlude_P");
        assert_eq!(state.search_indices("   ").len(), 4);
        assert!(state.search_indices("no_such_zone_xyz").is_empty());

        // Biome grouping is deterministic and partitions all 4 entries.
        let groups_a = state.group_indices_by_biome();
        let groups_b = state.group_indices_by_biome();
        assert_eq!(groups_a, groups_b);
        let total_grouped: usize = groups_a.iter().map(|(_, v)| v.len()).sum();
        assert_eq!(total_grouped, 4);
    }

    #[test]
    fn fast_travel_menu_empty_single_entry_and_current_map_guard_behavior() {
        // 1. Empty list: every query and mutation stays safe and panic-free.
        let mut empty = FastTravelMenuState {
            open: true,
            selected: 99,
            ..FastTravelMenuState::default()
        };
        assert_eq!(empty.cycle_sort_mode(), FastTravelSortMode::Alphabetical);
        assert_eq!(empty.selected, 0);
        assert!(empty.selected_location().is_none());
        assert!(empty.selected_destination_profile().is_none());
        assert!(empty.selected_zone_subtitle().is_none());
        assert!(empty.current_location().is_none());
        assert!(!empty.is_selected_current_map());
        assert_eq!(empty.activate_selected(), None);
        assert!(empty.display_order_indices().is_empty());
        assert!(empty.display_order_indices_for(FastTravelBrowseSort::ActiveMissions).is_empty());
        assert!(empty.search_indices("Sanctuary").is_empty());
        assert!(empty.group_indices_by_biome().is_empty());
        empty.apply_browse_sort(FastTravelBrowseSort::StoryOrder);
        assert_eq!(empty.selected, 0);

        // 2. Single-entry current map: selection stays at 0 and activation guards with AlreadyHere.
        let mut single_current = FastTravelMenuState {
            open: true,
            selected: 7, // intentionally out-of-bounds to verify clamping
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Hub".to_string(),
            locations: vec![FastTravelLocationEntry {
                id: "Sanctuary".to_string(),
                display_name: "Sanctuary".to_string(),
                outpost_name: "Sanctuary_P".to_string(),
                category: "Hub".to_string(),
                is_current: true,
                is_waypoint: false,
                missions: Vec::new(),
            }],
            status_note: None,
        };
        assert!(single_current.is_selected_current_map());
        assert_eq!(
            single_current
                .selected_destination_profile()
                .map(|p| p.map_stem),
            Some("Sanctuary_P".to_string())
        );
        assert_eq!(
            single_current.activate_selected(),
            Some(FastTravelAction::AlreadyHere {
                location_index: 0,
                location_id: "Sanctuary".to_string(),
            })
        );
        single_current.move_selection(1);
        assert_eq!(single_current.selected, 0);
        single_current.move_selection(-1);
        assert_eq!(single_current.selected, 0);
        single_current.cycle_sort_mode();
        assert_eq!(single_current.selected, 0);

        // 3. Single-entry remote map: activation emits Travel cleanly.
        let single_remote = FastTravelMenuState {
            open: true,
            selected: 0,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Frontier".to_string(),
            locations: vec![FastTravelLocationEntry {
                id: "SouthernShelf".to_string(),
                display_name: "Southern Shelf".to_string(),
                outpost_name: "SouthernShelf_P".to_string(),
                category: "Frontier".to_string(),
                is_current: false,
                is_waypoint: false,
                missions: Vec::new(),
            }],
            status_note: None,
        };
        assert!(!single_remote.is_selected_current_map());
        assert_eq!(
            single_remote.activate_selected(),
            Some(FastTravelAction::Travel {
                location_index: 0,
                location_id: "SouthernShelf".to_string(),
                outpost_name: "SouthernShelf_P".to_string(),
                display_name: "Southern Shelf".to_string(),
            })
        );
    }

    #[test]
    #[ignore = "reads installed Borderlands 2 Sanctuary_P.upk and runs headless Ruffle"]
    fn real_install_fast_travel_movie_boots_and_syncs_headless() {
        use std::path::PathBuf;

        let game_root = std::env::var_os("OPENWILLOW_BL2")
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
            .expect("Borderlands 2 install not found");
        let map_upk = game_root
            .join("WillowGame")
            .join("CookedPCConsole")
            .join("Sanctuary_P.upk");

        let bundle = ow_assets::swf_movie::prepare_fast_travel_swf_bundle(&game_root, &map_upk)
            .expect("prepare_fast_travel_swf_bundle");
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load_with_virtual_assets(
                &MovieDescriptor::new(
                    "UI_FastTravelStation/FastTravelStation.swf",
                    bundle.fast_travel_swf,
                ),
                bundle.virtual_assets,
            )
            .expect("load real FastTravelStation.swf");

        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        let report = driver.boot(&mut player).expect("real fast travel boot");
        assert!(report.has_teleport, "expected teleport clip");
        assert!(report.has_list_panel, "expected teleport.listPanel clip");
        assert!(
            report.has_location_missions,
            "expected teleport.locationMissions clip"
        );
        assert!(report.has_maps, "expected teleport.maps clip");
        assert!(report.has_tooltips, "expected teleport.tooltips clip");

        let state = FastTravelMenuState {
            open: true,
            selected: 1,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Synth Campaign".to_string(),
            locations: vec![
                FastTravelLocationEntry {
                    id: "dest_0".to_string(),
                    display_name: "Zone Alpha".to_string(),
                    outpost_name: "GlacialIgloo".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "dest_1".to_string(),
                    display_name: "Zone Hub".to_string(),
                    outpost_name: "Sanctuary".to_string(),
                    category: "Synth Campaign".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: vec![FastTravelMissionEntry {
                        title: "Synthetic Objective".to_string(),
                        icon: FastTravelMissionIcon::InProgress,
                    }],
                },
            ],
            status_note: None,
        };
        assert!(driver.sync_state(&mut player, &state).unwrap());
        assert!(!driver.hit_rects().is_empty(), "expected projected hit rects");

        // Verify settle reaches 0 AVM1 calls.
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &state).unwrap();
        }
        assert!(!driver.needs_settle_frames());
    }

    #[test]
    fn vertical_slice_stations_sort_modes_filtering_and_warp_countdown_banner() {
        // 1. Build vertical-slice stations (Glacial_P, SouthernShelf_P, Ice_P, Sanctuary_P)
        //    plus a runtime-supplied cooked station row and a send-only / undiscovered station.
        let cooked_extra = InstalledTravelDestination {
            station_id: "DustOutpost".to_string(),
            display_name: "Synth Dust Station".to_string(),
            map_package_name: "Grass_P".to_string(),
            upk_path: None,
            is_current_map: false,
            installed: true,
        };
        let mut stations = build_vertical_slice_stations(
            "Sanctuary_P",
            &["Glacial_P", "SouthernShelf_P", "Sanctuary_P", "Grass_P"],
            &[cooked_extra],
        );
        // Glacial_P, SouthernShelf_P, Ice_P (undiscovered!), Sanctuary_P, Grass_P.
        assert_eq!(stations.len(), 5);
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Glacial_P" && s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "SouthernShelf_P" && s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Ice_P" && !s.discovered));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Sanctuary_P" && s.entry.is_current));
        assert!(stations.iter().any(|s| s.entry.outpost_name == "Grass_P" && s.discovered));

        // Mark Grass_P as send-only and verify filtering removes both undiscovered (Ice_P) and send-only.
        stations[4].send_only = true;
        let travelable = filter_travelable_stations(&stations);
        assert_eq!(travelable.len(), 3);
        assert!(!travelable.contains(&2)); // Ice_P undiscovered
        assert!(!travelable.contains(&4)); // Grass_P send-only

        // 2. Deterministic 4-mode cycle.
        let m0 = FastTravelSliceSortMode::StoryOrder;
        let m1 = m0.next();
        let m2 = m1.next();
        let m3 = m2.next();
        assert_eq!(m1, FastTravelSliceSortMode::SanctuaryFirst);
        assert_eq!(m2, FastTravelSliceSortMode::Alphabetical);
        assert_eq!(m3, FastTravelSliceSortMode::DiscoveredFirst);
        assert_eq!(m3.next(), FastTravelSliceSortMode::StoryOrder);

        // SanctuaryFirst places Sanctuary at index 0.
        let sanc_first = sort_station_indices(&stations, FastTravelSliceSortMode::SanctuaryFirst, false, false);
        assert!(stations[sanc_first[0]].is_sanctuary());

        // Alphabetical sorts Liar's Berg -> Sanctuary -> Windshear Waste.
        let alpha = sort_station_indices(&stations, FastTravelSliceSortMode::Alphabetical, false, false);
        let alpha_names: Vec<&str> = alpha
            .iter()
            .map(|&i| stations[i].entry.display_name.as_str())
            .collect();
        assert_eq!(alpha_names, vec!["Liar's Berg", "Sanctuary", "Windshear Waste"]);

        // Menu state constructed from stations preserves current-location badge & selection.
        let mut menu = fast_travel_menu_state_from_stations(
            &stations,
            FastTravelSliceSortMode::SanctuaryFirst,
            true,
            None,
        );
        assert_eq!(menu.locations.len(), 3);
        assert!(menu.is_selected_current_map());
        assert_eq!(
            format_fast_travel_location_label(menu.selected_location().unwrap()),
            "Sanctuary [CURRENT]"
        );

        // In-place slice sort keeps selected destination anchored.
        menu.apply_slice_sort(FastTravelSliceSortMode::Alphabetical);
        assert!(menu.is_selected_current_map());
        assert_eq!(menu.selected_location().unwrap().display_name, "Sanctuary");

        // 3. Warp countdown & cancel banner (NaN / Inf / negative dt safe).
        assert!(
            FastTravelWarpBannerState::begin_from_location(menu.selected_location().unwrap(), 3.0)
                .is_none(),
            "cannot warp to current location"
        );
        let remote = menu.locations.iter().find(|l| !l.is_current).unwrap().clone();
        let mut banner = FastTravelWarpBannerState::begin_from_location(&remote, f32::NAN)
            .expect("remote destination starts countdown with default duration");
        assert!(banner.is_active());
        assert!(!banner.tick(f32::NAN));
        assert!(!banner.tick(f32::INFINITY));
        assert!(!banner.tick(-5.0));
        assert_eq!(banner.progress_fraction(), 0.0);
        assert!(banner.banner_text().unwrap().contains("3s"));
        assert!(banner.banner_html().unwrap().contains("#FFD100"));

        // Tick midway and cancel.
        assert!(!banner.tick(1.5));
        assert!(banner.progress_fraction() > 0.4 && banner.progress_fraction() < 0.6);
        assert!(banner.cancel());
        assert!(!banner.is_active());
        assert!(banner.banner_text().unwrap().contains("CANCELLED"));

        // Fresh countdown ticks to ReadyToWarp.
        let mut banner2 = FastTravelWarpBannerState::begin_from_location(&remote, 2.0).unwrap();
        assert!(!banner2.tick(1.0));
        assert!(banner2.tick(1.5));
        assert!(banner2.is_ready());
        assert_eq!(banner2.progress_fraction(), 1.0);
        assert!(banner2.banner_text().unwrap().contains("ENGAGING FAST TRAVEL"));

        // Headless Ruffle driver surfaces the active warp countdown banner cleanly in tooltips.
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new("UI_FastTravelStation/WarpBanner.swf", swf))
            .expect("load synthetic fast travel swf");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);
        driver.set_warp_banner(FastTravelWarpBannerState::begin_from_location(&remote, 3.0).unwrap());
        assert!(driver.sync_state(&mut player, &menu).unwrap());
        let tip = match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected tooltip html string, got {other:?}"),
        };
        assert!(tip.contains("TRAVELING TO") && tip.contains("3s"));
        assert!(driver.cancel_warp_banner());
        assert!(driver.sync_state(&mut player, &menu).unwrap());
        let cancelled_tip = match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => s,
            other => panic!("expected cancelled tooltip html string, got {other:?}"),
        };
        assert!(cancelled_tip.contains("CANCELLED"));
    }

    #[test]
    fn fast_travel_destination_status_badges_guards_mission_indicators_chapter_grouping_and_zero_churn() {
        // 1. Build synthetic station list covering CurrentLocation, Discovered (with tracked mission),
        //    Locked (undiscovered), and SendOnly stations across multiple chapters.
        let mut stations = build_vertical_slice_stations(
            "Sanctuary_P",
            &["Glacial_P", "SouthernShelf_P", "Sanctuary_P"],
            &[],
        );
        // stations[0]=Glacial_P (Discovered), [1]=SouthernShelf_P (Discovered),
        // [2]=Ice_P (Locked/undiscovered), [3]=Sanctuary_P (CurrentLocation).
        stations[1].entry.is_waypoint = true;
        stations[1].entry.missions = vec![
            FastTravelMissionEntry {
                title: "Synth Side Job".to_string(),
                icon: FastTravelMissionIcon::New,
            },
            FastTravelMissionEntry {
                title: "Synth Main Objective".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            },
        ];
        stations[0].entry.missions = vec![FastTravelMissionEntry {
            title: "Synth Ready Report".to_string(),
            icon: FastTravelMissionIcon::TurnIn,
        }];
        let mut send_only_station = FastTravelStationMeta::new(FastTravelLocationEntry {
            id: "SynthOneWay".to_string(),
            display_name: "One-Way Outpost".to_string(),
            outpost_name: "Dam_P".to_string(),
            category: "Industrial".to_string(),
            is_current: false,
            is_waypoint: false,
            missions: Vec::new(),
        })
        .with_discovered(true)
        .with_send_only(true);
        send_only_station.discovery_order = 9;
        stations.push(send_only_station);

        // Status badges & selection guards.
        assert_eq!(stations[0].destination_status(), FastTravelDestinationStatus::Discovered);
        assert!(stations[0].destination_status().is_travel_selectable());
        assert_eq!(stations[1].destination_status(), FastTravelDestinationStatus::Discovered);
        assert_eq!(stations[2].destination_status(), FastTravelDestinationStatus::Locked);
        assert!(stations[2].destination_status().is_disabled());
        assert_eq!(stations[2].destination_status().badge_tag(), "LOCKED");
        assert_eq!(stations[3].destination_status(), FastTravelDestinationStatus::CurrentLocation);
        assert!(stations[3].destination_status().is_disabled());
        assert_eq!(stations[3].destination_status().badge_tag(), "CURRENT LOCATION");
        assert_eq!(stations[4].destination_status(), FastTravelDestinationStatus::Locked);

        assert_eq!(
            activate_station_guarded(&stations, 3),
            Err(FastTravelTravelRefusal::CurrentLocation)
        );
        assert_eq!(
            activate_station_guarded(&stations, 2),
            Err(FastTravelTravelRefusal::Locked)
        );
        assert_eq!(
            activate_station_guarded(&stations, 4),
            Err(FastTravelTravelRefusal::SendOnly)
        );
        assert!(matches!(
            activate_station_guarded(&stations, 1),
            Ok(FastTravelAction::Travel { location_index: 1, .. })
        ));

        // Keyboard navigation skipping locked entries visits only [0, 1, 3].
        assert_eq!(move_selection_skipping_locked(&stations, 1, 1), Some(3));
        assert_eq!(move_selection_skipping_locked(&stations, 3, 1), Some(0));
        assert_eq!(move_selection_skipping_locked(&stations, 0, -1), Some(3));

        // 2. Active-mission objective indicator badges & row label formatting.
        let tracked_badge = resolve_destination_mission_badge(&stations[1].entry)
            .expect("tracked destination must produce mission badge");
        assert!(tracked_badge.is_tracked_waypoint);
        assert_eq!(tracked_badge.icon, FastTravelMissionIcon::InProgressPlot);
        assert_eq!(tracked_badge.indicator_tag, "[TRACKED]");
        assert_eq!(tracked_badge.mission_count, 2);

        let turnin_badge = resolve_destination_mission_badge(&stations[0].entry)
            .expect("turn-in destination must produce mission badge");
        assert!(!turnin_badge.is_tracked_waypoint);
        assert_eq!(turnin_badge.icon, FastTravelMissionIcon::TurnIn);
        assert_eq!(turnin_badge.indicator_tag, "[TURN IN]");

        let label_current = format_fast_travel_location_badge_label(
            &stations[3].entry,
            FastTravelDestinationStatus::CurrentLocation,
        );
        assert!(label_current.contains("[CURRENT LOCATION]"));
        let label_locked = format_fast_travel_location_badge_label(
            &stations[2].entry,
            FastTravelDestinationStatus::Locked,
        );
        assert!(label_locked.contains("[LOCKED]"));
        let label_tracked = format_fast_travel_location_badge_label(
            &stations[1].entry,
            FastTravelDestinationStatus::Discovered,
        );
        assert!(label_tracked.contains("[TRACKED]"));
        assert!(!label_tracked.contains("[LOCKED]"));

        // 3. Deterministic chapter grouping across Prologue, Sanctuary/ThreeHorns, and MidPandora.
        let chapter_groups = group_stations_by_chapter(&stations, true);
        assert_eq!(chapter_groups.len(), 3);
        assert_eq!(chapter_groups[0].chapter, FastTravelChapter::PrologueFrozenFrontier);
        assert_eq!(chapter_groups[0].location_indices, vec![0, 1]);
        assert_eq!(chapter_groups[1].chapter, FastTravelChapter::SanctuaryAndThreeHorns);
        assert_eq!(chapter_groups[1].location_indices, vec![2, 3]);
        assert_eq!(chapter_groups[2].chapter, FastTravelChapter::MidPandoraCampaign);
        assert_eq!(chapter_groups[2].location_indices, vec![4]);

        let unlocked_chapters = group_stations_by_chapter(&stations, false);
        assert_eq!(unlocked_chapters.len(), 2);
        assert_eq!(unlocked_chapters[1].location_indices, vec![3]);

        // 4. Headless Ruffle driver enforces locked badges, refuses click on locked rows, surfaces
        //    CURRENT LOCATION / LOCKED / TRACKED tooltips, and achieves strictly 0 idle AVM1 churn.
        let swf = build_synthetic_fast_travel_swf(true);
        let mut player = RuffleMoviePlayer::new_headless();
        let handle = player
            .load(&MovieDescriptor::new(
                "UI_FastTravelStation/LockedBadges.swf",
                swf,
            ))
            .expect("load synthetic fast travel swf");
        let mut driver = Bl2FastTravelMovieDriver::new(handle);

        let mut state = sample_menu_state();
        // Lock `loc_beta` (index 1, outpost "SynthBeta").
        let mut locked = BTreeSet::new();
        locked.insert("loc_beta".to_string());
        driver.set_locked_location_ids(locked);
        assert!(driver.is_location_locked("loc_beta"));
        assert_eq!(
            driver.destination_status_for(&state.locations[1]),
            FastTravelDestinationStatus::Locked
        );
        assert_eq!(
            driver.destination_status_for(&state.locations[2]),
            FastTravelDestinationStatus::CurrentLocation
        );

        assert!(driver.sync_state(&mut player, &state).unwrap());
        // Row 2 (`sel2`, loc_beta) is dimmed to locked alpha and its map pin is disabled!
        assert_eq!(
            player
                .get_variable(handle, "teleport.listPanel.sel2._alpha")
                .unwrap(),
            AsValue::Number(FAST_TRAVEL_LOCKED_ROW_ALPHA)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.SynthBeta.disabled")
                .unwrap(),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "teleport.maps.SynthAlpha.disabled")
                .unwrap(),
            AsValue::Bool(false)
        );
        // Tracked waypoint (selected index 0 = loc_alpha) surfaces [TRACKED] in tooltips!
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => assert!(s.contains("[TRACKED]"), "expected [TRACKED] in tooltip: {s}"),
            other => panic!("expected tooltip html string, got {other:?}"),
        }

        // Clicking locked row 1 (`loc_beta`) is refused cleanly (`None`).
        let row1_x = (0.5 * (FALLBACK_LIST_X0 + FALLBACK_LIST_X1)) / (FAST_TRAVEL_STAGE_WIDTH as f32);
        let row1_y = (FALLBACK_LIST_Y0 + FALLBACK_LIST_ROW_PITCH + 0.5 * FALLBACK_LIST_ROW_HEIGHT)
            / (FAST_TRAVEL_STAGE_HEIGHT as f32);
        assert_eq!(
            driver.pointer_click(row1_x, row1_y, &mut state),
            None,
            "clicking a locked Fast Travel station must be refused"
        );

        // Selecting CurrentLocation (index 2) surfaces CURRENT LOCATION tooltip.
        state.selected = 2;
        assert!(driver.sync_state(&mut player, &state).unwrap());
        match player
            .get_variable(handle, "teleport.tooltips.tooltips.htmlText")
            .unwrap()
        {
            AsValue::String(s) => {
                assert!(s.contains("CURRENT LOCATION"), "expected CURRENT LOCATION tooltip: {s}")
            }
            other => panic!("expected tooltip html string, got {other:?}"),
        }

        // Step settle frames and confirm strictly 0 AVM1 calls on idle unchanged ticks!
        for _ in 0..usize::from(FAST_TRAVEL_SETTLE_FRAMES) + 2 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            let _ = driver.sync_state(&mut player, &state).unwrap();
        }
        assert!(!driver.needs_settle_frames());
        let settled_calls = driver.avm_calls_total();
        for _ in 0..8 {
            let _ = player.advance(handle, 1.0 / 24.0).unwrap();
            assert!(!driver.sync_state(&mut player, &state).unwrap());
        }
        assert_eq!(
            driver.avm_calls_total(),
            settled_calls,
            "settled Fast Travel driver must issue 0 AVM1 calls on unchanged frames"
        );

        // Menu state built with locked helper retains locked IDs and chapter groups deterministically.
        let (menu_with_locked, locked_set) = fast_travel_menu_state_from_stations_with_locked(
            &stations,
            FastTravelSliceSortMode::StoryOrder,
            true,
            None,
        );
        assert_eq!(menu_with_locked.locations.len(), 5);
        assert!(locked_set.contains("ThreeHornsDivide"));
        assert!(locked_set.contains("SynthOneWay"));
        assert_eq!(menu_with_locked.group_indices_by_chapter().len(), 3);
    }
}
