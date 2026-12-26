//! Owner: lane CHARSELECT-EXACT-1 (`lane/charselect-exact-1-redux-and-load-character-swf`).
//! Authentic Borderlands 2 `UI_CharacterSelectRedux.CharacterSelectRedux` SWF (`Glacial_P.upk`)
//! driven through our embedded Ruffle 0.7.1 renderer + foreground 3D Vault Hunter (`SDPG_Foreground`
//! at `PlayerStandIn_0` framed by `CharacterSelectCameraActor_0`) + `FadeToWhite` transition into
//! `Glacial_P` `ClaptrapIntro`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! ## Clean-room & Verification Status (`AGENTS.md` rules 1, 7, 10, 11)
//! - **Observed from installed packages & UnrealScript (`WillowGame.upk`, `Glacial_P.upk`, `Startup.upk`):**
//!   - `UI_CharacterSelectRedux.CharacterSelectRedux` (`Glacial_P.upk`): invokes
//!     `extCharacterSelectOnLoad(TargetPath, P1CustomizationMenuTargetPath, P2CustomizationMenuTargetPath, P1CustomizationListTargetPath, P2CustomizationListTargetPath)`
//!     and exposes `CharacterSelectionGFxObject` methods (`AddSelectableCharacter`,
//!     `CommitSelectableCharacters`, `FadeIn`, `SetSelectionIndicator`, `SetState`,
//!     `SetCharacterInfo`, `SetTooltips`, `BeginClose`), `CharacterCustomizationMenuGFxObject`
//!     methods (`InitMenuEntry`, `SetSelectedEntry`, `FocusNextEntry`, `FocusPreviousEntry`,
//!     `GetSelectedEntry`, `GetEntryLabel`), and `CharacterSelectionCustomizationListGFxObject`
//!     methods (`PopulateScrollingList`, `ScrollUp`, `ScrollDown`, `GetSelectedIndex`).
//!   - `CharacterSelectionReduxGFxMovie` states: `1 = ChooseCharacter`, `2 = CustomizeCharacter`
//!     (4 entries: `0=Head`, `1=Skin`, `2=Name` [max 15 chars], `3=Confirm` focused by default),
//!     `3 = ChooseCustomization`, `4 = CharacterConfirmed` (`BeginClose(FadeOutTimeInSeconds)` ->
//!     `FadeToWhite`).
//!   - `Glacial_P.upk` camera & stand-in placement:
//!     `CharacterSelectCameraActor_0` at `(43320.6, 32404.7, 5699.65)`, `Pitch = 1792`,
//!     `Yaw = -809408`, `FOV = 90 deg` looking at `PlayerStandIn_0` at `(43295.1, 32312.6, 5653.28)`,
//!     `Yaw = 14660`.
//!   - Audio cue: `Ake_UI.UI_Title_Screen.Ak_Play_UI_Character_Select_Screen_Loop`.
//! - **UNVERIFIED in the running game:** the host-side `FadeToWhite` duration (`0.75 s`),
//!   `Glacial_Light.upk` studio key/rim light calibration, dilated comic ink outline kernel,
//!   turntable drag sensitivity, and fallback synthetic strings when no install is present are
//!   clean-room host approximations until confirmed in a live `Borderlands2.exe` session.
//!   Zero Gearbox prose, payloads, or assets are embedded (`AGENTS.md` rule 1).

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ow_assets::localization::{IntFile, find_localization_int_dir, unquote_int_value};
use ow_assets::skeletal_lods::{
    LoadedVaultHunterPodiumMesh, NativeSkeletalMesh, PlayerSkinPaintParams,
    SKELETAL_MESH_PROPERTY_OFFSET, composite_player_skin_paint, extract_skin_mati_from_package,
    load_vault_hunter_podium_mesh, lod0_to_skeletal_mesh,
};
use ow_assets::skill_tree::VaultHunterId;
use ow_assets::swf_movie::{convert_package_movie, extract_exported_fonts, load_localization};
use ow_assets::texture::{GpuTexture, TextureAsset, read_texture, read_texture_for_gpu};
use ow_core::install;
use ow_core::num::{atan_f64, tan_f64, trunc_i32_f64};
use ow_core::units::Rotator;
use ow_package::package::Package;
use ow_package::props::{self, NoArrayTypes, PropValue};
use ow_ui::movie::{AsValue, MovieCallback, MovieDescriptor, MovieHandle, MoviePlayer};

use crate::anim::gpu::{
    DEFAULT_SKINNED_INK_STRENGTH, DEFAULT_SKINNED_SPECULAR_INTENSITY,
    DEFAULT_SKINNED_SPECULAR_POWER, SKIN_COLOR, SkinnedMaterialSpec, SkinnedMesh,
    SkinnedSharedPipelines, bind_normals,
};
use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin::skin_matrices;
use crate::audio::AudioEngine;
use crate::frame::{
    self, Affine, Mat4, Placement, ToEngine, perspective_reverse_z_infinite, rotator_axes,
    view_matrix,
};
use crate::lighting::{DynamicLight, DynamicLightKind};
use crate::pause_movie::{FrontEndMenuState, FrontEndPage, VaultHunterClass};
use crate::render::{DEPTH_FORMAT, Lighting};
use crate::ui::{RuffleMoviePlayer, UiCompositor, UiScaleMode};
use ow_save::CampaignChapter;
use ow_save::model::PlayerSaveGame;

// ------------------------------------------------------------------------------------------------
// Constants (Glacial_P.upk observations + UNVERIFIED host presentation constants)
// ------------------------------------------------------------------------------------------------

/// Cooked `SwfMovie` export path for Borderlands 2's character selection screen in `Glacial_P.upk`.
pub const CHARACTER_SELECT_EXPORT_PATH: &str = "UI_CharacterSelectRedux.CharacterSelectRedux";

/// Wwise UI music loop cue started while `CharacterSelectRedux` is active and stopped on close.
pub const CHARACTER_SELECT_MUSIC_LOOP_EVENT: &str =
    "Ake_UI.UI_Title_Screen.Ak_Play_UI_Character_Select_Screen_Loop";

/// Wwise leaf event name for [`CHARACTER_SELECT_MUSIC_LOOP_EVENT`].
pub const CHARACTER_SELECT_MUSIC_LOOP_LEAF: &str = "Ak_Play_UI_Character_Select_Screen_Loop";

/// Wwise audio loop tag registered in [`AudioEngine`].
const CHARACTER_SELECT_MUSIC_LOOP_TAG: &str = "char_select_redux_loop";

/// `CharacterSelectCameraActor_0` location in `Glacial_P.upk` (UE3 uu).
pub const CHARACTER_SELECT_CAMERA_LOCATION: [f32; 3] = [43_320.6, 32_404.7, 5_699.65];
/// `CharacterSelectCameraActor_0` pitch in UE3 rotator units (`+9.84375 deg`).
pub const CHARACTER_SELECT_CAMERA_PITCH_RU: i32 = 1792;
/// `CharacterSelectCameraActor_0` yaw in UE3 rotator units (`-809408` wraps to `42560 RU` / `-126.21 deg`).
pub const CHARACTER_SELECT_CAMERA_YAW_RU: i32 = -809_408;
/// `CharacterSelectCameraActor_0` horizontal FOV in degrees (`90.0 deg`).
pub const CHARACTER_SELECT_CAMERA_FOV_DEG: f32 = 90.0;

/// `PlayerStandIn_0` actor location in `Glacial_P.upk` (UE3 uu, capsule center).
pub const PLAYER_STANDIN_0_LOCATION: [f32; 3] = [43_295.1, 32_312.6, 5_653.28];
/// `PlayerStandIn_0` yaw in UE3 rotator units (`14660 RU` ≈ `+80.53 deg`, facing camera).
pub const PLAYER_STANDIN_0_YAW_RU: i32 = 14_660;
/// Vertical offset from UE3 `PlayerStandIn` capsule center down to ground/feet Z (matching
/// `rerez_maya.rs` `MAYA_STANDIN_MESH_OFFSET_Z`; **UNVERIFIED**).
pub const STANDIN_MESH_OFFSET_Z_UU: f32 = 86.0;

/// Maximum length of the customized player name in `CharacterSelectionReduxGFxMovie`
/// (observed in `WillowGame.upk` `UpdateCustomizations`: `InitMenuEntry(2, ..., 15, ...)`).
pub const MAX_CHARACTER_NAME_CHARS: usize = 15;

/// Default `CharacterSelectRedux` fade-in duration in seconds (**UNVERIFIED** host calibration).
pub const CHARACTER_SELECT_FADE_IN_SEC: f32 = 0.35;

/// Default `FadeToWhite` transition duration in seconds after confirming character (**UNVERIFIED**).
pub const CHARACTER_SELECT_FADE_TO_WHITE_SEC: f32 = 0.75;

/// Maximum per-frame delta accepted by animations/fades (seconds).
const MAX_DT_SEC: f32 = 0.25;

/// Pure boot-flow policy deciding whether a `Glacial_P` New Game transition should present the
/// interactive `UI_CharacterSelectRedux.CharacterSelectRedux` stage after `MegaIntro.bik`
/// (`--skip-intro`, `-nostartupmovies`, `--play-script`, and headless runs MUST bypass cleanly so
/// automated tests never stall).
pub const fn should_run_char_select_stage(
    is_new_game_opening: bool,
    skip_intro: bool,
    scripted: bool,
    headless: bool,
) -> bool {
    is_new_game_opening && !skip_intro && !scripted && !headless
}

/// Native `UI_CharacterSelectRedux` stage width (`1280x720`).
pub const CHAR_SELECT_STAGE_WIDTH: f32 = 1280.0;
/// Native `UI_CharacterSelectRedux` stage height (`1280x720`).
pub const CHAR_SELECT_STAGE_HEIGHT: f32 = 720.0;

/// Computes the exact `UiScaleMode::ShowAll` aspect-preserving rectangle `(x, y, w, h)` in
/// viewport pixels for a `stage` canvas (`1280×720`) inside `viewport` (matching Ruffle's
/// `ShowAll` letterbox/pillarbox placement on ultrawide 21:9, 16:10, and 4:3 displays).
pub fn show_all_stage_rect(viewport: (u32, u32), stage: (f32, f32)) -> (f32, f32, f32, f32) {
    let vp_w = (viewport.0.max(1)) as f32;
    let vp_h = (viewport.1.max(1)) as f32;
    let stage_w = if stage.0.is_finite() && stage.0 > 0.0 {
        stage.0.max(1.0)
    } else {
        CHAR_SELECT_STAGE_WIDTH
    };
    let stage_h = if stage.1.is_finite() && stage.1 > 0.0 {
        stage.1.max(1.0)
    } else {
        CHAR_SELECT_STAGE_HEIGHT
    };
    let vp_aspect = vp_w / vp_h;
    let stage_aspect = stage_w / stage_h;
    if vp_aspect > stage_aspect {
        let rect_h = vp_h;
        let rect_w = (vp_h * stage_aspect).min(vp_w);
        let rect_x = (vp_w - rect_w) * 0.5;
        (rect_x, 0.0, rect_w, rect_h)
    } else {
        let rect_w = vp_w;
        let rect_h = (vp_w / stage_aspect).min(vp_h);
        let rect_y = (vp_h - rect_h) * 0.5;
        (0.0, rect_y, rect_w, rect_h)
    }
}

/// Interactive hit target on the `1280x720` `UI_CharacterSelectRedux` stage (`UNVERIFIED` clean-room
/// host hit-box layout matching the left portrait grid / customization menu and right 3D showcase).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharSelectHitTarget {
    /// Vault Hunter portrait card `0..characters.len()` during [`CharacterSelectUiState::ChooseCharacter`].
    PortraitCard(usize),
    /// One of the 4 customization rows (`Head`, `Skin`, `Name`, `Confirm`) during
    /// [`CharacterSelectUiState::CustomizeCharacter`].
    CustomizeEntry(CustomizeMenuEntry),
    /// One selectable Head or Skin row during [`CharacterSelectUiState::ChooseCustomization`].
    CustomizationOptionRow(usize),
    /// Right-hand 3D Vault Hunter showcase region (`PlayerStandIn_0`) supporting turntable drag.
    TurntableViewport,
}

/// Converts physical viewport pointer coordinates `cursor_px` into `1280x720` `UI_CharacterSelectRedux`
/// stage coordinates by inverting [`show_all_stage_rect`], giving pixel-crisp identical hitboxes at
/// `720p`, `1080p`, `1440p`, `4K`, ultrawide 21:9, and 4:3.
///
/// Returns `None` on zero viewport, non-finite coordinates, or points outside the letterboxed/pillarboxed
/// 16:9 stage rectangle.
pub fn normalize_char_select_pointer(
    cursor_px: (f64, f64),
    viewport: (u32, u32),
) -> Option<(f32, f32)> {
    if viewport.0 == 0 || viewport.1 == 0 || !cursor_px.0.is_finite() || !cursor_px.1.is_finite() {
        return None;
    }
    let (rx, ry, rw, rh) =
        show_all_stage_rect(viewport, (CHAR_SELECT_STAGE_WIDTH, CHAR_SELECT_STAGE_HEIGHT));
    if !rw.is_finite() || !rh.is_finite() || rw <= 0.0 || rh <= 0.0 {
        return None;
    }
    let lx = cursor_px.0 - f64::from(rx);
    let ly = cursor_px.1 - f64::from(ry);
    if lx < 0.0 || ly < 0.0 || lx > f64::from(rw) || ly > f64::from(rh) {
        return None;
    }
    let sx = ((lx / f64::from(rw)) * f64::from(CHAR_SELECT_STAGE_WIDTH)) as f32;
    let sy = ((ly / f64::from(rh)) * f64::from(CHAR_SELECT_STAGE_HEIGHT)) as f32;
    if sx.is_finite() && sy.is_finite() {
        Some((
            sx.clamp(0.0, CHAR_SELECT_STAGE_WIDTH),
            sy.clamp(0.0, CHAR_SELECT_STAGE_HEIGHT),
        ))
    } else {
        None
    }
}

/// Returns the non-overlapping `1280x720` stage hitbox `[x0, y0, x1, y1]` for character portrait
/// tile `index` in a 2-column grid of `total_count` (4 or 6) Vault Hunters (`UNVERIFIED` host
/// hitbox layout calibrated to clear the right-hand 3D `PlayerStandIn_0` showcase).
pub fn char_select_portrait_rect(index: usize, total_count: usize) -> Option<[f32; 4]> {
    if index >= total_count || total_count == 0 {
        return None;
    }
    let col = (index % 2) as f32;
    let row = (index / 2) as f32;
    let rows = total_count.div_ceil(2);
    let card_w = 200.0_f32;
    let gap_x = 18.0_f32;
    let start_x = 76.0_f32;
    let (start_y, card_h, gap_y) = if rows <= 2 {
        (160.0_f32, 168.0_f32, 20.0_f32)
    } else {
        (124.0_f32, 132.0_f32, 16.0_f32)
    };
    let x0 = start_x + col * (card_w + gap_x);
    let y0 = start_y + row * (card_h + gap_y);
    Some([x0, y0, x0 + card_w, y0 + card_h])
}

/// Returns the non-overlapping `1280x720` stage hitbox `[x0, y0, x1, y1]` for one of the 4
/// customization rows (`Head`, `Skin`, `Name`, `Confirm`) (`UNVERIFIED` host hitbox layout).
pub fn char_select_customize_rect(entry: CustomizeMenuEntry) -> [f32; 4] {
    let idx = entry.index() as f32;
    let x0 = 84.0_f32;
    let x1 = 524.0_f32;
    let y0 = 196.0_f32 + idx * 72.0_f32;
    [x0, y0, x1, y0 + 56.0_f32]
}

/// Maximum number of simultaneously visible rows in the Head/Skin scrolling customization picker
/// (`UNVERIFIED` host layout constant matching fallback row geometry).
pub const CHAR_SELECT_OPTION_VISIBLE_ROWS: usize = 10;

/// Returns the non-overlapping `1280x720` stage hitbox `[x0, y0, x1, y1]` for one visible row
/// slot (`0..CHAR_SELECT_OPTION_VISIBLE_ROWS`) in the Head/Skin scrolling customization picker
/// (`UNVERIFIED` host hitbox layout; use [`char_select_option_row_rect_scrolled`] to map an
/// absolute option index with a scroll offset).
pub fn char_select_option_row_rect(visible_row: usize) -> Option<[f32; 4]> {
    if visible_row >= CHAR_SELECT_OPTION_VISIBLE_ROWS {
        return None;
    }
    let x0 = 84.0_f32;
    let x1 = 524.0_f32;
    let y0 = 152.0_f32 + (visible_row as f32) * 46.0_f32;
    Some([x0, y0, x1, y0 + 38.0_f32])
}

/// Returns the non-overlapping `1280x720` stage hitbox `[x0, y0, x1, y1]` for absolute option
/// `index` in a scrolling list of `total_count` items starting at `scroll_offset` (`UNVERIFIED`
/// host fallback layout; returns `None` when `index` is out of bounds or scrolled outside the
/// visible window of [`CHAR_SELECT_OPTION_VISIBLE_ROWS`] rows).
pub fn char_select_option_row_rect_scrolled(
    index: usize,
    scroll_offset: usize,
    total_count: usize,
) -> Option<[f32; 4]> {
    if index >= total_count || index < scroll_offset {
        return None;
    }
    let visible_row = index - scroll_offset;
    char_select_option_row_rect(visible_row)
}

/// Right-hand 3D Vault Hunter turntable showcase hitbox in `1280x720` stage space (`UNVERIFIED`).
pub const CHAR_SELECT_TURNTABLE_RECT: [f32; 4] = [560.0, 64.0, 1236.0, 660.0];

fn stage_point_in_rect(x: f32, y: f32, r: [f32; 4]) -> bool {
    x.is_finite()
        && y.is_finite()
        && r.iter().all(|c| c.is_finite())
        && r[2] > r[0]
        && r[3] > r[1]
        && x >= r[0]
        && x <= r[2]
        && y >= r[1]
        && y <= r[3]
}

/// Pure hit-testing of `1280x720` stage coordinates `(stage_x, stage_y)` against the current
/// [`CharacterSelectState`] (`UNVERIFIED` host hit-testing).
pub fn hit_test_char_select(
    stage_x: f32,
    stage_y: f32,
    state: &CharacterSelectState,
) -> Option<CharSelectHitTarget> {
    if state.cancelled
        || state.ui_state == CharacterSelectUiState::Confirmed
        || !stage_x.is_finite()
        || !stage_y.is_finite()
    {
        return None;
    }
    match state.ui_state {
        CharacterSelectUiState::ChooseCharacter => {
            let count = state.characters.len();
            for idx in 0..count {
                if let Some(rect) = char_select_portrait_rect(idx, count)
                    && stage_point_in_rect(stage_x, stage_y, rect)
                {
                    return Some(CharSelectHitTarget::PortraitCard(idx));
                }
            }
        }
        CharacterSelectUiState::CustomizeCharacter => {
            for entry in CustomizeMenuEntry::ALL {
                if stage_point_in_rect(stage_x, stage_y, char_select_customize_rect(entry)) {
                    return Some(CharSelectHitTarget::CustomizeEntry(entry));
                }
            }
        }
        CharacterSelectUiState::ChooseCustomization(slot) => {
            if let Some(entry) = state.current_entry() {
                let len = match slot {
                    CustomizationSlot::Head => entry.heads.len(),
                    CustomizationSlot::Skin => entry.skins.len(),
                };
                let max_scroll = len.saturating_sub(CHAR_SELECT_OPTION_VISIBLE_ROWS);
                let scroll = state.option_scroll_offset.min(max_scroll);
                let end = (scroll + CHAR_SELECT_OPTION_VISIBLE_ROWS).min(len);
                for idx in scroll..end {
                    if let Some(rect) = char_select_option_row_rect_scrolled(idx, scroll, len)
                        && stage_point_in_rect(stage_x, stage_y, rect)
                    {
                        return Some(CharSelectHitTarget::CustomizationOptionRow(idx));
                    }
                }
            }
        }
        CharacterSelectUiState::Confirmed => return None,
    }
    if stage_point_in_rect(stage_x, stage_y, CHAR_SELECT_TURNTABLE_RECT) {
        return Some(CharSelectHitTarget::TurntableViewport);
    }
    None
}

/// Normalized `[x0, y0, x1, y1]` (`0.0..=1.0`) version of [`show_all_stage_rect`] for shader UVs.
pub fn show_all_stage_uv_rect(viewport: (u32, u32), stage: (f32, f32)) -> [f32; 4] {
    let vp_w = (viewport.0.max(1)) as f32;
    let vp_h = (viewport.1.max(1)) as f32;
    let (rx, ry, rw, rh) = show_all_stage_rect(viewport, stage);
    [rx / vp_w, ry / vp_h, (rx + rw) / vp_w, (ry + rh) / vp_h]
}

/// Distinguishes a genuine `Menumap` -> `NEW GAME` -> `Glacial_P` opening transition from
/// `CONTINUE` on an existing (even level-1 / 0-XP) `Glacial_P` save or a cross-map fast travel
/// into `Glacial_P`.
///
/// Never hijacks a valid `Glacial_P` save when the player chooses `Continue` on `Menumap`!
pub fn is_fresh_new_game_opening_transition(
    came_from_menumap: bool,
    target_map: &str,
    carryover_save: Option<&PlayerSaveGame>,
    pre_menumap_save: Option<&PlayerSaveGame>,
    outgoing_front_end: Option<&FrontEndMenuState>,
) -> bool {
    if !came_from_menumap || !target_map.eq_ignore_ascii_case("Glacial_P") {
        return false;
    }
    let Some(save) = carryover_save else {
        return false;
    };

    // 1. Explicit front-end menu check: clicking `CONTINUE` (`Main`, index 0, `has_saved_session`)
    // MUST NEVER be conflated with `New Game`, even for a Lv1 / 0-XP / empty-gear `Glacial_P` save.
    let menu_explicitly_new_game = match outgoing_front_end {
        Some(fe) => {
            if fe.page == FrontEndPage::Main && fe.has_saved_session && fe.selected_index == 0 {
                return false;
            }
            fe.page == FrontEndPage::SelectCharacter
                || (fe.page == FrontEndPage::Main && fe.selected_index != 0)
        }
        None => false,
    };

    // 2. Structural check: exported carryover must be a pristine opening campaign state with zero
    // progression, inventory, story flags, or completed intro.
    let is_pristine_opening_save = save.character.level <= 1
        && save.character.experience == 0
        && save.wallet.money == 0
        && save.wallet.eridium == 0
        && save.weapons.is_empty()
        && save.gear.is_empty()
        && save.skills.is_empty()
        && save.missions.is_empty()
        && save.campaign.chapter == CampaignChapter::WindshearWaste
        && save.campaign.current_map.eq_ignore_ascii_case("Glacial_P")
        && !save.campaign.new_game_intro_completed
        && save.campaign.story_flags.is_empty()
        && save.campaign.discovered_zones.is_empty()
        && save.campaign.unlocked_fast_travel_stations.is_empty()
        && save.campaign.defeated_bosses.is_empty()
        && save.campaign.shown_boss_intros.is_empty()
        && save.campaign.last_spawn_tag.is_none();

    if !is_pristine_opening_save {
        return false;
    }

    // 3. Fallback guard when `outgoing_front_end` is absent: if a pre-Menumap `Glacial_P` save
    // already existed on disk, do not hijack it into New Game unless the menu explicitly chose
    // New Game.
    if !menu_explicitly_new_game
        && let Some(prev) = pre_menumap_save
    {
        let prev_is_glacial = prev.campaign.current_map.eq_ignore_ascii_case("Glacial_P")
            || prev.world.last_map_name.eq_ignore_ascii_case("Glacial_P");
        if prev_is_glacial {
            return false;
        }
    }

    true
}

/// Persists a confirmed [`ConfirmedCharacterSelection`] (`character_class`, `character_name`,
/// `head_customization`, `skin_customization`) into `save` before handing off to `Glacial_P`.
pub fn apply_confirmed_character_to_save(
    save: &mut PlayerSaveGame,
    sel: &ConfirmedCharacterSelection,
) {
    save.character.character_class = sel.class.character_class_path().to_string();
    save.character.character_name = sel.player_name.clone();
    if !sel.head_name.trim().is_empty() {
        save.character.head_customization = sel.head_name.clone();
    }
    if !sel.skin_name.trim().is_empty() {
        save.character.skin_customization = sel.skin_name.clone();
    }
}
/// Maximum byte length accepted when reading a localization `.int` file (4 MiB).
const MAX_INT_FILE_BYTES: u64 = 4 * 1024 * 1024;
/// Maximum mip dimension uploaded for foreground Vault Hunter stand-in textures (**UNVERIFIED**).
const STANDIN_TEXTURE_MIP_CAP: u32 = 1024;
/// Maximum number of discovered Head or Skin customization packages per class.
const MAX_CUSTOMIZATIONS_PER_CLASS: usize = 32;
/// Maximum exports scanned when locating `PlayerNameIdentifierDefinition` / `CustomizationDefinition`.
const MAX_SCAN_EXPORTS: usize = 65_536;
/// Offscreen 3D foreground Vault Hunter canvas dimensions (16:9 native stage).
const FOREGROUND_3D_W: u32 = 1280;
const FOREGROUND_3D_H: u32 = 720;
/// Bytes of `ForegroundCompositeUniforms` (`3 x vec4<f32>` = 48 bytes).
const COMPOSITE_UNIFORMS_BYTES: u64 = 48;

/// Foreground 3D Vault Hunter + comic ink outline + `FadeToWhite` compositor WGSL shader
/// (**UNVERIFIED** host presentation polish).
const FOREGROUND_COMPOSITE_SHADER: &str = r#"
struct CompositeUniforms {
    // x = tex_w, y = tex_h, z = has_character (0/1), w = fade_to_white (0..1)
    params: vec4<f32>,
    // x = srgb_target (1.0 if sRGB else 0.0), y = ink_enabled (0/1), z = unused, w = unused
    flags: vec4<f32>,
    // xy = uv_min, zw = uv_max
    uv_rect: vec4<f32>,
};

@group(0) @binding(0) var<uniform> u: CompositeUniforms;
@group(0) @binding(1) var char_tex: texture_2d<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

struct VsOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VsOut {
    let x = f32((idx & 1u) << 2u) - 1.0;
    let y = f32((idx & 2u) << 1u) - 1.0;
    var out: VsOut;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, 0.5 - y * 0.5);
    return out;
}

fn lin_to_srgb_ch(c: f32) -> f32 {
    let v = clamp(c, 0.0, 1.0);
    if (v <= 0.0031308) {
        return v * 12.92;
    }
    return 1.055 * pow(max(v, 1e-6), 1.0 / 2.4) - 0.055;
}

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    // Map swapchain UV into the exact 16:9 `ShowAll` letterboxed/pillarboxed stage rect so the
    // foreground 3D Vault Hunter aligns with `RuffleMoviePlayer` on non-16:9 displays, while
    // `FadeToWhite` still covers the full swapchain cleanly.
    let stage_span = max(u.uv_rect.zw - u.uv_rect.xy, vec2<f32>(1e-5));
    let local_uv = (in.uv - u.uv_rect.xy) / stage_span;
    let in_stage = local_uv.x >= 0.0 && local_uv.x <= 1.0 && local_uv.y >= 0.0 && local_uv.y <= 1.0;
    let stage_mask = select(0.0, 1.0, in_stage);
    let sample_uv = clamp(local_uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let texel = vec2<f32>(
        1.0 / max(u.params.x, 1.0),
        1.0 / max(u.params.y, 1.0),
    );
    let center = textureSample(char_tex, linear_sampler, sample_uv);
    let has_char = clamp(u.params.z, 0.0, 1.0) * stage_mask;
    let char_a = clamp(center.a * has_char, 0.0, 1.0);

    // Crisp ~2 px dilated Borderlands 2 comic ink outline around the foreground Vault Hunter.
    var ink_a = 0.0;
    if (u.flags.y > 0.5 && u.params.z > 0.5) {
        for (var dy = -2; dy <= 2; dy = dy + 1) {
            for (var dx = -2; dx <= 2; dx = dx + 1) {
                let r2 = f32(dx * dx + dy * dy);
                if (r2 <= 5.25) {
                    let su = clamp(sample_uv + vec2<f32>(f32(dx), f32(dy)) * texel, vec2<f32>(0.0), vec2<f32>(1.0));
                    let sa = textureSample(char_tex, linear_sampler, su).a * stage_mask;
                    if (sa > 0.002) {
                        let w = 1.0 - smoothstep(1.25, 2.30, sqrt(r2));
                        ink_a = max(ink_a, sa * w);
                    }
                }
            }
        }
    }

    // Layer order: transparent -> comic ink outline -> 3D Vault Hunter -> FadeToWhite overlay.
    let ink_rgb = vec3<f32>(0.006, 0.008, 0.012);
    var out_a = clamp(max(char_a, ink_a * 0.92), 0.0, 1.0);
    var out_rgb = ink_rgb;
    if (out_a > 0.001) {
        let blend_char = clamp(char_a / max(out_a, 0.001), 0.0, 1.0);
        out_rgb = mix(ink_rgb, center.rgb, blend_char);
    }

    let white_t = clamp(u.params.w, 0.0, 1.0);
    // Blend toward pure white across the full screen during `STATE_CHARACTER_CONFIRMED`.
    let final_a = clamp(out_a + white_t * (1.0 - out_a), 0.0, 1.0);
    var final_rgb = vec3<f32>(1.0, 1.0, 1.0);
    if (final_a > 0.001) {
        let premul = out_rgb * out_a * (1.0 - white_t) + vec3<f32>(1.0, 1.0, 1.0) * white_t;
        final_rgb = clamp(premul / final_a, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    if (u.flags.x < 0.5) {
        final_rgb = vec3<f32>(
            lin_to_srgb_ch(final_rgb.r),
            lin_to_srgb_ch(final_rgb.g),
            lin_to_srgb_ch(final_rgb.b),
        );
    }
    return vec4<f32>(final_rgb, final_a);
}
"#;

// ------------------------------------------------------------------------------------------------
// Bounded I/O & Localization Helpers
// ------------------------------------------------------------------------------------------------

fn read_file_bytes_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > max_bytes {
        return None;
    }
    let cap = usize::try_from(meta.len().min(max_bytes)).ok()?;
    let mut bytes = Vec::with_capacity(cap);
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.is_empty() || (bytes.len() as u64) > max_bytes {
        return None;
    }
    Some(bytes)
}

fn read_int_file_bounded(path: &Path) -> Option<IntFile> {
    let bytes = read_file_bytes_bounded(path, MAX_INT_FILE_BYTES)?;
    Some(IntFile::parse_bytes(&bytes))
}

fn resolve_cooked_dir(root_or_cooked: &Path) -> Option<PathBuf> {
    if !root_or_cooked.is_dir() {
        return None;
    }
    if let Ok(Some(cooked)) = install::cooked_folder(root_or_cooked) {
        return Some(cooked);
    }
    for probe in ["Core.upk", "Startup.upk", "Glacial_P.upk"] {
        if install::resolve_child(root_or_cooked, probe)
            .ok()
            .flatten()
            .is_some_and(|p| p.is_file())
        {
            return Some(root_or_cooked.to_path_buf());
        }
    }
    None
}

fn resolve_int_dir(root_or_dir: &Path) -> Option<PathBuf> {
    if let Some(dir) = find_localization_int_dir(root_or_dir) {
        return Some(dir);
    }
    if let Ok(content) = install::content_root(root_or_dir)
        && content != root_or_dir
        && let Some(dir) = find_localization_int_dir(&content)
    {
        return Some(dir);
    }
    if let Some(parent) = root_or_dir.parent()
        && let Some(dir) = find_localization_int_dir(parent)
    {
        return Some(dir);
    }
    None
}

fn resolve_dlc_file(root_or_cooked: &Path, cooked: &Path, hints: &[&str]) -> Option<PathBuf> {
    for hint in hints {
        if let Ok(Some(found)) = install::resolve(cooked, hint)
            && found.is_file()
        {
            return Some(found);
        }
        if let Ok(Some(found)) = install::resolve(root_or_cooked, hint)
            && found.is_file()
        {
            return Some(found);
        }
    }
    if let Some(install_root) = cooked.parent().and_then(Path::parent) {
        for hint in hints {
            if let Ok(Some(found)) = install::resolve(install_root, hint)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    for dlc_root in install::dlc_content_roots(cooked) {
        for hint in hints {
            let leaf = hint.rsplit('/').next().unwrap_or(hint);
            if let Ok(Some(found)) = install::resolve_child(&dlc_root, leaf)
                && found.is_file()
            {
                return Some(found);
            }
        }
    }
    None
}

/// Converts a [`VaultHunterClass`] to its matching [`VaultHunterId`].
pub const fn class_to_vault_hunter_id(class: VaultHunterClass) -> VaultHunterId {
    match class {
        VaultHunterClass::Siren => VaultHunterId::Siren,
        VaultHunterClass::Commando => VaultHunterId::Commando,
        VaultHunterClass::Gunzerker => VaultHunterId::Gunzerker,
        VaultHunterClass::Assassin => VaultHunterId::Assassin,
        VaultHunterClass::Mechromancer => VaultHunterId::Mechromancer,
        VaultHunterClass::Psycho => VaultHunterId::Psycho,
    }
}

/// Default Borderlands 2 character selection grid ordering matching
/// `GetUISortedValidPlayerNameIdentifiers` (`Commando`, `Siren`, `Gunzerker`, `Assassin`, plus
/// optional installed DLC `Mechromancer` and `Psycho`; **UNVERIFIED**).
pub const DEFAULT_CHAR_SELECT_ORDER: [VaultHunterClass; 6] = [
    VaultHunterClass::Commando,
    VaultHunterClass::Siren,
    VaultHunterClass::Gunzerker,
    VaultHunterClass::Assassin,
    VaultHunterClass::Mechromancer,
    VaultHunterClass::Psycho,
];

fn portrait_export_and_url(class: VaultHunterClass) -> (&'static str, &'static str) {
    match class {
        VaultHunterClass::Commando => (
            "UI_CharacterPortraits.Soldier",
            "/ package/UI_CharacterPortraits/Soldier",
        ),
        VaultHunterClass::Siren => (
            "UI_CharacterPortraits.Siren",
            "/ package/UI_CharacterPortraits/Siren",
        ),
        VaultHunterClass::Gunzerker => (
            "UI_CharacterPortraits.Gunzerker",
            "/ package/UI_CharacterPortraits/Gunzerker",
        ),
        VaultHunterClass::Assassin => (
            "UI_CharacterPortraits.Assassin",
            "/ package/UI_CharacterPortraits/Assassin",
        ),
        VaultHunterClass::Mechromancer => (
            "UI_Tulip_CharacterPortraits.Mechromancer",
            "/ package/UI_Tulip_CharacterPortraits/Mechromancer",
        ),
        VaultHunterClass::Psycho => (
            "UI_Lilac_CharacterPortraits.Psycho",
            "/ package/UI_Lilac_CharacterPortraits/Psycho",
        ),
    }
}

fn class_package_prefix(class: VaultHunterClass) -> &'static str {
    match class {
        VaultHunterClass::Commando => "CD_Soldier",
        VaultHunterClass::Siren => "CD_Siren",
        VaultHunterClass::Gunzerker => "CD_Mercenary",
        VaultHunterClass::Assassin => "CD_Assassin",
        VaultHunterClass::Mechromancer => "CD_Mechromancer",
        VaultHunterClass::Psycho => "CD_Psycho",
    }
}

fn player_name_id_leaf(class: VaultHunterClass) -> &'static str {
    match class {
        VaultHunterClass::Commando => "Soldier",
        VaultHunterClass::Siren => "Siren",
        VaultHunterClass::Gunzerker => "Mercenary",
        VaultHunterClass::Assassin => "Assassin",
        VaultHunterClass::Mechromancer => "Mechromancer",
        VaultHunterClass::Psycho => "LilacPlayerClass",
    }
}

// ------------------------------------------------------------------------------------------------
// Safe Surgical Tag-37 `$<StringAliasMap:...>` Localization in Converted Uncompressed `FWS` SWFs
// ------------------------------------------------------------------------------------------------

fn sanitize_swf_edit_text(raw: &str) -> String {
    raw.chars().filter(|&c| c != '\0').collect()
}

fn xml_escape_swf_html_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\0' => {}
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

/// Replaces UE3 `<StringAliasMap:...>` markup tokens in plain or localized UI strings with PC
/// keyboard prompts (e.g. `GFx_Accept -> "[Enter]"`, `GFx_Cancel -> "[Esc]"`,
/// `SelectCharacter -> "[C]"`).
pub fn resolve_string_alias_markup(raw: &str) -> String {
    let mut out = raw.to_string();
    let pairs: [(&str, &str); 20] = [
        ("$<StringAliasMap:GFx_Accept>", "[Enter]"),
        ("<StringAliasMap:GFx_Accept>", "[Enter]"),
        ("$<StringAliasMap:GFx_Cancel>", "[Esc]"),
        ("<StringAliasMap:GFx_Cancel>", "[Esc]"),
        ("$<StringAliasMap:GFx_Special>", "[C]"),
        ("<StringAliasMap:GFx_Special>", "[C]"),
        ("$<StringAliasMap:GFx_Delete>", "[Del]"),
        ("<StringAliasMap:GFx_Delete>", "[Del]"),
        ("$<StringAliasMap:CharSelectDelete>", "[Del]"),
        ("<StringAliasMap:CharSelectDelete>", "[Del]"),
        ("$<StringAliasMap:SelectCharacter>", "[C]"),
        ("<StringAliasMap:SelectCharacter>", "[C]"),
        ("$<StringAliasMap:Willow_SelectCharacter>", "[C]"),
        ("<StringAliasMap:Willow_SelectCharacter>", "[C]"),
        ("$<StringAliasMap:XboxTypeS_LeftX>", "[A/D]"),
        ("<StringAliasMap:XboxTypeS_LeftX>", "[A/D]"),
        ("$<StringAliasMap:XboxTypeS_A>", "[Enter]"),
        ("<StringAliasMap:XboxTypeS_A>", "[Enter]"),
        ("$<StringAliasMap:XboxTypeS_B>", "[Esc]"),
        ("<StringAliasMap:XboxTypeS_B>", "[Esc]"),
    ];
    for (needle, repl) in pairs {
        if out.contains(needle) {
            out = out.replace(needle, repl);
        }
    }
    // Strip any remaining unknown `<StringAliasMap:...>` tags gracefully without leaving raw tokens.
    while let Some(start) = out.find("<StringAliasMap:") {
        let prefix_start = if start > 0 && out.as_bytes()[start - 1] == b'$' {
            start - 1
        } else {
            start
        };
        if let Some(rel_end) = out[start..].find('>') {
            let alias = &out[start + "<StringAliasMap:".len()..start + rel_end];
            let clean = alias
                .rsplit('.')
                .next()
                .unwrap_or(alias)
                .trim_start_matches("GFx_")
                .trim_start_matches("GBA_");
            let replacement = if clean.is_empty() {
                String::new()
            } else {
                format!("[{clean}]")
            };
            out.replace_range(prefix_start..=start + rel_end, &replacement);
        } else {
            break;
        }
    }
    out
}

/// Surgically resolves `$<StringAliasMap:...>` placeholders inside `DefineEditText` (tag 37)
/// records of a converted uncompressed `FWS` SWF using `aliases` (map from alias key such as
/// `"GFx_Accept"` to replacement string).
///
/// Updates short (`< 63`) <-> long (`>= 63`) tag headers and the 4-byte `FWS` FileLength while
/// leaving all other tags bit-for-bit identical. Returns `None` on malformed/compressed input or
/// when no placeholder matched.
pub fn patch_swf_string_aliases(
    swf_bytes: &[u8],
    aliases: &BTreeMap<String, String>,
) -> Option<Vec<u8>> {
    if swf_bytes.len() < 16 || &swf_bytes[0..3] != b"FWS" || aliases.is_empty() {
        return None;
    }
    let rect_nbits = usize::from(swf_bytes[8] >> 3);
    let rect_bytes = (5 + 4 * rect_nbits).div_ceil(8);
    let tags_start = 8usize.checked_add(rect_bytes)?.checked_add(4)?;
    if tags_start > swf_bytes.len() {
        return None;
    }

    let mut out = Vec::with_capacity(swf_bytes.len() + 256);
    out.extend_from_slice(&swf_bytes[..tags_start]);
    let mut pos = tags_start;
    let mut modified = false;

    while pos + 2 <= swf_bytes.len() {
        let code_and_len = u16::from_le_bytes([swf_bytes[pos], swf_bytes[pos + 1]]);
        let code = code_and_len >> 6;
        let short_len = usize::from(code_and_len & 0x3F);
        let (header_len, body_len) = if short_len == 0x3F {
            if pos + 6 > swf_bytes.len() {
                return None;
            }
            let len = usize::try_from(u32::from_le_bytes([
                swf_bytes[pos + 2],
                swf_bytes[pos + 3],
                swf_bytes[pos + 4],
                swf_bytes[pos + 5],
            ]))
            .ok()?;
            (6usize, len)
        } else {
            (2usize, short_len)
        };
        let body_start = pos + header_len;
        let next_pos = body_start.checked_add(body_len)?;
        if next_pos > swf_bytes.len() {
            return None;
        }
        let body = &swf_bytes[body_start..next_pos];

        let mut patched_body: Option<Vec<u8>> = None;
        if code == 37 && body.len() >= 4 && body.last() == Some(&0) {
            let edit_rect_bits = usize::from(body[2] >> 3);
            let flags_at = 2 + (5 + 4 * edit_rect_bits).div_ceil(8);
            if flags_at + 1 < body.len()
                && (body[flags_at] & 0x80) != 0
                && let Some(prev_nul) = body[..body.len() - 1].iter().rposition(|&b| b == 0)
            {
                let is_html = (body[flags_at + 1] & 0x02) != 0;
                let text_start = prev_nul + 1;
                let text = String::from_utf8_lossy(&body[text_start..body.len() - 1]);
                if text.contains("StringAliasMap:") {
                    let mut replaced = text.into_owned();
                    for (key, val) in aliases {
                        let plain = sanitize_swf_edit_text(val);
                        let html = xml_escape_swf_html_text(val);
                        if plain.is_empty() {
                            continue;
                        }
                        let raw_val = if is_html { &html } else { &plain };
                        replaced = replaced
                            .replace(&format!("$<StringAliasMap:{key}>"), raw_val)
                            .replace(&format!("<StringAliasMap:{key}>"), raw_val)
                            .replace(&format!("$&lt;StringAliasMap:{key}&gt;"), &html)
                            .replace(&format!("&lt;StringAliasMap:{key}&gt;"), &html);
                    }
                    if replaced.as_bytes() != &body[text_start..body.len() - 1] {
                        let mut nb = Vec::with_capacity(text_start + replaced.len() + 1);
                        nb.extend_from_slice(&body[..text_start]);
                        nb.extend_from_slice(replaced.as_bytes());
                        nb.push(0);
                        patched_body = Some(nb);
                        modified = true;
                    }
                }
            }
        }

        if let Some(nb) = patched_body {
            if nb.len() < 0x3F {
                let hdr = (code << 6) | (nb.len() as u16);
                out.extend_from_slice(&hdr.to_le_bytes());
            } else {
                let len_u32 = u32::try_from(nb.len()).ok()?;
                let hdr = (code << 6) | 0x3F;
                out.extend_from_slice(&hdr.to_le_bytes());
                out.extend_from_slice(&len_u32.to_le_bytes());
            }
            out.extend_from_slice(&nb);
        } else {
            out.extend_from_slice(&swf_bytes[pos..next_pos]);
        }

        pos = next_pos;
        if code == 0 {
            break;
        }
    }

    if !modified {
        return None;
    }
    let total_len = u32::try_from(out.len()).ok()?;
    out[4..8].copy_from_slice(&total_len.to_le_bytes());
    Some(out)
}

fn default_pc_string_aliases() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    map.insert("GFx_Accept".to_string(), "[Enter]".to_string());
    map.insert("GFx_Cancel".to_string(), "[Esc]".to_string());
    map.insert("GFx_Special".to_string(), "[C]".to_string());
    map.insert("GFx_Delete".to_string(), "[Del]".to_string());
    map.insert("SelectCharacter".to_string(), "[C]".to_string());
    map.insert("Willow_SelectCharacter".to_string(), "[C]".to_string());
    map.insert("XboxTypeS_LeftX".to_string(), "[A/D]".to_string());
    map
}

// ------------------------------------------------------------------------------------------------
// Dynamic Class & Customization Metadata Extraction (Zero Hardcoded Game Prose)
// ------------------------------------------------------------------------------------------------

/// One discovered Head or Skin customization option for a playable Vault Hunter class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomizationOption {
    /// Display name read from localization `.int` / `CustomizationDefinition` (or derived from stem).
    pub display_name: String,
    /// Optional cooked package path (e.g. `CD_Siren_Head_Default_SF.upk`, `CD_Siren_Skin_Default_SF.upk`).
    pub package_path: Option<PathBuf>,
    /// True when this option represents the class's default Head or Skin.
    pub is_default: bool,
}

/// Localized captions read from `WillowMenu.int` (`[CharacterSelect]` & `[CharacterCustomization]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSelectCaptions {
    pub head_caption: String,
    pub skin_caption: String,
    pub name_caption: String,
    pub confirm_caption: String,
    pub confirm_button_label: String,
    pub tooltip_choose_character: String,
    pub tooltip_customize_character: String,
    pub tooltip_choose_customization: String,
}

impl Default for CharacterSelectCaptions {
    fn default() -> Self {
        Self {
            head_caption: "HEAD".to_string(),
            skin_caption: "SKIN".to_string(),
            name_caption: "NAME".to_string(),
            confirm_caption: "CONFIRM".to_string(),
            confirm_button_label: "CONFIRM CHARACTER".to_string(),
            tooltip_choose_character: "[Enter] Select Class    [Esc] Back".to_string(),
            tooltip_customize_character: "[Enter] Select    [Esc] Back".to_string(),
            tooltip_choose_customization: "[Enter] Apply    [Esc] Cancel".to_string(),
        }
    }
}

/// Dynamic per-class metadata for `UI_CharacterSelectRedux.CharacterSelectRedux` extracted from the
/// player's installed Borderlands 2 packages and `.int` localization files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CharacterSelectEntry {
    pub class: VaultHunterClass,
    pub character_name: String,
    pub class_name: String,
    pub action_skill_description: String,
    pub combat_style_description: String,
    pub portrait_swf_url: String,
    pub heads: Vec<CustomizationOption>,
    pub skins: Vec<CustomizationOption>,
}

/// Extracted & converted `UI_CharacterSelectRedux.CharacterSelectRedux` SWF bundle ready for Ruffle.
#[derive(Debug, Clone)]
pub struct CharacterSelectSwfBundle {
    pub movie_swf: Vec<u8>,
    pub virtual_assets: BTreeMap<String, Vec<u8>>,
    pub characters: Vec<CharacterSelectEntry>,
    pub captions: CharacterSelectCaptions,
    pub external_images_found: usize,
    pub fonts_inlined: usize,
}

fn read_string_prop(entries: &[props::PropEntry], name: &str) -> Option<String> {
    entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .and_then(|e| match &e.value {
            PropValue::Str(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
            _ => None,
        })
}

fn read_object_prop(entries: &[props::PropEntry], name: &str) -> Option<i32> {
    entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))
        .and_then(|e| match e.value {
            PropValue::Object(idx) if idx != 0 => Some(idx),
            _ => None,
        })
}

fn export_class_leaf(pkg: &Package, exp: i32) -> Option<String> {
    let obj = pkg.object(exp).ok()?;
    if obj.class == 0 {
        return None;
    }
    let cls = pkg.path_of(obj.class).ok()?;
    Some(cls.rsplit('.').next().unwrap_or(&cls).to_string())
}

/// Reads `(LocalizedCharacterName, LocalizedClassName, LocalizedActionSkillDescription,
/// LocalizedPreferredWeaponDescription)` from `PlayerNameIdentifierDefinition` +
/// `PlayerClassIdentifierDefinition` exports inside `pkg` (e.g. `Startup.upk` or DLC startup pkg).
fn extract_player_name_id_from_package(
    pkg: &Package,
    class: VaultHunterClass,
) -> (Option<String>, Option<String>, Option<String>, Option<String>) {
    let wanted_leaf = player_name_id_leaf(class);
    let limit = pkg.exports.len().min(MAX_SCAN_EXPORTS);

    for idx in 1..=limit {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(pkg, exp).as_deref() != Some("PlayerNameIdentifierDefinition") {
            continue;
        }
        let Ok(obj) = pkg.object(exp) else { continue };
        if !obj.name.eq_ignore_ascii_case(wanted_leaf) {
            continue;
        }
        let Ok(tagged) = props::read_tagged(pkg, exp, SKELETAL_MESH_PROPERTY_OFFSET, &NoArrayTypes) else {
            continue;
        };
        let entries = &tagged.entries;
        let char_name = read_string_prop(entries, "LocalizedCharacterName");
        let action_desc = read_string_prop(entries, "LocalizedActionSkillDescription");
        let weapon_desc = read_string_prop(entries, "LocalizedPreferredWeaponDescription");
        let mut class_name = None;
        if let Some(cls_ref) = read_object_prop(entries, "CharacterClassId")
            && cls_ref > 0
            && let Ok(cls_tagged) =
                props::read_tagged(pkg, cls_ref, SKELETAL_MESH_PROPERTY_OFFSET, &NoArrayTypes)
        {
            class_name = read_string_prop(&cls_tagged.entries, "LocalizedClassName");
        }
        return (char_name, class_name, action_desc, weapon_desc);
    }
    (None, None, None, None)
}

/// Derives a readable fallback label from a customization package filename without risking a
/// UTF-8 char-boundary slice panic on non-ASCII filenames.
pub fn friendly_customization_stem_label(
    pkg_file_name: &str,
    prefix: &str,
    kind_token: &str,
) -> String {
    let stem = pkg_file_name
        .strip_suffix(".upk")
        .or_else(|| pkg_file_name.strip_suffix(".UPK"))
        .unwrap_or(pkg_file_name);
    let stem = stem
        .strip_suffix("_SF")
        .or_else(|| stem.strip_suffix("_sf"))
        .unwrap_or(stem);
    let expected = format!("{prefix}_{kind_token}_");
    let suffix = if stem
        .get(..expected.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(&expected))
    {
        &stem[expected.len()..]
    } else {
        stem
    };
    if suffix.eq_ignore_ascii_case("Default") {
        return "Default".to_string();
    }
    suffix.replace('_', " ")
}

fn read_customization_name_from_package(pkg_path: &Path) -> Option<String> {
    let pkg = Package::load(pkg_path).ok()?;
    let limit = pkg.exports.len().min(4096);
    for idx in 1..=limit {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(&pkg, exp).as_deref() != Some("CustomizationDefinition") {
            continue;
        }
        if let Ok(tagged) =
            props::read_tagged(&pkg, exp, SKELETAL_MESH_PROPERTY_OFFSET, &NoArrayTypes)
            && let Some(name) = read_string_prop(&tagged.entries, "CustomizationName")
        {
            return Some(name);
        }
    }
    None
}

fn discover_class_customizations(
    cooked: &Path,
    class: VaultHunterClass,
    kind_token: &str,
    default_int: Option<&IntFile>,
) -> Vec<CustomizationOption> {
    let prefix = class_package_prefix(class);
    let needle = format!("{prefix}_{kind_token}_").to_ascii_lowercase();
    let mut search_dirs = vec![cooked.to_path_buf()];
    search_dirs.extend(install::dlc_content_roots(cooked));

    let mut found: Vec<(bool, String, PathBuf)> = Vec::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();

    for dir in search_dirs {
        let Ok(rd) = fs::read_dir(&dir) else { continue };
        let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        entries.sort();
        for path in entries {
            if !path.is_file() {
                continue;
            }
            let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let lower = fname.to_ascii_lowercase();
            if !lower.starts_with(&needle) || !lower.ends_with(".upk") {
                continue;
            }
            if !seen.insert(lower.clone()) {
                continue;
            }
            let is_default = lower.contains("_default_");
            found.push((is_default, fname.to_string(), path));
        }
    }

    // Put Default first, then deterministic alphabetical order; cap list length.
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    found.truncate(MAX_CUSTOMIZATIONS_PER_CLASS);

    let default_sec = format!(
        "{}.{kind_token}_Default CustomizationDefinition",
        player_name_id_leaf(class)
    );
    let mut out = Vec::with_capacity(found.len().max(1));
    for (i, (is_default, fname, path)) in found.into_iter().enumerate() {
        let mut display_name = if is_default {
            default_int
                .and_then(|f| f.get(&default_sec, "CustomizationName"))
                .map(unquote_int_value)
                .filter(|s| !s.is_empty())
        } else {
            None
        };
        // Read first 8 CustomizationDefinition names directly from cooked packages so the menu
        // displays authentic localized names without stalling startup on dozens of packages.
        if display_name.is_none() && i < 8 {
            display_name = read_customization_name_from_package(&path);
        }
        let final_name = display_name
            .unwrap_or_else(|| friendly_customization_stem_label(&fname, prefix, kind_token));
        out.push(CustomizationOption {
            display_name: final_name,
            package_path: Some(path),
            is_default,
        });
    }

    if out.is_empty() {
        out.push(CustomizationOption {
            display_name: "Default".to_string(),
            package_path: None,
            is_default: true,
        });
    }
    out
}

fn load_char_select_captions(root_or_cooked: &Path) -> CharacterSelectCaptions {
    let mut captions = CharacterSelectCaptions::default();
    let Some(int_dir) = resolve_int_dir(root_or_cooked) else {
        return captions;
    };
    let Some(menu_path) = install::resolve_child(&int_dir, "WillowMenu.int").ok().flatten() else {
        return captions;
    };
    let Some(menu_int) = read_int_file_bounded(&menu_path) else {
        return captions;
    };

    if let Some(v) = menu_int.get("CharacterCustomization", "HeadCaption") {
        let s = unquote_int_value(v);
        if !s.is_empty() {
            captions.head_caption = s;
        }
    }
    if let Some(v) = menu_int.get("CharacterCustomization", "SkinCaption") {
        let s = unquote_int_value(v);
        if !s.is_empty() {
            captions.skin_caption = s;
        }
    }
    if let Some(v) = menu_int.get("CharacterCustomization", "NameCaption") {
        let s = unquote_int_value(v);
        if !s.is_empty() {
            captions.name_caption = s;
        }
    }
    if let Some(v) = menu_int.get("CharacterSelect", "ConfirmCaption") {
        let s = unquote_int_value(v);
        if !s.is_empty() {
            captions.confirm_caption = s;
        }
    }
    if let Some(v) = menu_int.get("CharacterSelect", "ConfirmButtonLabel") {
        let s = unquote_int_value(v);
        if !s.is_empty() {
            captions.confirm_button_label = s;
        }
    }

    let select_tpl = menu_int
        .get("CharacterSelect", "TooltipSelectTemplate")
        .map(unquote_int_value)
        .unwrap_or_default();
    let select_word = menu_int
        .get("CharacterSelect", "TooltipSelect")
        .map(unquote_int_value)
        .unwrap_or_else(|| "Select".to_string());
    let class_suffix = menu_int
        .get("CharacterSelect", "TooltipSelectClassSuffix")
        .map(unquote_int_value)
        .unwrap_or_default();
    let head_suffix = menu_int
        .get("CharacterSelect", "TooltipSelectHeadSuffix")
        .map(unquote_int_value)
        .unwrap_or_default();
    let back_tip = menu_int
        .get("CharacterSelect", "TooltipBack")
        .map(unquote_int_value)
        .unwrap_or_default();
    let quit_tip = menu_int
        .get("CharacterSelect", "TooltipQuit")
        .map(unquote_int_value)
        .unwrap_or_default();

    if !select_tpl.is_empty() {
        let format_select = |suffix: &str| -> String {
            let filled = select_tpl
                .replace("%1", &select_word)
                .replace("%2", suffix);
            let resolved = resolve_string_alias_markup(&filled);
            // Collapse any double spaces left when `%2` is empty (e.g. `Select  `).
            resolved.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        let choose_sel = format_select(&class_suffix);
        let customize_sel = format_select("");
        let pick_sel = format_select(&head_suffix);
        let quit_resolved = resolve_string_alias_markup(&quit_tip);
        let back_resolved = resolve_string_alias_markup(&back_tip);
        if !quit_resolved.is_empty() {
            captions.tooltip_choose_character = format!("{choose_sel}    {quit_resolved}");
        } else if !back_resolved.is_empty() {
            captions.tooltip_choose_character = format!("{choose_sel}    {back_resolved}");
        }
        if !back_resolved.is_empty() {
            captions.tooltip_customize_character = format!("{customize_sel}    {back_resolved}");
            captions.tooltip_choose_customization = format!("{pick_sel}    {back_resolved}");
        }
    }
    captions
}

/// Extracts and converts Borderlands 2's real cooked `UI_CharacterSelectRedux.CharacterSelectRedux`
/// from `Glacial_P.upk` along with `UI_FontsEn.FontsEn`, shared Scaleform libraries, installed
/// class portrait SWFs (`UI_CharacterPortraits.*`, plus DLC Gaige/Krieg portraits when installed),
/// and dynamic per-class metadata & customization options.
pub fn prepare_char_select_swf_bundle(
    root_or_cooked: &Path,
) -> Result<CharacterSelectSwfBundle, String> {
    let never = AtomicBool::new(false);
    prepare_char_select_swf_bundle_cancellable(root_or_cooked, &never)
}

/// Cancellable variant of [`prepare_char_select_swf_bundle`] safe to execute on a background
/// worker thread (checks `cancel` between package loads).
pub fn prepare_char_select_swf_bundle_cancellable(
    root_or_cooked: &Path,
    cancel: &AtomicBool,
) -> Result<CharacterSelectSwfBundle, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("UI_CharacterSelectRedux preparation cancelled".to_string());
    }
    let cooked = resolve_cooked_dir(root_or_cooked).ok_or_else(|| {
        format!(
            "CookedPCConsole directory not found under {}",
            root_or_cooked.display()
        )
    })?;
    let glacial_path = install::resolve_child(&cooked, "Glacial_P.upk")
        .map_err(|e| format!("resolving Glacial_P.upk: {e}"))?
        .ok_or_else(|| format!("Glacial_P.upk not found in {}", cooked.display()))?;
    let glacial_pkg =
        Package::load(&glacial_path).map_err(|e| format!("loading Glacial_P.upk: {e}"))?;
    if cancel.load(Ordering::Acquire) {
        return Err("UI_CharacterSelectRedux preparation cancelled".to_string());
    }

    let int_dir = resolve_int_dir(root_or_cooked).or_else(|| resolve_int_dir(&cooked));
    let localization = int_dir.as_deref().and_then(|d| load_localization(d).ok());
    let loc_opt = localization.as_ref().filter(|m| !m.is_empty());

    let player_name_int = int_dir
        .as_deref()
        .and_then(|d| install::resolve_child(d, "GD_PlayerNameId.int").ok().flatten())
        .and_then(|p| read_int_file_bounded(&p));
    let default_customs_int = int_dir
        .as_deref()
        .and_then(|d| {
            install::resolve_child(d, "GD_DefaultCustoms_MainGame.int")
                .ok()
                .flatten()
        })
        .and_then(|p| read_int_file_bounded(&p));

    let mut virtual_assets: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut font_libs: BTreeMap<String, BTreeMap<String, Vec<u8>>> = BTreeMap::new();

    let startup_pkg = install::resolve_child(&cooked, "Startup.upk")
        .ok()
        .flatten()
        .and_then(|p| Package::load(&p).ok());

    if let Some(ref startup_pkg) = startup_pkg {
        match convert_package_movie(startup_pkg, "UI_FontsEn.FontsEn", &cooked, None, None) {
            Ok(fonts_swf) => {
                match extract_exported_fonts(&fonts_swf.bytes) {
                    Ok(exported) if !exported.is_empty() => {
                        font_libs.insert("gfxfontlib.swf".to_string(), exported);
                    }
                    Ok(_) => {}
                    Err(err) => {
                        eprintln!("char_select_movie: failed extracting UI_FontsEn.FontsEn fonts: {err}");
                    }
                }
                for key in [
                    "gfxfontlib.swf",
                    "UI_CharacterSelectRedux/gfxfontlib.swf",
                    "SharedWillowFrontEnd/gfxfontlib.swf",
                    "SharedWillowComponents/gfxfontlib.swf",
                    "SharedComponents/gfxfontlib.swf",
                    "UI_CharacterPortraits/gfxfontlib.swf",
                    "UI_Tulip_CharacterPortraits/gfxfontlib.swf",
                    "UI_Lilac_CharacterPortraits/gfxfontlib.swf",
                ] {
                    virtual_assets.insert(key.to_string(), fonts_swf.bytes.clone());
                }
            }
            Err(err) => {
                eprintln!("char_select_movie: failed converting UI_FontsEn.FontsEn: {err}");
            }
        }

        let font_arg = (!font_libs.is_empty()).then_some(&font_libs);
        match convert_package_movie(
            startup_pkg,
            "SharedWillowFrontEnd.SharedWillowFrontEnd",
            &cooked,
            loc_opt,
            font_arg,
        ) {
            Ok(shared_fe) => {
                virtual_assets.insert(
                    "SharedWillowFrontEnd/SharedWillowFrontEnd.swf".to_string(),
                    shared_fe.bytes,
                );
            }
            Err(err) => {
                eprintln!(
                    "char_select_movie: failed converting SharedWillowFrontEnd.SharedWillowFrontEnd: {err}"
                );
            }
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Err("UI_CharacterSelectRedux preparation cancelled".to_string());
    }
    let font_arg = (!font_libs.is_empty()).then_some(&font_libs);
    if let Ok(Some(willow_path)) = install::resolve_child(&cooked, "WillowGame.upk") {
        match Package::load(&willow_path) {
            Ok(willow_pkg) => {
                match convert_package_movie(
                    &willow_pkg,
                    "SharedWillowComponents.SharedWillowComponents",
                    &cooked,
                    loc_opt,
                    font_arg,
                ) {
                    Ok(shared_comp) => {
                        virtual_assets.insert(
                            "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
                            shared_comp.bytes,
                        );
                    }
                    Err(err) => {
                        eprintln!(
                            "char_select_movie: failed converting SharedWillowComponents.SharedWillowComponents: {err}"
                        );
                    }
                }
                match convert_package_movie(
                    &willow_pkg,
                    "SharedComponents.ConsoleComponents",
                    &cooked,
                    loc_opt,
                    font_arg,
                ) {
                    Ok(console_comp) => {
                        virtual_assets.insert(
                            "SharedComponents/ConsoleComponents.swf".to_string(),
                            console_comp.bytes,
                        );
                    }
                    Err(err) => {
                        eprintln!(
                            "char_select_movie: failed converting SharedComponents.ConsoleComponents: {err}"
                        );
                    }
                }
            }
            Err(err) => {
                eprintln!(
                    "char_select_movie: failed loading WillowGame.upk for shared UI libs: {err}"
                );
            }
        }
    }

    if cancel.load(Ordering::Acquire) {
        return Err("UI_CharacterSelectRedux preparation cancelled".to_string());
    }

    // Load optional DLC startup packages for Mechromancer (Tulip) and Psycho (Lilac).
    let tulip_pkg = resolve_dlc_file(
        root_or_cooked,
        &cooked,
        &[
            "Tulip_Startup_SF.upk",
            "DLC/Tulip/Compat/Content/Tulip_Startup_SF.upk",
        ],
    )
    .and_then(|p| Package::load(&p).ok());
    let lilac_pkg = resolve_dlc_file(
        root_or_cooked,
        &cooked,
        &[
            "Lilac_Startup_SF.upk",
            "DLC/Lilac/Compat/Content/Lilac_Startup_SF.upk",
        ],
    )
    .and_then(|p| Package::load(&p).ok());

    let tulip_int = resolve_dlc_file(
        root_or_cooked,
        &cooked,
        &["DLC/Tulip/Compat/Localization/INT/GD_TulipPackageDef.int"],
    )
    .and_then(|p| read_int_file_bounded(&p));
    let lilac_int = resolve_dlc_file(
        root_or_cooked,
        &cooked,
        &["DLC/Lilac/Compat/Localization/INT/GD_LilacPackageDef.int"],
    )
    .and_then(|p| read_int_file_bounded(&p));

    // Convert class portrait SWFs & extract dynamic per-class metadata.
    let mut characters = Vec::with_capacity(DEFAULT_CHAR_SELECT_ORDER.len());
    for class in DEFAULT_CHAR_SELECT_ORDER {
        if cancel.load(Ordering::Acquire) {
            return Err("UI_CharacterSelectRedux preparation cancelled".to_string());
        }
        let source_pkg = match class {
            VaultHunterClass::Mechromancer => match tulip_pkg.as_ref() {
                Some(p) => p,
                None => continue, // DLC not installed
            },
            VaultHunterClass::Psycho => match lilac_pkg.as_ref() {
                Some(p) => p,
                None => continue, // DLC not installed
            },
            _ => match startup_pkg.as_ref() {
                Some(p) => p,
                None => continue,
            },
        };

        let (portrait_export, portrait_url) = portrait_export_and_url(class);
        match convert_package_movie(source_pkg, portrait_export, &cooked, loc_opt, font_arg) {
            Ok(portrait_swf) => {
                let rel_path = format!("{}.swf", portrait_export.replace('.', "/"));
                virtual_assets.insert(rel_path, portrait_swf.bytes);
            }
            Err(err) => {
                eprintln!(
                    "char_select_movie: failed converting portrait SWF {portrait_export} for {:?}: {err}",
                    class
                );
            }
        }

        let (pkg_char, pkg_class, pkg_action, pkg_weapon) =
            extract_player_name_id_from_package(source_pkg, class);

        // Overlay `.int` overrides from `GD_PlayerNameId.int` / DLC `*PackageDef.int`.
        let (int_file_opt, int_sec) = match class {
            VaultHunterClass::Mechromancer => (
                tulip_int.as_ref(),
                "PlayerNameId.Mechromancer PlayerNameIdentifierDefinition".to_string(),
            ),
            VaultHunterClass::Psycho => (
                lilac_int.as_ref(),
                "PlayerNameId.LilacPlayerClass PlayerNameIdentifierDefinition".to_string(),
            ),
            _ => (
                player_name_int.as_ref(),
                format!("{} PlayerNameIdentifierDefinition", player_name_id_leaf(class)),
            ),
        };
        let int_override = |key: &str| -> Option<String> {
            int_file_opt
                .and_then(|f| f.get(&int_sec, key))
                .map(unquote_int_value)
                .filter(|s| !s.is_empty())
        };

        let character_name = int_override("LocalizedCharacterName")
            .or(pkg_char)
            .unwrap_or_else(|| class.display_name().to_string());
        let class_name = pkg_class.unwrap_or_else(|| class.class_title().to_string());
        let action_skill_description = int_override("LocalizedActionSkillDescription")
            .or(pkg_action)
            .unwrap_or_else(|| class.podium_preview().action_skill_name.to_string());
        let combat_style_description = int_override("LocalizedPreferredWeaponDescription")
            .or(pkg_weapon)
            .unwrap_or_default();

        let heads =
            discover_class_customizations(&cooked, class, "Head", default_customs_int.as_ref());
        let skins =
            discover_class_customizations(&cooked, class, "Skin", default_customs_int.as_ref());

        characters.push(CharacterSelectEntry {
            class,
            character_name,
            class_name,
            action_skill_description,
            combat_style_description,
            portrait_swf_url: portrait_url.to_string(),
            heads,
            skins,
        });
    }

    if characters.is_empty() {
        return Err("no playable Vault Hunter classes discovered in Startup.upk".to_string());
    }

    let converted = convert_package_movie(
        &glacial_pkg,
        CHARACTER_SELECT_EXPORT_PATH,
        &cooked,
        loc_opt,
        font_arg,
    )
    .map_err(|e| format!("converting {CHARACTER_SELECT_EXPORT_PATH} from Glacial_P.upk: {e}"))?;

    let aliases = default_pc_string_aliases();
    let movie_swf = patch_swf_string_aliases(&converted.bytes, &aliases).unwrap_or(converted.bytes);
    let external_images_found = converted
        .report
        .external_images
        .iter()
        .filter(|img| img.found)
        .count();
    let fonts_inlined = converted.report.inlined_fonts.len();

    virtual_assets.insert(
        "UI_CharacterSelectRedux/CharacterSelectRedux.swf".to_string(),
        movie_swf.clone(),
    );

    let captions = load_char_select_captions(root_or_cooked);

    Ok(CharacterSelectSwfBundle {
        movie_swf,
        virtual_assets,
        characters,
        captions,
        external_images_found,
        fonts_inlined,
    })
}

// ------------------------------------------------------------------------------------------------
// Pure CharacterSelectionReduxGFxMovie State Machine (Unit-Testable Without GPU or Install)
// ------------------------------------------------------------------------------------------------

/// Active UI state mirroring `CharacterSelectionReduxGFxMovie`'s state enum in `WillowGame.upk`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CharacterSelectUiState {
    /// `STATE_CHOOSE_CHARACTER` (`1`): Character portrait grid + Class Info Panel.
    ChooseCharacter,
    /// `STATE_CUSTOMIZE_CHARACTER` (`2`): 4-entry customization menu (Head, Skin, Name, Confirm).
    CustomizeCharacter,
    /// `STATE_CHOOSE_CUSTOMIZATION` (`3`): Scrolling Head or Skin picker list.
    ChooseCustomization(CustomizationSlot),
    /// `STATE_CHARACTER_CONFIRMED` (`4`): `FadeToWhite` transition active before spawning `Glacial_P`.
    Confirmed,
}

impl CharacterSelectUiState {
    /// Numeric state ID passed to `CharacterSelectionGFxObject.SetState(playerIndex, state)`.
    pub const fn swf_state_id(self) -> i32 {
        match self {
            Self::ChooseCharacter => 1,
            Self::CustomizeCharacter => 2,
            Self::ChooseCustomization(_) => 3,
            Self::Confirmed => 4,
        }
    }
}

/// Which customization list is open in [`CharacterSelectUiState::ChooseCustomization`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomizationSlot {
    Head,
    Skin,
}

/// The 4 entries of `CharacterSelectionReduxGFxMovie`'s customization menu (indices `0..=3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CustomizeMenuEntry {
    Head = 0,
    Skin = 1,
    Name = 2,
    Confirm = 3,
}

impl CustomizeMenuEntry {
    pub const ALL: [Self; 4] = [Self::Head, Self::Skin, Self::Name, Self::Confirm];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx {
            0 => Self::Head,
            1 => Self::Skin,
            2 => Self::Name,
            _ => Self::Confirm,
        }
    }
}

/// Final confirmed selection returned once `STATE_CHARACTER_CONFIRMED` finishes `FadeToWhite`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfirmedCharacterSelection {
    pub class: VaultHunterClass,
    pub head_index: usize,
    pub skin_index: usize,
    pub head_name: String,
    pub skin_name: String,
    pub player_name: String,
}

/// Pure, deterministic state machine for `CharacterSelectionReduxGFxMovie`.
#[derive(Debug, Clone)]
pub struct CharacterSelectState {
    pub characters: Vec<CharacterSelectEntry>,
    pub captions: CharacterSelectCaptions,
    pub ui_state: CharacterSelectUiState,
    pub selected_class_index: usize,
    pub customize_focus: CustomizeMenuEntry,
    pub head_index: usize,
    pub skin_index: usize,
    pub preview_head_index: usize,
    pub preview_skin_index: usize,
    pub option_scroll_offset: usize,
    pub player_name: String,
    pub name_edited_by_user: bool,
    pub turntable_yaw_offset_deg: f32,
    pub fade_to_white_duration_sec: f32,
    pub fade_to_white_elapsed_sec: f32,
    pub hovered_target: Option<CharSelectHitTarget>,
    pub cancelled: bool,
    confirmed: Option<ConfirmedCharacterSelection>,
}

impl CharacterSelectState {
    /// Creates a new state machine starting in [`CharacterSelectUiState::ChooseCharacter`]
    /// with Maya (`VaultHunterClass::Siren`) focused when present (matching our vertical-slice
    /// default while allowing full selection of every installed Vault Hunter).
    pub fn new(characters: Vec<CharacterSelectEntry>, captions: CharacterSelectCaptions) -> Self {
        let initial_idx = characters
            .iter()
            .position(|c| c.class == VaultHunterClass::Siren)
            .unwrap_or(0);
        let default_name = characters
            .get(initial_idx)
            .map(|c| clamp_character_name(&c.character_name))
            .unwrap_or_else(|| "Vault Hunter".to_string());
        Self {
            characters,
            captions,
            ui_state: CharacterSelectUiState::ChooseCharacter,
            selected_class_index: initial_idx,
            customize_focus: CustomizeMenuEntry::Confirm,
            head_index: 0,
            skin_index: 0,
            preview_head_index: 0,
            preview_skin_index: 0,
            option_scroll_offset: 0,
            player_name: default_name,
            name_edited_by_user: false,
            turntable_yaw_offset_deg: 0.0,
            fade_to_white_duration_sec: CHARACTER_SELECT_FADE_TO_WHITE_SEC,
            fade_to_white_elapsed_sec: 0.0,
            hovered_target: None,
            cancelled: false,
            confirmed: None,
        }
    }

    /// Builds a synthetic 4-class state machine for headless/unit tests (zero game prose).
    pub fn synthetic_default() -> Self {
        let mk = |class: VaultHunterClass, name: &str, title: &str, skill: &str, style: &str| {
            CharacterSelectEntry {
                class,
                character_name: name.to_string(),
                class_name: title.to_string(),
                action_skill_description: skill.to_string(),
                combat_style_description: style.to_string(),
                portrait_swf_url: portrait_export_and_url(class).1.to_string(),
                heads: vec![
                    CustomizationOption {
                        display_name: "Synth Head Default".to_string(),
                        package_path: None,
                        is_default: true,
                    },
                    CustomizationOption {
                        display_name: "Synth Head Variant B".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                    CustomizationOption {
                        display_name: "Synth Head Variant C".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                ],
                skins: vec![
                    CustomizationOption {
                        display_name: "Synth Skin Default".to_string(),
                        package_path: None,
                        is_default: true,
                    },
                    CustomizationOption {
                        display_name: "Synth Skin Variant B".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                ],
            }
        };
        let chars = vec![
            mk(VaultHunterClass::Commando, "SynthAxton", "Commando", "Synth Turret", "Synth Rifle"),
            mk(VaultHunterClass::Siren, "SynthMaya", "Siren", "Synth Phaselock", "Synth Elemental"),
            mk(VaultHunterClass::Gunzerker, "SynthSalvador", "Gunzerker", "Synth Dual", "Synth Heavy"),
            mk(VaultHunterClass::Assassin, "SynthZer0", "Assassin", "Synth Decoy", "Synth Precision"),
        ];
        Self::new(chars, CharacterSelectCaptions::default())
    }

    /// Builds a synthetic all-6 Vault Hunter state machine (`Commando`, `Siren` [Maya default],
    /// `Gunzerker`, `Assassin`, `Mechromancer`, `Psycho`) for headless/unit tests (zero game prose).
    pub fn synthetic_all_six() -> Self {
        let mk = |class: VaultHunterClass, name: &str, title: &str, skill: &str, style: &str| {
            CharacterSelectEntry {
                class,
                character_name: name.to_string(),
                class_name: title.to_string(),
                action_skill_description: skill.to_string(),
                combat_style_description: style.to_string(),
                portrait_swf_url: portrait_export_and_url(class).1.to_string(),
                heads: vec![
                    CustomizationOption {
                        display_name: "Synth Head Default".to_string(),
                        package_path: None,
                        is_default: true,
                    },
                    CustomizationOption {
                        display_name: "Synth Head Variant B".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                    CustomizationOption {
                        display_name: "Synth Head Variant C".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                ],
                skins: vec![
                    CustomizationOption {
                        display_name: "Synth Skin Default".to_string(),
                        package_path: None,
                        is_default: true,
                    },
                    CustomizationOption {
                        display_name: "Synth Skin Variant B".to_string(),
                        package_path: None,
                        is_default: false,
                    },
                ],
            }
        };
        let chars = vec![
            mk(VaultHunterClass::Commando, "SynthAxton", "Commando", "Synth Turret", "Synth Rifle"),
            mk(VaultHunterClass::Siren, "SynthMaya", "Siren", "Synth Phaselock", "Synth Elemental"),
            mk(VaultHunterClass::Gunzerker, "SynthSalvador", "Gunzerker", "Synth Dual", "Synth Heavy"),
            mk(VaultHunterClass::Assassin, "SynthZer0", "Assassin", "Synth Decoy", "Synth Precision"),
            mk(VaultHunterClass::Mechromancer, "SynthGaige", "Mechromancer", "Synth Companion", "Synth Anarchy"),
            mk(VaultHunterClass::Psycho, "SynthKrieg", "Psycho", "Synth BuzzAxe", "Synth Melee"),
        ];
        Self::new(chars, CharacterSelectCaptions::default())
    }

    /// Resets every transient field back to a pristine `ChooseCharacter` state with Maya
    /// (`VaultHunterClass::Siren`, or index `0` if absent) focused so returning to the Main Menu
    /// and starting a fresh New Game leaves zero stale name, head/skin, turntable, cancel, or
    /// confirmation state (`UNVERIFIED` host re-entry lifecycle helper).
    pub fn reset_for_new_game(&mut self) {
        let initial_idx = self
            .characters
            .iter()
            .position(|c| c.class == VaultHunterClass::Siren)
            .unwrap_or(0);
        let default_name = self
            .characters
            .get(initial_idx)
            .map(|c| clamp_character_name(&c.character_name))
            .unwrap_or_else(|| "Vault Hunter".to_string());
        self.ui_state = CharacterSelectUiState::ChooseCharacter;
        self.selected_class_index = initial_idx;
        self.customize_focus = CustomizeMenuEntry::Confirm;
        self.head_index = 0;
        self.skin_index = 0;
        self.preview_head_index = 0;
        self.preview_skin_index = 0;
        self.option_scroll_offset = 0;
        self.player_name = default_name;
        self.name_edited_by_user = false;
        self.turntable_yaw_offset_deg = 0.0;
        self.fade_to_white_duration_sec = CHARACTER_SELECT_FADE_TO_WHITE_SEC;
        self.fade_to_white_elapsed_sec = 0.0;
        self.hovered_target = None;
        self.cancelled = false;
        self.confirmed = None;
    }

    /// Directly selects `class` if present in [`Self::characters`]. Returns `true` when selection
    /// changed.
    pub fn select_class(&mut self, class: VaultHunterClass) -> bool {
        if let Some(idx) = self.characters.iter().position(|c| c.class == class) {
            self.select_class_index(idx)
        } else {
            false
        }
    }

    pub fn current_entry(&self) -> Option<&CharacterSelectEntry> {
        self.characters.get(self.selected_class_index)
    }

    pub fn selected_class(&self) -> VaultHunterClass {
        self.current_entry()
            .map_or(VaultHunterClass::Siren, |e| e.class)
    }

    pub fn active_head_option(&self) -> Option<&CustomizationOption> {
        let entry = self.current_entry()?;
        let idx = match self.ui_state {
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                self.preview_head_index
            }
            _ => self.head_index,
        };
        entry.heads.get(idx).or_else(|| entry.heads.first())
    }

    pub fn active_skin_option(&self) -> Option<&CustomizationOption> {
        let entry = self.current_entry()?;
        let idx = match self.ui_state {
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                self.preview_skin_index
            }
            _ => self.skin_index,
        };
        entry.skins.get(idx).or_else(|| entry.skins.first())
    }

    /// Selects a character index in the grid (wrapping bounds-safely). Returns `true` if changed.
    pub fn select_class_index(&mut self, index: usize) -> bool {
        if self.cancelled
            || self.characters.is_empty()
            || self.ui_state == CharacterSelectUiState::Confirmed
        {
            return false;
        }
        let clamped = index.min(self.characters.len() - 1);
        if clamped == self.selected_class_index {
            return false;
        }
        self.selected_class_index = clamped;
        self.head_index = 0;
        self.skin_index = 0;
        self.preview_head_index = 0;
        self.preview_skin_index = 0;
        self.option_scroll_offset = 0;
        if !self.name_edited_by_user
            && let Some(entry) = self.characters.get(clamped)
        {
            self.player_name = clamp_character_name(&entry.character_name);
        }
        true
    }

    /// Moves selection in the character grid by `delta` (wrapping cleanly).
    pub fn move_grid(&mut self, delta: i32) -> bool {
        if self.cancelled
            || self.characters.is_empty()
            || self.ui_state != CharacterSelectUiState::ChooseCharacter
        {
            return false;
        }
        let len = self.characters.len() as i32;
        let next = ((self.selected_class_index as i32 + delta).rem_euclid(len)) as usize;
        self.select_class_index(next)
    }

    /// Transitions `STATE_CHOOSE_CHARACTER` -> `STATE_CUSTOMIZE_CHARACTER`, focusing **Confirm**
    /// (`entry 3`) by default matching `CharacterSelectionReduxGFxMovie.UpdateCustomizations`.
    pub fn enter_customize(&mut self) -> bool {
        if self.cancelled
            || self.ui_state != CharacterSelectUiState::ChooseCharacter
            || self.characters.is_empty()
        {
            return false;
        }
        self.ui_state = CharacterSelectUiState::CustomizeCharacter;
        self.customize_focus = CustomizeMenuEntry::Confirm;
        self.preview_head_index = self.head_index;
        self.preview_skin_index = self.skin_index;
        true
    }

    /// Moves focus among the 4 customization menu entries (`Head`, `Skin`, `Name`, `Confirm`).
    pub fn move_customize_focus(&mut self, delta: i32) -> bool {
        if self.cancelled || self.ui_state != CharacterSelectUiState::CustomizeCharacter {
            return false;
        }
        let next = ((self.customize_focus.index() as i32 + delta).rem_euclid(4)) as usize;
        self.customize_focus = CustomizeMenuEntry::from_index(next);
        true
    }

    /// Maximum valid scroll offset for a customization option list of `total_count` rows.
    pub const fn max_option_scroll_offset(&self, total_count: usize) -> usize {
        total_count.saturating_sub(CHAR_SELECT_OPTION_VISIBLE_ROWS)
    }

    /// Adjusts `option_scroll_offset` minimally so `index` is inside the visible window.
    pub fn ensure_option_visible(&mut self, index: usize, total_count: usize) {
        let max_scroll = self.max_option_scroll_offset(total_count);
        let mut scroll = self.option_scroll_offset.min(max_scroll);
        if index < scroll {
            scroll = index;
        } else if index >= scroll + CHAR_SELECT_OPTION_VISIBLE_ROWS {
            scroll = (index + 1).saturating_sub(CHAR_SELECT_OPTION_VISIBLE_ROWS);
        }
        self.option_scroll_offset = scroll.min(max_scroll);
    }

    /// Scrolls the active Head/Skin customization option picker by `delta` rows.
    /// Returns `true` when `option_scroll_offset` changed.
    pub fn scroll_option_list(&mut self, delta: i32) -> bool {
        if self.cancelled || delta == 0 {
            return false;
        }
        let len = match self.ui_state {
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                self.current_entry().map_or(0, |e| e.heads.len())
            }
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                self.current_entry().map_or(0, |e| e.skins.len())
            }
            _ => return false,
        };
        let max_scroll = self.max_option_scroll_offset(len);
        let current = self.option_scroll_offset.min(max_scroll);
        let next = if delta > 0 {
            current.saturating_add(delta as usize).min(max_scroll)
        } else {
            current.saturating_sub(delta.unsigned_abs() as usize)
        };
        let changed = next != self.option_scroll_offset;
        self.option_scroll_offset = next;
        changed
    }

    /// Cycles the active Head customization by `delta` (wrapping) and updates live preview.
    pub fn cycle_head(&mut self, delta: i32) -> bool {
        if self.cancelled {
            return false;
        }
        let Some(entry) = self.current_entry() else {
            return false;
        };
        if entry.heads.len() <= 1 {
            return false;
        }
        let total = entry.heads.len();
        let len = total as i32;
        match self.ui_state {
            CharacterSelectUiState::CustomizeCharacter => {
                self.head_index = ((self.head_index as i32 + delta).rem_euclid(len)) as usize;
                self.preview_head_index = self.head_index;
                true
            }
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                self.preview_head_index =
                    ((self.preview_head_index as i32 + delta).rem_euclid(len)) as usize;
                let preview = self.preview_head_index;
                self.ensure_option_visible(preview, total);
                true
            }
            _ => false,
        }
    }

    /// Cycles the active Skin customization by `delta` (wrapping) and updates live preview.
    pub fn cycle_skin(&mut self, delta: i32) -> bool {
        if self.cancelled {
            return false;
        }
        let Some(entry) = self.current_entry() else {
            return false;
        };
        if entry.skins.len() <= 1 {
            return false;
        }
        let total = entry.skins.len();
        let len = total as i32;
        match self.ui_state {
            CharacterSelectUiState::CustomizeCharacter => {
                self.skin_index = ((self.skin_index as i32 + delta).rem_euclid(len)) as usize;
                self.preview_skin_index = self.skin_index;
                true
            }
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                self.preview_skin_index =
                    ((self.preview_skin_index as i32 + delta).rem_euclid(len)) as usize;
                let preview = self.preview_skin_index;
                self.ensure_option_visible(preview, total);
                true
            }
            _ => false,
        }
    }

    /// Opens the scrolling customization picker for `Head` or `Skin`.
    pub fn open_customization_list(&mut self, slot: CustomizationSlot) -> bool {
        if self.cancelled || self.ui_state != CharacterSelectUiState::CustomizeCharacter {
            return false;
        }
        self.preview_head_index = self.head_index;
        self.preview_skin_index = self.skin_index;
        self.option_scroll_offset = 0;
        if let Some(entry) = self.current_entry() {
            let (idx, len) = match slot {
                CustomizationSlot::Head => (self.preview_head_index, entry.heads.len()),
                CustomizationSlot::Skin => (self.preview_skin_index, entry.skins.len()),
            };
            self.ensure_option_visible(idx, len);
        }
        self.ui_state = CharacterSelectUiState::ChooseCustomization(slot);
        true
    }

    /// Commits the currently highlighted Head/Skin inside `ChooseCustomization` and returns to
    /// `CustomizeCharacter`.
    pub fn commit_customization_list(&mut self) -> bool {
        if self.cancelled {
            return false;
        }
        match self.ui_state {
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                self.head_index = self.preview_head_index;
                self.option_scroll_offset = 0;
                self.ui_state = CharacterSelectUiState::CustomizeCharacter;
                true
            }
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                self.skin_index = self.preview_skin_index;
                self.option_scroll_offset = 0;
                self.ui_state = CharacterSelectUiState::CustomizeCharacter;
                true
            }
            _ => false,
        }
    }

    /// Appends a character to `player_name`, strictly enforcing [`MAX_CHARACTER_NAME_CHARS`] (15).
    pub fn push_name_char(&mut self, ch: char) -> bool {
        if self.cancelled
            || self.ui_state != CharacterSelectUiState::CustomizeCharacter
            || ch.is_control()
            || self.player_name.chars().count() >= MAX_CHARACTER_NAME_CHARS
        {
            return false;
        }
        self.player_name.push(ch);
        self.name_edited_by_user = true;
        true
    }

    /// Deletes the last character from `player_name`.
    pub fn backspace_name(&mut self) -> bool {
        if self.cancelled
            || self.ui_state != CharacterSelectUiState::CustomizeCharacter
            || self.player_name.is_empty()
        {
            return false;
        }
        self.player_name.pop();
        self.name_edited_by_user = true;
        true
    }

    /// Replaces `player_name` with a sanitized string capped to [`MAX_CHARACTER_NAME_CHARS`] (15).
    pub fn set_player_name(&mut self, raw: &str) {
        if self.cancelled || self.ui_state == CharacterSelectUiState::Confirmed {
            return;
        }
        self.player_name = clamp_character_name(raw);
        self.name_edited_by_user = true;
    }

    /// Confirms the selected Vault Hunter and begins `STATE_CHARACTER_CONFIRMED` -> `FadeToWhite`.
    pub fn confirm_character(&mut self) -> bool {
        if self.cancelled || self.ui_state == CharacterSelectUiState::Confirmed {
            return false;
        }
        let Some(entry) = self.current_entry().cloned() else {
            return false;
        };
        let trimmed = self.player_name.trim();
        let final_name = if trimmed.is_empty() {
            clamp_character_name(&entry.character_name)
        } else {
            clamp_character_name(trimmed)
        };
        self.player_name = final_name.clone();
        let head_name = entry
            .heads
            .get(self.head_index)
            .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
        let skin_name = entry
            .skins
            .get(self.skin_index)
            .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
        self.confirmed = Some(ConfirmedCharacterSelection {
            class: entry.class,
            head_index: self.head_index,
            skin_index: self.skin_index,
            head_name,
            skin_name,
            player_name: final_name,
        });
        self.ui_state = CharacterSelectUiState::Confirmed;
        self.fade_to_white_elapsed_sec = 0.0;
        true
    }

    /// Activates the currently focused option in the current UI state (Enter / primary click).
    pub fn accept(&mut self) -> bool {
        if self.cancelled {
            return false;
        }
        match self.ui_state {
            CharacterSelectUiState::ChooseCharacter => self.enter_customize(),
            CharacterSelectUiState::CustomizeCharacter => match self.customize_focus {
                CustomizeMenuEntry::Head => self.open_customization_list(CustomizationSlot::Head),
                CustomizeMenuEntry::Skin => self.open_customization_list(CustomizationSlot::Skin),
                CustomizeMenuEntry::Name => {
                    // Focus Name entry for typing; Enter advances to Confirm when already on Name.
                    self.customize_focus = CustomizeMenuEntry::Confirm;
                    true
                }
                CustomizeMenuEntry::Confirm => self.confirm_character(),
            },
            CharacterSelectUiState::ChooseCustomization(_) => self.commit_customization_list(),
            CharacterSelectUiState::Confirmed => false,
        }
    }

    /// Steps backward cleanly (Escape):
    /// `ChooseCustomization` -> `CustomizeCharacter` (reverting preview) -> `ChooseCharacter` ->
    /// cancelled (backing out cleanly to `Menumap`).
    pub fn back(&mut self) -> bool {
        if self.cancelled {
            return false;
        }
        match self.ui_state {
            CharacterSelectUiState::ChooseCustomization(_) => {
                self.preview_head_index = self.head_index;
                self.preview_skin_index = self.skin_index;
                self.option_scroll_offset = 0;
                self.ui_state = CharacterSelectUiState::CustomizeCharacter;
                true
            }
            CharacterSelectUiState::CustomizeCharacter => {
                self.ui_state = CharacterSelectUiState::ChooseCharacter;
                true
            }
            CharacterSelectUiState::ChooseCharacter => {
                self.cancelled = true;
                true
            }
            CharacterSelectUiState::Confirmed => false,
        }
    }

    /// Rotates the foreground 3D Vault Hunter turntable by `delta_deg` degrees.
    pub fn rotate_turntable_deg(&mut self, delta_deg: f32) {
        if !self.cancelled && delta_deg.is_finite() {
            let base = if self.turntable_yaw_offset_deg.is_finite() {
                self.turntable_yaw_offset_deg
            } else {
                0.0
            };
            self.turntable_yaw_offset_deg = (base + delta_deg).rem_euclid(360.0);
        }
    }

    /// Updates hover focus from physical viewport coordinates `cursor_px` at `viewport` resolution
    /// (`720p/1080p/1440p/4K`, ultrawide, or 4:3; `UNVERIFIED` host mouse hover).
    ///
    /// Returns `(hit_target, state_changed, standin_changed)`.
    pub fn hover_at_viewport(
        &mut self,
        cursor_px: (f64, f64),
        viewport: (u32, u32),
    ) -> (Option<CharSelectHitTarget>, bool, bool) {
        let Some((sx, sy)) = normalize_char_select_pointer(cursor_px, viewport) else {
            self.hovered_target = None;
            return (None, false, false);
        };
        let hit = hit_test_char_select(sx, sy, self);
        self.hovered_target = hit;
        let mut dirty = false;
        let mut standin_dirty = false;
        match hit {
            Some(CharSelectHitTarget::PortraitCard(idx)) => {
                if self.select_class_index(idx) {
                    dirty = true;
                    standin_dirty = true;
                }
            }
            Some(CharSelectHitTarget::CustomizeEntry(entry)) => {
                if self.ui_state == CharacterSelectUiState::CustomizeCharacter
                    && self.customize_focus != entry
                {
                    self.customize_focus = entry;
                    dirty = true;
                }
            }
            Some(CharSelectHitTarget::CustomizationOptionRow(idx)) => {
                match self.ui_state {
                    CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                        if let Some(c) = self.current_entry()
                            && idx < c.heads.len()
                            && self.preview_head_index != idx
                        {
                            self.preview_head_index = idx;
                            dirty = true;
                            standin_dirty = true;
                        }
                    }
                    CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                        if let Some(c) = self.current_entry()
                            && idx < c.skins.len()
                            && self.preview_skin_index != idx
                        {
                            self.preview_skin_index = idx;
                            dirty = true;
                            standin_dirty = true;
                        }
                    }
                    _ => {}
                }
            }
            Some(CharSelectHitTarget::TurntableViewport) | None => {}
        }
        (hit, dirty, standin_dirty)
    }

    /// Handles a primary mouse click at physical viewport coordinates `cursor_px` at `viewport`
    /// resolution (`720p/1080p/1440p/4K`, ultrawide, or 4:3; `UNVERIFIED` host mouse click).
    ///
    /// - On [`CharacterSelectUiState::ChooseCharacter`]: clicking a portrait card selects that
    ///   Vault Hunter and advances cleanly to [`CharacterSelectUiState::CustomizeCharacter`] when
    ///   already selected (or selects immediately on first click).
    /// - On [`CharacterSelectUiState::CustomizeCharacter`]: clicking `Head`/`Skin` opens its
    ///   picker, clicking `Name` focuses `Name`, and clicking `Confirm` confirms the Vault Hunter.
    /// - On [`CharacterSelectUiState::ChooseCustomization`]: clicking an option row selects &
    ///   commits it cleanly.
    ///
    /// Returns `(hit_target, state_changed, standin_changed)`.
    pub fn click_at_viewport(
        &mut self,
        cursor_px: (f64, f64),
        viewport: (u32, u32),
    ) -> (Option<CharSelectHitTarget>, bool, bool) {
        let Some((sx, sy)) = normalize_char_select_pointer(cursor_px, viewport) else {
            return (None, false, false);
        };
        let hit = hit_test_char_select(sx, sy, self);
        self.hovered_target = hit;
        match hit {
            Some(CharSelectHitTarget::PortraitCard(idx)) => {
                if self.selected_class_index == idx {
                    let entered = self.enter_customize();
                    (hit, entered, false)
                } else {
                    let changed = self.select_class_index(idx);
                    (hit, changed, changed)
                }
            }
            Some(CharSelectHitTarget::CustomizeEntry(entry)) => {
                if self.ui_state != CharacterSelectUiState::CustomizeCharacter {
                    return (hit, false, false);
                }
                self.customize_focus = entry;
                match entry {
                    CustomizeMenuEntry::Name => (hit, true, false),
                    CustomizeMenuEntry::Head => {
                        let ok = self.open_customization_list(CustomizationSlot::Head);
                        (hit, ok, false)
                    }
                    CustomizeMenuEntry::Skin => {
                        let ok = self.open_customization_list(CustomizationSlot::Skin);
                        (hit, ok, false)
                    }
                    CustomizeMenuEntry::Confirm => {
                        let ok = self.confirm_character();
                        (hit, ok, false)
                    }
                }
            }
            Some(CharSelectHitTarget::CustomizationOptionRow(idx)) => match self.ui_state {
                CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                    if let Some(c) = self.current_entry()
                        && idx < c.heads.len()
                    {
                        self.preview_head_index = idx;
                        let committed = self.commit_customization_list();
                        (hit, committed, committed)
                    } else {
                        (hit, false, false)
                    }
                }
                CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                    if let Some(c) = self.current_entry()
                        && idx < c.skins.len()
                    {
                        self.preview_skin_index = idx;
                        let committed = self.commit_customization_list();
                        (hit, committed, committed)
                    } else {
                        (hit, false, false)
                    }
                }
                _ => (hit, false, false),
            },
            Some(CharSelectHitTarget::TurntableViewport) | None => (hit, false, false),
        }
    }

    fn sanitized_fade_duration_sec(&self) -> f32 {
        if self.fade_to_white_duration_sec.is_finite() {
            self.fade_to_white_duration_sec.clamp(0.0, 10.0)
        } else {
            CHARACTER_SELECT_FADE_TO_WHITE_SEC
        }
    }

    /// Advances the `FadeToWhite` timer in `STATE_CHARACTER_CONFIRMED` and returns the current
    /// fade-to-white alpha (`0.0..=1.0`, smoothstep).
    pub fn advance_fade_to_white(&mut self, dt_sec: f32) -> f32 {
        if self.ui_state != CharacterSelectUiState::Confirmed {
            return 0.0;
        }
        if !self.fade_to_white_elapsed_sec.is_finite() || self.fade_to_white_elapsed_sec < 0.0 {
            self.fade_to_white_elapsed_sec = 0.0;
        }
        if dt_sec.is_finite() && dt_sec > 0.0 {
            self.fade_to_white_elapsed_sec += dt_sec.min(MAX_DT_SEC);
        }
        self.fade_to_white_alpha()
    }

    /// Current `FadeToWhite` overlay opacity (`0.0` before confirm, ramping smoothly to `1.0`).
    pub fn fade_to_white_alpha(&self) -> f32 {
        if self.ui_state != CharacterSelectUiState::Confirmed {
            return 0.0;
        }
        let dur = self.sanitized_fade_duration_sec();
        if dur <= 1e-4 {
            return 1.0;
        }
        let elapsed = if self.fade_to_white_elapsed_sec.is_finite() {
            self.fade_to_white_elapsed_sec.max(0.0)
        } else {
            dur
        };
        let t = (elapsed / dur).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }

    /// True when the user backed out of `STATE_CHOOSE_CHARACTER` via `Escape`.
    pub const fn is_cancelled(&self) -> bool {
        self.cancelled
    }

    /// True once `STATE_CHARACTER_CONFIRMED` has finished `FadeToWhite`, or once the user backed
    /// out via `Escape` (`cancelled == true`).
    pub fn is_complete(&self) -> bool {
        let dur = self.sanitized_fade_duration_sec();
        let elapsed = if self.fade_to_white_elapsed_sec.is_finite() {
            self.fade_to_white_elapsed_sec.max(0.0)
        } else {
            dur
        };
        self.cancelled
            || (self.ui_state == CharacterSelectUiState::Confirmed && elapsed >= dur)
    }

    /// Returns the confirmed character selection (present once confirmed and not cancelled).
    pub fn confirmed_selection(&self) -> Option<&ConfirmedCharacterSelection> {
        (!self.cancelled).then_some(self.confirmed.as_ref()).flatten()
    }
}

/// Strips control characters and caps a player name to [`MAX_CHARACTER_NAME_CHARS`] (15 chars).
pub fn clamp_character_name(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .take(MAX_CHARACTER_NAME_CHARS)
        .collect()
}

// ------------------------------------------------------------------------------------------------
// Foreground 3D Vault Hunter (`CharacterSelectCameraActor_0` + `PlayerStandIn_0`)
// ------------------------------------------------------------------------------------------------

/// Request sent to the background stand-in loader worker.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StandInLoadRequest {
    generation: u64,
    class: VaultHunterClass,
    head_package: Option<PathBuf>,
    skin_package: Option<PathBuf>,
}

/// CPU-decoded Vault Hunter 3rd-person body + optional customized head + optional customized skin
/// paint ready for instant GPU upload on the render thread.
pub struct PreparedStandInMesh {
    generation: u64,
    pub class: VaultHunterClass,
    pub podium: LoadedVaultHunterPodiumMesh,
}

fn find_first_skeletal_mesh_export(pkg: &Package) -> Option<i32> {
    let limit = pkg.exports.len().min(MAX_SCAN_EXPORTS);
    for idx in 1..=limit {
        let Ok(exp) = i32::try_from(idx) else { break };
        if export_class_leaf(pkg, exp).as_deref() == Some("SkeletalMesh") {
            return Some(exp);
        }
    }
    None
}

fn find_first_texture_matching(pkg: &Package, needles: &[&str]) -> Option<i32> {
    let limit = pkg.exports.len().min(MAX_SCAN_EXPORTS);
    for &needle in needles {
        for idx in 1..=limit {
            let Ok(exp) = i32::try_from(idx) else { break };
            if export_class_leaf(pkg, exp).as_deref() != Some("Texture2D") {
                continue;
            }
            if pkg
                .path_of(exp)
                .is_ok_and(|p| p.to_ascii_lowercase().contains(needle))
            {
                return Some(exp);
            }
        }
    }
    None
}

const MAX_DECOMPRESSED_SKIN_BYTES: usize = 512 * 1024 * 1024;

/// Applies `Master_Player` 3-zone paint parameters onto a [`GpuTexture`] diffuse map.
///
/// Decompresses `GpuTexture::Compressed` (BC1/BC3) mips into RGBA8 via
/// [`ow_assets::texture::CompressedTextureAsset::to_rgba`] before running
/// [`composite_player_skin_paint`], fixing the silent NO-OP when installed BL2 textures decode as
/// block-compressed textures. Returns `true` when painting ran; leaves `diffuse` unchanged and
/// returns `false` on missing, empty, zero-size, or malformed payloads (zero panics).
pub fn apply_skin_paint_to_gpu_texture(
    diffuse: &mut Option<GpuTexture>,
    mask: &TextureAsset,
    paint_params: &PlayerSkinPaintParams,
) -> bool {
    match diffuse.as_mut() {
        None => false,
        Some(GpuTexture::Rgba(tex)) => {
            if tex.mips.is_empty() {
                return false;
            }
            composite_player_skin_paint(tex, mask, paint_params);
            true
        }
        Some(GpuTexture::Compressed(compressed)) => {
            if compressed.mips.is_empty() {
                return false;
            }
            let mut total_decoded = 0usize;
            for mip in &compressed.mips {
                if mip.width == 0 || mip.height == 0 {
                    return false;
                }
                let Ok(expected) = compressed.format.expected_bytes(mip.width, mip.height) else {
                    return false;
                };
                if mip.data.len() != expected {
                    return false;
                }
                let Some(rgba_bytes) = (mip.width as usize)
                    .checked_mul(mip.height as usize)
                    .and_then(|px| px.checked_mul(4))
                else {
                    return false;
                };
                if rgba_bytes > MAX_DECOMPRESSED_SKIN_BYTES
                    || total_decoded > MAX_DECOMPRESSED_SKIN_BYTES - rgba_bytes
                {
                    return false;
                }
                total_decoded += rgba_bytes;
            }
            let Ok(mut rgba_asset) = compressed.clone().to_rgba() else {
                return false;
            };
            composite_player_skin_paint(&mut rgba_asset, mask, paint_params);
            *diffuse = Some(GpuTexture::Rgba(rgba_asset));
            true
        }
        Some(_) => false,
    }
}

fn apply_skin_package_to_gpu_texture(
    diffuse: &mut Option<GpuTexture>,
    skin_pkg: &Package,
    part_hint: &str,
    cooked: &Path,
) {
    let Some(mati) = extract_skin_mati_from_package(skin_pkg, part_hint) else {
        return;
    };
    let mask_tex: Option<TextureAsset> = mati
        .masks_path
        .as_deref()
        .and_then(|wanted| {
            let leaf = wanted.rsplit('.').next().unwrap_or(wanted).to_ascii_lowercase();
            find_first_texture_matching(skin_pkg, &[&leaf])
        })
        .or_else(|| find_first_texture_matching(skin_pkg, &["msk", "mask"]))
        .and_then(|exp| {
            read_texture(skin_pkg, exp, SKELETAL_MESH_PROPERTY_OFFSET, &NoArrayTypes, cooked).ok()
        });

    let Some(mask) = mask_tex else {
        return;
    };
    let _ = apply_skin_paint_to_gpu_texture(diffuse, &mask, &mati.paint_params);
}

/// Loads a Vault Hunter 3D stand-in mesh with optional Head mesh override and Skin `Master_Player`
/// paint override (cancellable between package loads).
pub fn prepare_standin_mesh_cancellable(
    install_root: &Path,
    class: VaultHunterClass,
    head_package: Option<&Path>,
    skin_package: Option<&Path>,
    cancel: &AtomicBool,
) -> Result<PreparedStandInMesh, String> {
    if cancel.load(Ordering::Acquire) {
        return Err("stand-in load cancelled".to_string());
    }
    let vh_id = class_to_vault_hunter_id(class);
    let mut podium = load_vault_hunter_podium_mesh(install_root, vh_id)?;
    if cancel.load(Ordering::Acquire) {
        return Err("stand-in load cancelled".to_string());
    }

    let cooked = resolve_cooked_dir(install_root).unwrap_or_else(|| install_root.to_path_buf());

    // Optional non-default Head package swap (live head preview in CustomizeCharacter!).
    if let Some(head_path) = head_package
        && head_path.is_file()
        && let Ok(head_pkg) = Package::load(head_path)
        && let Some(exp) = find_first_skeletal_mesh_export(&head_pkg)
        && let Ok(custom_head) = lod0_to_skeletal_mesh(&head_pkg, exp)
    {
        if let Some(dif_exp) = find_first_texture_matching(&head_pkg, &["dif", "head"])
            && let Ok(tex) = read_texture_for_gpu(
                &head_pkg,
                dif_exp,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &NoArrayTypes,
                &cooked,
            )
        {
            podium.head_diffuse = Some(tex);
        }
        if let Some(nrm_exp) = find_first_texture_matching(&head_pkg, &["nrm", "norm"])
            && let Ok(tex) = read_texture_for_gpu(
                &head_pkg,
                nrm_exp,
                SKELETAL_MESH_PROPERTY_OFFSET,
                &NoArrayTypes,
                &cooked,
            )
        {
            podium.head_normal = Some(tex);
        }
        podium.head_to_body_bone_map =
            ow_assets::skeletal_lods::build_master_pose_bone_map(&podium.body_mesh.mesh, &custom_head.mesh);
        podium.head_mesh = Some(custom_head);
    }

    if cancel.load(Ordering::Acquire) {
        return Err("stand-in load cancelled".to_string());
    }

    // Optional non-default Skin package repaint (`Master_Player` 3-zone paint params).
    if let Some(skin_path) = skin_package
        && skin_path.is_file()
        && let Ok(skin_pkg) = Package::load(skin_path)
    {
        apply_skin_package_to_gpu_texture(&mut podium.body_diffuse, &skin_pkg, "body", &cooked);
        apply_skin_package_to_gpu_texture(&mut podium.head_diffuse, &skin_pkg, "head", &cooked);
    }

    Ok(PreparedStandInMesh {
        generation: 0,
        class,
        podium,
    })
}

fn build_standin_material_specs(
    native: &NativeSkeletalMesh,
    diffuse: Option<&GpuTexture>,
    normal: Option<&GpuTexture>,
    fallback_color: [f32; 3],
) -> Vec<SkinnedMaterialSpec> {
    let max_sec = native
        .mesh
        .sections
        .iter()
        .map(|s| usize::from(s.material) + 1)
        .max()
        .unwrap_or(1);
    let slot_count = native.mesh.materials.len().max(max_sec).max(1);
    let mut specs = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        let mut spec = SkinnedMaterialSpec::flat(fallback_color);
        spec.gpu_diffuse = diffuse.cloned();
        spec.gpu_normal = normal.cloned();
        spec.ink_strength = DEFAULT_SKINNED_INK_STRENGTH;
        spec.specular_intensity = DEFAULT_SKINNED_SPECULAR_INTENSITY;
        spec.specular_power = DEFAULT_SKINNED_SPECULAR_POWER;
        specs.push(spec);
    }
    specs
}

fn deg_to_ru(deg: f64) -> i32 {
    trunc_i32_f64(deg * (65536.0 / 360.0) + if deg >= 0.0 { 0.5 } else { -0.5 })
}

/// Converts horizontal FOV (degrees) and viewport aspect ratio to vertical FOV (degrees).
fn horizontal_to_vertical_fov_deg(hfov_deg: f32, aspect: f32) -> f32 {
    let safe_hfov = if hfov_deg.is_finite() {
        hfov_deg.clamp(30.0, 120.0)
    } else {
        CHARACTER_SELECT_CAMERA_FOV_DEG
    };
    let safe_aspect = if aspect.is_finite() && aspect > 0.0 {
        aspect.max(0.25)
    } else {
        16.0 / 9.0
    };
    let hfov_rad = f64::from(safe_hfov).to_radians();
    let half_tan_x = tan_f64(hfov_rad * 0.5).max(0.05);
    let half_tan_y = (half_tan_x / f64::from(safe_aspect)).max(0.05);
    (2.0 * atan_f64(half_tan_y).to_degrees()).clamp(20.0, 110.0) as f32
}

struct UploadedStandInGpu {
    _class: VaultHunterClass,
    body_skeleton: Skeleton,
    body_gpu: SkinnedMesh,
    body_palette: Vec<Mat4>,
    head: Option<(Skeleton, Vec<Mat4>, SkinnedMesh, Vec<Option<usize>>)>,
    idle_clip: Option<ow_assets::animation::BoundClip>,
}

impl UploadedStandInGpu {
    fn from_prepared(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        shared: Arc<SkinnedSharedPipelines>,
        prepared: PreparedStandInMesh,
    ) -> Result<Self, String> {
        let podium = prepared.podium;
        let body_skeleton = Skeleton::new(&podium.body_mesh.mesh)
            .map_err(|e| format!("building {:?} body skeleton: {e}", prepared.class))?;
        let body_normals = bind_normals(&podium.body_mesh.mesh);
        let body_specs = build_standin_material_specs(
            &podium.body_mesh,
            podium.body_diffuse.as_ref(),
            podium.body_normal.as_ref(),
            SKIN_COLOR,
        );
        let body_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
            device,
            queue,
            Arc::clone(&shared),
            &podium.body_mesh.mesh,
            Some(&body_normals),
            &body_specs,
            Some(STANDIN_TEXTURE_MIP_CAP),
        )
        .map_err(|e| format!("uploading {:?} body mesh: {e}", prepared.class))?;

        let idle_clip = podium.idle_clip;
        let body_pose = if let Some(ref clip) = idle_clip {
            body_skeleton
                .sample(clip, 0.0, Wrap::Loop)
                .unwrap_or_else(|_| body_skeleton.bind_pose())
        } else {
            body_skeleton.bind_pose()
        };
        let body_palette: Vec<Mat4> = skin_matrices(&body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();

        let head = podium.head_mesh.and_then(|head_native| {
            let head_skel = Skeleton::new(&head_native.mesh).ok()?;
            let head_normals = bind_normals(&head_native.mesh);
            let head_specs = build_standin_material_specs(
                &head_native,
                podium.head_diffuse.as_ref().or(podium.body_diffuse.as_ref()),
                podium.head_normal.as_ref().or(podium.body_normal.as_ref()),
                SKIN_COLOR,
            );
            let head_gpu = SkinnedMesh::new_with_shared_pipelines_and_mip_cap(
                device,
                queue,
                shared,
                &head_native.mesh,
                Some(&head_normals),
                &head_specs,
                Some(STANDIN_TEXTURE_MIP_CAP),
            )
            .ok()?;
            let bone_map =
                crate::inventory_scene::build_master_pose_map(&body_skeleton, &head_skel);
            let head_pose =
                crate::inventory_scene::evaluate_master_pose(&head_skel, &bone_map, &body_pose);
            let head_palette: Vec<Mat4> = skin_matrices(&head_skel, &head_pose)
                .iter()
                .map(Affine::to_engine)
                .collect();
            Some((head_skel, head_palette, head_gpu, bone_map))
        });

        Ok(Self {
            _class: prepared.class,
            body_skeleton,
            body_gpu,
            body_palette,
            head,
            idle_clip,
        })
    }

    fn update_animation(&mut self, elapsed_sec: f64) {
        let Some(ref clip) = self.idle_clip else {
            return;
        };
        let t = if elapsed_sec.is_finite() && elapsed_sec >= 0.0 {
            elapsed_sec
        } else {
            0.0
        };
        let Ok(body_pose) = self.body_skeleton.sample(clip, t, Wrap::Loop) else {
            return;
        };
        self.body_palette = skin_matrices(&self.body_skeleton, &body_pose)
            .iter()
            .map(Affine::to_engine)
            .collect();
        if let Some((ref head_skel, ref mut head_palette, _, ref bone_map)) = self.head {
            let head_pose =
                crate::inventory_scene::evaluate_master_pose(head_skel, bone_map, &body_pose);
            *head_palette = skin_matrices(head_skel, &head_pose)
                .iter()
                .map(Affine::to_engine)
                .collect();
        }
    }
}

/// Dedicated offscreen 3D Vault Hunter renderer + comic ink + `FadeToWhite` compositor.
struct ForegroundVaultHunterPass {
    shared_skinned: Arc<SkinnedSharedPipelines>,
    standin: Option<UploadedStandInGpu>,
    _color_tex: wgpu::Texture,
    color_view: wgpu::TextureView,
    _depth_tex: wgpu::Texture,
    depth_view: wgpu::TextureView,
    composite_pipeline: wgpu::RenderPipeline,
    composite_bind_group: wgpu::BindGroup,
    composite_uniforms: wgpu::Buffer,
    srgb_target: bool,
    // Async cancellable+joined worker for zero-stall class/head/skin swaps.
    worker_cancel: Arc<AtomicBool>,
    worker_tx: Option<mpsc::Sender<StandInLoadRequest>>,
    worker_rx: Option<mpsc::Receiver<Result<PreparedStandInMesh, String>>>,
    worker_handle: Option<std::thread::JoinHandle<()>>,
    next_generation: u64,
    active_generation: u64,
}

impl ForegroundVaultHunterPass {
    fn new(device: &wgpu::Device, target_format: wgpu::TextureFormat, install_root: PathBuf) -> Self {
        let shared_skinned = Arc::new(SkinnedSharedPipelines::new(
            device,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ));
        let extent = wgpu::Extent3d {
            width: FOREGROUND_3D_W,
            height: FOREGROUND_3D_H,
            depth_or_array_layers: 1,
        };
        let color_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("char select 3d standin color"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let color_view = color_tex.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("char select 3d standin depth"),
            size: extent,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let depth_view = depth_tex.create_view(&wgpu::TextureViewDescriptor::default());

        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("char select foreground 3d + fade to white shader"),
            source: wgpu::ShaderSource::Wgsl(FOREGROUND_COMPOSITE_SHADER.into()),
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("char select composite bgl"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(COMPOSITE_UNIFORMS_BYTES),
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("char select composite pipeline layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let composite_pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("char select composite pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: target_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache: None,
        });
        let composite_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("char select composite uniforms"),
            size: COMPOSITE_UNIFORMS_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("char select linear sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let composite_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("char select composite bind group"),
            layout: &bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: composite_uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&color_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
            ],
        });

        // Spawn single cancellable background worker thread (AGENTS.md Rule 10).
        let worker_cancel = Arc::new(AtomicBool::new(false));
        let (req_tx, req_rx) = mpsc::channel::<StandInLoadRequest>();
        let (res_tx, res_rx) = mpsc::channel::<Result<PreparedStandInMesh, String>>();
        let cancel_clone = Arc::clone(&worker_cancel);
        let worker_handle = std::thread::Builder::new()
            .name("ow-charselect-standin".to_string())
            .spawn(move || {
                while !cancel_clone.load(Ordering::Acquire) {
                    let Ok(mut req) = req_rx.recv() else {
                        break;
                    };
                    // Coalesce queued rapid class/head/skin clicks so only the latest request loads.
                    while let Ok(newer) = req_rx.try_recv() {
                        req = newer;
                    }
                    if cancel_clone.load(Ordering::Acquire) {
                        break;
                    }
                    let res = prepare_standin_mesh_cancellable(
                        &install_root,
                        req.class,
                        req.head_package.as_deref(),
                        req.skin_package.as_deref(),
                        &cancel_clone,
                    )
                    .map(|mut p| {
                        p.generation = req.generation;
                        p
                    });
                    if cancel_clone.load(Ordering::Acquire) {
                        break;
                    }
                    if res_tx.send(res).is_err() {
                        break;
                    }
                }
            })
            .ok();

        Self {
            shared_skinned,
            standin: None,
            _color_tex: color_tex,
            color_view,
            _depth_tex: depth_tex,
            depth_view,
            composite_pipeline,
            composite_bind_group,
            composite_uniforms,
            srgb_target: target_format.is_srgb(),
            worker_cancel,
            worker_tx: worker_handle.as_ref().map(|_| req_tx),
            worker_rx: worker_handle.as_ref().map(|_| res_rx),
            worker_handle,
            next_generation: 1,
            active_generation: 0,
        }
    }

    fn request_standin_async(
        &mut self,
        class: VaultHunterClass,
        head_package: Option<PathBuf>,
        skin_package: Option<PathBuf>,
    ) {
        let generation = self.next_generation;
        self.next_generation = self.next_generation.saturating_add(1);
        if let Some(ref tx) = self.worker_tx {
            let _ = tx.send(StandInLoadRequest {
                generation,
                class,
                head_package,
                skin_package,
            });
        }
    }

    fn upload_prepared(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        prepared: PreparedStandInMesh,
    ) -> Result<(), String> {
        let generation = prepared.generation;
        let uploaded = UploadedStandInGpu::from_prepared(
            device,
            queue,
            Arc::clone(&self.shared_skinned),
            prepared,
        )?;
        self.standin = Some(uploaded);
        self.active_generation = generation;
        Ok(())
    }

    fn poll_async(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> bool {
        let Some(ref rx) = self.worker_rx else {
            return false;
        };
        let mut latest: Option<PreparedStandInMesh> = None;
        loop {
            match rx.try_recv() {
                Ok(Ok(prepared)) => {
                    if prepared.generation >= self.active_generation {
                        latest = Some(prepared);
                    }
                }
                Ok(Err(err)) => {
                    eprintln!("char_select_movie: stand-in load skipped: {err}");
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }
        if let Some(prepared) = latest {
            if let Err(err) = self.upload_prepared(device, queue, prepared) {
                eprintln!("char_select_movie: failed uploading 3D Vault Hunter: {err}");
                return false;
            }
            return true;
        }
        false
    }

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        viewport_size: (u32, u32),
        elapsed_sec: f64,
        turntable_yaw_offset_deg: f32,
        fade_to_white: f32,
    ) {
        self.poll_async(device, queue);

        let has_char = self.standin.is_some();
        if let Some(ref mut standin) = self.standin {
            standin.update_animation(elapsed_sec);

            // Frame with exact `Glacial_P.upk` `CharacterSelectCameraActor_0` looking at
            // `PlayerStandIn_0` (`~106 uu` in front, right-hand showcase region clear of the
            // left Character Info Panel).
            let cam_eye = CHARACTER_SELECT_CAMERA_LOCATION;
            let cam_rot = frame::normalize(Rotator::new(
                CHARACTER_SELECT_CAMERA_PITCH_RU,
                CHARACTER_SELECT_CAMERA_YAW_RU,
                0,
            ));
            let [cam_fwd, cam_right, cam_up] = rotator_axes(cam_rot);

            let standin_feet = [
                PLAYER_STANDIN_0_LOCATION[0],
                PLAYER_STANDIN_0_LOCATION[1],
                PLAYER_STANDIN_0_LOCATION[2] - STANDIN_MESH_OFFSET_Z_UU,
            ];
            let standin_yaw_ru = PLAYER_STANDIN_0_YAW_RU
                .wrapping_add(deg_to_ru(f64::from(turntable_yaw_offset_deg)));
            let placement = Placement::new(
                standin_feet,
                frame::normalize(Rotator::new(0, standin_yaw_ru, 0)),
                1.0,
                [1.0, 1.0, 1.0],
            )
            .affine()
            .unwrap_or(Affine::IDENTITY);
            let world_mat = placement.to_engine();

            let aspect = (FOREGROUND_3D_W as f32) / (FOREGROUND_3D_H as f32);
            let vfov_deg = horizontal_to_vertical_fov_deg(CHARACTER_SELECT_CAMERA_FOV_DEG, aspect);
            if let (Some(proj), Some(view)) = (
                perspective_reverse_z_infinite(vfov_deg, aspect, 8.0),
                view_matrix(cam_eye, cam_rot),
            ) {
                let view_proj = proj.mul(&view);

                // Studio key + cool Windshear Waste rim light (`Glacial_Light.upk` point light
                // approximation + crisp foreground hero readability; **UNVERIFIED**).
                let key_dir = [
                    (-cam_fwd[0] * 0.72 + cam_right[0] * 0.42 + cam_up[0] * 0.55) as f32,
                    (-cam_fwd[1] * 0.72 + cam_right[1] * 0.42 + cam_up[1] * 0.55) as f32,
                    (-cam_fwd[2] * 0.72 + cam_right[2] * 0.42 + cam_up[2] * 0.55) as f32,
                ];
                let lighting = Lighting {
                    sun_direction: key_dir,
                    sun: [1.15, 1.12, 1.10],
                    sky_upper: [0.34, 0.46, 0.64],
                    sky_lower: [0.16, 0.22, 0.30],
                    exposure: 1.0,
                    ..Lighting::viewer()
                };

                // Point key light near `CharacterSelectCameraActor_0` + cool glacier rim behind
                // `PlayerStandIn_0` (`UNVERIFIED` host lighting calibration tuned to avoid
                // overblowing Maya's face and chest under stacked directional + point keys).
                let point_key_pos = [
                    cam_eye[0] + (cam_right[0] * 45.0 + cam_up[0] * 48.0) as f32,
                    cam_eye[1] + (cam_right[1] * 45.0 + cam_up[1] * 48.0) as f32,
                    cam_eye[2] + (cam_right[2] * 45.0 + cam_up[2] * 48.0) as f32,
                ];
                let rim_pos = [
                    PLAYER_STANDIN_0_LOCATION[0]
                        + (cam_fwd[0] * 78.0 - cam_right[0] * 62.0 + cam_up[0] * 55.0) as f32,
                    PLAYER_STANDIN_0_LOCATION[1]
                        + (cam_fwd[1] * 78.0 - cam_right[1] * 62.0 + cam_up[1] * 55.0) as f32,
                    PLAYER_STANDIN_0_LOCATION[2]
                        + (cam_fwd[2] * 78.0 - cam_right[2] * 62.0 + cam_up[2] * 55.0) as f32,
                ];
                let lights = [
                    DynamicLight {
                        path: "Glacial_Light.CharSelectKey".to_string(),
                        level: "Glacial_Light".to_string(),
                        kind: DynamicLightKind::Point,
                        position: point_key_pos,
                        direction: [0.0, 0.0, -1.0],
                        color: [1.0, 0.95, 0.88],
                        brightness: 1.65,
                        radius: 640.0,
                        falloff_exponent: 1.8,
                        inner_cone_deg: 0.0,
                        outer_cone_deg: 44.0,
                        is_static_baked: false,
                    },
                    DynamicLight {
                        path: "Glacial_Light.CharSelectIceRim".to_string(),
                        level: "Glacial_Light".to_string(),
                        kind: DynamicLightKind::Point,
                        position: rim_pos,
                        direction: [0.0, 0.0, -1.0],
                        color: [0.48, 0.78, 1.0],
                        brightness: 2.2,
                        radius: 520.0,
                        falloff_exponent: 1.6,
                        inner_cone_deg: 0.0,
                        outer_cone_deg: 44.0,
                        is_static_baked: false,
                    },
                ];
                let _ = standin.body_gpu.set_dynamic_lights(queue, &lights, 2);

                let _ = standin
                    .body_gpu
                    .skin(queue, encoder, &standin.body_palette, &world_mat);
                standin.body_gpu.set_view(queue, &view_proj, &lighting);

                if let Some((_, ref head_palette, ref head_gpu, _)) = standin.head {
                    let _ = head_gpu.skin(queue, encoder, head_palette, &world_mat);
                    head_gpu.set_view(queue, &view_proj, &lighting);
                }

                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("char select foreground 3d vault hunter pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &self.color_view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &self.depth_view,
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                standin.body_gpu.draw_in(&mut pass);
                if let Some((_, _, ref head_gpu, _)) = standin.head {
                    head_gpu.draw_in(&mut pass);
                }
            }
        }

        // Composite 3D foreground Vault Hunter (with comic ink outline) into the exact 16:9
        // `ShowAll` letterbox/pillarbox stage rect + full-swapchain `FadeToWhite` overlay!
        let stage_uv_rect = show_all_stage_uv_rect(
            viewport_size,
            (FOREGROUND_3D_W as f32, FOREGROUND_3D_H as f32),
        );
        let safe_fade = if fade_to_white.is_finite() {
            fade_to_white.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let uniforms: [[f32; 4]; 3] = [
            [
                FOREGROUND_3D_W as f32,
                FOREGROUND_3D_H as f32,
                if has_char { 1.0 } else { 0.0 },
                safe_fade,
            ],
            [if self.srgb_target { 1.0 } else { 0.0 }, 1.0, 0.0, 0.0],
            stage_uv_rect,
        ];
        let mut raw = [0u8; COMPOSITE_UNIFORMS_BYTES as usize];
        for (i, row) in uniforms.iter().enumerate() {
            for (j, val) in row.iter().enumerate() {
                let off = (i * 4 + j) * 4;
                raw[off..off + 4].copy_from_slice(&val.to_le_bytes());
            }
        }
        queue.write_buffer(&self.composite_uniforms, 0, &raw);

        let mut comp_pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("char select foreground 3d + fade to white composite"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        comp_pass.set_pipeline(&self.composite_pipeline);
        comp_pass.set_bind_group(0, &self.composite_bind_group, &[]);
        comp_pass.draw(0..3, 0..1);
    }

    fn shutdown_worker(&mut self) {
        self.worker_cancel.store(true, Ordering::Release);
        self.worker_tx = None;
        self.worker_rx = None;
        if let Some(handle) = self.worker_handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for ForegroundVaultHunterPass {
    fn drop(&mut self) {
        self.shutdown_worker();
    }
}

// ------------------------------------------------------------------------------------------------
// Interactive `CharacterSelectStage` (Real SWF + Foreground 3D Vault Hunter + Wwise Audio)
// ------------------------------------------------------------------------------------------------

/// Live interactive GPU stage driving Borderlands 2's cooked
/// `UI_CharacterSelectRedux.CharacterSelectRedux` SWF + foreground 3D Vault Hunter (`PlayerStandIn_0`
/// + `CharacterSelectCameraActor_0`) + `FadeToWhite` transition + Wwise music loop hook.
pub struct CharacterSelectStage {
    player: RuffleMoviePlayer,
    movie: MovieHandle,
    compositor: UiCompositor,
    foreground_3d: ForegroundVaultHunterPass,
    state: CharacterSelectState,
    install_root: PathBuf,
    render_size: (u32, u32),
    clip_path: String,
    customize_menu_path: String,
    customize_list_path: String,
    elapsed_sec: f64,
    dragging_turntable: bool,
    last_cursor_x: Option<f64>,
    last_cursor_pos: Option<(f64, f64)>,
    audio_loop_active: bool,
    audio_engine: Option<Arc<Mutex<AudioEngine>>>,
    external_images_found: usize,
    fonts_inlined: usize,
    last_synced_standin: Option<(VaultHunterClass, Option<PathBuf>, Option<PathBuf>)>,
}

impl CharacterSelectStage {
    /// Initializes [`CharacterSelectStage`] from an already-converted [`CharacterSelectSwfBundle`]
    /// reusing the live `Gpu`'s `instance`, `adapter`, `device`, and `queue` (NEVER allocates a
    /// second `wgpu::Instance` or `Adapter`).
    #[allow(clippy::too_many_arguments)]
    pub fn from_bundle_with_wgpu(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        install_root: PathBuf,
        bundle: &CharacterSelectSwfBundle,
        viewport_size: (u32, u32),
    ) -> Result<Self, String> {
        let size = (viewport_size.0.max(1), viewport_size.1.max(1));
        let mut player = RuffleMoviePlayer::new_wgpu(
            instance,
            adapter,
            device.clone(),
            queue.clone(),
            size,
        )
        .map_err(|e| format!("RuffleMoviePlayer::new_wgpu for CharacterSelectRedux: {e}"))?;

        let desc = MovieDescriptor::new(
            "UI_CharacterSelectRedux/CharacterSelectRedux.swf",
            bundle.movie_swf.clone(),
        );
        let movie = player
            .load_with_virtual_assets(&desc, bundle.virtual_assets.clone())
            .map_err(|e| format!("loading UI_CharacterSelectRedux/CharacterSelectRedux.swf: {e}"))?;
        let _ = player.set_scale_mode(movie, UiScaleMode::ShowAll);

        // Pre-warm movie until `extCharacterSelectOnLoad` fires (or 24 frames).
        let mut clip_path = "characterSelect".to_string();
        let mut customize_menu_path = "characterSelect.p1CustomizationMenu".to_string();
        let mut customize_list_path = "characterSelect.p1CustomizationList".to_string();
        let mut saw_on_load = false;

        for _ in 0..24 {
            if let Ok(cbs) = player.drain_callbacks(movie) {
                for cb in cbs {
                    if let MovieCallback::ExternalInterface { method, args } = cb
                        && method.eq_ignore_ascii_case("extCharacterSelectOnLoad")
                    {
                        if let Some(AsValue::String(s)) = args.first()
                            && !s.is_empty()
                        {
                            clip_path = normalize_as_target_path(s);
                        }
                        if let Some(AsValue::String(s)) = args.get(1)
                            && !s.is_empty()
                        {
                            customize_menu_path = normalize_as_target_path(s);
                        }
                        if let Some(AsValue::String(s)) = args.get(3)
                            && !s.is_empty()
                        {
                            customize_list_path = normalize_as_target_path(s);
                        }
                        saw_on_load = true;
                    }
                }
            }
            if saw_on_load {
                break;
            }
            let _ = player.advance(movie, 1.0 / 30.0);
        }

        let state = CharacterSelectState::new(bundle.characters.clone(), bundle.captions.clone());
        let compositor = UiCompositor::new(device, format);
        let foreground_3d = ForegroundVaultHunterPass::new(device, format, install_root.clone());

        let mut stage = Self {
            player,
            movie,
            compositor,
            foreground_3d,
            state,
            install_root,
            render_size: size,
            clip_path,
            customize_menu_path,
            customize_list_path,
            elapsed_sec: 0.0,
            dragging_turntable: false,
            last_cursor_x: None,
            last_cursor_pos: None,
            audio_loop_active: false,
            audio_engine: None,
            external_images_found: bundle.external_images_found,
            fonts_inlined: bundle.fonts_inlined,
            last_synced_standin: None,
        };

        stage.initialize_swf_character_grid();
        stage.sync_swf_from_state();
        stage.request_current_standin_async();
        Ok(stage)
    }

    /// Attaches an optional [`AudioEngine`] and starts
    /// `Ake_UI.UI_Title_Screen.Ak_Play_UI_Character_Select_Screen_Loop` (gracefully silent if the
    /// Wwise event is absent).
    pub fn attach_audio_engine(&mut self, audio: Arc<Mutex<AudioEngine>>) {
        self.audio_engine = Some(audio);
        self.start_music_loop();
    }

    /// Starts the character-select Wwise music loop if an audio engine is attached.
    pub fn start_music_loop(&mut self) {
        if self.audio_loop_active {
            return;
        }
        if let Some(ref audio) = self.audio_engine
            && let Ok(mut guard) = audio.lock()
        {
            let started = guard.play_looping_event(
                CHARACTER_SELECT_MUSIC_LOOP_TAG,
                CHARACTER_SELECT_MUSIC_LOOP_EVENT,
                0.75,
            ) || guard.play_looping_event(
                CHARACTER_SELECT_MUSIC_LOOP_TAG,
                CHARACTER_SELECT_MUSIC_LOOP_LEAF,
                0.75,
            );
            self.audio_loop_active = started;
        }
    }

    /// Stops the character-select Wwise music loop cleanly.
    pub fn stop_music_loop(&mut self) {
        if !self.audio_loop_active {
            return;
        }
        if let Some(ref audio) = self.audio_engine
            && let Ok(mut guard) = audio.lock()
        {
            let _ = guard.stop_loop(CHARACTER_SELECT_MUSIC_LOOP_TAG);
        }
        self.audio_loop_active = false;
    }

    /// Synchronously loads and uploads the currently selected 3D Vault Hunter (for deterministic
    /// GPU proof tests; live interactive boots use non-blocking async loading).
    pub fn load_current_standin_sync(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
    ) -> Result<(), String> {
        let never = AtomicBool::new(false);
        let head_pkg = self
            .state
            .active_head_option()
            .filter(|o| !o.is_default)
            .and_then(|o| o.package_path.clone());
        let skin_pkg = self
            .state
            .active_skin_option()
            .filter(|o| !o.is_default)
            .and_then(|o| o.package_path.clone());
        let prepared = prepare_standin_mesh_cancellable(
            &self.install_root,
            self.state.selected_class(),
            head_pkg.as_deref(),
            skin_pkg.as_deref(),
            &never,
        )?;
        self.last_synced_standin = Some((self.state.selected_class(), head_pkg, skin_pkg));
        self.foreground_3d.upload_prepared(device, queue, prepared)
    }

    fn request_current_standin_async(&mut self) {
        let class = self.state.selected_class();
        let head_pkg = self
            .state
            .active_head_option()
            .filter(|o| !o.is_default)
            .and_then(|o| o.package_path.clone());
        let skin_pkg = self
            .state
            .active_skin_option()
            .filter(|o| !o.is_default)
            .and_then(|o| o.package_path.clone());
        let key = (class, head_pkg.clone(), skin_pkg.clone());
        if self.last_synced_standin.as_ref() == Some(&key) {
            return;
        }
        self.last_synced_standin = Some(key);
        self.foreground_3d
            .request_standin_async(class, head_pkg, skin_pkg);
    }

    fn invoke_clip(&mut self, method: &str, args: &[AsValue]) {
        let full = if self.clip_path.is_empty() {
            method.to_string()
        } else {
            format!("{}.{method}", self.clip_path)
        };
        let _ = self.player.invoke(self.movie, &full, args);
    }

    fn invoke_customize_menu(&mut self, method: &str, args: &[AsValue]) {
        let full = if self.customize_menu_path.is_empty() {
            method.to_string()
        } else {
            format!("{}.{method}", self.customize_menu_path)
        };
        let _ = self.player.invoke(self.movie, &full, args);
    }

    fn invoke_customize_list(&mut self, method: &str, args: &[AsValue]) {
        let full = if self.customize_list_path.is_empty() {
            method.to_string()
        } else {
            format!("{}.{method}", self.customize_list_path)
        };
        let _ = self.player.invoke(self.movie, &full, args);
    }

    fn initialize_swf_character_grid(&mut self) {
        let portraits: Vec<String> = self
            .state
            .characters
            .iter()
            .map(|c| c.portrait_swf_url.clone())
            .collect();
        for url in portraits {
            self.invoke_clip("AddSelectableCharacter", &[AsValue::String(url)]);
        }
        self.invoke_clip("CommitSelectableCharacters", &[]);
        self.invoke_clip(
            "FadeIn",
            &[AsValue::Number(f64::from(CHARACTER_SELECT_FADE_IN_SEC))],
        );
        self.advance_timeline(0.6);
    }

    /// Synchronizes the real `CharacterSelectRedux.swf` ActionScript state with [`Self::state`].
    pub fn sync_swf_from_state(&mut self) {
        let idx = self.state.selected_class_index as f64;
        self.invoke_clip(
            "SetSelectionIndicator",
            &[AsValue::Number(0.0), AsValue::Bool(true), AsValue::Number(idx)],
        );

        if let Some(entry) = self.state.current_entry().cloned() {
            self.invoke_clip(
                "SetCharacterInfo",
                &[
                    AsValue::Number(0.0),
                    AsValue::String(entry.character_name.to_uppercase()),
                    AsValue::String(entry.class_name.to_uppercase()),
                    AsValue::String(entry.action_skill_description),
                    AsValue::String(entry.combat_style_description),
                ],
            );

            // Populate all 4 customization menu entries matching
            // `CharacterSelectionReduxGFxMovie.UpdateCustomizations`.
            let head_label = self
                .state
                .active_head_option()
                .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
            let skin_label = self
                .state
                .active_skin_option()
                .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
            let has_multi_heads = entry.heads.len() >= 2;
            let has_multi_skins = entry.skins.len() >= 2;
            let captions = self.state.captions.clone();
            let player_name = self.state.player_name.clone();

            self.invoke_customize_menu(
                "InitMenuEntry",
                &[
                    AsValue::Number(0.0),
                    AsValue::Bool(true),
                    AsValue::Bool(has_multi_heads),
                    AsValue::Bool(false),
                    AsValue::Number(0.0),
                    AsValue::String(captions.head_caption),
                    AsValue::String(head_label),
                    AsValue::String("head".to_string()),
                ],
            );
            self.invoke_customize_menu(
                "InitMenuEntry",
                &[
                    AsValue::Number(1.0),
                    AsValue::Bool(true),
                    AsValue::Bool(has_multi_skins),
                    AsValue::Bool(false),
                    AsValue::Number(0.0),
                    AsValue::String(captions.skin_caption),
                    AsValue::String(skin_label),
                    AsValue::String("skin".to_string()),
                ],
            );
            self.invoke_customize_menu(
                "InitMenuEntry",
                &[
                    AsValue::Number(2.0),
                    AsValue::Bool(true),
                    AsValue::Bool(false),
                    AsValue::Bool(true),
                    AsValue::Number(MAX_CHARACTER_NAME_CHARS as f64),
                    AsValue::String(captions.name_caption),
                    AsValue::String(player_name),
                    AsValue::String("characterName".to_string()),
                ],
            );
            self.invoke_customize_menu(
                "InitMenuEntry",
                &[
                    AsValue::Number(3.0),
                    AsValue::Bool(true),
                    AsValue::Bool(false),
                    AsValue::Bool(false),
                    AsValue::Number(0.0),
                    AsValue::String(captions.confirm_caption),
                    AsValue::String(captions.confirm_button_label),
                    AsValue::String("confirm".to_string()),
                ],
            );
            self.invoke_customize_menu(
                "SetSelectedEntry",
                &[AsValue::Number(self.state.customize_focus.index() as f64)],
            );

            if let CharacterSelectUiState::ChooseCustomization(slot) = self.state.ui_state {
                let (items, selected) = match slot {
                    CustomizationSlot::Head => (
                        entry
                            .heads
                            .iter()
                            .map(|o| AsValue::String(o.display_name.clone()))
                            .collect::<Vec<_>>(),
                        self.state.preview_head_index as f64,
                    ),
                    CustomizationSlot::Skin => (
                        entry
                            .skins
                            .iter()
                            .map(|o| AsValue::String(o.display_name.clone()))
                            .collect::<Vec<_>>(),
                        self.state.preview_skin_index as f64,
                    ),
                };
                self.invoke_customize_list(
                    "PopulateScrollingList",
                    &[AsValue::Array(items), AsValue::Number(selected)],
                );
            }
        }

        self.invoke_clip(
            "SetState",
            &[
                AsValue::Number(0.0),
                AsValue::Number(f64::from(self.state.ui_state.swf_state_id())),
            ],
        );

        let tooltip = match self.state.ui_state {
            CharacterSelectUiState::ChooseCharacter => {
                self.state.captions.tooltip_choose_character.clone()
            }
            CharacterSelectUiState::CustomizeCharacter => {
                self.state.captions.tooltip_customize_character.clone()
            }
            CharacterSelectUiState::ChooseCustomization(_) => {
                self.state.captions.tooltip_choose_customization.clone()
            }
            CharacterSelectUiState::Confirmed => String::new(),
        };
        self.invoke_clip("SetTooltips", &[AsValue::String(tooltip)]);

        if self.state.ui_state == CharacterSelectUiState::Confirmed {
            self.invoke_clip(
                "BeginClose",
                &[AsValue::Number(f64::from(
                    self.state.fade_to_white_duration_sec,
                ))],
            );
            self.stop_music_loop();
        }
    }

    /// Deterministically advances the Ruffle SWF timeline by `seconds`.
    pub fn advance_timeline(&mut self, seconds: f32) {
        if !seconds.is_finite() || seconds <= 0.0 {
            return;
        }
        let step = 1.0 / 30.0;
        let mut rem = seconds.min(10.0);
        while rem > 1e-4 {
            let dt = rem.min(step);
            let _ = self.player.advance(self.movie, dt);
            if !self.elapsed_sec.is_finite() {
                self.elapsed_sec = 0.0;
            }
            self.elapsed_sec += f64::from(dt);
            rem -= dt;
        }
    }

    pub fn state(&self) -> &CharacterSelectState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut CharacterSelectState {
        &mut self.state
    }

    /// Returns `true` while `CharacterSelectStage` still owns presentation (until `FadeToWhite`
    /// completes after confirmation or the user cancels via `Escape`).
    pub fn is_active(&self) -> bool {
        !self.state.is_complete()
    }

    /// Returns `true` if the user backed out of `ChooseCharacter` via `Escape`.
    pub fn is_cancelled(&self) -> bool {
        self.state.is_cancelled()
    }

    /// Returns the confirmed character selection once confirmed.
    pub fn confirmed_selection(&self) -> Option<&ConfirmedCharacterSelection> {
        self.state.confirmed_selection()
    }

    pub const fn external_images_found(&self) -> usize {
        self.external_images_found
    }

    pub const fn fonts_inlined(&self) -> usize {
        self.fonts_inlined
    }

    pub fn has_uploaded_standin(&self) -> bool {
        self.foreground_3d.standin.is_some()
    }

    /// Resets the live [`CharacterSelectStage`] cleanly for a fresh New Game entry, clearing any
    /// stale cursor/turntable drag, re-syncing the SWF to `ChooseCharacter` with Maya focused, and
    /// requesting the default stand-in mesh (`UNVERIFIED` host re-entry lifecycle helper).
    pub fn reset_for_new_game(&mut self) {
        self.dragging_turntable = false;
        self.last_cursor_x = None;
        self.last_cursor_pos = None;
        self.last_synced_standin = None;
        self.state.reset_for_new_game();
        self.sync_swf_from_state();
        self.request_current_standin_async();
    }

    /// Forwards live window keyboard & mouse events into the `CharacterSelectRedux` state machine
    /// and 3D Vault Hunter turntable.
    pub fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        use winit::keyboard::{KeyCode, PhysicalKey};

        let mut dirty = false;
        let mut standin_dirty = false;

        match event {
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                if *state == ElementState::Pressed {
                    if let Some(pos) = self.last_cursor_pos {
                        let (hit, click_dirty, click_standin) =
                            self.state.click_at_viewport(pos, self.render_size);
                        dirty |= click_dirty;
                        standin_dirty |= click_standin;
                        self.dragging_turntable =
                            matches!(hit, Some(CharSelectHitTarget::TurntableViewport) | None);
                        if self.dragging_turntable {
                            self.last_cursor_x = Some(pos.0);
                        } else {
                            self.last_cursor_x = None;
                        }
                    } else {
                        self.dragging_turntable = true;
                    }
                } else {
                    self.dragging_turntable = false;
                    self.last_cursor_x = None;
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if position.x.is_finite() && position.y.is_finite() {
                    self.last_cursor_pos = Some((position.x, position.y));
                    if self.dragging_turntable {
                        if let Some(prev_x) = self.last_cursor_x {
                            let dx = (position.x - prev_x) as f32;
                            self.state.rotate_turntable_deg(dx * 0.45);
                        }
                        self.last_cursor_x = Some(position.x);
                    } else {
                        let (_hit, hover_dirty, hover_standin) = self
                            .state
                            .hover_at_viewport((position.x, position.y), self.render_size);
                        dirty |= hover_dirty;
                        standin_dirty |= hover_standin;
                    }
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if matches!(self.state.ui_state, CharacterSelectUiState::ChooseCustomization(_)) {
                    let dy = match delta {
                        winit::event::MouseScrollDelta::LineDelta(_, y) => *y,
                        winit::event::MouseScrollDelta::PixelDelta(pos) => (pos.y / 32.0) as f32,
                    };
                    if dy.is_finite() && dy != 0.0 {
                        let step = if dy > 0.0 { -1 } else { 1 };
                        dirty |= self.state.scroll_option_list(step);
                    }
                }
            }
            WindowEvent::KeyboardInput { event: key_ev, .. }
                if key_ev.state == ElementState::Pressed =>
            {
                let editing_name = self.state.ui_state == CharacterSelectUiState::CustomizeCharacter
                    && self.state.customize_focus == CustomizeMenuEntry::Name;

                match key_ev.physical_key {
                    PhysicalKey::Code(KeyCode::ArrowLeft) if !editing_name => match self.state.ui_state {
                        CharacterSelectUiState::ChooseCharacter => {
                            dirty = self.state.move_grid(-1);
                            standin_dirty = dirty;
                        }
                        CharacterSelectUiState::CustomizeCharacter => match self.state.customize_focus {
                            CustomizeMenuEntry::Head => {
                                dirty = self.state.cycle_head(-1);
                                standin_dirty = dirty;
                            }
                            CustomizeMenuEntry::Skin => {
                                dirty = self.state.cycle_skin(-1);
                                standin_dirty = dirty;
                            }
                            _ => {}
                        },
                        _ => {}
                    },
                    PhysicalKey::Code(KeyCode::ArrowRight) if !editing_name => match self.state.ui_state {
                        CharacterSelectUiState::ChooseCharacter => {
                            dirty = self.state.move_grid(1);
                            standin_dirty = dirty;
                        }
                        CharacterSelectUiState::CustomizeCharacter => match self.state.customize_focus {
                            CustomizeMenuEntry::Head => {
                                dirty = self.state.cycle_head(1);
                                standin_dirty = dirty;
                            }
                            CustomizeMenuEntry::Skin => {
                                dirty = self.state.cycle_skin(1);
                                standin_dirty = dirty;
                            }
                            _ => {}
                        },
                        _ => {}
                    },
                    PhysicalKey::Code(KeyCode::KeyA) if !editing_name => match self.state.ui_state {
                        CharacterSelectUiState::ChooseCharacter => {
                            dirty = self.state.move_grid(-1);
                            standin_dirty = dirty;
                        }
                        CharacterSelectUiState::CustomizeCharacter => match self.state.customize_focus {
                            CustomizeMenuEntry::Head => {
                                dirty = self.state.cycle_head(-1);
                                standin_dirty = dirty;
                            }
                            CustomizeMenuEntry::Skin => {
                                dirty = self.state.cycle_skin(-1);
                                standin_dirty = dirty;
                            }
                            _ => {}
                        },
                        _ => {}
                    },
                    PhysicalKey::Code(KeyCode::KeyD) if !editing_name => match self.state.ui_state {
                        CharacterSelectUiState::ChooseCharacter => {
                            dirty = self.state.move_grid(1);
                            standin_dirty = dirty;
                        }
                        CharacterSelectUiState::CustomizeCharacter => match self.state.customize_focus {
                            CustomizeMenuEntry::Head => {
                                dirty = self.state.cycle_head(1);
                                standin_dirty = dirty;
                            }
                            CustomizeMenuEntry::Skin => {
                                dirty = self.state.cycle_skin(1);
                                standin_dirty = dirty;
                            }
                            _ => {}
                        },
                        _ => {}
                    },
                    PhysicalKey::Code(KeyCode::ArrowUp) | PhysicalKey::Code(KeyCode::KeyW)
                        if !editing_name || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::ArrowUp)) =>
                    {
                        match self.state.ui_state {
                            CharacterSelectUiState::ChooseCharacter => {
                                dirty = self.state.move_grid(-2);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::CustomizeCharacter => {
                                dirty = self.state.move_customize_focus(-1);
                            }
                            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                                dirty = self.state.cycle_head(-1);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                                dirty = self.state.cycle_skin(-1);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::Confirmed => {}
                        }
                    }
                    PhysicalKey::Code(KeyCode::ArrowDown) | PhysicalKey::Code(KeyCode::KeyS)
                        if !editing_name || matches!(key_ev.physical_key, PhysicalKey::Code(KeyCode::ArrowDown)) =>
                    {
                        match self.state.ui_state {
                            CharacterSelectUiState::ChooseCharacter => {
                                dirty = self.state.move_grid(2);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::CustomizeCharacter => {
                                dirty = self.state.move_customize_focus(1);
                            }
                            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head) => {
                                dirty = self.state.cycle_head(1);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Skin) => {
                                dirty = self.state.cycle_skin(1);
                                standin_dirty = dirty;
                            }
                            CharacterSelectUiState::Confirmed => {}
                        }
                    }
                    PhysicalKey::Code(KeyCode::KeyQ) if !editing_name => {
                        self.state.rotate_turntable_deg(-15.0);
                    }
                    PhysicalKey::Code(KeyCode::KeyE) if !editing_name => {
                        self.state.rotate_turntable_deg(15.0);
                    }
                    PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter)
                        if !key_ev.repeat =>
                    {
                        dirty = self.state.accept();
                        standin_dirty = dirty;
                    }
                    PhysicalKey::Code(KeyCode::Escape) if !key_ev.repeat => {
                        let prev = self.state.ui_state;
                        dirty = self.state.back();
                        if self.state.is_cancelled() {
                            self.stop_music_loop();
                        } else if matches!(prev, CharacterSelectUiState::ChooseCustomization(_)) {
                            standin_dirty = true;
                        }
                    }
                    PhysicalKey::Code(KeyCode::Backspace) if editing_name => {
                        dirty = self.state.backspace_name();
                    }
                    _ if editing_name => {
                        if let Some(ref txt) = key_ev.text {
                            for ch in txt.chars() {
                                if self.state.push_name_char(ch) {
                                    dirty = true;
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }

        if dirty {
            self.sync_swf_from_state();
        }
        if standin_dirty {
            self.request_current_standin_async();
        }
    }

    /// Renders one frame of `UI_CharacterSelectRedux.CharacterSelectRedux` SWF + foreground 3D
    /// Vault Hunter (`SDPG_Foreground`) + `FadeToWhite` onto `target`.
    pub fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        if size != self.render_size
            && self.player.resize(self.movie, size.0, size.1).is_ok()
        {
            self.render_size = size;
        }
        let dt_sec = dt.as_secs_f32().clamp(0.0, MAX_DT_SEC);
        if !self.elapsed_sec.is_finite() {
            self.elapsed_sec = 0.0;
        }
        self.elapsed_sec += f64::from(dt_sec);
        if dt_sec > 0.0 {
            let _ = self.player.advance(self.movie, dt_sec);
        }
        let fade_to_white = self.state.advance_fade_to_white(dt_sec);

        let movie_view = self
            .player
            .render_to_texture_view(self.movie)
            .map_err(|e| format!("rendering UI_CharacterSelectRedux Ruffle frame: {e}"))?;

        // 1. Clear target to dark Windshear icy slate behind the Scaleform backdrop.
        {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("char select backdrop clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.015,
                            g: 0.025,
                            b: 0.042,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }

        // 2. Composite real `UI_CharacterSelectRedux.CharacterSelectRedux` SWF.
        self.compositor.encode(device, encoder, target, &movie_view);

        // 3. Render foreground 3D Vault Hunter (`SDPG_Foreground`) ON TOP of the SWF backdrop
        //    with comic ink outline + `FadeToWhite` overlay!
        self.foreground_3d.encode(
            device,
            queue,
            encoder,
            target,
            size,
            self.elapsed_sec,
            self.state.turntable_yaw_offset_deg,
            fade_to_white,
        );
        Ok(())
    }
}

impl Drop for CharacterSelectStage {
    fn drop(&mut self) {
        self.stop_music_loop();
        self.foreground_3d.shutdown_worker();
    }
}

/// Normalizes ActionScript target paths returned by `ExternalInterface` (`_level0.foo.bar` or
/// `/foo/bar` -> `foo.bar`) for `RuffleMoviePlayer::invoke`.
pub(crate) fn normalize_as_target_path(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("_level0.")
        .or_else(|| trimmed.strip_prefix("_root."))
        .or_else(|| trimmed.strip_prefix('/'))
        .unwrap_or(trimmed);
    stripped.replace('/', ".").trim_matches('.').to_string()
}

// ------------------------------------------------------------------------------------------------
// Unit Tests
// ------------------------------------------------------------------------------------------------
// In-Game Quick-Change Station UI/Session Controller (UNVERIFIED host approximation)
// ------------------------------------------------------------------------------------------------

/// Active tab of the in-game Quick-Change Station (Liar's Berg, Sanctuary, etc.).
///
/// **UNVERIFIED** in a live `Borderlands2.exe` session: host-side clean-room controller reusing
/// [`CharacterSelectEntry`]'s Head/Skin catalog and [`apply_skin_paint_to_gpu_texture`] live
/// repaint pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickChangeTab {
    Head,
    Skin,
    Rename,
    RespecSkills,
}

impl QuickChangeTab {
    pub const ALL: [Self; 4] = [Self::Head, Self::Skin, Self::Rename, Self::RespecSkills];

    pub const fn index(self) -> usize {
        match self {
            Self::Head => 0,
            Self::Skin => 1,
            Self::Rename => 2,
            Self::RespecSkills => 3,
        }
    }

    pub const fn from_index(idx: usize) -> Self {
        match idx % 4 {
            0 => Self::Head,
            1 => Self::Skin,
            2 => Self::Rename,
            _ => Self::RespecSkills,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Head => "HEAD",
            Self::Skin => "SKIN",
            Self::Rename => "RENAME",
            Self::RespecSkills => "RESPEC SKILLS",
        }
    }
}

/// Lifecycle state of an open [`QuickChangeSession`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickChangeStatus {
    /// Player is actively browsing/previewing tabs.
    Open,
    /// Player committed edits via [`QuickChangeSession::apply`].
    Applied,
    /// Player cancelled via [`QuickChangeSession::cancel`] (all unapplied previews reverted).
    Cancelled,
}

/// Result returned when executing a skill respec at a Quick-Change station.
///
/// **UNVERIFIED**: BL2's 7% cash cost formula is modeled as integer truncation
/// `((u64::from(cash) * 7) / 100)` with saturation to `u32`, and `0` when `spent_points == 0` or
/// `cash == 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SkillRespecOutcome {
    pub applied: bool,
    pub cost: u32,
    pub new_cash: u32,
    pub refunded_points: u32,
    pub new_available_points: u32,
}

/// Snapshot returned when committing a [`QuickChangeSession`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickChangeApplyResult {
    pub class: VaultHunterClass,
    pub head_index: usize,
    pub skin_index: usize,
    pub head_name: String,
    pub skin_name: String,
    pub player_name: String,
    pub changed: bool,
}

/// Computes the Borderlands 2 Quick-Change skill respec fee (**UNVERIFIED** host rule):
/// - `0` if `spent_points == 0` or `cash == 0`.
/// - Otherwise `((u64::from(cash) * 7) / 100)` clamped/saturated to `u32`.
pub const fn compute_skill_respec_cost(cash: u32, spent_points: u32) -> u32 {
    if spent_points == 0 || cash == 0 {
        return 0;
    }
    let fee = ((cash as u64) * 7) / 100;
    if fee > u32::MAX as u64 {
        u32::MAX
    } else {
        fee as u32
    }
}

/// UTF-8 safe character rename validator for the Quick-Change station:
/// - Strips control characters (`!c.is_control()`).
/// - Clamps to at most [`MAX_CHARACTER_NAME_CHARS`] (15) Unicode scalar values (never slices bytes).
/// - Rejects blank / whitespace-only names by falling back to `fallback` (also sanitized/clamped).
pub fn sanitize_quick_change_name(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .take(MAX_CHARACTER_NAME_CHARS)
        .collect();
    if cleaned.trim().is_empty() {
        let fb: String = fallback
            .chars()
            .filter(|c| !c.is_control())
            .take(MAX_CHARACTER_NAME_CHARS)
            .collect();
        if fb.trim().is_empty() {
            "Vault Hunter".to_string()
        } else {
            fb.trim().to_string()
        }
    } else {
        cleaned.trim().to_string()
    }
}

fn option_matches_unlocked_set(opt: &CustomizationOption, unlocked: &BTreeSet<String>) -> bool {
    if opt.is_default {
        return true;
    }
    let display_lower = opt.display_name.to_ascii_lowercase();
    if unlocked
        .iter()
        .any(|id| id.eq_ignore_ascii_case(&display_lower))
    {
        return true;
    }
    if let Some(stem) = opt
        .package_path
        .as_deref()
        .and_then(|p| p.file_stem())
        .and_then(|s| s.to_str())
    {
        if unlocked.iter().any(|id| id.eq_ignore_ascii_case(stem)) {
            return true;
        }
    }
    false
}

/// Self-contained, `Send + Sync` controller for an in-game Quick-Change Station
/// (Liar's Berg, Sanctuary, etc.).
///
/// Supports:
/// - Live Head/Skin preview reusing [`CharacterSelectEntry`] and [`apply_skin_paint_to_gpu_texture`]
/// - Revert-on-Cancel vs Commit-on-Apply semantics
/// - UTF-8 safe character rename (`<= 15` Unicode scalar values, control-char stripping, blank fallback)
/// - BL2 `7%` cash skill respec (**UNVERIFIED**)
/// - Unlocked-cosmetics filter hook ready to wire into `profile.owpf`
#[derive(Debug, Clone)]
pub struct QuickChangeSession {
    pub station_name: String,
    pub entry: CharacterSelectEntry,
    pub active_tab: QuickChangeTab,
    pub status: QuickChangeStatus,
    pub committed_head_index: usize,
    pub committed_skin_index: usize,
    pub preview_head_index: usize,
    pub preview_skin_index: usize,
    pub committed_name: String,
    pub draft_name: String,
    pub cash: u32,
    pub spent_skill_points: u32,
    pub available_skill_points: u32,
    pub unlocked_heads: Option<BTreeSet<String>>,
    pub unlocked_skins: Option<BTreeSet<String>>,
    pub total_respecs_performed: u32,
}

impl QuickChangeSession {
    /// Opens a Quick-Change session for `entry` at `station_name`.
    #[allow(clippy::too_many_arguments)]
    pub fn from_entry(
        station_name: impl Into<String>,
        entry: CharacterSelectEntry,
        current_name: &str,
        head_index: usize,
        skin_index: usize,
        cash: u32,
        spent_skill_points: u32,
        available_skill_points: u32,
    ) -> Self {
        let clamped_head = head_index.min(entry.heads.len().saturating_sub(1));
        let clamped_skin = skin_index.min(entry.skins.len().saturating_sub(1));
        let initial_name = sanitize_quick_change_name(current_name, &entry.character_name);
        Self {
            station_name: station_name.into(),
            entry,
            active_tab: QuickChangeTab::Head,
            status: QuickChangeStatus::Open,
            committed_head_index: clamped_head,
            committed_skin_index: clamped_skin,
            preview_head_index: clamped_head,
            preview_skin_index: clamped_skin,
            committed_name: initial_name.clone(),
            draft_name: initial_name,
            cash,
            spent_skill_points,
            available_skill_points,
            unlocked_heads: None,
            unlocked_skins: None,
            total_respecs_performed: 0,
        }
    }

    /// Creates a synthetic Quick-Change session for headless/unit tests (zero game prose).
    pub fn synthetic_default(station_name: impl Into<String>) -> Self {
        let state = CharacterSelectState::synthetic_default();
        let entry = state
            .current_entry()
            .cloned()
            .unwrap_or_else(|| CharacterSelectEntry {
                class: VaultHunterClass::Siren,
                character_name: "SynthMaya".to_string(),
                class_name: "Siren".to_string(),
                action_skill_description: "Synth Phaselock".to_string(),
                combat_style_description: "Synth Elemental".to_string(),
                portrait_swf_url: portrait_export_and_url(VaultHunterClass::Siren)
                    .1
                    .to_string(),
                heads: vec![CustomizationOption {
                    display_name: "Synth Head Default".to_string(),
                    package_path: None,
                    is_default: true,
                }],
                skins: vec![CustomizationOption {
                    display_name: "Synth Skin Default".to_string(),
                    package_path: None,
                    is_default: true,
                }],
            });
        let name = entry.character_name.clone();
        Self::from_entry(station_name, entry, &name, 0, 0, 10_000, 12, 3)
    }

    /// Switches the active Quick-Change tab.
    pub fn set_tab(&mut self, tab: QuickChangeTab) {
        if self.status == QuickChangeStatus::Open {
            self.active_tab = tab;
        }
    }

    /// Moves between tabs by `delta` (wrapping cleanly across all 4 tabs).
    pub fn cycle_tab(&mut self, delta: i32) {
        if self.status != QuickChangeStatus::Open {
            return;
        }
        let next = ((self.active_tab.index() as i32 + delta).rem_euclid(4)) as usize;
        self.active_tab = QuickChangeTab::from_index(next);
    }

    /// Installs optional unlocked Head/Skin sets (e.g. loaded from `profile.owpf`).
    ///
    /// When a set is `Some(...)`, default options remain unlocked and non-default options must
    /// match an entry in the set (case-insensitive by display name or package stem). Any
    /// committed/preview index pointing at a locked option snaps to the first selectable index.
    pub fn set_unlocked_cosmetics(
        &mut self,
        unlocked_heads: Option<BTreeSet<String>>,
        unlocked_skins: Option<BTreeSet<String>>,
    ) {
        self.unlocked_heads = unlocked_heads;
        self.unlocked_skins = unlocked_skins;
        if !self.is_head_unlocked(self.committed_head_index) {
            self.committed_head_index = self.first_selectable_head_index();
        }
        if !self.is_head_unlocked(self.preview_head_index) {
            self.preview_head_index = self.committed_head_index;
        }
        if !self.is_skin_unlocked(self.committed_skin_index) {
            self.committed_skin_index = self.first_selectable_skin_index();
        }
        if !self.is_skin_unlocked(self.preview_skin_index) {
            self.preview_skin_index = self.committed_skin_index;
        }
    }

    /// Returns whether head option `index` is selectable under the active unlocked filter.
    pub fn is_head_unlocked(&self, index: usize) -> bool {
        let Some(opt) = self.entry.heads.get(index) else {
            return false;
        };
        match self.unlocked_heads.as_ref() {
            None => true,
            Some(set) => option_matches_unlocked_set(opt, set),
        }
    }

    /// Returns whether skin option `index` is selectable under the active unlocked filter.
    pub fn is_skin_unlocked(&self, index: usize) -> bool {
        let Some(opt) = self.entry.skins.get(index) else {
            return false;
        };
        match self.unlocked_skins.as_ref() {
            None => true,
            Some(set) => option_matches_unlocked_set(opt, set),
        }
    }

    /// Lists `(original_index, option)` pairs for all unlocked/selectable Head options.
    pub fn selectable_heads(&self) -> Vec<(usize, &CustomizationOption)> {
        self.entry
            .heads
            .iter()
            .enumerate()
            .filter(|(idx, _)| self.is_head_unlocked(*idx))
            .collect()
    }

    /// Lists `(original_index, option)` pairs for all unlocked/selectable Skin options.
    pub fn selectable_skins(&self) -> Vec<(usize, &CustomizationOption)> {
        self.entry
            .skins
            .iter()
            .enumerate()
            .filter(|(idx, _)| self.is_skin_unlocked(*idx))
            .collect()
    }

    fn first_selectable_head_index(&self) -> usize {
        self.entry
            .heads
            .iter()
            .enumerate()
            .find(|(idx, _)| self.is_head_unlocked(*idx))
            .map_or(0, |(idx, _)| idx)
    }

    fn first_selectable_skin_index(&self) -> usize {
        self.entry
            .skins
            .iter()
            .enumerate()
            .find(|(idx, _)| self.is_skin_unlocked(*idx))
            .map_or(0, |(idx, _)| idx)
    }

    /// Previews a specific head index if it exists and is unlocked. Returns `true` if changed.
    pub fn select_head(&mut self, index: usize) -> bool {
        if self.status != QuickChangeStatus::Open || !self.is_head_unlocked(index) {
            return false;
        }
        let changed = self.preview_head_index != index;
        self.preview_head_index = index;
        changed
    }

    /// Previews a specific skin index if it exists and is unlocked. Returns `true` if changed.
    pub fn select_skin(&mut self, index: usize) -> bool {
        if self.status != QuickChangeStatus::Open || !self.is_skin_unlocked(index) {
            return false;
        }
        let changed = self.preview_skin_index != index;
        self.preview_skin_index = index;
        changed
    }

    /// Cycles the previewed Head among unlocked options by `delta`. Returns `true` if changed.
    pub fn cycle_head(&mut self, delta: i32) -> bool {
        if self.status != QuickChangeStatus::Open || delta == 0 {
            return false;
        }
        let indices: Vec<usize> = self
            .entry
            .heads
            .iter()
            .enumerate()
            .filter(|(idx, _)| self.is_head_unlocked(*idx))
            .map(|(idx, _)| idx)
            .collect();
        if indices.len() <= 1 {
            return false;
        }
        let cur_pos = indices
            .iter()
            .position(|&i| i == self.preview_head_index)
            .unwrap_or(0);
        let len = indices.len() as i32;
        let next_pos = ((cur_pos as i32 + delta).rem_euclid(len)) as usize;
        let next_idx = indices[next_pos];
        let changed = next_idx != self.preview_head_index;
        self.preview_head_index = next_idx;
        changed
    }

    /// Cycles the previewed Skin among unlocked options by `delta`. Returns `true` if changed.
    pub fn cycle_skin(&mut self, delta: i32) -> bool {
        if self.status != QuickChangeStatus::Open || delta == 0 {
            return false;
        }
        let indices: Vec<usize> = self
            .entry
            .skins
            .iter()
            .enumerate()
            .filter(|(idx, _)| self.is_skin_unlocked(*idx))
            .map(|(idx, _)| idx)
            .collect();
        if indices.len() <= 1 {
            return false;
        }
        let cur_pos = indices
            .iter()
            .position(|&i| i == self.preview_skin_index)
            .unwrap_or(0);
        let len = indices.len() as i32;
        let next_pos = ((cur_pos as i32 + delta).rem_euclid(len)) as usize;
        let next_idx = indices[next_pos];
        let changed = next_idx != self.preview_skin_index;
        self.preview_skin_index = next_idx;
        changed
    }

    /// Returns the currently previewed Head option.
    pub fn preview_head(&self) -> Option<&CustomizationOption> {
        self.entry
            .heads
            .get(self.preview_head_index)
            .or_else(|| self.entry.heads.first())
    }

    /// Returns the currently previewed Skin option.
    pub fn preview_skin(&self) -> Option<&CustomizationOption> {
        self.entry
            .skins
            .get(self.preview_skin_index)
            .or_else(|| self.entry.skins.first())
    }

    /// Applies the active live `PlayerSkinPaintParams` repaint onto a [`GpuTexture`] diffuse map
    /// using [`apply_skin_paint_to_gpu_texture`] (supports both RGBA8 and BC1/BC3 compressed textures).
    pub fn apply_live_skin_preview(
        &self,
        diffuse: &mut Option<GpuTexture>,
        mask: &TextureAsset,
        paint_params: &PlayerSkinPaintParams,
    ) -> bool {
        apply_skin_paint_to_gpu_texture(diffuse, mask, paint_params)
    }

    /// Replaces `draft_name` with a control-char-stripped, UTF-8 safe string capped to
    /// [`MAX_CHARACTER_NAME_CHARS`] (15) Unicode scalar values.
    ///
    /// Note: Blank/whitespace-only drafts are permitted while editing and automatically fall back
    /// to `committed_name` when applied via [`Self::apply`].
    pub fn set_draft_name(&mut self, raw: &str) {
        if self.status != QuickChangeStatus::Open {
            return;
        }
        self.draft_name = clamp_character_name(raw);
    }

    /// Appends one Unicode scalar value to `draft_name` if not a control char and under the
    /// 15-char cap.
    pub fn push_name_char(&mut self, ch: char) -> bool {
        if self.status != QuickChangeStatus::Open
            || ch.is_control()
            || self.draft_name.chars().count() >= MAX_CHARACTER_NAME_CHARS
        {
            return false;
        }
        self.draft_name.push(ch);
        true
    }

    /// Removes the last Unicode scalar value from `draft_name`.
    pub fn backspace_name(&mut self) -> bool {
        if self.status != QuickChangeStatus::Open || self.draft_name.is_empty() {
            return false;
        }
        self.draft_name.pop();
        true
    }

    /// Computes the current BL2 `7%` cash skill respec fee (**UNVERIFIED**).
    pub const fn preview_respec_cost(&self) -> u32 {
        compute_skill_respec_cost(self.cash, self.spent_skill_points)
    }

    /// Executes a skill respec if `spent_skill_points > 0` (**UNVERIFIED**).
    ///
    /// Refunds all spent points into `available_skill_points`, deducts `7%` of `cash`
    /// (`compute_skill_respec_cost`), and increments `total_respecs_performed`.
    pub fn execute_skill_respec(&mut self) -> SkillRespecOutcome {
        if self.status != QuickChangeStatus::Open || self.spent_skill_points == 0 {
            return SkillRespecOutcome {
                applied: false,
                cost: 0,
                new_cash: self.cash,
                refunded_points: 0,
                new_available_points: self.available_skill_points,
            };
        }
        let cost = compute_skill_respec_cost(self.cash, self.spent_skill_points);
        let refunded = self.spent_skill_points;
        self.cash = self.cash.saturating_sub(cost);
        self.spent_skill_points = 0;
        self.available_skill_points = self.available_skill_points.saturating_add(refunded);
        self.total_respecs_performed = self.total_respecs_performed.saturating_add(1);
        SkillRespecOutcome {
            applied: true,
            cost,
            new_cash: self.cash,
            refunded_points: refunded,
            new_available_points: self.available_skill_points,
        }
    }

    /// Reverts unapplied Head, Skin, and Name previews back to the last committed values without
    /// closing the session.
    pub fn revert_preview(&mut self) {
        self.preview_head_index = self.committed_head_index;
        self.preview_skin_index = self.committed_skin_index;
        self.draft_name = self.committed_name.clone();
    }

    /// Cancels the Quick-Change session and reverts all unapplied Head, Skin, and Name previews.
    ///
    /// Skill respecs already confirmed via [`Self::execute_skill_respec`] are immediate
    /// transactions and are preserved.
    pub fn cancel(&mut self) {
        self.revert_preview();
        self.status = QuickChangeStatus::Cancelled;
    }

    /// Commits previewed Head, Skin, and validated Name, closing the session as
    /// [`QuickChangeStatus::Applied`].
    pub fn apply(&mut self) -> QuickChangeApplyResult {
        let final_name = sanitize_quick_change_name(&self.draft_name, &self.committed_name);
        let next_head = if self.is_head_unlocked(self.preview_head_index) {
            self.preview_head_index
        } else {
            self.committed_head_index
        };
        let next_skin = if self.is_skin_unlocked(self.preview_skin_index) {
            self.preview_skin_index
        } else {
            self.committed_skin_index
        };
        let changed = next_head != self.committed_head_index
            || next_skin != self.committed_skin_index
            || final_name != self.committed_name;
        self.committed_head_index = next_head;
        self.committed_skin_index = next_skin;
        self.preview_head_index = next_head;
        self.preview_skin_index = next_skin;
        self.committed_name = final_name.clone();
        self.draft_name = final_name.clone();
        self.status = QuickChangeStatus::Applied;

        let head_name = self
            .entry
            .heads
            .get(next_head)
            .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
        let skin_name = self
            .entry
            .skins
            .get(next_skin)
            .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());

        QuickChangeApplyResult {
            class: self.entry.class,
            head_index: next_head,
            skin_index: next_skin,
            head_name,
            skin_name,
            player_name: final_name,
            changed,
        }
    }

    /// Persists the committed Quick-Change state (name, head, skin, and current wallet cash) into
    /// `save`.
    pub fn apply_to_save(&self, save: &mut PlayerSaveGame) {
        save.character.character_name = self.committed_name.clone();
        if let Some(head) = self.entry.heads.get(self.committed_head_index)
            && !head.display_name.trim().is_empty()
        {
            save.character.head_customization = head.display_name.clone();
        }
        if let Some(skin) = self.entry.skins.get(self.committed_skin_index)
            && !skin.display_name.trim().is_empty()
        {
            save.character.skin_customization = skin.display_name.clone();
        }
        save.wallet.money = self.cash;
    }

    /// Returns `true` when any previewed cosmetic or draft name differs from committed state.
    pub fn has_pending_changes(&self) -> bool {
        let candidate_name = sanitize_quick_change_name(&self.draft_name, &self.committed_name);
        self.preview_head_index != self.committed_head_index
            || self.preview_skin_index != self.committed_skin_index
            || candidate_name != self.committed_name
    }
}

// ------------------------------------------------------------------------------------------------
// Wave 23 Shell UX Polish: Smooth Turntable Inertia & Clean-Room Archetype Card (`UNVERIFIED`)
// ------------------------------------------------------------------------------------------------

/// Angular velocity impulse applied per `[Q]` / `[E]` press in degrees/sec (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC: f32 = 135.0;
/// Pointer drag sensitivity in degrees per horizontal pixel (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_DRAG_SENSITIVITY_DEG_PER_PX: f32 = 0.45;
/// Maximum turntable angular speed in degrees/sec (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC: f32 = 360.0;
/// Exponential-style angular damping coefficient (per second) during free spin (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_DAMPING_PER_SEC: f32 = 5.5;
/// Maximum integration step accepted by [`CharSelectTurntable::step`] in seconds (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_MAX_DT_SEC: f32 = 0.25;
/// Velocity magnitude below which free spin snaps cleanly to rest (**UNVERIFIED**).
pub const CHAR_SELECT_TURNTABLE_STOP_EPS_DEG_PER_SEC: f32 = 0.25;

/// Smooth, finite-guarded, angle-wrapped turntable yaw controller for the foreground 3D Vault
/// Hunter stand-in (`[Q]`/`[E]` impulse or mouse drag with inertia; **UNVERIFIED** host tuning).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CharSelectTurntable {
    yaw_deg: f32,
    angular_velocity_deg_per_sec: f32,
    dragging: bool,
}

impl Default for CharSelectTurntable {
    fn default() -> Self {
        Self::new()
    }
}

impl CharSelectTurntable {
    /// Creates a stationary turntable facing `0.0` degrees yaw offset.
    pub const fn new() -> Self {
        Self {
            yaw_deg: 0.0,
            angular_velocity_deg_per_sec: 0.0,
            dragging: false,
        }
    }

    /// Creates a stationary turntable initialized at `yaw_deg` (sanitized and wrapped to `[0, 360)`).
    pub fn with_yaw_deg(yaw_deg: f32) -> Self {
        let mut t = Self::new();
        t.set_yaw_deg(yaw_deg);
        t
    }

    /// Current wrapped yaw offset in degrees (`[0.0, 360.0)`).
    pub const fn yaw_deg(&self) -> f32 {
        self.yaw_deg
    }

    /// Current angular velocity in degrees/sec (`[-MAX, +MAX]`).
    pub const fn angular_velocity_deg_per_sec(&self) -> f32 {
        self.angular_velocity_deg_per_sec
    }

    /// True while a mouse drag is actively controlling yaw.
    pub const fn is_dragging(&self) -> bool {
        self.dragging
    }

    /// True when angular inertia is still active.
    pub fn is_moving(&self) -> bool {
        self.angular_velocity_deg_per_sec.is_finite()
            && self.angular_velocity_deg_per_sec.abs() >= CHAR_SELECT_TURNTABLE_STOP_EPS_DEG_PER_SEC
    }

    /// Resets yaw, velocity, and drag state back to rest.
    pub fn reset(&mut self) {
        self.yaw_deg = 0.0;
        self.angular_velocity_deg_per_sec = 0.0;
        self.dragging = false;
    }

    /// Sets yaw offset directly, ignoring non-finite values and wrapping to `[0.0, 360.0)`.
    pub fn set_yaw_deg(&mut self, yaw_deg: f32) {
        if yaw_deg.is_finite() {
            self.yaw_deg = yaw_deg.rem_euclid(360.0);
        }
    }

    /// Adds a finite angular velocity impulse (degrees/sec), clamped to the speed cap.
    pub fn apply_impulse(&mut self, delta_deg_per_sec: f32) {
        if !delta_deg_per_sec.is_finite() {
            return;
        }
        let base = if self.angular_velocity_deg_per_sec.is_finite() {
            self.angular_velocity_deg_per_sec
        } else {
            0.0
        };
        self.angular_velocity_deg_per_sec = (base + delta_deg_per_sec).clamp(
            -CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
            CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
        );
    }

    /// Applies a `[Q]` counter-clockwise rotation impulse (**UNVERIFIED** tuning).
    pub fn on_key_rotate_left(&mut self) {
        self.dragging = false;
        self.apply_impulse(-CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC);
    }

    /// Applies an `[E]` clockwise rotation impulse (**UNVERIFIED** tuning).
    pub fn on_key_rotate_right(&mut self) {
        self.dragging = false;
        self.apply_impulse(CHAR_SELECT_TURNTABLE_KEY_IMPULSE_DEG_PER_SEC);
    }

    /// Begins an interactive mouse drag, arresting any leftover free-spin velocity.
    pub fn begin_drag(&mut self) {
        self.dragging = true;
        self.angular_velocity_deg_per_sec = 0.0;
    }

    /// Applies horizontal mouse drag delta in pixels, updating yaw immediately and recording
    /// release inertia when `dt_sec` is finite and positive (**UNVERIFIED** sensitivity).
    pub fn drag_delta_px(&mut self, delta_x_px: f32, dt_sec: f32) {
        if !delta_x_px.is_finite() {
            return;
        }
        if !self.dragging {
            self.begin_drag();
        }
        let delta_yaw = delta_x_px * CHAR_SELECT_TURNTABLE_DRAG_SENSITIVITY_DEG_PER_PX;
        if !delta_yaw.is_finite() {
            return;
        }
        let base = if self.yaw_deg.is_finite() {
            self.yaw_deg
        } else {
            0.0
        };
        self.yaw_deg = (base + delta_yaw).rem_euclid(360.0);
        if dt_sec.is_finite() && dt_sec > 1.0e-4 {
            let clamped_dt = dt_sec.min(CHAR_SELECT_TURNTABLE_MAX_DT_SEC);
            let vel = delta_yaw / clamped_dt;
            if vel.is_finite() {
                self.angular_velocity_deg_per_sec = vel.clamp(
                    -CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
                    CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
                );
            }
        }
    }

    /// Ends an active mouse drag, allowing angular inertia to coast smoothly to rest.
    pub fn end_drag(&mut self) {
        self.dragging = false;
    }

    /// Advances turntable inertia by `dt_sec` seconds, ignoring non-finite or non-positive steps.
    ///
    /// Returns the wrapped yaw offset in `[0.0, 360.0)`.
    pub fn step(&mut self, dt_sec: f32) -> f32 {
        if !self.yaw_deg.is_finite() {
            self.yaw_deg = 0.0;
        }
        if !self.angular_velocity_deg_per_sec.is_finite() {
            self.angular_velocity_deg_per_sec = 0.0;
        }
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return self.yaw_deg;
        }
        let dt = dt_sec.min(CHAR_SELECT_TURNTABLE_MAX_DT_SEC);
        if self.dragging {
            return self.yaw_deg;
        }
        if self.angular_velocity_deg_per_sec.abs() < CHAR_SELECT_TURNTABLE_STOP_EPS_DEG_PER_SEC {
            self.angular_velocity_deg_per_sec = 0.0;
            return self.yaw_deg;
        }
        let next_yaw = self.yaw_deg + self.angular_velocity_deg_per_sec * dt;
        if next_yaw.is_finite() {
            self.yaw_deg = next_yaw.rem_euclid(360.0);
        }
        // Deterministic rational Padé-like damping strictly inside (0, 1) — finite across all dt.
        let d = (CHAR_SELECT_TURNTABLE_DAMPING_PER_SEC * dt).max(0.0);
        let decay = 1.0 / (1.0 + d + 0.5 * d * d);
        let next_vel = self.angular_velocity_deg_per_sec * decay;
        self.angular_velocity_deg_per_sec = if next_vel.is_finite()
            && next_vel.abs() >= CHAR_SELECT_TURNTABLE_STOP_EPS_DEG_PER_SEC
        {
            next_vel.clamp(
                -CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
                CHAR_SELECT_TURNTABLE_MAX_ANGULAR_VEL_DEG_PER_SEC,
            )
        } else {
            0.0
        };
        self.yaw_deg
    }

    /// Synchronizes this turntable's wrapped yaw offset into [`CharacterSelectState`].
    pub fn apply_to_state(&self, state: &mut CharacterSelectState) {
        if !state.cancelled && self.yaw_deg.is_finite() {
            state.turntable_yaw_offset_deg = self.yaw_deg.rem_euclid(360.0);
        }
    }
}

/// Clean-room starter action-skill & archetype metadata card summary for Character Select
/// (**UNVERIFIED** own-words host copy; zero verbatim Gearbox quotes per `AGENTS.md` rule 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarterArchetypeCard {
    pub class: VaultHunterClass,
    pub display_name: &'static str,
    pub class_title: &'static str,
    pub archetype_tag: &'static str,
    pub action_skill_name: &'static str,
    pub role_summary: &'static str,
    pub starter_trees: [&'static str; 3],
    /// Relative onboarding complexity from `1` (straightforward) to `3` (technical; **UNVERIFIED**).
    pub difficulty_rating: u8,
}

impl StarterArchetypeCard {
    /// Returns the clean-room starter archetype card for `class` (**UNVERIFIED**).
    pub const fn for_class(class: VaultHunterClass) -> Self {
        let preview = class.podium_preview();
        let (archetype_tag, role_summary, difficulty_rating) = match class {
            VaultHunterClass::Siren => (
                "Crowd Control / Support",
                "Suspends a target in place to isolate threats, revive allies, and amplify elemental bursts.",
                1,
            ),
            VaultHunterClass::Commando => (
                "Tactical / Area Control",
                "Deploys an automated gun emplacement to hold chokepoints and draw enemy fire.",
                1,
            ),
            VaultHunterClass::Gunzerker => (
                "Brawler / Sustained Fire",
                "Dual-wields two equipped firearms simultaneously while regenerating health and ammo.",
                2,
            ),
            VaultHunterClass::Assassin => (
                "Precision / Stealth",
                "Projects a holographic decoy and cloaks briefly to line up critical strikes or escape.",
                3,
            ),
            VaultHunterClass::Mechromancer => (
                "Summoner / Close-Mid",
                "Calls in a floating combat drone to pressure targets while trading accuracy for raw damage.",
                2,
            ),
            VaultHunterClass::Psycho => (
                "Melee / High Risk",
                "Charges into close quarters with melee frenzy and explosive health-swing recovery.",
                3,
            ),
        };
        Self {
            class,
            display_name: preview.display_name,
            class_title: preview.class_title,
            archetype_tag,
            action_skill_name: preview.action_skill_name,
            role_summary,
            starter_trees: preview.skill_trees,
            difficulty_rating,
        }
    }

    /// Formats a concise one-line card header suitable for status bars and compact UI slots.
    pub fn summary_line(&self) -> String {
        format!(
            "{} — {} ({}) | Skill: {}",
            self.display_name, self.class_title, self.archetype_tag, self.action_skill_name
        )
    }
}

/// Convenience helper returning the clean-room [`StarterArchetypeCard`] for `class` (**UNVERIFIED**).
pub const fn starter_archetype_card(class: VaultHunterClass) -> StarterArchetypeCard {
    StarterArchetypeCard::for_class(class)
}

/// Returns clean-room starter archetype cards for all six Vault Hunter classes (**UNVERIFIED**).
pub fn all_starter_archetype_cards() -> [StarterArchetypeCard; 6] {
    VaultHunterClass::ALL.map(StarterArchetypeCard::for_class)
}

// ------------------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use ruffle_core::swf::Tag;
    use ruffle_core::swf::read::{decompress_swf, parse_swf};

    #[test]
    fn state_machine_full_flow_choose_customize_name_cap_confirm_fade_to_white() {
        let mut st = CharacterSelectState::synthetic_default();
        assert_eq!(st.ui_state, CharacterSelectUiState::ChooseCharacter);
        assert_eq!(st.selected_class(), VaultHunterClass::Siren);

        // Grid navigation wraps cleanly across all 4 classes.
        assert!(st.move_grid(1));
        assert_eq!(st.selected_class(), VaultHunterClass::Gunzerker);
        assert!(st.move_grid(-1));
        assert_eq!(st.selected_class(), VaultHunterClass::Siren);

        // Enter CustomizeCharacter -> Confirm focused by default (matching real BL2 SetSelectedEntry(3)).
        assert!(st.enter_customize());
        assert_eq!(st.ui_state, CharacterSelectUiState::CustomizeCharacter);
        assert_eq!(st.customize_focus, CustomizeMenuEntry::Confirm);

        // Cycle Head & Skin live.
        assert!(st.cycle_head(1));
        assert_eq!(st.head_index, 1);
        assert!(st.cycle_skin(1));
        assert_eq!(st.skin_index, 1);

        // Open Head scrolling list, preview another head, cancel with Esc -> reverts cleanly!
        assert!(st.open_customization_list(CustomizationSlot::Head));
        assert_eq!(
            st.ui_state,
            CharacterSelectUiState::ChooseCustomization(CustomizationSlot::Head)
        );
        assert!(st.cycle_head(1));
        assert_eq!(st.preview_head_index, 2);
        assert!(st.back());
        assert_eq!(st.ui_state, CharacterSelectUiState::CustomizeCharacter);
        assert_eq!(st.head_index, 1, "cancel must revert preview head");

        // Open Head list again and commit.
        assert!(st.open_customization_list(CustomizationSlot::Head));
        assert!(st.cycle_head(1));
        assert!(st.commit_customization_list());
        assert_eq!(st.head_index, 2);

        // Name entry strictly enforces 15-char cap and supports backspace.
        st.set_player_name("ABCDEFGHIJKLMNOPQRST");
        assert_eq!(st.player_name.chars().count(), MAX_CHARACTER_NAME_CHARS);
        assert_eq!(st.player_name, "ABCDEFGHIJKLMNO");
        assert!(!st.push_name_char('Z'), "must reject 16th character");
        assert!(st.backspace_name());
        assert!(st.push_name_char('!'));
        assert_eq!(st.player_name, "ABCDEFGHIJKLMN!");

        // Confirm Character -> FadeToWhite ramps smoothly 0.0 -> 1.0 -> complete.
        assert!(st.confirm_character());
        assert_eq!(st.ui_state, CharacterSelectUiState::Confirmed);
        assert!(!st.is_complete());
        assert_eq!(st.fade_to_white_alpha(), 0.0);
        // Step in realistic frames (<= MAX_DT_SEC = 0.25 s) up to half duration (0.375 s).
        let _ = st.advance_fade_to_white(0.125);
        let _ = st.advance_fade_to_white(0.125);
        let mid = st.advance_fade_to_white(0.125);
        assert!(mid > 0.4 && mid < 0.6, "expected smooth mid fade, got {mid}");
        assert!(!st.is_complete());
        let mut end = 0.0;
        for _ in 0..4 {
            end = st.advance_fade_to_white(0.125);
        }
        assert_eq!(end, 1.0);
        assert!(st.is_complete());

        let confirmed = st.confirmed_selection().expect("confirmed selection");
        assert_eq!(confirmed.class, VaultHunterClass::Siren);
        assert_eq!(confirmed.head_index, 2);
        assert_eq!(confirmed.skin_index, 1);
        assert_eq!(confirmed.player_name, "ABCDEFGHIJKLMN!");
    }

    #[test]
    fn patch_swf_string_aliases_handles_short_long_transitions_and_malformed_input() {
        fn build_fws_edit_text(initial_text: &str) -> Vec<u8> {
            let mut swf = vec![b'F', b'W', b'S', 8, 0, 0, 0, 0, 0x00, 0, 24, 1, 0];
            let mut body = vec![1, 0, 0x00, 0x80, 0x00, 0x00];
            body.extend_from_slice(initial_text.as_bytes());
            body.push(0);
            if body.len() < 0x3F {
                let hdr = (37u16 << 6) | (body.len() as u16);
                swf.extend_from_slice(&hdr.to_le_bytes());
            } else {
                let hdr = (37u16 << 6) | 0x3F;
                swf.extend_from_slice(&hdr.to_le_bytes());
                swf.extend_from_slice(&(body.len() as u32).to_le_bytes());
            }
            swf.extend_from_slice(&body);
            swf.extend_from_slice(&0u16.to_le_bytes());
            let total = swf.len() as u32;
            swf[4..8].copy_from_slice(&total.to_le_bytes());
            swf
        }

        let mut aliases = BTreeMap::new();
        aliases.insert("GFx_Accept".to_string(), "A".repeat(70));
        aliases.insert("GFx_Cancel".to_string(), "X&Y <Z>".to_string());

        let short_src = build_fws_edit_text("$<StringAliasMap:GFx_Accept>");
        let patched = patch_swf_string_aliases(&short_src, &aliases).expect("patched");
        assert_eq!(
            u32::from_le_bytes(patched[4..8].try_into().unwrap()) as usize,
            patched.len()
        );
        let buf = decompress_swf(patched.as_slice()).unwrap();
        let swf = parse_swf(&buf).unwrap();
        let text = swf.tags.iter().find_map(|t| match t {
            Tag::DefineEditText(e) => e
                .initial_text()
                .map(|s| s.to_str_lossy(ruffle_core::swf::UTF_8).into_owned()),
            _ => None,
        });
        assert_eq!(text.as_deref(), Some("A".repeat(70).as_str()));

        // HTML escaped placeholder escapes `<`, `>`, `&`.
        let html_src = build_fws_edit_text("<p>$&lt;StringAliasMap:GFx_Cancel&gt;</p>");
        let patched_html = patch_swf_string_aliases(&html_src, &aliases).expect("patched html");
        let buf_h = decompress_swf(patched_html.as_slice()).unwrap();
        let swf_h = parse_swf(&buf_h).unwrap();
        let html_text = swf_h.tags.iter().find_map(|t| match t {
            Tag::DefineEditText(e) => e
                .initial_text()
                .map(|s| s.to_str_lossy(ruffle_core::swf::UTF_8).into_owned()),
            _ => None,
        });
        assert_eq!(html_text.as_deref(), Some("<p>X&amp;Y &lt;Z&gt;</p>"));

        // Truncated or compressed header is rejected cleanly without panicking.
        assert!(patch_swf_string_aliases(b"CWS\x08\x00\x00\x00\x00", &aliases).is_none());
        assert!(patch_swf_string_aliases(&short_src[..12], &aliases).is_none());
    }

    #[test]
    fn camera_framing_places_standin_0_in_front_of_camera_in_right_showcase_half() {
        let cam_eye = CHARACTER_SELECT_CAMERA_LOCATION;
        let cam_rot = frame::normalize(Rotator::new(
            CHARACTER_SELECT_CAMERA_PITCH_RU,
            CHARACTER_SELECT_CAMERA_YAW_RU,
            0,
        ));
        let [fwd, right, _up] = rotator_axes(cam_rot);
        let to_standin = [
            f64::from(PLAYER_STANDIN_0_LOCATION[0] - cam_eye[0]),
            f64::from(PLAYER_STANDIN_0_LOCATION[1] - cam_eye[1]),
            f64::from(PLAYER_STANDIN_0_LOCATION[2] - cam_eye[2]),
        ];
        let depth = to_standin[0] * fwd[0] + to_standin[1] * fwd[1] + to_standin[2] * fwd[2];
        let horiz = to_standin[0] * right[0] + to_standin[1] * right[1] + to_standin[2] * right[2];
        assert!(depth > 60.0 && depth < 140.0, "expected ~81 uu forward depth, got {depth}");
        assert!(horiz > 15.0, "PlayerStandIn_0 should sit right of screen center, got {horiz}");
    }
}
