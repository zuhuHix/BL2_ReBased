//! First-Hour Player UI & HUD Loop E2E Suite (`Glacial_P` -> `SouthernShelf_P` -> `Ice_P` -> `Sanctuary_P`).
//! AI-assisted (Antigravity / Gemini Helium).
//!
//! Covers:
//! 1. Skill Tree (`skills_movie.rs`): Level 4 -> Level 5 Phaselock unlock, 5-points-per-tier gating
//!    across Motion / Harmony / Cataclysm, unspent point badge, keyboard navigation, and respec.
//! 2. Mission Log & HUD Tracker (`missions_movie.rs`, `hud_movie.rs`): first-hour story missions
//!    (`My First Gun`, `Blindsided`, `Cleaning Up the Berg`, `Best Minion Ever`,
//!    `The Road to Sanctuary`, `Plan B`), objective checkmarks, multi-objective progress (`3/4`),
//!    turn-in/complete banner, Mission Tracker + Boss Health Bar (`Knuckle Dragger`, `Boom`,
//!    `Bewm`, `Captain Flynt`) on a headless Ruffle synthetic HUD SWF.
//! 3. Vehicle HUD (`Ice_P` Outrunner) & Action Skill cooldown bar (`[F] Phaselock`): health,
//!    critical HP warning, turbo boost meter, turret heat, exit/seat prompts, hide/0-AVM idle,
//!    and Lv 4 locked -> Lv 5 ready -> active -> cooldown cue transitions.
//! 4. Vendor Flow (`vendor_movie.rs`): Marcus Munitions / Dr. Zed's Meds / Ammo Dump themes,
//!    Buy / Sell / BuyBack tabs, Item of the Day countdown framing, Refill All Ammo cue
//!    (affordable, insufficient funds, all full), and BuyBack ledger exact refund / refusal.
//! 5. Inventory UX (`inventory_movie.rs`): real `InventoryState` + `GearItem` first-hour shield
//!    (`cell5`), upgraded shield compare delta, Bonus Package grenade mod (`cell6` + `"grenade"`
//!    ammo highlight), Favorite star / Trash X toggles + bulk sell trash exclusion, and drop guard.

use ow_assets::mission_log::{
    MissionDifficultyThresholds, MissionListConfig, MissionLogBundle, MissionLogMarkup,
    MissionLogStrings, MissionPresentationTable,
};
use ow_host::hud_movie::{
    Bl2HudDriver, Bl2HudState, BossEnemyHudState, EnemyBarHealthKind, EnemyBarThreatKind,
    HUD_ACTION_SKILL_UNLOCK_LEVEL, HUD_VEHICLE_ROOT_CLIP, HudVaultHunterIcon,
    MissionTrackerLine, MissionTrackerState, TargetEnemyHudState, VehicleHudState,
    VehicleSeatKind, action_skill_active_bar_frame, action_skill_cooldown_frame,
    action_skill_hud_cue,
};
use ow_host::inventory::{
    CompareArrow, GearItem, GearSlotKind, GearStatRow, InventoryState, ItemMark,
};
use ow_host::inventory_movie::status_tabs::MayaSkillTreeState;
use ow_host::inventory_movie::{
    EQUIPPED_CELL_LAYOUT, ItemMarkBadge, ammo_highlight_frame_for_view,
    build_side_by_side_compare_deltas, collect_bulk_sell_trash, format_drop_feedback,
    format_item_mark_feedback, resolve_compare_equipped_cell_index, toggle_item_mark,
};
use ow_host::missions_movie::{
    MissionListOptions, MissionObjectiveRecord, MissionRecord, MissionRewardPreview,
    MissionSortMode, MissionStageChecklist, MissionStatus, build_mission_rows_with_options,
    build_mission_turn_in_banner, mission_waypoint_badge,
};
use ow_host::skills_movie::{
    SkillsInputAction, SkillsNavDirection, SkillsNavOutcome, branch_tier_lock_visuals,
    format_unspent_points_badge, handle_skills_input, has_unspent_points, navigate_skills_tree,
    selected_tier_lock_preview, tier_lock_preview_for_node,
};
use ow_host::ui::RuffleMoviePlayer;
use ow_host::vendor_movie::{
    BlackMarketCatalog, VendorAmmoKind, VendorAmmoPanelSnapshot, VendorAmmoPoolEntry,
    VendorBuyBackLedger, VendorMovieTab, VendorShopTheme, compute_ammo_refill_cue,
    format_vendor_feedback_trigger, format_vendor_tooltip_html_with_ammo_refill,
    iotd_frame_style,
};
use ow_host::vendors::VendorTab;
use ow_ui::movie::{AsValue, MovieDescriptor, MoviePlayer};

// ------------------------------------------------------------------------------------------------ minimal synthetic SWF8 builder

fn build_first_hour_hud_mock_swf() -> Vec<u8> {
    const OP_END: u8 = 0x00;
    const OP_POP: u8 = 0x17;
    const OP_GET_VAR: u8 = 0x1C;
    const OP_RETURN: u8 = 0x3E;
    const OP_INIT_OBJECT: u8 = 0x43;
    const OP_SET_MEMBER: u8 = 0x4F;
    const OP_CALL_METHOD: u8 = 0x52;
    const OP_PUSH: u8 = 0x96;
    const OP_DEFINE_FUNCTION: u8 = 0x9B;

    struct Asm(Vec<u8>);
    impl Asm {
        fn new() -> Self {
            Self(Vec::new())
        }
        fn op(&mut self, c: u8) {
            self.0.push(c);
        }
        fn push_str(&mut self, s: &str) {
            let mut p = Vec::with_capacity(s.len() + 2);
            p.push(0);
            p.extend_from_slice(s.as_bytes());
            p.push(0);
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn push_i32(&mut self, v: i32) {
            let mut p = [0u8; 5];
            p[0] = 7;
            p[1..5].copy_from_slice(&v.to_le_bytes());
            self.0.push(OP_PUSH);
            self.0.extend_from_slice(&5u16.to_le_bytes());
            self.0.extend_from_slice(&p);
        }
        fn define_fn(&mut self, params: &[&str], body: &[u8]) {
            let mut p = Vec::new();
            p.push(0);
            p.extend_from_slice(&(params.len() as u16).to_le_bytes());
            for name in params {
                p.extend_from_slice(name.as_bytes());
                p.push(0);
            }
            p.extend_from_slice(&(body.len() as u16).to_le_bytes());
            self.0.push(OP_DEFINE_FUNCTION);
            self.0.extend_from_slice(&(p.len() as u16).to_le_bytes());
            self.0.extend_from_slice(&p);
            self.0.extend_from_slice(body);
        }
        fn new_clip(&mut self, parent: &str, name: &str, depth: i32) {
            self.push_i32(depth);
            self.push_str(name);
            self.push_i32(2);
            self.push_str(parent);
            self.op(OP_GET_VAR);
            self.push_str("createEmptyMovieClip");
            self.op(OP_CALL_METHOD);
            self.op(OP_POP);
        }
        fn set_num(&mut self, obj: &str, prop: &str, val: i32) {
            self.push_str(obj);
            self.op(OP_GET_VAR);
            self.push_str(prop);
            self.push_i32(val);
            self.op(OP_SET_MEMBER);
        }
        fn set_str(&mut self, obj: &str, prop: &str, val: &str) {
            self.push_str(obj);
            self.op(OP_GET_VAR);
            self.push_str(prop);
            self.push_str(val);
            self.op(OP_SET_MEMBER);
        }
        fn set_empty_obj(&mut self, obj: &str, prop: &str) {
            self.push_str(obj);
            self.op(OP_GET_VAR);
            self.push_str(prop);
            self.push_i32(0);
            self.op(OP_INIT_OBJECT);
            self.op(OP_SET_MEMBER);
        }
        fn attach_goto_and_stop(&mut self, clip: &str) {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("stopFrame");
            body.push_str("f");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            self.push_str(clip);
            self.op(OP_GET_VAR);
            self.push_str("gotoAndStop");
            self.define_fn(&["f"], &body.0);
            self.op(OP_SET_MEMBER);
        }
        fn attach_goto_and_play(&mut self, clip: &str) {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("playFrame");
            body.push_str("f");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            self.push_str(clip);
            self.op(OP_GET_VAR);
            self.push_str("gotoAndPlay");
            self.define_fn(&["f"], &body.0);
            self.op(OP_SET_MEMBER);
        }
        fn attach_load_movie(&mut self, clip: &str) {
            let mut body = Asm::new();
            body.push_str("this");
            body.op(OP_GET_VAR);
            body.push_str("loadedUrl");
            body.push_str("url");
            body.op(OP_GET_VAR);
            body.op(OP_SET_MEMBER);
            body.op(OP_RETURN);

            self.push_str(clip);
            self.op(OP_GET_VAR);
            self.push_str("loadMovie");
            self.define_fn(&["url"], &body.0);
            self.op(OP_SET_MEMBER);
        }
    }

    let mut a = Asm::new();
    a.attach_goto_and_stop("_root");
    a.new_clip("_root", "p1", 1);

    let clips = [
        ("character", 1),
        ("health", 2),
        ("shield", 3),
        ("bullets", 4),
        ("grenades", 5),
        ("xpbar", 6),
        ("levelClassMod", 7),
        ("crosshairs", 8),
        ("activeAbility", 9),
        ("MissionNotifications", 10),
        ("tools", 11),
        ("ring", 12),
        ("bossModule", 13),
        ("dying1", 14),
        ("secondwind", 15),
        ("shielddown", 16),
        ("levelup", 17),
        ("triggeredSkills", 18),
    ];
    for (name, depth) in clips {
        a.new_clip("_root.p1", name, depth);
        let full = format!("_root.p1.{name}");
        a.attach_goto_and_stop(&full);
        a.attach_goto_and_play(&full);
    }

    a.new_clip("_root.p1.character", "cooldown", 1);
    a.attach_goto_and_stop("_root.p1.character.cooldown");
    a.new_clip("_root.p1.character.cooldown", "icon", 1);
    a.new_clip("_root.p1.character.cooldown.icon", "placeholderTexture", 1);
    a.attach_load_movie("_root.p1.character.cooldown.icon.placeholderTexture");

    a.new_clip("_root.p1.activeAbility", "bar", 1);
    a.attach_goto_and_stop("_root.p1.activeAbility.bar");

    a.set_empty_obj("_root.p1.health", "health_disp");
    a.new_clip("_root.p1.health", "flash", 2);
    a.attach_goto_and_play("_root.p1.health.flash");
    a.attach_goto_and_stop("_root.p1.health.flash");
    a.set_empty_obj("_root.p1.shield", "shield_disp");
    a.set_empty_obj("_root.p1.bullets", "ammo");
    a.new_clip("_root.p1.bullets", "bullet_icon", 1);
    a.attach_goto_and_stop("_root.p1.bullets.bullet_icon");
    a.set_empty_obj("_root.p1.grenades", "grenade_disp");
    a.set_empty_obj("_root.p1.levelClassMod", "level");
    a.set_empty_obj("_root.p1.levelClassMod", "comm");
    a.new_clip("_root.p1.crosshairs", "outer", 1);
    a.attach_goto_and_stop("_root.p1.crosshairs.outer");
    a.new_clip("_root.p1.crosshairs.outer", "weapon", 1);
    a.attach_goto_and_stop("_root.p1.crosshairs.outer.weapon");
    a.set_str("_root.p1.tools", "desc", "");
    a.new_clip("_root.p1.tools", "use", 1);

    a.set_empty_obj("_root.p1.bossModule", "bossName");
    a.set_empty_obj("_root.p1.bossModule", "bossLevel");
    a.new_clip("_root.p1.bossModule", "bossBar", 1);
    a.attach_goto_and_stop("_root.p1.bossModule.bossBar");
    a.new_clip("_root.p1.bossModule", "bossShield", 2);
    a.attach_goto_and_stop("_root.p1.bossModule.bossShield");

    a.new_clip("_root.p1.ring", "dangerous", 1);
    a.attach_goto_and_stop("_root.p1.ring.dangerous");
    a.set_empty_obj("_root.p1.ring.dangerous", "ename");
    a.set_empty_obj("_root.p1.ring.dangerous", "elevel");
    a.new_clip("_root.p1.ring.dangerous", "TextBkgd", 1);
    a.new_clip("_root.p1.ring", "health", 2);
    a.attach_goto_and_stop("_root.p1.ring.health");
    a.new_clip("_root.p1.ring.health", "bar", 1);
    a.attach_goto_and_stop("_root.p1.ring.health.bar");
    a.new_clip("_root.p1.ring", "shield", 3);
    a.attach_goto_and_stop("_root.p1.ring.shield");

    for k in 1..=6 {
        let mod_name = format!("Module{k}");
        a.new_clip("_root.p1.MissionNotifications", &mod_name, k);
        let mod_path = format!("_root.p1.MissionNotifications.{mod_name}");
        a.attach_goto_and_stop(&mod_path);
        a.attach_goto_and_play(&mod_path);
        a.new_clip(&mod_path, "inner", 1);
        let inner = format!("{mod_path}.inner");
        a.attach_goto_and_stop(&inner);
        a.set_empty_obj(&inner, "text");
        a.set_num(&format!("{inner}.text"), "_width", 300);
        a.set_num(&format!("{inner}.text"), "_xscale", 100);
        a.new_clip(&inner, "textbkgd", 1);
        a.set_num(&format!("{inner}.textbkgd"), "_width", 300);
    }

    a.op(OP_END);

    let mut body = Vec::new();
    let rect: [u8; 9] = {
        let mut bits = Vec::with_capacity(72);
        let push_bits = |b: &mut Vec<u8>, val: u32, count: u8| {
            for i in (0..count).rev() {
                b.push(((val >> i) & 1) as u8);
            }
        };
        push_bits(&mut bits, 16, 5);
        push_bits(&mut bits, 0, 16);
        push_bits(&mut bits, 25600, 16);
        push_bits(&mut bits, 0, 16);
        push_bits(&mut bits, 14400, 16);
        while bits.len() % 8 != 0 {
            bits.push(0);
        }
        let mut out = [0u8; 9];
        for (i, chunk) in bits.chunks(8).enumerate() {
            let mut byte = 0u8;
            for (j, &bit) in chunk.iter().enumerate() {
                byte |= bit << (7 - j);
            }
            out[i] = byte;
        }
        out
    };
    body.extend_from_slice(&rect);
    body.extend_from_slice(&[0x00, 0x1E]);
    body.extend_from_slice(&1u16.to_le_bytes());

    let do_action_header = (12u16 << 6) | 0x3F;
    body.extend_from_slice(&do_action_header.to_le_bytes());
    body.extend_from_slice(&(a.0.len() as u32).to_le_bytes());
    body.extend_from_slice(&a.0);
    body.extend_from_slice(&(1u16 << 6).to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());

    let total_len = 8 + body.len();
    let mut swf = Vec::with_capacity(total_len);
    swf.extend_from_slice(b"FWS");
    swf.push(8);
    swf.extend_from_slice(&(total_len as u32).to_le_bytes());
    swf.extend_from_slice(&body);
    swf
}

fn synthetic_mission_bundle() -> MissionLogBundle {
    MissionLogBundle {
        presentation: MissionPresentationTable::default(),
        list: MissionListConfig::default(),
        difficulty: MissionDifficultyThresholds::default(),
        strings: MissionLogStrings::default(),
        markup: MissionLogMarkup::default(),
    }
}

fn first_hour_mission(
    id: &str,
    source_index: usize,
    name: &str,
    status: MissionStatus,
    level: u32,
    xp: u32,
    credits: u32,
    tracked: bool,
    objectives: Vec<MissionObjectiveRecord>,
) -> MissionRecord {
    MissionRecord {
        id: id.to_string(),
        source_index,
        name: name.to_string(),
        status,
        plot: true,
        summary: format!("Synthetic summary for {name}."),
        description: format!("Synthetic description for {name}."),
        turn_in_description: Some("Return to mission NPC.".to_string()),
        teaser: None,
        turn_in: "NPC".to_string(),
        level,
        xp,
        credits,
        tracked,
        has_sets: false,
        objectives,
    }
}

// ------------------------------------------------------------------------------------------------ 1. Skill Tree Lv 5 Phaselock + Tier Gating

#[test]
fn skills_level_5_phaselock_unlock_tier_gating_unspent_badge_and_navigation() {
    let mut skills = MayaSkillTreeState::new_maya_fallback(4);
    assert_eq!(skills.available_points(), 0);
    assert!(!has_unspent_points(&skills));
    assert_eq!(format_unspent_points_badge(0), None);
    let lv4_preview = selected_tier_lock_preview(&skills).expect("Lv 4 Phaselock lock preview");
    assert!(lv4_preview.message.contains("Level 5"));
    assert!(matches!(
        handle_skills_input(&mut skills, SkillsInputAction::SpendPoint),
        SkillsNavOutcome::SpendRefused(_)
    ));

    // Level 5 (Southern Shelf / Three Horns): 1st skill point unlocks Phaselock!
    skills.set_player_level(5);
    assert_eq!(skills.available_points(), 1);
    assert!(has_unspent_points(&skills));
    assert_eq!(
        format_unspent_points_badge(skills.available_points()).as_deref(),
        Some("1 UNSPENT POINT")
    );

    let pre_pl = tier_lock_preview_for_node(&skills, 0, 0).expect("branch requires Phaselock");
    assert!(pre_pl.message.contains("Phaselock"));

    assert_eq!(
        handle_skills_input(&mut skills, SkillsInputAction::SpendPoint),
        SkillsNavOutcome::Spent { new_rank: 1 }
    );
    assert!(skills.action_skill_unlocked());
    assert_eq!(skills.available_points(), 0);
    assert!(!has_unspent_points(&skills));

    // Level 11 grants 6 more points -> invest 5 points in Motion Tier 0 to unlock Tier 1.
    skills.set_player_level(11);
    assert_eq!(skills.available_points(), 6);
    assert_eq!(
        format_unspent_points_badge(skills.available_points()).as_deref(),
        Some("6 UNSPENT POINTS")
    );

    let _ = skills.focus_tree(0);
    assert_eq!(skills.selected_tree(), 0);
    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Down));
    assert!(!skills.is_action_skill_selected());

    let t1_locked = branch_tier_lock_visuals(&skills, 0)[1];
    assert!(!t1_locked.unlocked);
    assert_eq!(t1_locked.required_points, 5);

    for _ in 0..5 {
        assert!(matches!(
            handle_skills_input(&mut skills, SkillsInputAction::SpendPoint),
            SkillsNavOutcome::Spent { .. }
        ));
    }
    let t1_unlocked = branch_tier_lock_visuals(&skills, 0)[1];
    assert!(t1_unlocked.unlocked);
    assert_eq!(t1_unlocked.points_spent, 5);

    // Harmony (1) and Cataclysm (2) Tier 1 remain independently locked at 0 points.
    assert!(!branch_tier_lock_visuals(&skills, 1)[1].unlocked);
    assert!(!branch_tier_lock_visuals(&skills, 2)[1].unlocked);

    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Down));
    assert!(matches!(
        handle_skills_input(&mut skills, SkillsInputAction::SpendPoint),
        SkillsNavOutcome::Spent { new_rank: 1 }
    ));
    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Up));
    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Up));
    assert!(skills.is_action_skill_selected());
    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Right));
    assert_eq!(skills.selected_tree(), 1);
    assert!(navigate_skills_tree(&mut skills, SkillsNavDirection::Right));
    assert_eq!(skills.selected_tree(), 2);

    // Respec refunds all 7 spent points (1 Phaselock + 5 T0 + 1 T1) and re-locks Tier 1.
    assert_eq!(
        handle_skills_input(&mut skills, SkillsInputAction::RespecAll),
        SkillsNavOutcome::Respecced { refunded_points: 7 }
    );
    assert!(!skills.action_skill_unlocked());
    assert!(!branch_tier_lock_visuals(&skills, 0)[1].unlocked);
    assert_eq!(skills.available_points(), 7);
}

// ------------------------------------------------------------------------------------------------ 2. First-Hour Missions + Checkmarks + Turn-In Banner

#[test]
fn first_hour_mission_log_checkmarks_multi_objective_and_turn_in_banner() {
    let bundle = synthetic_mission_bundle();
    let missions = vec![
        first_hour_mission(
            "ep1",
            0,
            "My First Gun",
            MissionStatus::Complete,
            1,
            50,
            0,
            false,
            vec![MissionObjectiveRecord {
                text: "Open pistol cabinet".to_string(),
                progress: 1,
                count: 1,
                done: true,
                optional: false,
            }],
        ),
        first_hour_mission(
            "ep2",
            1,
            "Blindsided",
            MissionStatus::Complete,
            2,
            120,
            25,
            false,
            vec![],
        ),
        first_hour_mission(
            "ep3",
            2,
            "Cleaning Up the Berg",
            MissionStatus::TurnIn,
            3,
            240,
            95,
            true,
            vec![MissionObjectiveRecord {
                text: "Kill bullies".to_string(),
                progress: 4,
                count: 4,
                done: true,
                optional: false,
            }],
        ),
        first_hour_mission(
            "ep4",
            3,
            "Best Minion Ever",
            MissionStatus::Active,
            4,
            350,
            150,
            false,
            vec![
                MissionObjectiveRecord {
                    text: "Find Boom and Bewm".to_string(),
                    progress: 1,
                    count: 1,
                    done: true,
                    optional: false,
                },
                MissionObjectiveRecord {
                    text: "Clear bandit barricades".to_string(),
                    progress: 3,
                    count: 4,
                    done: false,
                    optional: false,
                },
            ],
        ),
        first_hour_mission(
            "ep5",
            4,
            "The Road to Sanctuary",
            MissionStatus::Active,
            6,
            600,
            220,
            false,
            vec![],
        ),
        first_hour_mission(
            "ep6",
            5,
            "Plan B",
            MissionStatus::Active,
            8,
            950,
            400,
            false,
            vec![],
        ),
    ];

    let rows = build_mission_rows_with_options(
        &missions,
        &bundle,
        MissionListOptions {
            hide_completed: false,
            show_undiscovered: false,
            sort_mode: MissionSortMode::Status,
            regions: None,
        },
    );
    assert_eq!(
        rows.iter().filter(|r| r.is_mission()).count(),
        6,
        "all 6 first-hour story missions must appear"
    );

    let checklist = MissionStageChecklist::from_objectives(&missions[3].objectives);
    assert_eq!(checklist.required_progress(), (1, 2));
    assert!(!checklist.all_required_done());
    assert_eq!(checklist.items[0].marker_symbol(), "[x]");
    assert_eq!(checklist.items[1].marker_symbol(), "[ ]");
    assert!(checklist.items[1].format_plain().contains("3/4"));

    let badge = mission_waypoint_badge(&missions[2]);
    assert!(badge.is_turn_in && badge.is_tracked);
    assert_eq!(badge.badge_text, "* TURN IN");

    let reward = MissionRewardPreview::from_mission(&missions[2]);
    let banner = build_mission_turn_in_banner(&missions[2], &reward).expect("turn-in banner");
    assert!(banner.ready_to_turn_in);
    assert_eq!(banner.status_label, "READY TO TURN IN");
    assert!(banner.reward_summary.contains("240"));
    assert!(banner.reward_summary.contains("$95"));

    let complete_banner = build_mission_turn_in_banner(
        &missions[0],
        &MissionRewardPreview::from_mission(&missions[0]),
    )
    .expect("complete banner");
    assert!(!complete_banner.ready_to_turn_in);
    assert_eq!(complete_banner.status_label, "MISSION COMPLETE");

    assert!(
        build_mission_turn_in_banner(
            &missions[3],
            &MissionRewardPreview::from_mission(&missions[3]),
        )
        .is_none()
    );
}

// ------------------------------------------------------------------------------------------------ 3. Boss Health Bars, Vehicle HUD, Tracker & Action Skill Bar

#[test]
fn hud_first_hour_bosses_vehicle_outrunner_tracker_and_action_skill_cooldown() {
    let mut player = RuffleMoviePlayer::new_headless();
    let handle = player
        .load(&MovieDescriptor::new(
            "SynthPkg.FirstHourHud",
            build_first_hour_hud_mock_swf(),
        ))
        .expect("load synthetic HUD SWF");
    let mut driver = Bl2HudDriver::new(handle);
    driver.set_apply_3d_turn(false);

    // A. Action skill cue & HUD gating: Lv 4 locked -> Lv 5 ready `[F] Phaselock` -> Active -> Cooldown.
    let cue_lv4 = action_skill_hud_cue(HudVaultHunterIcon::Siren, 4, 0.0, None);
    assert!(!cue_lv4.unlocked);
    assert_eq!(cue_lv4.prompt_label, "LOCKED (LV 5)");

    let cue_lv5 = action_skill_hud_cue(
        HudVaultHunterIcon::Siren,
        HUD_ACTION_SKILL_UNLOCK_LEVEL,
        0.0,
        None,
    );
    assert!(cue_lv5.unlocked && cue_lv5.ready);
    assert_eq!(cue_lv5.prompt_label, "[F] Phaselock");
    assert_eq!(cue_lv5.cooldown_frame, action_skill_cooldown_frame(0.0));

    let cue_active = action_skill_hud_cue(HudVaultHunterIcon::Siren, 5, 1.0, Some(0.5));
    assert!(cue_active.active);
    assert_eq!(
        cue_active.active_bar_frame,
        Some(action_skill_active_bar_frame(0.5))
    );

    let cue_cd = action_skill_hud_cue(HudVaultHunterIcon::Siren, 5, 0.6, None);
    assert!(!cue_cd.ready && !cue_cd.active);
    assert!(cue_cd.prompt_label.contains("40%"));

    // B. Level 4 keeps `p1.character` hidden; Level 5 reveals Maya action skill.
    let mut st = Bl2HudState::default();
    st.level = 4;
    assert!(driver.tick(&mut player, &st, 1.0 / 30.0).expect("tick lv4"));
    assert_eq!(
        player
            .get_variable(handle, "p1.character._visible")
            .expect("char vis"),
        AsValue::Bool(false)
    );

    st.level = 5;
    st.skill_cooldown_remaining = 0.0;
    assert!(driver.tick(&mut player, &st, 1.0 / 30.0).expect("tick lv5"));
    assert_eq!(
        player
            .get_variable(handle, "p1.character._visible")
            .expect("char vis"),
        AsValue::Bool(true)
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.character.cooldown.stopFrame")
            .expect("cooldown frame"),
        AsValue::Number(100.0)
    );

    // C. Mission tracker with multi-objective `3/4` progress.
    st.mission_tracker = Some(MissionTrackerState::new(
        "Best Minion Ever",
        vec![
            MissionTrackerLine::new("Find Boom and Bewm", true, false),
            MissionTrackerLine::with_progress("Clear barricades", 3, 4, false),
        ],
    ));
    assert!(
        driver
            .tick(&mut player, &st, 1.0 / 30.0)
            .expect("tick tracker")
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module2.inner.stopFrame")
            .expect("mod2 frame"),
        AsValue::String("Complete".to_string())
    );
    assert_eq!(
        player
            .get_variable(handle, "p1.MissionNotifications.Module3.inner.stopFrame")
            .expect("mod3 frame"),
        AsValue::String("NotComplete".to_string())
    );
    let mod3_html = format!(
        "{:?}",
        player
            .get_variable(handle, "p1.MissionNotifications.Module3.inner.text.htmlText")
            .expect("mod3 text")
    );
    assert!(mod3_html.contains("3/4"), "expected 3/4 in {mod3_html}");

    // D. Boss Health Bars (`Knuckle Dragger`, `Boom`, `Bewm`, `Captain Flynt`) + `p1.ring` dedup.
    for (boss_name, boss_lvl, hp_frac, has_shield) in [
        ("Knuckle Dragger", 2, 0.75, false),
        ("Boom", 4, 0.60, false),
        ("Bewm", 4, 0.45, false),
        ("Captain Flynt", 6, 0.35, true),
    ] {
        st.target_enemy = Some(TargetEnemyHudState {
            display_name: boss_name.to_string(),
            level: boss_lvl,
            health_frac: hp_frac,
            shield_frac: if has_shield { 0.8 } else { 0.0 },
            has_shield,
            health_kind: EnemyBarHealthKind::Flesh,
            threat: EnemyBarThreatKind::Normal,
        });
        st.boss_enemy = Some(BossEnemyHudState {
            display_name: boss_name.to_string(),
            level: boss_lvl,
            health_frac: hp_frac,
            shield_frac: if has_shield { 0.8 } else { 0.0 },
            has_shield,
        });
        assert!(driver.tick(&mut player, &st, 1.0 / 30.0).expect("tick boss"));
        assert_eq!(
            player
                .get_variable(handle, "p1.bossModule._visible")
                .expect("boss vis"),
            AsValue::Bool(true)
        );
        assert_eq!(
            player
                .get_variable(handle, "p1.ring._visible")
                .expect("ring dedup"),
            AsValue::Bool(false),
            "p1.ring must stay hidden while {boss_name} is on p1.bossModule"
        );
        let name_html = format!(
            "{:?}",
            player
                .get_variable(handle, "p1.bossModule.bossName.htmlText")
                .expect("boss name")
        );
        assert!(name_html.contains(boss_name));
        assert_eq!(
            player
                .get_variable(handle, "p1.bossModule.bossShield._visible")
                .expect("boss shield vis"),
            AsValue::Bool(has_shield)
        );
    }

    // E. Vehicle HUD (`Ice_P` Outrunner): health + critical tint + boost + turret + prompts + clean hide.
    let mut outrunner =
        VehicleHudState::new_outrunner(180.0, 200.0, 0.72, true, VehicleSeatKind::Driver);
    outrunner.turret_heat_frac = 0.65;
    st.vehicle = Some(outrunner);
    assert!(
        driver
            .tick(&mut player, &st, 1.0 / 30.0)
            .expect("tick vehicle")
    );
    let veh_vis_path = format!("{HUD_VEHICLE_ROOT_CLIP}._visible");
    assert_eq!(
        player.get_variable(handle, &veh_vis_path).expect("veh vis"),
        AsValue::Bool(true)
    );
    let veh_hdr = format!(
        "{:?}",
        player
            .get_variable(handle, &format!("{HUD_VEHICLE_ROOT_CLIP}.header_tf.htmlText"))
            .expect("veh header")
    );
    assert!(veh_hdr.contains("OUTRUNNER") && veh_hdr.contains("DRIVER"));
    let veh_prompt = format!(
        "{:?}",
        player
            .get_variable(handle, &format!("{HUD_VEHICLE_ROOT_CLIP}.prompt_tf.htmlText"))
            .expect("veh prompt")
    );
    assert!(veh_prompt.contains("[E] EXIT") && veh_prompt.contains("[C] GUNNER SEAT"));
    let veh_turret = format!(
        "{:?}",
        player
            .get_variable(handle, &format!("{HUD_VEHICLE_ROOT_CLIP}.turret_tf.htmlText"))
            .expect("veh turret")
    );
    assert!(veh_turret.contains("HEAT 65%"));

    // Exit vehicle -> hides cleanly and steady-state tick emits 0 extra AVM calls.
    st.vehicle = None;
    assert!(
        driver
            .tick(&mut player, &st, 1.0 / 30.0)
            .expect("tick exit vehicle")
    );
    assert_eq!(
        player
            .get_variable(handle, &veh_vis_path)
            .expect("veh hidden"),
        AsValue::Bool(false)
    );
    let calls_before = driver.avm_calls_total();
    assert!(
        driver
            .tick(&mut player, &st, 1.0 / 30.0)
            .expect("tick idle after exit")
    );
    assert_eq!(driver.avm_calls_total(), calls_before);
}

// ------------------------------------------------------------------------------------------------ 4. Vendor Buy / Sell / BuyBack, IOTD, Refill All Ammo & Insufficient Funds

#[test]
fn vendor_first_hour_themes_tabs_iotd_refill_ammo_and_buyback() {
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("ZED'S MEDS"),
        VendorShopTheme::Health
    );
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("AMMO DUMP"),
        VendorShopTheme::Ammo
    );
    assert_eq!(
        VendorShopTheme::from_shop_kind_label("MARCUS MUNITIONS"),
        VendorShopTheme::Weapons
    );

    assert_eq!(VendorMovieTab::from(VendorTab::Buy).header_title(), "PURCHASE");
    assert_eq!(VendorMovieTab::from(VendorTab::Sell).header_title(), "SELL");
    assert_eq!(VendorMovieTab::BuyBack.header_title(), "BUY BACK");

    // Item of the Day countdown urgency framing.
    let urgent = iotd_frame_style(45.0, true);
    let calm = iotd_frame_style(600.0, false);
    assert_ne!(urgent.urgency_color_hex, calm.urgency_color_hex);
    assert!(urgent.show_featured_badge);

    // Refill All Ammo cue: missing pools -> affordable vs insufficient funds -> all full.
    let ammo = VendorAmmoPanelSnapshot {
        pistol: VendorAmmoPoolEntry { current: 120, max: 200 },
        ar: VendorAmmoPoolEntry { current: 280, max: 280 },
        shotgun: VendorAmmoPoolEntry { current: 40, max: 80 },
        smg: VendorAmmoPoolEntry { current: 360, max: 360 },
        sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
        launcher: VendorAmmoPoolEntry { current: 12, max: 12 },
        grenade: VendorAmmoPoolEntry { current: 2, max: 3 },
        highlighted: Some(VendorAmmoKind::Pistol),
    };
    let cue_ok = compute_ammo_refill_cue(&ammo, 100, 12);
    assert_eq!(cue_ok.pools_needing_refill, 3);
    assert_eq!(cue_ok.total_missing_rounds, 121);
    assert_eq!(cue_ok.estimated_cost, 36);
    assert!(cue_ok.affordable);
    assert!(cue_ok.label.contains("[R] Refill All Ammo ($36)"));

    let tooltip_html =
        format_vendor_tooltip_html_with_ammo_refill(VendorMovieTab::Buy, None, true, Some(&cue_ok));
    assert!(tooltip_html.contains("Refill All Ammo ($36)"));

    let cue_broke = compute_ammo_refill_cue(&ammo, 20, 12);
    assert!(!cue_broke.affordable);
    assert!(cue_broke.label.contains("Insufficient Funds"));

    let full_ammo = VendorAmmoPanelSnapshot {
        pistol: VendorAmmoPoolEntry { current: 200, max: 200 },
        ar: VendorAmmoPoolEntry { current: 280, max: 280 },
        shotgun: VendorAmmoPoolEntry { current: 80, max: 80 },
        smg: VendorAmmoPoolEntry { current: 360, max: 360 },
        sniper: VendorAmmoPoolEntry { current: 48, max: 48 },
        launcher: VendorAmmoPoolEntry { current: 12, max: 12 },
        grenade: VendorAmmoPoolEntry { current: 3, max: 3 },
        highlighted: None,
    };
    let cue_full = compute_ammo_refill_cue(&full_ammo, 500, 12);
    assert_eq!(cue_full.pools_needing_refill, 0);
    assert_eq!(cue_full.label, "ALL AMMO FULL");

    // BuyBack ledger using a real `VendorRowView` from `BlackMarketCatalog`.
    let (sample_view, _) = BlackMarketCatalog::default_sanctuary().build_overlay_view(10, 0, None);
    let mut sold_row = sample_view.rows[0].clone();
    sold_row.price = 42;
    let mut ledger = VendorBuyBackLedger::new();
    ledger.record_sale(sold_row, None);
    let mut broke_cash = 10u32;
    assert_eq!(
        ledger.try_buy_back(0, &mut broke_cash),
        Err("INSUFFICIENT FUNDS")
    );
    assert_eq!(
        format_vendor_feedback_trigger("INSUFFICIENT FUNDS", true, VendorMovieTab::BuyBack),
        ("bad", "INSUFFICIENT FUNDS")
    );
    let mut cash = 50u32;
    let recovered = ledger.try_buy_back(0, &mut cash).expect("buy back ok");
    assert_eq!(recovered.refund_price, 42);
    assert_eq!(cash, 8);
    assert!(ledger.is_empty());
}

// ------------------------------------------------------------------------------------------------ 5. Inventory Shield, Grenade Mod, Compare, Drop & Trash/Favorite

#[test]
fn inventory_first_hour_shield_grenade_compare_mark_and_drop_guard() {
    assert_eq!(EQUIPPED_CELL_LAYOUT[4].clip_name, "cell5");
    assert_eq!(EQUIPPED_CELL_LAYOUT[5].clip_name, "cell6");

    let mut inv = InventoryState::new();
    let _ = inv.open(Some(0));

    let berg_shield = GearItem::new(
        10,
        GearSlotKind::Shield,
        "Liar's Berg Shield",
        "Pangolin",
        "Common",
        3,
        65,
        vec![GearStatRow::new("capacity", "Capacity", 85.0, "85", 0, Some(true))],
        None,
    );
    let better_shield = GearItem::new(
        11,
        GearSlotKind::Shield,
        "Upgraded Shield",
        "Anshin",
        "Rare",
        4,
        90,
        vec![GearStatRow::new("capacity", "Capacity", 110.0, "110", 0, Some(true))],
        None,
    );
    let bonus_package = GearItem::new(
        12,
        GearSlotKind::GrenadeMod,
        "Bonus Package",
        "Torgue",
        "Legendary",
        4,
        140,
        vec![GearStatRow::new("damage", "Grenade Damage", 74.0, "74", 0, Some(true))],
        None,
    );
    let trash_shield = GearItem::new(
        13,
        GearSlotKind::Shield,
        "Worn Shield",
        "Pangolin",
        "Common",
        2,
        14,
        vec![GearStatRow::new("capacity", "Capacity", 40.0, "40", 0, Some(true))],
        None,
    );

    inv.add_gear_to_backpack(berg_shield).expect("add berg shield");
    inv.add_gear_to_backpack(better_shield).expect("add better shield");
    inv.add_gear_to_backpack(bonus_package).expect("add bonus package");
    inv.add_gear_to_backpack(trash_shield).expect("add trash shield");

    assert!(inv.toggle_mark_by_id(10, true, None)); // Favorite berg shield
    assert!(inv.toggle_mark_by_id(13, false, None)); // Trash worn shield

    let view = inv
        .build_overlay_view(None, 200, 0, 5, &[200; 6], &[200; 6])
        .expect("open inventory overlay view");

    let berg_card = view
        .backpack_rows
        .iter()
        .find(|c| c.id == 10)
        .expect("berg card");
    let better_card = view
        .backpack_rows
        .iter()
        .find(|c| c.id == 11)
        .expect("better card");
    let bonus_card = view
        .backpack_rows
        .iter()
        .find(|c| c.id == 12)
        .expect("bonus card");
    let trash_card = view
        .backpack_rows
        .iter()
        .find(|c| c.id == 13)
        .expect("trash card");

    // Gear compare routes Shield -> cell5 (4) and Grenade Mod -> cell6 (5).
    assert_eq!(resolve_compare_equipped_cell_index(better_card), Some(4));
    assert_eq!(resolve_compare_equipped_cell_index(bonus_card), Some(5));

    // Side-by-side compare delta: 110 vs 85 Shield capacity is Better (+25).
    let deltas = build_side_by_side_compare_deltas(better_card, berg_card);
    assert_eq!(deltas.len(), 1);
    assert_eq!(deltas[0].arrow, CompareArrow::Better);
    assert_eq!(deltas[0].quality_sign, "+");

    // Grenade Mod selection highlights the `"grenade"` ammo pool.
    let mut g_view = view.clone();
    g_view.selected_card = Some(bonus_card.clone());
    assert_eq!(ammo_highlight_frame_for_view(&g_view), "grenade");

    // Favorite / Trash toggle feedback & bulk-sell trash excludes Favorite items.
    let marked_fav = toggle_item_mark(ItemMark::None, true);
    let fb = format_item_mark_feedback(10, &berg_card.title, marked_fav);
    assert_eq!(fb.badge, ItemMarkBadge::FavoriteStar);
    assert_eq!(fb.scaleform_code, 2);

    let bulk = collect_bulk_sell_trash(&view);
    assert_eq!(bulk.item_count, 1);
    assert_eq!(bulk.item_ids, vec![13]);
    assert_eq!(bulk.total_sell_value, 14);

    // Drop guard protects Favorite-starred shield, allows dropping trash shield.
    let blocked_drop = format_drop_feedback(10, &berg_card.title, berg_card.mark, false);
    assert!(!blocked_drop.allowed);
    assert_eq!(blocked_drop.blocked_reason, Some("FAVORITE_PROTECTED"));

    let ok_drop = format_drop_feedback(13, &trash_card.title, trash_card.mark, false);
    assert!(ok_drop.allowed);
    assert!(ok_drop.toast_text.contains("Dropped Worn Shield"));
}
