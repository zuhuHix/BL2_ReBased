use super::*;
use crate::hud_movie::HudToastKind;
use crate::loadout::{
    AbsorbBulletResult, BoosterDropDescriptor, SpikeMeleeReturn, eval_absorb_incoming_bullet,
    eval_booster_shield_drop, eval_spike_melee_return,
};
use crate::overlay::HitmarkerKind;

// ---------------------------------------------------------------------------------------------
// Wave 13C Live Integration Glue: Bounded, Weak-Pruned ABA-Safe Per-World & Bridge Side State
//
// AI-assisted (Antigravity / Gemini 4 Neon).
// Keeps all Wave 13 live runtime wiring strictly inside disjoint owned files without modifying
// `play/mod.rs` or `play/drawer/mod.rs` (`UNVERIFIED` host stand-in tunings).
// ---------------------------------------------------------------------------------------------

/// Hard upper bound on queued Wave 13 VFX events per [`PlayWorld`] / [`ActionBridge`] channel
/// (`UNVERIFIED` host guardrail).
pub(super) const MAX_PENDING_WAVE13_VFX_EVENTS: usize = 64;
/// Hard upper bound on simultaneous active Booster Shield pickups tracked per [`PlayWorld`]
/// (`UNVERIFIED` host guardrail).
pub(super) const MAX_PENDING_SHIELD_BOOSTERS: usize = 8;
/// Auto-collect walk-over radius (uu) for dropped Booster Shield pickups (`UNVERIFIED` host tuning).
pub(super) const SHIELD_BOOSTER_PICKUP_RADIUS_UU: f64 = 128.0;
/// Lifetime (seconds) before an uncollected Booster Shield pickup despawns (`UNVERIFIED` host tuning).
pub(super) const SHIELD_BOOSTER_LIFETIME_SEC: f32 = 12.0;
/// Hard upper bound on queued HUD toast forwards per bridge frame (`UNVERIFIED` host guardrail).
const MAX_BRIDGED_HUD_TOASTS: usize = 32;
/// Hard upper bound on deployed vehicle damage VFX samples per bridge frame (`UNVERIFIED`).
pub(super) const MAX_VEHICLE_DAMAGE_VFX_SAMPLES: usize = 8;
/// Hard upper bound on bridge side-channel entries across live [`ActionBridge`] instances.
const MAX_WAVE13_BRIDGE_ENTRIES: usize = 128;

/// Bounded Wave 13 live VFX event drained from [`PlayWorld`] into [`VfxState`]
/// (riot-shield deflect sparks, Tesla arc pulses, MIRV cluster split bursts, Bouncing Betty
/// horizontal pulse rings; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Wave13VfxEvent {
    RiotShieldDeflect {
        hit_pos: [f32; 3],
        shield_normal: [f32; 3],
    },
    TeslaArcPulse {
        center: [f32; 3],
        radius_uu: f32,
    },
    MirvSplitBurst {
        apex_pos: [f32; 3],
        child_count: usize,
    },
    BouncingBettyPulse {
        center: [f32; 3],
        yaw_rad: f32,
        element: VfxElement,
    },
}

/// One rising-edge deduplicated HUD toast forwarded from [`PlayWorld`] to [`PlayDrawer`] /
/// [`crate::hud_movie::Bl2HudDriver`] (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct BridgedHudToast {
    pub id: u64,
    pub kind: HudToastKind,
    pub title: String,
    pub detail: Option<String>,
}

/// Live vehicle damage smoke/fire/eject-warning VFX sample bridged to [`PlayDrawer`]
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct VehicleDamageVfxSample {
    pub hood_pos_uu: [f32; 3],
    pub velocity_uu_s: [f32; 3],
    pub telemetry: crate::vehicles::VehicleDamageTelemetry,
}

/// Active dropped Booster Shield pickup awaiting player walk-over collection
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
struct ActiveShieldBoosterPickup {
    pos: [f64; 3],
    restore_amount: f32,
    remaining_lifetime_s: f32,
}

/// Per-frame Wave 13 bridge payload transferred from [`PlayWorld::step`] to [`PlayDrawer::update`]
/// via `wave5_bridge_key(bridge)` (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Default)]
pub(super) struct Wave13BridgeFrame {
    pub vfx_events: Vec<Wave13VfxEvent>,
    pub hitmarker_kind: Option<HitmarkerKind>,
    pub reticle_feedback: Option<crate::weapon::ReticleFeedbackState>,
    pub new_hud_toasts: Vec<BridgedHudToast>,
    pub vehicle_damage_vfx: Vec<VehicleDamageVfxSample>,
    pub active_vehicle_telemetry: Option<crate::vehicles::VehicleDamageTelemetry>,
}

struct Wave13WorldEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    prev_sim_time_sec: f32,
    booster_last_drop_time_s: f64,
    pending_boosters: std::collections::VecDeque<ActiveShieldBoosterPickup>,
    active_hitmarker_kind: Option<HitmarkerKind>,
    last_hitmarker_sim_time_sec: f32,
    pending_vfx_events: std::collections::VecDeque<Wave13VfxEvent>,
    next_forward_toast_id: u64,
    last_seen_queue_toast_id: u64,
    last_discovery_toast_key: Option<(u64, String)>,
    pending_toast_forwards: std::collections::VecDeque<BridgedHudToast>,
}

impl Wave13WorldEntry {
    fn new(handle: &MissionTurnInHandle, sim_time_sec: f32) -> Self {
        Self {
            owner: Rc::downgrade(handle),
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            booster_last_drop_time_s: -1.0,
            pending_boosters: std::collections::VecDeque::new(),
            active_hitmarker_kind: None,
            last_hitmarker_sim_time_sec: -1.0,
            pending_vfx_events: std::collections::VecDeque::new(),
            next_forward_toast_id: 1,
            last_seen_queue_toast_id: 0,
            last_discovery_toast_key: None,
            pending_toast_forwards: std::collections::VecDeque::new(),
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset_for_rewind(&mut self, sim_time_sec: f32) {
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.booster_last_drop_time_s = -1.0;
        self.pending_boosters.clear();
        self.active_hitmarker_kind = None;
        self.last_hitmarker_sim_time_sec = -1.0;
        self.pending_vfx_events.clear();
    }
}

thread_local! {
    static WAVE13_WORLD_STATE_MAP: RefCell<BTreeMap<usize, Wave13WorldEntry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE44_OPENING_STATE_MAP: RefCell<BTreeMap<usize, Wave44OpeningEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Gentle downward camera pitch (degrees) handed off smoothly from Act 1 (`~ -10.5 deg` cooked
/// `Camera` bone pitch) into Act 2 (`IntroSpeech`) when the player has not moved the mouse,
/// keeping Claptrap, his held `Echo_Communicator`, and the planted snow shovel
/// (`InterpActor_30`) comfortably framed instead of snapping up to horizontal `0.0 deg`
/// (**UNVERIFIED** host framing polish).
const OPENING_ACT2_FRAMING_PITCH_DEG: f64 = -8.5;
/// UE3 rotator units corresponding to [`OPENING_ACT2_FRAMING_PITCH_DEG`].
const OPENING_ACT2_FRAMING_PITCH_RU: f64 = OPENING_ACT2_FRAMING_PITCH_DEG * 65536.0 / 360.0;
/// Start of the `1.0 s` Act 1 rotation-blend handoff matching `resolve_wake_camera_offset`'s
/// `rot_weight` fade window `[26.40 s, 27.40 s]` (**UNVERIFIED** host framing polish).
const OPENING_ACT1_FRAMING_BLEND_START_SEC: f32 =
    crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC - 1.0;
/// Exponential slew time constant (seconds) easing into Act 2 framing if Act 2 is entered
/// directly without traversing `[26.40, 27.40]` (**UNVERIFIED** host framing polish).
const OPENING_ACT2_PITCH_SLEW_TAU_SEC: f64 = 0.25;
/// Maximum pitch slew rate (deg/s) during the smooth Act 1 -> Act 2 camera handoff so no single
/// tick ever exhibits a jarring pitch snap (**UNVERIFIED** host framing polish).
const OPENING_ACT2_PITCH_MAX_SLEW_DEG_PER_SEC: f64 = 12.0;

struct Wave44OpeningEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    prev_sim_time_sec: f32,
    reassert_planted_shovel_pending: bool,
    last_gameplay_attached: bool,
    opening_mouse_moved: bool,
    opening_initial_pitch_ru: Option<i32>,
    framing_pitch_ru: Option<f64>,
}

impl Wave44OpeningEntry {
    fn new(handle: &MissionTurnInHandle, sim_time_sec: f32, gameplay_attached: bool) -> Self {
        Self {
            owner: Rc::downgrade(handle),
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            reassert_planted_shovel_pending: false,
            last_gameplay_attached: gameplay_attached,
            opening_mouse_moved: false,
            opening_initial_pitch_ru: None,
            framing_pitch_ru: None,
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset(&mut self, sim_time_sec: f32, gameplay_attached: bool) {
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.reassert_planted_shovel_pending = false;
        self.last_gameplay_attached = gameplay_attached;
        self.opening_mouse_moved = false;
        self.opening_initial_pitch_ru = None;
        self.framing_pitch_ru = None;
    }
}

static WAVE13_BRIDGE_CHANNELS: std::sync::OnceLock<
    std::sync::Mutex<BTreeMap<usize, Wave13BridgeFrame>>,
> = std::sync::OnceLock::new();

pub(super) fn publish_wave13_bridge_frame(bridge: &ActionBridge, frame: Wave13BridgeFrame) {
    let key = wave5_bridge_key(bridge);
    let map = WAVE13_BRIDGE_CHANNELS.get_or_init(|| std::sync::Mutex::new(BTreeMap::new()));
    if let Ok(mut guard) = map.lock() {
        if !guard.contains_key(&key)
            && guard.len() >= MAX_WAVE13_BRIDGE_ENTRIES
            && let Some(&oldest) = guard.keys().next()
        {
            guard.remove(&oldest);
        }
        let entry = guard.entry(key).or_default();
        for ev in frame.vfx_events {
            if entry.vfx_events.len() >= MAX_PENDING_WAVE13_VFX_EVENTS {
                entry.vfx_events.remove(0);
            }
            entry.vfx_events.push(ev);
        }
        for toast in frame.new_hud_toasts {
            if entry.new_hud_toasts.len() >= MAX_BRIDGED_HUD_TOASTS {
                entry.new_hud_toasts.remove(0);
            }
            entry.new_hud_toasts.push(toast);
        }
        entry.hitmarker_kind = frame.hitmarker_kind;
        entry.reticle_feedback = frame.reticle_feedback;
        entry.vehicle_damage_vfx = frame.vehicle_damage_vfx;
        entry.active_vehicle_telemetry = frame.active_vehicle_telemetry;
    }
}

pub(super) fn take_wave13_bridge_frame(bridge: &ActionBridge) -> Option<Wave13BridgeFrame> {
    let key = wave5_bridge_key(bridge);
    let map = WAVE13_BRIDGE_CHANNELS.get()?;
    let mut guard = map.lock().ok()?;
    let entry = guard.get_mut(&key)?;
    let out = Wave13BridgeFrame {
        vfx_events: std::mem::take(&mut entry.vfx_events),
        hitmarker_kind: entry.hitmarker_kind,
        reticle_feedback: entry.reticle_feedback,
        new_hud_toasts: std::mem::take(&mut entry.new_hud_toasts),
        vehicle_damage_vfx: entry.vehicle_damage_vfx.clone(),
        active_vehicle_telemetry: entry.active_vehicle_telemetry,
    };
    Some(out)
}

fn damage_element_to_vfx_w13(elem: DamageElement) -> VfxElement {
    match elem {
        DamageElement::Normal => VfxElement::Kinetic,
        DamageElement::Fire => VfxElement::Fire,
        DamageElement::Shock => VfxElement::Shock,
        DamageElement::Corrosive => VfxElement::Corrosive,
        DamageElement::Slag => VfxElement::Slag,
        DamageElement::Explosive => VfxElement::Explosive,
    }
}

fn hitmarker_kind_priority(kind: HitmarkerKind) -> u8 {
    match kind {
        HitmarkerKind::Crit => 3,
        HitmarkerKind::Shield => 2,
        HitmarkerKind::Normal => 1,
        HitmarkerKind::Blocked => 0,
    }
}

impl PlayWorld {
    /// Stable move-safe key for this world's `Weak`-pruned Wave 13 side-state entry.
    fn wave13_state_key(&self) -> usize {
        Rc::as_ptr(&self.mission_turn_in) as usize
    }

    /// Executes `f` with mutable access to this world's `Weak`-liveness-pruned ABA-safe Wave 13
    /// runtime state, pruning dropped worlds automatically.
    fn with_wave13_state_mut<R>(&self, f: impl FnOnce(&mut Wave13WorldEntry) -> R) -> R {
        let key = self.wave13_state_key();
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        WAVE13_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.mission_turn_in));
            if needs_fresh {
                guard.insert(key, Wave13WorldEntry::new(&self.mission_turn_in, now_s));
            }
            let entry = guard
                .entry(key)
                .or_insert_with(|| Wave13WorldEntry::new(&self.mission_turn_in, now_s));
            if now_s + 1e-4 < entry.prev_sim_time_sec {
                entry.reset_for_rewind(now_s);
            } else {
                entry.prev_sim_time_sec = now_s;
            }
            f(entry)
        })
    }

    /// Executes `f` with read-only access to this world's live Wave 13 state if present.
    fn with_wave13_state_ref<R>(&self, f: impl FnOnce(Option<&Wave13WorldEntry>) -> R) -> R {
        let key = self.wave13_state_key();
        WAVE13_WORLD_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.mission_turn_in));
            f(live)
        })
    }

    /// Returns the number of live (non-dropped) per-world Wave 13 runtime entries tracked on the
    /// current thread after pruning dead `Weak` owners (**UNVERIFIED** diagnostic helper).
    pub fn live_wave13_world_state_entries() -> usize {
        WAVE13_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Returns the live [`crate::weapon::ReticleFeedbackState`] computed from `self.gun` and
    /// `self.ads_state` so Hyperion reverse-bloom and weapon spread drive the HUD crosshair
    /// (**UNVERIFIED** host stand-in).
    pub fn live_reticle_feedback(&self) -> crate::weapon::ReticleFeedbackState {
        self.gun.reticle_feedback_with_ads(&self.ads_state)
    }

    /// Returns the active [`HitmarkerKind`] (`Normal`, `Crit`, `Shield`, or `Blocked`) while a
    /// hitmarker is visible on this world, or `None` when expired (**UNVERIFIED** host stand-in).
    pub fn active_hitmarker_kind(&self) -> Option<HitmarkerKind> {
        let (hm, rem) = self.hitmarker?;
        if !rem.is_finite() || rem <= 0.0 {
            return None;
        }
        self.with_wave13_state_ref(|entry| entry.and_then(|e| e.active_hitmarker_kind))
            .or_else(|| Some(hm.default_kind()))
    }

    /// Clears the cached [`HitmarkerKind`] when `self.hitmarker` expires (`UNVERIFIED`).
    pub(super) fn clear_active_hitmarker_kind(&mut self) {
        self.with_wave13_state_mut(|entry| {
            entry.active_hitmarker_kind = None;
        });
    }

    /// Evaluates equipped Booster Shield drop cooldown & enqueues a bounded pickup near the player
    /// when shield damage triggers a drop (**UNVERIFIED** host stand-in).
    pub(super) fn try_drop_booster_shield_live(
        &mut self,
        roll_01: f32,
    ) -> Option<BoosterDropDescriptor> {
        let last_drop_s = self.with_wave13_state_mut(|entry| entry.booster_last_drop_time_s);
        let (desc, next_last_s) = self.try_booster_shield_drop(roll_01, last_drop_s)?;
        if !desc.restore_amount.is_finite() || desc.restore_amount <= 0.0 {
            return None;
        }
        let yaw_rad = f64::from(self.mover.view.yaw) * (std::f64::consts::TAU / 65536.0);
        let base_loc = if self.mover.location.iter().all(|c| c.is_finite()) {
            self.mover.location
        } else {
            [0.0, 0.0, 0.0]
        };
        let drop_pos = [
            base_loc[0] + cos_f64(yaw_rad) * 44.0,
            base_loc[1] + sin_f64(yaw_rad) * 44.0,
            base_loc[2],
        ];
        self.with_wave13_state_mut(|entry| {
            entry.booster_last_drop_time_s = next_last_s;
            if entry.pending_boosters.len() >= MAX_PENDING_SHIELD_BOOSTERS {
                entry.pending_boosters.pop_front();
            }
            entry.pending_boosters.push_back(ActiveShieldBoosterPickup {
                pos: drop_pos,
                restore_amount: desc.restore_amount,
                remaining_lifetime_s: SHIELD_BOOSTER_LIFETIME_SEC,
            });
        });
        self.push_audio_cue(PlayAudioCue::InventoryDrop);
        self.push_audio_cue(PlayAudioCue::ShieldBoosterDrop);
        self.push_wave14_spatial_audio_cue(
            PlayAudioCue::ShieldBoosterDrop,
            [drop_pos[0] as f32, drop_pos[1] as f32, drop_pos[2] as f32],
            1_400.0,
        );
        Some(desc)
    }

    /// Ticks active Booster Shield pickups and auto-collects any within
    /// [`SHIELD_BOOSTER_PICKUP_RADIUS_UU`] while the player is alive with damaged shields,
    /// calling [`Self::apply_booster_shield_restore`] (**UNVERIFIED** host stand-in).
    pub(super) fn step_and_collect_shield_boosters(&mut self, dt_sec: f32) -> f32 {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let can_collect = self.host_down.phase() == DownPhase::Alive
            && !self.vehicles.is_driving()
            && self.host_max_shield.is_finite()
            && self.host_max_shield > 0.0
            && self.host_shield.is_finite()
            && self.host_shield < self.host_max_shield - 1e-3
            && self.mover.location.iter().all(|c| c.is_finite());
        let player_loc = self.mover.location;
        let max_r2 = SHIELD_BOOSTER_PICKUP_RADIUS_UU * SHIELD_BOOSTER_PICKUP_RADIUS_UU;
        let mut to_restore: Vec<f32> = Vec::new();
        self.with_wave13_state_mut(|entry| {
            let mut remaining = std::collections::VecDeque::with_capacity(entry.pending_boosters.len());
            let mut virtual_shield = self.host_shield;
            while let Some(mut pickup) = entry.pending_boosters.pop_front() {
                pickup.remaining_lifetime_s -= dt;
                if !pickup.remaining_lifetime_s.is_finite() || pickup.remaining_lifetime_s <= 0.0 {
                    continue;
                }
                let in_range = can_collect
                    && virtual_shield < self.host_max_shield - 1e-3
                    && pickup.pos.iter().all(|c| c.is_finite())
                    && {
                        let dx = pickup.pos[0] - player_loc[0];
                        let dy = pickup.pos[1] - player_loc[1];
                        let dz = pickup.pos[2] - player_loc[2];
                        let d2 = dx * dx + dy * dy + dz * dz;
                        d2.is_finite() && d2 <= max_r2
                    };
                if in_range {
                    to_restore.push(pickup.restore_amount);
                    virtual_shield = (virtual_shield + pickup.restore_amount).min(self.host_max_shield);
                } else {
                    remaining.push_back(pickup);
                }
            }
            entry.pending_boosters = remaining;
        });
        let mut total_restored = 0.0_f32;
        for amt in to_restore {
            let gained = self.apply_booster_shield_restore(amt);
            if gained > 0.0 {
                total_restored += gained;
            }
        }
        if total_restored > 0.0 {
            self.push_audio_cue(PlayAudioCue::ShieldRechargeStart);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.shield = Some(self.host_shield);
                hud.max_shield = Some(self.host_max_shield);
            }
        }
        total_restored
    }

    /// Collects any nearby dropped Booster Shield pickups immediately and returns total shield
    /// restored (**UNVERIFIED** host stand-in).
    pub fn collect_nearby_shield_boosters(&mut self) -> f32 {
        self.step_and_collect_shield_boosters(0.0)
    }

    /// Number of uncollected Booster Shield pickups currently active for this world (`UNVERIFIED`).
    pub fn pending_shield_booster_count(&self) -> usize {
        self.with_wave13_state_ref(|entry| entry.map_or(0, |e| e.pending_boosters.len()))
    }

    /// Simulation timestamp (seconds) of the most recent Booster Shield drop, if any (`UNVERIFIED`).
    pub fn last_booster_shield_drop_time_s(&self) -> Option<f64> {
        self.with_wave13_state_ref(|entry| {
            entry.and_then(|e| (e.booster_last_drop_time_s >= 0.0).then_some(e.booster_last_drop_time_s))
        })
    }

    /// Queues one bounded Wave 13 live VFX event for [`PlayDrawer`] consumption (`UNVERIFIED`).
    pub(super) fn push_wave13_vfx_event(&mut self, ev: Wave13VfxEvent) {
        self.with_wave13_state_mut(|entry| {
            if entry.pending_vfx_events.len() >= MAX_PENDING_WAVE13_VFX_EVENTS {
                entry.pending_vfx_events.pop_front();
            }
            entry.pending_vfx_events.push_back(ev);
        });
    }

    /// Drains all queued Wave 13 live VFX events from this world (`UNVERIFIED`).
    pub(super) fn drain_pending_wave13_vfx_events(&mut self) -> Vec<Wave13VfxEvent> {
        self.with_wave13_state_mut(|entry| entry.pending_vfx_events.drain(..).collect())
    }

    /// Returns per-kind pending Wave 13 VFX counts
    /// `(riot_shield_deflect, tesla_arc_pulse, mirv_split_burst, bouncing_betty_pulse)` (`UNVERIFIED`).
    pub fn pending_wave13_vfx_counts(&self) -> (usize, usize, usize, usize) {
        self.with_wave13_state_ref(|entry| {
            let Some(e) = entry else {
                return (0, 0, 0, 0);
            };
            let mut riot = 0usize;
            let mut tesla = 0usize;
            let mut mirv = 0usize;
            let mut betty = 0usize;
            for ev in &e.pending_vfx_events {
                match ev {
                    Wave13VfxEvent::RiotShieldDeflect { .. } => riot += 1,
                    Wave13VfxEvent::TeslaArcPulse { .. } => tesla += 1,
                    Wave13VfxEvent::MirvSplitBurst { .. } => mirv += 1,
                    Wave13VfxEvent::BouncingBettyPulse { .. } => betty += 1,
                }
            }
            (riot, tesla, mirv, betty)
        })
    }

    /// Drains all queued Wave 13 live VFX events directly into `vfx` (helper for headless/E2E
    /// verification without a windowed [`PlayDrawer`]; **UNVERIFIED**).
    pub fn drain_pending_wave13_vfx_into(&mut self, vfx: &mut VfxState) -> usize {
        let events = self.drain_pending_wave13_vfx_events();
        let mut dispatched = 0usize;
        for ev in events {
            let ok = match ev {
                Wave13VfxEvent::RiotShieldDeflect {
                    hit_pos,
                    shield_normal,
                } => vfx.spawn_riot_shield_deflect_fx(hit_pos, shield_normal),
                Wave13VfxEvent::TeslaArcPulse { center, radius_uu } => {
                    vfx.spawn_tesla_arc_pulse_fx(center, radius_uu)
                }
                Wave13VfxEvent::MirvSplitBurst {
                    apex_pos,
                    child_count,
                } => vfx.spawn_mirv_split_burst_fx(apex_pos, child_count),
                Wave13VfxEvent::BouncingBettyPulse {
                    center,
                    yaw_rad,
                    element,
                } => vfx.spawn_bouncing_betty_pulse_fx(center, yaw_rad, element),
            };
            if ok {
                dispatched += 1;
            }
        }
        dispatched
    }

    /// Records a newly triggered HUD toast for rising-edge forwarding to `PlayDrawer` / `Bl2HudDriver`.
    fn record_forwarded_hud_toast(
        &mut self,
        queue_item_id: Option<u64>,
        kind: HudToastKind,
        title: String,
        detail: Option<String>,
    ) -> u64 {
        self.with_wave13_state_mut(|entry| {
            if let Some(qid) = queue_item_id {
                if qid <= entry.last_seen_queue_toast_id {
                    return 0;
                }
                entry.last_seen_queue_toast_id = qid;
            }
            let fid = entry.next_forward_toast_id;
            entry.next_forward_toast_id = entry.next_forward_toast_id.saturating_add(1);
            if entry.pending_toast_forwards.len() >= MAX_BRIDGED_HUD_TOASTS {
                entry.pending_toast_forwards.pop_front();
            }
            entry.pending_toast_forwards.push_back(BridgedHudToast {
                id: fid,
                kind,
                title,
                detail,
            });
            fid
        })
    }

    /// Stages a Level Up toast once for live `PlayDrawer` / `Bl2HudDriver::push_hud_toast`
    /// delivery without preempting `BadassRank` on `self.hud_toast_queue` when a single kill both
    /// levels up and completes a challenge (**UNVERIFIED** host stand-in).
    pub(super) fn push_live_hud_toast_level_up(&mut self, new_level: u32) -> Option<u64> {
        let lvl = new_level.max(1);
        let fid = self.record_forwarded_hud_toast(
            None,
            HudToastKind::LevelUp,
            format!("LEVEL {lvl}!"),
            Some("+1 Skill Point".to_string()),
        );
        (fid > 0).then_some(fid)
    }

    /// Enqueues a Badass Rank Up toast into `self.hud_toast_queue` and stages it once for live HUD
    /// driver delivery (**UNVERIFIED** host stand-in).
    pub(super) fn push_live_hud_toast_badass_rank(&mut self, rank: u32, tokens: u32) -> Option<u64> {
        let id = self.hud_toast_queue.push_badass_rank(rank, tokens)?;
        let detail = (tokens > 0).then(|| {
            if tokens == 1 {
                "+1 Badass Token".to_string()
            } else {
                format!("+{tokens} Badass Tokens")
            }
        });
        let _ = self.record_forwarded_hud_toast(
            Some(id),
            HudToastKind::BadassRank,
            format!("BADASS RANK {rank}"),
            detail,
        );
        Some(id)
    }

    /// Enqueues a Challenge Completed toast into `self.hud_toast_queue` and stages it once for
    /// live HUD driver delivery (**UNVERIFIED** host stand-in).
    pub(super) fn push_live_hud_toast_challenge_completed(
        &mut self,
        challenge_name: &str,
        detail: Option<&str>,
    ) -> Option<u64> {
        let clean = challenge_name.trim();
        if clean.is_empty() {
            return None;
        }
        let id = self
            .hud_toast_queue
            .push_challenge_completed(clean, detail)?;
        let detail_owned = detail
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let _ = self.record_forwarded_hud_toast(
            Some(id),
            HudToastKind::ChallengeCompleted,
            format!("CHALLENGE COMPLETE: {clean}"),
            detail_owned,
        );
        Some(id)
    }

    /// Rising-edge deduplicated Area Discovery toast staged once for live `PlayDrawer` /
    /// `Bl2HudDriver::push_hud_toast` delivery without preempting `BadassRank` on
    /// `self.hud_toast_queue` during initial map-entry discovery (`UNVERIFIED` host stand-in).
    pub(super) fn push_live_hud_toast_area_discovery(
        &mut self,
        sequence_id: u64,
        area_name: &str,
    ) -> Option<u64> {
        let clean = area_name.trim();
        if clean.is_empty() {
            return None;
        }
        let key = (sequence_id, clean.to_string());
        let is_duplicate = self.with_wave13_state_mut(|entry| {
            if entry.last_discovery_toast_key.as_ref() == Some(&key) {
                true
            } else {
                entry.last_discovery_toast_key = Some(key);
                false
            }
        });
        if is_duplicate {
            return None;
        }
        let fid = self.record_forwarded_hud_toast(
            None,
            HudToastKind::AreaDiscovery,
            clean.to_string(),
            Some("AREA DISCOVERED".to_string()),
        );
        (fid > 0).then_some(fid)
    }

    /// Enqueues an Eridium Pickup toast into `self.hud_toast_queue` and stages it once for live
    /// HUD driver delivery (**UNVERIFIED** host stand-in).
    pub(super) fn push_live_hud_toast_eridium(&mut self, amount: u32) -> Option<u64> {
        if amount == 0 {
            return None;
        }
        let id = self.hud_toast_queue.push_eridium(amount)?;
        let _ = self.record_forwarded_hud_toast(
            Some(id),
            HudToastKind::EridiumPickup,
            format!("+{amount} ERIDIUM"),
            None,
        );
        Some(id)
    }

    /// Drains rising-edge deduplicated HUD toasts queued since the previous bridge publish
    /// (plus any active toast pushed directly onto `self.hud_toast_queue` by external callers).
    pub(super) fn drain_pending_hud_toast_forwards(&mut self) -> Vec<BridgedHudToast> {
        if let Some(active) = self.hud_toast_queue.active().cloned() {
            let _ = self.record_forwarded_hud_toast(
                Some(active.id),
                active.kind,
                active.title,
                active.detail,
            );
        }
        self.with_wave13_state_mut(|entry| entry.pending_toast_forwards.drain(..).collect())
    }

    /// Mutable access to the player's ballistic [`GrenadePool`] for live grenade payload tests.
    pub fn grenade_pool_mut(&mut self) -> &mut GrenadePool {
        &mut self.grenade_pool
    }

    /// Public entry point forwarding a direct damage hit into `damage_world_enemy` for
    /// deterministic Wave 13C live combat integration verification (`UNVERIFIED`).
    pub fn damage_world_enemy_for_test(
        &mut self,
        entity_id: u64,
        raw_damage: f32,
        element: Option<crate::ai::ElementalDotKind>,
        is_crit: bool,
        hit_pos: [f64; 3],
    ) -> Option<crate::ai::WorldEnemyDamageOutcome> {
        self.damage_world_enemy(entity_id, raw_damage, element, is_crit, 0.0, 0.0, Some(hit_pos))
    }

    /// Collects one ground loot pickup by ID through [`Self::apply_collected_pickup`] (`UNVERIFIED`).
    pub fn collect_loot_pickup_for_test(&mut self, id: u64) -> bool {
        let Some(collected) = self.loot.collect_pickup(id) else {
            return false;
        };
        let mut dummy_arms = None;
        self.apply_collected_pickup(collected, &mut dummy_arms);
        true
    }

    /// Awards XP through [`Self::award_player_xp`] for deterministic progression tests (`UNVERIFIED`).
    pub fn award_xp_for_test(&mut self, xp: u32) {
        self.award_player_xp(xp);
    }

    /// Triggers a rising-edge deduplicated Area Discovery HUD toast (`UNVERIFIED`).
    pub fn trigger_area_discovery_toast_for_test(
        &mut self,
        sequence_id: u64,
        area_name: &str,
    ) -> Option<u64> {
        self.push_live_hud_toast_area_discovery(sequence_id, area_name)
    }

    /// Recomputes live aggregated gear combat stats (Shield, Grenade Mod, Class Mod, Relic + Badass Rank)
    /// from `self.inventory.equipped_gear` (lane WD-INT / WD6; **UNVERIFIED** host stand-in).
    pub(super) fn recompute_equipped_gear_stats(&mut self, preserve_shield_ratio: bool) {
        let stats = EquippedGearCombatStats::from_equipped_cards(&self.inventory.equipped_gear)
            .with_badass_rank(&self.badass_rank);
        let com_bonuses_changed =
            self.equipped_gear_stats.class_mod_skill_bonuses != stats.class_mod_skill_bonuses;
        self.equipped_gear_stats = stats;
        if com_bonuses_changed && self.front_end_menu.selected_class == VaultHunterClass::Siren {
            let _ = self.sync_skill_modifiers_from_allocations();
        }
        let stats = self.equipped_gear_stats.clone();
        let has_grenade_mod =
            self.inventory.equipped_gear[GearSlotKind::GrenadeMod.index()].is_some();
        let base_grenades = match self.campaign_start_profile.as_ref() {
            Some(p) if !p.is_sanctuary_sandbox && !p.equip_starter_grenade_mod && !has_grenade_mod => {
                p.starting_grenades
            }
            _ => crate::hud_movie::PLAY_FALLBACK_GRENADES,
        };
        let next_max_grenades = if base_grenades == 0 && stats.grenade.max_grenades_bonus == 0 {
            0
        } else {
            base_grenades
                .saturating_add(u32::from(stats.grenade.max_grenades_bonus))
                .clamp(1, 30)
        };
        let prev_max_grenades = self.grenade_max;
        self.grenade_max = next_max_grenades;
        if next_max_grenades > prev_max_grenades && self.grenade_count == prev_max_grenades {
            self.grenade_count = next_max_grenades;
        } else {
            self.grenade_count = self.grenade_count.min(self.grenade_max);
        }
        self.inventory.set_grenades(
            i32::try_from(self.grenade_count).unwrap_or(0),
            i32::try_from(self.grenade_max).unwrap_or(0),
        );

        let has_equipped_shield =
            self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_some();
        if has_equipped_shield && stats.shield.capacity > 0.0 {
            let prev_max = self.host_max_shield;
            let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
                (self.host_shield / prev_max).clamp(0.0, 1.0)
            } else {
                1.0
            };
            self.host_base_max_shield = stats.shield.capacity;
            if stats.shield.recharge_delay_s > 0.0 {
                self.host_base_shield_delay = stats.shield.recharge_delay_s;
            }
            if stats.shield.recharge_rate > 0.0 {
                self.host_base_shield_rate = stats.shield.recharge_rate;
            }
            if preserve_shield_ratio {
                let next_max = (self.host_base_max_shield
                    * self.live_skill_mods.shield_capacity_multiplier())
                .max(1.0);
                self.host_max_shield = next_max;
                self.host_shield = (next_max * ratio).clamp(0.0, next_max);
                self.host_shield_recharge_delay = (self.host_base_shield_delay
                    * self.live_skill_mods.shield_recharge_delay_multiplier())
                .max(0.1);
                self.host_shield_recharge_rate = (self.host_base_shield_rate
                    * self.live_skill_mods.shield_recharge_rate_multiplier())
                .max(1.0);
            }
        } else if !has_equipped_shield
            && self
                .campaign_start_profile
                .as_ref()
                .is_some_and(|p| !p.equip_starter_shield)
        {
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        }
        self.equipped_gear_stats = stats;
        self.sync_fleet_move_speed();
    }

    /// Evaluates equipped Absorb Shield against an incoming hit, negating bullet damage and adding
    /// `+1` ammo (clamped to `self.ammo_caps`) to the matching `weapon_family` reserve pool on trigger
    /// (**UNVERIFIED** host stand-in).
    pub fn try_absorb_incoming_bullet(
        &mut self,
        is_bullet_damage: bool,
        weapon_family: WeaponFamily,
        roll_01: f32,
    ) -> AbsorbBulletResult {
        let res = eval_absorb_incoming_bullet(
            &self.equipped_gear_stats.shield,
            self.host_shield,
            is_bullet_damage,
            weapon_family,
            roll_01,
        );
        if res.absorbed {
            let fi = family_index(weapon_family);
            let cap = self.ammo_caps[fi].max(0);
            self.ammo_reserves[fi] = self.ammo_reserves[fi]
                .saturating_add(res.ammo_added)
                .clamp(0, cap);
            self.apply_ammo_reserve_to_loadout(weapon_family);
        }
        res
    }

    /// Evaluates equipped Spike Shield non-recursive melee return damage while `host_shield > 0.0`
    /// (**UNVERIFIED** host stand-in).
    pub fn try_spike_melee_return(&self) -> Option<SpikeMeleeReturn<'_>> {
        eval_spike_melee_return(self.host_shield, &self.equipped_gear_stats.shield)
    }

    /// Evaluates equipped Booster Shield cooldown-throttled restore drop at `self.sim_time_sec`
    /// (**UNVERIFIED** host stand-in). Returns `(descriptor, new_last_drop_time_s)` when triggered.
    pub fn try_booster_shield_drop(
        &self,
        roll_01: f32,
        last_drop_time_s: f64,
    ) -> Option<(BoosterDropDescriptor, f64)> {
        let now_s = f64::from(self.sim_time_sec);
        let desc = eval_booster_shield_drop(
            self.host_shield,
            &self.equipped_gear_stats.shield,
            roll_01,
            last_drop_time_s,
            now_s,
        )?;
        Some((desc, now_s))
    }

    /// Applies an instant-pickup-ready Booster Shield restore amount cleanly clamped to
    /// `0.0..=self.host_max_shield` (**UNVERIFIED** host stand-in).
    pub fn apply_booster_shield_restore(&mut self, restore_amount: f32) -> f32 {
        if !restore_amount.is_finite() || restore_amount <= 0.0 || self.host_max_shield <= 0.0 {
            return 0.0;
        }
        let prev = if self.host_shield.is_finite() {
            self.host_shield.clamp(0.0, self.host_max_shield)
        } else {
            0.0
        };
        let next = (prev + restore_amount).clamp(0.0, self.host_max_shield);
        self.host_shield = next;
        (next - prev).max(0.0)
    }

    /// Triggers reticle hitmarker confirmation with an explicit [`HitmarkerKind`]
    /// (`Normal`, `Crit`, `Shield`, or `Blocked`) and plays the matching hitmarker Wwise cue
    /// (Wave 13C live wire / lane WD-INT / WD3 / WD8; **UNVERIFIED** host stand-in).
    pub(super) fn trigger_hitmarker_with_kind(
        &mut self,
        kind: HitmarkerKind,
        is_kill: bool,
        element_rgb: Option<[f32; 3]>,
    ) {
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let is_crit = matches!(kind, HitmarkerKind::Crit);
        let prev_active = self
            .hitmarker
            .as_ref()
            .is_some_and(|(_, rem)| rem.is_finite() && *rem > 0.0);
        let same_tick = self.with_wave13_state_ref(|entry| {
            entry.is_some_and(|e| {
                e.last_hitmarker_sim_time_sec.is_finite()
                    && (now_s - e.last_hitmarker_sim_time_sec).abs() < 1e-4
            })
        });
        let prev_kill = prev_active
            && self
                .hitmarker
                .as_ref()
                .is_some_and(|(hm, _)| hm.is_kill);
        let prev_crit = prev_active
            && same_tick
            && self
                .hitmarker
                .as_ref()
                .is_some_and(|(hm, _)| hm.is_crit);
        let resolved_kind = self.with_wave13_state_mut(|entry| {
            let next_kind = if prev_active
                && same_tick
                && let Some(prev_kind) = entry.active_hitmarker_kind
                && hitmarker_kind_priority(prev_kind) > hitmarker_kind_priority(kind)
            {
                prev_kind
            } else {
                kind
            };
            entry.active_hitmarker_kind = Some(next_kind);
            entry.last_hitmarker_sim_time_sec = now_s;
            next_kind
        });
        self.hitmarker = Some((
            HitmarkerOverlayState {
                alpha: 1.0,
                is_crit: is_crit || prev_crit || matches!(resolved_kind, HitmarkerKind::Crit),
                is_kill: is_kill || prev_kill,
                element_rgb,
            },
            HITMARKER_DURATION_S,
        ));
        match kind {
            HitmarkerKind::Crit => {
                self.push_audio_cue(PlayAudioCue::HitmarkerCrit);
                self.trigger_wave23_crit_confirm_pulse(1.0);
            }
            HitmarkerKind::Shield => self.push_audio_cue(PlayAudioCue::HitmarkerShield),
            HitmarkerKind::Blocked => self.push_audio_cue(PlayAudioCue::HitmarkerBlocked),
            HitmarkerKind::Normal => match resolved_kind {
                HitmarkerKind::Crit => {
                    self.push_audio_cue(PlayAudioCue::HitmarkerCrit);
                    self.trigger_wave23_crit_confirm_pulse(1.0);
                }
                HitmarkerKind::Shield => self.push_audio_cue(PlayAudioCue::HitmarkerShield),
                HitmarkerKind::Blocked => self.push_audio_cue(PlayAudioCue::HitmarkerBlocked),
                HitmarkerKind::Normal => self.push_audio_cue(PlayAudioCue::HitmarkerNormal),
            },
        }
    }

    /// Triggers reticle hitmarker confirmation and plays the matching hitmarker Wwise cue
    /// (lane WD-INT / WD3 / WD8; **UNVERIFIED** host stand-in).
    pub(super) fn trigger_hitmarker(&mut self, is_crit: bool, is_kill: bool, element_rgb: Option<[f32; 3]>) {
        let kind = if is_crit {
            HitmarkerKind::Crit
        } else {
            HitmarkerKind::Normal
        };
        self.trigger_hitmarker_with_kind(kind, is_kill, element_rgb);
    }

    /// Pushes a directional incoming-damage arc around the center reticle ring computed from the
    /// attacker's world position relative to the player's position and yaw (lane WD-INT / WD3; **UNVERIFIED**).
    pub(super) fn push_directional_damage_arc(&mut self, attacker_pos: [f64; 3], is_shield_hit: bool) {
        if !attacker_pos.iter().all(|c| c.is_finite())
            || !self.mover.location.iter().all(|c| c.is_finite())
        {
            return;
        }
        let dx = attacker_pos[0] - self.mover.location[0];
        let dy = attacker_pos[1] - self.mover.location[1];
        let yaw_rad = f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0;
        let fwd_x = cos_f64(yaw_rad);
        let fwd_y = sin_f64(yaw_rad);
        let right_x = -fwd_y;
        let right_y = fwd_x;
        let rel_fwd = dx * fwd_x + dy * fwd_y;
        let rel_right = dx * right_x + dy * right_y;
        let relative_yaw_rad = if (rel_fwd * rel_fwd + rel_right * rel_right) > 1e-6 {
            atan2_f64(rel_right, rel_fwd) as f32
        } else {
            0.0
        };
        if !relative_yaw_rad.is_finite() {
            return;
        }
        if self.directional_damage_arcs.len() >= 8 {
            self.directional_damage_arcs.remove(0);
        }
        self.directional_damage_arcs.push((
            DirectionalDamageArc {
                relative_yaw_rad,
                alpha: 1.0,
                is_shield_hit,
            },
            DIRECTIONAL_DAMAGE_DURATION_S,
        ));
        let angle_deg = relative_yaw_rad.to_degrees().rem_euclid(360.0);
        let intensity = if is_shield_hit { 0.75 } else { 1.0 };
        self.hud_damage_arcs
            .push_hit(angle_deg, intensity, DIRECTIONAL_DAMAGE_DURATION_S);
        self.push_wave24_damage_arc(relative_yaw_rad, is_shield_hit, intensity);
    }

    /// Computes distance-attenuated explosion/boss screen-shake trauma from `origin` via
    /// [`crate::camera::CameraImpulseController::add_explosion_shake`] (Wave 6 live wire;
    /// **UNVERIFIED** host feel).
    pub(super) fn trigger_explosion_camera_shake(
        &mut self,
        origin: [f64; 3],
        radius_uu: f32,
        intensity: f32,
    ) -> f32 {
        if !origin.iter().all(|c| c.is_finite())
            || !radius_uu.is_finite()
            || radius_uu <= 0.0
            || !intensity.is_finite()
            || intensity <= 0.0
        {
            return 0.0;
        }
        let eye = self.mover.eye();
        if !eye.iter().all(|c| c.is_finite()) {
            return 0.0;
        }
        let dx = origin[0] - eye[0];
        let dy = origin[1] - eye[1];
        let dz = origin[2] - eye[2];
        let dist_sq = dx * dx + dy * dy + dz * dz;
        if !dist_sq.is_finite() {
            return 0.0;
        }
        let dist_uu = sqrt_f64(dist_sq) as f32;
        self.add_wave14_explosion_trauma(dist_uu, radius_uu, intensity);
        self.camera_impulses
            .add_explosion_shake(dist_uu, radius_uu, intensity)
    }

    /// Emits a live floating combat damage entry into [`crate::hud_movie::FloatingDamageNumberFeed`]
    /// (`CRITICAL!`, elemental hex hues) from a 3D hit location (Wave 6 live wire; **UNVERIFIED**).
    pub(super) fn push_hud_floating_damage(
        &mut self,
        world_pos: [f64; 3],
        damage: f32,
        is_crit: bool,
        element: crate::hud_movie::DamageNumberElement,
    ) {
        if !damage.is_finite() || damage <= 0.0 {
            return;
        }
        let amount = damage.round().clamp(1.0, u32::MAX as f32) as u32;
        let (stage_x, stage_y) = if world_pos.iter().all(|c| c.is_finite())
            && self.mover.location.iter().all(|c| c.is_finite())
        {
            let eye = self.mover.eye();
            let [fwd, right, up] = rotator_axes(self.mover.view);
            let rel = [
                world_pos[0] - eye[0],
                world_pos[1] - eye[1],
                world_pos[2] - eye[2],
            ];
            let depth = (rel[0] * fwd[0] + rel[1] * fwd[1] + rel[2] * fwd[2]).max(64.0);
            let rx = (rel[0] * right[0] + rel[1] * right[1] + rel[2] * right[2]) / depth;
            let ry = (rel[0] * up[0] + rel[1] * up[1] + rel[2] * up[2]) / depth;
            let sx = (crate::hud_movie::HUD_STAGE_CX + rx * 420.0).clamp(64.0, 1216.0);
            let sy = (crate::hud_movie::HUD_STAGE_CY - ry * 280.0).clamp(64.0, 656.0);
            (sx, sy)
        } else {
            (crate::hud_movie::HUD_STAGE_CX, crate::hud_movie::HUD_STAGE_CY)
        };
        self.hud_damage_number_feed
            .push(amount, is_crit, element, stage_x, stage_y, 0.90);
        self.push_wave24_formatted_damage_popup(damage, is_crit, element);
    }

    /// Advances a live [`crate::challenges_movie::FirstHourChallengeKind`] challenge, pushing
    /// `HudToastKind::ChallengeCompleted` and `HudToastKind::BadassRank` notifications on rank-ups
    /// and refreshing `badass_rank_view` (Wave 6 live wire; **UNVERIFIED**).
    pub(super) fn record_first_hour_challenge(
        &mut self,
        kind: crate::challenges_movie::FirstHourChallengeKind,
        delta: u32,
    ) {
        if delta == 0 {
            return;
        }
        let prev_tokens = self.challenge_tracker.badass_tokens_available();
        let Some(update) = self.challenge_tracker.record_first_hour_progress(kind, delta) else {
            return;
        };
        if update.tiers_unlocked > 0 || update.rank_points_earned > 0 {
            let next_tokens = self.challenge_tracker.badass_tokens_available();
            let new_tokens = next_tokens.saturating_sub(prev_tokens);
            let rank_label = format!("Rank {}/5", update.new_tier);
            let _ = self.push_live_hud_toast_badass_rank(
                self.challenge_tracker.badass_rank(),
                new_tokens,
            );
            let _ = self.push_live_hud_toast_challenge_completed(kind.title(), Some(&rank_label));
            if update.tiers_unlocked > 0 {
                self.push_audio_cue(PlayAudioCue::ChallengeCompleted);
                self.enqueue_wave24_milestone_banner(crate::hud_movie::MilestoneBannerEntry::new(
                    crate::hud_movie::MilestoneBannerKind::ChallengeCompleted,
                    kind.title(),
                    format!("RANK {}/5", update.new_tier),
                ));
            }
            if new_tokens > 0 || update.rank_points_earned > 0 {
                self.push_audio_cue(PlayAudioCue::BadassRankUp);
                self.enqueue_wave24_milestone_banner(crate::hud_movie::MilestoneBannerEntry::new(
                    crate::hud_movie::MilestoneBannerKind::BadassRankUp,
                    format!("RANK {}", self.challenge_tracker.badass_rank()),
                    if new_tokens > 0 {
                        format!("+{new_tokens} BADASS TOKEN")
                    } else {
                        String::new()
                    },
                ));
            }
            self.badass_rank_view = Some(self.challenge_tracker.to_tab_view());
            self.badass_rank_revision = self.badass_rank_revision.saturating_add(1);
            if new_tokens > 0 {
                self.set_status_toast(format!(
                    "BADASS RANK {} (+{} TOKEN{})",
                    self.challenge_tracker.badass_rank(),
                    new_tokens,
                    if new_tokens == 1 { "" } else { "S" }
                ));
            }
        }
    }

    /// Idempotently spawns the dedicated first-hour boss loot fountain
    /// (`LootWorldState::spawn_first_hour_boss_loot`) once per boss per session so
    /// Knuckle Dragger, Boom & Bewm, and Captain Flynt never double-drop (Wave 6 live wire;
    /// **UNVERIFIED**).
    pub(super) fn maybe_spawn_first_hour_boss_loot(
        &mut self,
        pool: crate::loot::BossLootPoolKind,
        feet_pos: [f32; 3],
        enemy_level: u32,
    ) -> Vec<u64> {
        let key = match pool {
            crate::loot::BossLootPoolKind::KnuckleDragger => "knuckle_dragger",
            crate::loot::BossLootPoolKind::BoomBewm => "boom_bewm",
            crate::loot::BossLootPoolKind::CaptainFlynt => "captain_flynt",
            _ => return Vec::new(),
        };
        if self.dropped_first_hour_bosses.contains(key) {
            return Vec::new();
        }
        self.dropped_first_hour_bosses.insert(key.to_string());
        let snapped_z = self.snap_story_actor_feet_z(feet_pos);
        let safe_z = if snapped_z.is_finite() {
            snapped_z
        } else {
            feet_pos[2]
        };
        let yaw = f64::from(self.mover.view.yaw) * (std::f64::consts::TAU / 65536.0);
        self.record_wave23_boss_loot_fountain_plan(
            [feet_pos[0], feet_pos[1], safe_z],
            yaw,
            self.sim_time_sec.to_bits() as u64 ^ u64::from(enemy_level.max(1)),
        );
        self.loot.spawn_first_hour_boss_loot(
            pool,
            [feet_pos[0], feet_pos[1], safe_z],
            yaw,
            enemy_level.max(1),
            true,
        )
    }

    /// Read-only view of the live camera impulse / explosion trauma shake controller (Wave 6).
    pub fn camera_impulses(&self) -> &crate::camera::CombatCameraFeel {
        &self.camera_impulses
    }

    /// Current explosion/boss camera shake trauma in `0.0..=1.0` (Wave 6).
    pub fn camera_trauma(&self) -> f32 {
        self.camera_impulses.trauma()
    }

    /// True while the brief `1.5 s` post-Second-Wind invulnerability grace window is active (Wave 6).
    pub fn is_second_wind_invulnerable(&self) -> bool {
        self.host_down.is_second_wind_invulnerable()
    }

    /// Remaining `1.5 s` post-Second-Wind invulnerability grace duration in seconds (Wave 6).
    pub fn second_wind_invuln_remaining_sec(&self) -> f32 {
        self.host_down.second_wind_invuln_remaining_sec()
    }

    /// Read-only view of the live first-hour Badass Challenge tracker (Wave 6).
    pub fn challenge_tracker(&self) -> &crate::challenges_movie::ChallengeTracker {
        &self.challenge_tracker
    }

    /// Mutable access to the live first-hour Badass Challenge tracker (Wave 6).
    pub fn challenge_tracker_mut(&mut self) -> &mut crate::challenges_movie::ChallengeTracker {
        &mut self.challenge_tracker
    }

    /// Read-only view of the live prioritized HUD toast queue (`HudToastKind::BadassRank`, etc.; Wave 6).
    pub fn hud_toast_queue(&self) -> &crate::hud_movie::HudToastQueue {
        &self.hud_toast_queue
    }

    /// Read-only view of the live `hud_movie` directional incoming-damage arc queue (Wave 6).
    pub fn hud_damage_arcs(&self) -> &crate::hud_movie::DirectionalDamageArcState {
        &self.hud_damage_arcs
    }

    /// Read-only view of the live `hud_movie` floating damage number feed (Wave 6).
    pub fn hud_damage_number_feed(&self) -> &crate::hud_movie::FloatingDamageNumberFeed {
        &self.hud_damage_number_feed
    }

    /// Read-only view of the live [`crate::movement::PlayerMovementController`] tracking Maya's
    /// pre-landing jump buffer (Wave 6).
    pub fn movement_controller(&self) -> &crate::movement::PlayerMovementController {
        &self.movement_controller
    }

    /// Remaining pre-landing jump buffer window in seconds (`0.0..=JUMP_BUFFER_WINDOW_SEC`; Wave 6).
    pub fn jump_buffer_remaining_sec(&self) -> f64 {
        self.movement_controller.jump_buffer_remaining_sec()
    }

    /// True if the dedicated first-hour boss loot fountain for `pool` has already dropped this session.
    pub fn has_dropped_first_hour_boss(&self, pool: crate::loot::BossLootPoolKind) -> bool {
        let key = match pool {
            crate::loot::BossLootPoolKind::KnuckleDragger => "knuckle_dragger",
            crate::loot::BossLootPoolKind::BoomBewm => "boom_bewm",
            crate::loot::BossLootPoolKind::CaptainFlynt => "captain_flynt",
            _ => return false,
        };
        self.dropped_first_hour_bosses.contains(key)
    }

    /// True once Hammerlock's Liar's Berg starter shield reward has been granted this session.
    pub fn hammerlock_starter_shield_gifted(&self) -> bool {
        self.hammerlock_starter_shield_gifted
    }

    /// Awards XP, emits a floating `+XP` popup, and triggers a celebratory `"LEVEL UP!"` banner +
    /// skill point + full heal when crossing a level threshold (lane WD-INT / WD3; **UNVERIFIED**).
    pub(super) fn award_player_xp(&mut self, xp: u32) {
        self.award_player_xp_with_popup(xp, true);
    }

    /// Awards XP with explicit control over floating `p1.xp` kill popups: combat kills pass
    /// `emit_floating_popup = true`, while plot mission turn-ins pass `false` (`ORACLE-LIVE-2`
    /// `hud_bootup_truth.json` / `mission_turnin_truth.json`: plot turn-in XP flashes `p1.xpbar`
    /// without spawning a floating kill `+XP` popup).
    pub(super) fn award_player_xp_with_popup(&mut self, xp: u32, emit_floating_popup: bool) {
        if xp == 0 {
            return;
        }
        let prev_need = xp_required_for_next_level(self.player_level).max(1) as f32;
        let prev_frac = ((self.player_experience.max(0) as f32) / prev_need).clamp(0.0, 1.0);
        self.player_experience = self.player_experience.saturating_add(i64::from(xp));
        if emit_floating_popup {
            if self.xp_popups.len() >= 6 {
                self.xp_popups.remove(0);
            }
            self.xp_popups.push(XpPopupEntry {
                xp_amount: xp,
                age_s: 0.0,
                max_age_s: XP_POPUP_DURATION_S,
            });
        }
        self.push_audio_cue(PlayAudioCue::XpGain);
        let mut leveled_up = false;
        while self.player_level < MAX_LEVEL {
            let need = xp_required_for_next_level(self.player_level);
            if self.player_experience >= need {
                self.player_experience -= need;
                self.player_level = self.player_level.saturating_add(1).min(MAX_LEVEL);
                self.saved_skill_points_unspent = self.saved_skill_points_unspent.saturating_add(1);
                self.level_up_count = self.level_up_count.saturating_add(1);
                leveled_up = true;
            } else {
                break;
            }
        }
        let new_need = xp_required_for_next_level(self.player_level).max(1) as f32;
        let new_frac = ((self.player_experience.max(0) as f32) / new_need).clamp(0.0, 1.0);
        self.notify_wave17_xp_gain(prev_frac, new_frac, xp, leveled_up, self.player_level);
        if let Some(mission) = self.sanctuary_mission.as_mut() {
            let need = xp_required_for_next_level(self.player_level).max(1);
            let pct = ((self.player_experience.max(0) * 100) / need).clamp(0, 99) as u8;
            mission.set_player_progression(self.player_level, pct);
        }
        if leveled_up {
            self.melee_state
                .set_player_level(self.player_level.clamp(1, 80) as u8);
            if self.campaign_start_profile.is_some() {
                self.host_max_health =
                    crate::loadout::bl2_player_max_health_for_level(self.player_level);
            }
            self.host_health = self.host_max_health;
            self.host_shield = self.host_max_shield;
            self.level_up_banner = Some((
                LevelUpBannerState {
                    new_level: self.player_level.clamp(1, 80) as u8,
                    alpha: 1.0,
                    skill_point_awarded: true,
                },
                LEVEL_UP_BANNER_DURATION_S,
            ));
            self.push_audio_cue(PlayAudioCue::LevelUp);
            self.push_audio_cue(PlayAudioCue::LevelUpFanfare);
            self.set_status_toast(format!("LEVEL UP! LV {}", self.player_level));
            let _ = self.push_live_hud_toast_level_up(self.player_level);
            let _ = self.vendors.refresh_for_player_level(self.player_level);
            self.enqueue_wave24_milestone_banner(crate::hud_movie::MilestoneBannerEntry::new(
                crate::hud_movie::MilestoneBannerKind::LevelUp,
                format!("LEVEL {}", self.player_level),
                "+1 SKILL POINT",
            ));
        }
    }

    /// Evaluates shield-break rising edge (`prev_shield > 0.0 && host_shield <= 0.0`), pulsing HUD
    /// `p1.shielddown` and triggering any equipped Nova Shield burst (lane WD-INT / WD6 / WD7; **UNVERIFIED**).
    pub(super) fn on_player_shield_damaged(&mut self, prev_shield: f32) {
        if !(prev_shield.is_finite() && prev_shield > 0.0 && self.host_shield <= 0.0) {
            return;
        }
        self.shield_breaking_pulse = true;
        self.trigger_wave24_shield_break_alert();
        let nova = eval_shield_break_nova(prev_shield, self.host_shield, &self.equipped_gear_stats.shield)
            .map(|(dmg, rad, elem)| (dmg, rad, elem.to_string()));
        if let Some((nova_dmg, nova_rad, elem_name)) = nova {
            let center = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let vfx_elem = element_name_to_vfx(&elem_name);
            let range_elem = vfx_element_to_range(vfx_elem);
            self.pending_elemental_bursts.push((center, vfx_elem, nova_rad));
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);

            let targets: Vec<(String, [f64; 3])> = self
                .sanctuary_range
                .combatants()
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.id.clone(), c.location))
                .collect();
            let rad_sq = f64::from(nova_rad) * f64::from(nova_rad);
            let mut hit_any = false;
            let mut killed_any = false;
            for (id, loc) in targets {
                let dx = loc[0] - self.mover.location[0];
                let dy = loc[1] - self.mover.location[1];
                let dz = loc[2] - self.mover.location[2];
                if dx * dx + dy * dy + dz * dz <= rad_sq
                    && let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        &id,
                        f64::from(nova_dmg),
                        range_elem,
                        false,
                        f64::from(nova_dmg) * 0.25,
                        0.45,
                        Some(loc),
                    )
                {
                    self.record_damaged_range_enemy(&id, dmg_ev.killed);
                    let nova_hud_elem = match vfx_elem {
                        VfxElement::Fire => crate::hud_movie::DamageNumberElement::Incendiary,
                        VfxElement::Shock => crate::hud_movie::DamageNumberElement::Shock,
                        VfxElement::Corrosive => crate::hud_movie::DamageNumberElement::Corrosive,
                        VfxElement::Slag => crate::hud_movie::DamageNumberElement::Slag,
                        VfxElement::Explosive => crate::hud_movie::DamageNumberElement::Explosive,
                        VfxElement::Kinetic => crate::hud_movie::DamageNumberElement::Normal,
                    };
                    self.push_hud_floating_damage(loc, dmg_ev.amount, false, nova_hud_elem);
                    let amt_u32 = dmg_ev.amount.round().clamp(1.0, u32::MAX as f32) as u32;
                    if vfx_elem == VfxElement::Fire {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::IncendiaryDamage,
                            amt_u32,
                        );
                    } else if vfx_elem == VfxElement::Explosive {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::ExplosiveDamage,
                            amt_u32,
                        );
                    }
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
                    if !dmg_ev.killed {
                        let _ = self.sanctuary_range.notify_enemy_hit_stagger(&id, 0.35);
                    }
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
            }
            if hit_any {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                self.trigger_hitmarker(false, killed_any, Some(range_elem.color_rgb()));
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            // Also apply Shield Break Nova to live `WorldEncounterDirector` enemies (lane PHASE-BC-LIVE-WIRE; UNVERIFIED).
            let world_elem = match vfx_elem {
                VfxElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
                VfxElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
                VfxElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
                VfxElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
                VfxElement::Kinetic | VfxElement::Explosive => None,
            };
            self.damage_enemies_in_radius(
                self.mover.location,
                f64::from(nova_rad),
                nova_dmg,
                world_elem,
            );
        }
    }

    /// Builds a [`GrenadeSpec`] from equipped Grenade Mod + Badass Rank and throws it via [`GrenadePool`]
    /// (lane WD-INT / WD1 / WD6; **UNVERIFIED** host stand-in).
    pub(super) fn throw_active_grenade(&mut self) -> bool {
        if self.grenade_count == 0 {
            return false;
        }
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let origin = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let dir = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        let floor_z = (self.mover.location[2] - self.mover.params.shape.half_height()) as f32;
        self.grenade_pool.set_floor_z(floor_z);

        let g = &self.equipped_gear_stats.grenade;
        let lv = self.player_level.clamp(1, 80);
        let mut lv_scale = 1.0_f64;
        for _ in 1..lv {
            lv_scale *= 1.13;
        }
        let base_damage = if g.damage.is_finite() && g.damage > 0.0 {
            // `equipped_gear_stats.grenade.damage` already folds in BadassStat::GrenadeDamage.
            g.damage
        } else {
            let bar_mult = 1.0 + self.badass_rank.effective_bonus_fraction(BadassStat::GrenadeDamage);
            (120.0 * lv_scale) as f32 * bar_mult
        };
        let spec = GrenadeSpec {
            damage: base_damage,
            blast_radius_uu: g.blast_radius_uu,
            fuse_time_s: g.fuse_time_s,
            element: element_name_to_vfx(&g.element_name),
            delivery: grenade_delivery_from_tag(&g.delivery_tag),
            child_count: 4,
        }
        .sanitized();

        let mod_hint = self
            .inventory
            .equipped_gear[GearSlotKind::GrenadeMod.index()]
            .as_ref()
            .map(|item| format!("{} {}", item.title, g.delivery_tag))
            .unwrap_or_else(|| g.delivery_tag.clone());
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let thrown = self.grenade_pool.throw_mod_with_trace(
            origin,
            dir,
            &mod_hint,
            spec,
            |from, to| {
                let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                let tr = world.trace(&RAY_SHAPE, start, end);
                if tr.blocked() && !tr.start_solid {
                    Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ))
                } else {
                    None
                }
            },
        );
        if thrown.is_some() {
            self.grenade_count = self.grenade_count.saturating_sub(1);
            self.grenade_throw_timer_s = GRENADE_THROW_ANIM_DURATION_S;
            self.push_audio_cue(PlayAudioCue::GrenadeThrow);
            true
        } else {
            false
        }
    }

    /// Steps live ballistic grenades, emitting bounce/explosion audio, elemental bursts, AoE damage,
    /// hitmarkers, and kill XP (lane WD-INT / WD1 / WD3 / WD8; **UNVERIFIED** host stand-in).
    pub(super) fn step_grenades(&mut self, dt: f32) {
        if self.grenade_throw_timer_s > 0.0 {
            self.grenade_throw_timer_s = (self.grenade_throw_timer_s - dt).max(0.0);
        }
        if self.grenade_pool.is_empty() {
            return;
        }
        let prev_bounces: u32 = self
            .grenade_pool
            .active()
            .iter()
            .map(|g| u32::from(g.bounce_count))
            .sum();
        // Snapshot active parent MIRV grenades prior to stepping so any parent that splits this
        // tick emits `Wave13VfxEvent::MirvSplitBurst` at its exact detonation apex (`UNVERIFIED`).
        let mirv_parents_before: Vec<(u64, [f32; 3], usize)> = self
            .grenade_pool
            .active()
            .iter()
            .filter(|g| {
                !g.is_child
                    && (matches!(g.payload(), crate::projectiles::GrenadePayload::Mirv { .. })
                        || g.spec.delivery == crate::projectiles::GrenadeDelivery::Mirv)
            })
            .map(|g| {
                let child_count = match g.payload() {
                    crate::projectiles::GrenadePayload::Mirv { child_count } => {
                        usize::from(child_count.max(1))
                    }
                    _ => usize::from(g.spec.child_count.clamp(2, 6)),
                };
                (g.id, g.pos, child_count)
            })
            .collect();
        let mut enemy_positions: Vec<[f32; 3]> = self
            .sanctuary_range
            .combatants()
            .iter()
            .filter(|c| c.alive)
            .map(|c| [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32])
            .collect();
        if let Some(director) = self.world_encounters.as_ref() {
            for e in director.enemies().values() {
                if e.is_alive() && e.location.iter().all(|c| c.is_finite()) {
                    enemy_positions.push([e.location[0] as f32, e.location[1] as f32, e.location[2] as f32]);
                }
            }
        }
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 4.0, half_height: 4.0 };
        let world = &self.world;
        let report = self
            .grenade_pool
            .step_with_signals(dt, &enemy_positions, |from, to| {
                let start = [f64::from(from[0]), f64::from(from[1]), f64::from(from[2])];
                let end = [f64::from(to[0]), f64::from(to[1]), f64::from(to[2])];
                let tr = world.trace(&RAY_SHAPE, start, end);
                if tr.blocked() && !tr.start_solid {
                    Some((
                        [tr.end[0] as f32, tr.end[1] as f32, tr.end[2] as f32],
                        [tr.normal[0] as f32, tr.normal[1] as f32, tr.normal[2] as f32],
                    ))
                } else {
                    None
                }
            });
        let detonations = report.detonations;
        let next_bounces: u32 = self
            .grenade_pool
            .active()
            .iter()
            .map(|g| u32::from(g.bounce_count))
            .sum();
        if next_bounces > prev_bounces {
            self.push_audio_cue(PlayAudioCue::GrenadeBounce);
        }
        // Emit live MIRV child split bursts (`vfx.spawn_mirv_split_burst_fx`) when parent MIRVs
        // detonate and spawn sub-grenades (Wave 13C live wire; **UNVERIFIED**).
        if report.spawned_child_count > 0 {
            let mut emitted_mirv = false;
            for (parent_id, last_pos, expected_children) in &mirv_parents_before {
                let still_alive = self
                    .grenade_pool
                    .active()
                    .iter()
                    .any(|g| g.id == *parent_id);
                if !still_alive {
                    let apex_pos = detonations
                        .iter()
                        .find(|d| !d.is_child && d.pos.iter().all(|c| c.is_finite()))
                        .map(|d| d.pos)
                        .unwrap_or(*last_pos);
                    let children = (*expected_children).min(report.spawned_child_count).max(1);
                    self.push_wave13_vfx_event(Wave13VfxEvent::MirvSplitBurst {
                        apex_pos,
                        child_count: children,
                    });
                    emitted_mirv = true;
                }
            }
            if !emitted_mirv
                && let Some(det) = detonations
                    .iter()
                    .find(|d| !d.is_child && d.pos.iter().all(|c| c.is_finite()))
            {
                self.push_wave13_vfx_event(Wave13VfxEvent::MirvSplitBurst {
                    apex_pos: det.pos,
                    child_count: report.spawned_child_count,
                });
            }
        }
        // Emit live Tesla grenade shock-arc pulses (`vfx.spawn_tesla_arc_pulse_fx`) on Shock
        // elemental nova bursts (Wave 13C live wire; **UNVERIFIED**).
        for nova in &report.elemental_novas {
            if nova.element == DamageElement::Shock
                && nova.origin.iter().all(|c| c.is_finite())
                && nova.nova_radius_uu.is_finite()
                && nova.nova_radius_uu > 0.0
            {
                self.push_wave13_vfx_event(Wave13VfxEvent::TeslaArcPulse {
                    center: nova.origin,
                    radius_uu: nova.nova_radius_uu,
                });
            }
        }
        for det in detonations {
            self.push_audio_cue(PlayAudioCue::GrenadeExplosion);
            let _ = self.trigger_explosion_camera_shake(
                [f64::from(det.pos[0]), f64::from(det.pos[1]), f64::from(det.pos[2])],
                (det.blast_radius_uu * 5.0).max(2_400.0),
                0.70,
            );
            self.pending_elemental_bursts
                .push((det.pos, det.element, det.blast_radius_uu));
            let range_elem = vfx_element_to_range(det.element);
            let hud_elem = match det.element {
                VfxElement::Fire => crate::hud_movie::DamageNumberElement::Incendiary,
                VfxElement::Shock => crate::hud_movie::DamageNumberElement::Shock,
                VfxElement::Corrosive => crate::hud_movie::DamageNumberElement::Corrosive,
                VfxElement::Slag => crate::hud_movie::DamageNumberElement::Slag,
                VfxElement::Explosive => crate::hud_movie::DamageNumberElement::Explosive,
                VfxElement::Kinetic => crate::hud_movie::DamageNumberElement::Normal,
            };
            let status_chance = if matches!(
                range_elem,
                RangeDamageElement::Fire
                    | RangeDamageElement::Shock
                    | RangeDamageElement::Corrosive
                    | RangeDamageElement::Slag
            ) {
                0.45
            } else {
                0.0
            };
            let targets: Vec<(String, [f64; 3])> = self
                .sanctuary_range
                .combatants()
                .iter()
                .filter(|c| c.alive)
                .map(|c| (c.id.clone(), c.location))
                .collect();
            let mut hit_any = false;
            let mut killed_any = false;
            for (id, loc) in targets {
                let target_f32 = [loc[0] as f32, loc[1] as f32, loc[2] as f32];
                let dmg = grenade_aoe_damage(&det, target_f32);
                if dmg > 0.0
                    && let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        &id,
                        f64::from(dmg),
                        range_elem,
                        false,
                        f64::from(dmg) * 0.25,
                        status_chance,
                        Some(loc),
                    )
                {
                    self.record_damaged_range_enemy(&id, dmg_ev.killed);
                    self.push_hud_floating_damage(loc, dmg_ev.amount, false, hud_elem);
                    let amt_u32 = dmg_ev.amount.round().clamp(1.0, u32::MAX as f32) as u32;
                    if det.element == VfxElement::Fire {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::IncendiaryDamage,
                            amt_u32,
                        );
                    } else {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::ExplosiveDamage,
                            amt_u32,
                        );
                    }
                    hit_any = true;
                    killed_any |= dmg_ev.killed;
                    if !dmg_ev.killed {
                        let _ = self.sanctuary_range.notify_enemy_hit_stagger(&id, 0.35);
                    }
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
            }
            if hit_any {
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                self.trigger_hitmarker(false, killed_any, Some(range_elem.color_rgb()));
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            // Also apply grenade AoE detonation to live `WorldEncounterDirector` enemies (lane PHASE-BC-LIVE-WIRE; UNVERIFIED).
            let world_targets: Vec<(u64, [f64; 3])> = self
                .world_encounters
                .as_ref()
                .map(|d| {
                    d.enemies()
                        .iter()
                        .filter_map(|(&id, e)| e.is_alive().then_some((id, e.location)))
                        .collect()
                })
                .unwrap_or_default();
            let world_elem = match det.element {
                VfxElement::Fire => Some(crate::ai::ElementalDotKind::Fire),
                VfxElement::Shock => Some(crate::ai::ElementalDotKind::Shock),
                VfxElement::Corrosive => Some(crate::ai::ElementalDotKind::Corrosive),
                VfxElement::Slag => Some(crate::ai::ElementalDotKind::Slag),
                VfxElement::Kinetic | VfxElement::Explosive => None,
            };
            for (eid, loc) in world_targets {
                let target_f32 = [loc[0] as f32, loc[1] as f32, loc[2] as f32];
                let dmg = grenade_aoe_damage(&det, target_f32);
                if dmg > 0.0 {
                    let amt_u32 = dmg.round().clamp(1.0, u32::MAX as f32) as u32;
                    if det.element != VfxElement::Fire {
                        self.record_first_hour_challenge(
                            crate::challenges_movie::FirstHourChallengeKind::ExplosiveDamage,
                            amt_u32,
                        );
                    }
                    let _ = self.damage_world_enemy(
                        eid,
                        dmg,
                        world_elem,
                        false,
                        dmg * 0.25,
                        3.0,
                        Some(loc),
                    );
                }
            }
        }
        // Handle WB-3 grenade mod archetype signals: Bouncing Betty pop cue, Singularity pull VFX,
        // and Transfusion heal orbs (`report.detonations` above already handles pulse/nova AoE
        // damage and primary burst VFX without double-applying; UNVERIFIED host stand-in).
        for pulse in &report.bouncing_betty_pulses {
            self.push_audio_cue(PlayAudioCue::GrenadeBounce);
            if pulse.center_uu.iter().all(|c| c.is_finite()) && pulse.spin_yaw_rad.is_finite() {
                self.push_wave13_vfx_event(Wave13VfxEvent::BouncingBettyPulse {
                    center: pulse.center_uu,
                    yaw_rad: pulse.spin_yaw_rad,
                    element: damage_element_to_vfx_w13(pulse.element),
                });
            }
        }
        for pull in &report.singularity_pulls {
            let pulled_positions: Vec<[f32; 3]> = pull
                .target_impulses
                .iter()
                .filter_map(|imp| enemy_positions.get(imp.target_index).copied())
                .collect();
            self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                center: pull.origin,
                pull_radius_uu: pull.pull_radius_uu,
                pulled_positions,
            });
        }
        let player_eye = self.mover.eye();
        let player_pos_f32 = [player_eye[0] as f32, player_eye[1] as f32, player_eye[2] as f32];
        for trans in &report.transfusion_spawns {
            let r_sq = trans.blast_radius_uu.max(1.0) * trans.blast_radius_uu.max(1.0);
            let hit_enemy = enemy_positions.iter().any(|p| {
                let dx = p[0] - trans.origin[0];
                let dy = p[1] - trans.origin[1];
                let dz = p[2] - trans.origin[2];
                dx * dx + dy * dy + dz * dz <= r_sq
            });
            if hit_enemy {
                let heal = trans.heal_per_orb.max(0.0) * f32::from(trans.orb_count.max(1));
                self.heal_host_player(heal);
                self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                    origin: trans.origin,
                    target: player_pos_f32,
                    orb_count: usize::from(trans.orb_count.max(1)),
                });
            }
        }
    }

    /// Triggers a first-person melee strike (`V`) incorporating level scaling, equipped gear / BAR melee
    /// bonus, Roid shield depleted bonus, and Decepti0n / Buzz Axe Rampage multipliers (lane WD-INT / WD1 / WD5 / WD6; **UNVERIFIED**).
    pub(super) fn trigger_melee_strike(&mut self) -> bool {
        // `equipped_gear_stats.melee_damage_bonus` already folds in BadassStat::MeleeDamage.
        let skill_melee_mult = self.equipped_gear_stats.melee_damage_bonus;
        let bladed_bonus = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map_or(0.0, |slot| {
                let t = slot.display_name.to_ascii_lowercase();
                if t.contains("bayonet") || t.contains("bladed") || t.contains("rapier") || t.contains("law") {
                    0.50
                } else {
                    0.0
                }
            });
        let level = self.player_level.clamp(1, 80) as u8;
        if self.melee_state.trigger_at_level(level, skill_melee_mult, bladed_bonus) {
            self.pending_melee_roid_bonus =
                eval_roid_melee_bonus(self.host_shield, &self.equipped_gear_stats.shield);
            self.push_audio_cue(PlayAudioCue::MeleeSwing);
            true
        } else {
            false
        }
    }

    /// Steps [`MeleeState`] and resolves front-cone melee impact (`<= 185 UU`) with Roid + Decepti0n /
    /// Buzz Axe multipliers, stagger, audio, floating damage, and hitmarker (lane WD-INT / WD1; **UNVERIFIED**).
    pub(super) fn step_melee(&mut self, dt: f32) {
        let Some(strike) = self.melee_state.step(dt) else {
            return;
        };
        let roid_bonus = std::mem::take(&mut self.pending_melee_roid_bonus);
        let was_stealth = self.skill_runtime.is_cloaked() || self.action_skill.stealth_active();
        let action_melee_mult = if was_stealth {
            let m = if self.skill_runtime.is_cloaked() {
                let (_, melee_mult) = self.skill_runtime.break_cloak_bonus();
                let mut dummy = ProjectileVisualFrame::default();
                let evs = self.skill_runtime.on_player_attack();
                self.process_skill_runtime_events(evs, &mut dummy);
                let _ = self.action_skill.break_deception_on_attack();
                melee_mult
            } else {
                self.action_skill.break_deception_on_attack().1
            };
            m
        } else {
            self.skill_runtime
                .live_melee_multiplier()
                .max(self.action_skill.melee_damage_multiplier())
        };
        let total_damage = ((strike.damage + roid_bonus) * action_melee_mult).max(1.0);

        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let max_range = f64::from(strike.range_uu);

        let mut best: Option<(String, [f64; 3], f64)> = None;
        for c in self.sanctuary_range.combatants() {
            if !c.alive || !c.location.iter().all(|v| v.is_finite()) {
                continue;
            }
            let target_pt = [c.location[0], c.location[1], c.location[2] + 32.0];
            let dx = target_pt[0] - eye[0];
            let dy = target_pt[1] - eye[1];
            let dz = target_pt[2] - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > max_range {
                continue;
            }
            let dot = if dist <= 1e-4 {
                1.0
            } else {
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
            };
            if dot < MELEE_AIM_CONE_MIN_DOT {
                continue;
            }
            if best.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                best = Some((c.id.clone(), target_pt, dist));
            }
        }

        if let Some((target_id, hit_pt, _)) = best {
            let crit_zone = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.id == target_id)
                .is_some_and(|c| {
                    let half_h = if c.capsule_half_height_uu.is_finite() && c.capsule_half_height_uu > 0.0 {
                        c.capsule_half_height_uu
                    } else {
                        82.0
                    };
                    let enemy_pos = [
                        c.location[0] as f32,
                        c.location[1] as f32,
                        (c.location[2] - half_h) as f32,
                    ];
                    let enemy_height = (2.0 * half_h) as f32;
                    let hit_f = [hit_pt[0] as f32, hit_pt[1] as f32, hit_pt[2] as f32];
                    is_crit_hit_position(enemy_pos, enemy_height, hit_f)
                });
            let is_melee_crit = was_stealth || crit_zone;
            // When `strike.stagger` is set without an actual critical hit, apply non-crit damage
            // and trigger `notify_enemy_hit_stagger` directly so melee stagger animates without
            // falsely marking body melee hits as critical (lane WFG-INT / WF6; UNVERIFIED).
            let (raw_arg, crit_arg) = (f64::from(total_damage), is_melee_crit);
            if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                &target_id,
                raw_arg,
                RangeDamageElement::Kinetic,
                crit_arg,
                0.0,
                0.0,
                Some(hit_pt),
            ) {
                self.record_damaged_range_enemy(&target_id, dmg_ev.killed);
                self.push_hud_floating_damage(
                    hit_pt,
                    dmg_ev.amount,
                    is_melee_crit,
                    crate::hud_movie::DamageNumberElement::Normal,
                );
                if is_melee_crit {
                    self.record_first_hour_challenge(
                        crate::challenges_movie::FirstHourChallengeKind::CriticalHits,
                        1,
                    );
                }
                if strike.stagger && !dmg_ev.killed {
                    let _ = self.sanctuary_range.notify_enemy_hit_stagger(&target_id, 0.45);
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    if dmg_ev.killed {
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                }
                self.push_audio_cue(PlayAudioCue::MeleeImpact);
                self.trigger_hitmarker(is_melee_crit, dmg_ev.killed, None);
                if dmg_ev.killed && self.skill_runtime.is_melee_rampage() {
                    let mut dummy = ProjectileVisualFrame::default();
                    let evs = self.skill_runtime.on_melee_kill();
                    self.process_skill_runtime_events(evs, &mut dummy);
                }
                for kill_ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(kill_ev);
                }
            }
            return;
        }
        // Check `WorldEncounterDirector` enemies inside melee cone when no Sanctuary range target was hit.
        let mut best_world: Option<(u64, [f64; 3], f64)> = None;
        if let Some(director) = self.world_encounters.as_ref() {
            for (&eid, e) in director.enemies() {
                if !e.is_alive() || !e.location.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let target_pt = [e.location[0], e.location[1], e.location[2] + 32.0];
                let dx = target_pt[0] - eye[0];
                let dy = target_pt[1] - eye[1];
                let dz = target_pt[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                if !dist.is_finite() || dist > max_range {
                    continue;
                }
                let dot = if dist <= 1e-4 {
                    1.0
                } else {
                    (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) / dist
                };
                if dot < MELEE_AIM_CONE_MIN_DOT {
                    continue;
                }
                if best_world.as_ref().is_none_or(|(_, _, bd)| dist < *bd) {
                    best_world = Some((eid, target_pt, dist));
                }
            }
        }
        if let Some((eid, hit_pt, _)) = best_world
            && let Some(outcome) = self.damage_world_enemy(
                eid,
                total_damage,
                None,
                was_stealth,
                0.0,
                0.0,
                Some(hit_pt),
            )
        {
            self.push_audio_cue(PlayAudioCue::MeleeImpact);
            if outcome.killed && self.skill_runtime.is_melee_rampage() {
                let mut dummy = ProjectileVisualFrame::default();
                let evs = self.skill_runtime.on_melee_kill();
                self.process_skill_runtime_events(evs, &mut dummy);
            }
            return;
        }
        // Check `EarlyCampaignController` hostile actors & destructibles when no range/world enemy was hit.
        self.apply_early_campaign_melee_hit(eye, fwd, max_range, total_damage);
        // Melee smashing a Bullymong pile pops it open with authentic Wwise audio & 3D loot drops.
        if !self.loot_containers.is_empty() {
            let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
            let melee_end = [
                (eye[0] + fwd[0] * max_range) as f32,
                (eye[1] + fwd[1] * max_range) as f32,
                (eye[2] + fwd[2] * max_range - 20.0) as f32,
            ];
            if let Some(cid) = self
                .loot_containers
                .nearest_closed_smashable_on_segment(eye_f, melee_end, 85.0)
            {
                let mut ignored_cues = Vec::new();
                if self.open_loot_container_by_id(cid, &mut ignored_cues) {
                    self.push_audio_cue(PlayAudioCue::MeleeImpact);
                }
            }
        }
    }

    /// Spawns real 3D [`LootPickup`] items from WD2 [`ContainerLootDropSpec`] entries: stationary
    /// socket-bound perched items when `drop_spec.is_perched()` is `true` (all lockers, cabinets,
    /// safes, boxes, crates, dumpsters, toilets, weapon chests) tracking live unfolding tray poses
    /// via [`Self::container_socket_poses`], and parabolic arc-ejected items when
    /// `!drop_spec.is_perched()` (`BullymongPile`; lanes WD-INT / W5-INT / W5-5 / W6B-INT-WIRE-ALL;
    /// **UNVERIFIED**).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn spawn_container_loot_drops(
        &mut self,
        container_id: u32,
        mesh_hint: crate::interact::LootContainerMeshHint,
        container_pos: [f32; 3],
        container_yaw_rad: f32,
        initial_open_fraction: f32,
        drops: &[crate::interact::ContainerLootDropSpec],
    ) {
        let level = self.player_level.max(1);
        let container_yaw_deg = if container_yaw_rad.is_finite() {
            container_yaw_rad.to_degrees()
        } else {
            0.0
        };
        for (idx, drop_spec) in drops.iter().enumerate() {
            let origin = drop_spec.origin;
            let perched = drop_spec.is_perched();
            let attachment_socket = drop_spec.attachment_socket;
            let (spawn_pos, spawn_yaw_deg, spawn_pitch_deg, spawn_basis) = if perched
                && let Some(sock) = attachment_socket
                && let Some((sock_pos, sock_yaw, sock_pitch, sock_basis)) = self
                    .container_socket_poses
                    .evaluate_socket_world_pose_with_basis(
                        mesh_hint,
                        container_pos,
                        container_yaw_rad,
                        sock,
                        initial_open_fraction,
                    )
                && sock_pos.iter().all(|c| c.is_finite())
                && sock_yaw.is_finite()
                && sock_pitch.is_finite()
            {
                (sock_pos, sock_yaw, sock_pitch, Some(sock_basis))
            } else {
                (origin, container_yaw_deg, 0.0, None)
            };
            let safe_origin = if origin.iter().all(|c| c.is_finite()) {
                origin
            } else {
                container_pos
            };
            let safe_vel = if drop_spec.velocity.iter().all(|c| c.is_finite()) {
                drop_spec.velocity
            } else {
                [0.0; 3]
            };
            let drop_probe_up = 64.0;
            let drop_probe_down = 600.0;
            let floor_z_fallback = self
                .probe_story_actor_floor_z(
                    [
                        safe_origin[0] + safe_vel[0] * 0.35,
                        safe_origin[1] + safe_vel[1] * 0.35,
                        safe_origin[2],
                    ],
                    drop_probe_up,
                    drop_probe_down,
                )
                .map(|z| z + crate::loot::LOOT_REST_Z_OFFSET_UU)
                .unwrap_or(safe_origin[2] - 28.0);
            let spawn_ballistic_item =
                |loot: &mut LootWorldState,
                 kind: LootPickupKind,
                 flavor: Option<crate::loot::StaticPickupFlavor>| {
                    let _ = loot.spawn_pickup_ballistic(
                        safe_origin,
                        safe_vel,
                        floor_z_fallback,
                        kind,
                        flavor,
                        None,
                    );
                };
            let spawn_perched_item =
                |loot: &mut LootWorldState,
                 kind: LootPickupKind,
                 flavor: Option<crate::loot::StaticPickupFlavor>| {
                    let pid = if let Some(sock) = attachment_socket {
                        loot.spawn_perched_container_pickup(
                            spawn_pos,
                            spawn_yaw_deg,
                            spawn_pitch_deg,
                            kind,
                            flavor,
                            container_id,
                            sock,
                            initial_open_fraction,
                        )
                    } else {
                        loot.spawn_perched_pickup(
                            spawn_pos,
                            spawn_yaw_deg,
                            spawn_pitch_deg,
                            kind,
                            flavor,
                            None,
                        )
                    };
                    if let Some(basis) = spawn_basis {
                        loot.set_pickup_orientation(pid, Some(basis));
                    }
                };
            match drop_spec.item_kind {
                ContainerDropItemKind::AmmoBox => {
                    let fam = match (self.loot_container_open_seq as usize + idx) % 4 {
                        0 => WeaponFamily::Pistol,
                        1 => WeaponFamily::Smg,
                        2 => WeaponFamily::AssaultRifle,
                        _ => WeaponFamily::Shotgun,
                    };
                    let amount = match fam {
                        WeaponFamily::Pistol | WeaponFamily::AssaultRifle => 18,
                        WeaponFamily::Smg => 24,
                        WeaponFamily::Shotgun => 8,
                        WeaponFamily::SniperRifle => 6,
                        WeaponFamily::Launcher => 3,
                    };
                    let kind = LootPickupKind::Ammo { family: fam, amount };
                    if perched {
                        spawn_perched_item(
                            &mut self.loot,
                            kind,
                            Some(crate::loot::StaticPickupFlavor::AmmoBox(fam)),
                        );
                    } else {
                        spawn_ballistic_item(
                            &mut self.loot,
                            kind,
                            Some(crate::loot::StaticPickupFlavor::AmmoBox(fam)),
                        );
                    }
                }
                ContainerDropItemKind::GrenadePickup => {
                    let kind = LootPickupKind::Grenade { amount: 1 };
                    let flavor = Some(crate::loot::StaticPickupFlavor::GrenadePickup);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::HealthVial => {
                    let kind = LootPickupKind::Health { amount: 35.0 };
                    let flavor = Some(crate::loot::StaticPickupFlavor::HealthVial);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::MoneyStack(amount) => {
                    let kind = LootPickupKind::Cash { amount: amount.max(1) };
                    let flavor = Some(crate::loot::StaticPickupFlavor::CashStack);
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, flavor);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, flavor);
                    }
                }
                ContainerDropItemKind::EridiumBar(amount) => {
                    let flavor = if amount >= 4 {
                        crate::loot::StaticPickupFlavor::EridiumContainer
                    } else {
                        crate::loot::StaticPickupFlavor::EridiumBar
                    };
                    let kind = LootPickupKind::Eridium { amount: amount.max(1) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, Some(flavor));
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, Some(flavor));
                    }
                }
                ContainerDropItemKind::RolledWeapon => {
                    let pick_idx = (self.loot_container_open_seq as usize).wrapping_add(idx);
                    let slot = if let Some(pooled) = self.loot.pick_pooled_weapon(pick_idx) {
                        pooled
                    } else if let Some(loadout) = self.loadout.as_ref()
                        && !loadout.slots.is_empty()
                    {
                        let pick = pick_idx % loadout.slots.len();
                        loadout.slots[pick].clone()
                    } else {
                        let mut ws = WeaponStats::new(36.0 + f64::from(level) * 4.0, 0.20, Some(1.0), Some(4200.0));
                        ws.clip_size = Some(16);
                        ws.initial_clip = Some(16);
                        ws.initial_total_ammo = Some(210);
                        ws.reload_time = Some(1.5);
                        LoadoutSlot::new(
                            "Chest Rolled Repeater",
                            "Dahl",
                            WeaponFamily::Pistol,
                            "Rare",
                            level,
                            ws,
                            crate::loadout::GestaltParts::default(),
                        )
                    };
                    let kind = LootPickupKind::Weapon { slot: Box::new(slot) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
                ContainerDropItemKind::RolledShield => {
                    let cap = 160.0 + (level as f32) * 24.0;
                    let item = GearItem::new(
                        0,
                        GearSlotKind::Shield,
                        "Chest Protective Shield",
                        "Pangolin",
                        "Uncommon",
                        level,
                        (level as i32) * 45,
                        vec![
                            GearStatRow::new("capacity", "Capacity", cap, format!("{}", cap.round() as i32), 0, Some(true)),
                            GearStatRow::new("rechargerate", "Recharge Rate", 32.0, "32", 0, Some(true)),
                            GearStatRow::new("rechargedelay", "Recharge Delay", 2.8, "2.80", 2, Some(false)),
                        ],
                        None,
                    );
                    let kind = LootPickupKind::Gear { item: Box::new(item) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
                ContainerDropItemKind::RolledGrenadeMod => {
                    let dmg = 115.0 + (level as f32) * 20.0;
                    let item = GearItem::new(
                        0,
                        GearSlotKind::GrenadeMod,
                        "Chest Lobbed Explosive",
                        "Torgue",
                        "Uncommon",
                        level,
                        (level as i32) * 40,
                        vec![
                            GearStatRow::new("damage", "Grenade Damage", dmg, format!("{}", dmg.round() as i32), 0, Some(true)),
                            GearStatRow::new("radius", "Blast Radius", 380.0, "380", 0, Some(true)),
                            GearStatRow::new("fuse", "Fuse Time", 1.4, "1.4", 1, Some(false)),
                        ],
                        None,
                    );
                    let kind = LootPickupKind::Gear { item: Box::new(item) };
                    if perched {
                        spawn_perched_item(&mut self.loot, kind, None);
                    } else {
                        spawn_ballistic_item(&mut self.loot, kind, None);
                    }
                }
            }
        }
    }

    /// Synchronizes all container-socket-bound perched pickups with their live cooked skeletal
    /// socket poses at world timestamp `now_s` as containers unfold `0.0 -> 1.0`
    /// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
    pub(super) fn sync_perched_container_pickups_at(&mut self, now_s: f64) {
        if self.loot_containers.is_empty() || self.loot.pickups().is_empty() {
            return;
        }
        let containers = &self.loot_containers;
        let socket_poses = &self.container_socket_poses;
        let _ = self.loot.sync_perched_container_pickups_with_basis(|cid, sock| {
            let container = containers.get(cid)?;
            let open_frac = containers.linear_open_fraction_at(cid, now_s);
            let (pos, yaw_deg, pitch_deg, basis) = socket_poses
                .evaluate_socket_world_pose_with_basis(
                    container.mesh_hint,
                    container.pos,
                    container.yaw_rad,
                    sock,
                    open_frac,
                )?;
            Some((open_frac, pos, yaw_deg, pitch_deg, Some(basis)))
        });
    }

    /// Opens a closed WD2 container by `id`, emitting `ChestOpen` audio, 3D socket-perched or
    /// ejected drops, and a status toast (lanes WD-INT / WD2 / W6B-INT-WIRE-ALL; **UNVERIFIED**).
    pub(super) fn open_loot_container_by_id(
        &mut self,
        id: u32,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> bool {
        let (kind, mesh_hint, pos, yaw_rad) = match self.loot_containers.get(id) {
            Some(c) if c.is_closed() => (c.kind, c.mesh_hint, c.pos, c.yaw_rad),
            _ => return false,
        };
        self.loot_container_open_seq = self.loot_container_open_seq.wrapping_add(1);
        let seed = crate::loot::DEFAULT_LOOT_SEED
            ^ self.loot_container_open_seq.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        let level = self.player_level.clamp(1, 80) as u8;
        let now_s = f64::from(self.sim_time_sec);
        let socket_poses = &self.container_socket_poses;
        let Some(drops) = self.loot_containers.open_container_at_with_socket_pose(
            id,
            level,
            seed,
            now_s,
            |hint, c_pos, c_yaw, sock| {
                socket_poses
                    .evaluate_socket_world_pose(hint, c_pos, c_yaw, sock, 0.0)
                    .map(|(p, _, _)| p)
            },
        ) else {
            return false;
        };
        let initial_open_frac = self.loot_containers.linear_open_fraction_at(id, now_s);
        self.spawn_container_loot_drops(id, mesh_hint, pos, yaw_rad, initial_open_frac, &drops);
        self.record_first_hour_challenge(
            crate::challenges_movie::FirstHourChallengeKind::LootContainersOpened,
            1,
        );
        frame_world_audio_cues.push(WorldAudioCue::ChestOpen);
        if pos.iter().all(|c| c.is_finite()) {
            let loot_open_rgb = match kind {
                LootContainerKind::GoldenChest => crate::loot::LOOT_BEAM_COLOR_VERY_RARE,
                LootContainerKind::RedWeaponChest => crate::loot::LOOT_BEAM_COLOR_RARE,
                LootContainerKind::WhiteWeaponChest => crate::loot::LOOT_BEAM_COLOR_UNCOMMON,
                LootContainerKind::AmmoCrate => crate::loot::LOOT_BEAM_COLOR_AMMO,
                LootContainerKind::MoneyBox => crate::loot::LOOT_BEAM_COLOR_CASH,
                LootContainerKind::Locker
                | LootContainerKind::CardboardBox
                | LootContainerKind::TrashPile => crate::loot::LOOT_BEAM_COLOR_COMMON,
            };
            self.pending_wave5_vfx
                .loot_opens
                .push(([pos[0], pos[1], pos[2] + 14.0], loot_open_rgb));
            // Emit the 3D spatial `StoryWorldSfxEvent` for all finite world containers, and suppress
            // redundant 2D `PlayAudioCue::Loot*` stacking (keeping `PlayAudioCue::ChestOpen` for
            // weapon chests whose legacy host cue is distinct from `PlayAudioCue::Loot*`).
            self.pending_world_sfx_events.push(crate::early_campaign::StoryWorldSfxEvent {
                event_name: mesh_hint.open_wwise_event(),
                position_uu: pos,
                gain: 0.84,
                max_distance_uu: 1_500.0,
            });
            if matches!(
                kind,
                LootContainerKind::RedWeaponChest
                    | LootContainerKind::WhiteWeaponChest
                    | LootContainerKind::GoldenChest
            ) {
                self.push_audio_cue(PlayAudioCue::ChestOpen);
            }
        } else {
            let container_cue = match (mesh_hint, kind) {
                (crate::interact::LootContainerMeshHint::BullymongPile, _)
                | (_, LootContainerKind::TrashPile) => PlayAudioCue::LootIcePileBreak,
                (crate::interact::LootContainerMeshHint::StorageLocker, _)
                | (_, LootContainerKind::Locker) => PlayAudioCue::LootLockerOpen,
                (
                    crate::interact::LootContainerMeshHint::DahlAmmo
                    | crate::interact::LootContainerMeshHint::HyperionAmmo
                    | crate::interact::LootContainerMeshHint::CardboardBox
                    | crate::interact::LootContainerMeshHint::CashBox
                    | crate::interact::LootContainerMeshHint::StrongBox
                    | crate::interact::LootContainerMeshHint::HyperionMinibox
                    | crate::interact::LootContainerMeshHint::HyperionSmallBox
                    | crate::interact::LootContainerMeshHint::Mailbox
                    | crate::interact::LootContainerMeshHint::Dumpster
                    | crate::interact::LootContainerMeshHint::Toilet,
                    _,
                )
                | (
                    _,
                    LootContainerKind::AmmoCrate
                    | LootContainerKind::MoneyBox
                    | LootContainerKind::CardboardBox,
                ) => PlayAudioCue::LootCrateOpen,
                _ => crate::audio::cues::loot_container_cue_for_token(mesh_hint.open_wwise_event()),
            };
            self.push_audio_cue(container_cue);
        }
        let toast = if mesh_hint.is_smashable() {
            "SMASHED BULLYMONG PILE".to_string()
        } else {
            format!("OPENED {}", kind.display_name().to_ascii_uppercase())
        };
        self.set_status_toast(toast);
        {
            let mut stats = self.stats.borrow_mut();
            stats.interact_uses = stats.interact_uses.saturating_add(1);
        }
        true
    }

    /// Deterministic `open_chest` script helper: opens the nearest aimed closed container, or nearest closed
    /// container, or seeds and opens a nearby fallback Red Weapon Chest (lane WD-INT / WD2; **UNVERIFIED**).
    pub(super) fn open_nearest_or_fallback_chest(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) -> bool {
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let fwd_f = [fwd[0] as f32, fwd[1] as f32, fwd[2] as f32];
        if let Some((id, _, _)) =
            self.loot_containers
                .nearest_closed_in_range(eye_f, fwd_f, LOOT_CONTAINER_INTERACT_RANGE_UU)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        if let Some(id) = self
            .loot_containers
            .containers()
            .iter()
            .filter(|c| c.is_closed())
            .min_by(|a, b| {
                let dxa = a.pos[0] - eye_f[0];
                let dya = a.pos[1] - eye_f[1];
                let dza = a.pos[2] - eye_f[2];
                let da = dxa * dxa + dya * dya + dza * dza;
                let dxb = b.pos[0] - eye_f[0];
                let dyb = b.pos[1] - eye_f[1];
                let dzb = b.pos[2] - eye_f[2];
                let db = dxb * dxb + dyb * dyb + dzb * dzb;
                da.total_cmp(&db)
            })
            .map(|c| c.id)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        let pos_f = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        let yaw_rad = (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        let reg = std::mem::take(&mut self.loot_containers);
        self.loot_containers = reg.with_fallback_sanctuary_and_map_containers(&self.map_label, pos_f, yaw_rad);
        if let Some(id) = self
            .loot_containers
            .containers()
            .iter()
            .find(|c| c.is_closed() && c.kind == LootContainerKind::RedWeaponChest)
            .or_else(|| self.loot_containers.containers().iter().find(|c| c.is_closed()))
            .map(|c| c.id)
        {
            return self.open_loot_container_by_id(id, frame_world_audio_cues);
        }
        false
    }

    /// Seeds outdoor map enemy encounters once on non-Sanctuary maps at live play start
    /// (lane WD-INT / WD5; **UNVERIFIED** host stand-in).
    pub(super) fn maybe_seed_outdoor_encounters(&mut self) {
        if self.outdoor_encounters_seeded
            || is_sanctuary_map_label(&self.map_label)
            || is_front_end_menu_map(&self.map_label)
        {
            return;
        }
        self.outdoor_encounters_seeded = true;
        // If `main.rs` (or a test) already attached a real `WorldEncounterDirector` with spawns,
        // do not duplicate synthetic enemies into `sanctuary_range`. On Glacial_P and SouthernShelf_P,
        // `sync_story_encounters_to_world_director` owns all hostile encounters inside
        // `WorldEncounterDirector` without seeding `sanctuary_range`.
        let is_ch12_story_map = crate::ai::is_glacial_story_map(&self.map_label)
            || crate::ai::is_southern_shelf_story_map(&self.map_label);
        let has_explicit_world_spawns = self
            .world_encounters
            .as_ref()
            .is_some_and(|d| !d.spawns().is_empty());
        if !has_explicit_world_spawns {
            if !is_ch12_story_map && self.sanctuary_range.combatants().is_empty() {
                let pos = [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ];
                let yaw_rad =
                    (f64::from(self.spawn_rotation.yaw) * std::f64::consts::TAU / 65536.0) as f32;
                let level = self.player_level.clamp(1, 80) as u8;
                let count = self
                    .sanctuary_range
                    .spawn_map_encounters(&self.map_label, pos, yaw_rad, level);
                if count > 0 {
                    self.sync_sanctuary_range_snapshots();
                }
            }
            if self.world_encounters.is_none() {
                let spawns = if is_ch12_story_map {
                    Vec::new()
                } else {
                    fallback_opening_zone_spawns(&self.map_label)
                };
                self.world_encounters = Some(
                    WorldEncounterDirector::new(spawns, 0x574F_524C_445F_4149)
                        .with_enemy_level(self.player_level.max(1)),
                );
            }
        }
    }

    /// Builds the live rotating top-right minimap snapshot from enemies, deployables, vendors,
    /// Fast Travel stations, mission objective, rare/legendary loot, and friendly NPCs
    /// (lane WD-INT / WD3; **UNVERIFIED** host stand-in).
    pub(super) fn build_minimap_overlay(&self, visible: bool) -> MinimapOverlayState {
        let mut blips: Vec<MinimapBlip> = Vec::new();
        for c in self.sanctuary_range.combatants() {
            if c.alive && c.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: [c.location[0] as f32, c.location[1] as f32, c.location[2] as f32],
                    kind: MinimapBlipKind::Enemy,
                    host_label: Some(c.name.clone()),
                });
            }
        }
        if let Some(director) = self.world_encounters.as_ref() {
            for enemy in director.enemies().values() {
                if enemy.is_alive() && enemy.location.iter().all(|v| v.is_finite()) {
                    blips.push(MinimapBlip {
                        world_pos: [
                            enemy.location[0] as f32,
                            enemy.location[1] as f32,
                            enemy.location[2] as f32,
                        ],
                        kind: MinimapBlipKind::Enemy,
                        host_label: Some(enemy.display_name().to_string()),
                    });
                }
            }
        }
        if let Some(actor) = self.skill_runtime.deployed_actor()
            && actor.position.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: actor.position,
                kind: MinimapBlipKind::TurretOrCompanion,
                host_label: Some(self.skill_runtime.class().action_skill_name().to_string()),
            });
        } else if self.action_skill.is_active()
            && let Some(pos) = self.action_skill.deployable_pos
            && pos.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: pos,
                kind: MinimapBlipKind::TurretOrCompanion,
                host_label: Some(self.action_skill.kind.display_name().to_string()),
            });
        }
        for m in self.vendors.machines() {
            if m.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: m.location,
                    kind: MinimapBlipKind::Vendor,
                    host_label: Some(m.display_name.clone()),
                });
            }
        }
        for s in self.fast_travel_stations.stations() {
            if s.location.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: s.location,
                    kind: MinimapBlipKind::FastTravel,
                    host_label: Some("Fast Travel".to_string()),
                });
            }
        }
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let obj_loc = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted
                | SanctuaryFireMissionStage::ReadyToTurnIn => Some(mission.giver_location()),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => Some(mission.range_center()),
                SanctuaryFireMissionStage::Complete => None,
            };
            if let Some(loc) = obj_loc
                && loc.iter().all(|v| v.is_finite())
            {
                blips.push(MinimapBlip {
                    world_pos: [loc[0] as f32, loc[1] as f32, loc[2] as f32],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(mission.mission_title().to_string()),
                });
            }
        }
        for marker in self.campaign_missions.npc_markers_for_map(&self.map_label) {
            if (self.sanctuary_mission.is_some() || is_sanctuary_map_label(&self.map_label))
                && marker.mission_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
            {
                continue;
            }
            if marker.location_uu.iter().all(|v| v.is_finite()) {
                blips.push(MinimapBlip {
                    world_pos: [
                        marker.location_uu[0] as f32,
                        marker.location_uu[1] as f32,
                        marker.location_uu[2] as f32,
                    ],
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(marker.npc_name),
                });
            }
        }
        if let Some((wp_loc, wp_label)) = self.campaign_missions.active_waypoint_for_map(&self.map_label)
            && wp_loc.iter().all(|v| v.is_finite())
        {
            blips.push(MinimapBlip {
                world_pos: [wp_loc[0] as f32, wp_loc[1] as f32, wp_loc[2] as f32],
                kind: MinimapBlipKind::MissionObjective,
                host_label: Some(wp_label),
            });
        }
        for p in self.loot.pickups() {
            if !p.position.iter().all(|v| v.is_finite()) {
                continue;
            }
            let rarity = match &p.kind {
                LootPickupKind::Weapon { slot } => Some(slot.rarity_name.as_str()),
                LootPickupKind::Gear { item } => Some(item.rarity_name.as_str()),
                _ => None,
            };
            if let Some(r) = rarity {
                let lower = r.to_ascii_lowercase();
                if lower.contains("legendary")
                    || lower.contains("orange")
                    || lower.contains("pearl")
                    || lower.contains("seraph")
                {
                    blips.push(MinimapBlip {
                        world_pos: p.position,
                        kind: MinimapBlipKind::LootLegendary,
                        host_label: Some(p.kind.display_label()),
                    });
                } else if lower.contains("rare")
                    || lower.contains("blue")
                    || lower.contains("epic")
                    || lower.contains("purple")
                {
                    blips.push(MinimapBlip {
                        world_pos: p.position,
                        kind: MinimapBlipKind::LootRare,
                        host_label: Some(p.kind.display_label()),
                    });
                }
            }
        }
        if let Some(snaps) = self.last_pawn_snapshots.as_ref() {
            for snap in snaps {
                if snap.role != PawnRole::LootMarker
                    && world_sync::is_friendly_npc_hint(
                        &snap.actor.path,
                        snap.actor.archetype.as_deref(),
                    )
                    && snap.actor.location.iter().all(|v| v.is_finite())
                {
                    blips.push(MinimapBlip {
                        world_pos: snap.actor.location,
                        kind: MinimapBlipKind::FriendlyNpc,
                        host_label: None,
                    });
                }
            }
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            for (pos, hostile, name) in ec.minimap_actors() {
                blips.push(MinimapBlip {
                    world_pos: pos,
                    kind: if hostile {
                        MinimapBlipKind::Enemy
                    } else {
                        MinimapBlipKind::FriendlyNpc
                    },
                    host_label: Some(name),
                });
            }
            if let Some((wp_pos, wp_label)) = ec.active_objective_waypoint()
                && wp_pos.iter().all(|c| c.is_finite())
            {
                blips.push(MinimapBlip {
                    world_pos: wp_pos,
                    kind: MinimapBlipKind::MissionObjective,
                    host_label: Some(wp_label),
                });
            }
        }
        MinimapOverlayState {
            visible,
            player_pos: [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ],
            player_yaw_rad: (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0)
                as f32,
            radar_range_uu: 2400.0,
            area_label: self.map_label.clone(),
            blips,
        }
    }

    /// Builds the native `UI_HUD.HUD` 6-Vault-Hunter class icon, active drain bar, active buff slots,
    /// and shield-break pulse overlay (lane WD-INT / WD7; **UNVERIFIED** live for non-Siren classes).
    pub(super) fn build_hud_skill_class_overlay(&mut self) -> Bl2HudSkillClassOverlay {
        let class = self.front_end_menu.selected_class;
        let class_icon = vault_hunter_to_hud_icon(class);
        let action_skill_active_frac = if class == VaultHunterClass::Siren {
            if self.phaselock_play.is_active() && self.phaselock_play.duration > 0.0 {
                Some(
                    (self.phaselock_play.active_remaining / self.phaselock_play.duration)
                        .clamp(0.0, 1.0),
                )
            } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
                Some(self.skill_runtime.active_fraction())
            } else {
                None
            }
        } else if self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active {
            Some(self.skill_runtime.active_fraction())
        } else {
            self.action_skill.active_fraction()
        };

        let mut active_buffs: Vec<HudSkillBuffSlot> = Vec::new();
        if let Some(rem) = action_skill_active_frac {
            let label = match class {
                VaultHunterClass::Siren => "WRECK",
                VaultHunterClass::Commando => "SABRE TURRET",
                VaultHunterClass::Gunzerker => "GUNZERKING",
                VaultHunterClass::Assassin => "DECEPTI0N",
                VaultHunterClass::Mechromancer => "DEATHTRAP",
                VaultHunterClass::Psycho => "RAMPAGE",
            };
            if class != VaultHunterClass::Siren
                || self.live_skill_mods.wreck_fire_rate_bonus > 0.0
                || self.live_skill_mods.wreck_gun_damage_bonus > 0.0
            {
                active_buffs.push(HudSkillBuffSlot::new(label, rem, 0, false));
            }
            if class == VaultHunterClass::Siren
                && self.live_skill_mods.phaselock_health_regen_pct > 0.0
            {
                active_buffs.push(HudSkillBuffSlot::new("ELATED", rem, 0, false));
            }
        }
        if self.live_skill_mods.move_speed_bonus > 0.0 && self.host_shield <= 0.0 {
            active_buffs.push(HudSkillBuffSlot::new("FLEET", 1.0, 0, false));
        }
        if eval_roid_melee_bonus(self.host_shield, &self.equipped_gear_stats.shield) > 0.0 {
            active_buffs.push(HudSkillBuffSlot::new("ROID", 1.0, 0, false));
        }
        active_buffs.truncate(5);

        Bl2HudSkillClassOverlay {
            class_icon,
            action_skill_active_frac,
            active_buffs,
            shield_breaking_pulse: std::mem::take(&mut self.shield_breaking_pulse),
        }
    }

    /// Currently active [`LiveMayaSkillModifiers`] applied to this play simulation.
    pub fn live_skill_modifiers(&self) -> LiveMayaSkillModifiers {
        self.live_skill_mods
    }

    /// Derives [`LiveMayaSkillModifiers`] directly from persisted [`SaveSkillAllocation`] records
    /// and equipped Class Mod `+Skill` bonuses (`Ward`, `Accelerate`, `Mind's Eye`, `Sweet Release`,
    /// `Flicker`, `Foresight`, etc.; Wave 6 / Wave 13 live wire; **UNVERIFIED**).
    pub(super) fn derive_maya_skill_modifiers_from_allocations(
        allocs: &[SaveSkillAllocation],
        player_level: u32,
        class_mod_bonuses: &[(String, u8)],
    ) -> LiveMayaSkillModifiers {
        let mut ranks: Vec<(crate::skill_effects::MayaSkillId, u8)> = Vec::new();
        let mut phaselock_unlocked = player_level >= SKILL_TRAINING_LEVEL as u32;
        for alloc in allocs {
            if alloc.grade == 0 {
                continue;
            }
            if let Some(id) = crate::skill_effects::MayaSkillId::from_node_id_or_name(
                &alloc.skill_path,
                &alloc.skill_path,
            ) {
                ranks.push((id, alloc.grade));
            } else if alloc.skill_path.to_ascii_lowercase().contains("phaselock") {
                phaselock_unlocked = true;
            }
        }
        if !ranks.is_empty() {
            phaselock_unlocked = true;
        }
        LiveMayaSkillModifiers::from_maya_ranks_with_bonuses(
            phaselock_unlocked,
            &ranks,
            class_mod_bonuses,
        )
    }

    /// Recomputes and applies live Maya skill modifiers from `self.saved_skill_allocations`
    /// plus equipped Class Mod `+Skill` bonuses (covering OWSV save-load, COM equip/unequip/swap,
    /// spend, and respec; Wave 6 / Wave 13 live wire; **UNVERIFIED**).
    pub fn sync_skill_modifiers_from_allocations(&mut self) -> LiveMayaSkillModifiers {
        let mods = Self::derive_maya_skill_modifiers_from_allocations(
            &self.saved_skill_allocations,
            self.player_level,
            &self.equipped_gear_stats.class_mod_skill_bonuses,
        );
        self.last_synced_skill_allocations = self.saved_skill_allocations.clone();
        if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            self.apply_skill_modifiers(mods);
        }
        mods
    }

    /// Synchronizes [`LiveMayaSkillModifiers`] and persisted allocations directly from a live
    /// [`crate::inventory_movie::status_tabs::MayaSkillTreeState`] (Wave 6 live wire; **UNVERIFIED**).
    pub fn sync_skill_modifiers_from_tree(
        &mut self,
        tree: &crate::inventory_movie::status_tabs::MayaSkillTreeState,
    ) -> LiveMayaSkillModifiers {
        let mut allocs = Vec::new();
        if tree.action_skill().rank > 0 {
            allocs.push(SaveSkillAllocation::new(
                tree.action_skill().id.clone(),
                tree.action_skill().rank,
            ));
        }
        for (branch_idx, branch) in tree.branches().iter().enumerate() {
            for node in &branch.nodes {
                if node.rank > 0 {
                    let skill_path = crate::skill_effects::MayaSkillId::from_node_id_or_name(
                        &node.id,
                        &node.name,
                    )
                    .or_else(|| {
                        let br = match branch_idx {
                            0 => crate::skill_effects::MayaSkillBranch::Motion,
                            1 => crate::skill_effects::MayaSkillBranch::Harmony,
                            2 => crate::skill_effects::MayaSkillBranch::Cataclysm,
                            _ => return None,
                        };
                        crate::skill_effects::MayaSkillId::from_branch_tier_col(
                            br,
                            node.tier as u8,
                            node.column as u8,
                        )
                    })
                    .map(|id| id.canonical_id_and_name().0.to_string())
                    .unwrap_or_else(|| node.id.clone());
                    allocs.push(SaveSkillAllocation::new(skill_path, node.rank));
                }
            }
        }
        self.saved_skill_points_unspent = tree.available_points();
        self.saved_skill_allocations = allocs.clone();
        self.last_synced_skill_allocations = allocs;
        let mods = if tree.class_mod_bonuses().is_empty()
            && !self.equipped_gear_stats.class_mod_skill_bonuses.is_empty()
        {
            Self::derive_maya_skill_modifiers_from_allocations(
                &self.saved_skill_allocations,
                self.player_level,
                &self.equipped_gear_stats.class_mod_skill_bonuses,
            )
        } else {
            LiveMayaSkillModifiers::from_skill_tree(tree)
        };
        self.apply_skill_modifiers(mods);
        mods
    }

    /// Invests up to `ranks_to_add` skill points into a Maya skill (bounded by unspent points and
    /// the skill's `max_rank`) and immediately recomputes live modifiers (Wave 6; **UNVERIFIED**).
    pub fn spend_maya_skill_rank(
        &mut self,
        skill: crate::skill_effects::MayaSkillId,
        ranks_to_add: u8,
    ) -> u8 {
        if ranks_to_add == 0 || self.saved_skill_points_unspent == 0 {
            return 0;
        }
        let key = skill.canonical_id_and_name().0.to_string();
        let max_rank = skill.spec().max_rank;
        let current = self
            .saved_skill_allocations
            .iter()
            .find(|a| a.skill_path.eq_ignore_ascii_case(&key))
            .map_or(0, |a| a.grade);
        let room = max_rank.saturating_sub(current);
        let avail = u8::try_from(self.saved_skill_points_unspent.min(u32::from(u8::MAX)))
            .unwrap_or(u8::MAX);
        let added = ranks_to_add.min(room).min(avail);
        if added == 0 {
            return 0;
        }
        if let Some(existing) = self
            .saved_skill_allocations
            .iter_mut()
            .find(|a| a.skill_path.eq_ignore_ascii_case(&key))
        {
            existing.grade = existing.grade.saturating_add(added);
        } else {
            self.saved_skill_allocations
                .push(SaveSkillAllocation::new(key, added));
        }
        self.saved_skill_points_unspent = self
            .saved_skill_points_unspent
            .saturating_sub(u32::from(added));
        let _ = self.sync_skill_modifiers_from_allocations();
        added
    }

    /// Respecs all invested Maya skills, refunding points to `saved_skill_points_unspent` and
    /// resetting `LiveMayaSkillModifiers` cleanly to neutral `1.0x` (Wave 6; **UNVERIFIED**).
    pub fn respec_maya_skills(&mut self) {
        let refunded: u32 = self
            .saved_skill_allocations
            .iter()
            .map(|a| u32::from(a.grade))
            .sum();
        self.saved_skill_allocations.clear();
        self.saved_skill_points_unspent = self.saved_skill_points_unspent.saturating_add(refunded);
        let _ = self.sync_skill_modifiers_from_allocations();
    }

    /// Read-only view of Maya's host Phaselock play controller.
    pub fn phaselock_play(&self) -> &PhaselockPlayState {
        &self.phaselock_play
    }

    /// Read-only view of Maya's active held [`Gun`].
    pub fn active_gun(&self) -> &Gun {
        &self.gun
    }

    /// Applies updated [`LiveMayaSkillModifiers`] onto Phaselock duration/cooldown, active weapon modifiers
    /// (including Phaselock-active Wreck gating), and host shield capacity/delay/rate while preserving shield ratio
    /// cleanly across invest/respec transitions (lane SM2-SKILLS-LIVE-AND-POLISH; **UNVERIFIED**).
    pub fn apply_skill_modifiers(&mut self, mods: LiveMayaSkillModifiers) {
        let prev_max = self.host_max_shield;
        let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
            (self.host_shield / prev_max).clamp(0.0, 1.0)
        } else {
            1.0
        };
        self.live_skill_mods = mods;
        self.sync_equipped_shield_base_stats(false);
        if self.host_base_max_shield <= 0.0 {
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
        } else {
            let next_max = (self.host_base_max_shield * mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = next_max;
            self.host_shield = (next_max * ratio).clamp(0.0, next_max);
        }
        self.host_shield_recharge_delay =
            (self.host_base_shield_delay * mods.shield_recharge_delay_multiplier()).max(0.1);
        self.host_shield_recharge_rate =
            (self.host_base_shield_rate * mods.shield_recharge_rate_multiplier()).max(1.0);
        if self.host_shield_delay_timer > self.host_shield_recharge_delay {
            self.host_shield_delay_timer = self.host_shield_recharge_delay;
        }

        let pl_duration = mods.phaselock_duration(PHASELOCK_DURATION_SECONDS);
        let pl_cooldown = mods.phaselock_cooldown(PHASELOCK_COOLDOWN_SECONDS);
        self.phaselock_play.apply_skill_tuning(pl_duration, pl_cooldown);
        self.sync_skill_runtime_profile();
        self.sync_active_weapon_skill_modifiers();
        self.sync_fleet_move_speed();
    }

    /// Reads equipped Shield card stats into `host_base_*` whenever the equipped shield item changes.
    pub(super) fn sync_equipped_shield_base_stats(&mut self, preserve_ratio_now: bool) {
        let shield_item = self.inventory.equipped_gear[GearSlotKind::Shield.index()].as_ref();
        let next_id = shield_item.map(|g| g.id);
        if next_id == self.last_equipped_shield_id {
            if shield_item.is_none()
                && self
                    .campaign_start_profile
                    .as_ref()
                    .is_some_and(|p| !p.equip_starter_shield)
            {
                self.host_base_max_shield = 0.0;
                self.host_max_shield = 0.0;
                self.host_shield = 0.0;
                self.host_shield_delay_timer = 0.0;
            }
            return;
        }
        let had_equipped_shield = self.last_equipped_shield_id.is_some();
        self.last_equipped_shield_id = next_id;
        let Some(item) = shield_item else {
            if had_equipped_shield {
                self.host_base_max_shield = 0.0;
                self.host_max_shield = 0.0;
                self.host_shield = 0.0;
                self.host_shield_delay_timer = 0.0;
                self.sync_fleet_move_speed();
            }
            return;
        };
        let prev_max = self.host_max_shield;
        let ratio = if prev_max > 0.0 && self.host_shield.is_finite() {
            (self.host_shield / prev_max).clamp(0.0, 1.0)
        } else {
            1.0
        };
        for stat in &item.stats {
            if !stat.value.is_finite() || stat.value <= 0.0 {
                continue;
            }
            let key = stat.key.to_ascii_lowercase();
            if key == "capacity" {
                self.host_base_max_shield = stat.value;
            } else if key == "rechargedelay" {
                self.host_base_shield_delay = stat.value;
            } else if key == "rechargerate" {
                self.host_base_shield_rate = stat.value;
            }
        }
        if preserve_ratio_now {
            let next_max =
                (self.host_base_max_shield * self.live_skill_mods.shield_capacity_multiplier()).max(1.0);
            self.host_max_shield = next_max;
            self.host_shield = (next_max * ratio).clamp(0.0, next_max);
            self.host_shield_recharge_delay = (self.host_base_shield_delay
                * self.live_skill_mods.shield_recharge_delay_multiplier())
            .max(0.1);
            self.host_shield_recharge_rate = (self.host_base_shield_rate
                * self.live_skill_mods.shield_recharge_rate_multiplier())
            .max(1.0);
            self.sync_fleet_move_speed();
        }
    }

    /// Synchronizes current [`WeaponSkillModifiers`] (including dynamic Phaselock-active Wreck bonus) onto
    /// `self.gun`, every slot in `self.loadout`, and any queued `pending_gun_swap` (also queuing a VM
    /// hitscan gun swap whenever modifiers change on a VM-handled hitscan weapon).
    pub(super) fn sync_active_weapon_skill_modifiers(&mut self) {
        let pl_active = self.phaselock_play.is_active()
            || (self.front_end_menu.selected_class == VaultHunterClass::Siren
                && self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active);
        let prev_wmods = self.gun.skill_modifiers();
        let wmods = if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            self.live_skill_mods.to_weapon_modifiers(pl_active)
        } else {
            self.skill_runtime.live_weapon_multipliers()
        };
        self.last_phaselock_active_for_skills = pl_active;
        self.gun.set_skill_modifiers(wmods);
        if let Some(loadout) = self.loadout.as_mut() {
            for slot in &mut loadout.slots {
                slot.gun.set_skill_modifiers(wmods);
            }
        }
        if let Some(swap) = self.pending_gun_swap.as_mut() {
            swap.set_skill_modifiers(wmods);
        } else if wmods != prev_wmods
            && self.gameplay.is_some()
            && !gun_uses_projectile_pipeline(&self.gun)
        {
            let synced_gun = self
                .loadout
                .as_ref()
                .and_then(PlayLoadout::active_slot)
                .map(|slot| slot.gun.clone())
                .unwrap_or_else(|| self.gun.clone());
            if synced_gun.stats().is_ok() {
                self.pending_gun_swap = Some(synced_gun);
            }
        }
        if let (Some(hud), Some(ammo)) = (self.last_hud.as_mut(), self.gun.ammo()) {
            hud.ammo_clip_size = Some(ammo.clip_size);
            if hud.ammo_in_clip.is_some_and(|c| c > ammo.clip_size) {
                hud.ammo_in_clip = Some(ammo.in_clip);
            }
        }
    }

    pub(super) fn heal_host_player(&mut self, amount: f32) {
        if !(amount.is_finite() && amount > 0.0) {
            return;
        }
        let before = self.host_health;
        self.host_health = (self.host_health + amount).min(self.host_max_health);
        let gained = (self.host_health - before).max(0.0);
        if gained > 0.0 {
            self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.health = Some(self.host_health);
                hud.max_health = Some(self.host_max_health);
            }
        }
    }

    pub(super) fn is_locked_phaselock_target(&self, target_name: &str) -> bool {
        self.phaselock_play.is_active()
            && self
                .locked_phaselock_enemy
                .as_ref()
                .is_some_and(|(path, _)| path == target_name)
    }

    /// Triggers Maya's Sweet Release burst heal at most once per Phaselock cast when the Phaselocked enemy is
    /// killed (**UNVERIFIED** host stand-in).
    pub(super) fn maybe_trigger_sweet_release_heal(&mut self, killed_target_name: &str) {
        if self.sweet_release_triggered {
            return;
        }
        let heal = self.live_skill_mods.sweet_release_heal_amount(self.host_max_health);
        if heal.is_finite() && heal > 0.0 && self.is_locked_phaselock_target(killed_target_name) {
            self.sweet_release_triggered = true;
            self.heal_host_player(heal);
            let player_target = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32 + 40.0,
            ];
            let orb_origin = self
                .phaselock_play
                .orb_position
                .unwrap_or([player_target[0] + 120.0, player_target[1], player_target[2] + 40.0]);
            let orb_count = usize::from(self.live_skill_mods.sweet_release_rank.max(1)).min(5);
            self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                origin: orb_origin,
                target: player_target,
                orb_count,
            });
        }
    }

    /// Applies Fleet movement speed bonus while Maya's shield is depleted (restores `standing_params.ground_speed`
    /// cleanly when shield recharges or on respec; stays disabled while downed/dead; **UNVERIFIED** host stand-in).
    pub(super) fn sync_fleet_move_speed(&mut self) {
        if self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive {
            return;
        }
        self.skill_runtime.set_shield_current(self.host_shield);
        self.skill_runtime.set_maya_modifiers(self.live_skill_mods);
        let rt_move_mult = f64::from(self.skill_runtime.live_move_speed_multiplier().clamp(0.5, 3.0));
        let legacy_skill_mult = f64::from(self.action_skill.move_speed_multiplier().clamp(0.5, 3.0));
        let combined_skill_mult = if self.front_end_menu.selected_class == VaultHunterClass::Siren {
            rt_move_mult
        } else {
            rt_move_mult.max(legacy_skill_mult)
        };
        let ads_speed_mult = if self.ads_state.blend.is_finite() && self.ads_state.blend > 0.1 {
            f64::from(ads_foot_speed_scale(self.active_weapon_sight_part()))
        } else {
            1.0
        };
        let sprint_mult = if self.sprint_active {
            SPRINT_SPEED_MULTIPLIER
        } else {
            1.0
        };
        let target_speed = self.standing_params.ground_speed * combined_skill_mult * ads_speed_mult * sprint_mult;
        if target_speed.is_finite() && target_speed > 0.0 {
            self.mover.params.ground_speed = target_speed;
        }
    }

    /// Steps BL2-style first-person sprint state (`Shift` toggle + hold, `NATIVE_PLAYER_MOVEMENT.md` sections 10-11;
    /// **UNVERIFIED** live):
    /// - Forward cone: `input.forward > 0.0` (`W`, `W+A`, `W+D` — dot >= `0.7071` with forward).
    /// - Entry requires walking on ground (`Physics::Walking`), alive, no modal/fly/vehicle/fire/ADS/melee.
    /// - Once active, continues through a jump (`Physics::Falling`) until forward input stops or a blocker occurs.
    /// Immediately cancels any active or queued sprint state (used when entering modal overlays
    /// such as Pause or Front-End menus that skip gameplay movement stepping).
    pub(super) fn cancel_sprint_immediately(&mut self) {
        self.sprint_active = false;
        self.sprint_wanted = false;
        self.sprint_press_latched = false;
        self.sprint_suppressed_until_release = false;
        self.sprint_blend = 0.0;
    }

    pub(super) fn step_sprint_state(&mut self, input: MoveInput, fire_held: bool, dt: f32) {
        let fast_held = self.held.fast;
        let fast_pressed = std::mem::take(&mut self.sprint_press_latched);
        if !fast_held {
            self.sprint_suppressed_until_release = false;
        }

        let alive = self.host_down.phase() == DownPhase::Alive
            && !(self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive);
        let modal_open = self.front_end_menu.open
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.is_in_respawn_cinematic();
        let blocked = !alive
            || modal_open
            || self.fly.is_some()
            || self.vehicles.is_driving()
            || self.script.is_some()
            || fire_held
            || self.fire
            || self.fire_latched
            || self.ads_held
            || self.melee_latched
            || self.melee_state.swing_t > 0.0;

        let forward_cone = input.forward.is_finite() && input.forward > 0.0;

        if blocked {
            self.sprint_active = false;
            self.sprint_wanted = false;
        } else {
            if !forward_cone {
                self.sprint_active = false;
                self.sprint_wanted = false;
            } else {
                if fast_pressed {
                    if self.sprint_active {
                        self.sprint_active = false;
                        self.sprint_wanted = false;
                        if fast_held {
                            self.sprint_suppressed_until_release = true;
                        }
                    } else {
                        self.sprint_wanted = true;
                    }
                }
                if !self.sprint_active
                    && !self.sprint_suppressed_until_release
                    && (self.sprint_wanted || fast_held)
                    && self.mover.physics == Physics::Walking
                {
                    self.sprint_active = true;
                    self.sprint_wanted = false;
                }
            }
        }

        let target_blend = if self.sprint_active { 1.0 } else { 0.0 };
        if dt.is_finite() && dt > 0.0 {
            let alpha = (dt * SPRINT_BLEND_RATE_PER_SEC).clamp(0.0, 1.0);
            self.sprint_blend = (self.sprint_blend + (target_blend - self.sprint_blend) * alpha).clamp(0.0, 1.0);
        }
        if self.sprint_blend < 1e-4 && target_blend == 0.0 {
            self.sprint_blend = 0.0;
        }
    }

    /// Steps host shield recharge delay/recovery, Elated/passive health regeneration, and Fleet move speed.
    pub(super) fn step_host_shield_and_skill_regen(&mut self, dt: f32) {
        if !(dt.is_finite() && dt > 0.0) {
            return;
        }
        let standing_alive = self.host_down.phase() == DownPhase::Alive
            && !(self.down_constraints_active && self.down_constraints.phase != DownPhase::Alive);
        if standing_alive && self.host_max_shield > 0.0 && self.host_shield < self.host_max_shield {
            if self.host_shield_delay_timer > 0.0 {
                self.host_shield_delay_timer = (self.host_shield_delay_timer - dt).max(0.0);
            } else {
                self.host_shield = (self.host_shield + self.host_shield_recharge_rate * dt).min(self.host_max_shield);
            }
        }
        let shield_skill_active = self.live_skill_mods.shield_capacity_bonus.abs() > 1e-6
            || self.live_skill_mods.shield_recharge_delay_bonus.abs() > 1e-6
            || self.live_skill_mods.shield_recharge_rate_bonus.abs() > 1e-6
            || self.host_shield < self.host_max_shield
            || !standing_alive;
        if shield_skill_active
            && let Some(hud) = self.last_hud.as_mut()
        {
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(self.host_max_shield);
        }

        if standing_alive {
            let regen_pct = self.live_skill_mods.passive_health_regen_pct
                + if self.phaselock_play.is_active() {
                    self.live_skill_mods.phaselock_health_regen_pct
                } else {
                    0.0
                };
            if regen_pct.is_finite() && regen_pct > 0.0 && self.host_health < self.host_max_health {
                self.heal_host_player(self.host_max_health * regen_pct * dt);
            }
        }
        self.sync_fleet_move_speed();
    }

    // ------------------------------------------------------------------------------------ Sanctuary slice & host down helpers

    const STATUS_TOAST_DURATION_SEC: f32 = 3.5;

    /// Computes audio-synced subtitle display duration (seconds): uses `(clip_dur + 0.35).clamp(1.2, 22.0)`
    /// when a decoded Wwise clip duration is available, or reading-rate `(1.4 + len / 15.0).clamp(2.2, 12.0)`
    /// when headless or audio is absent.
    pub fn dialog_subtitle_duration_sec(line: &str, clip_duration_sec: Option<f32>) -> f32 {
        crate::audio::cues::subtitle_duration_for_dialog_line(line, clip_duration_sec)
    }

    pub(super) fn set_status_toast(&mut self, text: impl Into<String>) {
        let text = text.into();
        if !text.trim().is_empty() {
            self.status_toast = Some((text, Self::STATUS_TOAST_DURATION_SEC));
        }
    }

    /// Sets a neutral own-words host stand-in NPC dialog subtitle (`UNVERIFIED`, zero game prose; `AGENTS.md` rule 1),
    /// immediately advancing past any fading prior line so subtitles never lag behind speech.
    pub(super) fn set_dialog_subtitle(&mut self, speaker: impl Into<String>, line: impl Into<String>, duration_sec: f32) {
        let line = line.into();
        if !line.trim().is_empty() && duration_sec.is_finite() && duration_sec > 0.0 {
            self.dialog_subtitle = Some(DialogSubtitleView::new(speaker, line, duration_sec));
        }
    }

    /// Enqueues a headless/no-audio fallback subtitle in FIFO order bounded by
    /// [`MAX_DIALOG_SUBTITLE_QUEUE_LEN`] (`32`), evicting the oldest queued item if full (`UNVERIFIED`).
    pub(super) fn enqueue_dialog_subtitle(
        &mut self,
        speaker: impl Into<String>,
        line: impl Into<String>,
        duration_sec: f32,
    ) {
        const MAX_DIALOG_SUBTITLE_QUEUE_LEN: usize = 32;
        let line = line.into();
        if line.trim().is_empty() || !duration_sec.is_finite() || duration_sec <= 0.0 {
            return;
        }
        if self.dialog_subtitle.is_none() {
            self.set_dialog_subtitle(speaker, line, duration_sec);
        } else {
            while self.dialog_subtitle_queue.len() >= MAX_DIALOG_SUBTITLE_QUEUE_LEN {
                self.dialog_subtitle_queue.pop_front();
            }
            self.dialog_subtitle_queue
                .push_back((speaker.into(), line, duration_sec));
        }
    }

    pub(super) fn push_audio_cue(&mut self, cue: PlayAudioCue) {
        if self.pending_extra_audio_cues.len() < 64 {
            self.pending_extra_audio_cues.push(cue);
        }
    }

    pub(super) fn active_card_element_and_status(&self) -> (RangeDamageElement, f64, f32) {
        let profile = self.gun.effective_firing_profile();
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let elem = if profile.element != DamageElement::Normal {
            weapon_element_to_range(profile.element)
        } else {
            RangeDamageElement::from_card_element(slot.and_then(|s| s.card_element.as_deref()))
        };
        let (dps, chance) = if let Some(spec) = profile.status {
            (spec.dps, normalize_card_status_chance(spec.base_chance as f32))
        } else if let Some(s) = slot {
            (
                s.card_status_dps.map_or(0.0, f64::from),
                s.card_status_chance.map_or(0.0, normalize_card_status_chance),
            )
        } else {
            (0.0, 0.0)
        };
        (elem, dps, chance)
    }

    pub(super) fn active_vfx_element(&self) -> Option<VfxElement> {
        let profile = self.gun.effective_firing_profile();
        if profile.element != DamageElement::Normal {
            return Some(weapon_element_to_vfx(profile.element));
        }
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        let range_elem = RangeDamageElement::from_card_element(slot.card_element.as_deref());
        Some(range_element_to_vfx(range_elem))
    }

    pub(super) fn is_sanctuary_range_target(&self, path: &str) -> bool {
        self.sanctuary_range.combatants().iter().any(|c| c.id == path)
    }

    pub(super) fn default_range_spawn_locations(&self) -> ([f64; 3], [f64; 3]) {
        let center = self
            .sanctuary_mission
            .as_ref()
            .map_or(DEFAULT_RANGE_CENTER, SanctuaryFireMissionState::range_center);
        let dummy_loc = center;
        let skirmisher_loc = [center[0] + 140.0, center[1] + 120.0, center[2]];
        (dummy_loc, skirmisher_loc)
    }

    pub(super) fn spawn_default_range_targets(&mut self) {
        let (dummy_loc, skirmisher_loc) = self.default_range_spawn_locations();
        self.sanctuary_range.spawn_target_dummy(dummy_loc);
        self.sanctuary_range
            .spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(skirmisher_loc).with_shield(80.0));
    }

    pub(super) fn ensure_default_range_targets(&mut self) {
        let (dummy_loc, skirmisher_loc) = self.default_range_spawn_locations();
        let has_alive_dummy = self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
        if !has_alive_dummy {
            self.sanctuary_range.spawn_target_dummy(dummy_loc);
        }
        let has_alive_skirmisher = self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.id == RANGE_SKIRMISHER_ID && c.alive);
        if !has_alive_skirmisher {
            self.sanctuary_range
                .spawn_combatant(SanctuaryRangeCombatant::new_hostile_skirmisher(skirmisher_loc).with_shield(80.0));
        }
    }

    /// Merges live `SanctuaryRangeCombatState` animated pawn snapshots into `self.last_pawn_snapshots`
    /// without overwriting or duplicating VM pawns (lanes SL3 / WFG-INT / WF6; **UNVERIFIED** host stand-in).
    pub(super) fn sync_sanctuary_range_snapshots(&mut self) {
        if self.sanctuary_range.combatants().is_empty() {
            return;
        }
        let range_snaps = self.sanctuary_range.to_animated_pawn_snapshots();
        let snaps = self.last_pawn_snapshots.get_or_insert_with(Vec::new);
        snaps.retain(|existing| !range_snaps.iter().any(|rs| rs.actor.path == existing.actor.path));
        snaps.extend(range_snaps);
    }

    /// Synchronizes live `SanctuaryRangeCombatState` combatants directly into `target_registry` so
    /// animated enemy snapshots (`PawnPoseState::Animated` from `to_animated_pawn_snapshots()`) always
    /// remain hittable by projectiles while alive and non-hittable while playing death clips
    /// (lane WFG-INT / WF6; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn sync_sanctuary_range_targets_into_registry(&mut self) {
        if self.sanctuary_range.combatants().is_empty() {
            return;
        }
        for c in self.sanctuary_range.combatants() {
            if !c.location.iter().all(|v| v.is_finite()) {
                continue;
            }
            if let Some(existing) = self
                .target_registry
                .targets
                .iter_mut()
                .find(|t| t.from_snapshot && t.name == c.id)
            {
                existing.location = c.location;
                existing.present = c.alive;
                existing.alive = c.alive;
                if c.max_hp.is_finite() && c.max_hp > 0.0 {
                    existing.max_hp = c.max_hp;
                }
                existing.hp = if c.hp.is_finite() { c.hp.max(0.0) } else { 0.0 };
            } else if c.alive {
                let safe_max_hp = if c.max_hp.is_finite() && c.max_hp > 0.0 {
                    c.max_hp.max(1.0)
                } else {
                    1.0
                };
                let obj = self.target_registry.register(
                    c.id.clone(),
                    c.location,
                    crate::play::world_sync::FALLBACK_ENEMY_SHAPE,
                    safe_max_hp,
                    TargetSurface::Flesh,
                    true,
                );
                if let Some(added) = self
                    .target_registry
                    .targets
                    .iter_mut()
                    .find(|t| t.obj == obj)
                {
                    added.hp = if c.hp.is_finite() { c.hp.max(0.0) } else { 0.0 };
                }
            }
        }
    }

    /// Spawns a collision-aware ballistic ground pickup using the active world collision floor
    /// probe when available, falling back deterministically to `floor_z_hint` or
    /// `spawn_pos[2] - 28.0` when headless/synthetic (**UNVERIFIED**).
    pub(super) fn spawn_ground_pickup_ballistic(
        &mut self,
        spawn_pos: [f32; 3],
        velocity_uu_s: [f32; 3],
        floor_z_hint: Option<f32>,
        kind: LootPickupKind,
        flavor: Option<crate::loot::StaticPickupFlavor>,
        source_container: Option<usize>,
    ) -> u64 {
        let safe_origin = if spawn_pos.iter().all(|c| c.is_finite()) {
            spawn_pos
        } else {
            [0.0; 3]
        };
        let safe_vel = if velocity_uu_s.iter().all(|c| c.is_finite()) {
            velocity_uu_s
        } else {
            [0.0; 3]
        };
        let probe_point = [
            safe_origin[0] + safe_vel[0] * 0.35,
            safe_origin[1] + safe_vel[1] * 0.35,
            safe_origin[2],
        ];
        let floor_z_fallback = self
            .probe_story_actor_floor_z(probe_point, 64.0, 600.0)
            .map(|z| z + crate::loot::LOOT_REST_Z_OFFSET_UU)
            .or_else(|| floor_z_hint.filter(|z| z.is_finite()))
            .unwrap_or(safe_origin[2] - 28.0);
        self.loot.spawn_pickup_ballistic(
            safe_origin,
            safe_vel,
            floor_z_fallback,
            kind,
            flavor,
            source_container,
        )
    }

    /// Spawns a rolled weapon ground pickup at `location` (uu) so Maya can `[E]` pick it up and equip it
    /// (lane SL3; **UNVERIFIED** host stand-in).
    pub(super) fn spawn_range_weapon_drop(&mut self, location: [f64; 3]) {
        if !location.iter().all(|c| c.is_finite()) {
            return;
        }
        let pos = [location[0] as f32, location[1] as f32, location[2] as f32];
        if !pos.iter().all(|c| c.is_finite()) {
            return;
        }
        let drop_slot = if let Some(pooled) =
            self.loot.pick_pooled_weapon(self.loot.pickups().len() + 1)
        {
            pooled
        } else if let Some(loadout) = self.loadout.as_ref()
            && !loadout.slots.is_empty()
        {
            let pick = (self.loot.pickups().len() + 1) % loadout.slots.len();
            loadout.slots[pick].clone()
        } else {
            let mut ws = WeaponStats::new(34.0, 0.22, Some(1.0), Some(4000.0));
            ws.clip_size = Some(14);
            ws.initial_clip = Some(14);
            ws.initial_total_ammo = Some(210);
            ws.reload_time = Some(1.5);
            LoadoutSlot::new(
                "Range Drop Sidearm",
                "Dahl",
                WeaponFamily::Pistol,
                "Uncommon",
                crate::loadout::DEFAULT_LOADOUT_LEVEL,
                ws,
                crate::loadout::GestaltParts::default(),
            )
        };
        let _ = self.spawn_ground_pickup_ballistic(
            [pos[0], pos[1], pos[2] + 18.0],
            [0.0, 0.0, 120.0],
            Some(pos[2]),
            LootPickupKind::Weapon { slot: Box::new(drop_slot) },
            None,
            None,
        );
    }

    pub(super) fn apply_host_second_wind(&mut self, health_fraction: f32, shield_fraction: f32) {
        let max_hp = self.host_max_health.max(1.0);
        let max_sh = self.host_max_shield.max(0.0);
        self.host_health = (max_hp * health_fraction).clamp(1.0, max_hp);
        self.host_shield = (max_sh * shield_fraction).clamp(0.0, max_sh);
        self.host_shield_delay_timer = 0.0;
        self.host_down_health_override = true;
        if let Some(hud) = self.last_hud.as_mut() {
            hud.health = Some(self.host_health);
            hud.max_health = Some(max_hp);
            hud.shield = Some(self.host_shield);
            hud.max_shield = Some(max_sh);
            hud.down_phase = DownPhase::Alive;
            hud.bleedout_remaining = 0.0;
        }
        self.set_status_toast("SECOND WIND!");
        self.trigger_wave23_second_wind_pulse();
    }

    /// True when the VM (`GameplayWorld`) owns an active non-Alive down state while `host_down` is `Alive`.
    pub(super) fn is_player_downed_by_vm(&self) -> bool {
        self.gameplay.is_some()
            && !self.host_down_owns_constraints
            && self.down_constraints.phase != DownPhase::Alive
    }

    pub(super) fn maybe_trigger_host_second_wind(&mut self) {
        let max_hp = self.host_max_health.max(1.0);
        let max_sh = self.host_max_shield.max(0.0);
        // Under real gameplay configs (`ClassicBl2` / `FastWarp`, `next_ffyl_duration_sec >= 2.0`),
        // arm the full `1.5 s` post-Second-Wind invulnerability grace via `apply_second_wind_recovery`;
        // under ultra-compressed synthetic unit-test FFYL configs (`< 2.0 s`), use `notify_enemy_killed`
        // so accelerated multi-down test loops fit their sub-3s tick budgets (**UNVERIFIED**).
        if self.host_down.next_ffyl_duration_sec() >= 2.0 {
            let sw = self.host_down.apply_second_wind_recovery(
                &mut self.host_health,
                max_hp,
                &mut self.host_shield,
                max_sh,
            );
            if sw.second_wind.is_some() {
                self.host_shield_delay_timer = 0.0;
                self.host_down_health_override = true;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(self.host_health);
                    hud.max_health = Some(max_hp);
                    hud.shield = Some(self.host_shield);
                    hud.max_shield = Some(max_sh);
                    hud.down_phase = DownPhase::Alive;
                    hud.bleedout_remaining = 0.0;
                }
                self.set_status_toast("SECOND WIND!");
                self.trigger_wave23_second_wind_pulse();
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::SecondWinds,
                    1,
                );
            }
        } else {
            let sw = self.host_down.notify_enemy_killed();
            if let Some((hf, sf)) = sw.second_wind {
                self.apply_host_second_wind(hf, sf);
                self.record_first_hour_challenge(
                    crate::challenges_movie::FirstHourChallengeKind::SecondWinds,
                    1,
                );
            }
        }
    }

    pub(super) fn handle_range_kill_event(&mut self, ev: RangeKillEvent) {
        self.mark_snapshot_dead_if_needed(&ev.path);
        self.maybe_trigger_sweet_release_heal(&ev.path);
        if self.active_weapon_family() == WeaponFamily::Pistol {
            self.record_first_hour_challenge(
                crate::challenges_movie::FirstHourChallengeKind::PistolKills,
                1,
            );
        }
        if self.action_skill.on_kill_during_skill() {
            // Krieg's Buzz Axe Rampage restores full health on kill (UNVERIFIED host stand-in).
            self.heal_host_player(self.host_max_health);
        }
        self.push_audio_cue(PlayAudioCue::EnemyDeath);
        let kill_xp = 75u32.saturating_add(self.player_level.saturating_mul(15));
        self.award_player_xp(kill_xp);
        if let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.on_range_target_killed(ev.was_fire)
        {
            self.push_audio_cue(PlayAudioCue::MissionObjective);
            self.set_status_toast("Objective Complete - Return to Marcus");
        }
        self.maybe_trigger_host_second_wind();
        if ev.spawn_loot_drop {
            self.spawn_range_weapon_drop(ev.location);
        }
    }

    pub(super) fn apply_sanctuary_mission_completion(
        &mut self,
        reward_xp: u32,
        reward_credits: u32,
        reward_drop_pos: Option<[f64; 3]>,
        status_toast: String,
    ) {
        self.player_money = self.player_money.saturating_add(reward_credits);
        if reward_xp > 0 {
            self.award_player_xp_with_popup(reward_xp, false);
        }
        if let Some(drop_pos) = reward_drop_pos {
            self.spawn_range_weapon_drop(drop_pos);
        }
        self.push_audio_cue(PlayAudioCue::MissionComplete);
        let completion_line = "Good shooting. Here is your payout for completing the training drill.";
        self.set_dialog_subtitle(
            "Marcus",
            completion_line,
            Self::dialog_subtitle_duration_sec(completion_line, None),
        );
        self.set_status_toast(status_toast);
    }

    pub(super) fn apply_sanctuary_slice_script_directives(&mut self, actions: &SegmentActions) {
        if actions.spawn_range_targets {
            self.spawn_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.set_status_toast("Firing Range Targets Spawned");
        }
        if actions.spawn_encounters {
            let pos = [
                self.mover.location[0] as f32,
                self.mover.location[1] as f32,
                self.mover.location[2] as f32,
            ];
            let yaw_rad =
                (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
            let level = self.player_level.clamp(1, 80) as u8;
            let count = self
                .sanctuary_range
                .spawn_map_encounters(&self.map_label, pos, yaw_rad, level);
            self.outdoor_encounters_seeded = true;
            self.sync_sanctuary_range_snapshots();
            if count > 0 {
                self.set_status_toast(format!("Encounters Spawned ({count})"));
            }
        }
        if let Some(class) = actions.select_class {
            self.select_vault_hunter(class);
            self.set_status_toast(format!(
                "{} ({} - {})",
                class.display_name(),
                class.class_title(),
                class.action_skill_name()
            ));
        }
        if actions.ads_on {
            self.script_ads_override = Some(true);
            self.ads_held = true;
        }
        if actions.ads_off {
            self.script_ads_override = None;
            self.ads_held = false;
        }
        if actions.mission_accept
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.stage() == SanctuaryFireMissionStage::NotStarted
        {
            mission.force_stage(SanctuaryFireMissionStage::GoToRange);
            let title = mission.mission_title().to_string();
            self.ensure_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.push_audio_cue(PlayAudioCue::MissionAccept);
            let accept_line = "Head to the firing range and test your weapon on the target.";
            self.set_dialog_subtitle(
                "Marcus",
                accept_line,
                Self::dialog_subtitle_duration_sec(accept_line, None),
            );
            self.set_status_toast(format!("Mission Accepted: {title}"));
        }
        if actions.mission_go_range
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && matches!(
                mission.stage(),
                SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::GoToRange
            )
        {
            mission.force_stage(SanctuaryFireMissionStage::KillTargetWithFire);
            self.ensure_default_range_targets();
            self.sync_sanctuary_range_snapshots();
            self.push_audio_cue(PlayAudioCue::MissionObjective);
            let range_line = "You are at the range. Take down the target to complete the drill.";
            self.set_dialog_subtitle(
                "Marcus",
                range_line,
                Self::dialog_subtitle_duration_sec(range_line, None),
            );
            self.set_status_toast("Firing Range Reached - Defeat Target");
        }
        if actions.mission_kill_target {
            let dummy_alive = self
                .sanctuary_range
                .combatants()
                .iter()
                .any(|c| c.id == RANGE_TARGET_DUMMY_ID && c.alive);
            if !dummy_alive {
                let (dummy_loc, _) = self.default_range_spawn_locations();
                self.sanctuary_range.spawn_target_dummy(dummy_loc);
            }
            if let Some(ev) = self
                .sanctuary_range
                .apply_damage_by_path(RANGE_TARGET_DUMMY_ID, 1_000_000.0, true)
            {
                {
                    let mut stats = self.stats.borrow_mut();
                    stats.combat_hits = stats.combat_hits.saturating_add(1);
                    stats.combat_kills = stats.combat_kills.saturating_add(1);
                }
                self.handle_range_kill_event(ev);
                self.sync_sanctuary_range_snapshots();
            }
        }
        if actions.mission_turn_in
            && let Some(mission) = self.sanctuary_mission.as_mut()
            && mission.stage() == SanctuaryFireMissionStage::ReadyToTurnIn
        {
            let reward_xp = mission.reward_xp();
            let reward_credits = mission.reward_credits();
            let title = mission.mission_title().to_string();
            let drop_pos = Some(mission.giver_location());
            mission.force_stage(SanctuaryFireMissionStage::Complete);
            let toast = if reward_credits > 0 {
                format!("Mission Complete: {title} (+{reward_xp} XP, +${reward_credits})")
            } else {
                format!("Mission Complete: {title} (+{reward_xp} XP)")
            };
            self.apply_sanctuary_mission_completion(reward_xp, reward_credits, drop_pos, toast);
        }
        if actions.force_down && !self.is_player_downed_by_vm() {
            let ev = self.host_down.force_down(&mut self.host_health);
            if ev.entered_ffyl {
                self.host_down_health_override = true;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(0.0);
                    hud.down_phase = DownPhase::Downed;
                }
                self.set_status_toast("FIGHT FOR YOUR LIFE!");
            }
        }
        if actions.give_up && self.host_down.phase() == DownPhase::Downed {
            let ev = self.host_down.update_give_up(true, HOST_PLAY_GIVE_UP_HOLD_SEC);
            if ev.bled_out {
                self.status_toast = None;
            }
        }
        if actions.face_fast_travel
            && let Some(station) = self.fast_travel_stations.primary_fast_travel().cloned()
        {
            let floor_z = station
                .exit_points
                .first()
                .map(|ep| f64::from(ep.location[2]))
                .unwrap_or_else(|| f64::from(station.location[2]) + 80.0);
            let [fwd, _, _] = rotator_axes(station.rotation);
            let fwd_d = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
            let (out_x, out_y) = if fwd_d.is_finite() && fwd_d > 1e-4 {
                (fwd[0] / fwd_d, fwd[1] / fwd_d)
            } else if let Some(ep) = station.exit_points.first() {
                let dx = f64::from(ep.location[0]) - f64::from(station.location[0]);
                let dy = f64::from(ep.location[1]) - f64::from(station.location[1]);
                let d = sqrt_f64(dx * dx + dy * dy);
                if d.is_finite() && d > 1.0 {
                    (dx / d, dy / d)
                } else {
                    (0.0, 1.0)
                }
            } else {
                (0.0, 1.0)
            };
            // Stand 240 uu dead-center in front of the deployed station with a gentle +6.2 deg upward pitch
            // so wings, 4 projector pods, console pad, top Eye lens, and floating map banner stay framed (UNVERIFIED).
            let stand_loc = [
                f64::from(station.location[0]) + out_x * 240.0,
                f64::from(station.location[1]) + out_y * 240.0,
                floor_z,
            ];
            self.mover.params = self.standing_params;
            self.mover.location = stand_loc;
            self.mover.velocity = ZERO;
            self.mover.physics = Physics::Walking;
            self.mover.lift_out_of_solid(&self.world);
            let eye = self.mover.eye();
            let target = [
                f64::from(station.location[0]),
                f64::from(station.location[1]),
                eye[2] + 26.0,
            ];
            let dir = [
                (target[0] - eye[0]) as f32,
                (target[1] - eye[1]) as f32,
                (target[2] - eye[2]) as f32,
            ];
            let look = frame::direction_to_rotator(dir);
            let pitch = frame::normalize_axis(look.pitch)
                .clamp(self.mover.params.view_pitch_min, self.mover.params.view_pitch_max);
            self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
            self.prev_location = self.mover.location;
            self.prev_eye = self.mover.eye();
            self.stats.borrow_mut().end = self.mover.location;
        }
        if actions.face_vendor && !self.vendors.machines().is_empty() {
            // Prefer an unobstructed Weapons / Items / Health machine whose sightline isn't occluded
            // by a wall or overlapped by an NPC mission prompt (e.g. Marcus standing beside his shop
            // machine). Try candidates ordered by kind so Sanctuary's open-plaza machines win cleanly.
            let mut order: Vec<usize> = (0..self.vendors.machines().len()).collect();
            order.sort_by_key(|&idx| match self.vendors.machines()[idx].kind {
                ow_mission::vendors::ShopKind::Items => 0u8,
                ow_mission::vendors::ShopKind::Health => 1,
                ow_mission::vendors::ShopKind::Weapons => 2,
                _ => 3,
            });
            let mut chosen: Option<([f64; 3], Rotator)> = None;
            let mut fallback: Option<([f64; 3], Rotator)> = None;
            for idx in order {
                let machine = &self.vendors.machines()[idx];
                let [fwd, right, _] = rotator_axes(machine.rotation);
                let norm_xy = |v: [f64; 3]| -> Option<(f64, f64)> {
                    let d = sqrt_f64(v[0] * v[0] + v[1] * v[1]);
                    (d.is_finite() && d > 1e-4).then_some((v[0] / d, v[1] / d))
                };
                let (fx, fy) = norm_xy(fwd).unwrap_or((1.0, 0.0));
                let (rx, ry) = norm_xy(right).unwrap_or((-fy, fx));
                let target = [
                    f64::from(0.5 * (machine.world_min[0] + machine.world_max[0])),
                    f64::from(0.5 * (machine.world_min[1] + machine.world_max[1])),
                    f64::from(0.5 * (machine.world_min[2] + machine.world_max[2])),
                ];
                let min_z = machine.world_min[2].min(machine.world_max[2]);
                let floor_z = f64::from(min_z) + self.standing_params.shape.half_height() + 2.0;
                if !target.iter().all(|v| v.is_finite()) || !floor_z.is_finite() {
                    continue;
                }
                for &(ox, oy) in &[(fx, fy), (-fx, -fy), (rx, ry), (-rx, -ry)] {
                    let stand = [target[0] + ox * 145.0, target[1] + oy * 145.0, floor_z];
                    let mut probe = self.mover.clone();
                    probe.params = self.standing_params;
                    probe.location = stand;
                    probe.velocity = ZERO;
                    probe.physics = Physics::Walking;
                    probe.lift_out_of_solid(&self.world);
                    // Reject stand positions that collided/lifted far away from the floor or produced non-finite Z.
                    let shift_z = (probe.location[2] - floor_z).abs();
                    if !shift_z.is_finite() || shift_z > 48.0 {
                        continue;
                    }
                    let eye = probe.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch)
                        .clamp(probe.params.view_pitch_min, probe.params.view_pitch_max);
                    let rot = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    let aimed_idx = self.vendors.update_aim(&self.world, eye, rot).map(|(i, _)| i);
                    let npc_blocks = self
                        .sanctuary_mission
                        .as_ref()
                        .and_then(|m| m.aim_prompt(eye, rot))
                        .is_some();
                    if aimed_idx == Some(idx) && !npc_blocks {
                        chosen = Some((probe.location, rot));
                        break;
                    }
                    if fallback.is_none() && aimed_idx.is_some() {
                        fallback = Some((probe.location, rot));
                    }
                }
                if chosen.is_some() {
                    break;
                }
            }
            if let Some((loc, rot)) = chosen.or(fallback) {
                self.mover.params = self.standing_params;
                self.mover.location = loc;
                self.mover.velocity = ZERO;
                self.mover.physics = Physics::Walking;
                self.mover.view = rot;
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.stats.borrow_mut().end = self.mover.location;
            }
            // Refresh vendor aim cache to match Maya's final pose so probe iterations leave no stale aim state.
            let _ = self.vendors.update_aim(&self.world, self.mover.eye(), self.mover.view);
        }
        if actions.face_pistol_cabinet {
            let cab_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.pistol_cabinet)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| {
                            ec.interactables()
                                .get_by_id(crate::early_campaign::INTERACTABLE_PISTOL_CABINET)
                        })
                        .map(|it| it.position_uu)
                });
            if let Some(cab) = cab_pos
                && cab.iter().all(|v| v.is_finite())
            {
                let (fx, fy) = self
                    .cabinet_door_slots
                    .first()
                    .map(|s| {
                        let r = s.rest_affine.rows[0];
                        let len = sqrt_f64(r[0] * r[0] + r[1] * r[1]);
                        if len.is_finite() && len > 1e-4 {
                            (r[0] / len, r[1] / len)
                        } else {
                            (1.0, 0.0)
                        }
                    })
                    .unwrap_or((1.0, 0.0));
                let target = [f64::from(cab[0]), f64::from(cab[1]), f64::from(cab[2]) + 45.0];
                let stand = [
                    target[0] + fx * 155.0,
                    target[1] + fy * 155.0,
                    f64::from(cab[2]) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_power_switch {
            let sw_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.power_switch)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| {
                            ec.interactables()
                                .get_by_id(crate::early_campaign::INTERACTABLE_CLAPTRAP_POWER_SWITCH)
                        })
                        .map(|it| it.position_uu)
                });
            if let Some(sw) = sw_pos
                && sw.iter().all(|v| v.is_finite())
            {
                let target = [f64::from(sw[0]), f64::from(sw[1]), f64::from(sw[2])];
                let mut best_stand: Option<([f64; 3], f64)> = None;
                let ray = Shape::Cylinder {
                    radius: 2.0,
                    half_height: 2.0,
                };
                let body = Shape::Cylinder {
                    radius: 22.0,
                    half_height: 34.0,
                };
                let floor_z_probe = f64::from(sw[2]) - 18.0;
                for step_i in 0..24 {
                    let rad = (f64::from(step_i) * 15.0).to_radians();
                    let dx = cos_f64(rad);
                    let dy = sin_f64(rad);
                    for dist in [105.0f64, 130.0f64, 85.0f64] {
                        let cand = [
                            target[0] + dx * dist,
                            target[1] + dy * dist,
                            floor_z_probe + self.standing_params.shape.half_height(),
                        ];
                        if !cand.iter().all(|v| v.is_finite()) {
                            continue;
                        }
                        let body_tr = self.world.trace(&body, cand, target);
                        if body_tr.start_solid || body_tr.fraction < 0.70 {
                            continue;
                        }
                        let eye = [
                            cand[0],
                            cand[1],
                            cand[2] - self.standing_params.shape.half_height()
                                + f64::from(self.mover.base_eye_height()),
                        ];
                        // Check center + left/right frustum shoulders so no adjacent wall clips into the view.
                        let right_x = -dy;
                        let right_y = dx;
                        let c_tr = self.world.trace(&ray, eye, target);
                        let l_eye = [eye[0] - right_x * 34.0, eye[1] - right_y * 34.0, eye[2]];
                        let r_eye = [eye[0] + right_x * 34.0, eye[1] + right_y * 34.0, eye[2]];
                        let l_tr = self.world.trace(&ray, l_eye, target);
                        let r_tr = self.world.trace(&ray, r_eye, target);
                        let l_side = self.world.trace(&ray, eye, l_eye);
                        let r_side = self.world.trace(&ray, eye, r_eye);
                        if !c_tr.start_solid
                            && c_tr.fraction >= 0.96
                            && !l_tr.start_solid
                            && l_tr.fraction >= 0.92
                            && !r_tr.start_solid
                            && r_tr.fraction >= 0.92
                            && !l_side.start_solid
                            && l_side.fraction >= 0.98
                            && !r_side.start_solid
                            && r_side.fraction >= 0.98
                        {
                            // Prefer the vantage with the deepest unobstructed clearance behind the camera.
                            let back = [eye[0] + dx * 90.0, eye[1] + dy * 90.0, eye[2]];
                            let back_tr = self.world.trace(&ray, eye, back);
                            let score = back_tr.fraction * 100.0 + body_tr.fraction * 40.0
                                - (dist - 105.0).abs() * 0.25;
                            if best_stand.is_none_or(|(_, s)| score > s) {
                                best_stand = Some((cand, score));
                            }
                        }
                    }
                }
                let stand = best_stand.map(|(c, _)| c).unwrap_or([
                    target[0] - 115.0,
                    target[1] - 40.0,
                    f64::from(sw[2]) + self.standing_params.shape.half_height() - 28.0,
                ]);
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    // Aim `+34 uu` above the power-switch anchor Z (`UNVERIFIED` host capture
                    // framing offset) so the wall-mounted glowing `GenericButton` sits cleanly
                    // near center-frame while preserving the 3-ray frustum clearance check above.
                    let look_target_z = f64::from(sw[2]) + 34.0;
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (look_target_z - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_smashable_pile && !self.loot_containers.is_empty() {
            let origin = self.mover.location;
            let chosen = self
                .loot_containers
                .containers()
                .iter()
                .filter(|c| {
                    c.is_closed()
                        && c.mesh_hint.is_smashable()
                        && c.pos.iter().all(|v| v.is_finite())
                        && c.yaw_rad.is_finite()
                })
                .min_by(|a, b| {
                    let dax = f64::from(a.pos[0]) - origin[0];
                    let day = f64::from(a.pos[1]) - origin[1];
                    let da = dax * dax + day * day;
                    let dbx = f64::from(b.pos[0]) - origin[0];
                    let dby = f64::from(b.pos[1]) - origin[1];
                    let db = dbx * dbx + dby * dby;
                    da.total_cmp(&db).then_with(|| a.id.cmp(&b.id))
                })
                .map(|c| (c.pos, c.yaw_rad));
            if let Some((cpos, cyaw)) = chosen {
                let target = [f64::from(cpos[0]), f64::from(cpos[1]), f64::from(cpos[2]) + 28.0];
                let stand = [
                    target[0] + cos_f64(f64::from(cyaw)) * 135.0,
                    target[1] + sin_f64(f64::from(cyaw)) * 135.0,
                    f64::from(cpos[2]) + self.standing_params.shape.half_height() + 8.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_knuckle_dragger {
            let kd_pos = self
                .cooked_ch1_anchors
                .and_then(|a| a.knuckle_dragger)
                .or_else(|| {
                    self.early_campaign
                        .as_ref()
                        .and_then(|ec| ec.actor_position("knuckle_dragger"))
                });
            if let Some(kd) = kd_pos
                && kd.iter().all(|v| v.is_finite())
            {
                let snapped_kd_z = self.snap_perched_den_to_floor(kd);
                let target = [f64::from(kd[0]), f64::from(kd[1]), f64::from(snapped_kd_z) + 80.0];
                let stand_xy = [kd[0] - 420.0, kd[1] + 220.0, snapped_kd_z];
                let stand_z = self.snap_perched_den_to_floor(stand_xy);
                let stand = [
                    f64::from(stand_xy[0]),
                    f64::from(stand_xy[1]),
                    f64::from(stand_z) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.face_loot_container && !self.loot_containers.is_empty() {
            let origin = self.mover.location;
            let chosen = self
                .loot_containers
                .containers()
                .iter()
                .filter(|c| {
                    c.is_closed()
                        && c.pos.iter().all(|v| v.is_finite())
                        && c.yaw_rad.is_finite()
                })
                .min_by(|a, b| {
                    let prio = |c: &crate::interact::LootContainer| -> u8 {
                        match c.mesh_hint {
                            crate::interact::LootContainerMeshHint::HyperionChest
                            | crate::interact::LootContainerMeshHint::TreasureChest => 0,
                            crate::interact::LootContainerMeshHint::BullymongPile => 1,
                            _ => 2,
                        }
                    };
                    let dax = f64::from(a.pos[0]) - origin[0];
                    let day = f64::from(a.pos[1]) - origin[1];
                    let da = dax * dax + day * day;
                    let dbx = f64::from(b.pos[0]) - origin[0];
                    let dby = f64::from(b.pos[1]) - origin[1];
                    let db = dbx * dbx + dby * dby;
                    prio(a)
                        .cmp(&prio(b))
                        .then_with(|| da.total_cmp(&db))
                        .then_with(|| a.id.cmp(&b.id))
                })
                .map(|c| (c.pos, c.yaw_rad));
            if let Some((cpos, cyaw)) = chosen {
                let fx = cos_f64(f64::from(cyaw));
                let fy = sin_f64(f64::from(cyaw));
                let target = [f64::from(cpos[0]), f64::from(cpos[1]), f64::from(cpos[2]) + 28.0];
                let stand = [
                    target[0] + fx * 145.0,
                    target[1] + fy * 145.0,
                    f64::from(cpos[2]) + self.standing_params.shape.half_height() + 4.0,
                ];
                if stand.iter().all(|v| v.is_finite()) {
                    self.mover.params = self.standing_params;
                    self.mover.location = stand;
                    self.mover.velocity = ZERO;
                    self.mover.physics = Physics::Walking;
                    self.mover.lift_out_of_solid(&self.world);
                    let eye = self.mover.eye();
                    let dir = [
                        (target[0] - eye[0]) as f32,
                        (target[1] - eye[1]) as f32,
                        (target[2] - eye[2]) as f32,
                    ];
                    let look = frame::direction_to_rotator(dir);
                    let pitch = frame::normalize_axis(look.pitch).clamp(
                        self.mover.params.view_pitch_min,
                        self.mover.params.view_pitch_max,
                    );
                    self.mover.view = Rotator::new(pitch, frame::normalize_axis(look.yaw), 0);
                    self.prev_location = self.mover.location;
                    self.prev_eye = self.mover.eye();
                    self.stats.borrow_mut().end = self.mover.location;
                }
            }
        }
        if actions.fast_travel_open {
            self.open_fast_travel_menu();
        }
        if actions.force_rerez {
            if self.vendors.is_open() {
                let _ = self.vendors.close();
            }
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            self.fast_travel_tunnel_sec = None;
            self.fast_travel_arrival_no_fee = false;
            let (station_loc, exit_loc, exit_rot) = self.select_active_new_u_respawn_pose(
                [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ],
                self.spawn_rotation,
            );
            self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
            let rerez_dur = self.host_down.rerez_duration_sec();
            self.host_down.force_rerez_stage();
            let _ = self.host_down.step(rerez_dur * 0.45);
        }
        if actions.force_respawn_notice {
            if self.vendors.is_open() {
                let _ = self.vendors.close();
            }
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            self.fast_travel_tunnel_sec = None;
            self.fast_travel_arrival_no_fee = false;
            let (station_loc, exit_loc, exit_rot) = self.select_active_new_u_respawn_pose(
                [
                    self.spawn_location[0] as f32,
                    self.spawn_location[1] as f32,
                    self.spawn_location[2] as f32,
                ],
                self.spawn_rotation,
            );
            self.teleport_to_rerez_exit(station_loc, exit_loc, exit_rot);
            let cash = self.player_money.max(250);
            self.player_money = cash;
            self.host_down.set_respawn_cash_before_fee(cash);
            let rerez_dur = self.host_down.rerez_duration_sec();
            self.host_down.force_rerez_stage();
            let _ = self.host_down.step(rerez_dur + 0.05);
        }
        if actions.second_wind && self.host_down.phase() == DownPhase::Downed {
            let victim_id = self
                .sanctuary_range
                .combatants()
                .iter()
                .find(|c| c.alive && c.id == RANGE_SKIRMISHER_ID)
                .or_else(|| self.sanctuary_range.combatants().iter().find(|c| c.alive))
                .map(|c| c.id.clone());
            if let Some(id) = victim_id {
                if let Some(ev) = self.sanctuary_range.apply_damage_by_path(&id, 1_000_000.0, false) {
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.combat_hits = stats.combat_hits.saturating_add(1);
                        stats.combat_kills = stats.combat_kills.saturating_add(1);
                    }
                    self.handle_range_kill_event(ev);
                    self.sync_sanctuary_range_snapshots();
                }
            } else {
                self.maybe_trigger_host_second_wind();
            }
        }
    }

    pub(super) fn sync_host_down_constraints(&mut self) {
        let phase = self.host_down.phase();
        if phase != DownPhase::Alive {
            self.down_constraints = self.host_down.constraints();
            self.down_constraints_active = true;
            self.host_down_owns_constraints = true;
            self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
        } else if self.host_down_owns_constraints {
            // Host down just recovered to Alive: restore standing constraints (VM may re-apply next tick).
            self.down_constraints = self.host_down.constraints();
            self.host_down_owns_constraints = false;
            self.down_constraints_active = self.gameplay.is_some();
            self.mover.params = self.down_constraints.apply_to_movement_params(self.standing_params);
        }
    }

    /// Triggers bounded Helios (`Fire`) and Ruin (`Slag` / `Shock` / `Corrosive`) elemental lock bursts when
    /// `trigger_host_phaselock` locks an enemy (**UNVERIFIED** host gameplay stand-in).
    pub(super) fn trigger_phaselock_elemental_burst(&mut self, step: u64, target_path: &str, orb_position: [f32; 3]) {
        let helios_rank = self.live_skill_mods.helios_rank;
        let ruin_rank = self.live_skill_mods.ruin_rank;
        if helios_rank == 0 && ruin_rank == 0 {
            return;
        }
        let Some(target) = self.target_registry.find_by_name(target_path) else {
            return;
        };
        let point = [
            f64::from(orb_position[0]),
            f64::from(orb_position[1]),
            f64::from(orb_position[2]),
        ];
        let mut discarded_impacts = Vec::new();
        if helios_rank > 0 {
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Fire, 180.0));
            self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                center: orb_position,
                radius_uu: 180.0,
            });
            let rank = f64::from(helios_rank);
            let burst = DirectHitEvent {
                projectile_id: 0,
                kind: ProjectileKind::LightBullet,
                target: Some(target),
                point,
                normal: [0.0, 0.0, 1.0],
                direction: [1.0, 0.0, 0.0],
                damage: 25.0 * rank,
                is_crit: false,
                bone_name: None,
                element: DamageElement::Fire,
                status: Some(StatusEffectSpec {
                    element: DamageElement::Fire,
                    dps: 12.0 * rank,
                    duration_s: default_status_duration_s(DamageElement::Fire),
                    base_chance: 1.0,
                }),
                owner_pawn: None,
            };
            self.apply_direct_hit(step, &burst, None, &mut discarded_impacts);
        }
        if ruin_rank > 0 {
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Fire, 160.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Shock, 190.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Corrosive, 210.0));
            self.pending_elemental_bursts
                .push((orb_position, VfxElement::Slag, 230.0));
            self.pending_maya_vfx.push(MayaVfxEvent::RuinBurst {
                center: orb_position,
                radius_uu: 230.0,
            });
            let rank = f64::from(ruin_rank);
            if self.is_sanctuary_range_target(target_path) {
                for (elem, dps) in [
                    (RangeDamageElement::Slag, 0.0),
                    (RangeDamageElement::Shock, 10.0 * rank),
                    (RangeDamageElement::Corrosive, 10.0 * rank),
                ] {
                    if let Some(dmg_ev) = self.sanctuary_range.apply_elemental_damage(
                        target_path,
                        5.0 * rank,
                        elem,
                        false,
                        dps,
                        1.0,
                        Some(point),
                    ) {
                        self.record_damaged_range_enemy(target_path, dmg_ev.killed);
                    }
                }
                let tbl = self.sanctuary_range.pawn_health_table();
                self.target_registry.sync_range_health(&tbl);
                for ev in self.sanctuary_range.drain_kill_events() {
                    self.handle_range_kill_event(ev);
                }
            } else {
                // Apply Slag, Shock, and Corrosive status effects for non-range targets (UNVERIFIED stand-in).
                for (elem, dps) in [
                    (DamageElement::Slag, 0.0),
                    (DamageElement::Shock, 10.0 * rank),
                    (DamageElement::Corrosive, 10.0 * rank),
                ] {
                    let spec = StatusEffectSpec {
                        element: elem,
                        dps,
                        duration_s: default_status_duration_s(elem),
                        base_chance: 1.0,
                    };
                    self.status_tracker
                        .roll_and_apply(target, spec, 1.0, 1.0, None, &mut self.loadout_rng);
                }
            }
            let burst = DirectHitEvent {
                projectile_id: 0,
                kind: ProjectileKind::LightBullet,
                target: Some(target),
                point,
                normal: [0.0, 0.0, 1.0],
                direction: [1.0, 0.0, 0.0],
                damage: 20.0 * rank,
                is_crit: false,
                bone_name: None,
                element: DamageElement::Slag,
                status: None,
                owner_pawn: None,
            };
            self.apply_direct_hit(step, &burst, None, &mut discarded_impacts);
        }
    }

    /// Current per-family reserve ammo pool for `family`.
    pub fn ammo_reserve_for(&self, family: WeaponFamily) -> i32 {
        self.ammo_reserves[family_index(family)]
    }

    /// Read-only view of Maya's live 4-slot loadout, if attached.
    pub fn loadout(&self) -> Option<&PlayLoadout> {
        self.loadout.as_ref()
    }

    /// Current monotonic loadout revision counter.
    pub fn loadout_revision(&self) -> u64 {
        self.loadout_revision
    }

    /// Explicitly sets Aim Down Sights (ADS) hold state (for headless/scripted tests without a window; lane W2B).
    pub fn set_ads_held(&mut self, ads: bool) {
        self.ads_held = ads;
        self.gun.set_aiming_down_sights(ads);
    }

    /// True while Aim Down Sights (ADS) is held.
    pub fn ads_held(&self) -> bool {
        self.ads_held
    }

    /// Read-only view of the active held [`Gun`].
    pub fn gun(&self) -> &Gun {
        &self.gun
    }

    /// Read-only view of the live [`ProjectileWorld`] simulation.
    pub fn projectile_world(&self) -> &ProjectileWorld {
        &self.projectile_world
    }

    /// Read-only view of the dedicated enemy ballistic [`ProjectileWorld`] (e.g. Bullymong thrown
    /// ice/rock boulders; **UNVERIFIED** host simulation).
    pub fn enemy_projectile_world(&self) -> &ProjectileWorld {
        &self.enemy_projectile_world
    }

    /// Read-only view of the live elemental [`TargetStatusTracker`].
    pub fn status_tracker(&self) -> &TargetStatusTracker {
        &self.status_tracker
    }

    /// Mutable view of the live elemental [`TargetStatusTracker`].
    pub fn status_tracker_mut(&mut self) -> &mut TargetStatusTracker {
        &mut self.status_tracker
    }

    /// Registers a targetable host enemy/dummy in [`PlayWorld`]'s projectile target registry and returns its
    /// deterministic [`ObjRef`] handle (host stand-in for testing & non-VM combat targets, **UNVERIFIED**).
    pub fn register_projectile_target(
        &mut self,
        name: impl Into<String>,
        location: V3,
        shape: Shape,
        max_hp: f64,
        surface: TargetSurface,
    ) -> ObjRef {
        self.target_registry
            .register(name, location, shape, max_hp, surface, false)
    }

    /// Current HP of a registered projectile combat target, if present.
    pub fn target_health(&self, target: ObjRef) -> Option<f64> {
        self.target_registry.target_health(target)
    }

    /// Bounded log of projectile direct, splash, and elemental DOT damage events recorded during this run.
    pub fn projectile_damage_log(&self) -> &[ProjectileDamageEvent] {
        &self.projectile_damage_log
    }

    /// Active projectile render samples from the latest simulation frame.
    pub fn last_projectile_samples(&self) -> &[ProjectileRenderSample] {
        &self.last_projectile_samples
    }

    /// Explosion VFX events emitted during the latest simulation frame.
    pub fn last_projectile_explosions(&self) -> &[ExplosionVfxEvent] {
        &self.last_projectile_explosions
    }

    /// Connects an [`ActionBridge`] populated by [`InputCollector::take`] so interactive `E`/`R`/`F` presses reach
    /// [`PlayWorld::step`] alongside [`HostCommand::PlayActions`].
    pub fn with_action_bridge(mut self, bridge: ActionBridge) -> PlayWorld {
        if let Some(prev) = self.action_bridge.as_ref()
            && wave5_bridge_key(prev) != wave5_bridge_key(&bridge)
        {
            remove_wave5_bridge_channel(prev);
        }
        bridge.set_user_options(&self.user_options);
        if self.user_options_fov_override {
            let _ = publish_wave5_user_options(&bridge, self.user_options);
        }
        clear_kismet_presentation(&bridge);
        self.kismet_bridge_needs_clear = true;
        self.action_bridge = Some(bridge);
        self
    }

    /// Replaces the script with an extended [`PlayScript`] (preserving `walk` segments plus per-segment
    /// `interact`, `reload`, and `phaselock` actions).
    pub fn with_play_script(mut self, play_script: PlayScript) -> PlayWorld {
        self.script = Some(ScriptCursor::new(play_script.segments, step_seconds()));
        self.script_actions = play_script.actions;
        self.segment_action_fired = None;
        self
    }

    /// The same play run on a loaded world (lane H-WORLD): `world` is ticked once per step, after the mover, and
    /// `pawns` (the world as loaded) go out in the snapshots until the first tick.
    pub fn with_world(mut self, world: Box<dyn WorldTick>, pawns: Vec<crate::world::PawnActor>) -> PlayWorld {
        self.loaded = Some(world);
        let last = WorldFrame { pawns, ..WorldFrame::default() };
        self.stats.borrow_mut().world = Some(WorldStats { last, ..WorldStats::default() });
        self
    }

    /// Attaches a full Wave-2 [`GameplayStep`] driver (lane H-PLAY-SYNC, `ParityMode::Off` only):
    /// syncs H4 `Mover` <-> world player pawn, gates inputs/movement/view through `DownConstraints`,
    /// and drives AI, weapon combat, interact/Phaselock, down-state/respawn, pawn snapshots, and headless UI.
    pub fn with_gameplay_world(mut self, gameplay: Box<dyn GameplayStep>) -> PlayWorld {
        self.attach_gameplay_world(gameplay);
        self
    }

    /// Attaches a non-blocking background `GameplayWorldLink` receiver (Wave 6 W6-9 instant-launch):
    /// Frame 1 presents immediately while `ParityMode::Off` world bring-up finishes off-thread and
    /// attaches automatically on the first `step()` tick after completion (`UNVERIFIED`).
    pub fn with_pending_gameplay_world(
        mut self,
        rx: std::sync::mpsc::Receiver<
            Result<(world_sync::GameplayWorldLink, crate::world::LoadSummary), String>,
        >,
    ) -> PlayWorld {
        self.pending_gameplay_world = Some(rx);
        self
    }

    pub(super) fn attach_gameplay_world(&mut self, gameplay: Box<dyn GameplayStep>) {
        let initial_frame = gameplay.initial_frame();
        let initial_pawns = gameplay.initial_pawn_snapshots();
        let initial_constraints = gameplay.initial_down_constraints();
        let mut initial_hud = gameplay.initial_hud();
        self.apply_campaign_vitals_to_hud(&mut initial_hud);
        let initial_ui = gameplay.initial_ui();
        let initial_kismet_active = gameplay.initial_kismet_active();
        self.down_constraints = initial_constraints;
        self.down_constraints_active = true;
        self.last_pawn_snapshots = Some(initial_pawns);
        self.last_hud = Some(initial_hud.clone());
        self.last_ui = initial_ui.clone();
        self.live_kismet_camera_fade = None;
        self.live_matinee_presentation = crate::world::matinee::MatineePresentationFrame::default();
        self.live_matinee_director_camera = None;
        self.kismet_live_telemetry = KismetLiveTelemetry::default();
        self.kismet_dialog_dedup_set.clear();
        self.kismet_dialog_dedup_ring.clear();
        self.kismet_dispatched_event_names.clear();
        self.kismet_dispatched_event_names_ring.clear();
        self.kismet_dispatched_short_ids.clear();
        self.kismet_dispatched_short_ids_ring.clear();
        self.recent_kismet_ai_cmds.clear();
        self.recent_kismet_mission_cmds.clear();
        self.late_attached_kismet_opening_vo_suppressed = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_opening_late_attach_grace);
        let past_glacial_shovel_detach = crate::ai::is_glacial_story_map(&self.map_label)
            && self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
        let preserve_planted_shovel = self.live_planted_shovel_visible || past_glacial_shovel_detach;
        if preserve_planted_shovel {
            self.live_planted_shovel_visible = true;
            self.live_claptrap_shovel_switch = Some(0);
            self.push_pending_visibility_override(
                "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                true,
            );
            self.with_wave44_opening_state_mut(|st| {
                st.reassert_planted_shovel_pending = true;
                st.last_gameplay_attached = true;
            });
        } else {
            self.with_wave44_opening_state_mut(|st| {
                st.last_gameplay_attached = true;
            });
        }
        self.set_kismet_live_authority_internal(initial_kismet_active);
        self.kismet_bridge_needs_clear = true;
        if let Some(bridge) = self.action_bridge.as_ref() {
            clear_kismet_presentation(bridge);
            if preserve_planted_shovel {
                publish_kismet_presentation(
                    bridge,
                    KismetPresentationBridgeUpdate {
                        visibility_overrides: vec![(
                            "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                            true,
                        )],
                        ..KismetPresentationBridgeUpdate::default()
                    },
                );
            }
        }
        {
            let mut stats = self.stats.borrow_mut();
            stats.world = Some(WorldStats { last: initial_frame, ..WorldStats::default() });
            stats.hud = Some(initial_hud);
            stats.ui = initial_ui;
        }
        self.gameplay = Some(gameplay);
    }

    /// Returns `true` while a live non-halted VM `KismetRuntime` holds authority over map opening
    /// dialogs, fades, Matinee presentation, and Kismet commands (`Phase 4A`; **UNVERIFIED**).
    pub fn kismet_live_authority(&self) -> bool {
        self.kismet_live_authority
    }

    /// Borrows the bounded live VM-native Kismet + Matinee telemetry snapshot (`Phase 4A`; **UNVERIFIED**).
    pub fn kismet_live_telemetry(&self) -> &KismetLiveTelemetry {
        &self.kismet_live_telemetry
    }

    /// Borrows the active sanitized live `SeqAct_CameraFade` state, if any (`Phase 4A`; **UNVERIFIED**).
    pub fn live_kismet_camera_fade(&self) -> Option<&ow_mission::kismet::KismetCameraFadeState> {
        self.live_kismet_camera_fade.as_ref()
    }

    /// Borrows the latest sanitized live `MatineePresentationFrame` (`Phase 4A`; **UNVERIFIED**).
    pub fn live_matinee_presentation(&self) -> &crate::world::matinee::MatineePresentationFrame {
        &self.live_matinee_presentation
    }

    /// Borrows the bounded FIFO log of recent live `KismetAiCommand`s (`Phase 4A`; **UNVERIFIED**).
    pub fn recent_kismet_ai_cmds(
        &self,
    ) -> &std::collections::VecDeque<ow_mission::kismet::KismetAiCommand> {
        &self.recent_kismet_ai_cmds
    }

    /// Borrows the bounded FIFO log of recent live `KismetMissionCommand`s (`Phase 4A`; **UNVERIFIED**).
    pub fn recent_kismet_mission_cmds(
        &self,
    ) -> &std::collections::VecDeque<ow_mission::kismet::KismetMissionCommand> {
        &self.recent_kismet_mission_cmds
    }

    /// Drains all buffered dynamic actor visibility overrides (`(actor_path, visible)`) queued by
    /// live Kismet `SeqAct_ToggleHidden` / Matinee `InterpTrackVisibility` (Wave A2-1; **UNVERIFIED**).
    pub fn take_pending_visibility_overrides(&mut self) -> Vec<(String, bool)> {
        self.pending_visibility_overrides.drain(..).collect()
    }

    /// Read-only view of queued dynamic actor visibility overrides awaiting drain (Wave A2-1; **UNVERIFIED**).
    pub fn pending_visibility_overrides(&self) -> &std::collections::VecDeque<(String, bool)> {
        &self.pending_visibility_overrides
    }

    /// Authoritative live Kismet `ShovelSwitch` value (`1` = held in hand, `0` = planted/hidden),
    /// if received from `Behavior_ChangeInstanceDataSwitch` (Wave A2-1; **UNVERIFIED**).
    pub fn live_claptrap_shovel_switch(&self) -> Option<i32> {
        self.live_claptrap_shovel_switch
    }

    /// True once live Kismet unhid the planted snow shovel `InterpActor_30` (Wave A2-1; **UNVERIFIED**).
    pub fn live_planted_shovel_visible(&self) -> bool {
        self.live_planted_shovel_visible
    }

    /// Active cinematic mode toggled by `Engine.SeqAct_ToggleCinematicMode` (Wave A2-1; **UNVERIFIED**).
    pub fn live_kismet_cinematic_mode(&self) -> Option<bool> {
        self.live_kismet_cinematic_mode
    }

    /// Active player input lock toggled by `Engine.SeqAct_ToggleInput` (Wave A2-1; **UNVERIFIED**).
    pub fn live_kismet_input_locked(&self) -> Option<bool> {
        self.live_kismet_input_locked
    }

    /// Borrows the bounded FIFO log of recent live `KismetSwitchCommand`s (Wave A2-1; **UNVERIFIED**).
    pub fn recent_kismet_switch_cmds(
        &self,
    ) -> &std::collections::VecDeque<crate::world::kismet_runtime::KismetSwitchCommand> {
        &self.recent_kismet_switch_cmds
    }

    /// Borrows the bounded FIFO log of recent live `KismetAttachmentCommand`s (Wave A2-1; **UNVERIFIED**).
    pub fn recent_kismet_attachment_cmds(
        &self,
    ) -> &std::collections::VecDeque<crate::world::kismet_runtime::KismetAttachmentCommand> {
        &self.recent_kismet_attachment_cmds
    }

    /// Clears buffered dynamic actor visibility overrides, `ShovelSwitch` lockstep state, and
    /// Kismet cinematic/input flags on map reload or reset (Wave A2-1; **UNVERIFIED**).
    pub fn reset_kismet_dynamic_actor_state(&mut self) {
        self.pending_visibility_overrides.clear();
        self.recent_kismet_switch_cmds.clear();
        self.recent_kismet_attachment_cmds.clear();
        self.live_claptrap_shovel_switch = None;
        self.live_planted_shovel_visible = false;
        self.live_kismet_cinematic_mode = None;
        self.live_kismet_input_locked = None;
        let gameplay_attached = self.gameplay.is_some();
        let sim_now = self.sim_time_sec;
        self.with_wave44_opening_state_mut(|st| st.reset(sim_now, gameplay_attached));
        if let Some(bridge) = self.action_bridge.as_ref() {
            queue_bridge_map_audio_stop(bridge);
            publish_kismet_presentation(
                bridge,
                KismetPresentationBridgeUpdate {
                    reset_actor_visibility: true,
                    ..KismetPresentationBridgeUpdate::default()
                },
            );
        }
    }

    fn with_wave44_opening_state_mut<R>(&self, f: impl FnOnce(&mut Wave44OpeningEntry) -> R) -> R {
        let key = self.wave13_state_key();
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let gameplay_attached = self.gameplay.is_some();
        WAVE44_OPENING_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|entry| !entry.is_live_for(&self.mission_turn_in));
            if needs_fresh {
                guard.insert(
                    key,
                    Wave44OpeningEntry::new(&self.mission_turn_in, now_s, gameplay_attached),
                );
            }
            let entry = guard.entry(key).or_insert_with(|| {
                Wave44OpeningEntry::new(&self.mission_turn_in, now_s, gameplay_attached)
            });
            if now_s + 1e-4 < entry.prev_sim_time_sec {
                entry.reset(now_s, gameplay_attached);
            } else {
                entry.prev_sim_time_sec = now_s;
            }
            f(entry)
        })
    }

    pub(super) fn mark_glacial_opening_mouse_moved(&mut self) {
        self.with_wave44_opening_state_mut(|st| {
            st.opening_mouse_moved = true;
        });
    }

    /// Smooth Act 1 -> Act 2 camera framing handoff on `Glacial_P` (**UNVERIFIED** host framing
    /// polish): when the player has not moved the mouse during the opening, smoothly guides
    /// `self.mover.view.pitch` from `0.0 deg` to [`OPENING_ACT2_FRAMING_PITCH_DEG`] (`-8.5 deg`)
    /// across `[26.40 s, 27.40 s]` in exact lockstep with `resolve_wake_camera_offset`'s
    /// `rot_weight` fade-out, eliminating the abrupt `-10.5 deg -> 0.0 deg` upward pitch snap and
    /// keeping Claptrap plus the planted snow shovel (`InterpActor_30`) framed during Act 2.
    /// Yields immediately as soon as the player supplies mouse input after look unlocks.
    pub(super) fn step_glacial_opening_camera_framing(&mut self, dt_sec: f32) {
        if !crate::ai::is_glacial_story_map(&self.map_label)
            || self.script.is_some()
            || self.fly.is_some()
            || self.front_end_menu.open
            || self.pause_menu.open
            || !dt_sec.is_finite()
            || dt_sec <= 0.0
        {
            return;
        }
        let Some(phase) = self
            .early_campaign
            .as_ref()
            .map(EarlyCampaignController::opening_phase)
        else {
            return;
        };
        let current_pitch_ru = self.mover.view.pitch;
        let next_pitch_opt = self.with_wave44_opening_state_mut(|st| {
            if st.opening_mouse_moved {
                return None;
            }
            match phase {
                crate::early_campaign::OpeningCinematicPhase::Act1SnowWake { elapsed_sec } => {
                    if !elapsed_sec.is_finite() {
                        return None;
                    }
                    if elapsed_sec < OPENING_ACT1_FRAMING_BLEND_START_SEC {
                        st.opening_initial_pitch_ru = Some(current_pitch_ru);
                        st.framing_pitch_ru = Some(f64::from(current_pitch_ru));
                        return None;
                    }
                    let initial_ru =
                        f64::from(st.opening_initial_pitch_ru.unwrap_or(current_pitch_ru));
                    let blend_dur = (crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC
                        - OPENING_ACT1_FRAMING_BLEND_START_SEC)
                        .max(1e-3);
                    let t = f64::from(
                        ((elapsed_sec - OPENING_ACT1_FRAMING_BLEND_START_SEC) / blend_dur)
                            .clamp(0.0, 1.0),
                    );
                    let desired_ru =
                        initial_ru + (OPENING_ACT2_FRAMING_PITCH_RU - initial_ru) * t;
                    let cur_ru = st.framing_pitch_ru.unwrap_or(f64::from(current_pitch_ru));
                    let max_step_ru = (OPENING_ACT2_PITCH_MAX_SLEW_DEG_PER_SEC * 65536.0 / 360.0)
                        * f64::from(dt_sec);
                    let delta = (desired_ru - cur_ru).clamp(-max_step_ru, max_step_ru);
                    let next_ru =
                        (cur_ru + delta).clamp(-f64::from(PITCH_LIMIT), f64::from(PITCH_LIMIT));
                    st.framing_pitch_ru = Some(next_ru);
                    Some(trunc_i32_f64(ow_core::num::round_half_even(next_ru)))
                }
                crate::early_campaign::OpeningCinematicPhase::Act2WelcomeEcho { .. } => {
                    let cur_ru = st.framing_pitch_ru.unwrap_or(f64::from(current_pitch_ru));
                    let alpha = (1.0
                        - exp_f64(-f64::from(dt_sec) / OPENING_ACT2_PITCH_SLEW_TAU_SEC))
                    .clamp(0.0, 1.0);
                    let max_step_ru = (OPENING_ACT2_PITCH_MAX_SLEW_DEG_PER_SEC * 65536.0 / 360.0)
                        * f64::from(dt_sec);
                    let delta = ((OPENING_ACT2_FRAMING_PITCH_RU - cur_ru) * alpha)
                        .clamp(-max_step_ru, max_step_ru);
                    let next_ru =
                        (cur_ru + delta).clamp(-f64::from(PITCH_LIMIT), f64::from(PITCH_LIMIT));
                    st.framing_pitch_ru = Some(next_ru);
                    Some(trunc_i32_f64(ow_core::num::round_half_even(next_ru)))
                }
                crate::early_campaign::OpeningCinematicPhase::Complete => None,
            }
        });
        if let Some(next_pitch) = next_pitch_opt {
            self.mover.view.pitch = next_pitch;
        }
    }

    pub(super) fn push_pending_visibility_override(&mut self, actor_path: String, visible: bool) {
        if actor_path.trim().is_empty() {
            return;
        }
        if self.pending_visibility_overrides.len() >= MAX_PENDING_VISIBILITY_OVERRIDES {
            self.pending_visibility_overrides.pop_front();
        }
        self.pending_visibility_overrides.push_back((actor_path, visible));
    }

    /// Lockstep animation-clock shovel handoff on `Glacial_P` (`UNVERIFIED`):
    /// at `Act1SnowWake.elapsed_sec >= OPENING_ACT1_SHOVEL_DETACH_SEC` (`22.75 s`) or upon
    /// entering `Act2WelcomeEcho` / `Complete`, immediately unhide planted snow shovel
    /// `InterpActor_30` and detach Claptrap's held hand shovel (`ShovelSwitch = 0`), and
    /// cleanly re-publish `("TheWorld.PersistentLevel.InterpActor_30", true)` if async
    /// `ow-world-bringup` attaches late after `22.75 s` so `InterpActor_30` can never disappear
    /// once planted.
    pub(super) fn sync_glacial_shovel_lockstep(&mut self) {
        if !crate::ai::is_glacial_story_map(&self.map_label) {
            return;
        }
        if !self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach)
        {
            return;
        }
        let gameplay_attached_now = self.gameplay.is_some();
        let needs_reassert = self.with_wave44_opening_state_mut(|st| {
            let newly_attached = gameplay_attached_now && !st.last_gameplay_attached;
            st.last_gameplay_attached = gameplay_attached_now;
            let pending = st.reassert_planted_shovel_pending || newly_attached;
            st.reassert_planted_shovel_pending = false;
            pending
        });
        if self.live_planted_shovel_visible
            && self.live_claptrap_shovel_switch == Some(0)
            && !needs_reassert
        {
            return;
        }
        let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
        self.live_planted_shovel_visible = true;
        self.live_claptrap_shovel_switch = Some(0);
        self.push_pending_visibility_override(planted_path.clone(), true);
        if let Some(bridge) = self.action_bridge.as_ref() {
            publish_kismet_presentation(
                bridge,
                KismetPresentationBridgeUpdate {
                    visibility_overrides: vec![(planted_path, true)],
                    ..KismetPresentationBridgeUpdate::default()
                },
            );
        }
    }

    pub(super) fn set_kismet_live_authority_internal(&mut self, active: bool) {
        self.kismet_live_authority = active;
        self.kismet_live_telemetry.authority_active = active;
        if let Some(ec) = self.early_campaign.as_mut() {
            ec.set_kismet_live_authority(active);
        }
        self.campaign_missions.set_kismet_live_authority(active);
    }

    /// Consumes ALL 7 live VM-native Kismet + Matinee output channels plus diagnostics returned on
    /// [`GameplayStepReply`] (`Phase 4A`; **UNVERIFIED** in game):
    /// 1. `kismet_dialogs` -> deduplicated 1:1 `VoiceOverBus` (`ak_event_id`) + bounded subtitle queue
    /// 2. `kismet_camera_fade` -> finite-clamped fullscreen camera fade overlay (`PlayWorld` + `PlayDrawer`)
    /// 3. `matinee_presentation` -> finite-guarded director camera, fade, slomo, color scale, anim controls, AkEvents, material scalars
    /// 4. `kismet_population_cmds` -> `WorldEncounterDirector` (`Enable`/`Disable`/`Spawn`/`ResetCount`)
    /// 5. `kismet_door_cmds` -> `DoorsState` (`Open`/`Close`/`Toggle`/`Lock`/`Unlock`) + audio cues
    /// 6. `kismet_ai_cmds` -> bounded runtime log + telemetry
    /// 7. `kismet_mission_cmds` -> bounded runtime log + telemetry
    pub(super) fn consume_live_kismet_reply(
        &mut self,
        reply: &world_sync::GameplayStepReply,
        frame_story_dialogs: &mut Vec<DialogLineRequest>,
        frame_door_audio_cues: &mut Vec<DoorAudioCue>,
    ) {
        let diag = &reply.kismet_diagnostics;
        self.kismet_live_telemetry.last_diagnostics = diag.clone();

        if reply.world_frame.halted.is_some() {
            let preserve_planted_shovel = self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
            self.set_kismet_live_authority_internal(false);
            self.live_kismet_camera_fade = None;
            self.live_matinee_director_camera = None;
            self.live_matinee_presentation =
                crate::world::matinee::MatineePresentationFrame::default();
            self.pending_visibility_overrides.clear();
            if preserve_planted_shovel {
                self.live_claptrap_shovel_switch = Some(0);
                self.live_planted_shovel_visible = true;
                self.push_pending_visibility_override(
                    "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                    true,
                );
            } else {
                self.live_claptrap_shovel_switch = None;
                self.live_planted_shovel_visible = false;
            }
            self.live_kismet_cinematic_mode = None;
            self.live_kismet_input_locked = None;
            if let Some(bridge) = self.action_bridge.as_ref() {
                clear_kismet_presentation(bridge);
                if preserve_planted_shovel {
                    publish_kismet_presentation(
                        bridge,
                        KismetPresentationBridgeUpdate {
                            visibility_overrides: vec![(
                                "TheWorld.PersistentLevel.InterpActor_30".to_string(),
                                true,
                            )],
                            ..KismetPresentationBridgeUpdate::default()
                        },
                    );
                }
                self.kismet_bridge_needs_clear = false;
            }
            return;
        } else {
            let reply_has_live_kismet = diag.sequences_indexed > 0
                || diag.ops_indexed > 0
                || diag.impulses_executed > 0
                || !reply.kismet_dialogs.is_empty()
                || reply.kismet_camera_fade.is_some()
                || !reply.kismet_population_cmds.is_empty()
                || !reply.kismet_door_cmds.is_empty()
                || !reply.kismet_ai_cmds.is_empty()
                || !reply.kismet_mission_cmds.is_empty()
                || !reply.visibility_overrides.is_empty()
                || !reply.switch_commands.is_empty()
                || !reply.attachment_commands.is_empty()
                || reply.cinematic_mode.is_some()
                || reply.input_locked.is_some()
                || reply.matinee_presentation.director_camera.is_some()
                || reply.matinee_presentation.fade_alpha.is_some()
                || reply.matinee_presentation.slomo_scale.is_some()
                || reply.matinee_presentation.color_scale.is_some()
                || !reply.matinee_presentation.anim_controls.is_empty()
                || !reply.matinee_presentation.ak_events.is_empty()
                || !reply.matinee_presentation.material_scalars.is_empty();
            if reply_has_live_kismet {
                self.set_kismet_live_authority_internal(true);
                self.kismet_live_telemetry.ticks_with_live_kismet = self
                    .kismet_live_telemetry
                    .ticks_with_live_kismet
                    .saturating_add(1);
            }
        }

        // 1. Live cooked `KismetDialogCommand`s -> 1:1 `VoiceOverBus` (`ak_event_id`) + bounded subtitle queue.
        for cmd in &reply.kismet_dialogs {
            self.kismet_live_telemetry.dialogs_received = self
                .kismet_live_telemetry
                .dialogs_received
                .saturating_add(1);
            let event_trimmed = cmd.event_name.trim();
            if cmd.ak_event_id.is_none() && event_trimmed.is_empty() {
                continue;
            }
            // Suppress BOTH:
            // (a) shifted-late Act 1 intro dialogs when async `ow-world-bringup` attached late, AND
            // (b) any Kismet dialog belonging to an already-completed story beat or opening sequence
            //     across all 4 First-Hour maps (`should_suppress_kismet_dialog_for_stage`, UNVERIFIED).
            let suppressed_by_stage = self.early_campaign.as_ref().is_some_and(|ec| {
                let ev_opt = (!event_trimmed.is_empty()).then_some(event_trimmed);
                (self.late_attached_kismet_opening_vo_suppressed
                    && ec.is_act1_intro_dialog_event(cmd.ak_event_id, ev_opt))
                    || ec.should_suppress_kismet_dialog_for_stage(cmd.ak_event_id, ev_opt)
            });
            if suppressed_by_stage {
                self.kismet_live_telemetry.dialogs_deduplicated = self
                    .kismet_live_telemetry
                    .dialogs_deduplicated
                    .saturating_add(1);
                continue;
            }
            let source_key = cmd
                .tag_path
                .as_deref()
                .or(cmd.group_path.as_deref())
                .map(|s| s.trim().to_ascii_lowercase())
                .unwrap_or_default();
            let event_lower = event_trimmed.to_ascii_lowercase();
            let dedup_key = KismetDialogDedupKey {
                source_key,
                event_name: event_lower.clone(),
                ak_event_id: cmd.ak_event_id,
            };
            let dup_exact = self.kismet_dialog_dedup_set.contains(&dedup_key);
            let dup_short_id = cmd
                .ak_event_id
                .is_some_and(|sid| self.kismet_dispatched_short_ids.contains(&sid));
            if dup_exact || dup_short_id {
                self.kismet_live_telemetry.dialogs_deduplicated = self
                    .kismet_live_telemetry
                    .dialogs_deduplicated
                    .saturating_add(1);
                continue;
            }
            if self.kismet_dialog_dedup_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                && let Some(evicted) = self.kismet_dialog_dedup_ring.pop_front()
            {
                self.kismet_dialog_dedup_set.remove(&evicted);
            }
            self.kismet_dialog_dedup_set.insert(dedup_key.clone());
            self.kismet_dialog_dedup_ring.push_back(dedup_key);
            if !event_lower.is_empty() && !self.kismet_dispatched_event_names.contains(&event_lower) {
                if self.kismet_dispatched_event_names_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                    && let Some(evicted) = self.kismet_dispatched_event_names_ring.pop_front()
                {
                    self.kismet_dispatched_event_names.remove(&evicted);
                }
                self.kismet_dispatched_event_names.insert(event_lower.clone());
                self.kismet_dispatched_event_names_ring.push_back(event_lower);
            }
            if let Some(sid) = cmd.ak_event_id
                && !self.kismet_dispatched_short_ids.contains(&sid)
            {
                if self.kismet_dispatched_short_ids_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                    && let Some(evicted) = self.kismet_dispatched_short_ids_ring.pop_front()
                {
                    self.kismet_dispatched_short_ids.remove(&evicted);
                }
                self.kismet_dispatched_short_ids.insert(sid);
                self.kismet_dispatched_short_ids_ring.push_back(sid);
            }
            // Wire bidirectional per-event VO dedup into `early_campaign` so live Kismet dialog
            // and fallback opening VO never silence unrelated lines or double-play fired lines.
            if let Some(ec) = self.early_campaign.as_mut() {
                let newly_fired = ec.mark_live_kismet_vo_pair(
                    cmd.ak_event_id,
                    (!event_trimmed.is_empty()).then_some(event_trimmed),
                );
                if !newly_fired {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
            }

            let speaker = resolve_kismet_dialog_speaker(cmd);
            let subtitle = if !event_trimmed.is_empty() {
                self.text_catalog
                    .as_ref()
                    .and_then(|cat| cat.subtitle_for_event(event_trimmed))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_string()
            } else {
                String::new()
            };
            let delay_dur = if cmd.output_delay_sec.is_finite() && cmd.output_delay_sec > 0.0 {
                cmd.output_delay_sec.clamp(0.5, 22.0)
            } else {
                0.0
            };
            let duration_sec = if !subtitle.is_empty() {
                Self::dialog_subtitle_duration_sec(&subtitle, None)
                    .max(delay_dur)
                    .clamp(1.2, 22.0)
            } else if delay_dur > 0.0 {
                delay_dur.clamp(1.2, 22.0)
            } else {
                2.5
            };

            let line_id = self.next_kismet_dialog_line_id;
            self.next_kismet_dialog_line_id = self.next_kismet_dialog_line_id.saturating_add(1);
            let mut req = DialogLineRequest {
                line_id,
                speaker: speaker.clone(),
                subtitle_text: subtitle.clone(),
                portrait_hint: (!speaker.is_empty()).then(|| speaker.clone()),
                wem_source_id: None,
                ak_event_id: cmd.ak_event_id,
                event_name: (!event_trimmed.is_empty()).then(|| event_trimmed.to_string()),
                is_echo: cmd.is_echo,
                priority: 96,
                fallback_duration_sec: duration_sec,
                speaker_actor_id: None,
                source_position_uu: None,
                max_audible_distance_uu: None,
            };
            if !self.filter_and_spatialize_dialog_request(&mut req) {
                self.kismet_live_telemetry.dialogs_deduplicated = self
                    .kismet_live_telemetry
                    .dialogs_deduplicated
                    .saturating_add(1);
                continue;
            }
            frame_story_dialogs.push(req);
            if !subtitle.is_empty() {
                self.enqueue_dialog_subtitle(&speaker, &subtitle, duration_sec);
            }
            self.kismet_live_telemetry.dialogs_dispatched = self
                .kismet_live_telemetry
                .dialogs_dispatched
                .saturating_add(1);
            if cmd.ak_event_id.is_some() {
                self.kismet_live_telemetry.dialogs_with_short_id = self
                    .kismet_live_telemetry
                    .dialogs_with_short_id
                    .saturating_add(1);
            }
        }

        // 2. Live `KismetCameraFadeState` -> sanitized finite `[0.0, 1.0]` overlay state.
        self.live_kismet_camera_fade = reply
            .kismet_camera_fade
            .as_ref()
            .map(sanitize_kismet_camera_fade);
        if self
            .live_kismet_camera_fade
            .as_ref()
            .is_some_and(|f| f.alpha > 0.001)
        {
            self.kismet_live_telemetry.camera_fade_frames = self
                .kismet_live_telemetry
                .camera_fade_frames
                .saturating_add(1);
        }

        // 3. Live `MatineePresentationFrame` -> director camera, fade, slomo, color scale, anim controls, AkEvents, scalars.
        let clean_matinee = sanitize_matinee_presentation(&reply.matinee_presentation);
        if clean_matinee.director_camera.is_some() {
            self.kismet_live_telemetry.matinee_director_frames = self
                .kismet_live_telemetry
                .matinee_director_frames
                .saturating_add(1);
        }
        if !clean_matinee.anim_controls.is_empty() {
            self.kismet_live_telemetry.matinee_anim_controls_received = self
                .kismet_live_telemetry
                .matinee_anim_controls_received
                .saturating_add(clean_matinee.anim_controls.len() as u64);
        }
        if !clean_matinee.material_scalars.is_empty() {
            self.kismet_live_telemetry.matinee_material_scalars_received = self
                .kismet_live_telemetry
                .matinee_material_scalars_received
                .saturating_add(clean_matinee.material_scalars.len() as u64);
        }
        let mut matinee_ak_names = Vec::new();
        for ev in &clean_matinee.ak_events {
            let trimmed = ev.event_name.trim();
            if trimmed.is_empty() {
                continue;
            }
            if crate::audio::is_vo_event_name(trimmed) {
                if self
                    .early_campaign
                    .as_ref()
                    .is_some_and(|ec| ec.should_suppress_kismet_dialog_for_stage(None, Some(trimmed)))
                {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
                let lower = trimmed.to_ascii_lowercase();
                let alt_lower = lower
                    .strip_prefix("ak_")
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("ak_{lower}"));
                let already_dispatched = self.kismet_dispatched_event_names.contains(&lower)
                    || self.kismet_dispatched_event_names.contains(&alt_lower);
                let newly_marked = self
                    .early_campaign
                    .as_mut()
                    .map_or(true, |ec| ec.mark_live_kismet_vo_fired(trimmed));
                if already_dispatched || !newly_marked {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
                if !self.kismet_dispatched_event_names.contains(&lower) {
                    if self.kismet_dispatched_event_names_ring.len() >= MAX_KISMET_DIALOG_DEDUP
                        && let Some(evicted) = self.kismet_dispatched_event_names_ring.pop_front()
                    {
                        self.kismet_dispatched_event_names.remove(&evicted);
                    }
                    self.kismet_dispatched_event_names.insert(lower.clone());
                    self.kismet_dispatched_event_names_ring.push_back(lower.clone());
                }
                let is_echo = lower.contains("_echo");
                let speaker = resolve_dialog_speaker_from_event_name(trimmed, is_echo);
                let subtitle = self
                    .text_catalog
                    .as_ref()
                    .and_then(|cat| cat.subtitle_for_event(trimmed))
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("")
                    .to_string();
                let duration_sec = if !subtitle.is_empty() {
                    Self::dialog_subtitle_duration_sec(&subtitle, None).clamp(1.2, 22.0)
                } else {
                    crate::audio::DEFAULT_DIALOG_FALLBACK_SEC
                };
                let line_id = self.next_kismet_dialog_line_id;
                self.next_kismet_dialog_line_id = self.next_kismet_dialog_line_id.saturating_add(1);
                let mut req = DialogLineRequest {
                    line_id,
                    speaker: speaker.clone(),
                    subtitle_text: subtitle.clone(),
                    portrait_hint: (!speaker.is_empty()).then(|| speaker.clone()),
                    wem_source_id: None,
                    ak_event_id: None,
                    event_name: Some(trimmed.to_string()),
                    is_echo,
                    priority: 96,
                    fallback_duration_sec: duration_sec,
                    speaker_actor_id: None,
                    source_position_uu: None,
                    max_audible_distance_uu: None,
                };
                if !self.filter_and_spatialize_dialog_request(&mut req) {
                    self.kismet_live_telemetry.dialogs_deduplicated = self
                        .kismet_live_telemetry
                        .dialogs_deduplicated
                        .saturating_add(1);
                    continue;
                }
                frame_story_dialogs.push(req);
                if !subtitle.is_empty() {
                    self.enqueue_dialog_subtitle(&speaker, &subtitle, duration_sec);
                }
                self.kismet_live_telemetry.dialogs_dispatched = self
                    .kismet_live_telemetry
                    .dialogs_dispatched
                    .saturating_add(1);
                continue;
            }
            self.kismet_live_telemetry.matinee_ak_events_dispatched = self
                .kismet_live_telemetry
                .matinee_ak_events_dispatched
                .saturating_add(1);
            let cooked_eye_rip_auth = self
                .early_campaign
                .as_ref()
                .is_some_and(EarlyCampaignController::has_cooked_eye_rip_audio_authority)
                || self.cooked_eye_rip_matinee.as_ref().is_some_and(|m| {
                    !m.bullymong.ak_events.is_empty() || !m.claptrap.ak_events.is_empty()
                });
            if !cooked_eye_rip_auth
                && let Some(cue) = crate::audio::cues::eye_rip_cue_for_token(trimmed)
                && !self.pending_extra_audio_cues.contains(&cue)
            {
                self.push_audio_cue(cue);
            }
            if matinee_ak_names.len() < MAX_KISMET_MATINEE_ITEMS {
                matinee_ak_names.push(ev.event_name.clone());
            }
        }
        // 3b. Live dynamic actor visibility overrides (`SeqAct_ToggleHidden` / `InterpTrackVisibility`),
        //     `Behavior_ChangeInstanceDataSwitch` (`ShovelSwitch`), `SeqAct_AttachToActor`, and
        //     cinematic/input lock states (Wave A2-1; **UNVERIFIED**).
        let past_glacial_shovel_detach = self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::has_passed_glacial_shovel_detach);
        let mut bridged_visibility_overrides: Vec<(String, bool)> = Vec::new();
        let mut interp_actor_30_unhidden_this_tick = false;
        let mut interp_actor_30_hidden_this_tick = false;
        let mut reassert_planted_shovel_on_reply = false;
        for (actor_path, visible) in &reply.visibility_overrides {
            let trimmed = actor_path.trim();
            if trimmed.is_empty() {
                continue;
            }
            let leaf = trimmed.rsplit(['.', ':']).next().unwrap_or(trimmed);
            if leaf.eq_ignore_ascii_case("InterpActor_30") && !*visible && past_glacial_shovel_detach {
                // Late-attaching Kismet must never re-hide `InterpActor_30` once the animation
                // clock has already passed the `22.75 s` shovel-planting handoff; actively
                // re-assert `(InterpActor_30, true)` (`UNVERIFIED`).
                reassert_planted_shovel_on_reply = true;
                continue;
            }
            self.push_pending_visibility_override(trimmed.to_string(), *visible);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((trimmed.to_string(), *visible));
            }
            if leaf.eq_ignore_ascii_case("InterpActor_30") {
                self.live_planted_shovel_visible = *visible;
                if *visible {
                    interp_actor_30_unhidden_this_tick = true;
                } else {
                    interp_actor_30_hidden_this_tick = true;
                }
            }
        }

        let mut shovel_switch_detached_this_tick = false;
        let mut shovel_switch_attached_this_tick = false;
        for cmd in &reply.switch_commands {
            if self.recent_kismet_switch_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_switch_cmds.pop_front();
            }
            self.recent_kismet_switch_cmds.push_back(cmd.clone());
            if cmd.switch_name.eq_ignore_ascii_case("ShovelSwitch") {
                if cmd.new_value != 0 && past_glacial_shovel_detach {
                    // Late-attaching `ow-world-bringup` firing `SeqAct_ApplyBehavior_3`
                    // (`ShovelSwitch = 1`) after `22.75 s` must NEVER re-attach the shovel to
                    // Claptrap's hand or re-hide `InterpActor_30`; keep `ShovelSwitch = 0` and
                    // re-assert `(InterpActor_30, true)` (`UNVERIFIED`).
                    reassert_planted_shovel_on_reply = true;
                    continue;
                }
                self.live_claptrap_shovel_switch = Some(cmd.new_value);
                if cmd.new_value == 0 {
                    shovel_switch_detached_this_tick = true;
                } else {
                    shovel_switch_attached_this_tick = true;
                }
            }
        }

        // ShovelSwitch <-> InterpActor_30 lockstep: Claptrap's held hand-shovel (`Bone_FingerR_A`)
        // never disappears before the planted snow shovel (`InterpActor_30`) becomes visible, and
        // both shovels never appear simultaneously (Wave A2-1 / Wave 44; **UNVERIFIED**).
        if reassert_planted_shovel_on_reply && !interp_actor_30_unhidden_this_tick {
            let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
            self.live_planted_shovel_visible = true;
            self.live_claptrap_shovel_switch = Some(0);
            self.push_pending_visibility_override(planted_path.clone(), true);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((planted_path, true));
            }
        } else if interp_actor_30_unhidden_this_tick {
            self.live_claptrap_shovel_switch = Some(0);
        } else if shovel_switch_detached_this_tick && !self.live_planted_shovel_visible {
            let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
            self.push_pending_visibility_override(planted_path.clone(), true);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((planted_path, true));
            }
            self.live_planted_shovel_visible = true;
        } else if shovel_switch_attached_this_tick
            && !interp_actor_30_hidden_this_tick
            && self.live_planted_shovel_visible
        {
            let planted_path = "TheWorld.PersistentLevel.InterpActor_30".to_string();
            self.push_pending_visibility_override(planted_path.clone(), false);
            if bridged_visibility_overrides.len() < MAX_PENDING_VISIBILITY_OVERRIDES {
                bridged_visibility_overrides.push((planted_path, false));
            }
            self.live_planted_shovel_visible = false;
        }

        for cmd in &reply.attachment_commands {
            if self.recent_kismet_attachment_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_attachment_cmds.pop_front();
            }
            self.recent_kismet_attachment_cmds.push_back(cmd.clone());
        }
        if reply.cinematic_mode.is_some() {
            self.live_kismet_cinematic_mode = reply.cinematic_mode;
        }
        if reply.input_locked.is_some() {
            self.live_kismet_input_locked = reply.input_locked;
        }

        self.live_matinee_director_camera = clean_matinee.director_camera.clone();
        let suppress_fade = self.script.is_some() || self.fly.is_some();
        let bridge_update = KismetPresentationBridgeUpdate {
            camera_fade: if suppress_fade {
                None
            } else {
                self.live_kismet_camera_fade.clone()
            },
            matinee_fade_alpha: if suppress_fade {
                None
            } else {
                clean_matinee.fade_alpha
            },
            matinee_color_scale: clean_matinee.color_scale,
            matinee_slomo_scale: clean_matinee.slomo_scale,
            matinee_ak_events: matinee_ak_names,
            visibility_overrides: bridged_visibility_overrides,
            reset_actor_visibility: false,
        };
        self.live_matinee_presentation = clean_matinee;
        if let Some(bridge) = self.action_bridge.as_ref() {
            publish_kismet_presentation(bridge, bridge_update);
            self.kismet_bridge_needs_clear = true;
        }

        // 4. Live `KismetPopulationCommand`s -> `WorldEncounterDirector`, guarding against
        //    un-hydrated Kismet respawning bosses already recorded in `campaign.defeated_bosses`.
        if let Some(ec) = self.early_campaign.as_ref()
            && !reply.kismet_population_cmds.is_empty()
        {
            let filtered_pop: Vec<_> = reply
                .kismet_population_cmds
                .iter()
                .filter(|cmd| {
                    !ec.is_boss_defeated_for_kismet_population(
                        &cmd.op_name,
                        cmd.population_def.as_deref(),
                        &cmd.targets,
                    )
                })
                .cloned()
                .collect();
            self.apply_kismet_population_commands(&filtered_pop);
        } else {
            self.apply_kismet_population_commands(&reply.kismet_population_cmds);
        }

        // 5. Live `KismetDoorCommand`s -> `DoorsState` (animates & toggles collision on the same tick).
        self.apply_kismet_door_commands(&reply.kismet_door_cmds, frame_door_audio_cues);

        // 5b. Live `KismetCollisionToggleCommand`s -> `LevelCollision` (`DynamicBlockingVolume`).
        if !reply.kismet_collision_toggles.is_empty() {
            let _ = self.apply_kismet_collision_toggles(&reply.kismet_collision_toggles);
        }

        // 6. Live `KismetAiCommand`s -> bounded runtime log + telemetry.
        for cmd in &reply.kismet_ai_cmds {
            self.kismet_live_telemetry.ai_cmds_received = self
                .kismet_live_telemetry
                .ai_cmds_received
                .saturating_add(1);
            if self.recent_kismet_ai_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_ai_cmds.pop_front();
            }
            self.recent_kismet_ai_cmds.push_back(cmd.clone());
        }

        // 7. Live `KismetMissionCommand`s -> dispatch (`Ep1_Clap_KillYou`, mission start/complete)
        //    + bounded runtime log & telemetry.
        for cmd in &reply.kismet_mission_cmds {
            self.kismet_live_telemetry.mission_cmds_received = self
                .kismet_live_telemetry
                .mission_cmds_received
                .saturating_add(1);
            if self.recent_kismet_mission_cmds.len() >= MAX_KISMET_LIVE_COMMAND_LOG {
                self.recent_kismet_mission_cmds.pop_front();
            }
            self.recent_kismet_mission_cmds.push_back(cmd.clone());
            if let Some(ec) = self.early_campaign.as_mut() {
                let _ = ec.apply_kismet_mission_command(
                    &cmd.action,
                    cmd.mission_path.as_deref(),
                    cmd.objective_name.as_deref(),
                    cmd.event_name.as_deref(),
                    &mut self.doors,
                );
            }
        }
    }

    pub(super) fn apply_kismet_door_commands(
        &mut self,
        cmds: &[ow_mission::kismet::KismetDoorCommand],
        frame_door_audio_cues: &mut Vec<DoorAudioCue>,
    ) {
        if cmds.is_empty() {
            return;
        }
        for cmd in cmds {
            self.kismet_live_telemetry.door_cmds_received = self
                .kismet_live_telemetry
                .door_cmds_received
                .saturating_add(1);
            if self.doors.is_empty() || cmd.targets.is_empty() {
                continue;
            }
            let Some(op) = parse_kismet_door_action(cmd) else {
                continue;
            };
            let mut matched_indices: Vec<usize> = Vec::new();
            for (idx, door) in self.doors.doors().iter().enumerate() {
                if cmd
                    .targets
                    .iter()
                    .any(|target| kismet_door_matches_target(door, target))
                {
                    matched_indices.push(idx);
                }
            }
            if matched_indices.is_empty() {
                continue;
            }
            let mut applied_any = false;
            for idx in matched_indices {
                match op {
                    KismetDoorOp::Open => {
                        if let Some(cue) = self.doors.set_open_index(idx, true) {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Close => {
                        let permanently_unlocked = self.doors.doors().get(idx).is_some_and(|d| {
                            d.story_tag.as_deref().is_some_and(|tag| {
                                self.early_campaign
                                    .as_ref()
                                    .is_some_and(|ec| ec.is_story_door_permanently_unlocked(tag))
                            })
                        });
                        if !permanently_unlocked
                            && let Some(cue) = self.doors.set_open_index(idx, false)
                        {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Toggle => {
                        if let Some(cue) = self.doors.toggle_index(idx) {
                            frame_door_audio_cues.push(cue);
                            applied_any = true;
                        }
                    }
                    KismetDoorOp::Unlock => {
                        if let Some(door) = self.doors.doors_mut().get_mut(idx) {
                            let was_locked = door.is_locked();
                            door.lock_state = crate::doors::DoorLockState::Unlocked;
                            if was_locked {
                                applied_any = true;
                            }
                        }
                    }
                    KismetDoorOp::Lock => {
                        let permanently_unlocked = self.doors.doors().get(idx).is_some_and(|d| {
                            d.story_tag.as_deref().is_some_and(|tag| {
                                self.early_campaign
                                    .as_ref()
                                    .is_some_and(|ec| ec.is_story_door_permanently_unlocked(tag))
                            })
                        });
                        if !permanently_unlocked
                            && let Some(door) = self.doors.doors_mut().get_mut(idx)
                        {
                            let was_unlocked = !door.is_locked();
                            door.lock_state = crate::doors::DoorLockState::LockedByStory {
                                reason: "Locked".to_string(),
                            };
                            if was_unlocked {
                                applied_any = true;
                            }
                        }
                    }
                }
            }
            if applied_any {
                self.kismet_live_telemetry.door_cmds_applied = self
                    .kismet_live_telemetry
                    .door_cmds_applied
                    .saturating_add(1);
            }
        }
    }

    pub(super) fn poll_pending_gameplay_world(&mut self) {
        let outcome = match self.pending_gameplay_world.as_ref() {
            Some(rx) => match rx.try_recv() {
                Ok(res) => Some(Ok(res)),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => Some(Err(())),
            },
            None => return,
        };
        let Some(outcome) = outcome else {
            return;
        };
        self.pending_gameplay_world = None;
        match outcome {
            Ok(Ok((link, summary))) => {
                print!("{}", summary.text());
                self.attach_gameplay_world(Box::new(link) as Box<dyn GameplayStep>);
            }
            Ok(Err(e)) => {
                eprintln!(
                    "world: async bring-up stopped ({e}); continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
            }
            Err(()) => {
                eprintln!(
                    "world: async bring-up thread exited; continuing windowed --play on scene collision + loadout runtime (UNVERIFIED fallback)"
                );
            }
        }
    }

    /// Attaches a standalone headless Ruffle UI host (used when running without a `GameplayWorld`, e.g.
    /// `--no-world --ui-swf`).
    pub fn with_headless_ui(mut self, mut ui: HeadlessUiHost) -> PlayWorld {
        let snap = ui.snapshot();
        self.last_ui = Some(snap.clone());
        self.stats.borrow_mut().ui = Some(snap);
        self.headless_ui = Some(ui);
        self
    }

    /// The same world with `gun` held, `labels` naming each brush's placement (by `Brush::source`) in the shot log,
    /// and each shot printed as it fires when `echo` is set.
    pub fn with_gun(mut self, gun: Gun, labels: Vec<String>, echo: bool) -> PlayWorld {
        self.gun = gun;
        self.labels = labels;
        self.echo = echo;
        self
    }

    /// Attaches Maya's 4-slot rolled loadout (`PlayLoadout`) together with live `WeaponFeel` and
    /// `PhaselockPlayState` (lane G4; **UNVERIFIED** host gameplay).
    pub fn with_loadout(mut self, loadout: PlayLoadout) -> PlayWorld {
        if let Some(slot) = loadout.active_slot() {
            self.gun = slot.gun.clone();
            self.pending_gun_swap = Some(slot.gun.clone());
        }
        self.loadout = Some(loadout);
        self.sync_ads_weapon_optic();
        self.sync_active_weapon_skill_modifiers();
        self
    }

    pub(super) fn active_weapon_family(&self) -> WeaponFamily {
        self.loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.weapon_type)
            .unwrap_or(WeaponFamily::Pistol)
    }

    /// Infers the active weapon slot's [`WeaponOpticKind`] (`IronSights`, `ReflexSight`, or
    /// `MagnifyingScope`) directly from `PlayLoadout`'s active [`LoadoutSlot`] (weapon family,
    /// Gestalt / non-Gestalt sight part hints, or title fallback; lane WE-INT / WE1; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in presentation).
    pub fn active_weapon_optic_kind(&self) -> WeaponOpticKind {
        let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) else {
            return infer_weapon_optic_kind(self.active_weapon_family(), None);
        };
        if matches!(slot.weapon_type, WeaponFamily::SniperRifle) {
            let has_unscoped_sniper_sight = slot
                .gestalt_fragments
                .iter()
                .chain(slot.nongestalt_meshes.iter())
                .any(|p| infer_weapon_optic_kind(WeaponFamily::SniperRifle, Some(p)) == WeaponOpticKind::IronSights);
            return if has_unscoped_sniper_sight {
                WeaponOpticKind::IronSights
            } else {
                WeaponOpticKind::MagnifyingScope
            };
        }
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
        };
        let mut saw_sight_part = false;
        let mut best = WeaponOpticKind::IronSights;
        for part in slot
            .gestalt_fragments
            .iter()
            .chain(slot.nongestalt_meshes.iter())
        {
            if !is_sight_hint(part) {
                continue;
            }
            saw_sight_part = true;
            // Use the live-confirmed 40/40 Gestalt `bScoped` optic classifier first so reflex
            // optics (`Pistol_Scope_Dahl`, `SG_Scope_Torgue`, etc.) stay `ReflexSight` instead of
            // triggering a magnifying sniper scope overlay (Wave 5A P5-03 / P5-19).
            let kind = crate::viewmodel::gestalt_sight_fragment_optic_kind(slot.weapon_type, part);
            match kind {
                WeaponOpticKind::MagnifyingScope => return WeaponOpticKind::MagnifyingScope,
                WeaponOpticKind::ReflexSight => best = WeaponOpticKind::ReflexSight,
                WeaponOpticKind::IronSights => {}
            }
        }
        if saw_sight_part {
            return best;
        }
        infer_weapon_optic_kind(slot.weapon_type, Some(&slot.display_name))
    }

    /// Returns the best sight-part definition, balance/type path, or Gestalt/non-Gestalt fragment
    /// name on the active loadout slot, if any (lane W5-INT / W5-1).
    pub(super) fn active_weapon_sight_part(&self) -> Option<&str> {
        let slot = self.loadout.as_ref().and_then(PlayLoadout::active_slot)?;
        let is_sight_hint = |name: &str| {
            let lower = name.to_ascii_lowercase();
            lower.contains("sight")
                || lower.contains("scope")
                || lower.contains("reflex")
                || lower.contains("holo")
                || lower.contains("reddot")
                || lower.contains("red_dot")
                || lower.contains("iron")
        };
        if let Some(bal) = slot.balance_path.as_deref()
            && is_sight_hint(bal)
        {
            return Some(bal);
        }
        if let Some(wt) = slot.weapon_type_path.as_deref()
            && is_sight_hint(wt)
        {
            return Some(wt);
        }
        slot.nongestalt_meshes
            .iter()
            .chain(slot.gestalt_fragments.iter())
            .find(|name| is_sight_hint(name))
            .map(String::as_str)
    }

    pub(super) fn sync_ads_weapon_optic(&mut self) {
        let family = self.active_weapon_family();
        let optic = self.active_weapon_optic_kind();
        let manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.clone())
            .filter(|m| !m.trim().is_empty());
        let mfr_ref = manufacturer.as_deref();
        self.ads_state.set_weapon_family_and_optic(family, optic);
        self.ads_state.set_manufacturer_recoil_scale(mfr_ref);
        self.weapon_feel.set_manufacturer(mfr_ref);
        let sight = self.active_weapon_sight_part();
        let exact_fov = zoom_fov_for_sight_and_manufacturer(family, mfr_ref, sight);
        self.ads_state.set_zoom_fov_deg(exact_fov);
        self.sync_active_weapon_manufacturer_feel();
        self.sync_muzzle_kick_spring_for_active_manufacturer();
        self.last_ads_weapon_key = self
            .loadout
            .as_ref()
            .map(|lo| (self.loadout_revision, lo.active_index()));
    }

    /// Re-calibrates [`Self::muzzle_kick_spring`] via `#1495`'s
    /// [`crate::viewmodel::MuzzleKickSpring::for_manufacturer_name`] so all 8 BL2 manufacturers
    /// feel distinct live in `--play` whenever equipped weapons switch (`UNVERIFIED` host feel).
    pub(super) fn sync_muzzle_kick_spring_for_active_manufacturer(&mut self) {
        let family = self.active_weapon_family();
        let vm_class = crate::viewmodel::WeaponViewmodelClass::from_family(family);
        let manufacturer = self
            .loadout
            .as_ref()
            .and_then(PlayLoadout::active_slot)
            .map(|s| s.manufacturer.as_str())
            .map(str::trim)
            .filter(|m| !m.is_empty());
        self.muzzle_kick_spring =
            crate::viewmodel::MuzzleKickSpring::for_manufacturer_name(vm_class, manufacturer);
        self.last_muzzle_kick_offset = ([0.0; 3], [0.0; 3]);
    }

    /// Read-only access to the active weapon's [`crate::viewmodel::MuzzleKickSpring`]
    /// (`UNVERIFIED` host gun-feel presentation).
    pub fn muzzle_kick_spring(&self) -> &crate::viewmodel::MuzzleKickSpring {
        &self.muzzle_kick_spring
    }

    /// Triggers one arms action onto `arms` using `#1495`'s graceful missing-clip fallback
    /// helpers ([`crate::anim::arms::Arms::trigger_reload_or_fallback`] /
    /// [`crate::anim::arms::Arms::trigger_action_or_fallback`]) so missing optional clips never
    /// abort reload/equip/melee/Phaselock in `--play` (`UNVERIFIED` host fallback).
    pub fn apply_snapshot_arms_action_or_fallback(
        arms: &mut crate::anim::arms::Arms,
        action: ArmsAction,
        reload_duration_secs: Option<f32>,
    ) -> crate::anim::arms::ArmsActionFallbackOutcome {
        if action == ArmsAction::Reload
            && let Some(dur) = reload_duration_secs.filter(|d| d.is_finite() && *d > 0.0)
        {
            arms.trigger_reload_or_fallback(dur)
        } else {
            arms.trigger_action_or_fallback(action)
        }
    }

    /// Triggers one arms action onto `layer` using `#1495`'s graceful missing-clip fallback
    /// helpers ([`crate::anim::arms::ArmsLayer::trigger_reload_or_fallback`] /
    /// [`crate::anim::arms::ArmsLayer::trigger_action_or_fallback`]; `UNVERIFIED` host fallback).
    pub fn apply_snapshot_arms_layer_action_or_fallback(
        layer: &mut crate::anim::arms::ArmsLayer,
        action: ArmsAction,
        reload_duration_secs: Option<f32>,
    ) -> crate::anim::arms::ArmsActionFallbackOutcome {
        if action == ArmsAction::Reload
            && let Some(dur) = reload_duration_secs.filter(|d| d.is_finite() && *d > 0.0)
        {
            layer.trigger_reload_or_fallback(dur)
        } else {
            layer.trigger_action_or_fallback(action)
        }
    }

    /// Dispatches `snapshot.arms_action` (with `snapshot.active_reload_duration_secs`) into
    /// `arms` via `#1495`'s graceful missing-clip fallback helpers, suppressing unarmed
    /// `Fire`/`Reload` actions (`UNVERIFIED` host fallback).
    pub fn dispatch_snapshot_arms_or_fallback(
        &self,
        snapshot: &Snapshot,
        arms: &mut crate::anim::arms::Arms,
    ) -> Option<crate::anim::arms::ArmsActionFallbackOutcome> {
        let action = snapshot.arms_action?;
        if self.is_unarmed() && matches!(action, ArmsAction::Fire | ArmsAction::Reload) {
            return None;
        }
        Some(Self::apply_snapshot_arms_action_or_fallback(
            arms,
            action,
            snapshot.active_reload_duration_secs,
        ))
    }

    /// Dispatches `snapshot.arms_action` (with `snapshot.active_reload_duration_secs`) into
    /// `layer` via `#1495`'s graceful missing-clip fallback helpers, suppressing unarmed
    /// `Fire`/`Reload` actions (`UNVERIFIED` host fallback).
    pub fn dispatch_snapshot_arms_layer_or_fallback(
        &self,
        snapshot: &Snapshot,
        layer: &mut crate::anim::arms::ArmsLayer,
    ) -> Option<crate::anim::arms::ArmsActionFallbackOutcome> {
        let action = snapshot.arms_action?;
        if self.is_unarmed() && matches!(action, ArmsAction::Fire | ArmsAction::Reload) {
            return None;
        }
        Some(Self::apply_snapshot_arms_layer_action_or_fallback(
            layer,
            action,
            snapshot.active_reload_duration_secs,
        ))
    }

    pub(super) fn sync_active_slot_ammo(&mut self, in_clip: Option<i32>, total_ammo: Option<i32>) {
        if let (Some(loadout), Some(cur)) = (self.loadout.as_mut(), in_clip)
            && let Some(slot) = loadout.active_slot_mut()
        {
            slot.gun.sync_ammo(cur, total_ammo);
            if let Some(total) = total_ammo {
                let fi = family_index(slot.weapon_type);
                let reserve = total.saturating_sub(cur).clamp(0, self.ammo_caps[fi]);
                self.ammo_reserves[fi] = reserve;
            }
        }
    }

    /// Synchronizes all loadout slots (and active `self.gun` / `pending_gun_swap`) matching `family` with the
    /// updated host reserve ammo pool in `self.ammo_reserves`.
    pub(super) fn apply_ammo_reserve_to_loadout(&mut self, family: WeaponFamily) {
        let reserve = self.ammo_reserves[family_index(family)].max(0);
        let mut active_updated = None;
        if let Some(loadout) = self.loadout.as_mut() {
            let active_idx = loadout.active_index();
            for (idx, slot) in loadout.slots.iter_mut().enumerate() {
                if slot.weapon_type != family {
                    continue;
                }
                let in_clip = slot.gun.ammo().map(|a| a.in_clip).unwrap_or(0);
                let total = in_clip.saturating_add(reserve);
                slot.gun.sync_ammo(in_clip, Some(total));
                if idx == active_idx {
                    active_updated = Some((in_clip, total, slot.gun.clone()));
                }
            }
        }
        if let Some((in_clip, total, gun_clone)) = active_updated {
            self.gun.sync_ammo(in_clip, Some(total));
            self.pending_gun_swap = Some(gun_clone);
            if let Some(hud) = self.last_hud.as_mut() {
                hud.ammo_total = Some(total);
            }
        }
    }

    /// Activates the currently selected weapon slot after a chest weapon pickup, vendor purchase, or weapon sale.
    pub(super) fn sync_loadout_mutation(&mut self, frame_arms_action: &mut Option<ArmsAction>) {
        self.loadout_revision = self.loadout_revision.saturating_add(1);
        self.weapon_feel.kick_equip();
        self.viewmodel_sway.reset();
        self.crosshair_bloom = 0.0;
        if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
            let fam = slot.weapon_type;
            let reserve = self.ammo_reserves[family_index(fam)].max(0);
            let mut updated_gun = slot.gun.clone();
            if let Some(ammo) = updated_gun.ammo() {
                let total = ammo.in_clip.saturating_add(reserve);
                updated_gun.sync_ammo(ammo.in_clip, Some(total));
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.ammo_in_clip = Some(ammo.in_clip);
                    hud.ammo_clip_size = Some(ammo.clip_size);
                    hud.ammo_total = Some(total);
                }
            }
            self.gun = updated_gun.clone();
            self.pending_gun_swap = Some(updated_gun);
            self.sync_ads_weapon_optic();
            self.sync_active_weapon_skill_modifiers();
            self.recompute_equipped_gear_stats(true);
            self.projectile_pattern_index = 0;
            *frame_arms_action = Some(ArmsAction::Equip);
        }
    }

    /// Applies a collected 3D ground loot pickup onto player wallet, reserve ammo, HP, or Maya's 4-slot loadout.
    pub(super) fn apply_collected_pickup(
        &mut self,
        collected: crate::loot::CollectedPickup,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        match collected.kind {
            LootPickupKind::Eridium { amount } => {
                let prev_eridium = self.player_eridium;
                self.player_eridium = self
                    .player_eridium
                    .saturating_add(amount)
                    .min(crate::loot::MAX_PLAYER_ERIDIUM);
                let gained = self.player_eridium.saturating_sub(prev_eridium);
                if gained > 0 {
                    let _ = self.push_live_hud_toast_eridium(gained);
                }
                if self.echo {
                    println!("loot: picked up {amount} Eridium (wallet: {})", self.player_eridium);
                }
            }
            LootPickupKind::Grenade { amount } => {
                self.grenade_count = self
                    .grenade_count
                    .saturating_add(amount.max(1))
                    .min(self.grenade_max);
                if self.echo {
                    println!(
                        "loot: picked up {amount} Grenade(s) ({}/{})",
                        self.grenade_count, self.grenade_max
                    );
                }
            }
            LootPickupKind::Cash { amount } => {
                if matches!(
                    collected.flavor,
                    Some(StaticPickupFlavor::EridiumBar | StaticPickupFlavor::EridiumContainer)
                ) {
                    let prev_eridium = self.player_eridium;
                    self.player_eridium = self
                        .player_eridium
                        .saturating_add(amount)
                        .min(crate::loot::MAX_PLAYER_ERIDIUM);
                    let gained = self.player_eridium.saturating_sub(prev_eridium);
                    if gained > 0 {
                        let _ = self.push_live_hud_toast_eridium(gained);
                    }
                } else {
                    let next = ow_mission::vendors::capped_currency_amount(
                        0,
                        (self.player_money as i32).saturating_add(amount as i32),
                    );
                    self.player_money = u32::try_from(next.max(0)).unwrap_or(self.player_money);
                    if self.echo {
                        println!("loot: picked up ${amount} Cash (wallet: ${})", self.player_money);
                    }
                }
            }
            LootPickupKind::Ammo { family, amount } => {
                if collected.flavor == Some(StaticPickupFlavor::GrenadePickup) {
                    self.grenade_count = self
                        .grenade_count
                        .saturating_add(u32::try_from(amount.max(1)).unwrap_or(1))
                        .min(self.grenade_max);
                } else {
                    let fi = family_index(family);
                    self.ammo_reserves[fi] = self.ammo_reserves[fi].saturating_add(amount).min(self.ammo_caps[fi]);
                    self.apply_ammo_reserve_to_loadout(family);
                    if self.echo {
                        println!(
                            "loot: picked up {amount} {} Ammo (reserve: {}/{})",
                            family.label(),
                            self.ammo_reserves[fi],
                            self.ammo_caps[fi]
                        );
                    }
                }
            }
            LootPickupKind::Health { amount } => {
                if amount.is_finite() && amount > 0.0 {
                    let before = self.host_health;
                    self.host_health = (self.host_health + amount).min(self.host_max_health);
                    let gained = (self.host_health - before).max(0.0);
                    self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.health = Some(self.host_health);
                        hud.max_health = Some(self.host_max_health);
                    }
                    if self.echo {
                        println!(
                            "loot: picked up Health Vial (+{} HP -> {}/{})",
                            amount.round() as i32,
                            self.host_health.round() as i32,
                            self.host_max_health.round() as i32
                        );
                    }
                }
            }
            LootPickupKind::Weapon { slot } => {
                let title = slot.formatted_title();
                let rarity = slot.rarity_name.clone();
                match self.inventory.add_weapon(*slot, &mut self.loadout) {
                    Ok(InventoryAddResult::Equipped { .. }) => {
                        self.sync_loadout_mutation(frame_arms_action);
                        if self.echo {
                            println!("loot: equipped [{rarity}] {title}");
                        }
                    }
                    Ok(InventoryAddResult::Backpack { .. }) => {
                        self.inventory.set_toast(format!("ADDED TO BACKPACK: {title}"), false);
                        if self.echo {
                            println!(
                                "loot: added [{rarity}] {title} to backpack ({}/{})",
                                self.inventory.used(),
                                self.inventory.capacity()
                            );
                        }
                    }
                    Err(slot) => {
                        // Defensive fallback if backpack became full before collection completed.
                        let [fwd, _, _] = rotator_axes(self.mover.view);
                        self.loot
                            .spawn_dropped_weapon(slot, self.mover.eye(), fwd, &self.world);
                        let _ = self.emit_backpack_full_denied(Some(&title));
                    }
                }
            }
            LootPickupKind::Gear { item } => {
                let title = item.title.clone();
                let rarity = item.rarity_name.clone();
                match self.inventory.add_gear_to_backpack(*item) {
                    Ok(_) => {
                        self.inventory.set_toast(format!("ADDED TO BACKPACK: {title}"), false);
                        if self.echo {
                            println!(
                                "loot: added [{rarity}] {title} to backpack ({}/{})",
                                self.inventory.used(),
                                self.inventory.capacity()
                            );
                        }
                    }
                    Err(item) => {
                        let [fwd, _, _] = rotator_axes(self.mover.view);
                        self.loot
                            .spawn_dropped_gear(item, self.mover.eye(), fwd, &self.world);
                        let _ = self.emit_backpack_full_denied(Some(&title));
                    }
                }
            }
        }
    }

    /// Effective ADS spread multiplier combining [`AdsState::spread_multiplier`] with the active
    /// sight part's live-confirmed [`ads_spread_modifier`] (lane WFG-INT / WF1; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host blend curve).
    pub fn effective_ads_spread_multiplier(&self) -> f32 {
        let base = self.ads_state.spread_multiplier();
        let sight_mod = ads_spread_modifier(self.active_weapon_sight_part());
        let blend = self.ads_state.smooth_blend();
        let sight_scale = if sight_mod.is_finite() {
            (1.0 + sight_mod * blend).clamp(0.25, 1.0)
        } else {
            1.0
        };
        (base * sight_scale).clamp(0.10, 1.0)
    }

    /// Effective weapon spread in degrees after Hyperion reverse recoil and sight-part ADS spread
    /// reduction (lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn effective_weapon_spread_degrees(&self) -> f64 {
        self.gun.effective_spread_degrees() * f64::from(self.effective_ads_spread_multiplier())
    }

    /// First-person foreground weapon/arms FOV in degrees for the currently equipped weapon family
    /// (`foreground_fov_deg_for_family`; lane WFG-INT / WF1; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn active_viewmodel_fov_deg(&self) -> f32 {
        foreground_fov_deg_for_family(self.active_weapon_family())
    }

    /// Computes the active Wwise zone music track (`Menumap`, `Combat`, or `Sanctuary`; lane WFG-INT / WF3;
    /// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn compute_zone_music_track(&self) -> ZoneMusicTrack {
        if is_front_end_menu_map(&self.map_label) || self.front_end_menu.open {
            ZoneMusicTrack::Menumap
        } else if self
            .sanctuary_range
            .combatants()
            .iter()
            .any(|c| c.alive && c.hostile)
            || self
                .early_campaign
                .as_ref()
                .is_some_and(|ec| ec.has_live_hostile_within(self.mover.location, 2_200.0))
        {
            ZoneMusicTrack::Combat
        } else {
            let track = crate::audio::zone_music_track_for_map(&self.map_label);
            if track == ZoneMusicTrack::None {
                ZoneMusicTrack::Sanctuary
            } else {
                track
            }
        }
    }

    /// Builds a native `UI_HUD.HUD` ground-loot comparison card (`p1.outerequip.equipcard`) for an
    /// aimed ground pickup, comparing its stats against the active equipped weapon or matching gear
    /// slot (lane WFG-INT / WF5; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn build_ground_loot_card(&self, pickup: &crate::loot::LootPickup) -> Option<HudGroundLootCardView> {
        let cmp_higher = |cand: f64, eq: Option<f64>| -> HudLootCompareArrow {
            let Some(eq_v) = eq.filter(|v| v.is_finite()) else {
                return HudLootCompareArrow::None;
            };
            if !cand.is_finite() {
                return HudLootCompareArrow::None;
            }
            if (cand - eq_v).abs() <= 1e-3 {
                HudLootCompareArrow::Equal
            } else if cand > eq_v {
                HudLootCompareArrow::Better
            } else {
                HudLootCompareArrow::Worse
            }
        };
        let cmp_lower = |cand: f64, eq: Option<f64>| -> HudLootCompareArrow {
            let Some(eq_v) = eq.filter(|v| v.is_finite()) else {
                return HudLootCompareArrow::None;
            };
            if !cand.is_finite() {
                return HudLootCompareArrow::None;
            }
            if (cand - eq_v).abs() <= 1e-3 {
                HudLootCompareArrow::Equal
            } else if cand < eq_v {
                HudLootCompareArrow::Better
            } else {
                HudLootCompareArrow::Worse
            }
        };

        match &pickup.kind {
            LootPickupKind::Weapon { slot } => {
                let eq_stats = self
                    .loadout
                    .as_ref()
                    .and_then(PlayLoadout::active_slot)
                    .map(|s| &s.stats);
                let s = &slot.stats;
                let safe_pellets = s
                    .projectiles
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(1.0)
                    .round()
                    .clamp(1.0, 999.0);
                let pellets = safe_pellets as u32;
                let safe_dmg = if s.damage.is_finite() && s.damage >= 0.0 {
                    s.damage.min(1.0e9)
                } else {
                    0.0
                };
                let total_dmg = safe_dmg * f64::from(pellets);
                let eq_total_dmg = eq_stats.and_then(|e| {
                    if !e.damage.is_finite() || e.damage < 0.0 {
                        return None;
                    }
                    let ep = e
                        .projectiles
                        .filter(|v| v.is_finite() && *v > 0.0)
                        .unwrap_or(1.0)
                        .round()
                        .clamp(1.0, 999.0);
                    let prod = e.damage * ep;
                    prod.is_finite().then_some(prod)
                });
                let dmg_str = if pellets > 1 {
                    format!("{}x{}", safe_dmg.round() as u32, pellets)
                } else {
                    format!("{}", safe_dmg.round() as u32)
                };
                let accuracy = if s.spread_degrees.is_finite() {
                    (100.0 - s.spread_degrees * 8.0).clamp(10.0, 99.9)
                } else {
                    10.0
                };
                let eq_accuracy = eq_stats
                    .filter(|e| e.spread_degrees.is_finite())
                    .map(|e| (100.0 - e.spread_degrees * 8.0).clamp(10.0, 99.9));
                let fire_rate = if s.fire_interval.is_finite() && s.fire_interval > 1e-4 {
                    1.0 / s.fire_interval
                } else {
                    0.0
                };
                let eq_fire_rate = eq_stats
                    .filter(|e| e.fire_interval.is_finite() && e.fire_interval > 1e-4)
                    .map(|e| 1.0 / e.fire_interval);
                let reload_s = s
                    .reload_time
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(2.0);
                let eq_reload_s = eq_stats
                    .and_then(|e| e.reload_time)
                    .filter(|v| v.is_finite() && *v >= 0.0);
                let mag = s.clip_size.unwrap_or(0).max(0) as f64;
                let eq_mag = eq_stats.and_then(|e| e.clip_size).map(|m| m.max(0) as f64);

                let stat_rows = vec![
                    HudGroundLootStatRow::new("Damage", dmg_str, cmp_higher(total_dmg, eq_total_dmg)),
                    HudGroundLootStatRow::new(
                        "Accuracy",
                        ow_core::fmt::fmt_f(accuracy, 1),
                        cmp_higher(accuracy, eq_accuracy),
                    ),
                    HudGroundLootStatRow::new(
                        "Fire Rate",
                        ow_core::fmt::fmt_f(fire_rate, 1),
                        cmp_higher(fire_rate, eq_fire_rate),
                    ),
                    HudGroundLootStatRow::new(
                        "Reload Speed",
                        ow_core::fmt::fmt_f(reload_s, 1),
                        cmp_lower(reload_s, eq_reload_s),
                    ),
                    HudGroundLootStatRow::new(
                        "Magazine Size",
                        format!("{}", mag as u32),
                        cmp_higher(mag, eq_mag),
                    ),
                ];
                let element_label = match s.firing_profile.element {
                    DamageElement::Normal => None,
                    other => Some(other.label().to_string()),
                };
                let value_credits = slot
                    .level
                    .max(1)
                    .saturating_mul(45)
                    .saturating_add((total_dmg.round().clamp(0.0, f64::from(u32::MAX)) as u32).saturating_mul(2));
                Some(HudGroundLootCardView {
                    title: slot.formatted_title(),
                    rarity_name: slot.rarity_name.clone(),
                    rarity_color_rgb: slot.rarity_color,
                    manufacturer: slot.manufacturer.clone(),
                    item_kind_label: slot.weapon_type.label().to_string(),
                    level_req: slot.level,
                    value_credits,
                    stat_rows,
                    element_label,
                    action_prompt: Some(self.ground_loot_prompt_for_pickup(pickup)),
                })
            }
            LootPickupKind::Gear { item } => {
                let eq_gear = self.inventory.equipped_gear[item.slot.index()].as_ref();
                let stat_rows: Vec<HudGroundLootStatRow> = item
                    .stats
                    .iter()
                    .take(crate::hud_movie::MAX_GROUND_LOOT_STAT_ROWS)
                    .map(|row| {
                        let eq_val = eq_gear.and_then(|eq| {
                            eq.stats
                                .iter()
                                .find(|er| er.key == row.key || er.label.eq_ignore_ascii_case(&row.label))
                                .map(|er| f64::from(er.value))
                        });
                        let arrow = match row.higher_is_better {
                            Some(true) => cmp_higher(f64::from(row.value), eq_val),
                            Some(false) => cmp_lower(f64::from(row.value), eq_val),
                            None => HudLootCompareArrow::None,
                        };
                        HudGroundLootStatRow::new(row.label.clone(), row.display.clone(), arrow)
                    })
                    .collect();
                Some(HudGroundLootCardView {
                    title: item.title.clone(),
                    rarity_name: item.rarity_name.clone(),
                    rarity_color_rgb: item.rarity_color,
                    manufacturer: item.manufacturer.clone(),
                    item_kind_label: item.slot.label().to_string(),
                    level_req: item.level,
                    value_credits: item.monetary_value.max(0) as u32,
                    stat_rows,
                    element_label: item.element.clone(),
                    action_prompt: Some(self.ground_loot_prompt_for_pickup(pickup)),
                })
            }
            LootPickupKind::Cash { .. }
            | LootPickupKind::Ammo { .. }
            | LootPickupKind::Health { .. }
            | LootPickupKind::Grenade { .. }
            | LootPickupKind::Eridium { .. } => None,
        }
    }

    /// Triggers hit-stagger animation clips on live `SanctuaryRangeCombatState` enemies for any new
    /// direct projectile/weapon hits recorded since `prev_log_len` (lane WFG-INT / WF6; **UNVERIFIED**).
    pub(super) fn stagger_range_combatants_from_damage_log(&mut self, prev_log_len: usize) {
        if self.projectile_damage_log.len() <= prev_log_len
            || self.sanctuary_range.combatants().is_empty()
        {
            return;
        }
        let staggers: Vec<(String, f32)> = self.projectile_damage_log[prev_log_len..]
            .iter()
            .filter(|ev| !ev.killed && ev.kind == ProjectileDamageKind::Direct)
            .map(|ev| (ev.target_name.clone(), if ev.is_crit { 0.45 } else { 0.25 }))
            .collect();
        for (target_name, dur) in staggers {
            let _ = self.sanctuary_range.notify_enemy_hit_stagger(&target_name, dur);
        }
    }

    pub(super) fn kick_crosshair_bloom(&mut self, family: WeaponFamily) {
        let base_kick = match family {
            WeaponFamily::Shotgun | WeaponFamily::Launcher => 0.85,
            WeaponFamily::SniperRifle => 0.70,
            WeaponFamily::Pistol | WeaponFamily::AssaultRifle => 0.45,
            WeaponFamily::Smg => 0.30,
        };
        let kick = base_kick
            * self.ads_state.recoil_multiplier()
            * self.effective_ads_spread_multiplier();
        self.crosshair_bloom = (self.crosshair_bloom + kick).clamp(0.0, 1.0);
    }

    pub(super) fn build_loadout_hud(&self) -> Option<LoadoutHudView> {
        let loadout = self.loadout.as_ref()?;
        let slot = loadout.active_slot()?;
        let (ammo_in_clip, ammo_clip_size, ammo_total, reloading) = if let Some(hud) = self.last_hud.as_ref()
            && (hud.ammo_in_clip.is_some() || hud.ammo_clip_size.is_some())
        {
            (hud.ammo_in_clip, hud.ammo_clip_size, hud.ammo_total, hud.reloading)
        } else {
            let ammo = self.gun.ammo().or_else(|| slot.gun.ammo());
            (
                ammo.map(|a| a.in_clip),
                ammo.map(|a| a.clip_size),
                ammo.and_then(|a| a.total_ammo),
                self.gun.is_reloading() || slot.gun.is_reloading(),
            )
        };
        let ammo_reserve = ammo_total
            .map(|total| (total - ammo_in_clip.unwrap_or(0)).max(0))
            .or_else(|| {
                if !self.loot.is_empty() || !self.vendors.is_empty() {
                    Some(self.ammo_reserves[family_index(slot.weapon_type)])
                } else {
                    None
                }
            });
        let (phaselock_label, phaselock) =
            if self.front_end_menu.selected_class == VaultHunterClass::Siren {
                (self.phaselock_play.hud_label(), self.phaselock_play.to_hud_state())
            } else {
                let skill_name = self
                    .front_end_menu
                    .selected_class
                    .action_skill_name()
                    .to_ascii_uppercase();
                let mut hud = crate::sim::PhaselockHudState::default();
                let cd_max = self.skill_runtime.profile().base_action_cooldown_sec;
                hud.cooldown_max = Some(cd_max);
                let label = match self.skill_runtime.phase() {
                    SkillEffectsActionSkillPhase::Active => {
                        hud.state_name = Some("Active".to_string());
                        hud.duration_seconds = Some(self.skill_runtime.active_remaining_sec());
                        format!("{skill_name} ACTIVE")
                    }
                    SkillEffectsActionSkillPhase::Cooldown => {
                        let rem = self.skill_runtime.cooldown_remaining_sec();
                        hud.state_name = Some("Cooldown".to_string());
                        hud.on_cooldown = true;
                        hud.cooldown_remaining = Some(rem);
                        let rem_secs = (rem + 0.99).max(1.0) as u32;
                        format!("{skill_name} ({rem_secs}S)")
                    }
                    _ => {
                        hud.state_name = Some("Ready".to_string());
                        hud.cooldown_remaining = Some(0.0);
                        format!("{skill_name} READY")
                    }
                };
                (label, hud)
            };
        Some(LoadoutHudView {
            slot_index: loadout.active_index(),
            slot_count: loadout.len(),
            title: slot.formatted_title(),
            manufacturer: slot.manufacturer.clone(),
            weapon_type: slot.weapon_type.label().to_string(),
            weapon_family: slot.weapon_type,
            rarity_name: slot.rarity_name.clone(),
            rarity_color: slot.rarity_color,
            ammo_in_clip,
            ammo_clip_size,
            ammo_reserve,
            reloading,
            crosshair_bloom: self.crosshair_bloom,
            phaselock_label,
            phaselock,
        })
    }

    pub(super) fn current_phaselock_orb(&self) -> Option<PhaselockOrb> {
        if self.loadout.is_none() || !self.phaselock_play.is_active() {
            return None;
        }
        let pos = self.phaselock_play.orb_position?;
        let mut orb = PhaselockOrb::new(pos, 34.0, self.phaselock_play.duration)?;
        orb.remaining = self.phaselock_play.active_remaining;
        Some(orb)
    }

    pub(super) fn trigger_host_phaselock(&mut self, step: u64) -> PhaselockCastResult {
        let eye = self.mover.eye();
        let axes = rotator_axes(self.mover.view);
        const RAY_SHAPE: Shape = Shape::Cylinder { radius: 0.0, half_height: 0.0 };
        let mut candidate_snap_indices: Vec<usize> = Vec::new();
        let mut candidates: Vec<PhaselockTargetCandidate> = Vec::new();
        if let Some(snaps) = self.last_pawn_snapshots.as_ref() {
            for (snap_idx, s) in snaps.iter().enumerate() {
                // Strictly hostile enemy pawns ONLY: alive (including EnemyClip live clips), visible,
                // never dead/downed, friendly NPCs, or loot markers.
                if s.role != PawnRole::Enemy
                    || s.pose_state.is_dead()
                    || matches!(s.pose_state, PawnPoseState::Downed)
                    || !s.visible.unwrap_or(true)
                    || world_sync::is_friendly_npc_hint(&s.actor.path, s.actor.archetype.as_deref())
                {
                    continue;
                }
                let loc = s.actor.location;
                if !loc.iter().all(|c| c.is_finite()) {
                    continue;
                }
                // Host stand-in chest aim point (+32 uu above pawn centre; NATIVE_PHASELOCK_TARGETING.md §3, UNVERIFIED).
                let chest_off = crate::loadout::PHASELOCK_CHEST_AIM_Z_OFFSET_UU;
                let target_pt = [
                    f64::from(loc[0]),
                    f64::from(loc[1]),
                    f64::from(loc[2]) + f64::from(chest_off),
                ];
                let trace = self.world.trace(&RAY_SHAPE, eye, target_pt);
                let los = !trace.blocked() && !trace.start_solid;
                candidates.push(
                    PhaselockTargetCandidate::enemy(loc, 42.0, true, los).with_aim_z_offset(chest_off),
                );
                candidate_snap_indices.push(snap_idx);
            }
        }
        let eye_f = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let vfov = vertical_fov_deg_for(self.fov_deg);
        let result = self
            .phaselock_play
            .try_cast_with_view(eye_f, axes, vfov, None, &candidates);
        let mut locked_path: Option<(String, [f32; 3])> = None;
        if let PhaselockCastResult::LockedEnemy { target_index, orb_position } = result
            && let Some(&snap_idx) = candidate_snap_indices.get(target_index)
            && let Some(snaps) = self.last_pawn_snapshots.as_mut()
            && let Some(snap) = snaps.get_mut(snap_idx)
        {
            self.locked_phaselock_enemy = Some((snap.actor.path.clone(), snap.actor.location[2]));
            let world_id = parse_world_enemy_target_id(&snap.actor.path)
                .map(|id| (id as u32) & !SKILL_RANGE_TARGET_ID_BIT)
                .unwrap_or(0);
            let initial_elapsed = 0.0_f32;
            self.phaselock_lift_anchor = Some((
                world_id,
                snap.actor.location,
                initial_elapsed,
                self.phaselock_play.duration.max(0.5),
            ));
            self.sweet_release_triggered = false;
            locked_path = Some((snap.actor.path.clone(), orb_position));
            if self.gameplay.is_none() {
                snap.actor.location[2] = orb_position[2];
            }
        }
        if let Some((path, orb_position)) = locked_path {
            self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                center: orb_position,
                radius_uu: 38.0,
            });
            if self.live_skill_mods.converge_rank > 0 {
                let pull_radius = crate::skill_effects::CONVERGE_DATA_PULL_RADIUS_UU.min(720.0);
                let pulled: Vec<[f32; 3]> = self
                    .last_pawn_snapshots
                    .as_ref()
                    .map(|snaps| {
                        snaps
                            .iter()
                            .filter(|s| {
                                s.role == PawnRole::Enemy
                                    && !s.pose_state.is_dead()
                                    && s.actor.path != path
                                    && s.actor.location.iter().all(|c| c.is_finite())
                            })
                            .map(|s| s.actor.location)
                            .filter(|loc| {
                                let dx = loc[0] - orb_position[0];
                                let dy = loc[1] - orb_position[1];
                                let dz = loc[2] - orb_position[2];
                                (dx * dx + dy * dy + dz * dz) <= pull_radius * pull_radius
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                    center: orb_position,
                    pull_radius_uu: pull_radius,
                    pulled_positions: pulled,
                });
            }
            self.sync_active_weapon_skill_modifiers();
            self.trigger_phaselock_elemental_burst(step, &path, orb_position);
        } else if matches!(result, PhaselockCastResult::NoTarget) {
            let fwd = [axes[0][0] as f32, axes[0][1] as f32, axes[0][2] as f32];
            let fizzle_pos = [
                eye_f[0] + fwd[0] * 56.0,
                eye_f[1] + fwd[1] * 56.0,
                eye_f[2] + fwd[2] * 56.0 - 8.0,
            ];
            self.pending_maya_vfx.push(MayaVfxEvent::PhaselockMiss {
                position: fizzle_pos,
                forward: fwd,
            });
        }
        result
    }

    /// Drains Wave 2 [`MayaCombatEvent`]s from `self.skill_runtime.drain_maya_events()` (plus newly
    /// spawned Cloud Kill zones) and dispatches Maya's 3-tree capstone 3D VFX (`spawn_phaselock_cast_fx`,
    /// `spawn_converge_pull`, `spawn_helios_flare`, `spawn_cloud_kill`, `spawn_ruin_burst`,
    /// `spawn_sweet_release_orbs`) and sustain effects into live combat (lane W3-INTEGRATION-HOST;
    /// **UNVERIFIED** host stand-in).
    pub(super) fn drain_and_apply_maya_combat_events(
        &mut self,
        skill_enemies: &[(u32, [f32; 3], bool)],
    ) {
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32 + 40.0,
        ];
        let resolve_target_pos = |target_id: u32, fallback_orb: Option<[f32; 3]>| -> [f32; 3] {
            skill_enemies
                .iter()
                .find(|&&(id, _, _)| id == target_id)
                .map(|&(_, pos, _)| pos)
                .or(fallback_orb)
                .unwrap_or(player_pos)
        };
        let fallback_orb = self.phaselock_play.orb_position;
        for ev in self.skill_runtime.drain_maya_events() {
            match ev {
                MayaCombatEvent::SubSequenceRelock { new_target_id, .. } => {
                    let center = resolve_target_pos(new_target_id, fallback_orb);
                    self.pending_maya_vfx.push(MayaVfxEvent::PhaselockCast {
                        center,
                        radius_uu: 38.0,
                    });
                }
                MayaCombatEvent::ConvergeSingularity { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(60.0, 900.0);
                    let pulled: Vec<[f32; 3]> = skill_enemies
                        .iter()
                        .filter(|&&(id, _, alive)| id != target_id && alive)
                        .map(|&(_, pos, _)| pos)
                        .filter(|p| {
                            let dx = p[0] - center[0];
                            let dy = p[1] - center[1];
                            let dz = p[2] - center[2];
                            (dx * dx + dy * dy + dz * dz) <= r * r
                        })
                        .collect();
                    self.pending_maya_vfx.push(MayaVfxEvent::ConvergePull {
                        center,
                        pull_radius_uu: r,
                        pulled_positions: pulled,
                    });
                }
                MayaCombatEvent::HeliosFireNova { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(48.0, 900.0);
                    self.pending_elemental_bursts
                        .push((center, VfxElement::Fire, r.min(260.0)));
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center,
                        radius_uu: r,
                    });
                }
                MayaCombatEvent::RuinElementalCombo { target_id, payload } => {
                    let center = resolve_target_pos(target_id, fallback_orb);
                    let r = payload.radius_uu.clamp(48.0, 900.0);
                    self.pending_elemental_bursts
                        .push((center, VfxElement::Slag, r.min(260.0)));
                    self.pending_maya_vfx.push(MayaVfxEvent::RuinBurst {
                        center,
                        radius_uu: r,
                    });
                }
                MayaCombatEvent::SweetReleaseOrbs { payload } => {
                    let origin = fallback_orb.unwrap_or([
                        player_pos[0] + 120.0,
                        player_pos[1],
                        player_pos[2] + 32.0,
                    ]);
                    self.pending_maya_vfx.push(MayaVfxEvent::SweetReleaseOrbs {
                        origin,
                        target: player_pos,
                        orb_count: usize::from(payload.orb_count.max(1)),
                    });
                }
                MayaCombatEvent::ScornOrbLaunched { origin, forward, .. } => {
                    self.pending_maya_vfx
                        .push(MayaVfxEvent::PhaselockMiss { position: origin, forward });
                }
                MayaCombatEvent::BackdraftShieldNova { origin, payload } => {
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center: origin,
                        radius_uu: payload.radius_uu.clamp(48.0, 600.0),
                    });
                }
                MayaCombatEvent::BlightPhoenixAoE { origin, payload } => {
                    self.pending_maya_vfx.push(MayaVfxEvent::HeliosFlare {
                        center: origin,
                        radius_uu: payload.radius_uu.clamp(48.0, 400.0),
                    });
                }
                MayaCombatEvent::LifeTapHeal { amount } => {
                    if amount.is_finite() && amount > 0.0 {
                        self.heal_host_player(amount);
                    }
                }
                MayaCombatEvent::InertiaShieldRegen { amount } => {
                    if amount.is_finite() && amount > 0.0 && self.host_max_shield > 0.0 {
                        self.host_shield = (self.host_shield + amount).min(self.host_max_shield);
                    }
                }
                _ => {}
            }
        }
        if let Some(zone) = self.skill_runtime.active_cloud_kill_zone() {
            let is_new = self.last_cloud_kill_center.is_none_or(|prev| {
                (prev[0] - zone.origin[0]).abs() > 1.0
                    || (prev[1] - zone.origin[1]).abs() > 1.0
                    || (prev[2] - zone.origin[2]).abs() > 1.0
            });
            if is_new {
                self.last_cloud_kill_center = Some(zone.origin);
                self.pending_maya_vfx.push(MayaVfxEvent::CloudKill {
                    center: zone.origin,
                    radius_uu: zone.radius_uu,
                    duration_sec: zone.remaining_sec.max(0.5),
                });
            }
        } else {
            self.last_cloud_kill_center = None;
        }
    }

    /// Keeps a host-lifted enemy suspended at `orb_position[2]` while `phaselock_play` is active, and restores its
    /// ground height when Phaselock finishes (only when `GameplayWorld` did not already lift the pawn itself).
    pub(super) fn sync_host_phaselock_lift(&mut self, vm_lifted: bool) {
        if self.phaselock_play.is_active() {
            if let Some((locked_path, _)) = self.locked_phaselock_enemy.as_ref() {
                self.sanctuary_range.set_phaselocked(locked_path, true);
            }
            if !vm_lifted
                && let (Some((locked_path, _)), Some(orb_pos)) =
                    (&self.locked_phaselock_enemy, self.phaselock_play.orb_position)
                && let Some(snaps) = self.last_pawn_snapshots.as_mut()
                && let Some(snap) = snaps.iter_mut().find(|s| s.actor.path == *locked_path)
            {
                snap.actor.location[2] = orb_pos[2];
            }
        } else {
            self.sweet_release_triggered = false;
            if let Some((locked_path, orig_z)) = self.locked_phaselock_enemy.take() {
                self.sanctuary_range.set_phaselocked(&locked_path, false);
                if self.gameplay.is_none()
                    && let Some(snaps) = self.last_pawn_snapshots.as_mut()
                    && let Some(snap) = snaps.iter_mut().find(|s| s.actor.path == locked_path)
                {
                    snap.actor.location[2] = orig_z;
                }
            }
        }
    }

    /// Current down-state constraints active on this play simulation.
    pub fn down_constraints(&self) -> DownConstraints {
        self.down_constraints
    }

    /// One step's trigger: the script segment's, else the player's, held or latched since the last step (never while
    /// the fly camera is on). The latch is used up by the step either way.
    pub(super) fn trigger(&mut self, segment: Option<usize>) -> bool {
        let latched = std::mem::take(&mut self.fire_latched);
        match (&self.script, segment) {
            (Some(cursor), Some(s)) => cursor.script().get(s).is_some_and(|s| s.fire),
            (Some(_), None) => false,
            (None, _) => (self.fire || latched) && self.fly.is_none(),
        }
    }

    /// One step's one-shot gameplay actions (`interact`, `reload`, `phaselock`, `slot_select`): the script segment's
    /// first tick, else the player's latched presses (never while the fly camera is on).
    pub(super) fn step_actions(&mut self, segment: Option<usize>) -> (SegmentActions, i32) {
        let player = SegmentActions {
            interact: std::mem::take(&mut self.interact_latched),
            reload: std::mem::take(&mut self.reload_latched),
            phaselock: std::mem::take(&mut self.phaselock_latched),
            slot_select: self.slot_select_latched.take(),
            ..SegmentActions::none()
        };
        let cycle = std::mem::take(&mut self.slot_cycle_latched);
        if self.fly.is_some() {
            return (SegmentActions::none(), 0);
        }
        match (&self.script, segment) {
            (Some(_), Some(seg)) => {
                if self.segment_action_fired != Some(seg) {
                    self.segment_action_fired = Some(seg);
                    (self.script_actions.get(seg).copied().unwrap_or_default(), 0)
                } else {
                    (SegmentActions::none(), 0)
                }
            }
            (Some(_), None) => (SegmentActions::none(), 0),
            (None, _) => (player, cycle),
        }
    }

    /// The label of brush `brush`'s placement.
    pub(super) fn label(&self, brush: u32) -> String {
        self.world
            .brushes()
            .get(brush as usize)
            .and_then(|b| self.labels.get(b.source as usize))
            .cloned()
            .unwrap_or_else(|| format!("brush {brush}"))
    }

    /// Reports every script segment before `limit` not reported yet, at the steps and digest so far.
    pub(super) fn report_segments_before(&mut self, limit: usize) {
        let Some(cursor) = &self.script else { return };
        let mut stats = self.stats.borrow_mut();
        while self.reported < limit {
            let Some(s) = cursor.script().get(self.reported) else { break };
            let (steps, digest) = (stats.steps, stats.digest);
            stats.segments.push((self.reported, s.name.to_string(), steps, digest));
            self.reported = self.reported.saturating_add(1);
        }
    }

    pub fn mover(&self) -> &Mover {
        &self.mover
    }

    /// The next step's input and, for a script, the segment it comes from: the script's, or the player's (nothing
    /// while the fly camera is on). `None`: the script is done.
    pub(super) fn next_input(&mut self) -> Option<(Option<usize>, MoveInput)> {
        if let Some(cursor) = self.script.as_mut() {
            return cursor.next_input().map(|(segment, input)| (Some(segment), input));
        }
        if self.fly.is_some() {
            return Some((None, MoveInput::default()));
        }
        let (opening_move_locked, opening_look_locked) =
            self.early_campaign.as_ref().map_or((false, false), |ec| {
                (ec.is_opening_movement_locked(), ec.is_opening_look_locked())
            });
        let axis = |plus: bool, minus: bool| f64::from(u8::from(plus)) - f64::from(u8::from(minus));
        let (mut yaw, mut pitch) = std::mem::take(&mut self.turn);
        let mut jump = std::mem::take(&mut self.jump);
        let (forward, right) = if opening_move_locked {
            jump = false;
            (0.0, 0.0)
        } else {
            (
                axis(self.held.forward, self.held.back),
                axis(self.held.right, self.held.left),
            )
        };
        if opening_look_locked {
            yaw = 0;
            pitch = 0;
            self.ads_turn_rem = (0.0, 0.0);
        }
        Some((None, MoveInput::new(forward, right, jump, yaw, pitch)))
    }

    pub(super) fn hear(&mut self, input: &PlayInput) {
        if input.toggle_fly {
            self.stats.borrow_mut().fly_toggles += 1;
            self.fly = match self.fly {
                Some(_) => None,
                None => Some(FlyCamera::at(self.view(1.0).eye, self.view(1.0).rotation)),
            };
        }
        // Gate pawn inputs through active DownConstraints, Respawn cinematic, or open modal overlays (debug FlyCamera bypasses).
        let modal_open = (self.front_end_menu.open
            || self.vendors.is_open()
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.is_in_respawn_cinematic())
            && self.fly.is_none();
        self.interact_held = input.up && !modal_open && self.fly.is_none();
        let mut effective = if modal_open {
            PlayInput::default()
        } else if self.down_constraints_active && self.fly.is_none() {
            self.down_constraints.gate_play_input(*input)
        } else {
            *input
        };
        if self.fly.is_none()
            && self.script.is_none()
            && let Some(ec) = self.early_campaign.as_ref()
        {
            if ec.is_opening_movement_locked() {
                effective.forward = false;
                effective.back = false;
                effective.left = false;
                effective.right = false;
                effective.jump = false;
                effective.fast = false;
            }
            if ec.is_opening_look_locked() {
                effective.yaw = 0;
                effective.pitch = 0;
                self.ads_turn_rem = (0.0, 0.0);
            } else if (effective.yaw != 0 || effective.pitch != 0)
                && crate::ai::is_glacial_story_map(&self.map_label)
            {
                self.mark_glacial_opening_mouse_moved();
            }
        }
        if effective.fast && !self.prev_heard_fast && !modal_open && self.fly.is_none() {
            self.sprint_press_latched = true;
        }
        self.prev_heard_fast = effective.fast;
        self.held = effective;
        self.fire = effective.fire;
        self.fire_latched |= effective.fire;
        if modal_open {
            self.ads_held = false;
            self.sprint_press_latched = false;
        }
        if modal_open {
            self.fire = false;
            self.fire_latched = false;
            self.jump = false;
            self.turn = (0, 0);
            self.ads_turn_rem = (0.0, 0.0);
        }
        match self.fly.as_mut() {
            Some(fly) => {
                fly.yaw = (f64::from(fly.yaw) + f64::from(input.yaw)).rem_euclid(65536.0) as f32;
                fly.pitch = (fly.pitch + input.pitch as f32).clamp(-PITCH_LIMIT, PITCH_LIMIT);
            }
            None if self.script.is_none() => {
                self.jump |= effective.jump;
                let base_fov = if self.fov_deg.is_finite() {
                    self.fov_deg
                } else {
                    PLAY_DEFAULT_FOV_DEG
                };
                let sens = self.ads_state.fov_sensitivity_scale(base_fov);
                let (scaled_yaw, scaled_pitch) = if (sens - 1.0).abs() > 1e-6 {
                    let raw_yaw = self.ads_turn_rem.0 + f64::from(effective.yaw) * sens;
                    let raw_pitch = self.ads_turn_rem.1 + f64::from(effective.pitch) * sens;
                    let int_yaw = raw_yaw.trunc();
                    let int_pitch = raw_pitch.trunc();
                    self.ads_turn_rem = (raw_yaw - int_yaw, raw_pitch - int_pitch);
                    (trunc_i32_f64(int_yaw), trunc_i32_f64(int_pitch))
                } else {
                    self.ads_turn_rem = (0.0, 0.0);
                    (effective.yaw, effective.pitch)
                };
                self.turn = (
                    self.turn.0.saturating_add(scaled_yaw),
                    self.turn.1.saturating_add(scaled_pitch),
                );
            }
            None => {}
        }
    }

    /// Queues one typed Inventory mouse command directly (for host tests without a window).
    pub fn push_inventory_mouse(&mut self, cmd: InventoryMouseCommand) {
        self.pending_inv_mouse.push(cmd);
    }

    /// Applies an [`InventoryActionOutcome`] onto loadout, arms feel, audio cues, and echo log.
    pub(super) fn apply_inventory_outcome(
        &mut self,
        outcome: InventoryActionOutcome,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        if let Some(cue) = outcome.audio_cue {
            frame_world_audio_cues.push(cue);
        }
        if outcome.loadout_changed {
            self.sync_loadout_mutation(frame_arms_action);
        } else if outcome.active_slot_changed {
            self.weapon_feel.kick_equip();
            self.viewmodel_sway.reset();
            self.crosshair_bloom = 0.0;
            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot) {
                self.gun = slot.gun.clone();
                self.pending_gun_swap = Some(slot.gun.clone());
                self.sync_active_weapon_skill_modifiers();
                self.projectile_pattern_index = 0;
            }
            *frame_arms_action = Some(ArmsAction::Equip);
        }
        self.sync_equipped_shield_base_stats(true);
        self.recompute_equipped_gear_stats(true);
        if self.echo
            && let Some(toast) = outcome.toast
        {
            println!("inventory: {toast}");
        }
    }

    pub(super) fn hear_actions(&mut self, mut actions: PlayActions) {
        if self.fly.is_some() || self.script.is_some() {
            return;
        }
        if self.down_constraints_active {
            if !self.down_constraints.allow_fire {
                actions.reload = false;
            }
            if self.down_constraints.phase != DownPhase::Alive {
                actions.interact = false;
                actions.phaselock = false;
            }
        }
        self.interact_latched |= actions.interact;
        self.reload_latched |= actions.reload;
        self.phaselock_latched |= actions.phaselock;
        if let Some(slot) = actions.slot_select {
            self.slot_select_latched = Some(slot);
            self.slot_cycle_latched = 0;
        }
        if actions.slot_cycle != 0 {
            self.slot_cycle_latched = self.slot_cycle_latched.saturating_add(actions.slot_cycle);
        }
        if actions.ui_nav != 0 {
            self.ui_nav_latched = self.ui_nav_latched.saturating_add(actions.ui_nav);
        }
        if actions.ui_nav_x != 0 {
            self.ui_nav_x_latched = self.ui_nav_x_latched.saturating_add(actions.ui_nav_x);
        }
        self.ui_tab_toggle_latched |= actions.ui_tab_toggle;
        self.ui_confirm_latched |= actions.ui_confirm;
        self.ui_cancel_latched |= actions.ui_cancel;
        self.ui_inventory_toggle_latched |= actions.ui_inventory_toggle;
        self.ui_panel_switch_latched |= actions.ui_panel_switch;
        self.ui_compare_latched |= actions.ui_compare;
        if actions.ui_sort != 0 {
            self.ui_sort_latched = self.ui_sort_latched.saturating_add(actions.ui_sort);
        }
        self.ui_drop_latched |= actions.ui_drop;
        self.ui_unequip_latched |= actions.ui_unequip;
        self.ui_inspect_latched |= actions.ui_inspect;
        if actions.ui_zoom != 0 {
            self.ui_zoom_latched = self.ui_zoom_latched.saturating_add(actions.ui_zoom);
        }
        self.ui_mark_fav_latched |= actions.ui_mark_fav;
        self.ui_mark_junk_latched |= actions.ui_mark_junk;
        if let Some(tab) = actions.ui_status_tab_hotkey {
            self.ui_status_tab_hotkey_latched = Some(tab);
        }
        if actions.ui_status_tab_cycle != 0 {
            self.ui_status_tab_cycle_latched = self
                .ui_status_tab_cycle_latched
                .saturating_add(actions.ui_status_tab_cycle);
        }
        self.ui_skill_confirm_latched |= actions.ui_skill_confirm;
        self.ui_skill_overview_latched |= actions.ui_skill_overview;
        let standing_alive = self.host_down.phase() == DownPhase::Alive
            && (!self.down_constraints_active || self.down_constraints.phase == DownPhase::Alive);
        if standing_alive {
            self.grenade_throw_latched |= actions.grenade_throw;
            self.melee_latched |= actions.melee;
        }
        if let Some(ads) = actions.ads_held
            && self.script_ads_override.is_none()
        {
            let can_ads = !self.is_unarmed()
                && (!self.down_constraints_active || self.down_constraints.allow_fire);
            self.ads_held = can_ads && ads;
        }
    }

    /// The view at `alpha` (0: the step before the last, 1: the last) of the way between the last two steps.
    pub(super) fn view(&self, alpha: f64) -> ViewPose {
        if let Some(fly) = &self.fly {
            return ViewPose { eye: fly.position, rotation: fly.rotation(), fly: true };
        }
        let eye = self.mover.eye();
        let a = alpha.clamp(0.0, 1.0);
        let lerp_eye = |i: usize| (self.prev_eye[i] + (eye[i] - self.prev_eye[i]) * a) as f32;
        let lerp_loc = |i: usize| self.prev_location[i] + (self.mover.location[i] - self.prev_location[i]) * a;
        let (min_pitch, max_pitch) = if self.down_constraints_active {
            (
                self.down_constraints.pitch_min.max(self.mover.params.view_pitch_min),
                self.down_constraints.pitch_max.min(self.mover.params.view_pitch_max),
            )
        } else {
            (self.mover.params.view_pitch_min, self.mover.params.view_pitch_max)
        };
        let (turn_yaw, turn_pitch) = if self.down_constraints_active && !self.down_constraints.allow_look {
            (0, 0)
        } else {
            self.turn
        };
        // Apply BL2 `ow_combat::firing::Kick` (`WeaponFeel.view_kick`) purely as a view offset so
        // `mover.view` never permanently shifts and returns cleanly to original aim
        // (`WEAPON_PROJECTILES.md` section 10, confirmed live).
        let view_kick = self.weapon_feel.view_kick();
        let kick_pitch_ru = if view_kick.current_pitch.is_finite() {
            trunc_i32_f64(view_kick.current_pitch.clamp(-16_384.0, 16_384.0).round())
        } else {
            0
        };
        let kick_yaw_ru = if view_kick.current_yaw.is_finite() {
            trunc_i32_f64(view_kick.current_yaw.clamp(-16_384.0, 16_384.0).round())
        } else {
            0
        };
        // Apply explosion/boss camera shake trauma offsets cleanly on top of aim/recoil kick
        // (`camera.rs::CameraImpulseController`; zero-delta when `trauma == 0.0`, preserving
        // deterministic path/view digests; Wave 6 live wire, **UNVERIFIED**).
        let (shake_pitch_ru, shake_yaw_ru, shake_roll_ru) = if self.camera_impulses.is_active() {
            let s = self.camera_impulses.sample();
            let deg_to_ru = 65536.0 / 360.0;
            let to_ru = |deg: f32| -> i32 {
                if deg.is_finite() {
                    trunc_i32_f64((f64::from(deg) * deg_to_ru).clamp(-8192.0, 8192.0).round())
                } else {
                    0
                }
            };
            (
                to_ru(s.pitch_offset_deg),
                to_ru(s.yaw_offset_deg),
                to_ru(s.roll_offset_deg),
            )
        } else {
            (0, 0, 0)
        };
        let pitch = self
            .mover
            .view
            .pitch
            .saturating_add(turn_pitch)
            .saturating_add(kick_pitch_ru)
            .saturating_add(shake_pitch_ru)
            .clamp(min_pitch, max_pitch);
        let yaw = frame::normalize_axis(
            self.mover
                .view
                .yaw
                .wrapping_add(turn_yaw)
                .wrapping_add(kick_yaw_ru)
                .wrapping_add(shake_yaw_ru),
        );

        // Apply progressive FFYL knock-down eye drop + Dutch roll and 3rd-person Bleed-Out death
        // camera pull-back/orbit (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
        let down_camera = self.host_down.camera_overlay(self.sim_time_sec);
        let roll = ((f64::from(down_camera.roll_radians) * (65536.0 / std::f64::consts::TAU))
            .round() as i32)
            .saturating_add(shake_roll_ru);
        match self.host_down.phase() {
            DownPhase::Downed => {
                // Compute eye Z from `mover.location[2] + down_camera.eye_height_uu` so the knock-down
                // eye drop eases smoothly from 70 -> 28 uu over 0.35 s with zero single-frame snap.
                let loc = [lerp_loc(0), lerp_loc(1), lerp_loc(2)];
                let eye_z = loc[2] + down_camera.eye_height_uu;
                ViewPose {
                    eye: [loc[0] as f32, loc[1] as f32, eye_z as f32],
                    rotation: Rotator::new(pitch, yaw, roll),
                    fly: false,
                }
            }
            DownPhase::BleedingOut => {
                // Smooth 3rd-person pull-back along -forward, +Z lift, and slow yaw orbit looking
                // back toward Maya's downed body (clamped to collision walls to prevent clipping).
                let loc = [lerp_loc(0), lerp_loc(1), lerp_loc(2)];
                let target = [loc[0], loc[1], loc[2] + down_camera.eye_height_uu];
                let orbit_units =
                    (f64::from(down_camera.orbit_yaw_radians) * (65536.0 / std::f64::consts::TAU))
                        .round() as i32;
                let orbited_yaw = frame::normalize_axis(yaw.wrapping_add(orbit_units));
                let [fwd, _, _] = rotator_axes(Rotator::new(0, orbited_yaw, 0));
                let raw_cam = [
                    target[0] - fwd[0] * down_camera.pull_back_uu,
                    target[1] - fwd[1] * down_camera.pull_back_uu,
                    target[2] + down_camera.pull_up_uu,
                ];
                let hit = self.world.trace(
                    &Shape::Cylinder { radius: 8.0, half_height: 8.0 },
                    target,
                    raw_cam,
                );
                let frac = if hit.fraction.is_finite() && hit.fraction < 1.0 {
                    (hit.fraction * 0.9).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let cam_eye = [
                    target[0] + (raw_cam[0] - target[0]) * frac,
                    target[1] + (raw_cam[1] - target[1]) * frac,
                    target[2] + (raw_cam[2] - target[2]) * frac,
                ];
                let to_target = [
                    target[0] - cam_eye[0],
                    target[1] - cam_eye[1],
                    target[2] - cam_eye[2],
                ];
                let dist = sqrt_f64(
                    to_target[0] * to_target[0]
                        + to_target[1] * to_target[1]
                        + to_target[2] * to_target[2],
                );
                let (out_pitch, out_yaw) = if dist.is_finite() && dist > 1e-3 {
                    let look = frame::direction_to_rotator([
                        to_target[0] as f32,
                        to_target[1] as f32,
                        to_target[2] as f32,
                    ]);
                    let blend = (dist / 40.0).clamp(0.0, 1.0);
                    let blended_pitch =
                        (f64::from(pitch) + f64::from(look.pitch - pitch) * blend).round() as i32;
                    (blended_pitch, look.yaw)
                } else {
                    (pitch, orbited_yaw)
                };
                ViewPose {
                    eye: [cam_eye[0] as f32, cam_eye[1] as f32, cam_eye[2] as f32],
                    rotation: Rotator::new(out_pitch, out_yaw, roll),
                    fly: false,
                }
            }
            DownPhase::Alive | DownPhase::Respawning => {
                let eye_loc = [lerp_eye(0), lerp_eye(1), lerp_eye(2)];
                if matches!(self.host_down.respawn_stage(), RespawnStage::ReMaterializing { .. })
                    && let Some((cam_loc, cam_yaw, cam_pitch)) = self.host_down.rerez_camera_pose(
                        self.rerez_station_loc,
                        self.rerez_exit_loc,
                        self.rerez_exit_yaw_rad,
                        eye_loc,
                    )
                {
                    let yaw_ru = frame::normalize_axis(
                        (f64::from(cam_yaw) * (65536.0 / std::f64::consts::TAU)).round() as i32,
                    );
                    let pitch_ru =
                        (f64::from(cam_pitch) * (65536.0 / std::f64::consts::TAU)).round() as i32;
                    return ViewPose {
                        eye: cam_loc,
                        rotation: Rotator::new(pitch_ru, yaw_ru, 0),
                        fly: false,
                    };
                }
                ViewPose {
                    eye: eye_loc,
                    rotation: Rotator::new(pitch, yaw, self.mover.view.roll.saturating_add(shake_roll_ru)),
                    fly: false,
                }
            }
        }
    }

    pub(super) fn finished(&self) -> bool {
        self.quit_requested || self.script.as_ref().is_some_and(ScriptCursor::done)
    }

    // ---------------------------------------------------------------------------------------------
    // Wave 8A: Live Hold-[E] Direct-Equip, Area Vacuum, Hold Progress & Full-Backpack Feedback
    //
    // AI-assisted (Antigravity / Gemini 4 Neon).
    // **UNVERIFIED** host stand-in tunings:
    // - Hold vacuum radius `PLAY_HOLD_VACUUM_RADIUS_UU = 300.0` uu (within ~260..=320 uu).
    // - Full-backpack denied audio throttle `BACKPACK_FULL_DENIED_THROTTLE_SEC = 0.45` s.
    // ---------------------------------------------------------------------------------------------

    /// True when the player can currently interact with ground loot in the 3D world (no modal
    /// menu open, not downed/respawning, not flying).
    pub(super) fn can_hold_interact_in_world(&self) -> bool {
        let bridge_modal = self
            .action_bridge
            .as_ref()
            .is_some_and(ActionBridge::is_modal_open);
        !(bridge_modal
            || self.front_end_menu.open
            || self.inventory.is_open()
            || self.pause_menu.open
            || self.fast_travel_menu.open
            || self.vendors.is_open()
            || self.fly.is_some()
            || self.host_down.phase() != DownPhase::Alive
            || self.down_constraints.phase != DownPhase::Alive
            || self.is_in_respawn_cinematic())
    }

    /// Classifies the currently aimed ground loot pickup into a [`crate::interact::HoldAimedTarget`].
    fn classify_aimed_hold_target(&self) -> crate::interact::HoldAimedTarget {
        if !self.can_hold_interact_in_world() {
            return crate::interact::HoldAimedTarget::None;
        }
        let Some(pickup) = self.loot.peek_aimed_pickup() else {
            return crate::interact::HoldAimedTarget::None;
        };
        if pickup.non_interactive {
            return crate::interact::HoldAimedTarget::None;
        }
        match &pickup.kind {
            LootPickupKind::Weapon { .. } => {
                crate::interact::HoldAimedTarget::GroundWeapon { id: pickup.id }
            }
            LootPickupKind::Gear { .. } => {
                crate::interact::HoldAimedTarget::GroundGear { id: pickup.id }
            }
            LootPickupKind::Cash { .. }
            | LootPickupKind::Ammo { .. }
            | LootPickupKind::Health { .. }
            | LootPickupKind::Grenade { .. }
            | LootPickupKind::Eridium { .. } => {
                crate::interact::HoldAimedTarget::Consumable { id: pickup.id }
            }
        }
    }

    /// Dynamic BL2-style interact prompt text for a ground pickup (**UNVERIFIED** host stand-in).
    ///
    /// When a ground weapon would already equip into an open unlocked weapon slot on quick tap
    /// (and `[E]` is not currently held), keeps `"[E] Pick Up"`; once all unlocked weapon slots
    /// are occupied (or on any equippable gear / active hold), advertises
    /// `"[E] Pick Up | Hold [E] Equip"`. Consumables advertise `"[E] Pick Up | Hold [E] Take All"`.
    pub fn ground_loot_prompt_for_pickup(&self, pickup: &crate::loot::LootPickup) -> String {
        match &pickup.kind {
            LootPickupKind::Weapon { .. } => {
                let unlocked = self.inventory.unlocked_weapon_slots();
                let equipped_len = self.loadout.as_ref().map_or(0, PlayLoadout::len);
                if equipped_len >= unlocked || self.interact_hold_progress() > 0.0 {
                    crate::interact::HoldInteractTracker::prompt_hint_for_target(
                        crate::interact::HoldAimedTarget::GroundWeapon { id: pickup.id },
                    )
                    .unwrap_or("[E] Pick Up | Hold [E] Equip")
                    .to_string()
                } else {
                    "[E] Pick Up".to_string()
                }
            }
            LootPickupKind::Gear { .. } => {
                crate::interact::HoldInteractTracker::prompt_hint_for_target(
                    crate::interact::HoldAimedTarget::GroundGear { id: pickup.id },
                )
                .unwrap_or("[E] Pick Up | Hold [E] Equip")
                .to_string()
            }
            LootPickupKind::Cash { .. }
            | LootPickupKind::Ammo { .. }
            | LootPickupKind::Health { .. }
            | LootPickupKind::Grenade { .. }
            | LootPickupKind::Eridium { .. } => {
                crate::interact::HoldInteractTracker::prompt_hint_for_target(
                    crate::interact::HoldAimedTarget::Consumable { id: pickup.id },
                )
                .unwrap_or("[E] Pick Up | Hold [E] Take All")
                .to_string()
            }
        }
    }

    /// Normalized finite `0.0..=1.0` hold-`[E]` progress for HUD hold-bar rendering (**UNVERIFIED**).
    pub fn interact_hold_progress(&self) -> f32 {
        if !self.can_hold_interact_in_world() {
            return 0.0;
        }
        let v = self.hold_interact.tracker.hold_progress();
        if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.0 }
    }

    /// Returns the dynamic prompt text and normalized `0.0..=1.0` hold progress for the currently
    /// aimed ground pickup, or `(None, 0.0)` when no ground pickup is aimed or modals are open.
    pub fn aimed_ground_loot_prompt_and_progress(&self) -> (Option<String>, f32) {
        if !self.can_hold_interact_in_world() {
            return (None, 0.0);
        }
        let Some(pickup) = self.loot.peek_aimed_pickup() else {
            return (None, 0.0);
        };
        if pickup.non_interactive {
            return (None, 0.0);
        }
        (
            Some(self.ground_loot_prompt_for_pickup(pickup)),
            self.interact_hold_progress(),
        )
    }

    /// Resets live hold-`[E]` progress cleanly (call on modal pause, focus loss, or map transition).
    pub fn reset_hold_interact(&mut self) {
        self.hold_interact.tracker.reset();
        self.hold_interact.vacuum.clear();
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_interact_held(false);
            bridge.set_interact_hold_secs(0.0);
        }
    }

    /// Resets held gameplay state and hold-`[E]` progress cleanly on window focus loss (Wave 8C).
    pub fn on_focus_lost(&mut self) {
        self.held = PlayInput::default();
        self.jump = false;
        self.fire = false;
        self.fire_latched = false;
        self.ads_held = false;
        self.interact_held = false;
        self.reset_hold_interact();
    }

    /// Mutable access to the world's ground loot state (for tests and live world wiring).
    pub fn loot_mut(&mut self) -> &mut LootWorldState {
        &mut self.loot
    }

    /// Refreshes ground-loot ray/cone aim from the player's current eye pose and view rotation.
    pub fn refresh_ground_loot_aim(&mut self) -> Option<LootAimTarget> {
        let eye = self.mover.eye();
        self.loot
            .update_aim(&self.world, eye, self.mover.view)
            .map(|(target, _)| target)
    }

    /// Builds the HUD ground-loot comparison card for the currently aimed pickup, if any.
    pub fn aimed_ground_loot_card(&self) -> Option<HudGroundLootCardView> {
        if !self.can_hold_interact_in_world() {
            return None;
        }
        self.loot
            .peek_aimed_pickup()
            .and_then(|p| self.build_ground_loot_card(p))
    }

    /// Currently active top-center HUD status toast text, if any.
    pub fn status_toast_text(&self) -> Option<&str> {
        self.status_toast.as_ref().map(|(text, _)| text.as_str())
    }

    /// Pending one-shot audio cues queued on this `PlayWorld` (e.g. `PlayAudioCue::VendorDenied`).
    pub fn pending_audio_cues(&self) -> &[PlayAudioCue] {
        &self.pending_extra_audio_cues
    }

    /// Drains and returns all pending one-shot audio cues queued on this `PlayWorld`.
    pub fn drain_pending_audio_cues(&mut self) -> Vec<PlayAudioCue> {
        std::mem::take(&mut self.pending_extra_audio_cues)
    }

    /// Emits throttled full-backpack denied HUD feedback + [`PlayAudioCue::VendorDenied`]
    /// instead of stdout-only printing (**UNVERIFIED** host throttle).
    ///
    /// Returns `true` when the audio cue was emitted this call, or `false` when throttled.
    pub(super) fn emit_backpack_full_denied(&mut self, item_title: Option<&str>) -> bool {
        let toast_msg = match item_title.map(str::trim).filter(|t| !t.is_empty()) {
            Some(title) => format!(
                "BACKPACK FULL ({}/{}) - Cannot pick up {title}",
                self.inventory.used(),
                self.inventory.capacity()
            ),
            None => format!(
                "BACKPACK FULL ({}/{})",
                self.inventory.used(),
                self.inventory.capacity()
            ),
        };
        self.inventory.set_toast("BACKPACK FULL", true);
        self.set_status_toast(toast_msg);

        let should_play_audio = if self.hold_interact.denied_cooldown_sec <= 0.0 {
            self.hold_interact.denied_cooldown_sec = BACKPACK_FULL_DENIED_THROTTLE_SEC;
            true
        } else {
            false
        };
        if should_play_audio {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
        }
        should_play_audio
    }

    /// Steps the live [`crate::interact::HoldInteractTracker`] for ground-loot interaction:
    /// - Quick tap (`< 0.25 s`): normal pickup (backpack/open slot or single consumable), with
    ///   throttled full-backpack denied HUD toast + [`PlayAudioCue::VendorDenied`] preserving the
    ///   ground item when full.
    /// - Hold (`>= 0.28 s`) on Weapon/Gear: direct-equips into active weapon slot or matching
    ///   gear slot, swapping the old item safely into the backpack or dropping it to the ground
    ///   if the backpack is full (never deleting player gear).
    /// - Hold (`>= 0.28 s`) on Consumable (or empty aim): vacuums eligible nearby consumables
    ///   within `PLAY_HOLD_VACUUM_RADIUS_UU` (`300.0` uu, **UNVERIFIED**), respecting ammo,
    ///   grenade, health, and Eridium capacity caps so full-capacity consumables stay on ground.
    pub fn step_hold_interact(
        &mut self,
        dt_sec: f32,
        interact_down: bool,
    ) -> crate::interact::HoldInteractExecutionReport {
        let mut frame_arms_action: Option<ArmsAction> = None;
        self.step_hold_interact_with_arms(dt_sec, interact_down, &mut frame_arms_action)
    }

    pub(super) fn step_hold_interact_with_arms(
        &mut self,
        dt_sec: f32,
        interact_down: bool,
        frame_arms_action: &mut Option<ArmsAction>,
    ) -> crate::interact::HoldInteractExecutionReport {
        let clean_dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(1.0)
        } else {
            0.0
        };

        // Advance denied-audio throttle cooldown regardless of modal state.
        self.hold_interact.denied_cooldown_sec =
            (self.hold_interact.denied_cooldown_sec - clean_dt).max(0.0);

        if !self.can_hold_interact_in_world() {
            self.hold_interact.tracker.reset();
            self.hold_interact.vacuum.clear();
            if let Some(bridge) = self.action_bridge.as_ref() {
                bridge.set_interact_hold_secs(0.0);
            }
            return crate::interact::HoldInteractExecutionReport {
                hold_progress: 0.0,
                ..Default::default()
            };
        }

        let aimed = self.classify_aimed_hold_target();
        let backpack_non_empty = !self.inventory.backpack.is_empty();
        let outcome = self
            .hold_interact
            .tracker
            .update(clean_dt, interact_down, aimed, backpack_non_empty);
        let progress = self.hold_interact.tracker.hold_progress();
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_interact_hold_secs(self.hold_interact.tracker.held_sec());
        }

        let mut report = crate::interact::HoldInteractExecutionReport {
            outcome: if outcome == crate::interact::HoldInteractOutcome::None {
                None
            } else {
                Some(outcome)
            },
            aimed_target: Some(aimed),
            hold_progress: if progress.is_finite() {
                progress.clamp(0.0, 1.0)
            } else {
                0.0
            },
            prompt_text: self
                .loot
                .peek_aimed_pickup()
                .filter(|p| !p.non_interactive)
                .map(|p| self.ground_loot_prompt_for_pickup(p)),
            ..Default::default()
        };

        match outcome {
            crate::interact::HoldInteractOutcome::PickUp { target_id } => {
                self.execute_tap_pickup(target_id, frame_arms_action, &mut report);
            }
            crate::interact::HoldInteractOutcome::EquipDirectly { target_id } => {
                self.execute_direct_equip(target_id, frame_arms_action, &mut report);
            }
            crate::interact::HoldInteractOutcome::VacuumConsumables { radius_uu } => {
                self.execute_consumable_vacuum(radius_uu, frame_arms_action, &mut report);
            }
            _ => {}
        }

        // Refresh prompt after pickup/equip/vacuum so callers see updated ground state immediately.
        report.prompt_text = self
            .loot
            .peek_aimed_pickup()
            .filter(|p| !p.non_interactive)
            .map(|p| self.ground_loot_prompt_for_pickup(p));
        report
    }

    fn map_world_audio_cue(cue: WorldAudioCue) -> PlayAudioCue {
        match cue {
            WorldAudioCue::ChestOpen => PlayAudioCue::ChestOpen,
            WorldAudioCue::PickupCash => PlayAudioCue::PickupCash,
            WorldAudioCue::PickupAmmo => PlayAudioCue::PickupAmmo,
            WorldAudioCue::PickupHealth => PlayAudioCue::PickupHealth,
            WorldAudioCue::PickupWeapon => PlayAudioCue::PickupWeapon,
            WorldAudioCue::VendorOpen => PlayAudioCue::VendorOpen,
            WorldAudioCue::VendorBuy => PlayAudioCue::VendorBuy,
            WorldAudioCue::VendorSell => PlayAudioCue::VendorSell,
            WorldAudioCue::VendorDenied => PlayAudioCue::VendorDenied,
            WorldAudioCue::VendorClose => PlayAudioCue::VendorClose,
            WorldAudioCue::PhaselockMiss => PlayAudioCue::PhaselockMiss,
            WorldAudioCue::InventoryOpen => PlayAudioCue::InventoryOpen,
            WorldAudioCue::InventoryClose => PlayAudioCue::InventoryClose,
            WorldAudioCue::InventoryEquip => PlayAudioCue::InventoryEquip,
            WorldAudioCue::InventoryDrop => PlayAudioCue::InventoryDrop,
        }
    }

    fn execute_tap_pickup(
        &mut self,
        target_id: u64,
        frame_arms_action: &mut Option<ArmsAction>,
        report: &mut crate::interact::HoldInteractExecutionReport,
    ) {
        let Some(pickup) = self.loot.pickups().iter().find(|p| p.id == target_id) else {
            return;
        };
        if pickup.non_interactive {
            return;
        }
        let blocked_title = match &pickup.kind {
            LootPickupKind::Weapon { slot } => {
                let unlocked = self.inventory.unlocked_weapon_slots();
                let equipped_len = self.loadout.as_ref().map_or(0, PlayLoadout::len);
                if equipped_len >= unlocked && self.inventory.is_full() {
                    Some(slot.formatted_title())
                } else {
                    None
                }
            }
            LootPickupKind::Gear { item } => {
                if self.inventory.is_full() {
                    Some(item.title.clone())
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some(title) = blocked_title {
            report.backpack_full_denied = true;
            report.denied_audio_emitted = self.emit_backpack_full_denied(Some(&title));
            return;
        }
        if let Some(collected) = self.loot.collect_pickup(target_id) {
            self.push_audio_cue(Self::map_world_audio_cue(collected.audio_cue));
            self.apply_collected_pickup(collected, frame_arms_action);
            report.picked_up_id = Some(target_id);
        }
    }

    fn execute_direct_equip(
        &mut self,
        target_id: u64,
        frame_arms_action: &mut Option<ArmsAction>,
        report: &mut crate::interact::HoldInteractExecutionReport,
    ) {
        let is_valid = self.loot.pickups().iter().any(|p| {
            p.id == target_id
                && !p.non_interactive
                && matches!(
                    p.kind,
                    LootPickupKind::Weapon { .. } | LootPickupKind::Gear { .. }
                )
        });
        if !is_valid {
            return;
        }
        let Some(collected) = self.loot.collect_pickup(target_id) else {
            return;
        };
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let eye = self.mover.eye();

        match collected.kind {
            LootPickupKind::Weapon { slot } => {
                let new_slot = *slot;
                let title = new_slot.formatted_title();
                let unlocked = self.inventory.unlocked_weapon_slots().max(1);
                let current_len = self.loadout.as_ref().map_or(0, PlayLoadout::len);

                if current_len < unlocked {
                    let lo = self.loadout.get_or_insert_with(PlayLoadout::empty);
                    let idx = lo.slots.len();
                    lo.slots.push(new_slot);
                    if idx < self.inventory.equipped_weapon_marks.len() {
                        self.inventory.equipped_weapon_marks[idx] = crate::inventory::ItemMark::None;
                    }
                    lo.select_slot(idx);
                    self.inventory.set_toast(format!("EQUIPPED: {title}"), false);
                    self.set_status_toast(format!("EQUIPPED: {title}"));
                } else if let Some(lo) = self.loadout.as_mut()
                    && !lo.slots.is_empty()
                {
                    let active_idx = lo.active_index().min(lo.slots.len().saturating_sub(1));
                    let displaced = std::mem::replace(&mut lo.slots[active_idx], new_slot);
                    let displaced_mark = if active_idx < self.inventory.equipped_weapon_marks.len() {
                        std::mem::replace(
                            &mut self.inventory.equipped_weapon_marks[active_idx],
                            crate::inventory::ItemMark::None,
                        )
                    } else {
                        crate::inventory::ItemMark::None
                    };
                    lo.select_slot(active_idx);
                    match self.inventory.add_weapon_to_backpack(displaced) {
                        Ok(bp_id) => {
                            if displaced_mark != crate::inventory::ItemMark::None
                                && let Some(item) = self
                                    .inventory
                                    .backpack
                                    .iter_mut()
                                    .find(|b| b.id() == bp_id)
                            {
                                item.set_mark(displaced_mark);
                            }
                            report.swapped_to_backpack = true;
                            self.inventory.set_toast(format!("EQUIPPED: {title}"), false);
                            self.set_status_toast(format!("EQUIPPED: {title}"));
                        }
                        Err(displaced) => {
                            // Backpack is full: safely drop the displaced weapon to the ground
                            // so player gear is never deleted!
                            self.loot
                                .spawn_dropped_weapon(displaced, eye, fwd, &self.world);
                            report.swapped_dropped_to_ground = true;
                            self.inventory
                                .set_toast(format!("EQUIPPED: {title} (DROPPED OLD)"), false);
                            self.set_status_toast(format!("EQUIPPED: {title} (DROPPED OLD)"));
                        }
                    }
                } else {
                    // Defensive fallback: empty loadout with 0 slots.
                    let mut lo = PlayLoadout::empty();
                    lo.slots.push(new_slot);
                    lo.select_slot(0);
                    self.loadout = Some(lo);
                    self.inventory.set_toast(format!("EQUIPPED: {title}"), false);
                    self.set_status_toast(format!("EQUIPPED: {title}"));
                }

                self.sync_loadout_mutation(frame_arms_action);
                self.push_audio_cue(PlayAudioCue::InventoryEquip);
                report.direct_equipped_id = Some(target_id);
            }
            LootPickupKind::Gear { item } => {
                let mut new_gear = *item;
                if new_gear.id == 0 {
                    new_gear.id = self.inventory.alloc_id();
                }
                let title = new_gear.title.clone();
                let slot_idx = new_gear.slot.index();
                if slot_idx < self.inventory.equipped_gear.len() {
                    let displaced = self.inventory.equipped_gear[slot_idx].replace(new_gear);
                    if let Some(old_gear) = displaced {
                        match self.inventory.add_gear_to_backpack(old_gear) {
                            Ok(_) => {
                                report.swapped_to_backpack = true;
                                self.inventory.set_toast(format!("EQUIPPED: {title}"), false);
                                self.set_status_toast(format!("EQUIPPED: {title}"));
                            }
                            Err(old_gear) => {
                                // Backpack is full: safely drop displaced gear to the ground
                                // so player gear is never deleted!
                                self.loot
                                    .spawn_dropped_gear(old_gear, eye, fwd, &self.world);
                                report.swapped_dropped_to_ground = true;
                                self.inventory
                                    .set_toast(format!("EQUIPPED: {title} (DROPPED OLD)"), false);
                                self.set_status_toast(format!("EQUIPPED: {title} (DROPPED OLD)"));
                            }
                        }
                    } else {
                        self.inventory.set_toast(format!("EQUIPPED: {title}"), false);
                        self.set_status_toast(format!("EQUIPPED: {title}"));
                    }
                    self.recompute_equipped_gear_stats(true);
                    self.push_audio_cue(PlayAudioCue::InventoryEquip);
                    report.direct_equipped_id = Some(target_id);
                } else {
                    // Unrecognized slot index: drop back cleanly so item is never lost.
                    self.loot.spawn_dropped_gear(new_gear, eye, fwd, &self.world);
                }
            }
            other => {
                // Non-equippable fallback (should not happen for EquipDirectly).
                let fallback = crate::loot::CollectedPickup {
                    id: collected.id,
                    label: collected.label,
                    kind: other,
                    audio_cue: collected.audio_cue,
                    flavor: collected.flavor,
                };
                self.apply_collected_pickup(fallback, frame_arms_action);
            }
        }
    }

    fn execute_consumable_vacuum(
        &mut self,
        radius_uu: f32,
        frame_arms_action: &mut Option<ArmsAction>,
        report: &mut crate::interact::HoldInteractExecutionReport,
    ) {
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        let pools = crate::interact::VacuumPoolState {
            ammo_reserves: self.ammo_reserves,
            ammo_caps: self.ammo_caps,
            grenade_count: self.grenade_count,
            grenade_max: self.grenade_max,
            health: self.host_health,
            max_health: self.host_max_health,
            eridium: self.player_eridium,
            eridium_cap: crate::loot::MAX_PLAYER_ERIDIUM,
        };

        self.hold_interact.vacuum_items_scratch.clear();
        for p in self.loot.pickups() {
            let kind = match &p.kind {
                LootPickupKind::Cash { amount } => {
                    if matches!(
                        p.flavor,
                        Some(
                            StaticPickupFlavor::EridiumBar
                                | StaticPickupFlavor::EridiumContainer
                        )
                    ) {
                        crate::interact::VacuumLootKind::Eridium { amount: *amount }
                    } else {
                        crate::interact::VacuumLootKind::Cash { amount: *amount }
                    }
                }
                LootPickupKind::Eridium { amount } => {
                    crate::interact::VacuumLootKind::Eridium { amount: *amount }
                }
                LootPickupKind::Ammo { family, amount } => {
                    if p.flavor == Some(StaticPickupFlavor::GrenadePickup) {
                        crate::interact::VacuumLootKind::Grenade {
                            amount: u32::try_from((*amount).max(1)).unwrap_or(1),
                        }
                    } else {
                        crate::interact::VacuumLootKind::Ammo {
                            family: *family,
                            amount: *amount,
                        }
                    }
                }
                LootPickupKind::Grenade { amount } => {
                    crate::interact::VacuumLootKind::Grenade {
                        amount: (*amount).max(1),
                    }
                }
                LootPickupKind::Health { amount } => {
                    crate::interact::VacuumLootKind::Health { amount: *amount }
                }
                LootPickupKind::Weapon { .. } => crate::interact::VacuumLootKind::Weapon,
                LootPickupKind::Gear { .. } => crate::interact::VacuumLootKind::Gear,
            };
            self.hold_interact.vacuum_items_scratch.push(
                crate::interact::VacuumLootItem::new(p.id, p.position, kind)
                    .with_collectible(!p.non_interactive),
            );
        }
        let selected_ids: Vec<u64> = self
            .hold_interact
            .vacuum
            .collect(
                player_pos,
                radius_uu,
                &pools,
                &self.hold_interact.vacuum_items_scratch,
            )
            .to_vec();

        let mut emitted_cues: Vec<PlayAudioCue> = Vec::new();
        for id in selected_ids {
            if let Some(collected) = self.loot.collect_pickup(id) {
                let cue = Self::map_world_audio_cue(collected.audio_cue);
                if !emitted_cues.contains(&cue) {
                    emitted_cues.push(cue);
                    self.push_audio_cue(cue);
                }
                self.apply_collected_pickup(collected, frame_arms_action);
                report.vacuumed_ids.push(id);
            }
        }
    }

    /// Evaluates active per-actor elemental status coatings (Slag / Burn / Shock / Corrosive) and
    /// Fresnel shield-hit shell pulses from `status_tracker`, `world_encounters`, `sanctuary_range`,
    /// and recent `shield_hits` so [`StoryActorLayer`] renders live combat coatings in `--play`
    /// (Wave 8C; **UNVERIFIED** host visual strength/priority tuning).
    pub fn collect_actor_status_visuals_with_shield_hits(
        &self,
        story_actors: &[StoryActorDrawInstance],
        shield_hits: &[([f32; 3], [f32; 3], DamageElement)],
    ) -> Vec<ActorStatusVisualEntry> {
        use crate::story_actors::{StatusEffectKind, StatusEffectVisual};

        /// Default body glaze strength while an elemental DoT or Slag debuff is active (**UNVERIFIED**).
        const ACTIVE_COAT_STRENGTH: f32 = 0.80;
        /// Duration (seconds) of the smooth shield-hit Fresnel flash after a shielded enemy hit (**UNVERIFIED**).
        const SHIELD_HIT_FLASH_WINDOW_SEC: f32 = 0.35;
        /// Maximum 3D proximity (uu) matching a world `shield_hit` VFX point to a visible actor (**UNVERIFIED**).
        const SHIELD_HIT_MATCH_RADIUS_SQ_UU: f64 = 220.0 * 220.0;

        fn kind_priority(kind: StatusEffectKind) -> u8 {
            match kind {
                StatusEffectKind::Neutral => 0,
                StatusEffectKind::Burn => 1,
                StatusEffectKind::Corrosive => 2,
                StatusEffectKind::Shock => 3,
                StatusEffectKind::Slag => 4,
            }
        }

        fn merge_coat(
            best: &mut (StatusEffectKind, f32),
            kind: StatusEffectKind,
            remaining_sec: f32,
        ) {
            if kind == StatusEffectKind::Neutral || !(remaining_sec.is_finite() && remaining_sec > 0.0) {
                return;
            }
            let taper = (remaining_sec / 0.5).clamp(0.25, 1.0);
            let strength = (ACTIVE_COAT_STRENGTH * taper).clamp(0.0, 1.0);
            let p_new = kind_priority(kind);
            let p_old = kind_priority(best.0);
            if p_new > p_old || (p_new == p_old && strength > best.1) {
                *best = (kind, strength);
            }
        }

        fn status_from_damage_element(elem: DamageElement) -> StatusEffectKind {
            match elem {
                DamageElement::Slag => StatusEffectKind::Slag,
                DamageElement::Fire => StatusEffectKind::Burn,
                DamageElement::Shock => StatusEffectKind::Shock,
                DamageElement::Corrosive => StatusEffectKind::Corrosive,
                DamageElement::Normal | DamageElement::Explosive => StatusEffectKind::Neutral,
            }
        }

        fn status_from_ai_dot(kind: crate::ai::ElementalDotKind) -> StatusEffectKind {
            match kind {
                crate::ai::ElementalDotKind::Slag => StatusEffectKind::Slag,
                crate::ai::ElementalDotKind::Fire => StatusEffectKind::Burn,
                crate::ai::ElementalDotKind::Shock => StatusEffectKind::Shock,
                crate::ai::ElementalDotKind::Corrosive => StatusEffectKind::Corrosive,
            }
        }

        fn build_visual(kind: StatusEffectKind, strength: f32, shield_pulse: f32) -> StatusEffectVisual {
            let mut visual = match kind {
                StatusEffectKind::Slag => StatusEffectVisual::slag(strength),
                StatusEffectKind::Burn => StatusEffectVisual::burn(strength),
                StatusEffectKind::Shock => StatusEffectVisual::shock(strength),
                StatusEffectKind::Corrosive => StatusEffectVisual::corrosive(strength),
                StatusEffectKind::Neutral => StatusEffectVisual::neutral(),
            };
            if shield_pulse.is_finite() && shield_pulse > 0.0 {
                visual = visual.with_shield_hit(shield_pulse);
            }
            visual.sanitized()
        }

        let mut by_actor: DetMap<String, (StatusEffectKind, f32, f32)> = DetMap::new();

        // 1. Live `WorldEncounterDirector` enemies (world_encounters active_dots + status_tracker + shield pulse).
        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() {
                    continue;
                }
                let actor_id = enemy
                    .scripted_id
                    .clone()
                    .unwrap_or_else(|| world_enemy_target_name(entity_id));
                let mut best = (StatusEffectKind::Neutral, 0.0f32);
                for dot in &enemy.active_dots {
                    merge_coat(&mut best, status_from_ai_dot(dot.kind), dot.remaining_sec);
                }
                if enemy.flynt_state.is_some_and(|fs| {
                    fs.phase == crate::ai::FlyntPhase::FlameCloakActive
                        && fs.cloak_remaining_sec > 0.0
                }) {
                    merge_coat(&mut best, StatusEffectKind::Burn, 1.0);
                }
                if let Some(aura_elem) = enemy.effective_attack_element() {
                    merge_coat(&mut best, status_from_ai_dot(aura_elem), 1.0);
                }
                let canonical_name = world_enemy_target_name(entity_id);
                for lookup in [canonical_name.as_str(), actor_id.as_str()] {
                    if let Some(obj) = self.target_registry.find_by_name(lookup) {
                        for eff in self.status_tracker.active_effects(obj) {
                            merge_coat(
                                &mut best,
                                status_from_damage_element(eff.element),
                                eff.remaining_s as f32,
                            );
                        }
                    }
                }
                let mut shield_pulse = 0.0f32;
                if enemy.max_shield > 0.0
                    && enemy.shield < enemy.max_shield
                    && enemy.shield_recharge_delay_sec.is_finite()
                {
                    let age = crate::ai::ENEMY_SHIELD_RECHARGE_DELAY_SEC
                        - enemy.shield_recharge_delay_sec;
                    if age >= 0.0 && age < SHIELD_HIT_FLASH_WINDOW_SEC {
                        shield_pulse =
                            ((1.0 - age / SHIELD_HIT_FLASH_WINDOW_SEC).clamp(0.0, 1.0)) * 0.95;
                    }
                }
                if best.0 != StatusEffectKind::Neutral || shield_pulse > 0.0 {
                    by_actor.insert(actor_id, (best.0, best.1, shield_pulse));
                }
            }
        }

        // 2. Sanctuary range combatants (`sanctuary_range` flags + `status_tracker`).
        for c in self.sanctuary_range.combatants() {
            if !c.alive {
                continue;
            }
            let mut best = (StatusEffectKind::Neutral, 0.0f32);
            if c.slag_remaining_sec > 0.0 {
                merge_coat(&mut best, StatusEffectKind::Slag, c.slag_remaining_sec as f32);
            }
            if c.electrocute_dot.is_active() {
                merge_coat(
                    &mut best,
                    StatusEffectKind::Shock,
                    c.electrocute_dot.remaining_sec as f32,
                );
            }
            if c.corrode_dot.is_active() {
                merge_coat(
                    &mut best,
                    StatusEffectKind::Corrosive,
                    c.corrode_dot.remaining_sec as f32,
                );
            }
            if c.burn_dot.is_active() {
                merge_coat(
                    &mut best,
                    StatusEffectKind::Burn,
                    c.burn_dot.remaining_sec as f32,
                );
            }
            if let Some(obj) = self.target_registry.find_by_name(&c.id) {
                for eff in self.status_tracker.active_effects(obj) {
                    merge_coat(
                        &mut best,
                        status_from_damage_element(eff.element),
                        eff.remaining_s as f32,
                    );
                }
            }
            if best.0 != StatusEffectKind::Neutral {
                let entry = by_actor
                    .entry(c.id.clone())
                    .or_insert((StatusEffectKind::Neutral, 0.0, 0.0));
                let mut cur = (entry.0, entry.1);
                merge_coat(&mut cur, best.0, 1.0);
                entry.0 = cur.0;
                entry.1 = cur.1.max(best.1);
            }
        }

        // 3. Any remaining target in `target_registry` carrying active `status_tracker` effects
        //    (covers synthetic host targets and early-campaign actors registered in `target_registry`).
        for target in &self.target_registry.targets {
            if !target.alive {
                continue;
            }
            let effects = self.status_tracker.active_effects(target.obj);
            if effects.is_empty() {
                continue;
            }
            let mut best = (StatusEffectKind::Neutral, 0.0f32);
            for eff in effects {
                merge_coat(
                    &mut best,
                    status_from_damage_element(eff.element),
                    eff.remaining_s as f32,
                );
            }
            if best.0 != StatusEffectKind::Neutral {
                let entry = by_actor
                    .entry(target.name.clone())
                    .or_insert((StatusEffectKind::Neutral, 0.0, 0.0));
                let mut cur = (entry.0, entry.1);
                merge_coat(&mut cur, best.0, 1.0);
                entry.0 = cur.0;
                entry.1 = cur.1.max(best.1);
            }
        }

        // 4. Recent 3D `shield_hits` matched to the closest visible non-dead `StoryActorDrawInstance`.
        for &(hit_pos, _, _) in shield_hits {
            if !hit_pos.iter().all(|c| c.is_finite()) {
                continue;
            }
            let mut nearest: Option<(&str, f64)> = None;
            for actor in story_actors {
                if !actor.visible
                    || actor.anim_role == ow_assets::story_cast::StoryAnimRole::Death
                    || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
                {
                    continue;
                }
                let cx = f64::from(actor.feet_pos_uu[0]);
                let cy = f64::from(actor.feet_pos_uu[1]);
                let cz = f64::from(actor.feet_pos_uu[2]) + 60.0;
                let dx = f64::from(hit_pos[0]) - cx;
                let dy = f64::from(hit_pos[1]) - cy;
                let dz = f64::from(hit_pos[2]) - cz;
                let d2 = dx * dx + dy * dy + dz * dz;
                if d2.is_finite()
                    && d2 <= SHIELD_HIT_MATCH_RADIUS_SQ_UU
                    && nearest.is_none_or(|(_, best_d2)| d2 < best_d2)
                {
                    nearest = Some((actor.id.as_str(), d2));
                }
            }
            if let Some((actor_id, _)) = nearest {
                let entry = by_actor
                    .entry(actor_id.to_string())
                    .or_insert((StatusEffectKind::Neutral, 0.0, 0.0));
                entry.2 = entry.2.max(0.95);
            }
        }

        by_actor
            .into_iter()
            .filter_map(|(actor_id, (kind, strength, shield_pulse))| {
                let visual = build_visual(kind, strength, shield_pulse);
                (!visual.is_neutral()).then_some(ActorStatusVisualEntry { actor_id, visual })
            })
            .collect()
    }

    /// Convenience snapshot query returning active per-actor elemental status coatings and recent
    /// shield-hit pulses without requiring explicit `story_actors` / `shield_hits` slices (Wave 8C).
    pub fn active_actor_status_visuals(&self) -> Vec<ActorStatusVisualEntry> {
        self.collect_actor_status_visuals_with_shield_hits(&[], &[])
    }

    /// Classifies the supporting floor/terrain [`crate::audio::FootstepSurface`] beneath every
    /// visible, non-dead, non-dummy `StoryActorDrawInstance` using [`Self::classify_surface_at`]
    /// (Wave 8C; **UNVERIFIED**).
    pub fn classify_story_actor_surfaces(
        &self,
        actors: &[StoryActorDrawInstance],
    ) -> DetMap<String, crate::audio::FootstepSurface> {
        let mut out = DetMap::new();
        for actor in actors {
            if !actor.visible
                || actor.anim_role == ow_assets::story_cast::StoryAnimRole::Death
                || actor.archetype == ow_assets::story_cast::StoryActorArchetype::TargetDummy
                || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
            {
                continue;
            }
            let pos = [
                f64::from(actor.feet_pos_uu[0]),
                f64::from(actor.feet_pos_uu[1]),
                f64::from(actor.feet_pos_uu[2]),
            ];
            out.insert(actor.id.clone(), self.classify_surface_at(pos));
        }
        out
    }

    /// Executes a live one-button **Sell All Trash** transaction against the currently open
    /// vending machine (`UNVERIFIED` host-tuned toast copy & overflow guard).
    ///
    /// - Returns `None` when no vending machine is currently open.
    /// - Strictly sells only backpack weapons & gear marked `ItemMark::Junk` (`Trash`); NEVER
    ///   sells `ItemMark::Favorite` items, unmarked items, equipped weapons, or equipped gear.
    /// - Credits exact total sale value to player cash with saturating `u32` arithmetic (never
    ///   wraps and never clamps down cash already above `MAX_VENDOR_CREDITS_CAP`), pushes every
    ///   sold item into the active vendor's Buyback list, and clears stale Sell-tab compare/inspect
    ///   state via [`crate::vendors::VendorsState::sell_all_trash_with_outcome`].
    /// - Emits [`PlayAudioCue::VendorSell`] + `"Sold N Trash Item(s) for $X"` when at least one
    ///   trash item was sold, OR [`PlayAudioCue::VendorDenied`] + `"No Trash Items to Sell"` when
    ///   zero trash items were present.
    pub fn sell_all_trash_to_active_vendor(
        &mut self,
    ) -> Option<crate::vendor_movie::VendorSellTrashOutcome> {
        if !self.vendors.is_open() {
            return None;
        }
        let cash_before = self.player_money;
        let prev_bb_len = self.vendors.buy_back_entries().len();
        let (_trash_count, raw_payout_total) =
            crate::vendors::VendorsState::trash_summary(&self.inventory);
        let mut ctx = VendorTransactionContext {
            player_money: &mut self.player_money,
            player_eridium: &mut self.player_eridium,
            player_health: &mut self.host_health,
            player_max_health: self.host_max_health,
            ammo_reserves: &mut self.ammo_reserves,
            ammo_caps: &self.ammo_caps,
            loadout: self.loadout.as_mut(),
            inventory: Some(&mut self.inventory),
        };
        let mut outcome = self.vendors.sell_all_trash_with_outcome(&mut ctx)?;
        self.sync_vendor_buyback_stack_delta(prev_bb_len);
        if cash_before > crate::vendors::MAX_VENDOR_CREDITS_CAP {
            self.player_money = cash_before.saturating_add(raw_payout_total);
            outcome.total_cash_gained = self.player_money.saturating_sub(cash_before);
        }
        let toast = crate::vendor_movie::format_sell_trash_toast(
            outcome.sold_count,
            outcome.total_cash_gained,
        );
        outcome.toast = toast.clone();
        self.set_status_toast(toast);
        if outcome.succeeded {
            self.push_audio_cue(PlayAudioCue::VendorSell);
        } else {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
        }
        Some(outcome)
    }
}

// ---------------------------------------------------------------------------------------------
// Wave 14C + 15C Mega Live Integration Glue: Bounded, Weak-Pruned ABA-Safe Per-World & Bridge
// Side State
//
// AI-assisted (Antigravity / Gemini 4 Neon).
// Wires all Wave 14, 15 & 15B standalone systems 100% live into PlayWorld & PlayDrawer across
// strictly disjoint owned files (`UNVERIFIED` host stand-in tunings).
// ---------------------------------------------------------------------------------------------

/// Hard upper bound on queued 3D spatial audio cues per bridge frame (`UNVERIFIED`).
pub(super) const MAX_WAVE14_SPATIAL_AUDIO_CUES: usize = 64;
/// Hard upper bound on queued elemental death FX events per bridge frame (`UNVERIFIED`).
pub(super) const MAX_WAVE14_ELEMENTAL_DEATHS: usize = 32;
/// Hard upper bound on queued enemy hit-flinch events per bridge frame (`UNVERIFIED`).
pub(super) const MAX_WAVE14_ENEMY_HITS: usize = 64;
/// Hard upper bound on concurrent tracked enemy dissolve/agony/flinch states (`UNVERIFIED`).
const MAX_WAVE14_TRACKED_ACTORS: usize = 64;
/// Hard upper bound on Wave 14 bridge side-channel entries across live [`ActionBridge`]s.
const MAX_WAVE14_BRIDGE_ENTRIES: usize = 128;
/// Default interactive radius (uu) for Sanctuary hub stations (tip jar, slot machine, golden chest,
/// Michael Mamaril; `UNVERIFIED` host tuning).
pub(super) const SANCTUARY_STATION_INTERACT_RADIUS_UU: f64 = 240.0;
/// Default Sanctuary hub coordinates (`UNVERIFIED` host stand-in when no cooked anchors are loaded).
const DEFAULT_MOXXI_TIP_JAR_POS: [f32; 3] = [1_180.0, -640.0, 64.0];
const DEFAULT_SLOT_MACHINE_POS: [f32; 3] = [1_320.0, -520.0, 64.0];
const DEFAULT_GOLDEN_CHEST_POS: [f32; 3] = [120.0, 260.0, 64.0];

/// Bounded 3D spatial audio cue dispatched via `PlayAudioBridge::trigger_cue_3d_with_sound_volumes`
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Wave14SpatialAudioCue {
    pub cue: PlayAudioCue,
    pub world_pos: [f32; 3],
    pub max_dist_uu: f32,
}

/// Bounded enemy elemental death FX + dissolve + agony collapse event bridged to [`PlayDrawer`]
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Wave14ElementalDeathEvent {
    pub actor_id: String,
    pub origin_uu: [f32; 3],
    pub kind: Option<crate::vfx::ElementalDeathKind>,
    pub collapse_style: crate::anim::pawns::DeathCollapseStyle,
    pub scale: f32,
    pub hit_dir_local: [f32; 3],
}

/// Bounded enemy hit-flinch & flash event bridged to [`PlayDrawer`] (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Wave14EnemyHitEvent {
    pub actor_id: String,
    pub kind: crate::anim::pawns::EnemyHitReactionKind,
    pub hit_dir_local: [f32; 3],
    pub strength: f32,
    pub is_crit: bool,
    pub element: Option<crate::vfx::ElementalDeathKind>,
}

/// Visual & pose adjustments synthesized from active Wave 14/15 enemy hit-flinch, flash,
/// elemental dissolve, and agony collapse state machines (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Wave14ActorVisualMod {
    pub emissive_add: [f32; 3],
    pub pitch_deg_add: f32,
    pub roll_deg_add: f32,
    pub pos_offset_uu: [f32; 3],
    pub dissolved_out: bool,
}

/// Compact read-only summary of Sanctuary living-world station state for menus & E2E inspection
/// (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub(super) struct SanctuaryLivingWorldSummary {
    pub moxxi_cumulative_tipped: u32,
    pub moxxi_bad_touch_awarded: bool,
    pub moxxi_good_touch_count: u32,
    pub slot_spin_count: u32,
    pub slot_locked: bool,
    pub golden_keys: u32,
    pub golden_chest_open_count: u32,
    pub golden_chest_phase: crate::sanctuary_slice::GoldenChestPhase,
    pub michael_present: bool,
    pub michael_gift_claimed: bool,
    pub michael_spot_index: Option<u8>,
    pub last_chatter_line: Option<String>,
}

/// Per-frame Wave 14C + 15C bridge payload transferred from [`PlayWorld::step`] to
/// [`PlayDrawer::snapshot`] via `wave5_bridge_key(bridge)` (`UNVERIFIED` host stand-in).
#[derive(Debug, Clone, Default)]
pub(super) struct Wave14BridgeFrame {
    pub world_mission_markers: Vec<crate::overlay::WorldMissionMarker>,
    pub elemental_deaths: Vec<Wave14ElementalDeathEvent>,
    pub enemy_hit_reactions: Vec<Wave14EnemyHitEvent>,
    pub spatial_audio_cues: Vec<Wave14SpatialAudioCue>,
    pub weapon_draw_blend: f32,
    pub weapon_draw_began: bool,
    pub sprint_tilt_blend: f32,
    pub boss_titlecard_trigger: Option<String>,
}

pub(super) struct Wave14WorldEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,
    // 1. Sanctuary Living World (#1379)
    sanctuary_initialized: bool,
    moxxi_tip_jar: crate::sanctuary_slice::MoxxiTipJarState,
    slot_machine: crate::sanctuary_slice::SlotMachineState,
    golden_chest: crate::sanctuary_slice::GoldenChestState,
    pub(super) golden_keys: u32,
    michael_mamaril: crate::sanctuary_slice::MichaelMamarilSpawn,
    npc_chatter: crate::sanctuary_slice::NpcChatterCoordinator,
    sanctuary_chatter_anchors: Vec<crate::sanctuary_slice::SanctuaryHubNpcAnchor>,
    pub(super) moxxi_tip_jar_pos: [f32; 3],
    pub(super) slot_machine_pos: [f32; 3],
    pub(super) golden_chest_pos: [f32; 3],
    sanctuary_hub_origin_uu: [f64; 3],
    last_chatter_event: Option<crate::sanctuary_slice::NpcChatterEvent>,
    // 2. 3D World-Space Mission Markers (#1376)
    last_world_mission_markers: Vec<crate::overlay::WorldMissionMarker>,
    // 3. Enemy Elemental Death FX & Hit-Flinch / Collapse Anims (#1377 + #1382)
    pending_elemental_deaths: std::collections::VecDeque<Wave14ElementalDeathEvent>,
    pending_enemy_hit_reactions: std::collections::VecDeque<Wave14EnemyHitEvent>,
    enemy_hit_flinches: std::collections::BTreeMap<String, crate::anim::pawns::EnemyHitFlinchState>,
    enemy_hit_flashes: std::collections::BTreeMap<String, crate::story_actors::EnemyHitReactionFlash>,
    enemy_death_dissolves:
        std::collections::BTreeMap<String, crate::story_actors::ElementalDeathDissolveState>,
    enemy_agony_collapses:
        std::collections::BTreeMap<String, crate::anim::pawns::ElementalAgonyState>,
    boss_choreo: std::collections::BTreeMap<String, crate::anim::pawns::BossChoreoBlendState>,
    // 4. 3D Occluded Audio Cues (#1380)
    pending_spatial_audio_cues: std::collections::VecDeque<Wave14SpatialAudioCue>,
    flynt_grate_was_active: bool,
    // 5. Viewmodel Feel (#1378), Camera/FOV/Jump-Assist/Footsteps (#1385), Boss Drops (#1386), Boss Titlecard (#1387)
    weapon_draw: crate::viewmodel::WeaponDrawState,
    weapon_draw_began_pending: bool,
    sprint_tilt: crate::viewmodel::SprintTiltController,
    last_reload_cadence: Option<crate::viewmodel::ReloadCadencePose>,
    last_ads_sway: Option<crate::viewmodel::AdsSwayDampingSample>,
    camera_trauma: crate::camera::CameraTraumaState,
    fov_blend: crate::camera::FovBlendController,
    jump_assist: crate::movement::JumpAssistWindow,
    jump_assist_coyote_primed: bool,
    footstep_cadence: crate::movement::FootstepCadenceTracker,
    last_footstep_impulse: Option<crate::movement::FootstepImpulse>,
    first_hour_boss_first_kill_awarded: Vec<crate::loot::FirstHourBossId>,
    last_boss_dedicated_drop: Option<crate::loot::FirstHourDedicatedDrop>,
    boss_titlecard_timeline: crate::titlecard_textures::BossTitleCardTimeline,
    last_titlecard_boss_key: Option<String>,
    pending_titlecard_trigger: Option<String>,
}

fn fnv1a_wave14(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

impl Wave14WorldEntry {
    fn new(handle: &MissionTurnInHandle, map_label_hash: u64, sim_time_sec: f32, base_fov: f32) -> Self {
        let seed_base = map_label_hash ^ 0x14C1_5C20_2612_2601;
        Self {
            owner: Rc::downgrade(handle),
            map_label_hash,
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            sanctuary_initialized: false,
            moxxi_tip_jar: crate::sanctuary_slice::MoxxiTipJarState::new(),
            slot_machine: crate::sanctuary_slice::SlotMachineState::new(seed_base ^ 0x5107),
            golden_chest: crate::sanctuary_slice::GoldenChestState::new(seed_base ^ 0x601D),
            golden_keys: 1,
            michael_mamaril: crate::sanctuary_slice::MichaelMamarilSpawn::new(seed_base ^ 0xA4A4),
            npc_chatter: crate::sanctuary_slice::NpcChatterCoordinator::new(),
            sanctuary_chatter_anchors: Vec::new(),
            moxxi_tip_jar_pos: DEFAULT_MOXXI_TIP_JAR_POS,
            slot_machine_pos: DEFAULT_SLOT_MACHINE_POS,
            golden_chest_pos: DEFAULT_GOLDEN_CHEST_POS,
            sanctuary_hub_origin_uu: [0.0, 0.0, 64.0],
            last_chatter_event: None,
            last_world_mission_markers: Vec::new(),
            pending_elemental_deaths: std::collections::VecDeque::new(),
            pending_enemy_hit_reactions: std::collections::VecDeque::new(),
            enemy_hit_flinches: std::collections::BTreeMap::new(),
            enemy_hit_flashes: std::collections::BTreeMap::new(),
            enemy_death_dissolves: std::collections::BTreeMap::new(),
            enemy_agony_collapses: std::collections::BTreeMap::new(),
            boss_choreo: std::collections::BTreeMap::new(),
            pending_spatial_audio_cues: std::collections::VecDeque::new(),
            flynt_grate_was_active: false,
            weapon_draw: crate::viewmodel::WeaponDrawState::ready(
                crate::viewmodel::WeaponViewmodelClass::Pistol,
            ),
            weapon_draw_began_pending: false,
            sprint_tilt: crate::viewmodel::SprintTiltController::new(),
            last_reload_cadence: None,
            last_ads_sway: None,
            camera_trauma: crate::camera::CameraTraumaState::new(),
            fov_blend: crate::camera::FovBlendController::new(base_fov),
            jump_assist: crate::movement::JumpAssistWindow::new(),
            jump_assist_coyote_primed: false,
            footstep_cadence: crate::movement::FootstepCadenceTracker::new(),
            last_footstep_impulse: None,
            first_hour_boss_first_kill_awarded: Vec::new(),
            last_boss_dedicated_drop: None,
            boss_titlecard_timeline: crate::titlecard_textures::BossTitleCardTimeline::default(),
            last_titlecard_boss_key: None,
            pending_titlecard_trigger: None,
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset_transient_for_map_or_rewind(&mut self, map_label_hash: u64, sim_time_sec: f32) {
        let seed_base = map_label_hash ^ 0x14C1_5C20_2612_2601;
        self.map_label_hash = map_label_hash;
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.sanctuary_initialized = false;
        self.sanctuary_chatter_anchors.clear();
        self.sanctuary_hub_origin_uu = [0.0, 0.0, 64.0];
        self.last_chatter_event = None;
        self.slot_machine = crate::sanctuary_slice::SlotMachineState::new(seed_base ^ 0x5107);
        self.golden_chest = crate::sanctuary_slice::GoldenChestState::new(seed_base ^ 0x601D);
        self.michael_mamaril = crate::sanctuary_slice::MichaelMamarilSpawn::new(seed_base ^ 0xA4A4);
        self.npc_chatter = crate::sanctuary_slice::NpcChatterCoordinator::new();
        self.pending_elemental_deaths.clear();
        self.pending_enemy_hit_reactions.clear();
        self.enemy_hit_flinches.clear();
        self.enemy_hit_flashes.clear();
        self.enemy_death_dissolves.clear();
        self.enemy_agony_collapses.clear();
        self.boss_choreo.clear();
        self.pending_spatial_audio_cues.clear();
        self.flynt_grate_was_active = false;
        self.last_titlecard_boss_key = None;
        self.pending_titlecard_trigger = None;
        self.boss_titlecard_timeline.reset();
        self.jump_assist = crate::movement::JumpAssistWindow::new();
        self.jump_assist_coyote_primed = false;
    }
}

thread_local! {
    static WAVE14_WORLD_STATE_MAP: RefCell<BTreeMap<usize, Wave14WorldEntry>> =
        const { RefCell::new(BTreeMap::new()) };
    static WAVE14_BRIDGE_MAP: RefCell<BTreeMap<usize, Wave14BridgeFrame>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Publishes one frame's Wave 14C + 15C bridge payload onto the thread-local side channel keyed
/// by `wave5_bridge_key(bridge)` (`UNVERIFIED` host stand-in).
pub(super) fn publish_wave14_bridge_frame(bridge: &ActionBridge, frame: Wave14BridgeFrame) {
    let key = super::wave5_bridge_key(bridge);
    WAVE14_BRIDGE_MAP.with(|map| {
        let mut guard = map.borrow_mut();
        if guard.len() >= MAX_WAVE14_BRIDGE_ENTRIES && !guard.contains_key(&key) {
            if let Some(oldest) = guard.keys().next().copied() {
                guard.remove(&oldest);
            }
        }
        guard.insert(key, frame);
    });
}

/// Drains the latest Wave 14C + 15C bridge payload published for `bridge` (`UNVERIFIED`).
pub(super) fn take_wave14_bridge_frame(bridge: &ActionBridge) -> Option<Wave14BridgeFrame> {
    let key = super::wave5_bridge_key(bridge);
    WAVE14_BRIDGE_MAP.with(|map| map.borrow_mut().remove(&key))
}

/// Maps [`crate::ai::ElementalDotKind`] to [`crate::vfx::ElementalDeathKind`] (`UNVERIFIED`).
pub(super) const fn ai_element_to_death_kind(
    elem: crate::ai::ElementalDotKind,
) -> crate::vfx::ElementalDeathKind {
    match elem {
        crate::ai::ElementalDotKind::Fire => crate::vfx::ElementalDeathKind::IncendiaryAsh,
        crate::ai::ElementalDotKind::Shock => crate::vfx::ElementalDeathKind::ShockElectrocute,
        crate::ai::ElementalDotKind::Corrosive => crate::vfx::ElementalDeathKind::CorrosiveMelt,
        crate::ai::ElementalDotKind::Slag => crate::vfx::ElementalDeathKind::SlagShatter,
    }
}

/// Maps [`crate::vfx::ElementalDeathKind`] to [`crate::anim::pawns::DeathCollapseStyle`] (`UNVERIFIED`).
pub(super) const fn death_kind_to_collapse_style(
    kind: Option<crate::vfx::ElementalDeathKind>,
) -> crate::anim::pawns::DeathCollapseStyle {
    match kind {
        Some(crate::vfx::ElementalDeathKind::ShockElectrocute) => {
            crate::anim::pawns::DeathCollapseStyle::ElectrocutionTremor
        }
        Some(crate::vfx::ElementalDeathKind::CorrosiveMelt) => {
            crate::anim::pawns::DeathCollapseStyle::CorrosiveHunch
        }
        Some(crate::vfx::ElementalDeathKind::ExplosiveGib) => {
            crate::anim::pawns::DeathCollapseStyle::ExplosiveKnockbackTumble
        }
        Some(crate::vfx::ElementalDeathKind::IncendiaryAsh)
        | Some(crate::vfx::ElementalDeathKind::SlagShatter)
        | None => crate::anim::pawns::DeathCollapseStyle::NormalSlump,
    }
}

/// Maps a Sanctuary hub NPC kind to its display name and optional voice cue (`UNVERIFIED`).
const fn sanctuary_npc_display_and_voice(
    kind: crate::sanctuary_slice::SanctuaryHubNpcKind,
) -> (&'static str, Option<PlayAudioCue>) {
    use crate::sanctuary_slice::SanctuaryHubNpcKind;
    match kind {
        SanctuaryHubNpcKind::Marcus => ("Marcus", Some(PlayAudioCue::NpcVoiceMarcus)),
        SanctuaryHubNpcKind::Moxxi => ("Moxxi", Some(PlayAudioCue::NpcVoiceMoxxi)),
        SanctuaryHubNpcKind::DrZed => ("Dr. Zed", None),
        SanctuaryHubNpcKind::Scooter => ("Scooter", Some(PlayAudioCue::NpcVoiceScooter)),
        SanctuaryHubNpcKind::Roland => ("Roland", None),
        SanctuaryHubNpcKind::Lilith => ("Lilith", None),
        SanctuaryHubNpcKind::Tannis => ("Tannis", None),
        SanctuaryHubNpcKind::CrazyEarl => ("Crazy Earl", None),
        SanctuaryHubNpcKind::SirHammerlock => ("Sir Hammerlock", None),
        SanctuaryHubNpcKind::Claptrap => ("Claptrap", None),
    }
}

fn weapon_family_from_label(label: &str) -> WeaponFamily {
    let lower = label.to_ascii_lowercase();
    if lower.contains("smg") {
        WeaponFamily::Smg
    } else if lower.contains("shotgun") {
        WeaponFamily::Shotgun
    } else if lower.contains("sniper") {
        WeaponFamily::SniperRifle
    } else if lower.contains("launcher") || lower.contains("rocket") {
        WeaponFamily::Launcher
    } else if lower.contains("assault") || lower.contains("rifle") {
        WeaponFamily::AssaultRifle
    } else {
        WeaponFamily::Pistol
    }
}

fn build_synthetic_sanctuary_weapon_slot(
    title: &str,
    manufacturer: &str,
    family: WeaponFamily,
    rarity_name: &str,
    level: u32,
    element_name: Option<&str>,
) -> LoadoutSlot {
    let clamped_level = level.clamp(1, 80);
    let base_dmg = 18.0 * ow_core::num::exp_f64(0.115 * f64::from(clamped_level.saturating_sub(1)));
    let rarity_mult = match rarity_name {
        "Legendary" => 1.55,
        "E-Tech" | "Epic" => 1.38,
        "Rare" => 1.22,
        "Uncommon" => 1.10,
        _ => 1.0,
    };
    let stats = WeaponStats::new(
        (base_dmg * rarity_mult).max(12.0),
        0.14,
        Some(1.0),
        Some(4_500.0),
    );
    let mut slot = LoadoutSlot::new(
        title,
        manufacturer,
        family,
        rarity_name,
        clamped_level,
        stats,
        crate::loadout::GestaltParts::default(),
    );
    slot.card_element = element_name.map(|e| e.to_ascii_lowercase());
    slot
}

impl PlayWorld {
    #[inline]
    fn wave14_state_key(&self) -> usize {
        Rc::as_ptr(&self.mission_turn_in) as usize
    }

    pub(super) fn is_sanctuary_hub_map(&self) -> bool {
        let lower = self.map_label.trim().to_ascii_lowercase();
        let leaf = lower.rsplit(['/', '\\']).next().unwrap_or(&lower);
        let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
        matches!(stem, "sanctuary" | "sanctuary_p" | "sanctuaryair_p")
    }

    /// Executes `f` with mutable access to this world's ABA-safe `Weak`-pruned Wave 14/15 state.
    pub(super) fn with_wave14_state_mut<R>(
        &mut self,
        f: impl FnOnce(&mut Wave14WorldEntry) -> R,
    ) -> R {
        let key = self.wave14_state_key();
        let map_hash = fnv1a_wave14(&self.map_label);
        let sim_time = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let base_fov = self.fov_deg as f32;
        let handle = self.mission_turn_in.clone();
        WAVE14_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            let entry = guard
                .entry(key)
                .or_insert_with(|| Wave14WorldEntry::new(&handle, map_hash, sim_time, base_fov));
            if !entry.is_live_for(&handle) {
                *entry = Wave14WorldEntry::new(&handle, map_hash, sim_time, base_fov);
            } else if entry.map_label_hash != map_hash || sim_time + 1e-4 < entry.prev_sim_time_sec {
                entry.reset_transient_for_map_or_rewind(map_hash, sim_time);
            }
            entry.prev_sim_time_sec = sim_time;
            f(entry)
        })
    }

    /// Executes `f` with read-only access to this world's Wave 14/15 state if present.
    fn with_wave14_state_ref<R>(&self, f: impl FnOnce(Option<&Wave14WorldEntry>) -> R) -> R {
        let key = self.wave14_state_key();
        WAVE14_WORLD_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard
                .get(&key)
                .filter(|entry| entry.is_live_for(&self.mission_turn_in));
            f(live)
        })
    }

    /// Returns the number of live per-world Wave 14/15 runtime entries after pruning dead `Weak`
    /// owners (`UNVERIFIED` diagnostic helper).
    pub fn live_wave14_world_state_entries() -> usize {
        WAVE14_WORLD_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    // -----------------------------------------------------------------------------------------
    // 1. Sanctuary Living World (#1379)
    // -----------------------------------------------------------------------------------------

    /// Lazily initializes Sanctuary hub station anchors, chatter anchors, and Michael Mamaril's
    /// per-visit spawn roll when on `Sanctuary_P` (`UNVERIFIED` host stand-in).
    pub(super) fn ensure_sanctuary_living_world_initialized(&mut self) {
        if !self.is_sanctuary_hub_map() {
            return;
        }
        let already = self.with_wave14_state_ref(|e| e.is_some_and(|st| st.sanctuary_initialized));
        if already {
            return;
        }
        use crate::sanctuary_slice::{SanctuaryHubNpcAnchor, SanctuaryHubNpcKind};
        let mut anchors: Vec<SanctuaryHubNpcAnchor> = Vec::new();
        let mut moxxi_pos = DEFAULT_MOXXI_TIP_JAR_POS;
        let mut slot_pos = DEFAULT_SLOT_MACHINE_POS;
        let mut chest_pos = DEFAULT_GOLDEN_CHEST_POS;
        if let Some(ca) = self.cooked_sanctuary_anchors.as_ref() {
            let mut push_anchor = |kind: SanctuaryHubNpcKind, id: &str, opt: Option<crate::early_campaign::CookedAnchorPose>| {
                if let Some(p) = opt
                    && p.location_uu.iter().all(|c| c.is_finite())
                {
                    anchors.push(SanctuaryHubNpcAnchor {
                        kind,
                        actor_id: id.to_string(),
                        location_uu: [
                            f64::from(p.location_uu[0]),
                            f64::from(p.location_uu[1]),
                            f64::from(p.location_uu[2]),
                        ],
                    });
                }
            };
            push_anchor(SanctuaryHubNpcKind::Marcus, "Marcus_0", ca.marcus);
            push_anchor(SanctuaryHubNpcKind::Moxxi, "Moxxi_0", ca.moxxi);
            push_anchor(SanctuaryHubNpcKind::DrZed, "DrZed_0", ca.zed);
            push_anchor(SanctuaryHubNpcKind::Scooter, "Scooter_0", ca.scooter);
            push_anchor(SanctuaryHubNpcKind::Roland, "Roland_0", ca.roland);
            push_anchor(SanctuaryHubNpcKind::Lilith, "Lilith_0", ca.lilith);
            push_anchor(SanctuaryHubNpcKind::Tannis, "Tannis_0", ca.tannis);
            push_anchor(SanctuaryHubNpcKind::CrazyEarl, "CrazyEarl_0", ca.crazy_earl);
            push_anchor(SanctuaryHubNpcKind::SirHammerlock, "Hammerlock_0", ca.hammerlock);
            push_anchor(SanctuaryHubNpcKind::Claptrap, "Claptrap_0", ca.claptrap);
            if let Some(m) = ca.moxxi
                && m.location_uu.iter().all(|c| c.is_finite())
            {
                moxxi_pos = [m.location_uu[0] + 64.0, m.location_uu[1], m.location_uu[2]];
                slot_pos = [m.location_uu[0] + 190.0, m.location_uu[1] + 90.0, m.location_uu[2]];
            }
        }
        if anchors.is_empty() {
            anchors.push(SanctuaryHubNpcAnchor {
                kind: SanctuaryHubNpcKind::Marcus,
                actor_id: "Marcus_Fallback".to_string(),
                location_uu: [-620.0, 240.0, 64.0],
            });
            anchors.push(SanctuaryHubNpcAnchor {
                kind: SanctuaryHubNpcKind::Moxxi,
                actor_id: "Moxxi_Fallback".to_string(),
                location_uu: [1_120.0, -640.0, 64.0],
            });
            anchors.push(SanctuaryHubNpcAnchor {
                kind: SanctuaryHubNpcKind::DrZed,
                actor_id: "DrZed_Fallback".to_string(),
                location_uu: [-420.0, -520.0, 64.0],
            });
            anchors.push(SanctuaryHubNpcAnchor {
                kind: SanctuaryHubNpcKind::Scooter,
                actor_id: "Scooter_Fallback".to_string(),
                location_uu: [460.0, -860.0, 64.0],
            });
            anchors.push(SanctuaryHubNpcAnchor {
                kind: SanctuaryHubNpcKind::Claptrap,
                actor_id: "Claptrap_Fallback".to_string(),
                location_uu: [220.0, 480.0, 64.0],
            });
        }
        if let Some(cooked_golden) = self.loot_containers.containers().iter().find(|c| {
            c.kind == crate::interact::LootContainerKind::GoldenChest
                && c.pos.iter().all(|v| v.is_finite())
        }) {
            chest_pos = cooked_golden.pos;
        } else if let Some(ft) = self.fast_travel_stations.stations().first()
            && ft.location.iter().all(|c| c.is_finite())
        {
            chest_pos = [ft.location[0] + 160.0, ft.location[1] + 60.0, ft.location[2]];
        }
        let hub_origin = self
            .cooked_sanctuary_anchors
            .as_ref()
            .and_then(|ca| ca.roland.or(ca.moxxi).or(ca.marcus))
            .filter(|p| p.location_uu.iter().all(|c| c.is_finite()))
            .map(|p| {
                [
                    f64::from(p.location_uu[0]),
                    f64::from(p.location_uu[1]),
                    f64::from(p.location_uu[2]),
                ]
            })
            .unwrap_or([0.0, 0.0, 64.0]);
        self.with_wave14_state_mut(|entry| {
            entry.sanctuary_initialized = true;
            entry.sanctuary_chatter_anchors = anchors;
            entry.moxxi_tip_jar_pos = moxxi_pos;
            entry.slot_machine_pos = slot_pos;
            entry.golden_chest_pos = chest_pos;
            entry.sanctuary_hub_origin_uu = hub_origin;
            if !entry.michael_mamaril.is_present() && !entry.michael_mamaril.gift_claimed() {
                let _ = entry.michael_mamaril.roll_visit();
            }
        });
    }

    fn michael_mamaril_world_pos_from_entry(entry: &Wave14WorldEntry) -> Option<[f64; 3]> {
        let spot = entry.michael_mamaril.active_spot()?;
        let pos = [
            entry.sanctuary_hub_origin_uu[0] + spot.offset_hint_uu[0],
            entry.sanctuary_hub_origin_uu[1] + spot.offset_hint_uu[1],
            entry.sanctuary_hub_origin_uu[2] + spot.offset_hint_uu[2],
        ];
        pos.iter().all(|c| c.is_finite()).then_some(pos)
    }

    /// Returns `(moxxi_tip_jar_pos, slot_machine_pos, golden_chest_pos)` when on `Sanctuary_P`,
    /// or `None` on non-Sanctuary maps (`UNVERIFIED` host stand-in).
    pub fn sanctuary_station_positions(&self) -> Option<([f32; 3], [f32; 3], [f32; 3])> {
        if !self.is_sanctuary_hub_map() {
            return None;
        }
        Some(self.with_wave14_state_ref(|e| match e {
            Some(st) if st.sanctuary_initialized => {
                (st.moxxi_tip_jar_pos, st.slot_machine_pos, st.golden_chest_pos)
            }
            _ => (
                DEFAULT_MOXXI_TIP_JAR_POS,
                DEFAULT_SLOT_MACHINE_POS,
                DEFAULT_GOLDEN_CHEST_POS,
            ),
        }))
    }

    /// Returns Michael Mamaril's active Sanctuary world position if spawned on `Sanctuary_P`,
    /// or `None` if absent or on a non-Sanctuary map (`UNVERIFIED` host stand-in).
    pub fn sanctuary_michael_mamaril_world_pos(&self) -> Option<[f64; 3]> {
        if !self.is_sanctuary_hub_map() {
            return None;
        }
        self.with_wave14_state_ref(|e| e.and_then(Self::michael_mamaril_world_pos_from_entry))
    }

    /// Returns the most recent completed or in-flight [`crate::sanctuary_slice::SlotMachineSpinResult`]
    /// on `Sanctuary_P`, or `None` on non-Sanctuary maps (`UNVERIFIED`).
    pub fn sanctuary_slot_machine_last_result(
        &self,
    ) -> Option<crate::sanctuary_slice::SlotMachineSpinResult> {
        if !self.is_sanctuary_hub_map() {
            return None;
        }
        self.with_wave14_state_ref(|e| e.and_then(|st| st.slot_machine.last_result().cloned()))
    }

    /// Public `[E]` interaction dispatch for Sanctuary living-world stations (Moxxi's Tip Jar,
    /// Slot Machine, Golden Chest, Michael Mamaril); returns `false` with zero side-effects on
    /// non-Sanctuary maps (`UNVERIFIED`).
    pub fn try_interact_sanctuary_station(&mut self) -> bool {
        self.try_interact_sanctuary_living_world()
    }

    /// Sets the player's Golden Key balance for Sanctuary's Golden Chest (`UNVERIFIED`).
    pub fn set_golden_keys(&mut self, keys: u32) {
        self.with_wave14_state_mut(|entry| {
            entry.golden_keys = keys;
        });
    }

    /// Returns the player's current Golden Key balance (`UNVERIFIED`).
    pub fn golden_keys(&self) -> u32 {
        self.with_wave14_state_ref(|e| e.map_or(1, |st| st.golden_keys))
    }

    /// Forces Michael Mamaril to spawn at one of his 10 Sanctuary spots (`0..10`) for testing
    /// or hub event wiring (`None` on non-Sanctuary maps; `UNVERIFIED`).
    pub fn force_spawn_michael_mamaril_at_spot(
        &mut self,
        spot_index: u8,
    ) -> Option<crate::sanctuary_slice::MichaelMamarilSpot> {
        if !self.is_sanctuary_hub_map() {
            return None;
        }
        self.ensure_sanctuary_living_world_initialized();
        self.with_wave14_state_mut(|entry| entry.michael_mamaril.force_spawn_at_spot(spot_index))
    }

    /// Returns a read-only summary of all Sanctuary living-world station states (`UNVERIFIED`).
    pub(super) fn sanctuary_living_world_summary(&self) -> SanctuaryLivingWorldSummary {
        let on_sanctuary = self.is_sanctuary_hub_map();
        self.with_wave14_state_ref(|entry_opt| match entry_opt {
            Some(entry) if on_sanctuary => SanctuaryLivingWorldSummary {
                moxxi_cumulative_tipped: entry.moxxi_tip_jar.cumulative_tipped(),
                moxxi_bad_touch_awarded: entry.moxxi_tip_jar.bad_touch_awarded(),
                moxxi_good_touch_count: entry.moxxi_tip_jar.good_touch_count(),
                slot_spin_count: entry.slot_machine.spin_count(),
                slot_locked: entry.slot_machine.is_locked(),
                golden_keys: entry.golden_keys,
                golden_chest_open_count: entry.golden_chest.open_count(),
                golden_chest_phase: entry.golden_chest.phase(),
                michael_present: entry.michael_mamaril.is_present(),
                michael_gift_claimed: entry.michael_mamaril.gift_claimed(),
                michael_spot_index: entry.michael_mamaril.active_spot().map(|s| s.spot_index),
                last_chatter_line: entry
                    .last_chatter_event
                    .as_ref()
                    .map(|e| e.display_line.clone()),
            },
            Some(entry) => SanctuaryLivingWorldSummary {
                moxxi_cumulative_tipped: entry.moxxi_tip_jar.cumulative_tipped(),
                moxxi_bad_touch_awarded: entry.moxxi_tip_jar.bad_touch_awarded(),
                moxxi_good_touch_count: entry.moxxi_tip_jar.good_touch_count(),
                slot_spin_count: 0,
                slot_locked: false,
                golden_keys: entry.golden_keys,
                golden_chest_open_count: 0,
                golden_chest_phase: crate::sanctuary_slice::GoldenChestPhase::Closed,
                michael_present: false,
                michael_gift_claimed: false,
                michael_spot_index: None,
                last_chatter_line: None,
            },
            None => SanctuaryLivingWorldSummary {
                moxxi_cumulative_tipped: 0,
                moxxi_bad_touch_awarded: false,
                moxxi_good_touch_count: 0,
                slot_spin_count: 0,
                slot_locked: false,
                golden_keys: 1,
                golden_chest_open_count: 0,
                golden_chest_phase: crate::sanctuary_slice::GoldenChestPhase::Closed,
                michael_present: false,
                michael_gift_claimed: false,
                michael_spot_index: None,
                last_chatter_line: None,
            },
        })
    }

    /// Returns `(cumulative_tipped, bad_touch_awarded, good_touch_count)` for Moxxi's Tip Jar
    /// (`UNVERIFIED`).
    pub fn sanctuary_moxxi_status(&self) -> (u32, bool, u32) {
        let status = self.sanctuary_living_world_summary();
        (
            status.moxxi_cumulative_tipped,
            status.moxxi_bad_touch_awarded,
            status.moxxi_good_touch_count,
        )
    }

    /// Returns `(spin_count, is_locked)` for Sanctuary's live Slot Machine (`UNVERIFIED`).
    pub fn sanctuary_slot_machine_status(&self) -> (u32, bool) {
        let s = self.sanctuary_living_world_summary();
        (s.slot_spin_count, s.slot_locked)
    }

    /// Returns `(open_count, phase)` for Sanctuary's live Golden Chest (`UNVERIFIED`).
    pub fn sanctuary_golden_chest_status(
        &self,
    ) -> (u32, crate::sanctuary_slice::GoldenChestPhase) {
        let s = self.sanctuary_living_world_summary();
        (s.golden_chest_open_count, s.golden_chest_phase)
    }

    /// Returns `(is_present, gift_claimed, spot_index)` for Michael Mamaril (`UNVERIFIED`).
    pub fn sanctuary_michael_mamaril_status(&self) -> (bool, bool, Option<u8>) {
        let s = self.sanctuary_living_world_summary();
        (s.michael_present, s.michael_gift_claimed, s.michael_spot_index)
    }

    /// Returns the most recent Sanctuary NPC proximity chatter line emitted (`UNVERIFIED`).
    pub fn last_sanctuary_chatter_line(&self) -> Option<String> {
        self.sanctuary_living_world_summary().last_chatter_line
    }

    /// Tips Moxxi's Tip Jar (`$100` Small or `$1,000` Large), deducting cash, playing
    /// [`PlayAudioCue::MoxxiTipChime`], pushing a HUD toast, and awarding Bad Touch (Corrosive
    /// SMG) / Good Touch (Incendiary SMG) on milestones (`UNVERIFIED` host stand-in).
    pub fn try_tip_moxxi_jar(
        &mut self,
        amount: crate::sanctuary_slice::MoxxiTipAmount,
    ) -> crate::sanctuary_slice::MoxxiTipActionResult {
        if !self.is_sanctuary_hub_map() {
            let cumulative_tipped = self.sanctuary_moxxi_status().0;
            return crate::sanctuary_slice::MoxxiTipActionResult {
                accepted: false,
                amount_paid: 0,
                cumulative_tipped,
                gratitude: None,
                toast: "Moxxi's Tip Jar is only available in Sanctuary.".to_string(),
                reward: None,
            };
        }
        self.ensure_sanctuary_living_world_initialized();
        let level = self.player_level.clamp(1, 80);
        let mut cash = self.player_money;
        let (res, jar_pos) = self.with_wave14_state_mut(|entry| {
            let r = entry.moxxi_tip_jar.tip(amount, &mut cash, level);
            (r, entry.moxxi_tip_jar_pos)
        });
        self.player_money = cash;
        if let Some(gratitude) = res.gratitude {
            let line = gratitude.neutral_line();
            self.enqueue_dialog_subtitle(
                "Moxxi",
                line,
                Self::dialog_subtitle_duration_sec(line, None),
            );
            self.push_audio_cue(PlayAudioCue::NpcVoiceMoxxi);
        }
        if res.accepted {
            self.push_audio_cue(PlayAudioCue::MoxxiTipChime);
            self.push_wave14_spatial_audio_cue(PlayAudioCue::MoxxiTipChime, jar_pos, 1_400.0);
            self.set_status_toast(res.toast.clone());
            if let Some(ref reward) = res.reward {
                let title = if reward.is_bad_touch {
                    "Miss Moxxi's Bad Touch"
                } else {
                    "Miss Moxxi's Good Touch"
                };
                let slot = build_synthetic_sanctuary_weapon_slot(
                    title,
                    "Maliwan",
                    WeaponFamily::Smg,
                    "Rare",
                    reward.level,
                    Some(reward.element_name),
                );
                let _ = self.inventory.add_weapon(slot.clone(), &mut self.loadout);
                let drop_pos = [
                    (self.mover.location[0] + 48.0) as f32,
                    self.mover.location[1] as f32,
                    (self.mover.location[2] + 24.0) as f32,
                ];
                let _ = self.spawn_ground_pickup_ballistic(
                    drop_pos,
                    [45.0, 0.0, 150.0],
                    Some((self.mover.location[2] - 42.0) as f32),
                    LootPickupKind::Weapon {
                        slot: Box::new(slot),
                    },
                    None,
                    None,
                );
                let detail = format!("Lv.{} {} SMG", reward.level, reward.element_name);
                let _ = self.push_live_hud_toast_challenge_completed(title, Some(&detail));
            }
        } else {
            self.push_audio_cue(PlayAudioCue::VendorDenied);
            self.set_status_toast(res.toast.clone());
        }
        res
    }

    /// Pulls Moxxi's 3-reel Slot Machine lever, locking the machine through Spinning -> Payout ->
    /// Cooldown -> Idle and playing [`PlayAudioCue::SlotMachineSpin`] (`UNVERIFIED` host stand-in).
    pub fn try_pull_slot_machine(
        &mut self,
    ) -> Result<
        crate::sanctuary_slice::SlotMachineSpinResult,
        crate::sanctuary_slice::SlotMachinePullError,
    > {
        if !self.is_sanctuary_hub_map() {
            return Err(crate::sanctuary_slice::SlotMachinePullError::Busy);
        }
        self.ensure_sanctuary_living_world_initialized();
        let level = self.player_level.clamp(1, 80);
        let mut cash = self.player_money;
        let (res, slot_pos) = self.with_wave14_state_mut(|entry| {
            let r = entry.slot_machine.pull(&mut cash, level);
            (r, entry.slot_machine_pos)
        });
        self.player_money = cash;
        match &res {
            Ok(spin) => {
                self.push_audio_cue(PlayAudioCue::SlotMachineSpin);
                self.push_wave14_spatial_audio_cue(PlayAudioCue::SlotMachineSpin, slot_pos, 1_600.0);
                self.set_status_toast(format!("SLOT MACHINE SPINNING (-${})", spin.cost_paid));
            }
            Err(crate::sanctuary_slice::SlotMachinePullError::InsufficientFunds { required, .. }) => {
                self.push_audio_cue(PlayAudioCue::VendorDenied);
                self.set_status_toast(format!("Slot Machine requires ${required}."));
            }
            Err(crate::sanctuary_slice::SlotMachinePullError::Busy) => {
                self.push_audio_cue(PlayAudioCue::VendorDenied);
            }
        }
        res
    }

    /// Spends 1 Golden Key to open Sanctuary's Golden Chest (`EpicChest_Golden`), playing
    /// [`PlayAudioCue::GoldenChestOpen`] and dispensing a guaranteed level-matched Purple/E-Tech
    /// pair on lid open (`UNVERIFIED` host stand-in).
    pub fn try_open_golden_chest(
        &mut self,
    ) -> Result<
        crate::sanctuary_slice::GoldenChestLootPair,
        crate::sanctuary_slice::GoldenChestOpenError,
    > {
        if !self.is_sanctuary_hub_map() {
            return Err(crate::sanctuary_slice::GoldenChestOpenError::Busy);
        }
        self.ensure_sanctuary_living_world_initialized();
        let level = self.player_level.clamp(1, 80);
        let (res, chest_pos) = self.with_wave14_state_mut(|entry| {
            let mut keys = entry.golden_keys;
            let r = entry.golden_chest.try_open(&mut keys, level);
            entry.golden_keys = keys;
            (r, entry.golden_chest_pos)
        });
        match &res {
            Ok(_) => {
                self.push_audio_cue(PlayAudioCue::GoldenChestOpen);
                self.push_wave14_spatial_audio_cue(
                    PlayAudioCue::GoldenChestOpen,
                    chest_pos,
                    1_800.0,
                );
                self.set_status_toast("GOLDEN CHEST OPENING! (-1 GOLDEN KEY)");
                let _ = self.push_live_hud_toast_challenge_completed(
                    "GOLDEN CHEST OPENED",
                    Some("Purple / E-Tech Pair"),
                );
            }
            Err(crate::sanctuary_slice::GoldenChestOpenError::NoGoldenKeys { .. }) => {
                self.push_audio_cue(PlayAudioCue::VendorDenied);
                self.set_status_toast("Golden Chest requires 1 Golden Key.");
            }
            Err(crate::sanctuary_slice::GoldenChestOpenError::Busy) => {
                self.push_audio_cue(PlayAudioCue::VendorDenied);
            }
        }
        res
    }

    /// Claims Michael Mamaril's once-per-visit Blue+ weapon gift when he is present in Sanctuary
    /// (`UNVERIFIED` host stand-in).
    pub fn try_claim_michael_mamaril_gift(
        &mut self,
    ) -> Option<crate::sanctuary_slice::MichaelMamarilGift> {
        if !self.is_sanctuary_hub_map() {
            return None;
        }
        self.ensure_sanctuary_living_world_initialized();
        let level = self.player_level.clamp(1, 80);
        let fallback_loc = self.mover.location;
        let (gift_opt, spot_pos) = self.with_wave14_state_mut(|entry| {
            let spot_pos =
                Self::michael_mamaril_world_pos_from_entry(entry).unwrap_or(fallback_loc);
            let gift = entry.michael_mamaril.claim_gift(level);
            (gift, spot_pos)
        });
        let gift = gift_opt?;
        let rarity_name = match gift.rarity_tier {
            5.. => "Legendary",
            4 => "Epic",
            _ => "Rare",
        };
        let family = weapon_family_from_label(gift.weapon_family);
        let slot = build_synthetic_sanctuary_weapon_slot(
            &gift.display_label,
            "Dahl",
            family,
            rarity_name,
            gift.level,
            None,
        );
        let _ = self.spawn_ground_pickup_ballistic(
            [
                spot_pos[0] as f32,
                spot_pos[1] as f32,
                (spot_pos[2] + 30.0) as f32,
            ],
            [55.0, 20.0, 160.0],
            Some(spot_pos[2] as f32),
            LootPickupKind::Weapon {
                slot: Box::new(slot),
            },
            None,
            None,
        );
        self.push_audio_cue(PlayAudioCue::MoxxiTipChime);
        self.set_status_toast(format!("Michael Mamaril gifted: {}!", gift.display_label));
        let _ = self.push_live_hud_toast_challenge_completed(
            "MICHAEL MAMARIL GIFT",
            Some(&gift.display_label),
        );
        Some(gift)
    }

    /// Computes a live Sanctuary station interact prompt if the player is standing near and
    /// looking toward Moxxi's Tip Jar, Slot Machine, Golden Chest, or Michael Mamaril
    /// (`UNVERIFIED` host stand-in).
    pub(super) fn sanctuary_living_world_interact_prompt(&self) -> Option<String> {
        if !self.is_sanctuary_hub_map() || !self.mover.location.iter().all(|c| c.is_finite()) {
            return None;
        }
        let loc = self.mover.location;
        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let max_r2 = SANCTUARY_STATION_INTERACT_RADIUS_UU * SANCTUARY_STATION_INTERACT_RADIUS_UU;
        let level = self.player_level.clamp(1, 80);
        // Require the camera to roughly face a station once beyond point-blank (48 uu) so
        // spawning with your back to the Golden Chest never leaks an off-screen `[E]` prompt.
        let is_facing_station = |target: [f64; 3]| -> bool {
            let hx = target[0] - loc[0];
            let hy = target[1] - loc[1];
            let hdist = sqrt_f64(hx * hx + hy * hy);
            if !hdist.is_finite() || hdist <= 48.0 {
                return true;
            }
            let fxy = sqrt_f64(fwd[0] * fwd[0] + fwd[1] * fwd[1]);
            let facing = if fxy > 1e-6 {
                ((hx * fwd[0] + hy * fwd[1]) / (hdist * fxy)) >= 0.45
            } else {
                true
            };
            facing && self.has_clear_los_to_point(eye, [target[0], target[1], target[2] + 36.0])
        };
        self.with_wave14_state_ref(|entry_opt| {
            let entry = entry_opt?;
            if !entry.sanctuary_initialized {
                return None;
            }
            let dist_sq_f32 = |p: [f32; 3]| -> f64 {
                let dx = loc[0] - f64::from(p[0]);
                let dy = loc[1] - f64::from(p[1]);
                let dz = loc[2] - f64::from(p[2]);
                dx * dx + dy * dy + dz * dz
            };
            let mut best: Option<(f64, String)> = None;
            let d_jar = dist_sq_f32(entry.moxxi_tip_jar_pos);
            if d_jar <= max_r2
                && is_facing_station([
                    f64::from(entry.moxxi_tip_jar_pos[0]),
                    f64::from(entry.moxxi_tip_jar_pos[1]),
                    f64::from(entry.moxxi_tip_jar_pos[2]),
                ])
            {
                best = Some((d_jar, "[E] TIP MOXXI ($100)".to_string()));
            }
            let d_slot = dist_sq_f32(entry.slot_machine_pos);
            if d_slot <= max_r2
                && best.as_ref().is_none_or(|(bd, _)| d_slot < *bd)
                && is_facing_station([
                    f64::from(entry.slot_machine_pos[0]),
                    f64::from(entry.slot_machine_pos[1]),
                    f64::from(entry.slot_machine_pos[2]),
                ])
            {
                let cost = crate::sanctuary_slice::SlotMachineState::cost_for_level(level);
                let label = if entry.slot_machine.is_locked() {
                    "SLOT MACHINE SPINNING...".to_string()
                } else {
                    format!("[E] PULL SLOT MACHINE (${cost})")
                };
                best = Some((d_slot, label));
            }
            let golden_chest_already_opened = self.loot_containers.containers().iter().any(|c| {
                c.kind == crate::interact::LootContainerKind::GoldenChest
                    && !matches!(c.state, crate::interact::LootContainerOpenState::Closed)
            });
            let d_chest = dist_sq_f32(entry.golden_chest_pos);
            if !golden_chest_already_opened
                && d_chest <= max_r2
                && best.as_ref().is_none_or(|(bd, _)| d_chest < *bd)
                && is_facing_station([
                    f64::from(entry.golden_chest_pos[0]),
                    f64::from(entry.golden_chest_pos[1]),
                    f64::from(entry.golden_chest_pos[2]),
                ])
            {
                let key_word = if entry.golden_keys == 1 { "KEY" } else { "KEYS" };
                best = Some((
                    d_chest,
                    format!("[E] OPEN GOLDEN CHEST ({} {key_word})", entry.golden_keys),
                ));
            }
            if let Some(mike_pos) = Self::michael_mamaril_world_pos_from_entry(entry)
                && !entry.michael_mamaril.gift_claimed()
            {
                let dx = loc[0] - mike_pos[0];
                let dy = loc[1] - mike_pos[1];
                let dz = loc[2] - mike_pos[2];
                let d_mike = dx * dx + dy * dy + dz * dz;
                if d_mike <= max_r2
                    && best.as_ref().is_none_or(|(bd, _)| d_mike < *bd)
                    && is_facing_station(mike_pos)
                {
                    best = Some((d_mike, "[E] TALK TO MICHAEL MAMARIL".to_string()));
                }
            }
            best.map(|(_, prompt)| prompt)
        })
    }

    /// Attempts `[E]` interaction with the nearest Sanctuary living-world station in range
    /// (Moxxi's Tip Jar, Slot Machine, Golden Chest, or Michael Mamaril; `UNVERIFIED`).
    pub(super) fn try_interact_sanctuary_living_world(&mut self) -> bool {
        if !self.is_sanctuary_hub_map() || !self.mover.location.iter().all(|c| c.is_finite()) {
            return false;
        }
        self.ensure_sanctuary_living_world_initialized();
        let loc = self.mover.location;
        let max_r2 = SANCTUARY_STATION_INTERACT_RADIUS_UU * SANCTUARY_STATION_INTERACT_RADIUS_UU;
        #[derive(Clone, Copy)]
        enum StationKind {
            TipJar,
            SlotMachine,
            GoldenChest,
            MichaelMamaril,
        }
        let target = self.with_wave14_state_ref(|entry_opt| {
            let entry = entry_opt?;
            let dist_sq_f32 = |p: [f32; 3]| -> f64 {
                let dx = loc[0] - f64::from(p[0]);
                let dy = loc[1] - f64::from(p[1]);
                let dz = loc[2] - f64::from(p[2]);
                dx * dx + dy * dy + dz * dz
            };
            let mut best: Option<(f64, StationKind)> = None;
            let d_jar = dist_sq_f32(entry.moxxi_tip_jar_pos);
            if d_jar <= max_r2 {
                best = Some((d_jar, StationKind::TipJar));
            }
            let d_slot = dist_sq_f32(entry.slot_machine_pos);
            if d_slot <= max_r2 && best.as_ref().is_none_or(|(bd, _)| d_slot < *bd) {
                best = Some((d_slot, StationKind::SlotMachine));
            }
            let d_chest = dist_sq_f32(entry.golden_chest_pos);
            if d_chest <= max_r2 && best.as_ref().is_none_or(|(bd, _)| d_chest < *bd) {
                best = Some((d_chest, StationKind::GoldenChest));
            }
            if let Some(mike_pos) = Self::michael_mamaril_world_pos_from_entry(entry)
                && !entry.michael_mamaril.gift_claimed()
            {
                let dx = loc[0] - mike_pos[0];
                let dy = loc[1] - mike_pos[1];
                let dz = loc[2] - mike_pos[2];
                let d_mike = dx * dx + dy * dy + dz * dz;
                if d_mike <= max_r2 && best.as_ref().is_none_or(|(bd, _)| d_mike < *bd) {
                    best = Some((d_mike, StationKind::MichaelMamaril));
                }
            }
            best.map(|(_, k)| k)
        });
        match target {
            Some(StationKind::TipJar) => {
                let amt = if self.held.fast {
                    crate::sanctuary_slice::MoxxiTipAmount::Large
                } else {
                    crate::sanctuary_slice::MoxxiTipAmount::Small
                };
                let _ = self.try_tip_moxxi_jar(amt);
                true
            }
            Some(StationKind::SlotMachine) => {
                let _ = self.try_pull_slot_machine();
                true
            }
            Some(StationKind::GoldenChest) => {
                let _ = self.try_open_golden_chest();
                true
            }
            Some(StationKind::MichaelMamaril) => self.try_claim_michael_mamaril_gift().is_some(),
            None => false,
        }
    }

    /// Advances Sanctuary living-world station state machines (Moxxi's Tip Jar cooldowns, Slot
    /// Machine reel spin/payout/Triple Psycho grenade drop, Golden Chest lid open -> Purple/E-Tech
    /// pair spawn, and NPC proximity chatter greetings) on each fixed tick (`UNVERIFIED`).
    pub(super) fn step_sanctuary_living_world(&mut self, dt_sec: f32) {
        if !self.is_sanctuary_hub_map() || !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        let dt_sec = dt_sec.min(0.25);
        self.ensure_sanctuary_living_world_initialized();
        let can_chatter = self.host_down.phase() == DownPhase::Alive
            && !self.front_end_menu.open
            && !self.pause_menu.open
            && !self.inventory.is_open()
            && !self.vendors.is_open()
            && !self.fast_travel_menu.open
            && self.mover.location.iter().all(|c| c.is_finite());
        let player_loc = self.mover.location;
        let (slot_events, chest_events, chatter_ev, slot_pos, chest_pos) =
            self.with_wave14_state_mut(|entry| {
                entry.moxxi_tip_jar.step(dt_sec);
                let s_evs = entry.slot_machine.step(dt_sec);
                let c_evs = entry.golden_chest.step(dt_sec);
                entry.npc_chatter.step(dt_sec);
                let chatter = if can_chatter {
                    let ev = entry
                        .npc_chatter
                        .poll_nearest_proximity(player_loc, &entry.sanctuary_chatter_anchors);
                    if let Some(ref e) = ev {
                        entry.last_chatter_event = Some(e.clone());
                    }
                    ev
                } else {
                    None
                };
                (
                    s_evs,
                    c_evs,
                    chatter,
                    entry.slot_machine_pos,
                    entry.golden_chest_pos,
                )
            });

        // Resolve Slot Machine payouts (Cash, Eridium, Gear, Triple Psycho Live Grenade Hazard).
        for ev in slot_events {
            if let crate::sanctuary_slice::SlotMachineEvent::PayoutTriggered(res) = ev {
                use crate::sanctuary_slice::SlotPayoutKind;
                self.set_status_toast(res.toast.clone());
                match res.payout {
                    SlotPayoutKind::CashSmall { amount } => {
                        self.player_money = self.player_money.saturating_add(amount);
                        self.push_audio_cue(PlayAudioCue::PickupCash);
                    }
                    SlotPayoutKind::CashMedium { amount } | SlotPayoutKind::CashJackpot { amount } => {
                        self.player_money = self.player_money.saturating_add(amount);
                        self.push_audio_cue(PlayAudioCue::SlotMachineJackpot);
                        self.push_wave14_spatial_audio_cue(
                            PlayAudioCue::SlotMachineJackpot,
                            slot_pos,
                            1_800.0,
                        );
                        let _ = self.push_live_hud_toast_challenge_completed(
                            "SLOT JACKPOT",
                            Some(&format!("+${amount}")),
                        );
                    }
                    SlotPayoutKind::EridiumSingle { bars }
                    | SlotPayoutKind::EridiumDouble { bars }
                    | SlotPayoutKind::EridiumTriple { bars } => {
                        self.player_eridium = self.player_eridium.saturating_add(bars);
                        let _ = self.push_live_hud_toast_eridium(bars);
                        if bars >= 4 {
                            self.push_audio_cue(PlayAudioCue::SlotMachineJackpot);
                            self.push_wave14_spatial_audio_cue(
                                PlayAudioCue::SlotMachineJackpot,
                                slot_pos,
                                1_800.0,
                            );
                        } else {
                            self.push_audio_cue(PlayAudioCue::PickupCash);
                        }
                    }
                    SlotPayoutKind::GearWhite { level, .. }
                    | SlotPayoutKind::GearGreen { level, .. }
                    | SlotPayoutKind::GearBlue { level, .. }
                    | SlotPayoutKind::GearPurple { level, .. }
                    | SlotPayoutKind::GearLegendary { level, .. } => {
                        let (rarity_name, is_jackpot) = match res.payout {
                            SlotPayoutKind::GearLegendary { .. } => ("Legendary", true),
                            SlotPayoutKind::GearPurple { .. } => ("Epic", true),
                            SlotPayoutKind::GearBlue { .. } => ("Rare", true),
                            SlotPayoutKind::GearGreen { .. } => ("Uncommon", false),
                            _ => ("Common", false),
                        };
                        let slot = build_synthetic_sanctuary_weapon_slot(
                            &format!("Moxxi Slot {rarity_name} Repeater"),
                            "Jakobs",
                            WeaponFamily::Pistol,
                            rarity_name,
                            level,
                            None,
                        );
                        let drop_pos = [slot_pos[0], slot_pos[1], slot_pos[2] + 36.0];
                        let _ = self.spawn_ground_pickup_ballistic(
                            drop_pos,
                            [-65.0, 20.0, 175.0],
                            Some(slot_pos[2]),
                            LootPickupKind::Weapon {
                                slot: Box::new(slot),
                            },
                            None,
                            None,
                        );
                        if is_jackpot {
                            self.push_audio_cue(PlayAudioCue::SlotMachineJackpot);
                            self.push_wave14_spatial_audio_cue(
                                PlayAudioCue::SlotMachineJackpot,
                                slot_pos,
                                1_800.0,
                            );
                        }
                    }
                    SlotPayoutKind::LiveGrenadeHazard {
                        fuse_sec,
                        damage_hint,
                    } => {
                        let spawn_origin = [slot_pos[0], slot_pos[1], slot_pos[2] + 44.0];
                        let vel = [0.0_f32, 0.0_f32, 110.0_f32];
                        let _ = self.enemy_grenade_pool.throw_boss_bonus_package(
                            spawn_origin,
                            vel,
                            damage_hint as f32,
                            280.0,
                            fuse_sec.clamp(0.4, 5.0),
                            1,
                        );
                        self.push_audio_cue(PlayAudioCue::GrenadeThrow);
                        self.add_wave14_explosion_trauma(120.0, 480.0, 0.35);
                    }
                    SlotPayoutKind::Miss => {}
                }
            }
        }

        // Resolve Golden Chest lid open -> spawn guaranteed Purple / E-Tech loot pair.
        for ev in chest_events {
            if let crate::sanctuary_slice::GoldenChestEvent::LidOpened { loot } = ev {
                for (idx, desc) in [&loot.slot_a, &loot.slot_b].into_iter().enumerate() {
                    let rarity_name = match desc.rarity {
                        crate::sanctuary_slice::GoldenChestRarityRoll::ETech => "E-Tech",
                        crate::sanctuary_slice::GoldenChestRarityRoll::Purple => "Epic",
                    };
                    let family = weapon_family_from_label(desc.weapon_family);
                    let title = format!("Golden Chest {rarity_name} {}", desc.weapon_family);
                    let slot = build_synthetic_sanctuary_weapon_slot(
                        &title,
                        "Hyperion",
                        family,
                        rarity_name,
                        desc.level,
                        Some("shock"),
                    );
                    let offset = if idx == 0 { -22.0_f32 } else { 22.0_f32 };
                    let drop_pos = [chest_pos[0] + offset, chest_pos[1], chest_pos[2] + 36.0];
                    let _ = self.spawn_ground_pickup_ballistic(
                        drop_pos,
                        [offset * 2.5, 45.0, 170.0],
                        Some(chest_pos[2]),
                        LootPickupKind::Weapon {
                            slot: Box::new(slot),
                        },
                        None,
                        None,
                    );
                }
            }
        }

        // Deliver NPC proximity chatter greeting subtitle & voice cue.
        if let Some(ev) = chatter_ev {
            let (speaker, voice_cue) = sanctuary_npc_display_and_voice(ev.npc);
            let dur = Self::dialog_subtitle_duration_sec(&ev.display_line, None);
            self.enqueue_dialog_subtitle(speaker, ev.display_line, dur);
            if let Some(cue) = voice_cue {
                self.push_audio_cue(cue);
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // 2. 3D World-Space Mission Markers (#1376)
    // -----------------------------------------------------------------------------------------

    /// Returns `true` when a [`CampaignMissionRunner`] NPC marker must be skipped: non-finite
    /// coordinates, unhydrated `[0.0, 0.0, 0.0]` origin markers, or (when an
    /// [`EarlyCampaignController`] is active) XY-origin placeholders (`[0.0, 0.0, z]`, such as
    /// default `my_first_gun`'s `[0.0, 0.0, 120.0]` 546 m phantom on cooked `Glacial_P`) and
    /// missions/actors already owned by `early_campaign` (`UNVERIFIED` host guard).
    pub(super) fn should_skip_campaign_npc_marker(
        &self,
        npc: &crate::sanctuary_slice::NpcWorldMarker,
    ) -> bool {
        if !npc.location_uu.iter().all(|c| c.is_finite()) {
            return true;
        }
        if npc.location_uu.iter().all(|c| c.abs() <= 1.0e-3) {
            return true;
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            let at_xy_origin =
                npc.location_uu[0].abs() <= 1.0e-3 && npc.location_uu[1].abs() <= 1.0e-3;
            if at_xy_origin || ec.owns_campaign_npc_marker(&npc.mission_id, &npc.npc_name) {
                return true;
            }
        }
        false
    }

    /// Extracts live 3D world-space mission markers (`AvailableGiver` `!`, `ReadyTurnIn` `?`,
    /// `ActiveObjective`) from active campaign missions, Sanctuary Fire Mission, and Early
    /// Campaign objective beacons (`UNVERIFIED` host stand-in).
    pub(super) fn collect_world_mission_markers(
        &mut self,
        eye: [f32; 3],
        early_tracker: Option<&MissionTrackerState>,
    ) -> Vec<crate::overlay::WorldMissionMarker> {
        use crate::overlay::{
            MAX_WORLD_MISSION_MARKERS, WorldMissionMarker, WorldMissionMarkerKind,
        };
        if self
            .early_campaign
            .as_ref()
            .is_some_and(EarlyCampaignController::should_suppress_world_mission_markers)
        {
            self.with_wave14_state_mut(|entry| {
                entry.last_world_mission_markers.clear();
            });
            return Vec::new();
        }
        let mut out: Vec<WorldMissionMarker> = Vec::new();
        if !eye.iter().all(|c| c.is_finite()) {
            return out;
        }
        let bob_phase = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let dist_from_eye = |p: [f32; 3]| -> f32 {
            let dx = f64::from(p[0]) - f64::from(eye[0]);
            let dy = f64::from(p[1]) - f64::from(eye[1]);
            let dz = f64::from(p[2]) - f64::from(eye[2]);
            let d2 = dx * dx + dy * dy + dz * dz;
            if d2.is_finite() { sqrt_f64(d2) as f32 } else { 0.0 }
        };

        // 1. CampaignMissionRunner NPC `!` (AvailableGiver) & `?` (ReadyTurnIn) markers.
        for npc in self.campaign_missions.npc_markers_for_map(&self.map_label) {
            if out.len() >= MAX_WORLD_MISSION_MARKERS {
                break;
            }
            if self.should_skip_campaign_npc_marker(&npc) {
                continue;
            }
            let pos = [
                npc.location_uu[0] as f32,
                npc.location_uu[1] as f32,
                npc.location_uu[2] as f32 + 105.0,
            ];
            let kind = match npc.kind {
                crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                    WorldMissionMarkerKind::AvailableGiver
                }
                crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                    WorldMissionMarkerKind::ReadyTurnIn
                }
            };
            out.push(WorldMissionMarker::new(
                pos,
                kind,
                dist_from_eye(pos),
                Some(npc.npc_name),
                bob_phase,
            ));
        }

        // 2. Sanctuary Fire Mission giver/turn-in & objective waypoint.
        if let Some(sm) = self.sanctuary_mission.as_ref()
            && out.len() < MAX_WORLD_MISSION_MARKERS
        {
            let marcus_loc = sm.giver_location();
            let marker_opt = match sm.stage() {
                SanctuaryFireMissionStage::NotStarted => Some((
                    [
                        marcus_loc[0] as f32,
                        marcus_loc[1] as f32,
                        marcus_loc[2] as f32 + 105.0,
                    ],
                    WorldMissionMarkerKind::AvailableGiver,
                    "MARCUS",
                )),
                SanctuaryFireMissionStage::ReadyToTurnIn => Some((
                    [
                        marcus_loc[0] as f32,
                        marcus_loc[1] as f32,
                        marcus_loc[2] as f32 + 105.0,
                    ],
                    WorldMissionMarkerKind::ReadyTurnIn,
                    "MARCUS",
                )),
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => Some((
                    [
                        DEFAULT_RANGE_CENTER[0] as f32,
                        DEFAULT_RANGE_CENTER[1] as f32,
                        DEFAULT_RANGE_CENTER[2] as f32 + 95.0,
                    ],
                    WorldMissionMarkerKind::ActiveObjective,
                    "FIRING RANGE",
                )),
                SanctuaryFireMissionStage::Complete => None,
            };
            if let Some((pos, kind, label)) = marker_opt
                && pos.iter().all(|c| c.is_finite())
            {
                out.push(WorldMissionMarker::new(
                    pos,
                    kind,
                    dist_from_eye(pos),
                    Some(label.to_string()),
                    bob_phase,
                ));
            }
        }

        // 3. Wave 16 (#1390) 4-map First-Hour chapter 3D mission markers + EarlyCampaign beacons.
        if let Some(ec) = self.early_campaign.as_ref() {
            for marker in ec.active_chapter_world_mission_markers(eye, bob_phase) {
                if out.len() >= MAX_WORLD_MISSION_MARKERS {
                    break;
                }
                if marker.world_pos.iter().all(|c| c.is_finite()) {
                    out.push(marker);
                }
            }
            let is_turn_in = early_tracker.is_some_and(|t| t.turn_in);
            let default_label = early_tracker
                .map(|t| t.mission.clone())
                .filter(|s| !s.trim().is_empty());
            for beacon in ec.world_objective_beacons() {
                if out.len() >= MAX_WORLD_MISSION_MARKERS {
                    break;
                }
                if !beacon.position.iter().all(|c| c.is_finite()) {
                    continue;
                }
                let pos = [beacon.position[0], beacon.position[1], beacon.position[2] + 92.0];
                let already_near = out.iter().any(|m| {
                    let dx = m.world_pos[0] - pos[0];
                    let dy = m.world_pos[1] - pos[1];
                    dx * dx + dy * dy < 64.0 * 64.0
                });
                if already_near {
                    continue;
                }
                let kind = if is_turn_in {
                    WorldMissionMarkerKind::ReadyTurnIn
                } else {
                    WorldMissionMarkerKind::ActiveObjective
                };
                out.push(WorldMissionMarker::new(
                    pos,
                    kind,
                    dist_from_eye(pos),
                    default_label.clone(),
                    bob_phase,
                ));
            }
        }

        self.with_wave14_state_mut(|entry| {
            entry.last_world_mission_markers = out.clone();
        });
        out
    }

    /// Returns the most recently extracted 3D [`crate::overlay::WorldMissionMarker`]s (`UNVERIFIED`).
    pub fn last_world_mission_markers(&self) -> Vec<crate::overlay::WorldMissionMarker> {
        self.with_wave14_state_ref(|e| {
            e.map(|st| st.last_world_mission_markers.clone())
                .unwrap_or_default()
        })
    }

    // -----------------------------------------------------------------------------------------
    // 3. Enemy Elemental Death FX & Hit-Flinch / Collapse Anims (#1377 + #1382)
    // -----------------------------------------------------------------------------------------

    /// Records a live enemy hit into [`crate::anim::pawns::EnemyHitFlinchState`] (`CritHeadSnap`,
    /// `TorsoFlinch`, `StaggerBackward`, `StaggerSide`) and [`crate::story_actors::EnemyHitReactionFlash`],
    /// queueing a bounded bridge event for [`PlayDrawer`] (`UNVERIFIED` host stand-in).
    pub(super) fn record_wave14_enemy_hit(
        &mut self,
        actor_id: &str,
        hit_dir_local: [f32; 3],
        is_crit: bool,
        heavy_stagger: bool,
        element: Option<crate::vfx::ElementalDeathKind>,
    ) {
        if actor_id.trim().is_empty() {
            return;
        }
        let kind = if is_crit {
            crate::anim::pawns::EnemyHitReactionKind::CritHeadSnap
        } else if heavy_stagger {
            if hit_dir_local[1].abs() > hit_dir_local[0].abs() * 1.1 {
                crate::anim::pawns::EnemyHitReactionKind::StaggerSide
            } else {
                crate::anim::pawns::EnemyHitReactionKind::StaggerBackward
            }
        } else {
            crate::anim::pawns::EnemyHitReactionKind::TorsoFlinch
        };
        let strength = if is_crit {
            1.0
        } else if heavy_stagger {
            0.88
        } else {
            0.65
        };
        let id_owned = actor_id.to_string();
        self.with_wave14_state_mut(|entry| {
            if entry.enemy_hit_flinches.len() >= MAX_WAVE14_TRACKED_ACTORS
                && !entry.enemy_hit_flinches.contains_key(&id_owned)
                && let Some(oldest) = entry.enemy_hit_flinches.keys().next().cloned()
            {
                entry.enemy_hit_flinches.remove(&oldest);
            }
            let flinch = entry
                .enemy_hit_flinches
                .entry(id_owned.clone())
                .or_insert_with(crate::anim::pawns::EnemyHitFlinchState::new);
            let _ = flinch.trigger(kind, hit_dir_local, strength);

            if entry.enemy_hit_flashes.len() >= MAX_WAVE14_TRACKED_ACTORS
                && !entry.enemy_hit_flashes.contains_key(&id_owned)
                && let Some(oldest) = entry.enemy_hit_flashes.keys().next().cloned()
            {
                entry.enemy_hit_flashes.remove(&oldest);
            }
            entry.enemy_hit_flashes.insert(
                id_owned.clone(),
                crate::story_actors::EnemyHitReactionFlash::trigger(
                    hit_dir_local,
                    is_crit,
                    element.map(crate::vfx::ElementalDeathKind::rim_color_rgb),
                ),
            );
            if entry.pending_enemy_hit_reactions.len() >= MAX_WAVE14_ENEMY_HITS {
                entry.pending_enemy_hit_reactions.pop_front();
            }
            entry.pending_enemy_hit_reactions.push_back(Wave14EnemyHitEvent {
                actor_id: id_owned,
                kind,
                hit_dir_local,
                strength,
                is_crit,
                element,
            });
        });
    }

    /// Records a live enemy kill into [`crate::story_actors::ElementalDeathDissolveState`] (for
    /// elemental deaths) and [`crate::anim::pawns::ElementalAgonyState`], queueing a bounded
    /// [`Wave14ElementalDeathEvent`] for [`VfxState::spawn_elemental_death_fx`] (`UNVERIFIED`).
    pub(super) fn record_wave14_enemy_kill(
        &mut self,
        actor_id: &str,
        origin_uu: [f32; 3],
        death_kind: Option<crate::vfx::ElementalDeathKind>,
        hit_dir_local: [f32; 3],
        scale: f32,
        boss_choreo_kind: Option<crate::anim::pawns::FirstHourBossKind>,
    ) {
        if actor_id.trim().is_empty() || !origin_uu.iter().all(|c| c.is_finite()) {
            return;
        }
        let safe_scale = if scale.is_finite() && scale > 0.0 {
            scale.clamp(0.4, 3.0)
        } else {
            1.0
        };
        let collapse_style = death_kind_to_collapse_style(death_kind);
        let id_owned = actor_id.to_string();
        self.with_wave14_state_mut(|entry| {
            if let Some(dk) = death_kind {
                if entry.enemy_death_dissolves.len() >= MAX_WAVE14_TRACKED_ACTORS
                    && !entry.enemy_death_dissolves.contains_key(&id_owned)
                    && let Some(oldest) = entry.enemy_death_dissolves.keys().next().cloned()
                {
                    entry.enemy_death_dissolves.remove(&oldest);
                }
                entry.enemy_death_dissolves.insert(
                    id_owned.clone(),
                    crate::story_actors::ElementalDeathDissolveState::new(dk),
                );
            }
            if entry.enemy_agony_collapses.len() >= MAX_WAVE14_TRACKED_ACTORS
                && !entry.enemy_agony_collapses.contains_key(&id_owned)
                && let Some(oldest) = entry.enemy_agony_collapses.keys().next().cloned()
            {
                entry.enemy_agony_collapses.remove(&oldest);
            }
            let agony = entry
                .enemy_agony_collapses
                .entry(id_owned.clone())
                .or_insert_with(crate::anim::pawns::ElementalAgonyState::new);
            let _ = agony.trigger(collapse_style, hit_dir_local);
            if let Some(bk) = boss_choreo_kind {
                let choreo = entry
                    .boss_choreo
                    .entry(id_owned.clone())
                    .or_insert_with(|| crate::anim::pawns::BossChoreoBlendState::new(bk));
                let _ = choreo.transition_to(crate::anim::pawns::BossChoreoAnimState::Defeated);
            }
            if entry.pending_elemental_deaths.len() >= MAX_WAVE14_ELEMENTAL_DEATHS {
                entry.pending_elemental_deaths.pop_front();
            }
            entry.pending_elemental_deaths.push_back(Wave14ElementalDeathEvent {
                actor_id: id_owned,
                origin_uu,
                kind: death_kind,
                collapse_style,
                scale: safe_scale,
                hit_dir_local,
            });
        });
    }

    /// Advances all active Wave 14/15 enemy hit-flinch, flash, elemental dissolve, agony collapse,
    /// and boss choreography timers by `dt_sec`, pruning finished entries (`UNVERIFIED`).
    pub(super) fn step_wave14_combat_reactions(&mut self, dt_sec: f32) {
        if !dt_sec.is_finite() || dt_sec <= 0.0 {
            return;
        }
        self.with_wave14_state_mut(|entry| {
            entry.enemy_hit_flinches.retain(|_, flinch| {
                let _ = flinch.tick(dt_sec);
                flinch.is_active()
            });
            entry.enemy_hit_flashes.retain(|_, flash| {
                flash.advance(dt_sec);
                flash.is_active()
            });
            entry.enemy_death_dissolves.retain(|_, dissolve| {
                let _ = dissolve.advance(dt_sec);
                !dissolve.is_complete()
            });
            entry.enemy_agony_collapses.retain(|_, agony| {
                let sample = agony.tick(dt_sec);
                !sample.complete
            });
            for choreo in entry.boss_choreo.values_mut() {
                let _ = choreo.tick(dt_sec);
            }
        });
    }

    /// Queries the combined active Wave 14/15 hit-flinch, emissive flash, elemental dissolve, and
    /// agony collapse visual/pose modifier for `actor_id` (`UNVERIFIED`).
    pub(super) fn wave14_actor_visual_mod(&self, actor_id: &str) -> Wave14ActorVisualMod {
        self.with_wave14_state_ref(|entry_opt| {
            let Some(entry) = entry_opt else {
                return Wave14ActorVisualMod::default();
            };
            let mut m = Wave14ActorVisualMod::default();
            if let Some(flinch) = entry.enemy_hit_flinches.get(actor_id)
                && flinch.is_active()
            {
                let s = flinch.sample();
                let deg = s.angle_rad.to_degrees();
                m.pitch_deg_add += deg * (-s.dir_xy[0]);
                m.roll_deg_add += deg * s.dir_xy[1];
            }
            if let Some(flash) = entry.enemy_hit_flashes.get(actor_id)
                && flash.is_active()
            {
                let rgb = flash.emissive_boost_rgb();
                m.emissive_add[0] += rgb[0];
                m.emissive_add[1] += rgb[1];
                m.emissive_add[2] += rgb[2];
                let off = flash.flinch_offset();
                m.pos_offset_uu[0] += off[0];
                m.pos_offset_uu[1] += off[1];
                m.pos_offset_uu[2] += off[2];
            }
            if let Some(dissolve) = entry.enemy_death_dissolves.get(actor_id) {
                let (rim, alpha) = dissolve.to_dissolve_uniforms();
                m.emissive_add[0] += rim[0] * rim[3];
                m.emissive_add[1] += rim[1] * rim[3];
                m.emissive_add[2] += rim[2] * rim[3];
                if alpha <= 0.01 {
                    m.dissolved_out = true;
                }
            }
            if let Some(agony) = entry.enemy_agony_collapses.get(actor_id) {
                let s = agony.sample();
                m.pitch_deg_add += s.spine_hunch_rad.to_degrees();
                m.roll_deg_add += s.tremor_offset_rad.to_degrees();
                m.pos_offset_uu[0] += s.knockback_offset_local_uu[0];
                m.pos_offset_uu[1] += s.knockback_offset_local_uu[1];
                m.pos_offset_uu[2] += s.knockback_offset_local_uu[2];
            }
            m
        })
    }

    /// Diagnostic counts `(active_flinches, active_dissolves, active_agonies, pending_deaths)`
    /// for headless E2E verification (`UNVERIFIED`).
    pub fn wave14_enemy_reaction_counts(&self) -> (usize, usize, usize, usize) {
        self.with_wave14_state_ref(|e| {
            e.map_or((0, 0, 0, 0), |st| {
                (
                    st.enemy_hit_flinches.len(),
                    st.enemy_death_dissolves.len(),
                    st.enemy_agony_collapses.len(),
                    st.pending_elemental_deaths.len(),
                )
            })
        })
    }

    // -----------------------------------------------------------------------------------------
    // 4. 3D Occluded Spatial Audio Queue (#1380)
    // -----------------------------------------------------------------------------------------

    /// Enqueues a 3D spatial audio cue to be routed through
    /// `PlayAudioBridge::trigger_cue_3d_with_sound_volumes` on [`PlayDrawer`] (`UNVERIFIED`).
    pub(super) fn push_wave14_spatial_audio_cue(
        &mut self,
        cue: PlayAudioCue,
        world_pos: [f32; 3],
        max_dist_uu: f32,
    ) {
        if !world_pos.iter().all(|c| c.is_finite()) || !max_dist_uu.is_finite() || max_dist_uu <= 0.0 {
            return;
        }
        self.with_wave14_state_mut(|entry| {
            if entry.pending_spatial_audio_cues.len() >= MAX_WAVE14_SPATIAL_AUDIO_CUES {
                entry.pending_spatial_audio_cues.pop_front();
            }
            entry.pending_spatial_audio_cues.push_back(Wave14SpatialAudioCue {
                cue,
                world_pos,
                max_dist_uu,
            });
        });
    }

    /// Tracks Captain Flynt's deck-grate flame rising edge so `PlayAudioCue::FlyntFlameGrateWhoosh`
    /// fires cleanly in 3D via `trigger_cue_3d_with_sound_volumes` (`UNVERIFIED`).
    pub(super) fn notify_flynt_flame_grate_active(&mut self, active: bool, grate_center: [f32; 3]) {
        let rising = self.with_wave14_state_mut(|entry| {
            let was = entry.flynt_grate_was_active;
            entry.flynt_grate_was_active = active;
            active && !was
        });
        if rising {
            self.push_audio_cue(PlayAudioCue::FlyntFlameGrateWhoosh);
            self.push_wave14_spatial_audio_cue(
                PlayAudioCue::FlyntFlameGrateWhoosh,
                grate_center,
                3_000.0,
            );
        }
    }

    // -----------------------------------------------------------------------------------------
    // 5. Viewmodel Feel (#1378), Camera Trauma / FOV / Jump-Assist / Footsteps (#1385),
    //    First-Hour Boss Drops (#1386) & Boss Titlecard Timeline (#1387)
    // -----------------------------------------------------------------------------------------

    /// Requests a smooth stow -> swap -> raise draw transition in [`crate::viewmodel::WeaponDrawState`]
    /// when equipping or switching weapons (`UNVERIFIED` host feel).
    pub(super) fn on_wave14_weapon_switch(&mut self, family: WeaponFamily) {
        let vm_class = crate::viewmodel::WeaponViewmodelClass::from_family(family);
        self.with_wave14_state_mut(|entry| {
            entry.weapon_draw.request_switch(vm_class);
            entry.weapon_draw_began_pending = true;
        });
    }

    /// Advances [`crate::viewmodel::WeaponDrawState`], [`crate::viewmodel::SprintTiltController`],
    /// [`crate::viewmodel::evaluate_ads_sway_and_breathing`], and
    /// [`crate::viewmodel::evaluate_reload_cadence_pose`], returning combined bounded pose offsets
    /// `(pos_uu, rot_rad)` (`UNVERIFIED` host feel).
    pub(super) fn step_wave14_viewmodel_feel(
        &mut self,
        dt_sec: f32,
        family: WeaponFamily,
        is_scoped: bool,
        ads_blend: f32,
        walk_blend: f32,
        sprinting: bool,
        firing_now: bool,
        reload_progress: Option<f32>,
    ) -> ([f32; 3], [f32; 3]) {
        let vm_class = crate::viewmodel::WeaponViewmodelClass::from_family(family);
        let t = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        self.with_wave14_state_mut(|entry| {
            let _ = entry.weapon_draw.step(dt_sec);
            let (draw_p, draw_r) = entry.weapon_draw.pose_offset();
            let tilt_blend = entry
                .sprint_tilt
                .step(dt_sec, sprinting, ads_blend, firing_now);
            let (tilt_p, tilt_r) = crate::viewmodel::evaluate_sprint_tilt_pose(
                vm_class, tilt_blend, ads_blend, firing_now, t,
            );
            let sway = crate::viewmodel::evaluate_ads_sway_and_breathing(
                vm_class, is_scoped, ads_blend, walk_blend, t,
            );
            entry.last_ads_sway = Some(sway);
            let reload_cadence = reload_progress
                .map(|p| crate::viewmodel::evaluate_reload_cadence_pose(vm_class, p));
            entry.last_reload_cadence = reload_cadence;
            let (rel_p, rel_r) = reload_cadence.map_or(([0.0; 3], [0.0; 3]), |rc| {
                (rc.pos_offset_uu, rc.rot_offset_rad)
            });
            (
                [
                    draw_p[0] + tilt_p[0] + sway.breath_pos_uu[0] + rel_p[0],
                    draw_p[1] + tilt_p[1] + sway.breath_pos_uu[1] + rel_p[1],
                    draw_p[2] + tilt_p[2] + sway.breath_pos_uu[2] + rel_p[2],
                ],
                [
                    draw_r[0] + tilt_r[0] + sway.breath_rot_rad[0] + rel_r[0],
                    draw_r[1] + tilt_r[1] + sway.breath_rot_rad[1] + rel_r[1],
                    draw_r[2] + tilt_r[2] + sway.breath_rot_rad[2] + rel_r[2],
                ],
            )
        })
    }

    /// Returns `(weapon_draw_blend, sprint_tilt_blend, reload_cadence_phase)` for E2E inspection
    /// (`UNVERIFIED`).
    pub fn wave14_viewmodel_feel_state(
        &self,
    ) -> (f32, f32, Option<crate::viewmodel::ReloadCadencePhase>) {
        self.with_wave14_state_ref(|e| {
            e.map_or((1.0, 0.0, None), |st| {
                (
                    st.weapon_draw.draw_raise_blend(),
                    st.sprint_tilt.blend(),
                    st.last_reload_cadence.map(|rc| rc.phase),
                )
            })
        })
    }

    /// Adds distance-attenuated explosion trauma into [`crate::camera::CameraTraumaState`] (`UNVERIFIED`).
    pub(super) fn add_wave14_explosion_trauma(
        &mut self,
        dist_uu: f32,
        radius_uu: f32,
        intensity: f32,
    ) {
        self.with_wave14_state_mut(|entry| {
            let _ = entry
                .camera_trauma
                .add_explosion_shake(dist_uu, radius_uu, intensity);
        });
    }

    /// Adds distance-attenuated boss slam trauma into [`crate::camera::CameraTraumaState`] (`UNVERIFIED`).
    pub(super) fn add_wave14_boss_slam_trauma(
        &mut self,
        origin: [f64; 3],
        radius_uu: f32,
        intensity: f32,
    ) {
        if !origin.iter().all(|c| c.is_finite()) {
            return;
        }
        let eye = self.mover.eye();
        let dx = origin[0] - eye[0];
        let dy = origin[1] - eye[1];
        let dz = origin[2] - eye[2];
        let d2 = dx * dx + dy * dy + dz * dz;
        if !d2.is_finite() {
            return;
        }
        let dist_uu = sqrt_f64(d2) as f32;
        self.with_wave14_state_mut(|entry| {
            let _ = entry
                .camera_trauma
                .add_boss_slam_shake(dist_uu, radius_uu, intensity);
        });
    }

    /// Adds directional incoming-damage flinch trauma into [`crate::camera::CameraTraumaState`]
    /// (`UNVERIFIED`).
    pub(super) fn add_wave14_damage_flinch(&mut self, attacker_pos: [f64; 3], severity: f32) {
        let local_dir = if attacker_pos.iter().all(|c| c.is_finite())
            && self.mover.location.iter().all(|c| c.is_finite())
        {
            let dx = attacker_pos[0] - self.mover.location[0];
            let dy = attacker_pos[1] - self.mover.location[1];
            let dz = attacker_pos[2] - self.mover.location[2];
            let [fwd, right, up] = rotator_axes(self.mover.view);
            [
                (dx * fwd[0] + dy * fwd[1] + dz * fwd[2]) as f32,
                (dx * right[0] + dy * right[1] + dz * right[2]) as f32,
                (dx * up[0] + dy * up[1] + dz * up[2]) as f32,
            ]
        } else {
            [1.0, 0.0, 0.0]
        };
        self.with_wave14_state_mut(|entry| {
            entry.camera_trauma.add_damage_flinch(local_dir, severity);
        });
    }

    /// Advances [`crate::camera::CameraTraumaState`] by `dt_sec` (`UNVERIFIED`).
    pub(super) fn tick_wave14_camera_trauma(
        &mut self,
        dt_sec: f32,
    ) -> crate::camera::CameraTraumaSample {
        self.with_wave14_state_mut(|entry| entry.camera_trauma.tick(dt_sec))
    }

    /// Reads the latest [`crate::camera::CameraTraumaSample`] without mutating state (`UNVERIFIED`).
    pub fn wave14_camera_trauma_sample(&self) -> crate::camera::CameraTraumaSample {
        self.with_wave14_state_ref(|e| {
            e.map(|st| st.camera_trauma.sample()).unwrap_or_default()
        })
    }

    /// Advances [`crate::camera::FovBlendController`] with live base FOV, sprint, ADS zoom, and
    /// vehicle boost inputs (`UNVERIFIED`).
    pub(super) fn step_wave14_fov_blend(&mut self, dt_sec: f32, vehicle_boost_deg: f32) -> f32 {
        let base_fov = self.fov_deg as f32;
        let ads_zoom_factor = if self.ads_state.blend > 1e-4 && self.ads_state.zoom_fov_deg > 1.0 {
            let blended_zoom = base_fov
                + (self.ads_state.zoom_fov_deg - base_fov) * self.ads_state.smooth_blend();
            (base_fov / blended_zoom.max(10.0)).clamp(1.0, 8.0)
        } else {
            1.0
        };
        let input = crate::camera::FovBlendInput {
            base_fov_deg: base_fov,
            is_sprinting: self.sprint_active,
            ads_zoom_factor,
            vehicle_boost_deg,
        };
        self.with_wave14_state_mut(|entry| entry.fov_blend.tick(&input, dt_sec))
    }

    /// Reads the current smooth blended FOV from [`crate::camera::FovBlendController`] (`UNVERIFIED`).
    pub fn wave14_blended_fov_deg(&self) -> f32 {
        self.with_wave14_state_ref(|e| {
            e.map_or(self.fov_deg as f32, |st| st.fov_blend.current_fov_deg())
        })
    }

    /// Evaluates [`crate::movement::JumpAssistWindow`] (coyote-time + jump buffer with
    /// anti-double-jump proof) for interactive play (`UNVERIFIED`).
    ///
    /// Coyote-time is only armed once the player has actually been grounded (`Physics::Walking`)
    /// at least once since spawn/reset so a mover initialized directly in `Physics::Falling`
    /// arms the pre-landing jump buffer instead of firing a spurious mid-air coyote jump.
    pub(super) fn update_wave14_jump_assist(
        &mut self,
        grounded: bool,
        jump_pressed: bool,
        dt_sec: f64,
    ) -> bool {
        self.with_wave14_state_mut(|entry| {
            if grounded {
                entry.jump_assist_coyote_primed = true;
            } else if !entry.jump_assist_coyote_primed
                && entry.jump_assist.coyote_remaining_sec() > 0.0
            {
                let _ = entry.jump_assist.update(
                    false,
                    false,
                    crate::movement::JUMP_ASSIST_COYOTE_SEC + 0.05,
                );
            }
            entry.jump_assist.update(grounded, jump_pressed, dt_sec)
        })
    }

    /// Resets [`crate::movement::JumpAssistWindow`] cleanly (e.g. while modals/fly/downed).
    pub(super) fn reset_wave14_jump_assist(&mut self) {
        self.with_wave14_state_mut(|entry| {
            entry.jump_assist = crate::movement::JumpAssistWindow::new();
            entry.jump_assist_coyote_primed = false;
        });
    }

    /// Advances [`crate::movement::FootstepCadenceTracker`] and emits alternating L/R surface
    /// footstep audio cues when moving on foot (`UNVERIFIED`).
    pub(super) fn step_wave14_footstep_cadence(
        &mut self,
        horiz_speed_uu_s: f64,
        grounded: bool,
        dt_sec: f64,
    ) -> Option<crate::movement::FootstepImpulse> {
        let stance = if self.mover.is_crouched() {
            crate::movement::FootStance::Crouch
        } else if self.sprint_active {
            crate::movement::FootStance::Sprint
        } else {
            crate::movement::FootStance::Walk
        };
        let step_opt = self.with_wave14_state_mut(|entry| {
            let imp = entry
                .footstep_cadence
                .tick(horiz_speed_uu_s, grounded, stance, dt_sec);
            if let Some(s) = imp {
                entry.last_footstep_impulse = Some(s);
            }
            imp
        });
        if step_opt.is_some() && self.script.is_none() && self.fly.is_none() {
            let cue = crate::audio::footstep_cue_for_surface(self.last_footstep_surface);
            self.push_audio_cue(cue);
        }
        step_opt
    }

    /// Returns the most recent alternating L/R [`crate::movement::FootstepImpulse`] (`UNVERIFIED`).
    pub fn last_wave14_footstep_impulse(&self) -> Option<crate::movement::FootstepImpulse> {
        self.with_wave14_state_ref(|e| e.and_then(|st| st.last_footstep_impulse))
    }

    /// Idempotently rolls and spawns a First-Hour boss dedicated drop via
    /// [`crate::loot::roll_first_hour_boss_dedicated_drop_with_story_flag`] once per boss per
    /// session (guaranteeing Captain Flynt's Tinderbox on first story kill, plus Hornet /
    /// Bonus Package / KerBlaster / Unkempt Harold / Fastball / Infinity for all 7 first-hour
    /// bosses, without double-dropping on duplicate kills; `UNVERIFIED`).
    pub(super) fn spawn_first_hour_boss_dedicated_drop_live(
        &mut self,
        boss_id: crate::loot::FirstHourBossId,
        feet_pos: [f32; 3],
        enemy_level: u32,
    ) -> Option<crate::loot::FirstHourDedicatedDrop> {
        let is_first_kill = self.with_wave14_state_mut(|entry| {
            if entry.first_hour_boss_first_kill_awarded.contains(&boss_id) {
                false
            } else {
                entry.first_hour_boss_first_kill_awarded.push(boss_id);
                true
            }
        });
        if !is_first_kill {
            return None;
        }
        let seed = self
            .stats
            .borrow()
            .steps
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            ^ fnv1a_wave14(&self.map_label)
            ^ u64::from(enemy_level);
        let rolled = crate::loot::roll_first_hour_boss_dedicated_drop_with_story_flag(
            boss_id,
            enemy_level.clamp(1, 80),
            true,
            seed,
        );
        if feet_pos.iter().all(|c| c.is_finite()) {
            let drop_pos = [feet_pos[0] + 18.0, feet_pos[1] - 14.0, feet_pos[2] + 32.0];
            let _ = self.loot.spawn_pickup(drop_pos, rolled.drop.clone(), None);
        }
        self.set_status_toast(format!(
            "BOSS DROP: {} ({})",
            rolled.archetype_tag.to_ascii_uppercase(),
            rolled.trait_flag.summary()
        ));
        self.with_wave14_state_mut(|entry| {
            entry.last_boss_dedicated_drop = Some(rolled.clone());
        });
        Some(rolled)
    }

    /// Returns the most recently rolled First-Hour boss dedicated drop (`UNVERIFIED`).
    pub fn last_first_hour_boss_dedicated_drop(
        &self,
    ) -> Option<crate::loot::FirstHourDedicatedDrop> {
        self.with_wave14_state_ref(|e| e.and_then(|st| st.last_boss_dedicated_drop.clone()))
    }

    /// Synchronizes and ticks [`crate::titlecard_textures::BossTitleCardTimeline`] whenever a boss
    /// encounter intro card becomes active (`UNVERIFIED` host stand-in).
    pub(super) fn sync_and_step_boss_titlecard_timeline(
        &mut self,
        boss_card: Option<&BossIntroCardView>,
        dt_sec: f32,
    ) -> Option<crate::titlecard_textures::BossTitleCardTimelineSnapshot> {
        self.with_wave14_state_mut(|entry| {
            if let Some(card) = boss_card {
                let raw = if !card.boss_id.trim().is_empty() {
                    card.boss_id.trim()
                } else {
                    card.title.trim()
                };
                let key = raw.to_string();
                if !key.is_empty() && entry.last_titlecard_boss_key.as_deref() != Some(key.as_str()) {
                    entry.last_titlecard_boss_key = Some(key.clone());
                    entry.boss_titlecard_timeline.trigger(&key);
                    entry.pending_titlecard_trigger = Some(key);
                }
                Some(entry.boss_titlecard_timeline.advance(dt_sec))
            } else {
                if entry.boss_titlecard_timeline.is_active() {
                    let snap = entry.boss_titlecard_timeline.advance(dt_sec);
                    if entry.boss_titlecard_timeline.is_active() {
                        return Some(snap);
                    }
                }
                entry.last_titlecard_boss_key = None;
                None
            }
        })
    }

    /// Returns the current [`crate::titlecard_textures::BossTitleCardTimelineSnapshot`] (`UNVERIFIED`).
    pub fn wave14_boss_titlecard_snapshot(
        &self,
    ) -> crate::titlecard_textures::BossTitleCardTimelineSnapshot {
        self.with_wave14_state_ref(|e| {
            e.map(|st| st.boss_titlecard_timeline.snapshot())
                .unwrap_or_else(|| {
                    crate::titlecard_textures::BossTitleCardTimeline::default().snapshot()
                })
        })
    }

    /// Triggers a boss intro title card timeline directly for E2E verification (`UNVERIFIED`).
    pub fn trigger_boss_titlecard_for_test(&mut self, boss_name_or_id: &str) {
        self.with_wave14_state_mut(|entry| {
            entry.last_titlecard_boss_key = Some(boss_name_or_id.to_string());
            entry.boss_titlecard_timeline.trigger(boss_name_or_id);
            entry.pending_titlecard_trigger = Some(boss_name_or_id.to_string());
        });
    }

    /// Emits and drains one frame's bounded [`Wave14BridgeFrame`] for [`PlayDrawer`] (`UNVERIFIED`).
    pub(super) fn emit_wave14_bridge_frame(
        &mut self,
        world_mission_markers: Vec<crate::overlay::WorldMissionMarker>,
    ) -> Wave14BridgeFrame {
        self.with_wave14_state_mut(|entry| {
            let began = entry.weapon_draw_began_pending;
            entry.weapon_draw_began_pending = false;
            Wave14BridgeFrame {
                world_mission_markers,
                elemental_deaths: entry.pending_elemental_deaths.drain(..).collect(),
                enemy_hit_reactions: entry.pending_enemy_hit_reactions.drain(..).collect(),
                spatial_audio_cues: entry.pending_spatial_audio_cues.drain(..).collect(),
                weapon_draw_blend: entry.weapon_draw.draw_raise_blend(),
                weapon_draw_began: began,
                sprint_tilt_blend: entry.sprint_tilt.blend(),
                boss_titlecard_trigger: entry.pending_titlecard_trigger.take(),
            }
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Wave 36: Live Quick-Change Station Registry & Maya 6-Augment 3D Phaselock VFX Frame Sync
//
// AI-assisted (Antigravity / Gemini 4 Neon).
// Uses `Weak`-liveness-pruned ABA-safe `thread_local!` side-tables keyed to `self.mission_turn_in`
// so dropped `PlayWorld` instances never leak state or touch `play/mod.rs` (`UNVERIFIED` host
// stand-in tunings).
// ---------------------------------------------------------------------------------------------

/// Default Quick-Change Station world interaction radius in Unreal units (**UNVERIFIED** host tuning).
pub const DEFAULT_QUICK_CHANGE_INTERACT_RADIUS_UU: f64 = 220.0;

/// Maximum Quick-Change stations registered per [`PlayWorld`] (**UNVERIFIED** safety bound).
const MAX_QUICK_CHANGE_STATIONS_PER_WORLD: usize = 16;

/// One world-placed Quick-Change Station interactable registered for live `[E]` activation
/// (**UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct QuickChangeWorldStation {
    pub station_name: String,
    pub location: [f64; 3],
    pub interact_radius_uu: f64,
}

struct QuickChangeStationRegistryEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    stations: Vec<QuickChangeWorldStation>,
}

impl QuickChangeStationRegistryEntry {
    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }
}

thread_local! {
    static QUICK_CHANGE_STATION_REGISTRY_MAP: RefCell<BTreeMap<usize, QuickChangeStationRegistryEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

struct LivePhaselockVfxSyncEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,
    vfx: VfxState,
    was_active: bool,
    last_report: Option<crate::vfx::PhaselockFrameSyncReport>,
    last_augments: crate::vfx::PhaselockAugmentVisuals,
    sync_count: u64,
}

impl LivePhaselockVfxSyncEntry {
    fn new(handle: &MissionTurnInHandle, map_label_hash: u64, sim_time_sec: f32) -> Self {
        Self {
            owner: Rc::downgrade(handle),
            map_label_hash,
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            vfx: VfxState::new(),
            was_active: false,
            last_report: None,
            last_augments: crate::vfx::PhaselockAugmentVisuals::default(),
            sync_count: 0,
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset(&mut self, map_label_hash: u64, sim_time_sec: f32) {
        self.map_label_hash = map_label_hash;
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.vfx.clear();
        let _ = crate::vfx::sync_live_phaselock_vfx_frame(
            &mut self.vfx,
            &crate::vfx::LivePhaselockVfxFrame::default(),
        );
        self.was_active = false;
        self.last_report = None;
        self.last_augments = crate::vfx::PhaselockAugmentVisuals::default();
    }
}

thread_local! {
    static LIVE_PHASELOCK_VFX_SYNC_MAP: RefCell<BTreeMap<usize, LivePhaselockVfxSyncEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

fn fnv1a_hash_str_w36(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

impl PlayWorld {
    /// Registers a world-space Quick-Change Station interactable for live `[E]` activation and
    /// HUD proximity prompt display (Wave 36; **UNVERIFIED** host stand-in).
    pub fn register_quick_change_station(
        &mut self,
        station_name: impl Into<String>,
        location: [f64; 3],
        interact_radius_uu: f64,
    ) -> bool {
        if !location.iter().all(|c| c.is_finite()) {
            return false;
        }
        let radius = if interact_radius_uu.is_finite() && interact_radius_uu > 0.0 {
            interact_radius_uu.clamp(48.0, 1_000.0)
        } else {
            DEFAULT_QUICK_CHANGE_INTERACT_RADIUS_UU
        };
        let raw_name = station_name.into();
        let resolved = crate::play::ui_layer::resolve_quick_change_station_name(
            &self.map_label,
            Some(raw_name.as_str()),
        );
        let key = self.wave13_state_key();
        let owner = Rc::downgrade(&self.mission_turn_in);
        QUICK_CHANGE_STATION_REGISTRY_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            let entry = guard
                .entry(key)
                .or_insert_with(|| QuickChangeStationRegistryEntry {
                    owner: owner.clone(),
                    stations: Vec::new(),
                });
            if !entry.is_live_for(&self.mission_turn_in) {
                entry.owner = owner;
                entry.stations.clear();
            }
            if entry.stations.len() >= MAX_QUICK_CHANGE_STATIONS_PER_WORLD {
                return false;
            }
            entry.stations.push(QuickChangeWorldStation {
                station_name: resolved,
                location,
                interact_radius_uu: radius,
            });
            true
        })
    }

    /// Clears all world-space Quick-Change stations registered on this world (Wave 36; **UNVERIFIED**).
    pub fn clear_quick_change_stations(&mut self) {
        let key = self.wave13_state_key();
        QUICK_CHANGE_STATION_REGISTRY_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.remove(&key);
        });
    }

    /// Returns the nearest registered Quick-Change station currently within interaction range of
    /// the player, if any (Wave 36; **UNVERIFIED**).
    pub fn nearest_quick_change_station_in_range(&self) -> Option<QuickChangeWorldStation> {
        let player_loc = self.mover.location;
        if !player_loc.iter().all(|c| c.is_finite()) {
            return None;
        }
        let key = self.wave13_state_key();
        QUICK_CHANGE_STATION_REGISTRY_MAP.with(|map| {
            let guard = map.borrow();
            let entry = guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))?;
            let mut best: Option<(f64, &QuickChangeWorldStation)> = None;
            for st in &entry.stations {
                if !st.location.iter().all(|c| c.is_finite())
                    || !st.interact_radius_uu.is_finite()
                    || st.interact_radius_uu <= 0.0
                {
                    continue;
                }
                let dx = st.location[0] - player_loc[0];
                let dy = st.location[1] - player_loc[1];
                let dz = st.location[2] - player_loc[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                let max_sq = st.interact_radius_uu * st.interact_radius_uu;
                if dist_sq.is_finite() && dist_sq <= max_sq {
                    match best {
                        Some((best_sq, _)) if dist_sq >= best_sq => {}
                        _ => best = Some((dist_sq, st)),
                    }
                }
            }
            best.map(|(_, st)| st.clone())
        })
    }

    /// Returns the HUD `[E]` proximity prompt when standing near a registered Quick-Change Station
    /// (Wave 36; **UNVERIFIED**).
    pub fn quick_change_station_interact_prompt(&self) -> Option<String> {
        let st = self.nearest_quick_change_station_in_range()?;
        Some(format!(
            "[E] QUICK-CHANGE: {}",
            st.station_name.to_ascii_uppercase()
        ))
    }

    /// Live `[E]` station activation helper: opens Quick-Change for the nearest registered station
    /// in range via [`Self::try_interact_quick_change_station`] (Wave 36; **UNVERIFIED**).
    pub(super) fn try_interact_nearest_quick_change_station(&mut self) -> bool {
        let Some(st) = self.nearest_quick_change_station_in_range() else {
            return false;
        };
        self.try_interact_quick_change_station(&st.station_name)
    }

    /// Returns the number of live (non-dropped) per-world Quick-Change station registry entries
    /// after pruning dead `Weak` owners (Wave 36 diagnostic helper).
    pub fn live_quick_change_station_registry_entries() -> usize {
        QUICK_CHANGE_STATION_REGISTRY_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Builds Maya's 6-augment 3D Phaselock VFX flags (`Converge`, `Ruin`, `Helios`,
    /// `Sweet Release`, `Thoughtlock`, `Sub-Sequence`) from live allocated skills
    /// (`self.live_skill_mods`; Wave 36, **UNVERIFIED**).
    pub fn live_phaselock_augment_visuals(&self) -> crate::vfx::PhaselockAugmentVisuals {
        let m = &self.live_skill_mods;
        crate::vfx::PhaselockAugmentVisuals {
            converge: m.converge_rank > 0,
            ruin: m.ruin_rank > 0,
            helios: m.helios_rank > 0,
            sweet_release: m.sweet_release_rank > 0,
            thoughtlock: m.thoughtlock_rank > 0,
            sub_sequence: m.sub_sequence_rank > 0,
        }
    }

    /// Resolves whether Maya's Phaselock is currently active and its live `(target_world, remaining_sec, duration_sec)`.
    fn active_phaselock_vfx_target_and_timing(&self) -> Option<([f32; 3], f32, f32)> {
        if self.front_end_menu.selected_class != VaultHunterClass::Siren {
            return None;
        }
        let play_active = self.phaselock_play.is_active();
        let runtime_active =
            self.skill_runtime.phase() == SkillEffectsActionSkillPhase::Active;
        let vm_lifted = self
            .last_hud
            .as_ref()
            .and_then(|h| h.phaselock.as_ref())
            .is_some_and(|p| p.lifted);
        if !play_active && !runtime_active && !vm_lifted {
            return None;
        }

        let default_duration = self
            .live_skill_mods
            .phaselock_duration(PHASELOCK_DURATION_SECONDS)
            .clamp(0.5, 60.0);
        let (remaining_sec, duration_sec) = if play_active {
            let dur = if self.phaselock_play.duration.is_finite()
                && self.phaselock_play.duration > 0.0
            {
                self.phaselock_play.duration
            } else {
                default_duration
            };
            let rem = if self.phaselock_play.active_remaining.is_finite()
                && self.phaselock_play.active_remaining > 0.0
            {
                self.phaselock_play.active_remaining
            } else {
                dur
            };
            (rem, dur)
        } else if runtime_active {
            let dur = default_duration;
            let rem = self.skill_runtime.active_remaining_sec();
            let rem_clean = if rem.is_finite() && rem > 0.0 {
                rem
            } else {
                dur
            };
            (rem_clean, dur)
        } else {
            (default_duration, default_duration)
        };

        let target_world = self
            .last_phaselock_orb_motion
            .map(|m| m.position_uu)
            .filter(|p| p.iter().all(|c| c.is_finite()))
            .or_else(|| {
                self.phaselock_play
                    .orb_position
                    .filter(|p| p.iter().all(|c| c.is_finite()))
            })
            .or_else(|| {
                self.phaselock_lift_anchor
                    .map(|(_, pos, _, _)| pos)
                    .filter(|p| p.iter().all(|c| c.is_finite()))
            })
            .or_else(|| {
                let eye = self.mover.eye();
                let [fwd, _, _] = rotator_axes(self.mover.view);
                let fallback = [
                    (eye[0] + fwd[0] * 320.0) as f32,
                    (eye[1] + fwd[1] * 320.0) as f32,
                    (eye[2] + fwd[2] * 320.0 + 48.0) as f32,
                ];
                fallback.iter().all(|c| c.is_finite()).then_some(fallback)
            })?;

        Some((target_world, remaining_sec, duration_sec))
    }

    /// Collects nearby enemy positions for Converge pull tendrils and a secondary target for
    /// Sub-Sequence orb re-seek without mutating world state.
    fn collect_phaselock_augment_neighbors(
        &self,
        target_world: [f32; 3],
        augments: crate::vfx::PhaselockAugmentVisuals,
    ) -> (Vec<[f32; 3]>, Option<[f32; 3]>) {
        if !augments.converge && !augments.sub_sequence {
            return (Vec::new(), None);
        }
        let mut pulled: Vec<[f32; 3]> = Vec::new();
        let mut next_target: Option<(f32, [f32; 3])> = None;
        let pull_r2 = 720.0_f32 * 720.0_f32;
        let seek_r2 = 2_400.0_f32 * 2_400.0_f32;
        let locked_path = self.locked_phaselock_enemy.as_ref().map(|(p, _)| p.as_str());

        if let Some(snaps) = self.last_pawn_snapshots.as_ref() {
            for s in snaps {
                if s.role != PawnRole::Enemy
                    || s.pose_state.is_dead()
                    || matches!(s.pose_state, PawnPoseState::Downed)
                    || !s.actor.location.iter().all(|c| c.is_finite())
                {
                    continue;
                }
                if locked_path == Some(s.actor.path.as_str()) {
                    continue;
                }
                let loc = s.actor.location;
                let dx = loc[0] - target_world[0];
                let dy = loc[1] - target_world[1];
                let dz = loc[2] - target_world[2];
                let d2 = dx * dx + dy * dy + dz * dz;
                if !d2.is_finite() || d2 <= 16.0 {
                    continue;
                }
                if augments.converge && d2 <= pull_r2 && pulled.len() < 8 {
                    pulled.push(loc);
                }
                if augments.sub_sequence && d2 <= seek_r2 {
                    match next_target {
                        Some((best_d2, _)) if d2 >= best_d2 => {}
                        _ => next_target = Some((d2, loc)),
                    }
                }
            }
        }
        (pulled, next_target.map(|(_, p)| p))
    }

    /// Synchronizes Maya's active 6-augment 3D Phaselock VFX into an arbitrary [`VfxState`]
    /// via [`crate::vfx::sync_live_phaselock_vfx_frame`] (Wave 36; **UNVERIFIED**).
    pub fn sync_phaselock_vfx_into(
        &self,
        vfx: &mut VfxState,
        trigger_cast_bursts: bool,
    ) -> crate::vfx::PhaselockFrameSyncReport {
        let augments = self.live_phaselock_augment_visuals();
        let Some((target_world, remaining_sec, duration_sec)) =
            self.active_phaselock_vfx_target_and_timing()
        else {
            let inactive = crate::vfx::LivePhaselockVfxFrame {
                active: false,
                augments,
                ..crate::vfx::LivePhaselockVfxFrame::default()
            };
            return crate::vfx::sync_live_phaselock_vfx_frame(vfx, &inactive);
        };

        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let hand_pos = [
            (eye[0] + fwd[0] * 32.0) as f32,
            (eye[1] + fwd[1] * 32.0) as f32,
            (eye[2] + fwd[2] * 32.0 - 10.0) as f32,
        ];
        let hand_world = hand_pos.iter().all(|c| c.is_finite()).then_some(hand_pos);
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] + 40.0) as f32,
        ];
        let sweet_release_target = (augments.sweet_release
            && player_pos.iter().all(|c| c.is_finite()))
        .then_some(player_pos);
        let sweet_release_orb_count = if augments.sweet_release {
            usize::from(self.live_skill_mods.sweet_release_rank).clamp(1, 5)
        } else {
            0
        };
        let (pulled_targets, sub_sequence_next_target) = if trigger_cast_bursts {
            self.collect_phaselock_augment_neighbors(target_world, augments)
        } else {
            (Vec::new(), None)
        };

        let frame = crate::vfx::LivePhaselockVfxFrame {
            active: true,
            target_world,
            hand_world,
            target_bounds_radius_uu: crate::vfx::PHASELOCK_BUBBLE_BASE_RADIUS_UU,
            remaining_sec,
            duration_sec,
            augments,
            trigger_cast_bursts,
            pulled_targets: &pulled_targets,
            sweet_release_target,
            sweet_release_orb_count,
            sub_sequence_next_target,
        };
        crate::vfx::sync_live_phaselock_vfx_frame(vfx, &frame)
    }

    /// Per-tick live 6-augment 3D Phaselock VFX frame synchronizer called from [`PlayWorld::step`].
    ///
    /// Strictly zero-cost no-op when Phaselock is inactive and already cleared; automatically
    /// clears on Phaselock expiry, map travel, or simulation rewind (Wave 36; **UNVERIFIED**).
    pub(super) fn step_live_phaselock_vfx_frame_sync(
        &mut self,
        dt_sec: f32,
    ) -> Option<crate::vfx::PhaselockFrameSyncReport> {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        let active_sample = self.active_phaselock_vfx_target_and_timing();

        if active_sample.is_none() {
            // Fast O(1) zero-cost no-op path when inactive and already cleared.
            let needs_clear = LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
                let guard = map.borrow();
                guard.get(&key).is_some_and(|e| {
                    e.is_live_for(&self.mission_turn_in)
                        && (e.was_active
                            || e.last_report.is_some()
                            || e.map_label_hash != map_hash
                            || now_s + 1e-4 < e.prev_sim_time_sec)
                })
            });
            if needs_clear {
                LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    guard.retain(|_, e| e.owner.strong_count() > 0);
                    if let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    {
                        entry.reset(map_hash, now_s);
                    }
                });
            }
            return None;
        }

        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        let augments = self.live_phaselock_augment_visuals();
        let (was_active, needs_reset) = LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let guard = map.borrow();
            match guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))
            {
                Some(e) => {
                    let reset = e.map_label_hash != map_hash || now_s + 1e-4 < e.prev_sim_time_sec;
                    (!reset && e.was_active, reset)
                }
                None => (false, false),
            }
        });
        let trigger_cast_bursts = !was_active;

        let eye = self.mover.eye();
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let hand_pos = [
            (eye[0] + fwd[0] * 32.0) as f32,
            (eye[1] + fwd[1] * 32.0) as f32,
            (eye[2] + fwd[2] * 32.0 - 10.0) as f32,
        ];
        let hand_world = hand_pos.iter().all(|c| c.is_finite()).then_some(hand_pos);
        let player_pos = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            (self.mover.location[2] + 40.0) as f32,
        ];
        let sweet_release_target = (augments.sweet_release
            && player_pos.iter().all(|c| c.is_finite()))
        .then_some(player_pos);
        let sweet_release_orb_count = if augments.sweet_release {
            usize::from(self.live_skill_mods.sweet_release_rank).clamp(1, 5)
        } else {
            0
        };
        let Some((target_world, remaining_sec, duration_sec)) = active_sample else {
            return None;
        };
        let (pulled_targets, sub_sequence_next_target) = if trigger_cast_bursts {
            self.collect_phaselock_augment_neighbors(target_world, augments)
        } else {
            (Vec::new(), None)
        };
        let frame = crate::vfx::LivePhaselockVfxFrame {
            active: true,
            target_world,
            hand_world,
            target_bounds_radius_uu: crate::vfx::PHASELOCK_BUBBLE_BASE_RADIUS_UU,
            remaining_sec,
            duration_sec,
            augments,
            trigger_cast_bursts,
            pulled_targets: &pulled_targets,
            sweet_release_target,
            sweet_release_orb_count,
            sub_sequence_next_target,
        };

        let report = LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            let is_fresh = guard
                .get(&key)
                .is_none_or(|e| !e.is_live_for(&self.mission_turn_in));
            if is_fresh {
                guard.insert(
                    key,
                    LivePhaselockVfxSyncEntry::new(&self.mission_turn_in, map_hash, now_s),
                );
            }
            let entry = guard
                .entry(key)
                .or_insert_with(|| LivePhaselockVfxSyncEntry::new(&self.mission_turn_in, map_hash, now_s));
            if needs_reset {
                entry.reset(map_hash, now_s);
            }
            entry.prev_sim_time_sec = now_s;
            if dt > 0.0 {
                entry.vfx.step(dt);
            }
            let rep = crate::vfx::sync_live_phaselock_vfx_frame(&mut entry.vfx, &frame);
            entry.was_active = rep.orb_active;
            entry.last_report = Some(rep);
            entry.last_augments = augments;
            entry.sync_count = entry.sync_count.saturating_add(1);
            rep
        });
        Some(report)
    }

    /// Explicitly clears any live 3D Phaselock VFX sync state (e.g. on map travel or reset;
    /// Wave 36, **UNVERIFIED**).
    pub fn clear_live_phaselock_vfx_frame_sync(&mut self) {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            if let Some(entry) = guard
                .get_mut(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))
            {
                entry.reset(map_hash, now_s);
            }
        });
    }

    /// Returns the most recent [`crate::vfx::PhaselockFrameSyncReport`] produced by
    /// [`PlayWorld::step`] while Maya's Phaselock is active (`None` when inactive or cleared;
    /// Wave 36, **UNVERIFIED**).
    pub fn last_phaselock_vfx_sync_report(&self) -> Option<crate::vfx::PhaselockFrameSyncReport> {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let guard = map.borrow();
            let entry = guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in) && e.map_label_hash == map_hash)?;
            entry.last_report
        })
    }

    /// Returns the live 3D [`crate::vfx::PhaselockOrb`] currently synced for this world (`None`
    /// when Phaselock is inactive or cleared; Wave 36, **UNVERIFIED**).
    pub fn live_phaselock_vfx_orb(&self) -> Option<crate::vfx::PhaselockOrb> {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let guard = map.borrow();
            let entry = guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in) && e.map_label_hash == map_hash)?;
            entry.vfx.phaselock_orb().copied()
        })
    }

    /// Returns how many active Phaselock frames have been synchronized by [`PlayWorld::step`]
    /// for this world (`0` when Phaselock has never been active; Wave 36, **UNVERIFIED**).
    pub fn live_phaselock_vfx_sync_count(&self) -> u64 {
        let key = self.wave13_state_key();
        LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let guard = map.borrow();
            guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))
                .map_or(0, |e| e.sync_count)
        })
    }

    /// Returns the number of live (non-dropped) per-world Phaselock VFX sync entries on the
    /// current thread after pruning dead `Weak` owners (Wave 36 diagnostic helper).
    pub fn live_phaselock_vfx_sync_entries() -> usize {
        LIVE_PHASELOCK_VFX_SYNC_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            guard.len()
        })
    }
}

// ---------------------------------------------------------------------------------------------
// Wave 39: Live PlayWorld Integration of PR #1521 Sidequests (Southern Shelf Fur Collection),
// Sanctuary 6-NPC Hub Tour Prompts/Rewards & Live Target/Boss Elemental Proc Snapshot
//
// AI-assisted (Antigravity / Gemini 4 Neon).
// Uses `Weak`-liveness-pruned ABA-safe `thread_local!` state keyed to `self.mission_turn_in`
// (mirroring `w36-qc-key-live`), strictly map-scoped to `SouthernShelf_P` and `Sanctuary_P`
// without modifying `play/mod.rs` (`UNVERIFIED` host stand-in tunings).
// ---------------------------------------------------------------------------------------------

/// Default world interaction radius (uu) for Bullymong fur-sample interactables (`fur_sample_*`;
/// Wave 39, **UNVERIFIED** host stand-in).
pub const DEFAULT_FUR_SAMPLE_INTERACT_RADIUS_UU: f64 = 180.0;

/// Fallback target fur-sample count before `early_campaign` initializes (`UNVERIFIED`).
const DEFAULT_FUR_SAMPLE_TARGET_W39: u8 = 4;

/// Maximum Bullymong fur-sample world interactables registered per [`PlayWorld`] (**UNVERIFIED**).
const MAX_FUR_SAMPLE_INTERACTABLES_PER_WORLD: usize = 16;

/// Maximum simultaneous per-enemy explosive proc flash timers tracked per [`PlayWorld`] (**UNVERIFIED**).
const MAX_EXPLOSIVE_PROC_ENTRIES_PER_WORLD: usize = 64;

/// Clean-room XP granted once per newly completed Sanctuary Hub Tour NPC beat (**UNVERIFIED**).
pub const SANCTUARY_TOUR_BEAT_XP_REWARD: u32 = 50;

/// Clean-room cash granted once per newly completed Sanctuary Hub Tour NPC beat (**UNVERIFIED**).
pub const SANCTUARY_TOUR_BEAT_CASH_REWARD: u32 = 25;

/// Clean-room bonus XP granted once when all 6 Sanctuary Hub Tour beats complete (**UNVERIFIED**).
pub const SANCTUARY_TOUR_COMPLETE_BONUS_XP: u32 = 250;

/// Clean-room bonus cash granted once when all 6 Sanctuary Hub Tour beats complete (**UNVERIFIED**).
pub const SANCTUARY_TOUR_COMPLETE_BONUS_CASH: u32 = 125;

/// Active elemental proc bitmask bit for Fire / Incendiary DoT (Wave 39, **UNVERIFIED**).
pub const ELEMENTAL_PROC_BIT_FIRE: u8 = 1 << 0;
/// Active elemental proc bitmask bit for Shock / Electrocute DoT (Wave 39, **UNVERIFIED**).
pub const ELEMENTAL_PROC_BIT_SHOCK: u8 = 1 << 1;
/// Active elemental proc bitmask bit for Corrosive DoT (Wave 39, **UNVERIFIED**).
pub const ELEMENTAL_PROC_BIT_CORROSIVE: u8 = 1 << 2;
/// Active elemental proc bitmask bit for Slag debuff (Wave 39, **UNVERIFIED**).
pub const ELEMENTAL_PROC_BIT_SLAG: u8 = 1 << 3;
/// Active elemental proc bitmask bit for Explosive status/blast proc (Wave 39, **UNVERIFIED**).
pub const ELEMENTAL_PROC_BIT_EXPLOSIVE: u8 = 1 << 4;

/// One world-placed Bullymong fur-sample interactable (`fur_sample_*`) registered on
/// `SouthernShelf_P` for live `[E]` pickup (Wave 39; **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, PartialEq)]
pub struct FurSampleWorldInteractable {
    pub id: String,
    pub location: [f64; 3],
    pub interact_radius_uu: f64,
    pub collected: bool,
}

/// Live active elemental status proc booleans for a targeted world enemy or boss so HUD target
/// ring & boss bar proc icons (`#1526`) can consume live combat status cleanly (Wave 39;
/// **UNVERIFIED** host stand-in).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct EnemyElementalProcFlags {
    pub fire: bool,
    pub shock: bool,
    pub corrosive: bool,
    pub slag: bool,
    pub explosive: bool,
}

impl EnemyElementalProcFlags {
    /// Returns an empty proc snapshot with all five elemental flags `false`.
    pub const fn empty() -> Self {
        Self {
            fire: false,
            shock: false,
            corrosive: false,
            slag: false,
            explosive: false,
        }
    }

    /// Encodes active status flags as a deterministic 5-bit mask:
    /// bit 0 = Fire, bit 1 = Shock, bit 2 = Corrosive, bit 3 = Slag, bit 4 = Explosive.
    pub const fn bitmask(self) -> u8 {
        let mut mask = 0u8;
        if self.fire {
            mask |= ELEMENTAL_PROC_BIT_FIRE;
        }
        if self.shock {
            mask |= ELEMENTAL_PROC_BIT_SHOCK;
        }
        if self.corrosive {
            mask |= ELEMENTAL_PROC_BIT_CORROSIVE;
        }
        if self.slag {
            mask |= ELEMENTAL_PROC_BIT_SLAG;
        }
        if self.explosive {
            mask |= ELEMENTAL_PROC_BIT_EXPLOSIVE;
        }
        mask
    }

    /// Returns `true` when at least one elemental proc is currently active.
    pub const fn any(self) -> bool {
        self.bitmask() != 0
    }

    /// Returns how many elemental procs are simultaneously active (`0..=5`).
    pub const fn count(self) -> u32 {
        self.bitmask().count_ones()
    }

    /// Returns `(fire, shock, corrosive, slag, explosive)` as a plain boolean tuple.
    pub const fn as_tuple(self) -> (bool, bool, bool, bool, bool) {
        (self.fire, self.shock, self.corrosive, self.slag, self.explosive)
    }

    /// Combines two proc snapshots with bitwise OR across all five elements.
    pub const fn merge(self, other: Self) -> Self {
        Self {
            fire: self.fire || other.fire,
            shock: self.shock || other.shock,
            corrosive: self.corrosive || other.corrosive,
            slag: self.slag || other.slag,
            explosive: self.explosive || other.explosive,
        }
    }
}

struct Wave39SidequestLiveEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    map_label_hash: u64,
    prev_sim_time_sec: f32,
    fur_samples: Vec<FurSampleWorldInteractable>,
    fur_synced_from_save: bool,
    fur_accepted_seen: bool,
    fur_turnin_reward_item: Option<&'static str>,
    sanctuary_tour_synced_from_save: bool,
    sanctuary_tour_rewarded_mask: u8,
    sanctuary_tour_completion_bonus_granted: bool,
    last_quest_feedback: Option<String>,
    explosive_proc_timers: BTreeMap<u64, f32>,
}

impl Wave39SidequestLiveEntry {
    fn new(handle: &MissionTurnInHandle, map_label_hash: u64, sim_time_sec: f32) -> Self {
        Self {
            owner: Rc::downgrade(handle),
            map_label_hash,
            prev_sim_time_sec: if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 },
            fur_samples: Vec::new(),
            fur_synced_from_save: false,
            fur_accepted_seen: false,
            fur_turnin_reward_item: None,
            sanctuary_tour_synced_from_save: false,
            sanctuary_tour_rewarded_mask: 0,
            sanctuary_tour_completion_bonus_granted: false,
            last_quest_feedback: None,
            explosive_proc_timers: BTreeMap::new(),
        }
    }

    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }

    fn reset(&mut self, map_label_hash: u64, sim_time_sec: f32) {
        self.map_label_hash = map_label_hash;
        self.prev_sim_time_sec = if sim_time_sec.is_finite() { sim_time_sec } else { 0.0 };
        self.fur_samples.clear();
        self.fur_synced_from_save = false;
        self.fur_accepted_seen = false;
        self.fur_turnin_reward_item = None;
        self.sanctuary_tour_synced_from_save = false;
        self.sanctuary_tour_rewarded_mask = 0;
        self.sanctuary_tour_completion_bonus_granted = false;
        self.last_quest_feedback = None;
        self.explosive_proc_timers.clear();
    }
}

thread_local! {
    static WAVE39_SIDEQUEST_LIVE_MAP: RefCell<BTreeMap<usize, Wave39SidequestLiveEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

fn normalized_map_stem_w39(label: &str) -> &str {
    let trimmed = label.trim();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    leaf.strip_suffix(".upk")
        .or_else(|| leaf.strip_suffix(".UPK"))
        .unwrap_or(leaf)
}

fn is_southern_shelf_map_w39(label: &str) -> bool {
    let stem = normalized_map_stem_w39(label);
    stem.eq_ignore_ascii_case("SouthernShelf_P") || stem.eq_ignore_ascii_case("SouthernShelf")
}

fn is_sanctuary_hub_map_w39(label: &str) -> bool {
    let stem = normalized_map_stem_w39(label);
    stem.eq_ignore_ascii_case("Sanctuary_P") || stem.eq_ignore_ascii_case("Sanctuary")
}

fn is_fur_sample_id_w39(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower.starts_with("fur_sample")
        || lower.starts_with("ch2_fur_sample")
        || lower.starts_with("southern_shelf_fur_sample")
        || lower.starts_with("ep2_opt_fur_sample")
}

fn sanctuary_tour_beat_label_w39(slug: &str) -> &'static str {
    match slug {
        "crimson_hq_briefing" => "Headquarters Briefing",
        "marcus_target_practice" => "Firing Range Check-In",
        "zed_med_intro" => "Clinic Introduction",
        "scooter_garage_visit" => "Garage Visit",
        "earl_eridium_shop" => "Black Market Door",
        "moxxi_lounge_visit" => "Lounge Visit",
        _ => "Hub Tour Beat",
    }
}

impl PlayWorld {
    /// Active elemental proc bitmask bit for Fire / Incendiary DoT.
    pub const ELEMENTAL_PROC_BIT_FIRE: u8 = ELEMENTAL_PROC_BIT_FIRE;
    /// Active elemental proc bitmask bit for Shock / Electrocute DoT.
    pub const ELEMENTAL_PROC_BIT_SHOCK: u8 = ELEMENTAL_PROC_BIT_SHOCK;
    /// Active elemental proc bitmask bit for Corrosive DoT.
    pub const ELEMENTAL_PROC_BIT_CORROSIVE: u8 = ELEMENTAL_PROC_BIT_CORROSIVE;
    /// Active elemental proc bitmask bit for Slag debuff.
    pub const ELEMENTAL_PROC_BIT_SLAG: u8 = ELEMENTAL_PROC_BIT_SLAG;
    /// Active elemental proc bitmask bit for Explosive status/blast proc.
    pub const ELEMENTAL_PROC_BIT_EXPLOSIVE: u8 = ELEMENTAL_PROC_BIT_EXPLOSIVE;

    fn with_wave39_sidequest_mut<R>(
        &self,
        f: impl FnOnce(&mut Wave39SidequestLiveEntry) -> R,
    ) -> R {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        let now_s = if self.sim_time_sec.is_finite() {
            self.sim_time_sec
        } else {
            0.0
        };
        WAVE39_SIDEQUEST_LIVE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            let needs_fresh = guard
                .get(&key)
                .is_none_or(|e| !e.is_live_for(&self.mission_turn_in));
            if needs_fresh {
                guard.insert(
                    key,
                    Wave39SidequestLiveEntry::new(&self.mission_turn_in, map_hash, now_s),
                );
            }
            let entry = guard.entry(key).or_insert_with(|| {
                Wave39SidequestLiveEntry::new(&self.mission_turn_in, map_hash, now_s)
            });
            if entry.map_label_hash != map_hash || now_s + 1e-4 < entry.prev_sim_time_sec {
                entry.reset(map_hash, now_s);
            } else {
                entry.prev_sim_time_sec = now_s;
            }
            f(entry)
        })
    }

    fn with_wave39_sidequest_ref<R>(
        &self,
        f: impl FnOnce(Option<&Wave39SidequestLiveEntry>) -> R,
    ) -> R {
        let key = self.wave13_state_key();
        let map_hash = fnv1a_hash_str_w36(&self.map_label);
        WAVE39_SIDEQUEST_LIVE_MAP.with(|map| {
            let guard = map.borrow();
            let live = guard.get(&key).filter(|e| {
                e.is_live_for(&self.mission_turn_in) && e.map_label_hash == map_hash
            });
            f(live)
        })
    }

    /// Registers a world-space Bullymong fur-sample interactable (`fur_sample_*`) strictly on
    /// `SouthernShelf_P` for live `[E]` pickup & HUD proximity prompt display (Wave 39;
    /// **UNVERIFIED** host stand-in).
    pub fn register_fur_sample_interactable(
        &mut self,
        id: impl Into<String>,
        location: [f64; 3],
        interact_radius_uu: f64,
    ) -> bool {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return false;
        }
        if !location.iter().all(|c| c.is_finite()) {
            return false;
        }
        let raw_id = id.into();
        let clean_id = raw_id.trim();
        if clean_id.is_empty() || !is_fur_sample_id_w39(clean_id) {
            return false;
        }
        let radius = if interact_radius_uu.is_finite() && interact_radius_uu > 0.0 {
            interact_radius_uu.clamp(48.0, 1_000.0)
        } else {
            DEFAULT_FUR_SAMPLE_INTERACT_RADIUS_UU
        };
        let owned_id = clean_id.to_string();
        self.with_wave39_sidequest_mut(|entry| {
            if let Some(existing) = entry
                .fur_samples
                .iter_mut()
                .find(|s| s.id.eq_ignore_ascii_case(&owned_id))
            {
                if !existing.collected {
                    existing.location = location;
                    existing.interact_radius_uu = radius;
                }
                return true;
            }
            if entry.fur_samples.len() >= MAX_FUR_SAMPLE_INTERACTABLES_PER_WORLD {
                return false;
            }
            entry.fur_samples.push(FurSampleWorldInteractable {
                id: owned_id,
                location,
                interact_radius_uu: radius,
                collected: false,
            });
            true
        })
    }

    /// Clears all world-space Bullymong fur-sample interactables registered on this world
    /// (Wave 39; **UNVERIFIED**).
    pub fn clear_fur_sample_interactables(&mut self) {
        self.with_wave39_sidequest_mut(|entry| {
            entry.fur_samples.clear();
        });
    }

    /// Returns all registered Bullymong fur-sample world interactables on `SouthernShelf_P`
    /// (empty outside `SouthernShelf_P`; Wave 39, **UNVERIFIED**).
    pub fn fur_sample_interactables(&self) -> Vec<FurSampleWorldInteractable> {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return Vec::new();
        }
        self.with_wave39_sidequest_ref(|entry| {
            entry.map_or_else(Vec::new, |e| e.fur_samples.clone())
        })
    }

    /// Returns the nearest uncollected `fur_sample_*` interactable currently within interaction
    /// range of the player on `SouthernShelf_P`, or `None` outside `SouthernShelf_P` or once the
    /// fur quota is complete / turned in (Wave 39; **UNVERIFIED**).
    pub fn nearest_fur_sample_in_range(&self) -> Option<FurSampleWorldInteractable> {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return None;
        }
        if let Some(ec) = self.early_campaign.as_ref() {
            if ec.chapter2_fur_turn_in_choice().is_some() {
                return None;
            }
            let target = ec.chapter2_fur_sample_target();
            if target > 0 && ec.chapter2_fur_samples_collected() >= target {
                return None;
            }
        }
        let player_loc = self.mover.location;
        if !player_loc.iter().all(|c| c.is_finite()) {
            return None;
        }
        self.with_wave39_sidequest_ref(|entry| {
            let e = entry?;
            let mut best: Option<(f64, &FurSampleWorldInteractable)> = None;
            for sample in &e.fur_samples {
                if sample.collected
                    || !sample.location.iter().all(|c| c.is_finite())
                    || !sample.interact_radius_uu.is_finite()
                    || sample.interact_radius_uu <= 0.0
                {
                    continue;
                }
                let dx = sample.location[0] - player_loc[0];
                let dy = sample.location[1] - player_loc[1];
                let dz = sample.location[2] - player_loc[2];
                let dist_sq = dx * dx + dy * dy + dz * dz;
                let max_sq = sample.interact_radius_uu * sample.interact_radius_uu;
                if dist_sq.is_finite() && dist_sq <= max_sq {
                    match best {
                        Some((best_sq, _)) if dist_sq >= best_sq => {}
                        _ => best = Some((dist_sq, sample)),
                    }
                }
            }
            best.map(|(_, s)| s.clone())
        })
    }

    /// Returns the HUD `[E]` proximity prompt when standing near an uncollected Bullymong fur
    /// sample on `SouthernShelf_P` (`None` outside `SouthernShelf_P`; Wave 39, **UNVERIFIED**).
    pub fn fur_sample_interact_prompt(&self) -> Option<String> {
        let _sample = self.nearest_fur_sample_in_range()?;
        let (collected, target) = self
            .early_campaign
            .as_ref()
            .map(|ec| {
                let t = ec.chapter2_fur_sample_target();
                (
                    ec.chapter2_fur_samples_collected(),
                    if t > 0 {
                        t
                    } else {
                        DEFAULT_FUR_SAMPLE_TARGET_W39
                    },
                )
            })
            .unwrap_or((0, DEFAULT_FUR_SAMPLE_TARGET_W39));
        let next = collected.saturating_add(1).min(target);
        Some(format!("[E] Collect Bullymong Fur ({next}/{target})"))
    }

    /// Live `[E]` pickup handler for the nearest uncollected `fur_sample_*` interactable on
    /// `SouthernShelf_P`, advancing `SouthernShelfOptionalQuestState` and emitting audio/HUD
    /// quest-item feedback (Wave 39; **UNVERIFIED**).
    pub(super) fn try_interact_nearest_fur_sample(&mut self) -> bool {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return false;
        }
        let Some(sample) = self.nearest_fur_sample_in_range() else {
            return false;
        };
        self.ensure_early_campaign_initialized();
        let marked = self.with_wave39_sidequest_mut(|entry| {
            if let Some(slot) = entry
                .fur_samples
                .iter_mut()
                .find(|s| s.id.eq_ignore_ascii_case(&sample.id) && !s.collected)
            {
                slot.collected = true;
                true
            } else {
                false
            }
        });
        if !marked {
            return false;
        }
        let (after, target, ready) = if let Some(ec) = self.early_campaign.as_mut() {
            let count = ec.chapter2_collect_fur_sample();
            let tgt = ec.chapter2_fur_sample_target().max(1);
            let is_ready = ec.chapter2_fur_collection_ready();
            self.saved_campaign_state = Some(ec.save_state().clone());
            (count, tgt, is_ready)
        } else {
            (1, DEFAULT_FUR_SAMPLE_TARGET_W39, false)
        };
        let feedback = if ready {
            format!(
                "FUR COLLECTION READY ({after}/{target}) — RETURN TO SIR HAMMERLOCK OR CLAPTRAP"
            )
        } else {
            format!("BULLYMONG FUR COLLECTED ({after}/{target})")
        };
        self.with_wave39_sidequest_mut(|entry| {
            entry.fur_synced_from_save = true;
            entry.fur_accepted_seen = true;
            entry.last_quest_feedback = Some(feedback.clone());
        });
        self.set_status_toast(feedback);
        self.push_audio_cue(PlayAudioCue::MissionObjective);
        self.push_audio_cue(PlayAudioCue::PickupWeapon);
        true
    }

    /// Per-step live sync for Wave 39 sidequest feedback/rewards (Southern Shelf fur-collection
    /// accept & turn-in item feedback, Sanctuary 6-NPC Hub Tour per-beat & 6/6 completion rewards)
    /// and explosive proc flash timer decay (Wave 39; **UNVERIFIED**).
    pub(super) fn sync_wave39_sidequest_live_step(&mut self, dt_sec: f32) {
        let dt = if dt_sec.is_finite() && dt_sec > 0.0 {
            dt_sec.min(0.25)
        } else {
            0.0
        };
        // 1. Decay per-enemy explosive proc flash timers and prune dead enemies.
        if dt > 0.0 {
            let director_ref = self.world_encounters.as_ref();
            self.with_wave39_sidequest_mut(|entry| {
                entry.explosive_proc_timers.retain(|&eid, rem| {
                    *rem -= dt;
                    let alive = director_ref
                        .and_then(|d| d.enemy(eid))
                        .is_none_or(|e| e.is_alive());
                    rem.is_finite() && *rem > 0.0 && alive
                });
            });
        }

        // 2. Strictly map-scoped Southern Shelf optional fur-collection live feedback sync.
        if is_southern_shelf_map_w39(&self.map_label)
            && let Some(ec) = self.early_campaign.as_ref()
            && let Some((accepted, _samples, target, turn_in_choice, _midgemong)) =
                ec.chapter2_optional_quest_snapshot()
        {
            let mut newly_accepted = false;
            let mut newly_turned_in: Option<(&'static str, &'static str)> = None;
            self.with_wave39_sidequest_mut(|entry| {
                if !entry.fur_synced_from_save {
                    entry.fur_synced_from_save = true;
                    entry.fur_accepted_seen = accepted;
                    entry.fur_turnin_reward_item = turn_in_choice.map(|c| {
                        if c == "claptrap" {
                            "claptrap_novelty_reward"
                        } else {
                            "hammerlock_precision_reward"
                        }
                    });
                    return;
                }
                if accepted && !entry.fur_accepted_seen && turn_in_choice.is_none() {
                    entry.fur_accepted_seen = true;
                    newly_accepted = true;
                }
                if let Some(choice) = turn_in_choice
                    && entry.fur_turnin_reward_item.is_none()
                {
                    let reward_tag = if choice == "claptrap" {
                        "claptrap_novelty_reward"
                    } else {
                        "hammerlock_precision_reward"
                    };
                    entry.fur_accepted_seen = true;
                    entry.fur_turnin_reward_item = Some(reward_tag);
                    newly_turned_in = Some((choice, reward_tag));
                }
            });
            if newly_accepted {
                let msg = format!("SIDE QUEST ACCEPTED: FUR COLLECTION (0/{target})");
                self.with_wave39_sidequest_mut(|entry| {
                    entry.last_quest_feedback = Some(msg.clone());
                });
                self.set_status_toast(msg);
                self.push_audio_cue(PlayAudioCue::MissionAccept);
            }
            if let Some((choice, reward_tag)) = newly_turned_in {
                let giver = if choice == "claptrap" {
                    "CLAPTRAP"
                } else {
                    "SIR HAMMERLOCK"
                };
                let msg = format!(
                    "FUR COLLECTION COMPLETE — {giver} REWARD [{reward_tag}] (+150 XP, +$60)"
                );
                self.with_wave39_sidequest_mut(|entry| {
                    entry.last_quest_feedback = Some(msg.clone());
                });
                self.set_status_toast(msg);
                self.push_audio_cue(PlayAudioCue::MissionComplete);
                self.push_audio_cue(PlayAudioCue::PickupCash);
            }
        }

        // 3. Strictly map-scoped Sanctuary 6-NPC Hub Tour live per-beat & 6/6 completion rewards.
        if is_sanctuary_hub_map_w39(&self.map_label)
            && let Some(ec) = self.early_campaign.as_ref()
        {
            let checklist = ec.sanctuary_hub_tour_checklist();
            if checklist.len() == 6 {
                let mut cur_mask = 0u8;
                for (idx, (_, done)) in checklist.iter().enumerate() {
                    if *done {
                        cur_mask |= 1u8 << idx;
                    }
                }
                let full_mask = 0b0011_1111u8;
                let mut newly_completed_beats: Vec<(&'static str, usize)> = Vec::new();
                let mut grant_full_completion_bonus = false;
                let done_count = cur_mask.count_ones() as usize;
                self.with_wave39_sidequest_mut(|entry| {
                    if !entry.sanctuary_tour_synced_from_save {
                        entry.sanctuary_tour_synced_from_save = true;
                        entry.sanctuary_tour_rewarded_mask = cur_mask;
                        entry.sanctuary_tour_completion_bonus_granted = cur_mask == full_mask;
                        return;
                    }
                    let delta = cur_mask & !entry.sanctuary_tour_rewarded_mask;
                    if delta != 0 {
                        for (idx, (slug, _)) in checklist.iter().enumerate() {
                            let bit = 1u8 << idx;
                            if (delta & bit) != 0 {
                                entry.sanctuary_tour_rewarded_mask |= bit;
                                newly_completed_beats.push((*slug, done_count));
                            }
                        }
                    }
                    if cur_mask == full_mask && !entry.sanctuary_tour_completion_bonus_granted {
                        entry.sanctuary_tour_completion_bonus_granted = true;
                        grant_full_completion_bonus = true;
                    }
                });

                for (slug, count) in newly_completed_beats {
                    self.award_player_xp_with_popup(SANCTUARY_TOUR_BEAT_XP_REWARD, false);
                    self.player_money = self
                        .player_money
                        .saturating_add(SANCTUARY_TOUR_BEAT_CASH_REWARD);
                    let label = sanctuary_tour_beat_label_w39(slug);
                    let msg = format!(
                        "SANCTUARY HUB TOUR ({count}/6): {label} (+{SANCTUARY_TOUR_BEAT_XP_REWARD} XP, +${SANCTUARY_TOUR_BEAT_CASH_REWARD})"
                    );
                    self.with_wave39_sidequest_mut(|entry| {
                        entry.last_quest_feedback = Some(msg.clone());
                    });
                    self.set_status_toast(msg);
                    self.push_audio_cue(PlayAudioCue::MissionObjective);
                }

                if grant_full_completion_bonus {
                    self.award_player_xp_with_popup(SANCTUARY_TOUR_COMPLETE_BONUS_XP, false);
                    self.player_money = self
                        .player_money
                        .saturating_add(SANCTUARY_TOUR_COMPLETE_BONUS_CASH);
                    let msg = format!(
                        "SANCTUARY HUB TOUR COMPLETE (6/6)! (+{SANCTUARY_TOUR_COMPLETE_BONUS_XP} XP, +${SANCTUARY_TOUR_COMPLETE_BONUS_CASH})"
                    );
                    self.with_wave39_sidequest_mut(|entry| {
                        entry.last_quest_feedback = Some(msg.clone());
                    });
                    self.set_status_toast(msg);
                    self.push_audio_cue(PlayAudioCue::MissionComplete);
                    self.push_audio_cue(PlayAudioCue::PickupCash);
                }
            }
        }
    }

    /// Clears this world's transient Wave 39 sidequest & explosive proc side-state on map travel
    /// (Wave 39; **UNVERIFIED**).
    pub(super) fn clear_wave39_sidequest_live_state_on_travel(&mut self) {
        let key = self.wave13_state_key();
        WAVE39_SIDEQUEST_LIVE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.remove(&key);
        });
    }

    /// Returns the live Southern Shelf optional quest snapshot
    /// `(accepted, samples_collected, sample_target, turn_in_choice, midgemong_defeated)` when on
    /// `SouthernShelf_P`, or `None` on all other maps (Wave 39; **UNVERIFIED**).
    pub fn southern_shelf_optional_quest_live_snapshot(
        &self,
    ) -> Option<(bool, u8, u8, Option<&'static str>, bool)> {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return None;
        }
        self.early_campaign
            .as_ref()?
            .chapter2_optional_quest_snapshot()
    }

    /// Returns the locked Southern Shelf Fur Collection clean-room quest reward item tag
    /// (`"hammerlock_precision_reward"` or `"claptrap_novelty_reward"`) once turned in on
    /// `SouthernShelf_P`, or `None` otherwise (Wave 39; **UNVERIFIED**).
    pub fn southern_shelf_fur_reward_item(&self) -> Option<&'static str> {
        if !is_southern_shelf_map_w39(&self.map_label) {
            return None;
        }
        self.with_wave39_sidequest_ref(|entry| entry.and_then(|e| e.fur_turnin_reward_item))
            .or_else(|| {
                self.early_campaign
                    .as_ref()
                    .and_then(|ec| ec.chapter2_fur_turn_in_choice())
                    .map(|choice| {
                        if choice == "claptrap" {
                            "claptrap_novelty_reward"
                        } else {
                            "hammerlock_precision_reward"
                        }
                    })
            })
    }

    /// Returns the live Sanctuary 6-NPC Hub Tour snapshot
    /// `(completed_count, total_count, is_complete, next_beat_slug, next_objective_summary)` when
    /// on `Sanctuary_P`, or `None` on all other maps (Wave 39; **UNVERIFIED**).
    pub fn sanctuary_hub_tour_live_snapshot(
        &self,
    ) -> Option<(usize, usize, bool, Option<&'static str>, &'static str)> {
        if !is_sanctuary_hub_map_w39(&self.map_label) {
            return None;
        }
        self.early_campaign.as_ref()?.sanctuary_hub_tour_snapshot()
    }

    /// Returns the most recent Wave 39 sidequest / Sanctuary Hub Tour quest-item or reward
    /// feedback message emitted on this world, if any (Wave 39; **UNVERIFIED**).
    pub fn sidequest_last_feedback(&self) -> Option<String> {
        self.with_wave39_sidequest_ref(|entry| entry.and_then(|e| e.last_quest_feedback.clone()))
    }

    /// Returns the number of live (non-dropped) per-world Wave 39 sidequest state entries on the
    /// current thread after pruning dead `Weak` owners (Wave 39 diagnostic helper).
    pub fn live_sidequest_world_state_entries() -> usize {
        WAVE39_SIDEQUEST_LIVE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Records a bounded Explosive status/blast proc flash timer (`duration_sec` in `0.05..=10.0 s`)
    /// on live world enemy `entity_id` so [`Self::active_target_elemental_proc_flags`] and
    /// [`Self::active_boss_elemental_proc_flags`] reflect active Explosive procs alongside
    /// Fire/Shock/Corrosive/Slag DoTs (Wave 39; **UNVERIFIED**).
    pub fn record_enemy_explosive_proc(&mut self, entity_id: u64, duration_sec: f32) -> bool {
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return false;
        }
        let alive = self
            .world_encounters
            .as_ref()
            .and_then(|d| d.enemy(entity_id))
            .is_some_and(|e| e.is_alive());
        if !alive {
            return false;
        }
        let clamped = duration_sec.clamp(0.05, 10.0);
        self.with_wave39_sidequest_mut(|entry| {
            if !entry.explosive_proc_timers.contains_key(&entity_id)
                && entry.explosive_proc_timers.len() >= MAX_EXPLOSIVE_PROC_ENTRIES_PER_WORLD
                && let Some(&oldest) = entry.explosive_proc_timers.keys().next()
            {
                entry.explosive_proc_timers.remove(&oldest);
            }
            let slot = entry.explosive_proc_timers.entry(entity_id).or_insert(0.0);
            if clamped > *slot {
                *slot = clamped;
            }
        });
        true
    }

    /// Computes live [`EnemyElementalProcFlags`] for one alive world enemy (`entity_id`) by
    /// combining `WorldEnemyInstance::active_dots`, `TargetStatusTracker::active_effects`, and
    /// active per-enemy explosive proc timers (Wave 39; **UNVERIFIED**).
    pub fn enemy_elemental_proc_flags(&self, entity_id: u64) -> EnemyElementalProcFlags {
        let Some(enemy) = self.world_encounters.as_ref().and_then(|d| d.enemy(entity_id)) else {
            return EnemyElementalProcFlags::empty();
        };
        if !enemy.is_alive() {
            return EnemyElementalProcFlags::empty();
        }
        let mut flags = EnemyElementalProcFlags::empty();
        for dot in &enemy.active_dots {
            if !dot.remaining_sec.is_finite() || dot.remaining_sec <= 0.0 {
                continue;
            }
            match dot.kind {
                crate::ai::ElementalDotKind::Fire => flags.fire = true,
                crate::ai::ElementalDotKind::Shock => flags.shock = true,
                crate::ai::ElementalDotKind::Corrosive => flags.corrosive = true,
                crate::ai::ElementalDotKind::Slag => flags.slag = true,
            }
        }
        if let Some(obj) = self.world_enemy_target_obj(entity_id) {
            for eff in self.status_tracker.active_effects(obj) {
                if !eff.remaining_s.is_finite() || eff.remaining_s <= 0.0 {
                    continue;
                }
                match eff.element {
                    DamageElement::Fire => flags.fire = true,
                    DamageElement::Shock => flags.shock = true,
                    DamageElement::Corrosive => flags.corrosive = true,
                    DamageElement::Slag => flags.slag = true,
                    DamageElement::Explosive => flags.explosive = true,
                    DamageElement::Normal => {}
                }
            }
        }
        let has_explosive_timer = self.with_wave39_sidequest_ref(|entry| {
            entry
                .and_then(|e| e.explosive_proc_timers.get(&entity_id))
                .is_some_and(|&rem| rem.is_finite() && rem > 0.0)
        });
        if has_explosive_timer {
            flags.explosive = true;
        }
        flags
    }

    /// Computes live [`EnemyElementalProcFlags`] (Fire / Shock / Corrosive / Slag / Explosive) for
    /// the currently targeted enemy (crosshair LOS target with fallback to the recently damaged
    /// linger target, matching `select_enemy_hud_bars`) so HUD target-ring proc icons (`#1526`)
    /// can consume live combat status cleanly (Wave 39; **UNVERIFIED**).
    pub fn active_target_elemental_proc_flags(&self) -> EnemyElementalProcFlags {
        let eye = self.mover.eye();
        if !eye.iter().all(|c| c.is_finite()) {
            return EnemyElementalProcFlags::empty();
        }
        let [fwd, _, _] = rotator_axes(self.mover.view);
        let min_cos = cos_f64(TARGET_ENEMY_AIM_MAX_ANGLE_DEG * (std::f64::consts::PI / 180.0));

        #[derive(Clone, Copy)]
        enum TargetPick {
            World(u64),
            Range(usize),
        }

        let mut best_aim: Option<(TargetPick, f64, f64)> = None;
        let is_better = |cand_dot: f64, cand_dist: f64, prev: Option<(TargetPick, f64, f64)>| {
            match prev {
                None => true,
                Some((_, best_dot, best_dist)) => {
                    cand_dot > best_dot + 1e-6
                        || ((cand_dot - best_dot).abs() <= 1e-6 && cand_dist < best_dist)
                }
            }
        };

        if let Some(director) = self.world_encounters.as_ref() {
            for (&entity_id, enemy) in director.enemies() {
                if !enemy.is_alive() {
                    continue;
                }
                let spine_top = if enemy.is_boss { 140.0 } else { 100.0 };
                if let Some((dot, dist)) = self.enemy_aim_dot_and_los(
                    eye,
                    fwd,
                    enemy.location,
                    spine_top,
                    TARGET_ENEMY_AIM_MAX_DIST_UU,
                    min_cos,
                ) && is_better(dot, dist, best_aim)
                {
                    best_aim = Some((TargetPick::World(entity_id), dot, dist));
                }
            }
        }
        for (idx, c) in self.sanctuary_range.combatants().iter().enumerate() {
            if !c.alive {
                continue;
            }
            let spine_top = if c.capsule_half_height_uu.is_finite() && c.capsule_half_height_uu > 0.0 {
                c.capsule_half_height_uu.max(64.0)
            } else {
                96.0
            };
            if let Some((dot, dist)) = self.enemy_aim_dot_and_los(
                eye,
                fwd,
                c.location,
                spine_top,
                TARGET_ENEMY_AIM_MAX_DIST_UU,
                min_cos,
            ) && is_better(dot, dist, best_aim)
            {
                best_aim = Some((TargetPick::Range(idx), dot, dist));
            }
        }

        let selected = best_aim.map(|(sel, _, _)| sel).or_else(|| {
            let id = self.last_damaged_enemy_id?;
            if self.last_damaged_enemy_linger_sec <= 0.0 {
                return None;
            }
            if self.last_damaged_enemy_is_range {
                let c = self.sanctuary_range.combatants().get(id as usize)?;
                if !c.alive || !c.location.iter().all(|v| v.is_finite()) {
                    return None;
                }
                let dx = c.location[0] - eye[0];
                let dy = c.location[1] - eye[1];
                let dz = c.location[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                (dist.is_finite() && dist <= TARGET_ENEMY_LINGER_MAX_DIST_UU)
                    .then_some(TargetPick::Range(id as usize))
            } else {
                let e = self.world_encounters.as_ref()?.enemy(id)?;
                if !e.is_alive() || !e.location.iter().all(|v| v.is_finite()) {
                    return None;
                }
                let dx = e.location[0] - eye[0];
                let dy = e.location[1] - eye[1];
                let dz = e.location[2] - eye[2];
                let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
                (dist.is_finite() && dist <= TARGET_ENEMY_LINGER_MAX_DIST_UU)
                    .then_some(TargetPick::World(id))
            }
        });

        match selected {
            Some(TargetPick::World(entity_id)) => self.enemy_elemental_proc_flags(entity_id),
            Some(TargetPick::Range(idx)) => {
                if let Some(c) = self.sanctuary_range.combatants().get(idx) {
                    EnemyElementalProcFlags {
                        fire: c.burn_dot.remaining_sec.is_finite() && c.burn_dot.remaining_sec > 0.0,
                        shock: c.electrocute_dot.remaining_sec.is_finite()
                            && c.electrocute_dot.remaining_sec > 0.0,
                        corrosive: c.corrode_dot.remaining_sec.is_finite()
                            && c.corrode_dot.remaining_sec > 0.0,
                        slag: c.slag_remaining_sec.is_finite() && c.slag_remaining_sec > 0.0,
                        explosive: false,
                    }
                } else {
                    EnemyElementalProcFlags::empty()
                }
            }
            None => EnemyElementalProcFlags::empty(),
        }
    }

    /// Computes live [`EnemyElementalProcFlags`] (Fire / Shock / Corrosive / Slag / Explosive) for
    /// the active boss enemy (alive `is_boss` within `BOSS_ENEMY_MAX_DIST_UU` with LOS or recent
    /// damage linger, matching `select_enemy_hud_bars`) so HUD boss-bar proc icons (`#1526`) can
    /// consume live combat status cleanly (Wave 39; **UNVERIFIED**).
    pub fn active_boss_elemental_proc_flags(&self) -> EnemyElementalProcFlags {
        let eye = self.mover.eye();
        if !eye.iter().all(|c| c.is_finite()) {
            return EnemyElementalProcFlags::empty();
        }
        let Some(director) = self.world_encounters.as_ref() else {
            return EnemyElementalProcFlags::empty();
        };
        let mut best_boss: Option<(bool, f64, u64)> = None;
        for (&entity_id, enemy) in director.enemies() {
            if !enemy.is_alive() || !enemy.is_boss || !enemy.location.iter().all(|c| c.is_finite())
            {
                continue;
            }
            let dx = enemy.location[0] - eye[0];
            let dy = enemy.location[1] - eye[1];
            let dz = enemy.location[2] - eye[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if !dist.is_finite() || dist > BOSS_ENEMY_MAX_DIST_UU {
                continue;
            }
            let recently_damaged = self.last_damaged_boss_id == Some(entity_id)
                && self.last_damaged_boss_linger_sec > 0.0;
            let boss_chest = [enemy.location[0], enemy.location[1], enemy.location[2] + 56.0];
            let has_los = self.has_clear_los_to_point(eye, boss_chest);
            if !has_los && !recently_damaged {
                continue;
            }
            let replace = match best_boss {
                None => true,
                Some((prev_recent, prev_dist, _)) => {
                    (recently_damaged && !prev_recent)
                        || (recently_damaged == prev_recent && dist < prev_dist)
                }
            };
            if replace {
                best_boss = Some((recently_damaged, dist, entity_id));
            }
        }
        match best_boss {
            Some((_, _, entity_id)) => self.enemy_elemental_proc_flags(entity_id),
            None => EnemyElementalProcFlags::empty(),
        }
    }

    /// Convenience 5-bit mask wrapper over [`Self::active_target_elemental_proc_flags`]
    /// (bit 0 = Fire, bit 1 = Shock, bit 2 = Corrosive, bit 3 = Slag, bit 4 = Explosive).
    pub fn active_target_elemental_proc_bitmask(&self) -> u8 {
        self.active_target_elemental_proc_flags().bitmask()
    }

    /// Convenience 5-bit mask wrapper over [`Self::active_boss_elemental_proc_flags`]
    /// (bit 0 = Fire, bit 1 = Shock, bit 2 = Corrosive, bit 3 = Slag, bit 4 = Explosive).
    pub fn active_boss_elemental_proc_bitmask(&self) -> u8 {
        self.active_boss_elemental_proc_flags().bitmask()
    }
}
