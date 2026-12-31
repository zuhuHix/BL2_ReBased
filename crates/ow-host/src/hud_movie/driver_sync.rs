use std::sync::{Mutex, OnceLock};

use super::driver_core::{
    HUD_BOSS_BAR_ROOT_CLIP, HUD_BOSS_BAR_ROOT_DEPTH, HUD_DENIED_TOAST_DEFAULT_DURATION_SEC,
    HUD_DENIED_TOAST_FADE_OUT_SEC, HUD_DENIED_TOAST_MAX_DURATION_SEC,
    HUD_DENIED_TOAST_MIN_DURATION_SEC, HUD_DENIED_TOAST_ROOT_CLIP, HUD_DENIED_TOAST_ROOT_DEPTH,
    HUD_DENIED_TOAST_STAGE_RECT, HUD_TOAST_MAX_TEXT_CHARS, HUD_TOAST_ROOT_CLIP,
    HUD_TOAST_ROOT_DEPTH, HUD_TOAST_STAGE_RECT, parse_pickup_denied_status_toast,
    scrub_hud_stat_text,
};
use super::*;

/// Per-movie dirty/clear tracking for `_root.__ow_mission_markers` and `_root.__ow_boss_bar` so
/// idle/stationary frames emit zero redundant AVM1 calls (keyed by process-unique
/// [`RuffleMoviePlayer::movie_instance_id`]).
#[derive(Debug, Clone, Copy)]
struct OverlaySyncDirtyState {
    last_mission_markers_hash: Option<u64>,
    mission_markers_cleared: bool,
    mission_markers_use_clip: Option<bool>,
    last_boss_bars_hash: Option<u64>,
    boss_bars_cleared: bool,
    boss_bars_use_clip: Option<bool>,
}

impl Default for OverlaySyncDirtyState {
    fn default() -> Self {
        Self {
            last_mission_markers_hash: None,
            mission_markers_cleared: true,
            mission_markers_use_clip: None,
            last_boss_bars_hash: None,
            boss_bars_cleared: true,
            boss_bars_use_clip: None,
        }
    }
}

const MAX_OVERLAY_SYNC_CACHE_ENTRIES: usize = 64;

static OVERLAY_SYNC_DIRTY_CACHE: OnceLock<Mutex<BTreeMap<u64, OverlaySyncDirtyState>>> =
    OnceLock::new();

fn overlay_sync_dirty_state(movie_instance_id: Option<u64>) -> OverlaySyncDirtyState {
    let Some(id) = movie_instance_id else {
        return OverlaySyncDirtyState::default();
    };
    let cache = OVERLAY_SYNC_DIRTY_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    cache
        .lock()
        .ok()
        .and_then(|g| g.get(&id).copied())
        .unwrap_or_default()
}

fn update_overlay_sync_dirty_state(
    movie_instance_id: Option<u64>,
    state: OverlaySyncDirtyState,
) {
    let Some(id) = movie_instance_id else {
        return;
    };
    let cache = OVERLAY_SYNC_DIRTY_CACHE.get_or_init(|| Mutex::new(BTreeMap::new()));
    if let Ok(mut g) = cache.lock() {
        if g.len() >= MAX_OVERLAY_SYNC_CACHE_ENTRIES && !g.contains_key(&id) {
            if let Some(oldest) = g.keys().next().copied() {
                g.remove(&oldest);
            }
        }
        g.insert(id, state);
    }
}

struct SyncFnv1a64(u64);

impl SyncFnv1a64 {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write_bytes(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 ^= u64::from(b);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    fn write_u32(&mut self, v: u32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_i32(&mut self, v: i32) {
        self.write_bytes(&v.to_le_bytes());
    }

    fn write_bool(&mut self, v: bool) {
        self.write_bytes(&[u8::from(v)]);
    }

    fn write_str(&mut self, s: &str) {
        self.write_u32(s.len() as u32);
        self.write_bytes(s.as_bytes());
    }

    fn finish(self) -> u64 {
        self.0
    }
}

fn quantize_f32_i32(v: f32, scale: f32) -> i32 {
    if v.is_finite() {
        (v * scale).round().clamp(i32::MIN as f32, i32::MAX as f32) as i32
    } else {
        0
    }
}

/// Computes a quantized hash of projected 3D mission markers (2 px screen coordinates, 1 m
/// distance, 5% scale/alpha) so stationary markers do not re-push identical values to AVM1.
fn hash_quantized_mission_markers(sync: &crate::overlay::WorldMissionMarkerSync) -> u64 {
    let count = sync
        .markers
        .len()
        .min(crate::overlay::MAX_WORLD_MISSION_MARKERS);
    let mut h = SyncFnv1a64::new();
    h.write_u32(count as u32);
    for m in sync.markers.iter().take(count) {
        h.write_str(m.kind.as_token());
        h.write_str(m.kind.glyph());
        // Quantize screen coordinates to 2 px grid.
        h.write_i32(quantize_f32_i32(m.screen_x, 0.5));
        h.write_i32(quantize_f32_i32(m.screen_y, 0.5));
        h.write_i32(quantize_f32_i32(m.distance_m, 1.0));
        h.write_bool(m.on_screen);
        h.write_bool(m.behind_camera);
        h.write_bool(m.clamped_to_edge);
        h.write_i32(quantize_f32_i32(m.scale, 20.0));
        h.write_i32(quantize_f32_i32(m.alpha, 20.0));
        h.write_str(m.label.as_deref().unwrap_or(""));
    }
    h.finish()
}

/// Computes a quantized hash of active boss health bars (0.5% fill resolution + flags/text) so
/// unchanged boss bars do not re-push identical values to AVM1 every frame.
fn hash_quantized_boss_bars(
    player_level: u32,
    active: &[crate::overlay::BossHealthBarView],
) -> u64 {
    let count = active.len().min(crate::overlay::MAX_BOSS_HEALTH_BARS);
    let mut h = SyncFnv1a64::new();
    h.write_u32(player_level.max(1));
    h.write_u32(count as u32);
    for boss in active.iter().take(count) {
        h.write_str(&boss.display_name);
        h.write_u32(boss.level);
        h.write_bool(boss.is_skull_danger(player_level));
        h.write_i32(quantize_f32_i32(boss.health_frac, 200.0));
        h.write_i32(quantize_f32_i32(boss.trail_frac, 200.0));
        h.write_bool(boss.has_shield);
        h.write_i32(quantize_f32_i32(boss.shield_frac, 200.0));
        h.write_i32(quantize_f32_i32(boss.shield_trail_frac, 200.0));
        h.write_bool(boss.burning);
        h.write_bool(boss.electrocuted);
        h.write_bool(boss.corroding);
        h.write_bool(boss.slagged);
        h.write_bool(boss.phaselocked);
    }
    h.finish()
}

impl Bl2HudDriver {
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
    pub(super) fn sync_xp_popups(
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
    pub(super) fn sync_mission_notifications_echo_offset(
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

    pub(super) fn sync_mission_fanfare(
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

    pub(super) fn sync_dialog_subtitle(
        &mut self,
        player: &mut RuffleMoviePlayer,
        subtitle: Option<&(String, String)>,
        duration_hint: Option<f32>,
        ffyl_active: bool,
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
        // Bottom-aligned centered unbolded white `$WillowBody` size-20 subtitles anchored strictly
        // below `p1.init`'s horizontal cyan progress bar (`>= SUBTITLE_MIN_TOP_Y = 526.0 > 518.0`),
        // inside `x = 190..1090` (`SUBTITLE_BOX_W = 900.0`, centered at `640`, 10 px clear of
        // `Hud3dWarp` Region 4's `x1 = 180.0`) and anchored to `SUBTITLE_BOTTOM_Y = 572.0`
        // (`SUBTITLE_BOX_H = 68.0`, 1-line `_y = 546.0`, `<= 2` lines):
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

        if self.last.dialog_subtitle.as_ref() == Some(&desired_rendered)
            && self.last.subtitle_ffyl_active == Some(ffyl_active)
        {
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
                let _ = self.set_string(player, &format!("{field}.autoSize"), "none");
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
            // localized strings never overflow past 2 visible lines (`textHeight <= 58 px`) or clip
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
        // (`SUBTITLE_MIN_TOP_Y`) and strictly above `HUD_XP_BAR_TOP_Y`. Explicitly set `_x`,
        // `_y`, and `_width` because AVM1 `createTextField` truncates fractional coordinates to
        // integers whereas `_x`/`_y` preserve exact 1/20-px twips and locking `_width` prevents
        // Ruffle from ever expanding a TextField past `x = 1090`.
        let box_y = subtitle_box_y_for_text_height_ffyl(measured_text_h, ffyl_active);
        let _ = self.set_number(player, &format!("{SUB_FG_NAME}._x"), SUBTITLE_BOX_X);
        let _ = self.set_number(player, &format!("{SUB_FG_NAME}._y"), box_y);
        let _ = self.set_number(player, &format!("{SUB_FG_NAME}._width"), SUBTITLE_BOX_W);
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
        let _ = self.set_number(player, &format!("{SUB_SHADOW_NAME}._width"), SUBTITLE_BOX_W);
        for &(name, _, dx, dy) in &SUB_OUTLINE_EXTRA {
            let _ = self.set_number(player, &format!("{name}._x"), SUBTITLE_BOX_X + dx);
            let _ = self.set_number(player, &format!("{name}._y"), box_y + dy);
            let _ = self.set_number(player, &format!("{name}._width"), SUBTITLE_BOX_W);
            let _ = self.set_bool(player, &format!("{name}._visible"), true);
        }
        self.set_bool(player, &format!("{SUB_SHADOW_NAME}._visible"), true)?;
        self.set_bool(player, &format!("{SUB_FG_NAME}._visible"), true)?;
        self.last.dialog_subtitle = Some(Some((key.0, rendered_page)));
        self.last.subtitle_ffyl_active = Some(ffyl_active);
        Ok(())
    }

    pub(super) fn sync_hud_booted_chrome(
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
    pub(super) fn sync_vehicle_hud(
        &mut self,
        player: &mut RuffleMoviePlayer,
        vehicle: Option<&VehicleHudState>,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const PANEL_X: f64 = 460.0;
        const PANEL_Y: f64 = 588.0;
        const PANEL_W: f64 = 360.0;
        const PANEL_H: f64 = 90.0;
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
                ("prompt_tf", 24.0, 12.0, 70.0, 336.0, 18.0),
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

    pub(super) fn draw_boss_card_polygon(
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

    pub(super) fn sync_boss_intro_card(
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
    pub(super) fn sync_boss_intro_card_inner(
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

    pub(super) fn bootup_clip_path(&self) -> Option<&'static str> {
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
    pub(super) fn poll_hud_bootup_completion(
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

    pub(super) fn sync_hud_bootup(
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
    pub(super) fn suppress_p1_init_bracket_subclips(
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
    pub(super) fn restore_hud_modules_after_bootup(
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
                if clip == "health" {
                    self.last.health_visible = Some(vis);
                }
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

    pub(super) fn sync_ground_loot_card_movie(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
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
                            let clean_value = scrub_hud_stat_text(&row.value);
                            let value_color = match row.compare {
                                HudLootCompareArrow::Better => "#68FF82",
                                HudLootCompareArrow::Worse => "#FF6E6E",
                                HudLootCompareArrow::Equal | HudLootCompareArrow::None => "#E6E6E6",
                            };
                            let label_html = escape_card_html(&row.label);
                            let main_html = format!(
                                "<font face=\"$WillowBody\" size=\"15\" color=\"{value_color}\"><b>{}</b></font>",
                                escape_card_html(&clean_value)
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
    pub(super) fn sync_weapon_card_overlay(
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
            let combined_prompt_chars = desired_body.primary_prompt.len()
                + desired_body.hold_prompt.as_deref().map_or(0, |s| s.len() + 7);
            let prompt_h = if combined_prompt_chars > 36 { 38.0 } else { 24.0 };
            cur_y += prompt_h;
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

            // 2. Redraw vector comparison arrows (`+1` green ▲, `-1` red ▼, `0` neutral `=` double-bar).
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
                    let eq_top = rect_pts(ax - 4.5, ay - 3.0, ax + 4.5, ay - 1.0);
                    let eq_bot = rect_pts(ax - 4.5, ay + 1.0, ax + 4.5, ay + 3.0);
                    self.draw_boss_card_polygon(
                        player,
                        &arr_clip,
                        ARROW_NEUTRAL_RGB,
                        ARROW_NEUTRAL_ALPHA,
                        None,
                        &eq_top,
                    )?;
                    self.draw_boss_card_polygon(
                        player,
                        &arr_clip,
                        ARROW_NEUTRAL_RGB,
                        ARROW_NEUTRAL_ALPHA,
                        None,
                        &eq_bot,
                    )?;
                }
                self.set_string(player, &format!("{ROOT}.stat{idx}_arrow"), row.arrow_glyph())?;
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

            // 4. Populate up to 5 stat rows (scrubbing NaN/Inf tokens) and hide unused rows.
            for idx in 0..GROUND_LOOT_CARD_MAX_STAT_ROWS {
                let lbl_tf = format!("{ROOT}.stat{idx}_lbl");
                let val_tf = format!("{ROOT}.stat{idx}_val");
                if let Some(row) = desired_body.stat_rows.get(idx) {
                    let clean_val = scrub_hud_stat_text(&row.value_text);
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
                        escape_card_html(&clean_val)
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
                    self.set_string(player, &format!("{ROOT}.stat{idx}_arrow"), "")?;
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

            // 6. Primary (highlighting full-backpack capacity warnings in red `#FF5A5A`, UNVERIFIED)
            //    + optional Hold-to-Equip / Take All prompts & hold bar geometry.
            let is_backpack_full_prompt = desired_body
                .primary_prompt
                .to_ascii_lowercase()
                .contains("full");
            let primary_color = if is_backpack_full_prompt {
                "#FF5A5A"
            } else {
                "#FFFFFF"
            };
            let mut prompt_html = String::new();
            if !desired_body.primary_prompt.is_empty() {
                let _ = write!(
                    prompt_html,
                    "<font face=\"$WillowCompact\" size=\"14\" color=\"{primary_color}\"><b>{}</b></font>",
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
            self.set_number(player, &format!("{ROOT}.prompt_tf._height"), prompt_h)?;
            self.set_string(player, &format!("{ROOT}.prompt_tf.htmlText"), &prompt_html)?;
            self.set_bool(player, &format!("{ROOT}.prompt_tf._visible"), !prompt_html.is_empty())?;
            self.set_bool(player, &format!("{ROOT}.backpackFull"), is_backpack_full_prompt)?;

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

    /// Creates (once) and updates persistent `_root.__ow_denied_toast` for Full-Backpack /
    /// Ammo-Full pickup refusals (Wave 8A #5, AI-assisted (Antigravity / remote zuhuPC worker);
    /// **UNVERIFIED** live layout, colors, and timings).
    ///
    /// Deduplication & coalescing:
    /// - If `_root.__ow_denied_toast` is already visible with the same `dedupe_key`, refreshes
    ///   `remainingSec`, snaps `_alpha` cleanly back to `100.0`, increments `repeatCount`, and
    ///   updates detail text only if it changed — zero clip stacking and zero visibility flicker.
    /// - If a different `dedupe_key` arrives while visible, swaps content cleanly in-place on the
    ///   same single persistent clip (`createdCount` stays `1`).
    pub(super) fn sync_pickup_denied_toast_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
        dedupe_key: &str,
        header: &str,
        detail: &str,
        duration_sec: f32,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_DENIED_TOAST_ROOT_CLIP;
        const TOAST_W: f64 = HUD_DENIED_TOAST_STAGE_RECT[2] - HUD_DENIED_TOAST_STAGE_RECT[0];
        const TOAST_H: f64 = HUD_DENIED_TOAST_STAGE_RECT[3] - HUD_DENIED_TOAST_STAGE_RECT[1];
        const BG_RGB: u32 = 0x160C10;
        const BG_ALPHA: f64 = 93.0;
        const BACKPACK_ACCENT_RGB: u32 = 0xFF4242;
        const AMMO_ACCENT_RGB: u32 = 0xFFB830;

        let clean_header = header.trim();
        let clean_detail = detail.trim();
        if clean_header.is_empty() && clean_detail.is_empty() {
            return Ok(());
        }
        let clean_key = if dedupe_key.trim().is_empty() {
            clean_header.to_ascii_lowercase()
        } else {
            dedupe_key.trim().to_ascii_lowercase()
        };
        let dur = if duration_sec.is_finite() && duration_sec > 0.0 {
            duration_sec.clamp(
                HUD_DENIED_TOAST_MIN_DURATION_SEC,
                HUD_DENIED_TOAST_MAX_DURATION_SEC,
            )
        } else {
            HUD_DENIED_TOAST_DEFAULT_DURATION_SEC
        };

        let existing_name = player
            .get_variable(self.movie, &format!("{ROOT}._name"))
            .ok();
        let clip_exists = matches!(existing_name, Some(AsValue::String(ref s)) if !s.is_empty());

        if !clip_exists {
            if self
                .invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String(ROOT.to_string()),
                        AsValue::Number(HUD_DENIED_TOAST_ROOT_DEPTH),
                    ],
                )
                .is_err()
                || !matches!(
                    player.get_variable(self.movie, &format!("{ROOT}._name")).ok(),
                    Some(AsValue::String(ref s)) if !s.is_empty()
                )
            {
                return Ok(());
            }
            let _ = self.set_number(player, &format!("{ROOT}._x"), HUD_DENIED_TOAST_STAGE_RECT[0]);
            let _ = self.set_number(player, &format!("{ROOT}._y"), HUD_DENIED_TOAST_STAGE_RECT[1]);
            let _ = self.set_number(player, &format!("{ROOT}.createdCount"), 1.0);
            if self
                .invoke_raw(
                    player,
                    &format!("{ROOT}.createEmptyMovieClip"),
                    &[AsValue::String("bg".to_string()), AsValue::Number(1.0)],
                )
                .is_err()
            {
                return Ok(());
            }
            for (name, depth, y, h) in [
                ("header_tf", 2.0, 6.0, 24.0),
                ("detail_tf", 3.0, 30.0, 22.0),
            ] {
                if self
                    .invoke_raw(
                        player,
                        &format!("{ROOT}.createTextField"),
                        &[
                            AsValue::String(name.to_string()),
                            AsValue::Number(depth),
                            AsValue::Number(14.0),
                            AsValue::Number(y),
                            AsValue::Number(TOAST_W - 28.0),
                            AsValue::Number(h),
                        ],
                    )
                    .is_err()
                {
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

        let was_visible = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._visible")).ok(),
            Some(AsValue::Bool(true))
        );
        let prev_key = match player
            .get_variable(self.movie, &format!("{ROOT}.dedupeKey"))
            .ok()
        {
            Some(AsValue::String(s)) => s,
            _ => String::new(),
        };
        let prev_detail = match player
            .get_variable(self.movie, &format!("{ROOT}.detail"))
            .ok()
        {
            Some(AsValue::String(s)) => s,
            _ => String::new(),
        };
        let prev_repeats = match player
            .get_variable(self.movie, &format!("{ROOT}.repeatCount"))
            .ok()
        {
            Some(AsValue::Number(n)) if n.is_finite() && n >= 0.0 => n.round() as u32,
            _ => 0,
        };

        let is_ammo = clean_key.starts_with("ammo_full");
        let kind_str = if is_ammo { "ammo_full" } else { "backpack_full" };
        let accent_rgb = if is_ammo {
            AMMO_ACCENT_RGB
        } else {
            BACKPACK_ACCENT_RGB
        };
        let accent_hex = if is_ammo { "#FFD24C" } else { "#FF5A5A" };

        if was_visible && prev_key == clean_key {
            // Coalesce repeated pickup attempt in-place: refresh timer & bump repeatCount without
            // stacking another banner or flickering `_visible`.
            let next_repeats = prev_repeats.saturating_add(1).max(2);
            self.set_number(player, &format!("{ROOT}.repeatCount"), f64::from(next_repeats))?;
            self.set_number(player, &format!("{ROOT}.durationSec"), f64::from(dur))?;
            self.set_number(player, &format!("{ROOT}.remainingSec"), f64::from(dur))?;
            self.set_number(player, &format!("{ROOT}._alpha"), 100.0)?;
            if prev_detail != clean_detail {
                let detail_html = format!(
                    "<p align=\"center\"><font face=\"$WillowBody\" size=\"13\" color=\"#EEF6FF\">{}</font></p>",
                    escape_card_html(clean_detail)
                );
                self.set_string(player, &format!("{ROOT}.detail"), clean_detail)?;
                self.set_string(player, &format!("{ROOT}.detail_tf.htmlText"), &detail_html)?;
            }
            self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(dur);
            return Ok(());
        }

        // Redraw chamfered banner backing inside persistent `bg` clip.
        let bg_clip = format!("{ROOT}.bg");
        self.invoke_raw(player, &format!("{bg_clip}.clear"), &[])?;
        let outer_pts = [
            (0.0, 0.0),
            (TOAST_W - 10.0, 0.0),
            (TOAST_W, 10.0),
            (TOAST_W, TOAST_H),
            (10.0, TOAST_H),
            (0.0, TOAST_H - 10.0),
        ];
        self.draw_boss_card_polygon(
            player,
            &bg_clip,
            BG_RGB,
            BG_ALPHA,
            Some((1.5, accent_rgb, 96.0)),
            &outer_pts,
        )?;
        let top_bar = [(0.0, 0.0), (TOAST_W - 10.0, 0.0), (TOAST_W - 10.0, 3.5), (0.0, 3.5)];
        self.draw_boss_card_polygon(player, &bg_clip, accent_rgb, 100.0, None, &top_bar)?;
        let left_bar = [(0.0, 0.0), (4.5, 0.0), (4.5, TOAST_H - 10.0), (0.0, TOAST_H - 10.0)];
        self.draw_boss_card_polygon(player, &bg_clip, accent_rgb, 100.0, None, &left_bar)?;

        let header_html = format!(
            "<p align=\"center\"><font face=\"$WillowCompact\" size=\"17\" color=\"{accent_hex}\"><b>{}</b></font></p>",
            escape_card_html(clean_header)
        );
        let detail_html = format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"13\" color=\"#EEF6FF\">{}</font></p>",
            escape_card_html(clean_detail)
        );
        self.set_string(player, &format!("{ROOT}.header_tf.htmlText"), &header_html)?;
        self.set_string(player, &format!("{ROOT}.detail_tf.htmlText"), &detail_html)?;
        self.set_bool(player, &format!("{ROOT}.detail_tf._visible"), !clean_detail.is_empty())?;
        self.set_string(player, &format!("{ROOT}.kind"), kind_str)?;
        self.set_string(player, &format!("{ROOT}.dedupeKey"), &clean_key)?;
        self.set_string(player, &format!("{ROOT}.header"), clean_header)?;
        self.set_string(player, &format!("{ROOT}.detail"), clean_detail)?;
        self.set_number(player, &format!("{ROOT}.repeatCount"), 1.0)?;
        self.set_number(player, &format!("{ROOT}.durationSec"), f64::from(dur))?;
        self.set_number(player, &format!("{ROOT}.remainingSec"), f64::from(dur))?;
        self.set_number(player, &format!("{ROOT}._alpha"), 100.0)?;
        self.set_bool(player, &format!("{ROOT}._visible"), true)?;
        self.oneshot_anim_remaining_sec = self.oneshot_anim_remaining_sec.max(dur);
        Ok(())
    }

    /// Advances `_root.__ow_denied_toast` lifetime decay by `delta_seconds` during
    /// [`Self::sync_after_advance`]. Issues zero AVM1 writes when no denied toast is visible so
    /// steady idle HUD frames retain 0 AVM1 churn (**UNVERIFIED** fade curve).
    pub(super) fn tick_denied_toast_decay(
        &mut self,
        player: &mut RuffleMoviePlayer,
        delta_seconds: f32,
    ) -> Result<(), MovieError> {
        if !delta_seconds.is_finite() || delta_seconds <= 0.0 {
            return Ok(());
        }
        const ROOT: &str = HUD_DENIED_TOAST_ROOT_CLIP;
        let visible = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._visible")).ok(),
            Some(AsValue::Bool(true))
        );
        if !visible {
            return Ok(());
        }
        let rem = match player
            .get_variable(self.movie, &format!("{ROOT}.remainingSec"))
            .ok()
        {
            Some(AsValue::Number(n)) if n.is_finite() => n as f32,
            _ => 0.0,
        };
        let next_rem = (rem - delta_seconds).max(0.0);
        if next_rem <= 0.0 {
            self.hide_denied_toast_clip(player)?;
            return Ok(());
        }
        self.set_number(player, &format!("{ROOT}.remainingSec"), f64::from(next_rem))?;
        let fade_window = HUD_DENIED_TOAST_FADE_OUT_SEC;
        let target_alpha = if next_rem < fade_window && fade_window > 0.0 {
            (f64::from(next_rem / fade_window) * 100.0).clamp(0.0, 100.0)
        } else {
            100.0
        };
        let cur_alpha = match player
            .get_variable(self.movie, &format!("{ROOT}._alpha"))
            .ok()
        {
            Some(AsValue::Number(n)) if n.is_finite() => n,
            _ => 100.0,
        };
        if (cur_alpha - target_alpha).abs() >= 0.5 {
            self.set_number(player, &format!("{ROOT}._alpha"), target_alpha)?;
        }
        Ok(())
    }

    /// Mirrors Full-Backpack / Ammo-Full `Bl2HudState::status_toast` messages onto
    /// `_root.__ow_denied_toast` with diff-skip so identical status_toast frames never churn AVM1,
    /// and hides the denied toast cleanly during boss intro cards or pre-ECHO boot (**UNVERIFIED**).
    pub(super) fn sync_denied_toast_from_state(
        &mut self,
        player: &mut RuffleMoviePlayer,
        status_toast: Option<&str>,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_DENIED_TOAST_ROOT_CLIP;
        if !allow_visible {
            let visible = matches!(
                player.get_variable(self.movie, &format!("{ROOT}._visible")).ok(),
                Some(AsValue::Bool(true))
            );
            if visible {
                self.hide_denied_toast_clip(player)?;
            }
            return Ok(());
        }
        let Some(raw) = status_toast.map(str::trim).filter(|s| !s.is_empty()) else {
            // Clear `lastStatusToast` only if previously non-empty so subsequent identical denied
            // attempts re-trigger/refresh cleanly while idle frames issue 0 AVM1 calls.
            if matches!(
                player
                    .get_variable(self.movie, &format!("{ROOT}.lastStatusToast"))
                    .ok(),
                Some(AsValue::String(ref s)) if !s.is_empty()
            ) {
                self.set_string(player, &format!("{ROOT}.lastStatusToast"), "")?;
            }
            return Ok(());
        };
        let Some((dedupe_key, header, detail)) = parse_pickup_denied_status_toast(raw) else {
            return Ok(());
        };
        let already_synced = matches!(
            player
                .get_variable(self.movie, &format!("{ROOT}.lastStatusToast"))
                .ok(),
            Some(AsValue::String(ref prev)) if prev == raw
        );
        if already_synced {
            return Ok(());
        }
        self.sync_pickup_denied_toast_clip(
            player,
            &dedupe_key,
            &header,
            &detail,
            HUD_DENIED_TOAST_DEFAULT_DURATION_SEC,
        )?;
        self.set_string(player, &format!("{ROOT}.lastStatusToast"), raw)?;
        Ok(())
    }

    /// Reads `(header, detail, remaining_sec, repeat_count)` from `_root.__ow_denied_toast` when
    /// visible and unexpired.
    pub(super) fn read_active_denied_toast(
        &self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<Option<(String, String, f32, u32)>, MovieError> {
        const ROOT: &str = HUD_DENIED_TOAST_ROOT_CLIP;
        let visible = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._visible"))?,
            AsValue::Bool(true)
        );
        if !visible {
            return Ok(None);
        }
        let rem = match player.get_variable(self.movie, &format!("{ROOT}.remainingSec"))? {
            AsValue::Number(n) if n.is_finite() && n > 0.0 => n as f32,
            _ => return Ok(None),
        };
        let header = match player.get_variable(self.movie, &format!("{ROOT}.header"))? {
            AsValue::String(s) => s,
            _ => String::new(),
        };
        let detail = match player.get_variable(self.movie, &format!("{ROOT}.detail"))? {
            AsValue::String(s) => s,
            _ => String::new(),
        };
        let repeats = match player.get_variable(self.movie, &format!("{ROOT}.repeatCount"))? {
            AsValue::Number(n) if n.is_finite() && n >= 1.0 => n.round() as u32,
            _ => 1,
        };
        Ok(Some((header, detail, rem, repeats)))
    }

    /// Hides and resets `_root.__ow_denied_toast` cleanly when expired or dismissed.
    pub(super) fn hide_denied_toast_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_DENIED_TOAST_ROOT_CLIP;
        let exists = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._name")).ok(),
            Some(AsValue::String(ref s)) if !s.is_empty()
        );
        if !exists {
            return Ok(());
        }
        self.set_bool(player, &format!("{ROOT}._visible"), false)?;
        self.set_number(player, &format!("{ROOT}._alpha"), 0.0)?;
        self.set_number(player, &format!("{ROOT}.remainingSec"), 0.0)?;
        self.set_number(player, &format!("{ROOT}.repeatCount"), 0.0)?;
        self.set_string(player, &format!("{ROOT}.dedupeKey"), "")?;
        Ok(())
    }

    /// Creates (once) and updates persistent `_root.__ow_hud_toast` from the active
    /// [`HudToastItem`] of [`HudToastQueue`] (Wave 13 #5; **UNVERIFIED** live layout/timings).
    ///
    /// Diff-skips identical `(id, quantized_alpha_pct, visible)` states so idle/unchanged frames
    /// emit zero AVM1 bridge calls, and hides cleanly when `item` is `None` or `!allow_visible`.
    pub(super) fn sync_hud_toast_item(
        &mut self,
        player: &mut RuffleMoviePlayer,
        item: Option<&HudToastItem>,
        allow_visible: bool,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_TOAST_ROOT_CLIP;
        const TOAST_W: f64 = HUD_TOAST_STAGE_RECT[2] - HUD_TOAST_STAGE_RECT[0];
        const TOAST_H: f64 = HUD_TOAST_STAGE_RECT[3] - HUD_TOAST_STAGE_RECT[1];
        const BG_RGB: u32 = 0x0C141C;
        const BG_ALPHA: f64 = 92.0;

        let visible_item = if allow_visible {
            item.filter(|it| {
                !it.is_expired()
                    && !(it.kind == HudToastKind::AreaDiscovery
                        && self.p1_keys.contains("WorldDiscovery"))
            })
        } else {
            None
        };
        let Some(active) = visible_item else {
            if self.last_hud_toast_visible != Some(false) {
                self.hide_hud_toast_clip(player)?;
            }
            return Ok(());
        };

        let alpha_pct_f64 = (f64::from(active.alpha()) * 100.0).clamp(0.0, 100.0);
        let alpha_pct_q = alpha_pct_f64.round() as u32;
        if self.last_hud_toast_visible == Some(true)
            && self.last_hud_toast_id == Some(active.id)
            && self.last_hud_toast_alpha_pct == Some(alpha_pct_q)
        {
            return Ok(());
        }

        let same_item =
            self.last_hud_toast_visible == Some(true) && self.last_hud_toast_id == Some(active.id);
        if same_item {
            self.set_number(player, &format!("{ROOT}._alpha"), alpha_pct_f64)?;
            self.set_number(
                player,
                &format!("{ROOT}.remainingSec"),
                f64::from(active.remaining_sec()),
            )?;
            self.last_hud_toast_alpha_pct = Some(alpha_pct_q);
            return Ok(());
        }

        let existing_name = player
            .get_variable(self.movie, &format!("{ROOT}._name"))
            .ok();
        let clip_exists = matches!(existing_name, Some(AsValue::String(ref s)) if !s.is_empty());
        if !clip_exists {
            if self
                .invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String(ROOT.to_string()),
                        AsValue::Number(HUD_TOAST_ROOT_DEPTH),
                    ],
                )
                .is_err()
                || !matches!(
                    player.get_variable(self.movie, &format!("{ROOT}._name")).ok(),
                    Some(AsValue::String(ref s)) if !s.is_empty()
                )
            {
                return Ok(());
            }
            let _ = self.set_number(player, &format!("{ROOT}._x"), HUD_TOAST_STAGE_RECT[0]);
            let _ = self.set_number(player, &format!("{ROOT}._y"), HUD_TOAST_STAGE_RECT[1]);
            let _ = self.set_number(player, &format!("{ROOT}.createdCount"), 1.0);
            if self
                .invoke_raw(
                    player,
                    &format!("{ROOT}.createEmptyMovieClip"),
                    &[AsValue::String("bg".to_string()), AsValue::Number(1.0)],
                )
                .is_err()
            {
                return Ok(());
            }
            for (name, depth, y, h) in [
                ("header_tf", 2.0, 6.0, 26.0),
                ("detail_tf", 3.0, 32.0, 22.0),
            ] {
                if self
                    .invoke_raw(
                        player,
                        &format!("{ROOT}.createTextField"),
                        &[
                            AsValue::String(name.to_string()),
                            AsValue::Number(depth),
                            AsValue::Number(14.0),
                            AsValue::Number(y),
                            AsValue::Number(TOAST_W - 28.0),
                            AsValue::Number(h),
                        ],
                    )
                    .is_err()
                {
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

        let accent_rgb = hud_toast_accent_rgb(active.kind);
        let accent_hex = active.kind.accent_color_hex();
        let kind_name = hud_toast_kind_name(active.kind);
        let title_clean = sanitize_hud_toast_text(&active.title, HUD_TOAST_MAX_TEXT_CHARS);
        let detail_clean = active
            .detail
            .as_deref()
            .map(|d| sanitize_hud_toast_text(d, HUD_TOAST_MAX_TEXT_CHARS))
            .unwrap_or_default();

        let bg_clip = format!("{ROOT}.bg");
        self.invoke_raw(player, &format!("{bg_clip}.clear"), &[])?;
        let outer_pts = [
            (0.0, 0.0),
            (TOAST_W - 10.0, 0.0),
            (TOAST_W, 10.0),
            (TOAST_W, TOAST_H),
            (10.0, TOAST_H),
            (0.0, TOAST_H - 10.0),
        ];
        self.draw_boss_card_polygon(
            player,
            &bg_clip,
            BG_RGB,
            BG_ALPHA,
            Some((1.5, accent_rgb, 96.0)),
            &outer_pts,
        )?;
        let top_bar = [(0.0, 0.0), (TOAST_W - 10.0, 0.0), (TOAST_W - 10.0, 3.5), (0.0, 3.5)];
        self.draw_boss_card_polygon(player, &bg_clip, accent_rgb, 100.0, None, &top_bar)?;
        let left_bar = [(0.0, 0.0), (4.5, 0.0), (4.5, TOAST_H - 10.0), (0.0, TOAST_H - 10.0)];
        self.draw_boss_card_polygon(player, &bg_clip, accent_rgb, 100.0, None, &left_bar)?;

        let header_html = format!(
            "<p align=\"center\"><font face=\"$WillowCompact\" size=\"19\" color=\"{accent_hex}\"><b>{}</b></font></p>",
            escape_card_html(&title_clean)
        );
        let detail_html = format!(
            "<p align=\"center\"><font face=\"$WillowBody\" size=\"14\" color=\"#EFFBFF\">{}</font></p>",
            escape_card_html(&detail_clean)
        );
        self.set_string(player, &format!("{ROOT}.header_tf.htmlText"), &header_html)?;
        self.set_string(player, &format!("{ROOT}.detail_tf.htmlText"), &detail_html)?;
        self.set_bool(player, &format!("{ROOT}.detail_tf._visible"), !detail_clean.is_empty())?;
        self.set_string(player, &format!("{ROOT}.kind"), kind_name)?;
        self.set_string(player, &format!("{ROOT}.accentHex"), accent_hex)?;
        self.set_string(player, &format!("{ROOT}.title"), &title_clean)?;
        self.set_string(player, &format!("{ROOT}.detail"), &detail_clean)?;
        self.set_number(
            player,
            &format!("{ROOT}.durationSec"),
            f64::from(active.duration_sec),
        )?;
        self.set_number(
            player,
            &format!("{ROOT}.remainingSec"),
            f64::from(active.remaining_sec()),
        )?;
        self.set_number(player, &format!("{ROOT}._alpha"), alpha_pct_f64)?;
        self.set_bool(player, &format!("{ROOT}._visible"), true)?;
        self.oneshot_anim_remaining_sec =
            self.oneshot_anim_remaining_sec.max(active.remaining_sec());
        self.last_hud_toast_id = Some(active.id);
        self.last_hud_toast_alpha_pct = Some(alpha_pct_q);
        self.last_hud_toast_visible = Some(true);
        Ok(())
    }

    /// Reads `(kind_name, title, detail, alpha_01, remaining_sec)` from `_root.__ow_hud_toast`
    /// when visible and unexpired.
    pub(super) fn read_active_hud_toast(
        &self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<Option<(String, String, String, f32, f32)>, MovieError> {
        const ROOT: &str = HUD_TOAST_ROOT_CLIP;
        let visible = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._visible"))?,
            AsValue::Bool(true)
        );
        if !visible {
            return Ok(None);
        }
        let rem = match player.get_variable(self.movie, &format!("{ROOT}.remainingSec"))? {
            AsValue::Number(n) if n.is_finite() && n > 0.0 => n as f32,
            _ => return Ok(None),
        };
        let alpha_01 = match player.get_variable(self.movie, &format!("{ROOT}._alpha"))? {
            AsValue::Number(n) if n.is_finite() => (n / 100.0).clamp(0.0, 1.0) as f32,
            _ => 1.0,
        };
        let kind = match player.get_variable(self.movie, &format!("{ROOT}.kind"))? {
            AsValue::String(s) => s,
            _ => String::new(),
        };
        let title = match player.get_variable(self.movie, &format!("{ROOT}.title"))? {
            AsValue::String(s) => s,
            _ => String::new(),
        };
        let detail = match player.get_variable(self.movie, &format!("{ROOT}.detail"))? {
            AsValue::String(s) => s,
            _ => String::new(),
        };
        Ok(Some((kind, title, detail, alpha_01, rem)))
    }

    /// Hides and resets `_root.__ow_hud_toast` cleanly when empty, expired, or suppressed.
    pub(super) fn hide_hud_toast_clip(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        const ROOT: &str = HUD_TOAST_ROOT_CLIP;
        let exists = matches!(
            player.get_variable(self.movie, &format!("{ROOT}._name")).ok(),
            Some(AsValue::String(ref s)) if !s.is_empty()
        );
        if exists {
            self.set_bool(player, &format!("{ROOT}._visible"), false)?;
            self.set_number(player, &format!("{ROOT}._alpha"), 0.0)?;
            self.set_number(player, &format!("{ROOT}.remainingSec"), 0.0)?;
            self.set_string(player, &format!("{ROOT}.kind"), "")?;
            self.set_string(player, &format!("{ROOT}.title"), "")?;
            self.set_string(player, &format!("{ROOT}.detail"), "")?;
        }
        self.last_hud_toast_id = None;
        self.last_hud_toast_alpha_pct = None;
        self.last_hud_toast_visible = Some(false);
        Ok(())
    }

    pub(super) fn sync_training_text(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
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

    pub(super) fn sync_cash_delta(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        if self.cash_closing {
            if self.p1_keys.contains("slotmachine") {
                self.goto_and_play_label(player, Some("p1.slotmachine"), "out")?;
            }
            if self.p1_keys.contains("moneyRemoval") {
                self.set_bool(player, "p1.moneyRemoval._visible", false)?;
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
            self.goto_and_play_label(player, Some("p1.moneyRemoval"), "in")?;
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

    pub(super) fn apply_mission_tracker(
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
    pub(super) fn apply_mission_module_text(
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
    pub(super) fn reconcile_mission_bkgd_widths_after_advance(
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

    pub(super) fn apply_bar_target(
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

    pub(super) fn set_text_field(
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

    pub(super) fn goto_and_stop_frame(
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

    pub(super) fn goto_and_stop_label(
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

    pub(super) fn goto_and_play_frame(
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

    pub(super) fn goto_and_play_label(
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

    pub(super) fn invoke_raw(
        &mut self,
        player: &mut RuffleMoviePlayer,
        method: &str,
        args: &[AsValue],
    ) -> Result<(), MovieError> {
        let _ = player.invoke(self.movie, method, args)?;
        self.avm_calls_total += 1;
        Ok(())
    }

    pub(super) fn set_string(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: &str,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::String(value.to_string()))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    pub(super) fn delete_var(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
    ) -> Result<bool, MovieError> {
        let deleted = player.delete_variable(self.movie, path)?;
        self.avm_calls_total += 1;
        Ok(deleted)
    }

    pub(super) fn set_bool(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: bool,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Bool(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    pub(super) fn set_number(
        &mut self,
        player: &mut RuffleMoviePlayer,
        path: &str,
        value: f64,
    ) -> Result<(), MovieError> {
        player.set_variable(self.movie, path, AsValue::Number(value))?;
        self.avm_calls_total += 1;
        Ok(())
    }

    pub(super) fn get_number(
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

    pub(super) fn get_string(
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

    /// Projects up to [`crate::overlay::MAX_WORLD_MISSION_MARKERS`] 3D world-space mission markers
    /// into a shared [`crate::overlay::WorldMissionMarkerSync`] snapshot so Scaleform HUD and the
    /// fallback 2D overlay consume one source of truth
    /// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
    pub fn build_world_mission_marker_sync(
        width: u32,
        height: u32,
        vp: &crate::frame::Mat4,
        markers: &[crate::overlay::WorldMissionMarker],
    ) -> crate::overlay::WorldMissionMarkerSync {
        crate::overlay::project_world_mission_markers(width, height, vp, markers)
    }

    /// Synchronizes projected 3D world-space mission markers (`!`, `?`, active/optional diamonds)
    /// into `_root.__ow_mission_markers` using safe bounded AS2 properties, returning both the
    /// [`crate::overlay::WorldMissionMarkerSync`] snapshot and `true` iff quantized marker state
    /// (2 px screen coords) actually changed since the previous push.
    pub fn sync_world_mission_markers_checked(
        &mut self,
        player: &mut RuffleMoviePlayer,
        width: u32,
        height: u32,
        vp: &crate::frame::Mat4,
        markers: &[crate::overlay::WorldMissionMarker],
    ) -> Result<(crate::overlay::WorldMissionMarkerSync, bool), MovieError> {
        const ROOT: &str = "__ow_mission_markers";
        const ROOT_DEPTH: f64 = 19_260.0;

        let sync = Self::build_world_mission_marker_sync(width, height, vp, markers);
        let count = sync
            .markers
            .len()
            .min(crate::overlay::MAX_WORLD_MISSION_MARKERS);
        let movie_instance_id = player.movie_instance_id(self.movie);
        let mut dirty_state = overlay_sync_dirty_state(movie_instance_id);

        if count == 0 {
            if dirty_state.mission_markers_cleared {
                return Ok((sync, false));
            }
            let changed = self.clear_world_mission_markers_checked(player)?;
            return Ok((sync, changed));
        }

        let quantized_hash = hash_quantized_mission_markers(&sync);
        if !dirty_state.mission_markers_cleared
            && dirty_state.last_mission_markers_hash == Some(quantized_hash)
        {
            return Ok((sync, false));
        }

        let serialized = sync.to_serialized_string();

        // Create persistent container clip once if missing; tolerate minimal SWFs without
        // dynamic MovieClip creation by falling back cleanly to root-level vars.
        let use_clip = match dirty_state.mission_markers_use_clip {
            Some(cached) => cached,
            None => {
                let exists = player
                    .get_variable(self.movie, ROOT)
                    .ok()
                    .is_some_and(|v| !matches!(v, AsValue::Undefined | AsValue::Null));
                let created = exists
                    || self
                        .invoke_raw(
                            player,
                            "createEmptyMovieClip",
                            &[AsValue::String(ROOT.to_string()), AsValue::Number(ROOT_DEPTH)],
                        )
                        .is_ok();
                dirty_state.mission_markers_use_clip = Some(created);
                created
            }
        };

        if use_clip {
            let _ = self.set_bool(player, &format!("{ROOT}._visible"), true);
            self.set_number(player, &format!("{ROOT}.count"), count as f64)?;
            self.set_string(player, &format!("{ROOT}.serialized"), &serialized)?;
            for i in 0..crate::overlay::MAX_WORLD_MISSION_MARKERS {
                let prefix = format!("{ROOT}.s{i}_");
                if let Some(m) = sync.markers.get(i) {
                    self.set_bool(player, &format!("{prefix}visible"), true)?;
                    self.set_string(player, &format!("{prefix}kind"), m.kind.as_token())?;
                    self.set_string(player, &format!("{prefix}glyph"), m.kind.glyph())?;
                    self.set_number(player, &format!("{prefix}x"), f64::from(m.screen_x))?;
                    self.set_number(player, &format!("{prefix}y"), f64::from(m.screen_y))?;
                    self.set_number(player, &format!("{prefix}dist_m"), f64::from(m.distance_m))?;
                    self.set_bool(player, &format!("{prefix}on_screen"), m.on_screen)?;
                    self.set_bool(player, &format!("{prefix}behind"), m.behind_camera)?;
                    self.set_bool(player, &format!("{prefix}clamped"), m.clamped_to_edge)?;
                    self.set_number(player, &format!("{prefix}scale"), f64::from(m.scale))?;
                    self.set_number(player, &format!("{prefix}alpha"), f64::from(m.alpha))?;
                    self.set_string(
                        player,
                        &format!("{prefix}label"),
                        m.label.as_deref().unwrap_or(""),
                    )?;
                } else {
                    let _ = self.set_bool(player, &format!("{prefix}visible"), false);
                }
            }
        } else {
            self.set_number(player, "__ow_mission_markers_count", count as f64)?;
            self.set_string(player, "__ow_mission_markers_serialized", &serialized)?;
        }

        dirty_state.last_mission_markers_hash = Some(quantized_hash);
        dirty_state.mission_markers_cleared = false;
        update_overlay_sync_dirty_state(movie_instance_id, dirty_state);
        Ok((sync, true))
    }

    /// Synchronizes projected 3D world-space mission markers (`!`, `?`, active/optional diamonds)
    /// into `_root.__ow_mission_markers` using safe bounded AS2 properties and returns the exact
    /// [`crate::overlay::WorldMissionMarkerSync`] snapshot for fallback overlay rendering
    /// (Wave 14 #5; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
    pub fn sync_world_mission_markers(
        &mut self,
        player: &mut RuffleMoviePlayer,
        width: u32,
        height: u32,
        vp: &crate::frame::Mat4,
        markers: &[crate::overlay::WorldMissionMarker],
    ) -> Result<crate::overlay::WorldMissionMarkerSync, MovieError> {
        self.sync_world_mission_markers_checked(player, width, height, vp, markers)
            .map(|(sync, _changed)| sync)
    }

    /// Hides `_root.__ow_mission_markers` and zeroes its marker count cleanly, returning `true`
    /// iff markers were previously active (no-op with 0 AVM1 calls when already cleared).
    pub fn clear_world_mission_markers_checked(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<bool, MovieError> {
        const ROOT: &str = "__ow_mission_markers";
        let movie_instance_id = player.movie_instance_id(self.movie);
        let mut dirty_state = overlay_sync_dirty_state(movie_instance_id);
        if dirty_state.mission_markers_cleared {
            return Ok(false);
        }
        if dirty_state.mission_markers_use_clip == Some(false) {
            let _ = self.set_number(player, "__ow_mission_markers_count", 0.0);
            let _ = self.set_string(player, "__ow_mission_markers_serialized", "");
        } else {
            let _ = self.set_bool(player, &format!("{ROOT}._visible"), false);
            let _ = self.set_number(player, &format!("{ROOT}.count"), 0.0);
            let _ = self.set_string(player, &format!("{ROOT}.serialized"), "");
            for i in 0..crate::overlay::MAX_WORLD_MISSION_MARKERS {
                let _ = self.set_bool(player, &format!("{ROOT}.s{i}_visible"), false);
            }
        }
        dirty_state.mission_markers_cleared = true;
        dirty_state.last_mission_markers_hash = None;
        update_overlay_sync_dirty_state(movie_instance_id, dirty_state);
        Ok(true)
    }

    /// Hides `_root.__ow_mission_markers` and zeroes its marker count cleanly
    /// (Wave 14 #5; **UNVERIFIED** host HUD stand-in).
    pub fn clear_world_mission_markers(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<(), MovieError> {
        self.clear_world_mission_markers_checked(player).map(|_| ())
    }

    /// Synchronizes 1–2 simultaneous boss health/shield/status bars into `_root.__ow_boss_bar`,
    /// returning `(active_count, changed)` where `changed` is `false` when quantized boss bar
    /// state matches the previous push (zero redundant AVM1 calls).
    pub fn sync_boss_bars_checked(
        &mut self,
        player: &mut RuffleMoviePlayer,
        player_level: u32,
        bosses: &[crate::overlay::BossHealthBarView],
    ) -> Result<(usize, bool), MovieError> {
        let active = Self::sanitize_boss_bars_for_sync(bosses);
        let count = active.len().min(crate::overlay::MAX_BOSS_HEALTH_BARS);
        let movie_instance_id = player.movie_instance_id(self.movie);
        let mut dirty_state = overlay_sync_dirty_state(movie_instance_id);

        if count == 0 {
            if dirty_state.boss_bars_cleared {
                return Ok((0, false));
            }
            let changed = self.clear_boss_bars_checked(player)?;
            return Ok((0, changed));
        }

        let quantized_hash = hash_quantized_boss_bars(player_level, &active);
        if !dirty_state.boss_bars_cleared
            && dirty_state.last_boss_bars_hash == Some(quantized_hash)
        {
            return Ok((count, false));
        }

        let serialized = active
            .iter()
            .map(|b| b.to_serialized_token(player_level))
            .collect::<Vec<_>>()
            .join(";");

        let use_clip = match dirty_state.boss_bars_use_clip {
            Some(cached) => cached,
            None => {
                let exists = player
                    .get_variable(self.movie, HUD_BOSS_BAR_ROOT_CLIP)
                    .ok()
                    .is_some_and(|v| !matches!(v, AsValue::Undefined | AsValue::Null));
                let created = exists
                    || self
                        .invoke_raw(
                            player,
                            "createEmptyMovieClip",
                            &[
                                AsValue::String(HUD_BOSS_BAR_ROOT_CLIP.to_string()),
                                AsValue::Number(HUD_BOSS_BAR_ROOT_DEPTH),
                            ],
                        )
                        .is_ok();
                dirty_state.boss_bars_use_clip = Some(created);
                created
            }
        };

        if use_clip {
            let _ = self.set_bool(player, &format!("{HUD_BOSS_BAR_ROOT_CLIP}._visible"), true);
            self.set_number(
                player,
                &format!("{HUD_BOSS_BAR_ROOT_CLIP}.count"),
                count as f64,
            )?;
            self.set_number(
                player,
                &format!("{HUD_BOSS_BAR_ROOT_CLIP}.player_level"),
                f64::from(player_level.max(1)),
            )?;
            self.set_string(
                player,
                &format!("{HUD_BOSS_BAR_ROOT_CLIP}.serialized"),
                &serialized,
            )?;
            for i in 0..crate::overlay::MAX_BOSS_HEALTH_BARS {
                let prefix = format!("{HUD_BOSS_BAR_ROOT_CLIP}.s{i}_");
                if let Some(boss) = active.get(i) {
                    let aff_tags = boss
                        .active_afflictions()
                        .into_iter()
                        .map(crate::overlay::BossAfflictionKind::tag)
                        .collect::<Vec<_>>()
                        .join(",");
                    self.set_bool(player, &format!("{prefix}visible"), true)?;
                    self.set_string(player, &format!("{prefix}name"), &boss.display_name)?;
                    self.set_number(player, &format!("{prefix}level"), f64::from(boss.level))?;
                    self.set_bool(
                        player,
                        &format!("{prefix}skull"),
                        boss.is_skull_danger(player_level),
                    )?;
                    self.set_number(
                        player,
                        &format!("{prefix}health_frac"),
                        f64::from(boss.health_frac),
                    )?;
                    self.set_number(
                        player,
                        &format!("{prefix}trail_frac"),
                        f64::from(boss.trail_frac),
                    )?;
                    self.set_bool(player, &format!("{prefix}has_shield"), boss.has_shield)?;
                    self.set_number(
                        player,
                        &format!("{prefix}shield_frac"),
                        f64::from(boss.shield_frac),
                    )?;
                    self.set_number(
                        player,
                        &format!("{prefix}shield_trail_frac"),
                        f64::from(boss.shield_trail_frac),
                    )?;
                    self.set_bool(player, &format!("{prefix}burning"), boss.burning)?;
                    self.set_bool(player, &format!("{prefix}shock"), boss.electrocuted)?;
                    self.set_bool(player, &format!("{prefix}corrode"), boss.corroding)?;
                    self.set_bool(player, &format!("{prefix}slag"), boss.slagged)?;
                    self.set_bool(player, &format!("{prefix}phaselocked"), boss.phaselocked)?;
                    self.set_string(player, &format!("{prefix}afflictions"), &aff_tags)?;
                    let proc_mask = ElementalProcMask::from_boss_flags(
                        boss.burning,
                        boss.electrocuted,
                        boss.corroding,
                        boss.slagged,
                    );
                    self.set_number(
                        player,
                        &format!("{prefix}proc_mask"),
                        f64::from(proc_mask.bits()),
                    )?;
                    self.set_string(
                        player,
                        &format!("{prefix}proc_tokens"),
                        &proc_mask.to_serialized_tokens(),
                    )?;
                } else {
                    let _ = self.set_bool(player, &format!("{prefix}visible"), false);
                    let _ = self.set_number(player, &format!("{prefix}proc_mask"), 0.0);
                    let _ = self.set_string(player, &format!("{prefix}proc_tokens"), "");
                }
            }
        } else {
            self.set_number(player, "__ow_boss_bar_count", count as f64)?;
            self.set_string(player, "__ow_boss_bar_serialized", &serialized)?;
        }

        dirty_state.last_boss_bars_hash = Some(quantized_hash);
        dirty_state.boss_bars_cleared = false;
        update_overlay_sync_dirty_state(movie_instance_id, dirty_state);
        Ok((count, true))
    }

    /// Synchronizes 1–2 simultaneous boss health/shield/status bars (such as Boom & Bewm) into
    /// bounded Scaleform `_root.__ow_boss_bar` using safe AS2 properties, returning the active
    /// synced boss count (`0..=2`). Falls back cleanly to root-level vars on minimal synthetic
    /// SWFs without `createEmptyMovieClip`
    /// (Wave 20 #3; AI-assisted (Antigravity / Gemini Helium); **UNVERIFIED** host HUD stand-in).
    pub fn sync_boss_bars(
        &mut self,
        player: &mut RuffleMoviePlayer,
        player_level: u32,
        bosses: &[crate::overlay::BossHealthBarView],
    ) -> Result<usize, MovieError> {
        self.sync_boss_bars_checked(player, player_level, bosses)
            .map(|(count, _changed)| count)
    }

    /// Hides `_root.__ow_boss_bar` and zeroes its active count cleanly, returning `true` iff boss
    /// bars were previously active (no-op with 0 AVM1 calls when already cleared).
    pub fn clear_boss_bars_checked(
        &mut self,
        player: &mut RuffleMoviePlayer,
    ) -> Result<bool, MovieError> {
        let movie_instance_id = player.movie_instance_id(self.movie);
        let mut dirty_state = overlay_sync_dirty_state(movie_instance_id);
        if dirty_state.boss_bars_cleared {
            return Ok(false);
        }
        if dirty_state.boss_bars_use_clip == Some(false) {
            let _ = self.set_number(player, "__ow_boss_bar_count", 0.0);
            let _ = self.set_string(player, "__ow_boss_bar_serialized", "");
        } else {
            let _ = self.set_bool(player, &format!("{HUD_BOSS_BAR_ROOT_CLIP}._visible"), false);
            let _ = self.set_number(player, &format!("{HUD_BOSS_BAR_ROOT_CLIP}.count"), 0.0);
            let _ = self.set_string(player, &format!("{HUD_BOSS_BAR_ROOT_CLIP}.serialized"), "");
            for i in 0..crate::overlay::MAX_BOSS_HEALTH_BARS {
                let prefix = format!("{HUD_BOSS_BAR_ROOT_CLIP}.s{i}_");
                let _ = self.set_bool(player, &format!("{prefix}visible"), false);
                let _ = self.set_number(player, &format!("{prefix}proc_mask"), 0.0);
                let _ = self.set_string(player, &format!("{prefix}proc_tokens"), "");
            }
        }
        dirty_state.boss_bars_cleared = true;
        dirty_state.last_boss_bars_hash = None;
        update_overlay_sync_dirty_state(movie_instance_id, dirty_state);
        Ok(true)
    }

    /// Hides `_root.__ow_boss_bar` and zeroes its active count cleanly
    /// (Wave 20 #3; **UNVERIFIED** host HUD stand-in).
    pub fn clear_boss_bars(&mut self, player: &mut RuffleMoviePlayer) -> Result<(), MovieError> {
        self.clear_boss_bars_checked(player).map(|_| ())
    }

    /// Synchronizes active elemental status proc icon badges beside the native target-enemy
    /// health bar (`p1.ring`) into `_root.__ow_ring_procs` (Wave 37; visual colors/layout
    /// **UNVERIFIED** against running `Borderlands2.exe`).
    pub(super) fn sync_target_enemy_proc_icons(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
        procs: ElementalProcMask,
    ) -> Result<(), MovieError> {
        self.sync_elemental_proc_strip(player, ElementalProcStripTarget::Ring, allow_visible, procs)
    }

    /// Synchronizes active elemental status proc icon badges beside the native dedicated boss
    /// health bar (`p1.bossModule`) into `_root.__ow_boss_procs` (Wave 37; visual colors/layout
    /// **UNVERIFIED** against running `Borderlands2.exe`).
    pub(super) fn sync_boss_enemy_proc_icons(
        &mut self,
        player: &mut RuffleMoviePlayer,
        allow_visible: bool,
        procs: ElementalProcMask,
    ) -> Result<(), MovieError> {
        self.sync_elemental_proc_strip(player, ElementalProcStripTarget::Boss, allow_visible, procs)
    }

    fn sync_elemental_proc_strip(
        &mut self,
        player: &mut RuffleMoviePlayer,
        strip: ElementalProcStripTarget,
        allow_visible: bool,
        raw_procs: ElementalProcMask,
    ) -> Result<(), MovieError> {
        let (root_clip, root_depth, target_bar, origin, badge_size, badge_gap) = match strip {
            ElementalProcStripTarget::Ring => (
                HUD_RING_PROC_ICONS_CLIP,
                HUD_RING_PROC_ICONS_DEPTH,
                "ring",
                HUD_RING_PROC_ICON_ORIGIN,
                HUD_RING_PROC_ICON_SIZE,
                HUD_RING_PROC_ICON_GAP,
            ),
            ElementalProcStripTarget::Boss => (
                HUD_BOSS_PROC_ICONS_CLIP,
                HUD_BOSS_PROC_ICONS_DEPTH,
                "bossModule",
                HUD_BOSS_PROC_ICON_ORIGIN,
                HUD_BOSS_PROC_ICON_SIZE,
                HUD_BOSS_PROC_ICON_GAP,
            ),
        };

        let effective_mask = if allow_visible {
            raw_procs
        } else {
            ElementalProcMask::EMPTY
        };
        let desired_visible = !effective_mask.is_empty();

        let (prev_mask, prev_vis, created, failed) = match strip {
            ElementalProcStripTarget::Ring => (
                self.last.ring_proc_icons_mask,
                self.last.ring_proc_icons_visible,
                self.last.ring_proc_icons_created,
                self.last.ring_proc_icons_failed,
            ),
            ElementalProcStripTarget::Boss => (
                self.last.boss_proc_icons_mask,
                self.last.boss_proc_icons_visible,
                self.last.boss_proc_icons_created,
                self.last.boss_proc_icons_failed,
            ),
        };

        if prev_mask == Some(effective_mask) && prev_vis == Some(desired_visible) {
            return Ok(());
        }

        let layouts = compute_elemental_proc_badge_layouts(
            effective_mask,
            origin,
            badge_size,
            badge_gap,
        );
        let serialized = effective_mask.to_serialized_tokens();
        let count = layouts.len().min(MAX_ELEMENTAL_PROC_ICONS);

        let mut use_clip = created;
        if !use_clip && !failed {
            let exists = player
                .get_variable(self.movie, &format!("{root_clip}._name"))
                .ok()
                .is_some_and(|v| matches!(v, AsValue::String(ref s) if !s.is_empty()));
            if exists {
                use_clip = true;
            } else if desired_visible {
                let invoked = self.invoke_raw(
                    player,
                    "createEmptyMovieClip",
                    &[
                        AsValue::String(root_clip.to_string()),
                        AsValue::Number(root_depth),
                    ],
                );
                let verified = invoked.is_ok()
                    && player
                        .get_variable(self.movie, &format!("{root_clip}._name"))
                        .ok()
                        .is_some_and(|v| matches!(v, AsValue::String(ref s) if !s.is_empty()));
                if verified {
                    use_clip = true;
                    let _ = self.set_string(player, &format!("{root_clip}.target_bar"), target_bar);
                } else {
                    match strip {
                        ElementalProcStripTarget::Ring => {
                            self.last.ring_proc_icons_failed = true;
                        }
                        ElementalProcStripTarget::Boss => {
                            self.last.boss_proc_icons_failed = true;
                        }
                    }
                }
            }
            if use_clip {
                match strip {
                    ElementalProcStripTarget::Ring => {
                        self.last.ring_proc_icons_created = true;
                    }
                    ElementalProcStripTarget::Boss => {
                        self.last.boss_proc_icons_created = true;
                    }
                }
            }
        }

        if use_clip {
            let _ = self.set_bool(player, &format!("{root_clip}._visible"), desired_visible);
            self.set_number(player, &format!("{root_clip}.count"), count as f64)?;
            self.set_number(
                player,
                &format!("{root_clip}.mask"),
                f64::from(effective_mask.bits()),
            )?;
            self.set_string(player, &format!("{root_clip}.serialized"), &serialized)?;
            self.set_string(player, &format!("{root_clip}.target_bar"), target_bar)?;

            for i in 0..MAX_ELEMENTAL_PROC_ICONS {
                let prefix = format!("{root_clip}.s{i}_");
                let slot_path = format!("{root_clip}.slot{i}");
                let bg_path = format!("{slot_path}.bg");
                let prev_kind = match strip {
                    ElementalProcStripTarget::Ring => {
                        self.last.ring_proc_slot_kinds.get(i).copied().flatten()
                    }
                    ElementalProcStripTarget::Boss => {
                        self.last.boss_proc_slot_kinds.get(i).copied().flatten()
                    }
                };

                if let Some(layout) = layouts.get(i) {
                    let kind = layout.kind;
                    let slot_exists = player
                        .get_variable(self.movie, &format!("{slot_path}._name"))
                        .ok()
                        .is_some_and(|v| matches!(v, AsValue::String(ref s) if !s.is_empty()));
                    if !slot_exists {
                        let slot_name = format!("slot{i}");
                        let _ = self.invoke_raw(
                            player,
                            &format!("{root_clip}.createEmptyMovieClip"),
                            &[AsValue::String(slot_name), AsValue::Number((i + 1) as f64)],
                        );
                        let _ = self.invoke_raw(
                            player,
                            &format!("{slot_path}.createEmptyMovieClip"),
                            &[AsValue::String("bg".to_string()), AsValue::Number(1.0)],
                        );
                    }

                    self.set_bool(player, &format!("{prefix}visible"), true)?;
                    self.set_string(player, &format!("{prefix}kind"), kind.token())?;
                    self.set_string(player, &format!("{prefix}short_tag"), kind.short_tag())?;
                    self.set_string(player, &format!("{prefix}label"), kind.label())?;
                    self.set_string(player, &format!("{prefix}color_hex"), kind.color_hex())?;
                    self.set_number(
                        player,
                        &format!("{prefix}color_rgb"),
                        f64::from(kind.color_rgb()),
                    )?;
                    self.set_number(player, &format!("{prefix}x"), layout.x)?;
                    self.set_number(player, &format!("{prefix}y"), layout.y)?;

                    let _ = self.set_bool(player, &format!("{slot_path}._visible"), true);
                    let _ = self.set_number(player, &format!("{slot_path}._x"), layout.x);
                    let _ = self.set_number(player, &format!("{slot_path}._y"), layout.y);
                    let _ = self.set_string(player, &format!("{slot_path}.kind"), kind.token());
                    let _ = self.set_string(player, &format!("{slot_path}.color_hex"), kind.color_hex());
                    let _ = self.set_number(
                        player,
                        &format!("{slot_path}.color_rgb"),
                        f64::from(kind.color_rgb()),
                    );

                    if prev_kind != Some(kind) || !slot_exists {
                        let _ = self.invoke_raw(player, &format!("{bg_path}.clear"), &[]);
                        self.draw_elemental_proc_badge(player, &bg_path, kind, layout.size)?;
                    }
                    match strip {
                        ElementalProcStripTarget::Ring => {
                            if let Some(slot) = self.last.ring_proc_slot_kinds.get_mut(i) {
                                *slot = Some(kind);
                            }
                        }
                        ElementalProcStripTarget::Boss => {
                            if let Some(slot) = self.last.boss_proc_slot_kinds.get_mut(i) {
                                *slot = Some(kind);
                            }
                        }
                    }
                } else {
                    self.set_bool(player, &format!("{prefix}visible"), false)?;
                    self.set_string(player, &format!("{prefix}kind"), "")?;
                    if prev_kind.is_some() {
                        let _ = self.invoke_raw(player, &format!("{bg_path}.clear"), &[]);
                    }
                    let _ = self.set_bool(player, &format!("{slot_path}._visible"), false);
                    match strip {
                        ElementalProcStripTarget::Ring => {
                            if let Some(slot) = self.last.ring_proc_slot_kinds.get_mut(i) {
                                *slot = None;
                            }
                        }
                        ElementalProcStripTarget::Boss => {
                            if let Some(slot) = self.last.boss_proc_slot_kinds.get_mut(i) {
                                *slot = None;
                            }
                        }
                    }
                }
            }
        } else {
            // Fallback for minimal synthetic SWFs without `createEmptyMovieClip`.
            self.set_bool(player, &format!("{root_clip}_visible"), desired_visible)?;
            self.set_number(player, &format!("{root_clip}_count"), count as f64)?;
            self.set_number(
                player,
                &format!("{root_clip}_mask"),
                f64::from(effective_mask.bits()),
            )?;
            self.set_string(player, &format!("{root_clip}_serialized"), &serialized)?;
            self.set_string(player, &format!("{root_clip}_target_bar"), target_bar)?;
            for i in 0..MAX_ELEMENTAL_PROC_ICONS {
                let prefix = format!("{root_clip}_s{i}_");
                if let Some(layout) = layouts.get(i) {
                    let kind = layout.kind;
                    self.set_bool(player, &format!("{prefix}visible"), true)?;
                    self.set_string(player, &format!("{prefix}kind"), kind.token())?;
                    self.set_string(player, &format!("{prefix}short_tag"), kind.short_tag())?;
                    self.set_string(player, &format!("{prefix}color_hex"), kind.color_hex())?;
                    self.set_number(
                        player,
                        &format!("{prefix}color_rgb"),
                        f64::from(kind.color_rgb()),
                    )?;
                    self.set_number(player, &format!("{prefix}x"), layout.x)?;
                    self.set_number(player, &format!("{prefix}y"), layout.y)?;
                } else {
                    self.set_bool(player, &format!("{prefix}visible"), false)?;
                    self.set_string(player, &format!("{prefix}kind"), "")?;
                }
            }
        }

        match strip {
            ElementalProcStripTarget::Ring => {
                self.last.ring_proc_icons_mask = Some(effective_mask);
                self.last.ring_proc_icons_visible = Some(desired_visible);
            }
            ElementalProcStripTarget::Boss => {
                self.last.boss_proc_icons_mask = Some(effective_mask);
                self.last.boss_proc_icons_visible = Some(desired_visible);
            }
        }
        Ok(())
    }

    /// Draws a chamfered dark badge with a colored elemental border and crisp vector glyph
    /// inside `clip_path` using pure arithmetic (zero trig, **UNVERIFIED** visual geometry
    /// against running `Borderlands2.exe`).
    fn draw_elemental_proc_badge(
        &mut self,
        player: &mut RuffleMoviePlayer,
        clip_path: &str,
        kind: ElementalProcKind,
        size: f64,
    ) -> Result<(), MovieError> {
        const BADGE_BG_RGB: u32 = 0x0B0F14;
        const BADGE_BG_ALPHA: f64 = 90.0;
        const BORDER_WIDTH: f64 = 1.5;
        let s = if size.is_finite() && size > 4.0 {
            size
        } else {
            HUD_RING_PROC_ICON_SIZE
        };
        let c = s * 0.18;
        let frame_pts = [
            (c, 0.0),
            (s - c, 0.0),
            (s, c),
            (s, s - c),
            (s - c, s),
            (c, s),
            (0.0, s - c),
            (0.0, c),
        ];
        self.draw_boss_card_polygon(
            player,
            clip_path,
            BADGE_BG_RGB,
            BADGE_BG_ALPHA,
            Some((BORDER_WIDTH, kind.color_rgb(), 100.0)),
            &frame_pts,
        )?;

        let accent = kind.color_rgb();
        let p = |nx: f64, ny: f64| (nx * s, ny * s);
        match kind {
            ElementalProcKind::Fire => {
                // Stylized twin-lick flame + warm inner ember core.
                let outer = [
                    p(0.50, 0.16),
                    p(0.68, 0.42),
                    p(0.74, 0.62),
                    p(0.62, 0.82),
                    p(0.38, 0.82),
                    p(0.26, 0.62),
                    p(0.34, 0.44),
                    p(0.42, 0.50),
                ];
                let core = [
                    p(0.50, 0.42),
                    p(0.60, 0.62),
                    p(0.50, 0.78),
                    p(0.40, 0.62),
                ];
                self.draw_boss_card_polygon(player, clip_path, accent, 100.0, None, &outer)?;
                self.draw_boss_card_polygon(player, clip_path, 0xFFE082, 95.0, None, &core)
            }
            ElementalProcKind::Shock => {
                // Electric zigzag bolt + bright cyan-white core.
                let bolt = [
                    p(0.58, 0.15),
                    p(0.30, 0.54),
                    p(0.50, 0.54),
                    p(0.40, 0.85),
                    p(0.72, 0.44),
                    p(0.52, 0.44),
                ];
                self.draw_boss_card_polygon(
                    player,
                    clip_path,
                    accent,
                    100.0,
                    Some((0.75, 0xD8F6FF, 85.0)),
                    &bolt,
                )
            }
            ElementalProcKind::Corrosive => {
                // Acid hazard droplet + bright highlight core.
                let drop = [
                    p(0.50, 0.16),
                    p(0.72, 0.54),
                    p(0.68, 0.74),
                    p(0.50, 0.84),
                    p(0.32, 0.74),
                    p(0.28, 0.54),
                ];
                let core = [
                    p(0.50, 0.44),
                    p(0.59, 0.62),
                    p(0.50, 0.74),
                    p(0.41, 0.62),
                ];
                self.draw_boss_card_polygon(player, clip_path, accent, 100.0, None, &drop)?;
                self.draw_boss_card_polygon(player, clip_path, 0xC8FFB8, 88.0, None, &core)
            }
            ElementalProcKind::Slag => {
                // Faceted violet slag crystal + bright inner diamond.
                let crystal = [
                    p(0.50, 0.14),
                    p(0.76, 0.38),
                    p(0.76, 0.62),
                    p(0.50, 0.86),
                    p(0.24, 0.62),
                    p(0.24, 0.38),
                ];
                let core = [
                    p(0.50, 0.30),
                    p(0.64, 0.50),
                    p(0.50, 0.70),
                    p(0.36, 0.50),
                ];
                self.draw_boss_card_polygon(player, clip_path, accent, 100.0, None, &crystal)?;
                self.draw_boss_card_polygon(player, clip_path, 0xECC8FF, 92.0, None, &core)
            }
            ElementalProcKind::Explosive => {
                // 4-point starburst diamond.
                let star = [
                    p(0.50, 0.14),
                    p(0.58, 0.42),
                    p(0.86, 0.50),
                    p(0.58, 0.58),
                    p(0.50, 0.86),
                    p(0.42, 0.58),
                    p(0.14, 0.50),
                    p(0.42, 0.42),
                ];
                self.draw_boss_card_polygon(
                    player,
                    clip_path,
                    accent,
                    100.0,
                    Some((0.75, 0xFFF3B8, 90.0)),
                    &star,
                )
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElementalProcStripTarget {
    Ring,
    Boss,
}

fn hud_toast_accent_rgb(kind: HudToastKind) -> u32 {
    match kind {
        HudToastKind::LevelUp => 0xFFD84D,
        HudToastKind::BadassRank => 0x66E3FF,
        HudToastKind::AreaDiscovery => 0x8CE8FF,
        HudToastKind::ChallengeCompleted => 0x78F08A,
        HudToastKind::EridiumPickup => 0xC05CFF,
    }
}

fn hud_toast_kind_name(kind: HudToastKind) -> &'static str {
    match kind {
        HudToastKind::LevelUp => "level_up",
        HudToastKind::BadassRank => "badass_rank",
        HudToastKind::AreaDiscovery => "area_discovery",
        HudToastKind::ChallengeCompleted => "challenge_completed",
        HudToastKind::EridiumPickup => "eridium_pickup",
    }
}

fn sanitize_hud_toast_text(raw: &str, max_chars: usize) -> String {
    let mut out = String::new();
    let mut prev_ws = false;
    for ch in raw.chars() {
        let normalized = if ch.is_control() { ' ' } else { ch };
        if normalized.is_whitespace() {
            if !out.is_empty() && !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            if out.chars().count() >= max_chars {
                break;
            }
            out.push(normalized);
            prev_ws = false;
        }
    }
    out.trim_end().to_string()
}
