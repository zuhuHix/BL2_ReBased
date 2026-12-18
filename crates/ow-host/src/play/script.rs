//! Owner: lane H-PLAY-SYNC. Extended `--play-script` parser preserving 100% compatibility with
//! `ow_assets::movement::walk::parse_script` while adding scriptable gameplay actions
//! (`interact`, `reload`, `phaselock`, `wait`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Host scripting format (not a game format; UNVERIFIED).
//!
//! **Syntax:**
//! - Blank lines and `#` comments are skipped.
//! - Every `walk::parse_script` line (`seconds forward strafe actions yaw name...`) parses to the exact
//!   same [`Segment`]; the `actions` column accepts `0`, `1`, `j`, `f`, `jf`, `fj`, `1f` plus optional
//!   single-letter flags `e` (interact on first tick), `r` (reload on first tick), `p` (phaselock on
//!   first tick), `w` (explicit wait / no-op), or comma-separated words (`interact`, `reload`,
//!   `phaselock`, `fire`, `jump`, `wait`).
//! - Shorthand directive lines:
//!   - `wait <seconds> [name...]`
//!   - `interact [seconds] [name...]` (defaults to one simulation tick when `seconds` is omitted)
//!   - `reload [seconds] [name...]`
//!   - `phaselock [seconds] [name...]`

use std::borrow::Cow;

use ow_core::fmt::fmt_f;

use crate::inventory_movie::StatusMenuTab;
use crate::movement::walk::Segment;
use crate::pause_movie::VaultHunterClass;
use crate::play::step_seconds;
use crate::vendor_movie::VendorMovieTab;

/// Per-segment gameplay action triggers beyond `Segment::jump` and `Segment::fire` (fired on the
/// segment's first simulation tick, matching `Segment::jump`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SegmentActions {
    pub interact: bool,
    pub reload: bool,
    pub phaselock: bool,
    /// Optional 1-based weapon slot switch (`1`..=`4`) on the segment's first tick (lane G4).
    pub slot_select: Option<u8>,
    /// Toggle Inventory / ECHO menu on the segment's first tick (lane INV3).
    pub inventory_toggle: bool,
    /// Toggle side-by-side Inventory compare mode on the segment's first tick (lane INV3).
    pub inv_compare: bool,
    /// Inventory vertical selection delta (`-1` up, `+1` down) on the segment's first tick (lane INV3).
    pub inv_nav: i32,
    /// Inventory horizontal panel target (`-1` Equipped / left, `+1` Backpack / right) on first tick (lane INV3).
    pub inv_panel_dir: i32,
    /// Inventory backpack sort cycle delta on first tick (lane INV3).
    pub inv_sort: i32,
    /// Inventory confirm / equip / swap action on first tick (lane INV3).
    pub inv_equip: bool,
    /// Toggle 3D Inspect mode (`[F]`) on first tick (lane P5).
    pub inv_inspect: bool,
    /// Orbit inspected 3D weapon yaw delta in whole degrees on first tick (lane P5).
    pub inv_orbit_yaw_deg: i32,
    /// Orbit inspected 3D weapon pitch delta in whole degrees on first tick (lane P5).
    pub inv_orbit_pitch_deg: i32,
    /// Non-destructive unequip (`[U]`/`[Del]`) on first tick (lane P5).
    pub inv_unequip: bool,
    /// Open StatusMenu (if closed) and switch to an explicit tab on first tick (lane A6; UNVERIFIED).
    pub status_tab: Option<StatusMenuTab>,
    /// Allocate 1 skill point on the selected skill (or unlock Phaselock) on first tick (lane A6; UNVERIFIED).
    pub skill_spend: bool,
    /// Refund all invested skill points on first tick (lane A6; UNVERIFIED).
    pub skill_respec: bool,
    /// Select an explicit Maya skill tree (`0` = Motion, `1` = Harmony, `2` = Cataclysm) on first tick (lane A6; UNVERIFIED).
    pub skill_tree: Option<u8>,
    /// Move Maya skill tree cursor by `delta` (`-1` up, `+1` down) on first tick (lane A6; UNVERIFIED).
    pub skill_cursor: i32,
    /// Toggle 3-tree Overview mode (`[Q]` / `skill_overview`) on first tick (lane SK2; UNVERIFIED).
    pub skill_overview: bool,
    /// Accept Sanctuary Fire Mission if `NotStarted` on first tick (lane SL3; UNVERIFIED).
    pub mission_accept: bool,
    /// Advance Sanctuary Fire Mission to `KillTargetWithFire` and spawn range combatants on first tick (lane SL3; UNVERIFIED).
    pub mission_go_range: bool,
    /// Defeat the Sanctuary firing-range target dummy cleanly on first tick (lane SL3; UNVERIFIED).
    pub mission_kill_target: bool,
    /// Turn in Sanctuary Fire Mission if `ReadyToTurnIn` on first tick (lane SL3; UNVERIFIED).
    pub mission_turn_in: bool,
    /// Force Maya into Fight For Your Life via `HostPlayDownRuntime::force_down` on first tick (lane SL3; UNVERIFIED).
    pub force_down: bool,
    /// Trigger Second Wind recovery on first tick while downed (lane SL3; UNVERIFIED).
    pub second_wind: bool,
    /// Spawn Sanctuary firing-range target dummy and hostile skirmisher on first tick (lane SL3; UNVERIFIED).
    pub spawn_range_targets: bool,
    /// Trigger immediate FFYL Give Up (`Downed -> BleedingOut`) on first tick (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub give_up: bool,
    /// Open the nearest Sanctuary vending machine regardless of distance on first tick (Wave 2,
    /// AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub vendor_open: bool,
    /// Switch the open vending machine tab (`buy`, `buyback`, `sell`) on first tick (Wave 2,
    /// AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub vendor_tab: Option<VendorMovieTab>,
    /// Toggle the Pause Menu open/closed on first tick (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// UNVERIFIED).
    pub pause_toggle: bool,
    /// Place Maya inside Sanctuary's rotunda facing `FastTravelStation_0` (~240 uu in front, ~+6 deg upward pitch)
    /// on first tick (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub face_fast_travel: bool,
    /// Place Maya in front of an unobstructed Sanctuary vending machine (preferring Items -> Health -> Weapons)
    /// aiming directly at it so `[E] SHOP` triggers cleanly on first tick (PP4, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub face_vendor: bool,
    /// Place Maya inside Claptrap's Place facing Chapter 1's `Ep1_WeaponLocker` pistol cabinet on first tick (`UNVERIFIED`).
    pub face_pistol_cabinet: bool,
    /// Place Maya facing Chapter 1's `GenericButton` power breaker switch on first tick (`UNVERIFIED`).
    pub face_power_switch: bool,
    /// Place Maya facing the nearest closed smashable Bullymong pile on first tick (`UNVERIFIED`).
    pub face_smashable_pile: bool,
    /// Place Maya facing Chapter 1's Knuckle Dragger arena (after unlocking gate) on first tick (`UNVERIFIED`).
    pub face_knuckle_dragger: bool,
    /// Place Maya facing the nearest 3D skeletal loot container in `LootContainerRegistry` on first tick (`UNVERIFIED`).
    pub face_loot_container: bool,
    /// Open `UI_FastTravelStation` menu directly on first tick (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// UNVERIFIED).
    pub fast_travel_open: bool,
    /// Open the nearest Marcus Weapons vending machine (`ShopKind::Weapons`) directly on first tick
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub vendor_open_weapons: bool,
    /// Open the nearest Dr. Zed Health/Shields vending machine (`ShopKind::Health`) directly on first tick
    /// (Wave 2 Q4, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub vendor_open_health: bool,
    /// Jump `host_down` directly into `RespawnStage::ReMaterializing` (progress ~0.45) at `FastTravelStation_0`'s
    /// exit point with 3rd-person rotunda camera & Maya materializing (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// UNVERIFIED).
    pub force_rerez: bool,
    /// Jump directly to post-respawn 1st-person with `Reconstruction` training text box + red `-$FEE` readout active
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub force_respawn_notice: bool,
    /// Open the native Front-End Main Menu / Character Select (`TitleMenusClik.swf`) on first tick
    /// (lane WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
    pub front_end_open: bool,
    /// Throw active grenade (`G`) on first tick (lane WD-INT; UNVERIFIED host stand-in).
    pub grenade: bool,
    /// Perform melee strike (`V`) on first tick (lane WD-INT; UNVERIFIED host stand-in).
    pub melee: bool,
    /// Engage Aim Down Sights (`RMB`) persistently until `ads_off` (lane WD-INT; UNVERIFIED host stand-in).
    pub ads_on: bool,
    /// Release Aim Down Sights (`RMB`) (lane WD-INT; UNVERIFIED host stand-in).
    pub ads_off: bool,
    /// Open nearest closed loot container (or spawn/open fallback chest if none in range; lane WD-INT; UNVERIFIED).
    pub open_chest: bool,
    /// Spawn map-appropriate outdoor/range encounters on first tick (lane WD-INT; UNVERIFIED host stand-in).
    pub spawn_encounters: bool,
    /// Switch active Vault Hunter class (`maya|axton|salvador|zero|gaige|krieg`; lane WD-INT; UNVERIFIED host stand-in).
    pub select_class: Option<VaultHunterClass>,
}

impl SegmentActions {
    pub const fn none() -> Self {
        Self {
            interact: false,
            reload: false,
            phaselock: false,
            slot_select: None,
            inventory_toggle: false,
            inv_compare: false,
            inv_nav: 0,
            inv_panel_dir: 0,
            inv_sort: 0,
            inv_equip: false,
            inv_inspect: false,
            inv_orbit_yaw_deg: 0,
            inv_orbit_pitch_deg: 0,
            inv_unequip: false,
            status_tab: None,
            skill_spend: false,
            skill_respec: false,
            skill_tree: None,
            skill_cursor: 0,
            skill_overview: false,
            mission_accept: false,
            mission_go_range: false,
            mission_kill_target: false,
            mission_turn_in: false,
            force_down: false,
            second_wind: false,
            spawn_range_targets: false,
            give_up: false,
            vendor_open: false,
            vendor_tab: None,
            pause_toggle: false,
            face_fast_travel: false,
            face_vendor: false,
            face_pistol_cabinet: false,
            face_power_switch: false,
            face_smashable_pile: false,
            face_knuckle_dragger: false,
            face_loot_container: false,
            fast_travel_open: false,
            vendor_open_weapons: false,
            vendor_open_health: false,
            force_rerez: false,
            force_respawn_notice: false,
            front_end_open: false,
            grenade: false,
            melee: false,
            ads_on: false,
            ads_off: false,
            open_chest: false,
            spawn_encounters: false,
            select_class: None,
        }
    }

    pub const fn any(&self) -> bool {
        self.interact
            || self.reload
            || self.phaselock
            || self.slot_select.is_some()
            || self.inventory_toggle
            || self.inv_compare
            || self.inv_nav != 0
            || self.inv_panel_dir != 0
            || self.inv_sort != 0
            || self.inv_equip
            || self.inv_inspect
            || self.inv_orbit_yaw_deg != 0
            || self.inv_orbit_pitch_deg != 0
            || self.inv_unequip
            || self.status_tab.is_some()
            || self.skill_spend
            || self.skill_respec
            || self.skill_tree.is_some()
            || self.skill_cursor != 0
            || self.skill_overview
            || self.mission_accept
            || self.mission_go_range
            || self.mission_kill_target
            || self.mission_turn_in
            || self.force_down
            || self.second_wind
            || self.spawn_range_targets
            || self.give_up
            || self.vendor_open
            || self.vendor_tab.is_some()
            || self.pause_toggle
            || self.face_fast_travel
            || self.face_vendor
            || self.face_pistol_cabinet
            || self.face_power_switch
            || self.face_smashable_pile
            || self.face_knuckle_dragger
            || self.face_loot_container
            || self.fast_travel_open
            || self.vendor_open_weapons
            || self.vendor_open_health
            || self.force_rerez
            || self.force_respawn_notice
            || self.front_end_open
            || self.grenade
            || self.melee
            || self.ads_on
            || self.ads_off
            || self.open_chest
            || self.spawn_encounters
            || self.select_class.is_some()
    }
}

/// Deterministic 14-link Sanctuary Phase 4 vertical-slice `--play-script` preset text
/// (lane WG2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host check).
///
/// Uses only existing `PlayScript` / [`SegmentActions`] directives to exercise:
/// spawn settle, grounded walk, Sanctuary Fire Mission accept/range, ADS + fire, Phaselock cast,
/// target kill + mission turn-in, interactive container opening, weapon slot/inventory equip,
/// vending machine interaction, FFYL, Second Wind + bleed-out, New-U respawn, and Fast Travel
/// station readiness.
pub const SANCTUARY_VERTICAL_SLICE_14_LINKS_SCRIPT: &str = "\
# Lane WG2: Deterministic 14-link interactive Sanctuary Phase 4 vertical-slice preset (UNVERIFIED)
wait 0.15 l1_spawn_maya
0.35 1 0 0 0 l2_walk_and_collide
mission_accept 0.05 l9_mission_accept
mission_go_range 0.05 l9_mission_enter_range
ads_on 0.15 l3_aim_and_ads
fire 0.15 l4_fight_fire
ads_off 0.05 l3_ads_release
phaselock 0.10 l5_phaselock_cast
mission_kill_target 0.10 l4_fight_kill_target
mission_turn_in 0.10 l10_mission_complete
open_chest 0.10 l6_loot_open_container
slot 2 0.05 l7_equip_slot2
inventory 0.05 l7_inventory_open
inv_right 0.05 l7_inventory_backpack
inv_equip 0.05 l7_inventory_equip_stage
inv_equip 0.05 l7_inventory_equip_confirm
inventory 0.05 l7_inventory_close
vendor_open 0.10 l8_vendor_open
vendor_tab buy 0.05 l8_vendor_buy_tab
interact 0.05 l8_vendor_transact
force_down 0.10 l11_enter_ffyl
second_wind 0.15 l12_second_wind
force_down 0.10 l12_ffyl_bleed_out
give_up 0.05 l12_give_up
wait 2.60 l13_new_u_respawn
face_fast_travel 0.05 l14_face_fast_travel
fast_travel_open 0.10 l14_fast_travel_open
";

/// Parsed play script: standard movement/fire [`Segment`]s paired 1-to-1 with [`SegmentActions`].
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PlayScript {
    pub segments: Vec<Segment>,
    pub actions: Vec<SegmentActions>,
}

impl PlayScript {
    /// Wraps plain `walk` segments with no extra gameplay actions.
    pub fn from_segments(segments: Vec<Segment>) -> Self {
        let actions = vec![SegmentActions::none(); segments.len()];
        Self { segments, actions }
    }

    /// Builds the deterministic 14-link Sanctuary Phase 4 vertical-slice [`PlayScript`] preset
    /// (lane WG2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host check).
    pub fn sanctuary_vertical_slice_14_links() -> Self {
        parse_play_script(SANCTUARY_VERTICAL_SLICE_14_LINKS_SCRIPT)
            .expect("built-in SANCTUARY_VERTICAL_SLICE_14_LINKS_SCRIPT must parse cleanly")
    }

    pub fn push(&mut self, segment: Segment, action: SegmentActions) {
        self.segments.push(segment);
        self.actions.push(action);
    }

    pub fn actions_for(&self, segment: usize) -> SegmentActions {
        self.actions.get(segment).copied().unwrap_or_default()
    }

    /// Serializes this [`PlayScript`] into canonical `--play-script` text that round-trips through
    /// [`parse_play_script`] (lane WG2; **UNVERIFIED** host format).
    pub fn to_script_text(&self) -> String {
        let mut out = String::new();
        const MAX_REPEAT_TOKENS: u32 = 64;
        for (idx, seg) in self.segments.iter().enumerate() {
            let act = self.actions_for(idx);
            let clean_name: String = seg
                .name
                .chars()
                .map(|c| if c == '\r' || c == '\n' { ' ' } else { c })
                .collect();
            let clean_name = clean_name.trim();
            let name_suffix = if clean_name.is_empty() {
                String::new()
            } else {
                format!(" {clean_name}")
            };

            let secs = fmt_f(seg.seconds, 6);
            let has_motion =
                seg.forward != 0.0 || seg.strafe != 0.0 || seg.yaw_per_tick != 0 || seg.jump || seg.fire;

            // Parameterized directive-only segments serialize via their dedicated shorthand directives
            // only when no movement/fire/jump is present so combined directives are never silently dropped.
            if !has_motion && let Some(vtab) = act.vendor_tab {
                let tab_name = match vtab {
                    VendorMovieTab::Buy => "buy",
                    VendorMovieTab::BuyBack => "buyback",
                    VendorMovieTab::Sell => "sell",
                };
                out.push_str(&format!("vendor_tab {tab_name} {secs}{name_suffix}\n"));
                continue;
            }
            if !has_motion && let Some(stab) = act.status_tab {
                let tab_name = match stab {
                    StatusMenuTab::MissionLog => "mission",
                    StatusMenuTab::Map => "map",
                    StatusMenuTab::Inventory => "inventory",
                    StatusMenuTab::Skills => "skills",
                    StatusMenuTab::BadassRank => "badass",
                };
                out.push_str(&format!("status_tab {tab_name} {secs}{name_suffix}\n"));
                continue;
            }
            if !has_motion && let Some(tree) = act.skill_tree {
                out.push_str(&format!("skill_tree {tree} {secs}{name_suffix}\n"));
                continue;
            }
            if !has_motion && act.skill_cursor != 0 {
                out.push_str(&format!(
                    "skill_cursor {} {secs}{name_suffix}\n",
                    act.skill_cursor
                ));
                continue;
            }
            if !has_motion && let Some(class) = act.select_class {
                let cls_name = match class {
                    VaultHunterClass::Siren => "maya",
                    VaultHunterClass::Commando => "axton",
                    VaultHunterClass::Gunzerker => "salvador",
                    VaultHunterClass::Assassin => "zero",
                    VaultHunterClass::Mechromancer => "gaige",
                    VaultHunterClass::Psycho => "krieg",
                };
                out.push_str(&format!("select_class {cls_name} {secs}{name_suffix}\n"));
                continue;
            }
            if !has_motion && (act.inv_orbit_yaw_deg != 0 || act.inv_orbit_pitch_deg != 0) {
                out.push_str(&format!(
                    "inv_orbit {} {} {secs}{name_suffix}\n",
                    act.inv_orbit_yaw_deg, act.inv_orbit_pitch_deg
                ));
                continue;
            }

            let mut tokens: Vec<&'static str> = Vec::new();
            if seg.jump {
                tokens.push("jump");
            }
            if seg.fire {
                tokens.push("fire");
            }
            if act.interact {
                tokens.push("interact");
            }
            if act.reload {
                tokens.push("reload");
            }
            if act.phaselock {
                tokens.push("phaselock");
            }
            if let Some(slot) = act.slot_select {
                match slot {
                    1 => tokens.push("slot1"),
                    2 => tokens.push("slot2"),
                    3 => tokens.push("slot3"),
                    4 => tokens.push("slot4"),
                    _ => {}
                }
            }
            if act.inventory_toggle {
                tokens.push("inventory");
            }
            if act.inv_compare {
                tokens.push("inv_compare");
            }
            if act.inv_nav < 0 {
                for _ in 0..act.inv_nav.unsigned_abs().min(MAX_REPEAT_TOKENS) {
                    tokens.push("inv_up");
                }
            } else if act.inv_nav > 0 {
                for _ in 0..act.inv_nav.unsigned_abs().min(MAX_REPEAT_TOKENS) {
                    tokens.push("inv_down");
                }
            }
            if act.inv_panel_dir < 0 {
                tokens.push("inv_left");
            } else if act.inv_panel_dir > 0 {
                tokens.push("inv_right");
            }
            if act.inv_sort > 0 {
                for _ in 0..act.inv_sort.unsigned_abs().min(MAX_REPEAT_TOKENS) {
                    tokens.push("inv_sort");
                }
            }
            if act.inv_orbit_yaw_deg != 0 || act.inv_orbit_pitch_deg != 0 {
                tokens.push("inv_orbit");
            }
            if act.inv_equip {
                tokens.push("inv_equip");
            }
            if act.inv_inspect {
                tokens.push("inv_inspect");
            }
            if act.inv_unequip {
                tokens.push("inv_unequip");
            }
            if act.skill_spend {
                tokens.push("skill_spend");
            }
            if act.skill_respec {
                tokens.push("skill_respec");
            }
            if act.skill_overview {
                tokens.push("skill_overview");
            }
            if act.mission_accept {
                tokens.push("mission_accept");
            }
            if act.mission_go_range {
                tokens.push("mission_go_range");
            }
            if act.mission_kill_target {
                tokens.push("mission_kill_target");
            }
            if act.mission_turn_in {
                tokens.push("mission_turn_in");
            }
            if act.force_down {
                tokens.push("force_down");
            }
            if act.second_wind {
                tokens.push("second_wind");
            }
            if act.spawn_range_targets {
                tokens.push("spawn_range_targets");
            }
            if act.give_up {
                tokens.push("give_up");
            }
            if act.vendor_open {
                tokens.push("vendor_open");
            }
            if act.vendor_open_weapons {
                tokens.push("vendor_open_weapons");
            }
            if act.vendor_open_health {
                tokens.push("vendor_open_health");
            }
            if act.pause_toggle {
                tokens.push("pause");
            }
            if act.face_fast_travel {
                tokens.push("face_fast_travel");
            }
            if act.face_vendor {
                tokens.push("face_vendor");
            }
            if act.face_pistol_cabinet {
                tokens.push("face_pistol_cabinet");
            }
            if act.face_power_switch {
                tokens.push("face_power_switch");
            }
            if act.face_smashable_pile {
                tokens.push("face_smashable_pile");
            }
            if act.face_knuckle_dragger {
                tokens.push("face_knuckle_dragger");
            }
            if act.face_loot_container {
                tokens.push("face_loot_container");
            }
            if act.fast_travel_open {
                tokens.push("fast_travel_open");
            }
            if act.force_rerez {
                tokens.push("force_rerez");
            }
            if act.force_respawn_notice {
                tokens.push("force_respawn_notice");
            }
            if act.front_end_open {
                tokens.push("front_end_open");
            }
            if act.grenade {
                tokens.push("grenade");
            }
            if act.melee {
                tokens.push("melee");
            }
            if act.ads_on {
                tokens.push("ads_on");
            }
            if act.ads_off {
                tokens.push("ads_off");
            }
            if act.open_chest {
                tokens.push("open_chest");
            }
            if act.spawn_encounters {
                tokens.push("spawn_encounters");
            }

            let action_col = if tokens.is_empty() {
                "0".to_string()
            } else {
                tokens.join(",")
            };
            out.push_str(&format!(
                "{secs} {} {} {action_col} {}{name_suffix}\n",
                fmt_f(seg.forward, 6),
                fmt_f(seg.strafe, 6),
                seg.yaw_per_tick
            ));
        }
        out
    }
}

/// Parses an action token into `(jump, fire, SegmentActions)`.
fn parse_action_token(token: &str) -> Result<(bool, bool, SegmentActions), String> {
    if token.is_empty() {
        return Err("empty actions token".into());
    }
    let lower = token.to_ascii_lowercase();
    if lower == "0" || lower == "wait" {
        return Ok((false, false, SegmentActions::none()));
    }
    // Named word or comma-separated words (e.g. `interact`, `fire,reload`, `phaselock`, `slot2`, `inventory`).
    if lower.contains(',')
        || matches!(
            lower.as_str(),
            "jump"
                | "fire"
                | "interact"
                | "reload"
                | "phaselock"
                | "slot1"
                | "slot2"
                | "slot3"
                | "slot4"
                | "inventory"
                | "inv_compare"
                | "inv_up"
                | "inv_down"
                | "inv_left"
                | "inv_right"
                | "inv_sort"
                | "inv_equip"
                | "inv_inspect"
                | "inv_orbit"
                | "inv_unequip"
                | "skill_spend"
                | "skill_respec"
                | "skill_overview"
                | "mission_accept"
                | "mission_go_range"
                | "mission_kill_target"
                | "mission_turn_in"
                | "force_down"
                | "second_wind"
                | "spawn_range_targets"
                | "give_up"
                | "vendor_open"
                | "vendor_open_weapons"
                | "vendor_open_health"
                | "pause"
                | "face_fast_travel"
                | "face_vendor"
                | "face_pistol_cabinet"
                | "face_power_switch"
                | "face_smashable_pile"
                | "face_knuckle_dragger"
                | "face_loot_container"
                | "fast_travel_open"
                | "force_rerez"
                | "force_respawn_notice"
                | "front_end_open"
                | "grenade"
                | "melee"
                | "ads_on"
                | "ads_off"
                | "open_chest"
                | "spawn_encounters"
        )
    {
        let mut jump = false;
        let mut fire = false;
        let mut extra = SegmentActions::none();
        for part in lower.split(',') {
            match part {
                "0" | "wait" => {}
                "1" | "j" | "jump" => jump = true,
                "f" | "fire" => fire = true,
                "e" | "interact" => extra.interact = true,
                "r" | "reload" => extra.reload = true,
                "p" | "phaselock" => extra.phaselock = true,
                "slot1" => extra.slot_select = Some(1),
                "slot2" => extra.slot_select = Some(2),
                "slot3" => extra.slot_select = Some(3),
                "slot4" => extra.slot_select = Some(4),
                "inventory" => extra.inventory_toggle = true,
                "inv_compare" => extra.inv_compare = true,
                "inv_up" => extra.inv_nav = extra.inv_nav.saturating_sub(1),
                "inv_down" => extra.inv_nav = extra.inv_nav.saturating_add(1),
                "inv_left" => extra.inv_panel_dir = -1,
                "inv_right" => extra.inv_panel_dir = 1,
                "inv_sort" => extra.inv_sort = extra.inv_sort.saturating_add(1),
                "inv_equip" => extra.inv_equip = true,
                "inv_inspect" => extra.inv_inspect = true,
                "inv_orbit" => extra.inv_orbit_yaw_deg = extra.inv_orbit_yaw_deg.saturating_add(30),
                "inv_unequip" => extra.inv_unequip = true,
                "skill_spend" => extra.skill_spend = true,
                "skill_respec" => extra.skill_respec = true,
                "skill_overview" => extra.skill_overview = true,
                "mission_accept" => extra.mission_accept = true,
                "mission_go_range" => extra.mission_go_range = true,
                "mission_kill_target" => extra.mission_kill_target = true,
                "mission_turn_in" => extra.mission_turn_in = true,
                "force_down" => extra.force_down = true,
                "second_wind" => extra.second_wind = true,
                "spawn_range_targets" => extra.spawn_range_targets = true,
                "give_up" => extra.give_up = true,
                "vendor_open" => extra.vendor_open = true,
                "vendor_open_weapons" => extra.vendor_open_weapons = true,
                "vendor_open_health" => extra.vendor_open_health = true,
                "pause" => extra.pause_toggle = true,
                "face_fast_travel" => extra.face_fast_travel = true,
                "face_vendor" => extra.face_vendor = true,
                "face_pistol_cabinet" => extra.face_pistol_cabinet = true,
                "face_power_switch" => extra.face_power_switch = true,
                "face_smashable_pile" => extra.face_smashable_pile = true,
                "face_knuckle_dragger" => extra.face_knuckle_dragger = true,
                "face_loot_container" => extra.face_loot_container = true,
                "fast_travel_open" => extra.fast_travel_open = true,
                "force_rerez" => extra.force_rerez = true,
                "force_respawn_notice" => extra.force_respawn_notice = true,
                "front_end_open" => extra.front_end_open = true,
                "grenade" => extra.grenade = true,
                "melee" => extra.melee = true,
                "ads_on" => extra.ads_on = true,
                "ads_off" => extra.ads_off = true,
                "open_chest" => extra.open_chest = true,
                "spawn_encounters" => extra.spawn_encounters = true,
                other => {
                    return Err(format!(
                        "unknown action {other:?} (expected 0, 1/j/jump, f/fire, e/interact, r/reload, p/phaselock, slot1..slot4, inventory, inv_*, skill_*, mission_*, force_down, second_wind, spawn_range_targets, give_up, vendor_open, vendor_open_weapons, vendor_open_health, pause, face_fast_travel, face_vendor, fast_travel_open, force_rerez, force_respawn_notice, front_end_open, grenade, melee, ads_on, ads_off, open_chest, spawn_encounters, or wait)"
                    ));
                }
            }
        }
        return Ok((jump, fire, extra));
    }

    // Compact flag string (compatible with walk::parse_script: 1, j, f, jf, fj, 1f, plus e, r, p, w).
    let mut jump = false;
    let mut fire = false;
    let mut extra = SegmentActions::none();
    for ch in lower.chars() {
        match ch {
            '1' | 'j' => jump = true,
            'f' => fire = true,
            'e' => extra.interact = true,
            'r' => extra.reload = true,
            'p' => extra.phaselock = true,
            'w' => {}
            _ => {
                return Err(format!(
                    "the actions must be 0, 1 (or j), f, e, r, p, wait, or combinations thereof (got {token:?})"
                ));
            }
        }
    }
    Ok((jump, fire, extra))
}

/// Parses a shorthand directive (`wait`, `interact`, `reload`, `phaselock`, `fire`, `slot <1-4>`) if the line
/// starts with one.
fn try_parse_directive(line: &str, line_no: usize) -> Option<Result<(Segment, SegmentActions), String>> {
    let mut words = line.split_whitespace();
    let head = words.next()?.to_ascii_lowercase();
    let bad = |what: &str| format!("script line {line_no}: {what}: {line:?}");
    if head == "slot" {
        let rest: Vec<&str> = words.collect();
        let Some(slot_word) = rest.first() else {
            return Some(Err(bad("slot requires a slot number 1..4")));
        };
        let Ok(slot_num) = slot_word.parse::<u8>() else {
            return Some(Err(bad("slot number must be 1..4")));
        };
        if !(1..=4).contains(&slot_num) {
            return Some(Err(bad("slot number must be 1..4")));
        }
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("slot {slot_num}")
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                slot_select: Some(slot_num),
                ..SegmentActions::none()
            },
        )));
    }
    if head == "status_tab" {
        let rest: Vec<&str> = words.collect();
        let Some(tab_word) = rest.first() else {
            return Some(Err(bad(
                "status_tab requires a tab name (mission, map, inventory, skills, badass)",
            )));
        };
        let tab = match tab_word.to_ascii_lowercase().as_str() {
            "mission" | "missionlog" | "mission_log" => StatusMenuTab::MissionLog,
            "map" => StatusMenuTab::Map,
            "inventory" | "inv" => StatusMenuTab::Inventory,
            "skills" | "skill" => StatusMenuTab::Skills,
            "badass" | "badassrank" | "badass_rank" | "challenges" => StatusMenuTab::BadassRank,
            _ => {
                return Some(Err(bad(
                    "status_tab must be one of mission, map, inventory, skills, badass",
                )));
            }
        };
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("status_tab {}", tab_word.to_ascii_lowercase())
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                status_tab: Some(tab),
                ..SegmentActions::none()
            },
        )));
    }
    if head == "skill_tree" {
        let rest: Vec<&str> = words.collect();
        let Some(tree_word) = rest.first() else {
            return Some(Err(bad("skill_tree requires a tree index 0..2")));
        };
        let Ok(tree_idx) = tree_word.parse::<u8>() else {
            return Some(Err(bad("skill_tree index must be 0, 1, or 2")));
        };
        if tree_idx > 2 {
            return Some(Err(bad("skill_tree index must be 0, 1, or 2")));
        }
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("skill_tree {tree_idx}")
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                skill_tree: Some(tree_idx),
                ..SegmentActions::none()
            },
        )));
    }
    if head == "skill_cursor" {
        let rest: Vec<&str> = words.collect();
        let Some(delta_word) = rest.first() else {
            return Some(Err(bad("skill_cursor requires an integer delta")));
        };
        let Ok(delta) = delta_word.parse::<i32>() else {
            return Some(Err(bad("skill_cursor delta must be a whole number")));
        };
        let delta = delta.clamp(-127, 127);
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("skill_cursor {delta}")
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                skill_cursor: delta,
                ..SegmentActions::none()
            },
        )));
    }
    if head == "vendor_tab" {
        let rest: Vec<&str> = words.collect();
        let Some(tab_word) = rest.first() else {
            return Some(Err(bad("vendor_tab requires a tab name (buy, buyback, sell)")));
        };
        let tab = match tab_word.to_ascii_lowercase().as_str() {
            "buy" => VendorMovieTab::Buy,
            "buyback" | "buy_back" => VendorMovieTab::BuyBack,
            "sell" => VendorMovieTab::Sell,
            _ => {
                return Some(Err(bad("vendor_tab must be one of buy, buyback, sell")));
            }
        };
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("vendor_tab {}", tab_word.to_ascii_lowercase())
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                vendor_tab: Some(tab),
                ..SegmentActions::none()
            },
        )));
    }
    if head == "inv_orbit" {
        let rest: Vec<&str> = words.collect();
        let Some(yaw_word) = rest.first() else {
            return Some(Err(bad("inv_orbit requires yaw_deg (and optional pitch_deg, seconds)")));
        };
        let Ok(yaw_f) = yaw_word.parse::<f64>() else {
            return Some(Err(bad("inv_orbit yaw_deg is not a number")));
        };
        if !yaw_f.is_finite() {
            return Some(Err(bad("inv_orbit yaw_deg must be finite")));
        }
        let yaw_deg = yaw_f.round().clamp(-3600.0, 3600.0) as i32;
        let (pitch_deg, next_idx) = if let Some(p_word) = rest.get(1)
            && let Ok(p_f) = p_word.parse::<f64>()
        {
            if !p_f.is_finite() {
                return Some(Err(bad("inv_orbit pitch_deg must be finite")));
            }
            (p_f.round().clamp(-360.0, 360.0) as i32, 2usize)
        } else {
            (0i32, 1usize)
        };
        let (seconds, name_words) = if let Some(sec_word) = rest.get(next_idx)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[next_idx + 1..])
        } else {
            (step_seconds(), &rest[next_idx..])
        };
        let name = if name_words.is_empty() {
            format!("inv_orbit {yaw_deg} {pitch_deg}")
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                inv_orbit_yaw_deg: yaw_deg,
                inv_orbit_pitch_deg: pitch_deg,
                ..SegmentActions::none()
            },
        )));
    }
    if head == "select_class" {
        let rest: Vec<&str> = words.collect();
        let Some(class_word) = rest.first() else {
            return Some(Err(bad(
                "select_class requires a Vault Hunter name (maya, axton, salvador, zero, gaige, krieg)",
            )));
        };
        let class = match class_word.to_ascii_lowercase().as_str() {
            "maya" | "siren" => VaultHunterClass::Siren,
            "axton" | "commando" | "soldier" => VaultHunterClass::Commando,
            "salvador" | "gunzerker" | "merc" | "mercenary" => VaultHunterClass::Gunzerker,
            "zero" | "zer0" | "assassin" => VaultHunterClass::Assassin,
            "gaige" | "mechromancer" | "tulip" => VaultHunterClass::Mechromancer,
            "krieg" | "psycho" | "lilac" => VaultHunterClass::Psycho,
            _ => {
                return Some(Err(bad(
                    "select_class must be one of maya, axton, salvador, zero, gaige, krieg",
                )));
            }
        };
        let (seconds, name_words) = if let Some(sec_word) = rest.get(1)
            && let Ok(secs) = sec_word.parse::<f64>()
        {
            if !(secs.is_finite() && secs >= 0.0) {
                return Some(Err(bad("seconds must be finite and >= 0")));
            }
            (secs, &rest[2..])
        } else {
            (step_seconds(), &rest[1..])
        };
        let name = if name_words.is_empty() {
            format!("select_class {}", class_word.to_ascii_lowercase())
        } else {
            name_words.join(" ")
        };
        let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
        seg.name = Cow::Owned(name);
        return Some(Ok((
            seg,
            SegmentActions {
                select_class: Some(class),
                ..SegmentActions::none()
            },
        )));
    }
    let (default_name, extra, fire_flag, requires_duration, default_seconds) = match head.as_str() {
        "wait" => ("wait", SegmentActions::none(), false, true, step_seconds()),
        "fire" => ("fire", SegmentActions::none(), true, false, 0.10),
        "interact" => (
            "interact",
            SegmentActions {
                interact: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "reload" => (
            "reload",
            SegmentActions {
                reload: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "phaselock" => (
            "phaselock",
            SegmentActions {
                phaselock: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inventory" => (
            "inventory",
            SegmentActions {
                inventory_toggle: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_compare" => (
            "inv_compare",
            SegmentActions {
                inv_compare: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_up" => (
            "inv_up",
            SegmentActions {
                inv_nav: -1,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_down" => (
            "inv_down",
            SegmentActions {
                inv_nav: 1,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_left" => (
            "inv_left",
            SegmentActions {
                inv_panel_dir: -1,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_right" => (
            "inv_right",
            SegmentActions {
                inv_panel_dir: 1,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_sort" => (
            "inv_sort",
            SegmentActions {
                inv_sort: 1,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_equip" => (
            "inv_equip",
            SegmentActions {
                inv_equip: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_inspect" => (
            "inv_inspect",
            SegmentActions {
                inv_inspect: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "inv_unequip" => (
            "inv_unequip",
            SegmentActions {
                inv_unequip: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "skill_spend" => (
            "skill_spend",
            SegmentActions {
                skill_spend: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "skill_respec" => (
            "skill_respec",
            SegmentActions {
                skill_respec: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "skill_overview" => (
            "skill_overview",
            SegmentActions {
                skill_overview: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "mission_accept" => (
            "mission_accept",
            SegmentActions {
                mission_accept: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "mission_go_range" => (
            "mission_go_range",
            SegmentActions {
                mission_go_range: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "mission_kill_target" => (
            "mission_kill_target",
            SegmentActions {
                mission_kill_target: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "mission_turn_in" => (
            "mission_turn_in",
            SegmentActions {
                mission_turn_in: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "force_down" => (
            "force_down",
            SegmentActions {
                force_down: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "second_wind" => (
            "second_wind",
            SegmentActions {
                second_wind: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "spawn_range_targets" => (
            "spawn_range_targets",
            SegmentActions {
                spawn_range_targets: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "give_up" => (
            "give_up",
            SegmentActions {
                give_up: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "vendor_open" => (
            "vendor_open",
            SegmentActions {
                vendor_open: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "vendor_open_weapons" => (
            "vendor_open_weapons",
            SegmentActions {
                vendor_open_weapons: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "vendor_open_health" => (
            "vendor_open_health",
            SegmentActions {
                vendor_open_health: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "pause" => (
            "pause",
            SegmentActions {
                pause_toggle: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_fast_travel" => (
            "face_fast_travel",
            SegmentActions {
                face_fast_travel: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_vendor" => (
            "face_vendor",
            SegmentActions {
                face_vendor: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_pistol_cabinet" => (
            "face_pistol_cabinet",
            SegmentActions {
                face_pistol_cabinet: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_power_switch" => (
            "face_power_switch",
            SegmentActions {
                face_power_switch: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_smashable_pile" => (
            "face_smashable_pile",
            SegmentActions {
                face_smashable_pile: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_knuckle_dragger" => (
            "face_knuckle_dragger",
            SegmentActions {
                face_knuckle_dragger: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "face_loot_container" => (
            "face_loot_container",
            SegmentActions {
                face_loot_container: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "fast_travel_open" => (
            "fast_travel_open",
            SegmentActions {
                fast_travel_open: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "force_rerez" => (
            "force_rerez",
            SegmentActions {
                force_rerez: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "force_respawn_notice" => (
            "force_respawn_notice",
            SegmentActions {
                force_respawn_notice: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "front_end_open" => (
            "front_end_open",
            SegmentActions {
                front_end_open: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "grenade" => (
            "grenade",
            SegmentActions {
                grenade: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "melee" => (
            "melee",
            SegmentActions {
                melee: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "ads_on" => (
            "ads_on",
            SegmentActions {
                ads_on: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "ads_off" => (
            "ads_off",
            SegmentActions {
                ads_off: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "open_chest" => (
            "open_chest",
            SegmentActions {
                open_chest: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        "spawn_encounters" => (
            "spawn_encounters",
            SegmentActions {
                spawn_encounters: true,
                ..SegmentActions::none()
            },
            false,
            false,
            step_seconds(),
        ),
        _ => return None,
    };

    let rest: Vec<&str> = words.collect();
    let (seconds, name_words) = if requires_duration {
        let Some(first) = rest.first() else {
            return Some(Err(bad("wait requires a duration in seconds")));
        };
        let Ok(secs) = first.parse::<f64>() else {
            return Some(Err(bad("wait seconds is not a number")));
        };
        if !(secs.is_finite() && secs >= 0.0) {
            return Some(Err(bad("wait seconds must be finite and >= 0")));
        }
        (secs, &rest[1..])
    } else if let Some(first) = rest.first()
        && let Ok(secs) = first.parse::<f64>()
    {
        if !(secs.is_finite() && secs >= 0.0) {
            return Some(Err(bad("seconds must be finite and >= 0")));
        }
        (secs, &rest[1..])
    } else {
        (default_seconds, &rest[..])
    };

    let name = if name_words.is_empty() {
        default_name.to_string()
    } else {
        name_words.join(" ")
    };
    let mut seg = Segment::new("", seconds, 0.0, 0.0, false, 0);
    seg.name = Cow::Owned(name);
    seg.fire = fire_flag;
    Some(Ok((seg, extra)))
}

/// Parses `--play-script` text (module documentation).
pub fn parse_play_script(text: &str) -> Result<PlayScript, String> {
    let mut out = PlayScript::default();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line_no = n + 1;
        if let Some(res) = try_parse_directive(line, line_no) {
            let (seg, extra) = res?;
            out.push(seg, extra);
            continue;
        }
        let bad = |what: &str| format!("script line {line_no}: {what}: {line:?}");
        let mut words = line.split_whitespace();
        let mut number = |what: &str| -> Result<f64, String> {
            let w = words.next().ok_or_else(|| bad(&format!("no {what}")))?;
            w.parse::<f64>()
                .ok()
                .filter(|v| v.is_finite())
                .ok_or_else(|| bad(&format!("{what} is not a number")))
        };
        let seconds = number("seconds")?;
        let forward = number("forward")?;
        let strafe = number("strafe")?;
        if !(seconds >= 0.0) || !(-1.0..=1.0).contains(&forward) || !(-1.0..=1.0).contains(&strafe) {
            return Err(bad("seconds must be 0 or more, forward and strafe within -1..1"));
        }
        let action_word = words.next().ok_or_else(|| bad("no actions"))?;
        let (jump, fire, extra) = parse_action_token(action_word).map_err(|e| bad(&e))?;
        let yaw = words
            .next()
            .and_then(|w| w.parse::<i32>().ok())
            .ok_or_else(|| bad("yaw is not a whole number"))?;
        let name: Vec<&str> = words.collect();
        let mut seg = Segment::new("", seconds, forward, strafe, jump, yaw);
        seg.name = Cow::Owned(name.join(" "));
        seg.fire = fire;
        out.push(seg, extra);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanctuary_slice_and_down_directives_parse_as_lines_and_action_tokens() {
        let script = "\
# Sanctuary vertical slice directives
mission_accept 0.05 accept_fire
mission_go_range 0.05 enter_range
spawn_range_targets
mission_kill_target 0.10 kill_dummy
mission_turn_in turn_in
force_down 0.05 down_maya
second_wind 0.05 recover
0.05 0 0 mission_accept,spawn_range_targets 0 combo
";
        let parsed = parse_play_script(script).expect("Sanctuary slice directives must parse");
        assert_eq!(parsed.segments.len(), 8);
        assert_eq!(parsed.actions.len(), 8);

        assert!(parsed.actions[0].mission_accept);
        assert!(parsed.actions[0].any());
        assert_eq!(parsed.segments[0].name, "accept_fire");
        assert!((parsed.segments[0].seconds - 0.05).abs() < 1e-9);

        assert!(parsed.actions[1].mission_go_range);
        assert_eq!(parsed.segments[1].name, "enter_range");

        assert!(parsed.actions[2].spawn_range_targets);
        assert_eq!(parsed.segments[2].name, "spawn_range_targets");
        assert!((parsed.segments[2].seconds - step_seconds()).abs() < 1e-9);

        assert!(parsed.actions[3].mission_kill_target);
        assert_eq!(parsed.segments[3].name, "kill_dummy");

        assert!(parsed.actions[4].mission_turn_in);
        assert_eq!(parsed.segments[4].name, "turn_in");

        assert!(parsed.actions[5].force_down);
        assert_eq!(parsed.segments[5].name, "down_maya");

        assert!(parsed.actions[6].second_wind);
        assert_eq!(parsed.segments[6].name, "recover");

        assert!(parsed.actions[7].mission_accept);
        assert!(parsed.actions[7].spawn_range_targets);
        assert_eq!(parsed.segments[7].name, "combo");

        // Reject negative durations on new directives.
        assert!(parse_play_script("force_down -0.5").is_err());
        assert!(parse_play_script("mission_accept -1.0").is_err());
    }

    #[test]
    fn sanctuary_vertical_slice_14_links_preset_is_deterministic_and_round_trips() {
        let preset = PlayScript::sanctuary_vertical_slice_14_links();
        let again = PlayScript::sanctuary_vertical_slice_14_links();
        assert_eq!(preset, again, "14-link preset must be strictly deterministic");
        assert_eq!(preset.segments.len(), 27);
        assert_eq!(preset.segments.len(), preset.actions.len());
        assert!(preset.segments.iter().all(|s| s.seconds.is_finite() && s.seconds > 0.0));

        // Verify key directives covering all 14 vertical-slice links are present.
        assert!(preset.segments.iter().any(|s| s.forward > 0.0));
        assert!(preset.actions.iter().any(|a| a.ads_on));
        assert!(preset.actions.iter().any(|a| a.ads_off));
        assert!(preset.segments.iter().any(|s| s.fire));
        assert!(preset.actions.iter().any(|a| a.phaselock));
        assert!(preset.actions.iter().any(|a| a.open_chest));
        assert!(preset.actions.iter().any(|a| a.slot_select == Some(2)));
        assert!(preset.actions.iter().any(|a| a.inv_equip));
        assert!(preset.actions.iter().any(|a| a.vendor_open));
        assert!(preset.actions.iter().any(|a| a.vendor_tab == Some(VendorMovieTab::Buy)));
        assert!(preset.actions.iter().any(|a| a.mission_accept));
        assert!(preset.actions.iter().any(|a| a.mission_go_range));
        assert!(preset.actions.iter().any(|a| a.mission_kill_target));
        assert!(preset.actions.iter().any(|a| a.mission_turn_in));
        assert!(preset.actions.iter().any(|a| a.force_down));
        assert!(preset.actions.iter().any(|a| a.second_wind));
        assert!(preset.actions.iter().any(|a| a.give_up));
        assert!(preset.actions.iter().any(|a| a.face_fast_travel));
        assert!(preset.actions.iter().any(|a| a.fast_travel_open));

        // Serialize back to text and verify exact lossless parse round-trip!
        let serialized = preset.to_script_text();
        assert!(!serialized.trim().is_empty());
        let reparsed = parse_play_script(&serialized)
            .expect("serialized 14-link preset must parse back cleanly");
        assert_eq!(reparsed.segments.len(), preset.segments.len());
        assert_eq!(reparsed.actions, preset.actions);
        for (orig, rt) in preset.segments.iter().zip(reparsed.segments.iter()) {
            assert_eq!(orig.name, rt.name);
            assert!((orig.seconds - rt.seconds).abs() < 1e-6);
            assert!((orig.forward - rt.forward).abs() < 1e-6);
            assert!((orig.strafe - rt.strafe).abs() < 1e-6);
            assert_eq!(orig.jump, rt.jump);
            assert_eq!(orig.yaw_per_tick, rt.yaw_per_tick);
            assert_eq!(orig.fire, rt.fire);
        }
    }
}
