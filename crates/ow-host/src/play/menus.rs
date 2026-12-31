//! Front-end menu, save/load, pause, fast-travel, vendor, and status-menu sync for [`PlayWorld`].
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;
use ow_core::num::pow_f64;
use ow_save::model::{
    BADASS_STAT_COUNT, HostStoredItem, MAX_BANK_ITEMS, MAX_CARD_TEXT_LINES, MAX_CHALLENGE_ID_LEN,
    MAX_CHALLENGE_TIER, MAX_GEAR, MAX_GEAR_STATS, MAX_MARKUP_LEN, MAX_PARTS_PER_ITEM,
    MAX_SAVED_CHALLENGES, MAX_STASH_ITEMS, MAX_STR_LEN, MAX_VECTOR_OVERRIDES, MAX_WEAPONS,
    SaveGearDetail, SaveGearRecord, SaveGearSlotKind, SaveGearStatRow, SaveItemMark,
    SaveWeaponDetail, SaveWeaponRecord, SavedChallengeProgress,
};

use crate::char_select_movie::{
    CharacterSelectEntry, CharacterSelectState, CustomizationOption, QuickChangeApplyResult,
    QuickChangeSession, SkillRespecOutcome,
};
use crate::challenges_movie::{ChallengeTracker, TrackedChallenge};
use crate::inventory::{BackpackItem, BankVault, ItemMark, SecretStash};
use crate::loadout::GestaltParts;
use crate::play::ui_layer::{
    BackgroundMenuExtractConfig, BackgroundMenuKind, BackgroundMenuPollReport,
    QuickChangeMenuAction, QuickChangeMenuOutcome, QuickChangeMenuView, QuickChangeOptionView,
    QuickChangeRespecDenyReason, resolve_quick_change_station_name,
};
use crate::skills_movie::compute_respec_refund;
use crate::vendor_movie::BlackMarketSduRow;
use crate::weapon_firing_data::SplashSpec;

/// Canonical Black Market SDU category for each of the 6 gun ammo pool slots in `AMMO_POOL_KEYS`
/// order (`[Pistol, SMG, AssaultRifle, Shotgun, SniperRifle, Launcher]`; `UNVERIFIED`).
const AMMO_SDU_KINDS: [BlackMarketSduKind; 6] = [
    BlackMarketSduKind::Pistol,
    BlackMarketSduKind::Smg,
    BlackMarketSduKind::AssaultRifle,
    BlackMarketSduKind::Shotgun,
    BlackMarketSduKind::Sniper,
    BlackMarketSduKind::RocketLauncher,
];

fn truncate_save_str(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

const fn item_mark_to_save(mark: ItemMark) -> SaveItemMark {
    match mark {
        ItemMark::None => SaveItemMark::None,
        ItemMark::Favorite => SaveItemMark::Favorite,
        ItemMark::Junk => SaveItemMark::Junk,
    }
}

const fn save_mark_to_item(mark: SaveItemMark) -> ItemMark {
    match mark {
        SaveItemMark::None => ItemMark::None,
        SaveItemMark::Favorite => ItemMark::Favorite,
        SaveItemMark::Junk => ItemMark::Junk,
    }
}

const fn gear_slot_to_save(kind: GearSlotKind) -> SaveGearSlotKind {
    match kind {
        GearSlotKind::Shield => SaveGearSlotKind::Shield,
        GearSlotKind::GrenadeMod => SaveGearSlotKind::GrenadeMod,
        GearSlotKind::ClassMod => SaveGearSlotKind::ClassMod,
        GearSlotKind::Relic => SaveGearSlotKind::Relic,
    }
}

const fn save_gear_slot_to_host(kind: SaveGearSlotKind) -> GearSlotKind {
    match kind {
        SaveGearSlotKind::Shield => GearSlotKind::Shield,
        SaveGearSlotKind::GrenadeMod => GearSlotKind::GrenadeMod,
        SaveGearSlotKind::ClassMod => GearSlotKind::ClassMod,
        SaveGearSlotKind::Relic => GearSlotKind::Relic,
    }
}

const fn weapon_family_to_u8(family: WeaponFamily) -> u8 {
    match family {
        WeaponFamily::Pistol => 0,
        WeaponFamily::Smg => 1,
        WeaponFamily::AssaultRifle => 2,
        WeaponFamily::Shotgun => 3,
        WeaponFamily::SniperRifle => 4,
        WeaponFamily::Launcher => 5,
    }
}

fn weapon_family_from_save(raw: u8, def_path: &str, bal_path: &str) -> WeaponFamily {
    match raw {
        0 => WeaponFamily::Pistol,
        1 => WeaponFamily::Smg,
        2 => WeaponFamily::AssaultRifle,
        3 => WeaponFamily::Shotgun,
        4 => WeaponFamily::SniperRifle,
        5 => WeaponFamily::Launcher,
        _ => WeaponFamily::try_infer_from_path(def_path)
            .or_else(|| WeaponFamily::try_infer_from_path(bal_path))
            .unwrap_or(WeaponFamily::Pistol),
    }
}

const fn weapon_fire_kind_to_u8(kind: WeaponFireKind) -> u8 {
    match kind {
        WeaponFireKind::InstantHit => 0,
        WeaponFireKind::LightBullet => 1,
        WeaponFireKind::RocketProjectile => 2,
        WeaponFireKind::Beam => 3,
    }
}

const fn weapon_fire_kind_from_u8(raw: u8) -> WeaponFireKind {
    match raw {
        1 => WeaponFireKind::LightBullet,
        2 => WeaponFireKind::RocketProjectile,
        3 => WeaponFireKind::Beam,
        _ => WeaponFireKind::InstantHit,
    }
}

fn finite_f64_or(v: f64, fallback: f64) -> f64 {
    if v.is_finite() { v } else { fallback }
}

fn finite_f32_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

fn is_grenade_pool_key(key: &str) -> bool {
    let norm = key.trim().to_ascii_lowercase();
    norm == "grenade"
        || norm == "grenades"
        || norm == "ammo_grenade"
        || norm == "ammo_grenades"
        || norm.contains("grenade")
}

fn resolve_weapon_ammo_pool(key: &str) -> Option<(usize, WeaponFamily, BlackMarketSduKind)> {
    if let Some((idx, fam)) = ammo_pool_key_index(key) {
        return Some((idx, fam, AMMO_SDU_KINDS[idx]));
    }
    let norm = key.trim().to_ascii_lowercase();
    let idx = if norm == "ammo_pistol" || norm.contains("pistol") {
        0
    } else if norm == "ammo_smg" || norm.contains("smg") {
        1
    } else if norm == "ammo_assaultrifle"
        || norm == "ammo_assault_rifle"
        || norm.contains("assault")
        || norm.contains("combat_rifle")
    {
        2
    } else if norm == "ammo_shotgun" || norm.contains("shotgun") {
        3
    } else if norm == "ammo_sniper"
        || norm == "ammo_sniperrifle"
        || norm == "ammo_sniper_rifle"
        || norm.contains("sniper")
    {
        4
    } else if norm == "ammo_launcher"
        || norm == "ammo_rocket"
        || norm.contains("rocket")
        || norm.contains("launcher")
    {
        5
    } else {
        return None;
    };
    Some((idx, WeaponFamily::ALL[idx], AMMO_SDU_KINDS[idx]))
}

/// Converts a live [`LoadoutSlot`] into a validated [`SaveWeaponRecord`] with full `OWHD` stats,
/// magazine count, card/elemental metadata, and 3D Gestalt recipe (lane WA-10; **UNVERIFIED** host
/// stand-in).
fn loadout_slot_to_save_weapon(
    slot: &LoadoutSlot,
    equipped_slot: Option<u8>,
    mark: ItemMark,
    live_in_clip: Option<i32>,
) -> SaveWeaponRecord {
    let fp = &slot.stats.firing_profile;
    let in_clip = live_in_clip.or_else(|| slot.gun.ammo().map(|a| a.in_clip));
    let mut detail = SaveWeaponDetail::default();
    detail.damage = finite_f64_or(slot.stats.damage, 10.0).max(0.0);
    detail.fire_interval = finite_f64_or(slot.stats.fire_interval, 0.25).max(1e-4);
    detail.projectiles = slot.stats.projectiles.filter(|v| v.is_finite() && *v > 0.0);
    detail.range = slot.stats.range.filter(|v| v.is_finite() && *v > 0.0);
    detail.automatic_burst_count = slot.stats.automatic_burst_count.max(0);
    detail.burst_interval = finite_f64_or(slot.stats.burst_interval, 0.0).max(0.0);
    detail.spread_degrees = finite_f64_or(slot.stats.spread_degrees, 0.0).max(0.0);
    detail.clip_size = slot.stats.clip_size.filter(|&c| c > 0);
    detail.shot_cost = slot.stats.shot_cost;
    detail.reload_time = slot.stats.reload_time.filter(|v| v.is_finite() && *v > 0.0);
    detail.reload_complete_percent =
        finite_f64_or(slot.stats.reload_complete_percent, crate::weapon::DEFAULT_RELOAD_COMPLETE_PERCENT)
            .clamp(0.01, 1.0);
    detail.in_clip = in_clip;
    detail.card_element = slot
        .card_element
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.card_status_dps = slot.card_status_dps.filter(|v| v.is_finite() && *v >= 0.0);
    detail.card_status_chance = slot.card_status_chance.filter(|v| v.is_finite() && *v >= 0.0);
    detail.card_accuracy = slot.card_accuracy.filter(|v| v.is_finite() && *v >= 0.0);
    detail.card_text_lines = slot
        .card_text_lines
        .iter()
        .take(MAX_CARD_TEXT_LINES)
        .map(|s| truncate_save_str(s, MAX_STR_LEN))
        .collect();
    detail.card_fun_stats_markup = slot
        .card_fun_stats_markup
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_MARKUP_LEN));
    detail.mission_weapon = slot.mission_weapon;
    detail.grade_index = slot.grade_index;
    detail.gestalt_def_path = slot
        .gestalt_def_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.nongestalt_meshes = slot
        .nongestalt_meshes
        .iter()
        .take(MAX_PARTS_PER_ITEM)
        .map(|s| truncate_save_str(s, MAX_STR_LEN))
        .collect();
    detail.skin_material_path = slot
        .skin_material_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.part_vector_overrides = slot
        .part_vector_overrides
        .iter()
        .filter(|(_, rgba)| rgba.iter().all(|c| c.is_finite()))
        .take(MAX_VECTOR_OVERRIDES)
        .map(|(name, rgba)| (truncate_save_str(name, MAX_STR_LEN), *rgba))
        .collect();
    detail.fire_kind = weapon_fire_kind_to_u8(fp.fire_kind);
    detail.speed_uu_s = finite_f64_or(fp.speed_uu_s, 0.0).max(0.0);
    detail.air_friction = finite_f64_or(fp.air_friction, 0.0);
    detail.gravity_scale = finite_f64_or(fp.gravity_scale, 0.0);
    detail.trace_extent_uu = finite_f64_or(fp.trace_extent_uu, 0.0).max(0.0);
    detail.max_lifetime_s = finite_f64_or(fp.max_lifetime_s, 5.0).max(0.05);
    detail.zoom_fire_interval_scale = finite_f64_or(fp.zoom_fire_interval_scale, 1.0).clamp(0.05, 10.0);
    detail.zoom_spread_scale = finite_f64_or(fp.zoom_spread_scale, 1.0).clamp(0.0, 10.0);
    detail.zoomed_recoil_anim_scale = finite_f64_or(fp.zoomed_recoil_anim_scale, 0.1).max(0.0);
    if let Some(sp) = fp.impact_splash.as_ref() {
        detail.splash_radius = Some(finite_f64_or(sp.radius, 256.0).max(1.0));
        detail.splash_damage_scale = finite_f64_or(sp.damage_scale, 1.0).max(0.0);
        detail.splash_full_damage = sp.full_damage;
    }

    let mut rec = SaveWeaponRecord::default();
    rec.balance_path = truncate_save_str(slot.balance_path.as_deref().unwrap_or(""), MAX_STR_LEN);
    rec.definition_path = truncate_save_str(slot.weapon_type_path.as_deref().unwrap_or(""), MAX_STR_LEN);
    rec.manufacturer = truncate_save_str(&slot.manufacturer, MAX_STR_LEN);
    rec.title = truncate_save_str(&slot.display_name, MAX_STR_LEN);
    rec.weapon_family = weapon_family_to_u8(slot.weapon_type);
    rec.level = slot.level.clamp(MIN_LEVEL, MAX_LEVEL);
    rec.rarity_name = truncate_save_str(&slot.rarity_name, MAX_STR_LEN);
    rec.monetary_value = slot.monetary_value;
    rec.part_paths = slot
        .gestalt_fragments
        .iter()
        .take(MAX_PARTS_PER_ITEM)
        .map(|s| truncate_save_str(s, MAX_STR_LEN))
        .collect();
    rec.equipped_slot = equipped_slot;
    rec.mark = item_mark_to_save(mark);
    rec.detail = Some(detail);
    rec
}

/// Reconstructs a playable [`LoadoutSlot`] from a persisted [`SaveWeaponRecord`] (using full
/// `OWHD` details when present, or deterministic level-scaled fallback stats for legacy v1 records;
/// lane WA-10, **UNVERIFIED** host stand-in).
fn save_weapon_to_loadout_slot(rec: &SaveWeaponRecord) -> LoadoutSlot {
    let family = weapon_family_from_save(rec.weapon_family, &rec.definition_path, &rec.balance_path);
    let level = rec.level.clamp(MIN_LEVEL, MAX_LEVEL);
    let manufacturer = if rec.manufacturer.trim().is_empty() {
        "Unknown".to_string()
    } else {
        rec.manufacturer.clone()
    };
    let display_name = if rec.title.trim().is_empty() {
        family.label().to_string()
    } else {
        rec.title.clone()
    };
    let rarity_name = if rec.rarity_name.trim().is_empty() {
        "Common".to_string()
    } else {
        rec.rarity_name.clone()
    };

    if let Some(ref d) = rec.detail {
        let damage = finite_f64_or(d.damage, 10.0).max(0.0);
        let fire_interval = if d.fire_interval.is_finite() && d.fire_interval > 0.0 {
            d.fire_interval
        } else {
            0.25
        };
        let projectiles = d.projectiles.filter(|v| v.is_finite() && *v > 0.0);
        let range = d.range.filter(|v| v.is_finite() && *v > 0.0);
        let mut stats = WeaponStats::new(damage, fire_interval, projectiles, range);
        stats.automatic_burst_count = d.automatic_burst_count.max(0);
        stats.burst_interval = finite_f64_or(d.burst_interval, 0.0).max(0.0);
        stats.spread_degrees = finite_f64_or(d.spread_degrees, 0.0).max(0.0);
        stats.clip_size = d.clip_size.filter(|&c| c > 0);
        stats.shot_cost = d.shot_cost.max(0);
        stats.reload_time = d.reload_time.filter(|v| v.is_finite() && *v > 0.0);
        stats.reload_complete_percent = if d.reload_complete_percent.is_finite()
            && d.reload_complete_percent > 0.0
            && d.reload_complete_percent <= 1.0
        {
            d.reload_complete_percent
        } else {
            crate::weapon::DEFAULT_RELOAD_COMPLETE_PERCENT
        };
        stats.initial_clip = match (d.in_clip, stats.clip_size) {
            (Some(c), Some(max_c)) => Some(c.clamp(0, max_c)),
            (_, Some(max_c)) => Some(max_c),
            _ => None,
        };
        stats.initial_total_ammo = None;

        // Reconstruct WeaponFiringProfile before LoadoutSlot::new so Gun inherits both exact
        // firing profile and family kick tuning cleanly.
        let mut profile = WeaponFiringProfile::default_hitscan();
        let mfr_hint = if !manufacturer.eq_ignore_ascii_case("Unknown") {
            manufacturer.as_str()
        } else {
            rec.definition_path.as_str()
        };
        profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr_hint);
        if let Some(elem) = d.card_element.as_deref().map(DamageElement::from_str_lossy) {
            profile.element = elem;
        }
        let status_dps = d
            .card_status_dps
            .map(f64::from)
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        let status_chance = d
            .card_status_chance
            .map(|c| (f64::from(c) / 100.0).clamp(0.0, 1.0))
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(0.0);
        if profile.element.has_status_effect() && (status_chance > 0.0 || status_dps > 0.0) {
            let duration_s = default_status_duration_s(profile.element);
            if duration_s > 0.0 {
                profile.status = Some(StatusEffectSpec {
                    element: profile.element,
                    dps: status_dps,
                    duration_s,
                    base_chance: status_chance,
                });
            }
        }
        profile.fire_kind = weapon_fire_kind_from_u8(d.fire_kind);
        profile.speed_uu_s = finite_f64_or(d.speed_uu_s, 0.0).max(0.0);
        profile.air_friction = finite_f64_or(d.air_friction, 0.0);
        profile.gravity_scale = finite_f64_or(d.gravity_scale, 0.0);
        profile.trace_extent_uu = finite_f64_or(d.trace_extent_uu, 0.0).max(0.0);
        if let Some(rng) = stats.range {
            profile.max_range_uu = rng;
        }
        if d.max_lifetime_s.is_finite() && d.max_lifetime_s > 0.0 {
            profile.max_lifetime_s = d.max_lifetime_s;
        }
        profile.reload_complete_percent = stats.reload_complete_percent;
        if d.zoom_fire_interval_scale.is_finite() && d.zoom_fire_interval_scale > 0.0 {
            profile.zoom_fire_interval_scale = d.zoom_fire_interval_scale;
        }
        if d.zoom_spread_scale.is_finite() && d.zoom_spread_scale >= 0.0 {
            profile.zoom_spread_scale = d.zoom_spread_scale;
        }
        if d.zoomed_recoil_anim_scale.is_finite() && d.zoomed_recoil_anim_scale >= 0.0 {
            profile.zoomed_recoil_anim_scale = d.zoomed_recoil_anim_scale;
        }
        if let Some(sr) = d.splash_radius.filter(|v| v.is_finite() && *v > 0.0) {
            let mut sp = SplashSpec::default();
            sp.radius = sr;
            sp.damage_scale = finite_f64_or(d.splash_damage_scale, 1.0).max(0.0);
            sp.full_damage = d.splash_full_damage;
            sp.element = if profile.element == DamageElement::Normal {
                DamageElement::Explosive
            } else {
                profile.element
            };
            profile.impact_splash = Some(sp);
        }
        stats.firing_profile = profile;

        let mut gestalt = GestaltParts::default();
        gestalt.gestalt_def_path = d.gestalt_def_path.clone();
        gestalt.gestalt_fragments = rec.part_paths.clone();
        gestalt.nongestalt_meshes = d.nongestalt_meshes.clone();
        gestalt.skin_material_path = d.skin_material_path.clone();
        gestalt.part_vector_overrides = d.part_vector_overrides.clone();

        let mut slot = LoadoutSlot::new(
            display_name,
            manufacturer,
            family,
            rarity_name,
            level,
            stats,
            gestalt,
        );
        slot.balance_path = (!rec.balance_path.is_empty()).then(|| rec.balance_path.clone());
        slot.weapon_type_path =
            (!rec.definition_path.is_empty()).then(|| rec.definition_path.clone());
        slot.monetary_value = rec.monetary_value.max(0);
        slot.card_element = d.card_element.clone();
        slot.card_status_dps = d.card_status_dps;
        slot.card_status_chance = d.card_status_chance;
        slot.card_accuracy = d.card_accuracy;
        slot.card_text_lines = d.card_text_lines.clone();
        slot.card_fun_stats_markup = d.card_fun_stats_markup.clone();
        slot.mission_weapon = d.mission_weapon;
        slot.grade_index = d.grade_index;
        return slot;
    }

    // Legacy `OWSV` v1 weapon record without `OWHD` detail: synthesize playable level-scaled stats
    // using `ow_core::num::pow_f64` (`UNVERIFIED` fallback).
    let scale = pow_f64(1.13, f64::from(level.saturating_sub(1)));
    let (base_dmg, fire_interval, clip_size, reload_time, spread, pellets) = match family {
        WeaponFamily::Pistol => (18.0, 0.22, 12, 1.5, 2.2, None),
        WeaponFamily::Smg => (12.0, 0.11, 28, 1.9, 3.0, None),
        WeaponFamily::AssaultRifle => (20.0, 0.15, 24, 2.4, 2.5, None),
        WeaponFamily::Shotgun => (14.0, 0.75, 6, 2.2, 7.5, Some(8.0)),
        WeaponFamily::SniperRifle => (65.0, 0.85, 6, 2.8, 0.6, None),
        WeaponFamily::Launcher => (120.0, 1.40, 3, 4.2, 2.0, None),
    };
    let mut stats = WeaponStats::new((base_dmg * scale).round().max(1.0), fire_interval, pellets, None);
    stats.clip_size = Some(clip_size);
    stats.initial_clip = Some(clip_size);
    stats.reload_time = Some(reload_time);
    stats.spread_degrees = spread;

    let mut gestalt = GestaltParts::default();
    gestalt.gestalt_fragments = rec.part_paths.clone();

    let mut slot = LoadoutSlot::new(
        display_name,
        manufacturer,
        family,
        rarity_name,
        level,
        stats,
        gestalt,
    );
    slot.balance_path = (!rec.balance_path.is_empty()).then(|| rec.balance_path.clone());
    slot.weapon_type_path = (!rec.definition_path.is_empty()).then(|| rec.definition_path.clone());
    if rec.monetary_value > 0 {
        slot.monetary_value = rec.monetary_value;
    }
    let profile = fallback_firing_profile_for_slot(&slot);
    slot.stats.firing_profile = profile;
    slot
}

/// Converts a live [`GearItem`] into a validated [`SaveGearRecord`] with full `OWHD` stat rows,
/// metadata, and 3D [`GearVisualSpec`] (lane WA-10; **UNVERIFIED** host stand-in).
fn gear_item_to_save_gear(gear: &GearItem, equipped: bool) -> SaveGearRecord {
    let mut detail = SaveGearDetail::default();
    detail.stats = gear
        .stats
        .iter()
        .take(MAX_GEAR_STATS)
        .map(|row| {
            let mut s = SaveGearStatRow::default();
            s.key = truncate_save_str(&row.key, MAX_STR_LEN);
            s.label = truncate_save_str(&row.label, MAX_STR_LEN);
            s.value = finite_f32_or(row.value, 0.0);
            s.display = truncate_save_str(&row.display, MAX_STR_LEN);
            s.decimals = row.decimals;
            s.higher_is_better = row.higher_is_better;
            s
        })
        .collect();
    detail.flavor = gear
        .flavor
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.grade_index = gear.grade_index;
    detail.element = gear
        .element
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.fun_stats_markup = gear
        .fun_stats_markup
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_MARKUP_LEN));
    detail.gestalt_def_path = gear
        .visual
        .gestalt_def_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.gestalt_mesh_path = gear
        .visual
        .gestalt_mesh_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.skeletal_mesh_path = gear
        .visual
        .skeletal_mesh_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));
    detail.material_path = gear
        .visual
        .material_path
        .as_deref()
        .map(|s| truncate_save_str(s, MAX_STR_LEN));

    let mut rec = SaveGearRecord::default();
    rec.slot_kind = gear_slot_to_save(gear.slot);
    rec.balance_path = truncate_save_str(gear.balance_path.as_deref().unwrap_or(""), MAX_STR_LEN);
    rec.definition_path =
        truncate_save_str(gear.definition_path.as_deref().unwrap_or(""), MAX_STR_LEN);
    rec.manufacturer = truncate_save_str(&gear.manufacturer, MAX_STR_LEN);
    rec.title = truncate_save_str(&gear.title, MAX_STR_LEN);
    rec.level = gear.level.clamp(MIN_LEVEL, MAX_LEVEL);
    rec.rarity_name = truncate_save_str(&gear.rarity_name, MAX_STR_LEN);
    rec.monetary_value = gear.monetary_value;
    rec.part_paths = gear
        .visual
        .gestalt_fragments
        .iter()
        .take(MAX_PARTS_PER_ITEM)
        .map(|s| truncate_save_str(s, MAX_STR_LEN))
        .collect();
    rec.equipped = equipped;
    rec.mark = item_mark_to_save(gear.mark);
    rec.detail = Some(detail);
    rec
}

/// Reconstructs a [`GearItem`] from a persisted [`SaveGearRecord`] (using full `OWHD` details when
/// present, or deterministic level-scaled fallback stats for legacy v1 records; lane WA-10,
/// **UNVERIFIED** host stand-in).
fn save_gear_to_gear_item(rec: &SaveGearRecord, id: u64) -> GearItem {
    let slot = save_gear_slot_to_host(rec.slot_kind);
    let level = rec.level.clamp(MIN_LEVEL, MAX_LEVEL);
    let manufacturer = if rec.manufacturer.trim().is_empty() {
        "Unknown".to_string()
    } else {
        rec.manufacturer.clone()
    };
    let title = if rec.title.trim().is_empty() {
        slot.label().to_string()
    } else {
        rec.title.clone()
    };
    let rarity_name = if rec.rarity_name.trim().is_empty() {
        "Common".to_string()
    } else {
        rec.rarity_name.clone()
    };

    if let Some(ref d) = rec.detail {
        let stats: Vec<GearStatRow> = d
            .stats
            .iter()
            .map(|row| {
                GearStatRow::new(
                    row.key.clone(),
                    row.label.clone(),
                    finite_f32_or(row.value, 0.0),
                    row.display.clone(),
                    row.decimals,
                    row.higher_is_better,
                )
            })
            .collect();
        let visual = if d.gestalt_def_path.is_some()
            || d.gestalt_mesh_path.is_some()
            || !rec.part_paths.is_empty()
            || d.skeletal_mesh_path.is_some()
            || d.material_path.is_some()
        {
            GearVisualSpec {
                gestalt_def_path: d.gestalt_def_path.clone(),
                gestalt_mesh_path: d.gestalt_mesh_path.clone(),
                gestalt_fragments: rec.part_paths.clone(),
                skeletal_mesh_path: d.skeletal_mesh_path.clone(),
                material_path: d.material_path.clone(),
            }
        } else {
            GearVisualSpec::default_for_gear(slot, &manufacturer, &rarity_name)
        };
        let mut item = GearItem::new(
            id,
            slot,
            title,
            manufacturer,
            rarity_name,
            level,
            rec.monetary_value,
            stats,
            d.flavor.clone(),
        )
        .with_visual(visual)
        .with_element(d.element.clone())
        .with_fun_stats_markup(d.fun_stats_markup.clone())
        .with_balance_path((!rec.balance_path.is_empty()).then(|| rec.balance_path.clone()))
        .with_definition_path(
            (!rec.definition_path.is_empty()).then(|| rec.definition_path.clone()),
        )
        .with_grade_index(d.grade_index);
        item.mark = save_mark_to_item(rec.mark);
        return item;
    }

    // Legacy `OWSV` v1 gear record without `OWHD` detail: derive clean fallback stats (`UNVERIFIED`).
    let scale = pow_f64(1.13, f64::from(level.saturating_sub(1))) as f32;
    let stats = match slot {
        GearSlotKind::Shield => {
            let cap = (75.0 * scale).round().max(1.0);
            let rate = (18.0 * scale).round().max(1.0);
            vec![
                GearStatRow::new("Capacity", "Capacity", cap, format!("{}", cap as i32), 0, Some(true)),
                GearStatRow::new(
                    "RechargeRate",
                    "Recharge Rate",
                    rate,
                    format!("{}", rate as i32),
                    0,
                    Some(true),
                ),
                GearStatRow::new("RechargeDelay", "Recharge Delay", 2.8, "2.8", 1, Some(false)),
            ]
        }
        GearSlotKind::GrenadeMod => {
            let dmg = (90.0 * scale).round().max(1.0);
            vec![
                GearStatRow::new("Damage", "Grenade Damage", dmg, format!("{}", dmg as i32), 0, Some(true)),
                GearStatRow::new("BlastRadius", "Blast Radius", 450.0, "450", 0, Some(true)),
                GearStatRow::new("FuseTime", "Fuse Time", 1.6, "1.6", 1, Some(false)),
            ]
        }
        GearSlotKind::ClassMod | GearSlotKind::Relic => Vec::new(),
    };
    let mut visual = GearVisualSpec::default_for_gear(slot, &manufacturer, &rarity_name);
    if !rec.part_paths.is_empty() {
        visual.gestalt_fragments = rec.part_paths.clone();
    }
    let mut item = GearItem::new(
        id,
        slot,
        title,
        manufacturer,
        rarity_name,
        level,
        rec.monetary_value,
        stats,
        None,
    )
    .with_visual(visual)
    .with_balance_path((!rec.balance_path.is_empty()).then(|| rec.balance_path.clone()))
    .with_definition_path((!rec.definition_path.is_empty()).then(|| rec.definition_path.clone()));
    item.mark = save_mark_to_item(rec.mark);
    item
}

fn backpack_item_to_stored_item(item: &BackpackItem) -> HostStoredItem {
    match item {
        BackpackItem::Weapon { slot, mark, .. } => {
            HostStoredItem::Weapon(loadout_slot_to_save_weapon(slot, None, *mark, None))
        }
        BackpackItem::Gear(gear) => HostStoredItem::Gear(gear_item_to_save_gear(gear, false)),
    }
}

fn stored_item_to_backpack_item(item: &HostStoredItem, id: u64) -> BackpackItem {
    match item {
        HostStoredItem::Weapon(rec) => BackpackItem::Weapon {
            id,
            slot: Box::new(save_weapon_to_loadout_slot(rec)),
            mark: save_mark_to_item(rec.mark),
        },
        HostStoredItem::Gear(rec) => BackpackItem::Gear(save_gear_to_gear_item(rec, id)),
    }
}

fn restore_bank_vault_from_save(save: &PlayerSaveGame, bank: &mut BankVault) {
    let _ = bank.set_sdu_tier(save.world.bank_sdu_level);
    let mut scratch = InventoryState::new();
    scratch.capacity = bank.capacity().max(bank.used()).max(1);
    while !bank.is_empty() {
        if bank.withdraw_to_backpack(&mut scratch, 0).is_err() {
            break;
        }
    }
    scratch.backpack.clear();
    for item in save.bank_items.iter().take(MAX_BANK_ITEMS) {
        if bank.is_full() {
            break;
        }
        let id = scratch.alloc_id();
        scratch.backpack.push(stored_item_to_backpack_item(item, id));
        if bank.deposit_from_backpack(&mut scratch, 0).is_err() {
            scratch.backpack.clear();
            break;
        }
    }
}

fn restore_secret_stash_from_save(save: &PlayerSaveGame, stash: &mut SecretStash) {
    let mut scratch = InventoryState::new();
    scratch.capacity = stash.capacity().max(stash.used()).max(1);
    while !stash.is_empty() {
        if stash.withdraw_to_backpack(&mut scratch, 0).is_err() {
            break;
        }
    }
    scratch.backpack.clear();
    for item in save.stash_items.iter().take(MAX_STASH_ITEMS) {
        if stash.is_full() {
            break;
        }
        let id = scratch.alloc_id();
        scratch.backpack.push(stored_item_to_backpack_item(item, id));
        if stash.deposit_from_backpack(&mut scratch, 0).is_err() {
            scratch.backpack.clear();
            break;
        }
    }
}

fn export_challenge_progress(tracker: &ChallengeTracker) -> Vec<SavedChallengeProgress> {
    let mut seen: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for ch in tracker.challenges() {
        if out.len() >= MAX_SAVED_CHALLENGES {
            break;
        }
        if ch.progress == 0 && ch.completed_tiers == 0 {
            continue;
        }
        let trimmed = ch.id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let id = truncate_save_str(trimmed, MAX_CHALLENGE_ID_LEN);
        let key = id.to_ascii_lowercase();
        if !seen.insert(key) {
            continue;
        }
        out.push(SavedChallengeProgress::new(
            id,
            u64::from(ch.progress),
            ch.completed_tiers.min(MAX_CHALLENGE_TIER),
        ));
    }
    out
}

fn restore_challenge_tracker_from_save(
    tracker: &ChallengeTracker,
    saved: &[SavedChallengeProgress],
    badass_rank: u32,
    bonus_stats_enabled: bool,
) -> ChallengeTracker {
    let mut saved_by_id: std::collections::BTreeMap<String, (u64, u8, String)> =
        std::collections::BTreeMap::new();
    for entry in saved.iter().take(MAX_SAVED_CHALLENGES) {
        let trimmed = entry.id.trim();
        if trimmed.is_empty() || trimmed.len() > MAX_CHALLENGE_ID_LEN {
            continue;
        }
        let tier = entry.completed_tier.min(MAX_CHALLENGE_TIER);
        let key = trimmed.to_ascii_lowercase();
        match saved_by_id.get_mut(&key) {
            Some(existing) => {
                if (tier, entry.current_value) > (existing.1, existing.0) {
                    existing.0 = entry.current_value;
                    existing.1 = tier;
                }
            }
            None => {
                saved_by_id.insert(key, (entry.current_value, tier, trimmed.to_owned()));
            }
        }
    }

    let mut rebuilt = ChallengeTracker::empty(tracker.area_name());
    let mut matched_keys: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for existing in tracker.challenges() {
        let mut ch = existing.clone();
        let key = ch.id.trim().to_ascii_lowercase();
        if let Some(&(val, tier, _)) = saved_by_id.get(&key) {
            ch.progress = val.min(u64::from(u32::MAX)) as u32;
            ch.completed_tiers = tier;
            matched_keys.insert(key);
        }
        let _ = rebuilt.add_challenge(ch);
    }
    for (key, (val, tier, raw_id)) in saved_by_id {
        if matched_keys.contains(&key) {
            continue;
        }
        let mut custom = TrackedChallenge::new(
            raw_id.clone(),
            raw_id,
            "General",
            "",
            [1, 1, 1, 1, 1],
            [0; 5],
        );
        custom.progress = val.min(u64::from(u32::MAX)) as u32;
        custom.completed_tiers = tier;
        let _ = rebuilt.add_challenge(custom);
    }
    rebuilt.set_bonus_stats_enabled(bonus_stats_enabled);
    if badass_rank > 0 {
        let _ = rebuilt.award_badass_rank(badass_rank);
    }
    rebuilt
}

impl PlayWorld {
    /// Updates one Black Market SDU catalog row to `tier` (preserving `max_tier >= tier`) and
    /// returns the resulting SDU capacity (lane WA-10; **UNVERIFIED** host stand-in).
    fn set_black_market_sdu_tier(&mut self, kind: BlackMarketSduKind, tier: u8) -> u32 {
        let max_tier = kind.default_max_tier().max(tier);
        let updated = BlackMarketSduRow::new(kind, tier, max_tier);
        let cap = updated.current_capacity;
        if let Some(row) = self.black_market.rows.iter_mut().find(|r| r.kind == kind) {
            *row = updated;
        } else {
            self.black_market.rows.push(updated);
        }
        cap
    }

    /// Exports live `PlayWorld` progression, wallet, ammo pools & SDUs (including grenades &
    /// backpack), equipped & backpack weapons, equipped & backpack gear, Favorite/Junk marks,
    /// skills, Badass Rank & tokens, Sanctuary/campaign missions, active weapon slot, and visited
    /// teleporters into an `OWSV` v1 (+ `OWHD`) [`PlayerSaveGame`] snapshot (lanes WAB-INT /
    /// WA-10, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn export_host_save(&self, slot_id: u32, map_name: &str) -> PlayerSaveGame {
        let level = self
            .sanctuary_mission
            .as_ref()
            .map(|m| m.to_mission_log_view().player_level)
            .unwrap_or(self.player_level)
            .max(self.player_level)
            .clamp(MIN_LEVEL, MAX_LEVEL);
        let experience = self.player_experience.max(0);
        let character_class = match self.front_end_menu.selected_class {
            VaultHunterClass::Siren => "GD_Siren.Character.CharClass_Siren",
            VaultHunterClass::Commando => "GD_Soldier.Character.CharClass_Soldier",
            VaultHunterClass::Gunzerker => "GD_Mercenary.Character.CharClass_Mercenary",
            VaultHunterClass::Assassin => "GD_Assassin.Character.CharClass_Assassin",
            VaultHunterClass::Mechromancer => "GD_Tulip_Mechromancer.Character.CharClass_Mechromancer",
            VaultHunterClass::Psycho => "GD_Lilac_Psycho.Character.CharClass_Psycho",
        };
        let mut save = PlayerSaveGame::new(slot_id);
        let qc = self.applied_quick_change_customization();
        save.schema_version = HOST_SESSION_VERSION;
        save.character.character_class = character_class.to_string();
        save.character.character_name = qc
            .custom_name
            .unwrap_or_else(|| self.front_end_menu.selected_class.display_name().to_string());
        save.character.level = level;
        save.character.experience = experience;
        save.character.skill_points_unspent = self.saved_skill_points_unspent;
        save.character.head_customization = qc.head_id;
        save.character.skin_customization = qc.skin_id;
        save.wallet.money = self.player_money;
        save.wallet.eridium = self.player_eridium;
        save.wallet.seraph_crystals = 0;
        save.wallet.torgue_tokens = 0;

        // Export all 6 gun ammo pools with real Black Market SDU tiers + Grenade pool/SDU.
        save.ammo_pools = AMMO_POOL_KEYS
            .iter()
            .enumerate()
            .map(|(i, key)| {
                let cap = self.ammo_caps[i].max(0) as u32;
                let cur = (self.ammo_reserves[i].max(0) as u32).min(cap);
                let sdu_tier = self
                    .black_market
                    .row(AMMO_SDU_KINDS[i])
                    .map_or(0, |r| r.current_tier);
                SaveAmmoPool::new(*key, cur, cap, sdu_tier)
            })
            .collect();
        let grenade_sdu = self
            .black_market
            .row(BlackMarketSduKind::Grenade)
            .map_or(0, |r| r.current_tier);
        let grenade_max = self.grenade_max;
        let grenade_cur = self.grenade_count.min(grenade_max);
        save.ammo_pools
            .push(SaveAmmoPool::new("Grenade", grenade_cur, grenade_max, grenade_sdu));

        // Export equipped weapons (preserving quick-slot index, live magazine count, and mark)
        // followed by all backpack weapons (preserving order and mark).
        if let Some(loadout) = self.loadout.as_ref() {
            let active_idx = loadout.active_index();
            for (idx, slot) in loadout.slots.iter().enumerate().take(MAX_LOADOUT_SLOTS) {
                if save.weapons.len() >= MAX_WEAPONS {
                    break;
                }
                let live_in_clip = if idx == active_idx {
                    self.gun.ammo().map(|a| a.in_clip)
                } else {
                    None
                };
                let mark = self.inventory.equipped_weapon_marks[idx];
                save.weapons.push(loadout_slot_to_save_weapon(
                    slot,
                    Some(idx as u8),
                    mark,
                    live_in_clip,
                ));
            }
        }
        for item in &self.inventory.backpack {
            if let BackpackItem::Weapon { slot, mark, .. } = item {
                if save.weapons.len() >= MAX_WEAPONS {
                    break;
                }
                save.weapons
                    .push(loadout_slot_to_save_weapon(slot, None, *mark, None));
            }
        }

        // Export equipped gear (Shield, GrenadeMod, ClassMod, Relic) and backpack gear items.
        let mut seen_equipped_gear = [false; 4];
        for gear in self.inventory.equipped_gear.iter().flatten() {
            if save.gear.len() >= MAX_GEAR {
                break;
            }
            let kind_idx = gear.slot.index();
            if seen_equipped_gear[kind_idx] {
                continue;
            }
            seen_equipped_gear[kind_idx] = true;
            save.gear.push(gear_item_to_save_gear(gear, true));
        }
        for item in &self.inventory.backpack {
            if let BackpackItem::Gear(gear) = item {
                if save.gear.len() >= MAX_GEAR {
                    break;
                }
                save.gear.push(gear_item_to_save_gear(gear, false));
            }
        }

        save.skills = self.saved_skill_allocations.clone();
        if let Some((stage, tracked)) = self
            .sanctuary_mission
            .as_ref()
            .map(|m| (m.stage(), m.tracked()))
            .or(self.saved_sanctuary_mission_state)
        {
            let (status, objective_progress) = match stage {
                SanctuaryFireMissionStage::NotStarted => (SaveMissionStatus::NotStarted, vec![0, 0]),
                SanctuaryFireMissionStage::GoToRange => (SaveMissionStatus::Active, vec![0, 0]),
                SanctuaryFireMissionStage::KillTargetWithFire => (SaveMissionStatus::Active, vec![1, 0]),
                SanctuaryFireMissionStage::ReadyToTurnIn => (SaveMissionStatus::ReadyToTurnIn, vec![1, 1]),
                SanctuaryFireMissionStage::Complete => (SaveMissionStatus::Complete, vec![1, 1]),
            };
            let mut rec = SaveMissionRecord::default();
            rec.mission_path = SANCTUARY_FIRE_MISSION_PATH.to_string();
            rec.status = status;
            rec.objective_progress = objective_progress;
            rec.active_tracked = tracked;
            save.missions.push(rec);
        }
        // Persist completed data-driven CampaignMissionRunner IDs without duplicating Sanctuary Fire Mission
        // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
        for completed_id in self.campaign_missions.export_completed_ids() {
            if completed_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
                && save
                    .missions
                    .iter()
                    .any(|m| m.mission_path.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH))
            {
                continue;
            }
            if !save
                .missions
                .iter()
                .any(|m| m.mission_path.eq_ignore_ascii_case(&completed_id))
            {
                let mut rec = SaveMissionRecord::default();
                rec.mission_path = completed_id;
                rec.status = SaveMissionStatus::Complete;
                save.missions.push(rec);
            }
        }
        let clean_map = map_name.trim();
        let last_map_name = if clean_map.is_empty() {
            self.map_label.clone()
        } else {
            clean_map.to_string()
        };
        let active_weapon_slot = self
            .loadout
            .as_ref()
            .map_or(0u8, |l| l.active_index().min(3) as u8);
        let raw_play_time = self.saved_play_time_offset_sec + f64::from(self.sim_time_sec.max(0.0));
        let play_time_seconds = if raw_play_time.is_finite() && raw_play_time >= 0.0 {
            raw_play_time
        } else {
            0.0
        };
        let view_bar_rank = self.badass_rank_view.as_ref().map_or(0, |v| v.badass_rank);
        let view_bar_tokens = self.badass_rank_view.as_ref().map_or(0, |v| v.badass_tokens);
        // Persist all 14 Badass Rank stats into `ow-save`'s `OWHD` v2 `[f32; BADASS_STAT_COUNT]`
        // slot array (`UNVERIFIED` host stand-in).
        let mut badass_stat_bonuses_pct = [0.0_f32; BADASS_STAT_COUNT];
        for (i, stat) in BadassStat::ALL.iter().enumerate() {
            if i < BADASS_STAT_COUNT {
                let pct = self.badass_rank.tokens_spent.get_pct(*stat);
                badass_stat_bonuses_pct[i] = if pct.is_finite() && pct >= 0.0 {
                    pct.clamp(0.0, 500.0)
                } else {
                    0.0
                };
            }
        }

        save.world.last_map_name = truncate_save_str(&last_map_name, MAX_STR_LEN);
        save.world.last_travel_station = truncate_save_str(&self.last_travel_station, MAX_STR_LEN);
        save.world.visited_teleporters = self.visited_teleporters.clone();
        save.world.playthrough_index = 0;
        save.world.backpack_capacity = self.inventory.capacity() as u32;
        save.world.backpack_sdu_level = self
            .black_market
            .row(BlackMarketSduKind::Backpack)
            .map_or(0, |r| r.current_tier);
        save.world.bank_sdu_level = self
            .black_market
            .row(BlackMarketSduKind::Bank)
            .map_or(0, |r| r.current_tier);
        save.world.active_weapon_slot = active_weapon_slot;
        save.world.play_time_seconds = play_time_seconds;
        save.world.badass_rank = self.badass_rank.rank.max(view_bar_rank);
        save.world.badass_tokens = view_bar_tokens;
        save.world.badass_bonuses_enabled = self.badass_rank.enabled;
        save.world.badass_stat_bonuses_pct = badass_stat_bonuses_pct;

        // Persist Badass Challenge counters/tiers (`OWCH`, Wave 13, `UNVERIFIED` host stand-in).
        save.challenge_progress = export_challenge_progress(&self.challenge_tracker);

        // Persist opening-campaign progression (`OWCM`, lane STORY-C3, AI-assisted
        // (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
        if let Some(ec) = self.early_campaign.as_ref() {
            save.campaign = ec.save_state().clone();
        } else if let Some(ref camp) = self.saved_campaign_state {
            save.campaign = camp.clone();
        }
        if !save.campaign.is_default_empty()
            && !save.world.last_map_name.is_empty()
            && !is_front_end_menu_map(&save.world.last_map_name)
        {
            save.campaign.current_map = save.world.last_map_name.clone();
        }
        // On `Glacial_P`, once Eye-Rip or First Gun is completed, ensure `GlacialIgloo`
        // (`FastTravelStation_0` inside Claptrap's Place) is persisted as `last_travel_station`
        // whenever the save still carries a stale default like `"Station_Sanctuary"`, `"Sanctuary"`,
        // `"Glacial_P"`, or empty (`UNVERIFIED` host checkpoint persistence).
        let on_glacial_save = save.world.last_map_name.eq_ignore_ascii_case("Glacial_P")
            || save.world.last_map_name.eq_ignore_ascii_case("Glacial")
            || save.world.last_map_name.eq_ignore_ascii_case("GlacialIntro_P");
        let past_glacial_igloo = save.campaign.has_story_flag(crate::early_campaign::FLAG_EYE_RIP_COMPLETED)
            || save.campaign.has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN)
            || save.campaign.has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        if on_glacial_save && past_glacial_igloo {
            let low_station = save.world.last_travel_station.trim().to_ascii_lowercase();
            let stale_station = low_station.is_empty()
                || low_station == "sanctuary"
                || low_station == "station_sanctuary"
                || low_station == "glacial_p"
                || low_station == "glacial"
                || low_station == "glacialintro_p";
            if stale_station {
                save.world.last_travel_station = "GlacialIgloo".to_string();
            }
            if !save
                .world
                .visited_teleporters
                .iter()
                .any(|t| t.eq_ignore_ascii_case("GlacialIgloo"))
            {
                save.world.visited_teleporters.push("GlacialIgloo".to_string());
            }
            save.campaign.unlock_fast_travel("GlacialIgloo");
            let stale_tag = save.campaign.last_spawn_tag.as_deref().is_none_or(|t| {
                let low = t.trim().to_ascii_lowercase();
                low.is_empty()
                    || low == "sanctuary"
                    || low == "station_sanctuary"
                    || low == "glacial_p"
                    || low == "glacial"
                    || low == "glacialintro_p"
            });
            if stale_tag {
                save.campaign.last_spawn_tag = Some("GlacialIgloo".to_string());
            }
        }
        save.normalize_for_load();
        save
    }

    /// Exports live `PlayWorld` state plus optional external Sanctuary [`BankVault`] and
    /// Claptrap's [`SecretStash`] items into an `OWSV` v1 (+ `OWHD`/`OWBK`/`OWCH`)
    /// [`PlayerSaveGame`] snapshot (Wave 13; **UNVERIFIED** host stand-in).
    pub fn export_host_save_with_storage(
        &self,
        slot_id: u32,
        map_name: &str,
        bank: Option<&BankVault>,
        stash: Option<&SecretStash>,
    ) -> PlayerSaveGame {
        let mut save = self.export_host_save(slot_id, map_name);
        if let Some(bank_vault) = bank {
            save.world.bank_sdu_level = save.world.bank_sdu_level.max(bank_vault.sdu_tier());
            save.bank_items = bank_vault
                .items()
                .iter()
                .take(MAX_BANK_ITEMS)
                .map(backpack_item_to_stored_item)
                .collect();
        }
        if let Some(secret_stash) = stash {
            save.stash_items = secret_stash
                .items()
                .iter()
                .take(MAX_STASH_ITEMS)
                .map(backpack_item_to_stored_item)
                .collect();
        }
        save.normalize_for_load();
        save
    }

    /// Restores Sanctuary [`BankVault`] and Claptrap's [`SecretStash`] items from the optional
    /// `OWBK` section of `save` (Wave 13; **UNVERIFIED** host stand-in).
    pub fn restore_storage_from_save(
        &self,
        save: &PlayerSaveGame,
        bank: Option<&mut BankVault>,
        stash: Option<&mut SecretStash>,
    ) {
        let mut normalized = save.clone();
        normalized.normalize_for_load();
        if let Some(bank_vault) = bank {
            restore_bank_vault_from_save(&normalized, bank_vault);
        }
        if let Some(secret_stash) = stash {
            restore_secret_stash_from_save(&normalized, secret_stash);
        }
    }

    /// Imports an `OWSV` v1 (+ optional `OWHD`/`OWBK`/`OWCH`) snapshot into `PlayWorld` and also
    /// restores optional Sanctuary [`BankVault`] and Claptrap's [`SecretStash`] containers
    /// (Wave 13; **UNVERIFIED** host stand-in).
    pub fn import_host_save_with_storage(
        &mut self,
        save: &PlayerSaveGame,
        bank: Option<&mut BankVault>,
        stash: Option<&mut SecretStash>,
    ) {
        self.import_host_save(save);
        self.restore_storage_from_save(save, bank, stash);
    }

    /// Restores `PlayWorld` progression, wallet, ammo pools & SDUs, equipped & backpack weapons,
    /// equipped & backpack gear, Favorite/Junk marks, skills, Badass Rank & tokens, Sanctuary &
    /// campaign mission status, backpack capacity, active weapon slot, and visited teleporters from
    /// an `OWSV` v1 (+ optional `OWHD`) [`PlayerSaveGame`] following
    /// [`PlayerSaveGame::canonical_load_order`] (lanes WAB-INT / WA-10, AI-assisted (Antigravity /
    /// Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub fn import_host_save(&mut self, save: &PlayerSaveGame) {
        let had_campaign_profile = self.campaign_start_profile.is_some();
        let mut normalized = save.clone();
        normalized.normalize_for_load();
        let mut restored_grenade_state: Option<(u32, u32, u8)> = None;

        for stage in PlayerSaveGame::canonical_load_order() {
            match stage {
                LoadStage::IdentityAndLevel => {
                    let raw_cls = normalized.character.character_class.trim();
                    let matched_cls = VaultHunterClass::ALL
                        .iter()
                        .copied()
                        .find(|c| {
                            c.character_class_path().eq_ignore_ascii_case(raw_cls)
                                || c.class_title().eq_ignore_ascii_case(raw_cls)
                                || c.display_name().eq_ignore_ascii_case(raw_cls)
                        })
                        .or_else(|| {
                            use ow_save::bl2_sav::CharacterClass;
                            match CharacterClass::from_player_class_path(raw_cls) {
                                CharacterClass::Siren => Some(VaultHunterClass::Siren),
                                CharacterClass::Soldier => Some(VaultHunterClass::Commando),
                                CharacterClass::Mercenary => Some(VaultHunterClass::Gunzerker),
                                CharacterClass::Assassin => Some(VaultHunterClass::Assassin),
                                CharacterClass::Mechromancer => Some(VaultHunterClass::Mechromancer),
                                CharacterClass::Psycho => Some(VaultHunterClass::Psycho),
                                CharacterClass::Unknown => None,
                            }
                        });
                    if let Some(cls) = matched_cls {
                        self.select_vault_hunter(cls);
                        self.pause_menu.class_icon =
                            Some(cls.player_list_class_icon_url().to_string());
                    }
                    self.player_level = normalized.character.level.clamp(MIN_LEVEL, MAX_LEVEL);
                    self.player_experience = normalized.character.experience.max(0);
                    self.saved_skill_points_unspent = normalized.character.skill_points_unspent;
                    let saved_name = normalized.character.character_name.trim();
                    let custom_name = (!saved_name.is_empty()
                        && !saved_name.eq_ignore_ascii_case(
                            self.front_end_menu.selected_class.display_name(),
                        ))
                    .then(|| saved_name.to_string());
                    self.set_applied_quick_change_customization(
                        custom_name,
                        normalized.character.head_customization.clone(),
                        normalized.character.skin_customization.clone(),
                    );
                    if let Some(director) = self.world_encounters.as_mut() {
                        director.set_enemy_level(self.player_level.max(1));
                    }

                    // Restore Badass Rank profile & Challenges tab counters before gear recompute.
                    // `ow-save` `OWHD` v2 holds all 14 stats (`BadassStat::ALL`); legacy `OWHD` v1
                    // saves zero-fill indices `10..14` on decode (`UNVERIFIED` host stand-in).
                    self.badass_rank.rank = normalized.world.badass_rank;
                    self.badass_rank.enabled = normalized.world.badass_bonuses_enabled;
                    for (i, stat) in BadassStat::ALL.iter().enumerate() {
                        if i < BADASS_STAT_COUNT {
                            let pct = normalized.world.badass_stat_bonuses_pct[i];
                            *self.badass_rank.tokens_spent.get_pct_mut(*stat) =
                                if pct.is_finite() && pct >= 0.0 {
                                    pct.clamp(0.0, 500.0)
                                } else {
                                    0.0
                                };
                        }
                    }
                    // Restore Badass Challenge progress counters/tiers (`OWCH`, Wave 13;
                    // `UNVERIFIED` host stand-in) without double-counting Badass Rank.
                    if !normalized.challenge_progress.is_empty() {
                        self.challenge_tracker = restore_challenge_tracker_from_save(
                            &self.challenge_tracker,
                            &normalized.challenge_progress,
                            normalized.world.badass_rank,
                            normalized.world.badass_bonuses_enabled,
                        );
                    }
                    if self.badass_rank_view.is_some()
                        || normalized.world.badass_rank > 0
                        || normalized.world.badass_tokens > 0
                        || !normalized.world.badass_bonuses_enabled
                        || !normalized.challenge_progress.is_empty()
                    {
                        let mut view = if !normalized.challenge_progress.is_empty() {
                            self.challenge_tracker.to_tab_view()
                        } else {
                            self.badass_rank_view.take().unwrap_or_default()
                        };
                        view.badass_rank = normalized.world.badass_rank;
                        view.badass_tokens = normalized.world.badass_tokens;
                        view.bonus_stats_enabled = normalized.world.badass_bonuses_enabled;
                        self.badass_rank_view = Some(view);
                        self.badass_rank_revision = self.badass_rank_revision.wrapping_add(1);
                    }

                    self.sync_skill_runtime_profile();
                    if let Some(mission) = self.sanctuary_mission.as_mut() {
                        let xp_pct = ((self.player_experience.rem_euclid(1000)) / 10) as u8;
                        mission.set_player_progression(self.player_level, xp_pct);
                    }
                    if let Some(hud) = self.last_hud.as_mut() {
                        hud.exp_level = Some(self.player_level as i32);
                    }
                }
                LoadStage::WalletAndSdu => {
                    self.player_money = normalized.wallet.money;
                    self.player_eridium = normalized.wallet.eridium;
                    let bp_tier = normalized.world.backpack_sdu_level;
                    let bp_sdu_cap =
                        self.set_black_market_sdu_tier(BlackMarketSduKind::Backpack, bp_tier);
                    let _ = self.set_black_market_sdu_tier(
                        BlackMarketSduKind::Bank,
                        normalized.world.bank_sdu_level,
                    );
                    let target_cap = normalized
                        .world
                        .backpack_capacity
                        .max(if bp_tier > 0 { bp_sdu_cap } else { 0 });
                    if target_cap > 0 {
                        let cap = (target_cap as usize)
                            .clamp(DEFAULT_BACKPACK_CAPACITY, MAX_BACKPACK_CAPACITY);
                        if cap > self.inventory.capacity() {
                            let _ = self.inventory.upgrade_capacity(cap - self.inventory.capacity());
                        } else {
                            self.inventory.capacity = cap;
                        }
                        if bp_tier == 0 && cap > DEFAULT_BACKPACK_CAPACITY {
                            let step = BlackMarketSduKind::Backpack.capacity_step() as usize;
                            let inferred = ((cap - DEFAULT_BACKPACK_CAPACITY) / step.max(1))
                                .min(usize::from(u8::MAX)) as u8;
                            if inferred > 0 {
                                let _ = self.set_black_market_sdu_tier(
                                    BlackMarketSduKind::Backpack,
                                    inferred,
                                );
                            }
                        }
                    }
                }
                LoadStage::Skills => {
                    self.saved_skill_allocations = normalized.skills.clone();
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.set_skill_allocations_to_ui(
                            self.player_level,
                            self.saved_skill_allocations.clone(),
                        );
                    }
                }
                LoadStage::EquippedAndBackpackItems => {
                    let mut inventory_mutated = false;

                    // 1. Weapons: restore equipped loadout slots + backpack weapons when present,
                    //    preserving existing starter loadout for legacy empty-weapon saves.
                    if !normalized.weapons.is_empty() {
                        let mut equipped_records: Vec<(u8, LoadoutSlot, ItemMark, Option<i32>)> =
                            Vec::new();
                        let mut backpack_weapons: Vec<(LoadoutSlot, ItemMark)> = Vec::new();
                        for rec in &normalized.weapons {
                            let slot = save_weapon_to_loadout_slot(rec);
                            let mark = save_mark_to_item(rec.mark);
                            let saved_clip = rec.detail.as_ref().and_then(|d| d.in_clip);
                            if let Some(eq_slot) =
                                rec.equipped_slot.filter(|&s| usize::from(s) < MAX_LOADOUT_SLOTS)
                            {
                                if !equipped_records.iter().any(|(s, ..)| *s == eq_slot) {
                                    equipped_records.push((eq_slot, slot, mark, saved_clip));
                                } else {
                                    backpack_weapons.push((slot, mark));
                                }
                            } else {
                                backpack_weapons.push((slot, mark));
                            }
                        }
                        equipped_records.sort_by_key(|(s, ..)| *s);

                        if !equipped_records.is_empty() {
                            let desired_orig_slot = normalized.world.active_weapon_slot;
                            let active_dense_idx = equipped_records
                                .iter()
                                .position(|(orig, ..)| *orig == desired_orig_slot)
                                .unwrap_or_else(|| {
                                    usize::from(desired_orig_slot)
                                        .min(equipped_records.len().saturating_sub(1))
                                });
                            self.inventory.equipped_weapon_marks = [ItemMark::None; 4];
                            let mut slots = Vec::with_capacity(equipped_records.len());
                            let mut saved_clips = Vec::with_capacity(equipped_records.len());
                            for (dense_idx, (_orig, mut slot, mark, saved_clip)) in
                                equipped_records.into_iter().enumerate()
                            {
                                self.inventory.equipped_weapon_marks[dense_idx] = mark;
                                let reserve = self.ammo_reserves[family_index(slot.weapon_type)].max(0);
                                if let Some(ammo) = slot.gun.ammo() {
                                    let in_clip = saved_clip
                                        .unwrap_or(ammo.in_clip)
                                        .clamp(0, ammo.clip_size);
                                    slot.gun.sync_ammo(in_clip, Some(in_clip.saturating_add(reserve)));
                                }
                                slots.push(slot);
                                saved_clips.push(saved_clip);
                            }
                            let mut new_loadout = PlayLoadout::new(slots);
                            new_loadout.select_slot(active_dense_idx);
                            let needed_unlocked = new_loadout.len().clamp(1, MAX_LOADOUT_SLOTS);
                            if self.inventory.slots_unlocked < needed_unlocked {
                                self.inventory.slots_unlocked = needed_unlocked;
                            }
                            self.loadout = Some(new_loadout);
                            self.loadout_revision = self.loadout_revision.saturating_add(1);
                            self.sync_active_weapon_skill_modifiers();
                            if let Some(loadout) = self.loadout.as_mut() {
                                for (slot, saved_clip) in
                                    loadout.slots.iter_mut().zip(saved_clips.into_iter())
                                {
                                    if let (Some(clip), Some(ammo)) = (saved_clip, slot.gun.ammo()) {
                                        let clamped = clip.clamp(0, ammo.clip_size);
                                        let reserve = self.ammo_reserves
                                            [family_index(slot.weapon_type)]
                                            .max(0);
                                        slot.gun
                                            .sync_ammo(clamped, Some(clamped.saturating_add(reserve)));
                                    }
                                }
                            }
                            if let Some(slot) = self.loadout.as_ref().and_then(PlayLoadout::active_slot)
                            {
                                self.gun = slot.gun.clone();
                                self.pending_gun_swap = Some(slot.gun.clone());
                                if let (Some(hud), Some(ammo)) =
                                    (self.last_hud.as_mut(), self.gun.ammo())
                                {
                                    hud.ammo_in_clip = Some(ammo.in_clip);
                                    hud.ammo_clip_size = Some(ammo.clip_size);
                                    hud.ammo_total = ammo.total_ammo;
                                }
                            }
                            self.sync_ads_weapon_optic();
                        } else {
                            let target_slot = usize::from(normalized.world.active_weapon_slot);
                            if let Some(loadout) = self.loadout.as_mut()
                                && target_slot < loadout.len()
                            {
                                loadout.select_key((target_slot + 1) as u8);
                                if let Some(slot) = loadout.active_slot() {
                                    self.gun = slot.gun.clone();
                                    self.pending_gun_swap = Some(slot.gun.clone());
                                }
                                self.sync_ads_weapon_optic();
                            }
                        }

                        // Replace backpack weapons while preserving any non-weapon gear until
                        // the gear restoration pass below handles it.
                        self.inventory.backpack.retain(|item| !item.is_weapon());
                        for (slot, mark) in backpack_weapons {
                            if self.inventory.backpack.len() >= self.inventory.capacity {
                                break;
                            }
                            let id = self.inventory.alloc_id();
                            self.inventory.backpack.push(BackpackItem::Weapon {
                                id,
                                slot: Box::new(slot),
                                mark,
                            });
                        }
                        inventory_mutated = true;
                    } else {
                        // Legacy save with empty `weapons`: preserve starter loadout on non-opening
                        // maps, but keep pre-gun Windshear Waste strictly unarmed (0 weapons).
                        let is_unarmed_windshear = !normalized.campaign.is_default_empty()
                            && normalized.campaign.chapter
                                == ow_save::CampaignChapter::WindshearWaste
                            && !normalized
                                .campaign
                                .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED)
                            && !normalized
                                .campaign
                                .has_story_flag(crate::early_campaign::FLAG_GOT_FIRST_GUN);
                        if is_unarmed_windshear {
                            self.loadout = None;
                            self.pending_gun_swap = None;
                            self.inventory.backpack.retain(|item| !item.is_weapon());
                            inventory_mutated = true;
                        } else {
                            let target_slot = usize::from(normalized.world.active_weapon_slot);
                            if let Some(loadout) = self.loadout.as_mut()
                                && target_slot < loadout.len()
                            {
                                loadout.select_key((target_slot + 1) as u8);
                                if let Some(slot) = loadout.active_slot() {
                                    self.gun = slot.gun.clone();
                                    self.pending_gun_swap = Some(slot.gun.clone());
                                }
                                self.sync_ads_weapon_optic();
                            }
                        }
                    }

                    // 2. Gear: restore equipped Shield/GrenadeMod/ClassMod/Relic + backpack gear
                    //    when present, preserving existing starter gear for legacy empty-gear saves.
                    if !normalized.gear.is_empty() {
                        self.inventory.equipped_gear = [None, None, None, None];
                        self.inventory.backpack.retain(BackpackItem::is_weapon);
                        for rec in &normalized.gear {
                            let id = self.inventory.alloc_id();
                            let item = save_gear_to_gear_item(rec, id);
                            if rec.equipped {
                                let idx = item.slot.index();
                                self.inventory.equipped_gear[idx] = Some(item);
                            } else if self.inventory.backpack.len() < self.inventory.capacity {
                                self.inventory.backpack.push(BackpackItem::Gear(item));
                            }
                        }
                        inventory_mutated = true;

                        self.last_equipped_shield_id = None;
                        if self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_some() {
                            self.sync_equipped_shield_base_stats(true);
                        } else {
                            self.host_base_max_shield = 0.0;
                            self.host_max_shield = 0.0;
                            self.host_shield = 0.0;
                            self.host_shield_delay_timer = 0.0;
                        }
                        self.recompute_equipped_gear_stats(true);
                        if let Some(hud) = self.last_hud.as_mut() {
                            hud.shield = Some(self.host_shield);
                            hud.max_shield = Some(self.host_max_shield);
                        }
                    } else {
                        // Recompute gear stats so restored Badass Rank bonuses apply to starter gear.
                        self.recompute_equipped_gear_stats(true);
                    }

                    if inventory_mutated {
                        self.inventory.pending_equip_source_id = None;
                        self.inventory.pending_equip_target_slot = None;
                        self.inventory.pending_equip_gear_slot = None;
                        self.inventory.compare_active = false;
                        if self.inventory.backpack.is_empty() {
                            self.inventory.backpack_cursor = 0;
                            self.inventory.backpack_scroll = 0;
                        } else {
                            let last = self.inventory.backpack.len() - 1;
                            self.inventory.backpack_cursor =
                                self.inventory.backpack_cursor.min(last);
                            self.inventory.backpack_scroll = self
                                .inventory
                                .backpack_scroll
                                .min(self.inventory.backpack_cursor);
                        }
                        self.inventory.revision = self.inventory.revision.saturating_add(1).max(1);
                    }
                }
                LoadStage::AmmoPools => {
                    for pool in &normalized.ammo_pools {
                        if is_grenade_pool_key(&pool.pool_key) {
                            let sdu_cap = self.set_black_market_sdu_tier(
                                BlackMarketSduKind::Grenade,
                                pool.sdu_level,
                            );
                            let gear_bonus =
                                u32::from(self.equipped_gear_stats.grenade.max_grenades_bonus);
                            let target_max = if pool.sdu_level > 0 {
                                pool.max
                                    .max(sdu_cap.saturating_add(gear_bonus))
                                    .clamp(1, 30)
                            } else if pool.max > 0 {
                                pool.max.clamp(1, 30)
                            } else {
                                0
                            };
                            let target_cur = pool.current.min(target_max);
                            self.grenade_max = target_max;
                            self.grenade_count = target_cur;
                            self.inventory.set_grenades(
                                i32::try_from(target_cur).unwrap_or(0),
                                i32::try_from(target_max).unwrap_or(0),
                            );
                            restored_grenade_state = Some((target_cur, target_max, pool.sdu_level));
                        } else if let Some((idx, fam, sdu_kind)) =
                            resolve_weapon_ammo_pool(&pool.pool_key)
                        {
                            let sdu_cap = self.set_black_market_sdu_tier(sdu_kind, pool.sdu_level);
                            let raw_cap = pool.max.min(i32::MAX as u32) as i32;
                            let sdu_cap_i32 = sdu_cap.min(i32::MAX as u32) as i32;
                            let cap = if pool.sdu_level > 0 {
                                raw_cap.max(sdu_cap_i32)
                            } else {
                                raw_cap
                            };
                            if cap > 0 {
                                self.ammo_caps[idx] = cap;
                            }
                            let cur = pool
                                .current
                                .min(self.ammo_caps[idx].max(0) as u32)
                                .min(i32::MAX as u32) as i32;
                            self.ammo_reserves[idx] = cur.clamp(0, self.ammo_caps[idx]);
                            self.apply_ammo_reserve_to_loadout(fam);
                        }
                    }
                }
                LoadStage::MissionsAndObjectives => {
                    if let Some(rec) = normalized
                        .missions
                        .iter()
                        .find(|m| m.mission_path.eq_ignore_ascii_case(SANCTUARY_FIRE_MISSION_PATH))
                    {
                        let stage = match rec.status {
                            SaveMissionStatus::NotStarted => SanctuaryFireMissionStage::NotStarted,
                            SaveMissionStatus::Active => {
                                if rec.objective_progress.first().copied().unwrap_or(0) >= 1 {
                                    SanctuaryFireMissionStage::KillTargetWithFire
                                } else {
                                    SanctuaryFireMissionStage::GoToRange
                                }
                            }
                            SaveMissionStatus::ReadyToTurnIn => SanctuaryFireMissionStage::ReadyToTurnIn,
                            SaveMissionStatus::Complete => SanctuaryFireMissionStage::Complete,
                        };
                        self.saved_sanctuary_mission_state = Some((stage, rec.active_tracked));
                        if let Some(mission) = self.sanctuary_mission.as_mut() {
                            mission.force_stage(stage);
                            mission.set_tracked(rec.active_tracked);
                        }
                    }
                    // Restore completed campaign missions from both OWSV and imported PC BL2 `.sav` paths
                    // (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let completed_campaign_ids: Vec<String> = normalized
                        .missions
                        .iter()
                        .filter(|m| m.status == SaveMissionStatus::Complete)
                        .filter_map(|m| {
                            let path = m.mission_path.trim();
                            self.campaign_missions
                                .missions()
                                .iter()
                                .find(|def| {
                                    def.id.eq_ignore_ascii_case(path)
                                        || def
                                            .package_object_path
                                            .as_deref()
                                            .is_some_and(|p| p.eq_ignore_ascii_case(path))
                                })
                                .map(|def| def.id.clone())
                        })
                        .collect();
                    if !completed_campaign_ids.is_empty() {
                        self.campaign_missions.import_completed_ids(&completed_campaign_ids);
                    }
                }
                LoadStage::WorldAndTeleporters => {
                    if !normalized.world.visited_teleporters.is_empty() {
                        self.visited_teleporters = normalized.world.visited_teleporters.clone();
                    }
                    if !normalized.world.last_travel_station.trim().is_empty() {
                        self.last_travel_station = normalized.world.last_travel_station.clone();
                    }
                    if normalized.world.play_time_seconds.is_finite()
                        && normalized.world.play_time_seconds >= 0.0
                    {
                        self.saved_play_time_offset_sec = normalized.world.play_time_seconds;
                    }
                    // Restore opening-campaign progression (`OWCM`, lane STORY-C3, AI-assisted
                    // (Antigravity / Gemini 4 Neon); UNVERIFIED host stand-in).
                    if !normalized.campaign.is_default_empty() {
                        self.saved_campaign_state = Some(normalized.campaign.clone());
                        if self.early_campaign.is_some() {
                            self.rebuild_early_campaign_for_current_map();
                            let _ = self.sanitize_active_campaign_for_reload();
                        }
                    }
                }
            }
        }
        // Reconcile `campaign_start_profile` with the imported save (lanes PARITY-WIRE / WA-10,
        // UNVERIFIED):
        // - A fresh opening New Game handoff from `Menumap_P` -> `Glacial_P` keeps Chapter 1's Lv 1
        //   profile (`90 HP`, `0` shield, `0/0` grenades, `$0`, `0` Eridium).
        // - Any progressed / continued save clears `campaign_start_profile` and restores
        //   level-scaled vitals while keeping `host_shield == 0.0` whenever no shield is equipped
        //   in `inventory.equipped_gear[Shield]` (only synthetic legacy empty-gear Sanctuary saves
        //   with no `ammo_pools` and no `OWHD` extension retain `PLAY_FALLBACK_SHIELD`).
        let target_map_for_shield = if !normalized.campaign.current_map.trim().is_empty() {
            normalized.campaign.current_map.as_str()
        } else if !normalized.world.last_map_name.trim().is_empty() {
            normalized.world.last_map_name.as_str()
        } else {
            self.map_label.as_str()
        };
        let is_glacial_target = normalized.campaign.chapter
            == ow_save::CampaignChapter::WindshearWaste
            || (normalized.campaign.chapter != ow_save::CampaignChapter::Sanctuary
                && !crate::loadout::CampaignStartProfile::for_map(target_map_for_shield)
                    .equip_starter_shield);
        let is_legacy_sanctuary_empty_gear = normalized.gear.is_empty()
            && normalized.ammo_pools.is_empty()
            && normalized.campaign.chapter == ow_save::CampaignChapter::Sanctuary
            && !normalized.has_host_detail_extension()
            && !is_glacial_target;
        let is_fresh_new_game_opening = normalized.character.level <= 1
            && normalized.character.experience == 0
            && normalized.wallet.money == 0
            && normalized.wallet.eridium == 0
            && normalized.weapons.is_empty()
            && normalized.gear.is_empty()
            && normalized.campaign.chapter == ow_save::CampaignChapter::WindshearWaste
            && !normalized.campaign.new_game_intro_completed
            && !normalized
                .campaign
                .has_story_flag(ow_save::campaign::FLAG_FIRST_GUN_LOOTED);
        if is_fresh_new_game_opening {
            let opening_profile =
                crate::loadout::CampaignStartProfile::for_map(NEW_GAME_OPENING_MAP_NAME);
            self.inventory.clear_for_new_game(&opening_profile);
            self.loadout = None;
            self.pending_gun_swap = None;
            self.apply_campaign_start_profile(&opening_profile);
            self.recompute_equipped_gear_stats(false);
        } else if had_campaign_profile {
            self.campaign_start_profile = None;
            self.melee_state = MeleeState::new(self.player_level.clamp(1, 80) as u8);
            let restored_hp = crate::loadout::bl2_player_max_health_for_level(self.player_level)
                .max(crate::hud_movie::PLAY_FALLBACK_HEALTH);
            self.host_max_health = restored_hp;
            self.host_health = restored_hp;
            if self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_some() {
                self.last_equipped_shield_id = None;
                self.sync_equipped_shield_base_stats(true);
                self.recompute_equipped_gear_stats(true);
            } else if is_legacy_sanctuary_empty_gear {
                self.host_base_max_shield = crate::hud_movie::PLAY_FALLBACK_SHIELD;
                let restored_shield = (self.host_base_max_shield
                    * self.live_skill_mods.shield_capacity_multiplier())
                .max(1.0);
                self.host_max_shield = restored_shield;
                self.host_shield = restored_shield;
                self.sync_equipped_shield_base_stats(true);
                self.recompute_equipped_gear_stats(true);
            } else {
                self.last_equipped_shield_id = None;
                self.host_base_max_shield = 0.0;
                self.host_max_shield = 0.0;
                self.host_shield = 0.0;
                self.host_shield_delay_timer = 0.0;
                self.recompute_equipped_gear_stats(true);
            }
            // Preserve restored grenade SDU capacity & count (including `0/0` in early Glacial_P)
            // instead of overwriting with `PLAY_FALLBACK_GRENADES` (lane WA-10 / FIX-PLAYTEST-1).
            match restored_grenade_state {
                Some((cur, max, sdu_level)) => {
                    let eff_max = if sdu_level > 0 {
                        let sdu_cap = self
                            .black_market
                            .row(BlackMarketSduKind::Grenade)
                            .map_or(crate::hud_movie::PLAY_FALLBACK_GRENADES, |r| {
                                r.current_capacity
                            });
                        let gear_bonus =
                            u32::from(self.equipped_gear_stats.grenade.max_grenades_bonus);
                        max.max(sdu_cap.saturating_add(gear_bonus)).clamp(1, 30)
                    } else {
                        max.min(30)
                    };
                    let eff_cur = cur.min(eff_max);
                    self.grenade_max = eff_max;
                    self.grenade_count = eff_cur;
                    self.inventory.set_grenades(
                        i32::try_from(eff_cur).unwrap_or(0),
                        i32::try_from(eff_max).unwrap_or(0),
                    );
                }
                None => {
                    let gear_bonus =
                        u32::from(self.equipped_gear_stats.grenade.max_grenades_bonus);
                    let default_grenades = if is_glacial_target && gear_bonus == 0 {
                        0
                    } else {
                        crate::hud_movie::PLAY_FALLBACK_GRENADES
                            .saturating_add(gear_bonus)
                            .clamp(1, 30)
                    };
                    self.grenade_max = default_grenades;
                    self.grenade_count = default_grenades;
                    let g_i32 = i32::try_from(default_grenades).unwrap_or(0);
                    self.inventory.set_grenades(g_i32, g_i32);
                }
            }
            if let Some(hud) = self.last_hud.as_mut() {
                hud.health = Some(self.host_health);
                hud.max_health = Some(self.host_max_health);
                hud.shield = Some(self.host_shield);
                hud.max_shield = Some(self.host_max_shield);
                hud.exp_level = Some(self.player_level as i32);
            }
        } else if self.inventory.equipped_gear[GearSlotKind::Shield.index()].is_none()
            && !is_legacy_sanctuary_empty_gear
        {
            self.last_equipped_shield_id = None;
            self.host_base_max_shield = 0.0;
            self.host_max_shield = 0.0;
            self.host_shield = 0.0;
            self.host_shield_delay_timer = 0.0;
            if let Some(hud) = self.last_hud.as_mut() {
                hud.shield = Some(0.0);
                hud.max_shield = Some(0.0);
            }
        }
        // Reset ECHO StatusMenu open/close audio edge tracker cleanly on save reload (`UNVERIFIED`).
        self.reset_echo_menu_audio_for_travel();
    }

    /// Populates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records via [`BadassRankTabView::with_extracted_challenges`]
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_extracted_challenges(
        mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) -> Self {
        self.set_extracted_challenges(defs);
        self
    }

    /// Updates `PlayWorld`'s Badass Rank / Challenges tab state from extracted `Startup.upk`
    /// `ChallengeDefinition` records and schedules a one-shot snapshot sync (Wave 2; **UNVERIFIED**).
    pub fn set_extracted_challenges(
        &mut self,
        defs: &[ow_assets::challenges::ExtractedChallengeDef],
    ) {
        let mut view = self.badass_rank_view.take().unwrap_or_default();
        view.with_extracted_challenges(defs);
        self.badass_rank_view = Some(view);
        self.badass_rank_revision = self.badass_rank_revision.wrapping_add(1);
    }

    /// Read-only view of the extracted Badass Rank / Challenges tab data, if populated.
    pub fn badass_rank_view(&self) -> Option<&BadassRankTabView> {
        self.badass_rank_view.as_ref()
    }

    /// Read-only view of the interactive Pause Menu state (Wave 2).
    pub fn pause_menu(&self) -> &PauseMenuState {
        &self.pause_menu
    }

    /// Returns the currently open secondary menu slot (if any) so host callers can trigger
    /// on-demand background readiness ONLY for the menu the player actually opened
    /// (Wave 6 Lane W6-3, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn active_open_menu_kind(&self) -> Option<BackgroundMenuKind> {
        if self.front_end_menu.open || self.pause_menu.open {
            return Some(BackgroundMenuKind::Pause);
        }
        if self.fast_travel_menu.open {
            return Some(BackgroundMenuKind::FastTravel);
        }
        if self.vendors.is_open() {
            return Some(BackgroundMenuKind::Vendor);
        }
        if self.inventory.is_open() {
            return Some(match self.active_status_tab {
                StatusMenuTab::Skills => BackgroundMenuKind::Skills,
                StatusMenuTab::Map => BackgroundMenuKind::Map,
                StatusMenuTab::MissionLog => BackgroundMenuKind::Missions,
                StatusMenuTab::Inventory | StatusMenuTab::BadassRank => {
                    BackgroundMenuKind::StatusMenu
                }
            });
        }
        None
    }

    /// Queues parallel background extraction for all secondary menus in `--play` mode
    /// (`StatusMenu`, `Skills`, `Map`, `Missions`, `Vendor`, `Pause`, `FastTravel`, `Scope`) so
    /// Frame 1 ONLY waits for `UI_HUD` (Wave 6 Lane W6-3, AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn queue_secondary_menus_for_play(
        &self,
        ui: &mut WindowedUiLayer,
        install_root: &Path,
        cooked_dir: &Path,
        map_upk: Option<&Path>,
    ) {
        let config = BackgroundMenuExtractConfig::for_play_mode(
            install_root.to_path_buf(),
            cooked_dir.to_path_buf(),
            self.map_label.clone(),
            map_upk.map(Path::to_path_buf),
            self.player_level.max(1),
        );
        ui.queue_background_menu_config(config);
    }

    /// Queues parallel background extraction for all secondary menus in `--front-end` mode
    /// (excluding `Pause` / `TitleMenusClik`, which is Frame 1 primary on the title screen;
    /// Wave 6 Lane W6-3).
    pub fn queue_secondary_menus_for_front_end(
        &self,
        ui: &mut WindowedUiLayer,
        install_root: &Path,
        cooked_dir: &Path,
        map_upk: Option<&Path>,
    ) {
        let config = BackgroundMenuExtractConfig::for_front_end_mode(
            install_root.to_path_buf(),
            cooked_dir.to_path_buf(),
            self.map_label.clone(),
            map_upk.map(Path::to_path_buf),
            self.player_level.max(1),
        );
        ui.queue_background_menu_config(config);
    }

    /// Polls any completed background secondary menus non-blockingly and, if the player currently
    /// has a secondary menu open, ensures that single menu is ready immediately via on-demand
    /// fallback (Wave 6 Lane W6-3).
    pub fn poll_and_prepare_active_menu(
        &self,
        ui: &mut WindowedUiLayer,
    ) -> BackgroundMenuPollReport {
        let report = ui.poll_background_menu_loads();
        if let Some(active) = self.active_open_menu_kind() {
            let _ = ui.prepare_menu_for_open(active);
        }
        report
    }

    /// Queues a native Scaleform Vending Machine click directly (for host tests without a window).
    pub fn push_vendor_click(&mut self, action: VendorClickAction) {
        self.pending_vendor_clicks.push(action);
    }

    /// Queues a Pause Menu entry click directly (for host tests without a window).
    pub fn push_pause_click(&mut self, index: usize) {
        self.pending_pause_clicks.push(index);
    }

    /// Sets player credits balance directly (for synthetic host tests).
    pub fn set_player_money(&mut self, money: u32) {
        self.player_money = money;
    }

    /// Finds the nearest interactive [`crate::sanctuary_slice::NpcWorldMarker`] (`!` Available or `?` ReadyToTurnIn)
    /// within interaction distance (`350 uu`), skipping `rock_paper_genocide_fire` when `sanctuary_mission`
    /// already owns Marcus on `Sanctuary_P` (lane PHASE-BC-LIVE-WIRE, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn nearest_campaign_npc_marker_in_range(
        &self,
    ) -> Option<crate::sanctuary_slice::NpcWorldMarker> {
        let pos = self.mover.location;
        if !pos.iter().all(|c| c.is_finite()) {
            return None;
        }
        let max_dist = f64::from(ow_mission::interactive::PLAYER_INTERACTION_DISTANCE);
        let markers = self.campaign_missions.npc_markers_for_map(&self.map_label);
        let mut best: Option<(crate::sanctuary_slice::NpcWorldMarker, f64)> = None;
        for marker in markers {
            if (self.sanctuary_mission.is_some() || is_sanctuary_map_label(&self.map_label))
                && marker.mission_id.eq_ignore_ascii_case("rock_paper_genocide_fire")
            {
                continue;
            }
            let dx = marker.location_uu[0] - pos[0];
            let dy = marker.location_uu[1] - pos[1];
            let dz = marker.location_uu[2] - pos[2];
            let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
            if dist.is_finite()
                && dist <= max_dist
                && best.as_ref().is_none_or(|(_, bd)| dist < *bd)
            {
                best = Some((marker, dist));
            }
        }
        best.map(|(m, _)| m)
    }

    /// Formats the `[E]` HUD interact prompt for a nearby campaign NPC `!` or `?` marker (`UNVERIFIED`).
    pub(super) fn campaign_npc_interact_prompt(&self) -> Option<String> {
        let marker = self.nearest_campaign_npc_marker_in_range()?;
        match marker.kind {
            crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                Some(format!("[E] Talk to {} (!)", marker.npc_name))
            }
            crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                Some(format!("[E] Turn In to {} (?)", marker.npc_name))
            }
        }
    }

    /// Handles `[E]` interaction with the nearest campaign NPC `!`/`?` marker: accepts an `Available`
    /// mission or turns in a `ReadyToTurnIn` mission, awarding XP/money/Eridium and surfacing dialog
    /// toasts as HUD notifications (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED** host stand-in).
    pub(super) fn try_interact_campaign_npc_marker(&mut self) -> bool {
        let Some(marker) = self.nearest_campaign_npc_marker_in_range() else {
            return false;
        };
        match marker.kind {
            crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                if let Some(toast) = self.campaign_missions.accept_mission(&marker.mission_id) {
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or(toast);
                    self.push_audio_cue(PlayAudioCue::MissionAccept);
                    let sub_dur = Self::dialog_subtitle_duration_sec(&display, None);
                    self.set_dialog_subtitle(marker.npc_name, display.clone(), sub_dur);
                    self.set_status_toast(display);
                    return true;
                }
            }
            crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                if let Some(payout) = self.campaign_missions.turn_in_mission(&marker.mission_id) {
                    self.player_money = self.player_money.saturating_add(payout.money);
                    self.player_eridium = self.player_eridium.saturating_add(payout.eridium);
                    if payout.xp > 0 {
                        self.award_player_xp(payout.xp);
                    }
                    let drained = self.campaign_missions.drain_dialog_toasts();
                    let display = drained.last().cloned().unwrap_or_else(|| {
                        format!(
                            "Mission Complete: {} (+{} XP, +${})",
                            payout.mission_title, payout.xp, payout.money
                        )
                    });
                    self.push_audio_cue(PlayAudioCue::MissionComplete);
                    let sub_dur = Self::dialog_subtitle_duration_sec(&display, None);
                    self.set_dialog_subtitle(marker.npc_name, display.clone(), sub_dur);
                    self.set_status_toast(display);
                    return true;
                }
            }
        }
        false
    }

    /// Attaches loaded Sanctuary Fast Travel stations and New-U respawn exit points
    /// (Wave 2 / W3-INTEGRATION-HOST, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn with_fast_travel_stations(mut self, stations: FastTravelStationsState) -> Self {
        if let Some(primary) = stations.primary_fast_travel() {
            self.rerez_station_loc = primary.location;
        }
        let respawn_station = stations
            .primary_fast_travel()
            .filter(|s| !s.exit_points.is_empty())
            .or_else(|| {
                stations
                    .stations()
                    .iter()
                    .find(|s| s.can_resurrect && !s.exit_points.is_empty())
            });
        if let Some(station) = respawn_station {
            let exits = station.exit_points.iter().map(|ep| {
                let yaw_ru = (f64::from(ep.yaw_deg) * 65536.0 / 360.0).round() as i32;
                crate::down::RespawnExitPoint::new(
                    [
                        f64::from(ep.location[0]),
                        f64::from(ep.location[1]),
                        f64::from(ep.location[2]),
                    ],
                    Rotator::new(0, frame::normalize_axis(yaw_ru), 0),
                )
            });
            self.host_down.set_respawn_exit_points(exits);
        }
        self.fast_travel_stations = stations;
        self
    }

    /// Read-only access to the attached Fast Travel stations & New-U respawn exit points.
    pub fn fast_travel_stations(&self) -> &FastTravelStationsState {
        &self.fast_travel_stations
    }

    /// Read-only access to the interactive Fast Travel menu state (Wave 2).
    pub fn fast_travel_menu(&self) -> &FastTravelMenuState {
        &self.fast_travel_menu
    }

    /// Queues a native Scaleform Fast Travel click action directly (for host tests without a window).
    pub fn push_fast_travel_action(&mut self, action: FastTravelAction) {
        self.pending_fast_travel_actions.push(action);
    }

    /// Most recent post-respawn `Reconstruction` cost notice emitted by `HostPlayDownRuntime`, if any.
    pub fn last_respawn_cost_notice(&self) -> Option<&RespawnCostNotice> {
        self.last_respawn_cost_notice.as_ref()
    }

    /// Live 3rd-person `Player_ReRez` Maya visual state during `RespawnStage::ReMaterializing`, or `None`.
    pub fn rerez_visual(&self) -> Option<RerezMayaVisual> {
        let RespawnStage::ReMaterializing {
            progress,
            camera_zoom_blend,
        } = self.host_down.respawn_stage()
        else {
            return None;
        };
        let p = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Smooth levitation arch across `progress` `0.15..0.85` landing cleanly at `0.0` by `1.0`
        // (matching `14_real_rerez_at_station.png` & `14b_real_rerez_late.png`; UNVERIFIED).
        let levitation_z = if (0.15..=0.85).contains(&p) {
            let u = (p - 0.15) / 0.70;
            (sin_f64(f64::from(u) * std::f64::consts::PI) * 24.0) as f32
        } else {
            0.0
        };
        Some(RerezMayaVisual {
            location: [
                self.rerez_exit_loc[0],
                self.rerez_exit_loc[1],
                self.rerez_exit_loc[2] + levitation_z,
            ],
            yaw_rad: self.rerez_exit_yaw_rad,
            progress: p,
            camera_zoom_blend: if camera_zoom_blend.is_finite() {
                camera_zoom_blend.clamp(0.0, 1.0)
            } else {
                0.0
            },
        })
    }

    /// True while Maya is inside a New-U wormhole tunnel or 3rd-person `Player_ReRez` materialization.
    pub(super) fn is_in_respawn_cinematic(&self) -> bool {
        self.host_down.phase() == DownPhase::Respawning
            || matches!(
                self.host_down.respawn_stage(),
                RespawnStage::ReMaterializing { .. }
            )
            || self.fast_travel_tunnel_sec.is_some()
            || self.fast_travel_warp.is_active()
    }

    /// Opens the interactive Fast Travel menu populated with clean-room BL2 station names and
    /// active Sanctuary mission metadata (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
    /// **UNVERIFIED**).
    pub(super) fn open_fast_travel_menu(&mut self) {
        if self.inventory.is_open() {
            let _ = self.inventory.close();
        }
        if self.vendors.is_open() {
            let _ = self.vendors.close();
        }
        let _ = self.force_close_quick_change_for_transition_or_death();
        self.pause_menu.open = false;

        let mut sanctuary_missions = Vec::new();
        if let Some(mission) = self.sanctuary_mission.as_ref() {
            let icon = match mission.stage() {
                SanctuaryFireMissionStage::NotStarted => FastTravelMissionIcon::New,
                SanctuaryFireMissionStage::GoToRange | SanctuaryFireMissionStage::KillTargetWithFire => {
                    FastTravelMissionIcon::InProgressPlot
                }
                SanctuaryFireMissionStage::ReadyToTurnIn => FastTravelMissionIcon::TurnIn,
                SanctuaryFireMissionStage::Complete => FastTravelMissionIcon::None,
            };
            if mission.stage() != SanctuaryFireMissionStage::Complete {
                sanctuary_missions.push(FastTravelMissionEntry {
                    title: mission.mission_title().to_string(),
                    icon,
                });
            }
        }
        if sanctuary_missions.is_empty() {
            sanctuary_missions.push(FastTravelMissionEntry {
                title: "Plan B".to_string(),
                icon: FastTravelMissionIcon::InProgressPlot,
            });
        }

        // Clean-room discovered station catalog: prefer live installed BL2 maps discovered from
        // `CookedPCConsole` (`Startup.upk` + `*_P.upk`), falling back to clean-room station names
        // when no cooked directory was attached (`AGENTS.md` rule 1; UNVERIFIED list order).
        let locations: Vec<FastTravelLocationEntry> = if !self.installed_travel_destinations.is_empty() {
            self.installed_travel_destinations
                .iter()
                .map(|dest| {
                    let is_sanctuary = dest.map_package_name.eq_ignore_ascii_case("Sanctuary_P")
                        || dest.station_id.eq_ignore_ascii_case("Sanctuary");
                    FastTravelLocationEntry {
                        id: dest.station_id.clone(),
                        display_name: dest.display_name.clone(),
                        outpost_name: dest.map_package_name.clone(),
                        category: "Borderlands 2".to_string(),
                        is_current: dest.is_current_map,
                        is_waypoint: is_sanctuary && !sanctuary_missions.is_empty(),
                        missions: if is_sanctuary {
                            sanctuary_missions.clone()
                        } else {
                            Vec::new()
                        },
                    }
                })
                .collect()
        } else {
            vec![
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.GlacialIntro".to_string(),
                    display_name: "Claptrap's Place".to_string(),
                    outpost_name: "GlacialIntro".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.SouthernShelf".to_string(),
                    display_name: "Southern Shelf".to_string(),
                    outpost_name: "SouthernShelf".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.ThreeHornsDivide".to_string(),
                    display_name: "Three Horns Divide".to_string(),
                    outpost_name: "ThreeHornsDivide".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: false,
                    is_waypoint: false,
                    missions: Vec::new(),
                },
                FastTravelLocationEntry {
                    id: "GD_FastTravelStations.Sanctuary".to_string(),
                    display_name: "Sanctuary".to_string(),
                    outpost_name: "Sanctuary".to_string(),
                    category: "Borderlands 2".to_string(),
                    is_current: true,
                    is_waypoint: true,
                    missions: sanctuary_missions,
                },
            ]
        };
        let sanctuary_idx = locations
            .iter()
            .position(|l| l.is_current)
            .unwrap_or(0);

        self.fast_travel_menu = FastTravelMenuState {
            open: true,
            selected: sanctuary_idx,
            sort_mode: FastTravelSortMode::GameOrder,
            category_header: "Borderlands 2".to_string(),
            locations,
            status_note: None,
        };
        self.push_audio_cue(PlayAudioCue::FastTravelOpen);
    }

    /// Executes a confirmed [`FastTravelAction`] from keyboard or `Bl2FastTravelMovieDriver` mouse input.
    pub(super) fn execute_fast_travel_action(&mut self, action: FastTravelAction) {
        match action {
            FastTravelAction::Travel {
                location_id,
                outpost_name,
                ..
            } => {
                let planned = if let Some(cooked) = self.cooked_dir.as_deref() {
                    match plan_fast_travel_transition(
                        &self.map_label,
                        &location_id,
                        &outpost_name,
                        cooked,
                    ) {
                        Ok(req) => Some(req),
                        Err(err) => {
                            self.fast_travel_menu.status_note = Some(err);
                            return;
                        }
                    }
                } else {
                    None
                };

                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if self.vendors.is_open() {
                    let _ = self.vendors.close();
                }
                if self.inventory.is_open() {
                    let _ = self.inventory.close();
                }
                let _ = self.force_close_quick_change_for_transition_or_death();
                // Trigger cobalt-blue New-U hyperspace wormhole tunnel -> either cross-map handoff
                // via `FastTravelWarpState` (WG1) or 3rd-person `ReMaterializing` arrival at this
                // map's Fast Travel station with zero death fee (UNVERIFIED).
                self.pending_map_transition = None;
                if let Some(req) = planned.filter(|req| !req.is_same_map) {
                    let ft_dur = self.host_down.speed_mode().travel_tunnel_duration_sec();
                    self.fast_travel_warp.start_warp(req, ft_dur);
                    self.fast_travel_tunnel_sec = None;
                } else {
                    self.fast_travel_warp.cancel();
                    self.fast_travel_tunnel_sec = Some(0.0);
                }
                self.fast_travel_arrival_no_fee = true;
                self.fire = false;
                self.fire_latched = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FastTravelAction::AlreadyHere { .. } => {
                self.fast_travel_menu.status_note = Some("Already at this location".to_string());
            }
            FastTravelAction::ToggleSort(mode) => {
                let _ = self.fast_travel_menu.cycle_sort_mode();
                self.fast_travel_menu.sort_mode = mode;
                self.fast_travel_menu.status_note = None;
            }
            FastTravelAction::Close => {
                self.fast_travel_menu.open = false;
                self.fast_travel_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
        }
    }

    /// Selects the next round-robin respawn exit point from `FastTravelStationsState` when loaded,
    /// falling back cleanly to `(fallback_loc, fallback_rot)` for maps or synthetic tests without stations.
    pub(super) fn select_respawn_exit_pose(
        &mut self,
        fallback_loc: [f32; 3],
        fallback_rot: Rotator,
    ) -> ([f32; 3], [f32; 3], Rotator) {
        let station_loc = self
            .fast_travel_stations
            .primary_fast_travel()
            .map(|s| s.location)
            .unwrap_or(fallback_loc);
        if let Some((exit_loc, yaw_deg)) = self.fast_travel_stations.next_respawn_exit_point() {
            let yaw_ru = (f64::from(yaw_deg) * 65536.0 / 360.0).round() as i32;
            (station_loc, exit_loc, Rotator::new(0, frame::normalize_axis(yaw_ru), 0))
        } else if let Some(primary) = self.fast_travel_stations.primary_fast_travel() {
            let yaw_ru = 16384; // +90 deg outward from Sanctuary FastTravelStation_0
            (primary.location, fallback_loc, Rotator::new(0, yaw_ru, 0))
        } else {
            (station_loc, fallback_loc, fallback_rot)
        }
    }

    /// Teleports Maya to `(exit_loc, exit_rot)`, records active `ReMaterializing` station/exit framing,
    /// and settles onto floor collision cleanly.
    pub(super) fn teleport_to_rerez_exit(
        &mut self,
        station_loc: [f32; 3],
        exit_loc: [f32; 3],
        exit_rot: Rotator,
    ) {
        self.mover.params = self.standing_params;
        self.mover.location = [
            f64::from(exit_loc[0]),
            f64::from(exit_loc[1]),
            f64::from(exit_loc[2]),
        ];
        self.mover.velocity = ZERO;
        self.mover.physics = Physics::Falling;
        self.mover.view = Rotator::new(0, frame::normalize_axis(exit_rot.yaw), 0);
        self.mover.lift_out_of_solid(&self.world);
        self.prev_location = self.mover.location;
        self.prev_eye = self.mover.eye();
        self.rerez_station_loc = station_loc;
        self.rerez_exit_loc = [
            self.mover.location[0] as f32,
            self.mover.location[1] as f32,
            self.mover.location[2] as f32,
        ];
        self.rerez_exit_yaw_rad =
            (f64::from(self.mover.view.yaw) * std::f64::consts::TAU / 65536.0) as f32;
        self.stats.borrow_mut().end = self.mover.location;
    }

    /// Refills the 5 non-rocket / non-grenade ammo pools on station respawn using BL2's 32%
    /// `compute_respawn_ammo_refill(current, max)` rule (`docs/verification/COMBAT_DOWN_RESPAWN.md`;
    /// **UNVERIFIED** live). Launcher rockets (index 5) and grenades are excluded.
    pub(super) fn refill_respawn_ammo(&mut self) {
        // Indices 0..5 = [Pistol, SMG, AR, Shotgun, Sniper]; index 5 = Launcher (excluded).
        for i in 0..5 {
            self.ammo_reserves[i] =
                compute_respawn_ammo_refill(self.ammo_reserves[i], self.ammo_caps[i]);
        }
        for fam in [
            WeaponFamily::Pistol,
            WeaponFamily::Smg,
            WeaponFamily::AssaultRifle,
            WeaponFamily::Shotgun,
            WeaponFamily::SniperRifle,
        ] {
            self.apply_ammo_reserve_to_loadout(fam);
        }
    }

    /// Builds full BL2 [`VendorMovieDetails`] (rolled weapon stats, elemental perks, Ammo/Health
    /// consumable cards, live 7-pool Ammo Dump readout, Dr. Zed health/shield bars, backpack counts)
    /// plus a matching [`VendorThumbPayload`] for GPU 3D cell & IOTD thumbnails (Wave 2, AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub fn build_vendor_movie_details(
        &self,
        vendor_view: &VendorOverlayView,
        player_level: u32,
    ) -> (VendorMovieDetails, VendorThumbPayload) {
        let grenades_cur = i32::try_from(self.grenade_count).unwrap_or(0);
        let grenades_max = i32::try_from(self.grenade_max).unwrap_or(3).max(grenades_cur);
        let ammo_panel = VendorAmmoPanelSnapshot {
            pistol: VendorAmmoPoolEntry {
                current: self.ammo_reserves[0],
                max: self.ammo_caps[0],
            },
            smg: VendorAmmoPoolEntry {
                current: self.ammo_reserves[1],
                max: self.ammo_caps[1],
            },
            ar: VendorAmmoPoolEntry {
                current: self.ammo_reserves[2],
                max: self.ammo_caps[2],
            },
            shotgun: VendorAmmoPoolEntry {
                current: self.ammo_reserves[3],
                max: self.ammo_caps[3],
            },
            sniper: VendorAmmoPoolEntry {
                current: self.ammo_reserves[4],
                max: self.ammo_caps[4],
            },
            launcher: VendorAmmoPoolEntry {
                current: self.ammo_reserves[5],
                max: self.ammo_caps[5],
            },
            grenade: VendorAmmoPoolEntry {
                current: grenades_cur,
                max: grenades_max,
            },
            highlighted: None,
        };
        let health_shield = VendorHealthShieldSnapshot {
            health_current: self.host_health.max(0.0),
            health_max: self.host_max_health.max(1.0),
            shield_current: self.host_shield.max(0.0),
            shield_max: self.host_max_shield.max(0.0),
        };

        if self.is_open_vendor_black_market() {
            let (_, bm_details) = self.black_market.build_overlay_view(
                self.player_eridium,
                self.black_market_selected_index,
                self.black_market_toast.clone(),
            );
            let details = bm_details
                .with_player_level(player_level)
                .with_eridium(self.player_eridium)
                .with_backpack(self.inventory.used(), self.inventory.capacity())
                .with_ammo_panel(ammo_panel)
                .with_health_shield(health_shield)
                .with_external_thumbnails(false);
            return (details, VendorThumbPayload::default());
        }

        let equipped_compare = self.loadout.as_ref().and_then(PlayLoadout::active_slot);
        let active_weapon_idx = self.loadout.as_ref().map(|l| l.active);
        let equipped_gear = &self.inventory.equipped_gear;
        let mut row_details: Vec<Option<VendorCardDetail>> = Vec::with_capacity(vendor_view.rows.len());
        let mut featured_detail: Option<VendorCardDetail> = None;
        let mut thumb_payload = VendorThumbPayload {
            tab_override: self
                .vendors
                .is_buy_back_tab()
                .then_some(VendorMovieTab::BuyBack),
            ..VendorThumbPayload::default()
        };

        if let Some(machine_idx) = self.vendors.open_machine_index()
            && let Some(machine) = self.vendors.machines().get(machine_idx)
        {
            match self.vendors.page() {
                VendorPage::Buy => {
                    for (row_idx, stock) in machine.stock.iter().enumerate() {
                        let synth_id = vendor_synthetic_item_id(&machine.id, 0, row_idx, &stock.title);
                        let (mut detail, mut thumb_opt) =
                            if let Some(gear) = self.vendors.rolled_gear_for(machine_idx, row_idx) {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()].as_ref();
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                let item_id = if gear.id != 0 { gear.id } else { synth_id };
                                let thumb = has_3d.then(|| VendorThumbItem::Gear {
                                    item_id,
                                    kind: gear.slot,
                                    spec: gear.visual.clone(),
                                    rarity_color: gear.rarity_color,
                                });
                                (detail, thumb)
                            } else {
                                build_vendor_stock_card_detail(
                                    stock,
                                    synth_id,
                                    equipped_compare,
                                    equipped_gear,
                                )
                            };
                        if stock.sold_out {
                            detail.has_external_thumbnail = false;
                            thumb_opt = None;
                        }
                        if stock.featured && featured_detail.is_none() {
                            featured_detail = Some(detail.clone());
                            if let Some(th) = thumb_opt.clone() {
                                thumb_payload.featured = Some(th);
                            }
                        }
                        if let Some(th) = thumb_opt {
                            thumb_payload.rows.insert(row_idx, th);
                        }
                        row_details.push(Some(detail));
                    }
                }
                VendorPage::Sell => {
                    // Must match `VendorsState::overlay_view_with_inventory` ordering:
                    // `inventory.backpack` first, then equipped `loadout.slots`.
                    let mut row_idx = 0usize;
                    for item in &self.inventory.backpack {
                        match item {
                            crate::inventory::BackpackItem::Weapon { id, slot, .. } => {
                                let detail = build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: *id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            crate::inventory::BackpackItem::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id: gear.id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                        row_idx += 1;
                    }
                    if let Some(loadout) = self.loadout.as_ref() {
                        for (slot_idx, slot) in loadout.slots.iter().enumerate() {
                            let synth_id =
                                vendor_synthetic_item_id(&machine.id, 1, slot_idx, &slot.formatted_title());
                            let cmp = if active_weapon_idx == Some(slot_idx) {
                                None
                            } else {
                                equipped_compare
                            };
                            let detail = build_vendor_weapon_card_detail(slot, cmp, true);
                            thumb_payload.rows.insert(
                                row_idx,
                                VendorThumbItem::Weapon {
                                    item_id: synth_id,
                                    slot: slot.clone(),
                                },
                            );
                            row_details.push(Some(detail));
                            row_idx += 1;
                        }
                    }
                }
                VendorPage::BuyBack => {
                    for (row_idx, entry) in self.vendors.buy_back_entries().iter().enumerate() {
                        match &entry.kind {
                            BuyBackItemKind::Weapon(slot) => {
                                let synth_id =
                                    vendor_synthetic_item_id(&machine.id, 2, row_idx, &entry.title);
                                let detail =
                                    build_vendor_weapon_card_detail(slot, equipped_compare, true);
                                thumb_payload.rows.insert(
                                    row_idx,
                                    VendorThumbItem::Weapon {
                                        item_id: synth_id,
                                        slot: (**slot).clone(),
                                    },
                                );
                                row_details.push(Some(detail));
                            }
                            BuyBackItemKind::Gear(gear) => {
                                let has_3d = gear.visual.has_3d_asset();
                                let eq_gear = equipped_gear[gear.slot.index()]
                                    .as_ref()
                                    .filter(|eq| eq.id == 0 || eq.id != gear.id);
                                let detail = build_vendor_gear_card_detail(gear, eq_gear, has_3d);
                                if has_3d {
                                    let item_id = if gear.id != 0 {
                                        gear.id
                                    } else {
                                        vendor_synthetic_item_id(
                                            &machine.id,
                                            2,
                                            row_idx,
                                            &entry.title,
                                        )
                                    };
                                    thumb_payload.rows.insert(
                                        row_idx,
                                        VendorThumbItem::Gear {
                                            item_id,
                                            kind: gear.slot,
                                            spec: gear.visual.clone(),
                                            rarity_color: gear.rarity_color,
                                        },
                                    );
                                }
                                row_details.push(Some(detail));
                            }
                        }
                    }
                }
            }
        }

        let details = VendorMovieDetails::default()
            .with_player_level(player_level)
            .with_eridium(self.player_eridium)
            .with_backpack(self.inventory.used(), self.inventory.capacity())
            .with_ammo_panel(ammo_panel)
            .with_health_shield(health_shield)
            .with_row_details(row_details)
            .with_external_thumbnails(false);
        let details = if let Some(feat) = featured_detail {
            details.with_featured_detail(feat)
        } else {
            details
        };
        (details, thumb_payload)
    }


    /// Applies a confirmed [`PauseMenuAction`] (`Resume`, `Options`, `ReturnToSanctuary`, `QuitToDesktop`)
    /// (Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn execute_pause_action(&mut self, action: PauseMenuAction) {
        match action {
            PauseMenuAction::Resume => {
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            PauseMenuAction::ToggleOptionsHint => {
                let (w, h) = if self.viewport.0 > 0 && self.viewport.1 > 0 {
                    self.viewport
                } else {
                    (1280, 720)
                };
                let fov_int = self.fov_deg.round() as i32;
                if self.pause_menu.selected_entry() == Some(PauseMenuEntry::Options) {
                    let mode = self.host_down.toggle_speed_mode();
                    let mode_label = match mode {
                        RespawnSpeedMode::FastWarp => "RESPAWN MODE: FAST WARP (2.4s)",
                        RespawnSpeedMode::ClassicBl2 => "RESPAWN MODE: CLASSIC BL2 (12.3s)",
                    };
                    self.pause_menu.fast_warp_respawn = mode == RespawnSpeedMode::FastWarp;
                    self.set_status_toast(mode_label);
                    self.pause_menu.status_note = Some(format!(
                        "{mode_label}  |  RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                } else if self.pause_menu.status_note.is_some() {
                    self.pause_menu.status_note = None;
                } else {
                    self.pause_menu.status_note = Some(format!(
                        "RES {w}x{h}  |  FOV {fov_int}  |  [WASD] Move  [Tab] ECHO  [F] Phaselock  [E] Use"
                    ));
                }
            }
            PauseMenuAction::ReturnToSanctuary => {
                let _ = self.force_close_quick_change_for_transition_or_death();
                self.reset_echo_menu_audio_for_travel();
                self.mover.params = self.standing_params;
                self.mover.location = self.spawn_location;
                self.mover.velocity = ZERO;
                self.mover.physics = Physics::Falling;
                self.mover.view = Rotator::new(0, frame::normalize_axis(self.spawn_rotation.yaw), 0);
                self.mover.lift_out_of_solid(&self.world);
                self.prev_location = self.mover.location;
                self.prev_eye = self.mover.eye();
                self.stats.borrow_mut().end = self.mover.location;
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
                self.set_status_toast("Returned to Sanctuary Spawn");
            }
            PauseMenuAction::QuitToDesktop => {
                let _ = self.force_close_quick_change_for_transition_or_death();
                self.pause_menu.open = false;
                self.pause_menu.status_note = None;
                if !is_front_end_menu_map(&self.map_label) {
                    let save = self.export_host_save(self.save_slot_id.unwrap_or(0), &self.map_label);
                    // Real BL2 lifecycle: Pause `SAVE & QUIT` during live gameplay saves progress on
                    // the current gameplay map and transitions back to the live 3D `Menumap` Main Menu
                    // (lane UNIFIED-BOOT, AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let target_map = crate::pause_movie::FRONT_END_MENU_MAP_NAME.to_string();
                    let target_upk_path = self
                        .cooked_dir
                        .as_deref()
                        .and_then(|dir| {
                            ow_core::install::resolve(dir, &format!("{target_map}.upk"))
                                .ok()
                                .flatten()
                        })
                        .unwrap_or_else(|| PathBuf::from(format!("{target_map}.upk")));
                    let req = MapTransitionRequest {
                        target_map_name: target_map.clone(),
                        target_station_id: target_map,
                        target_display_name: "Main Menu".to_string(),
                        target_upk_path,
                        is_same_map: false,
                    };
                    self.pending_map_transition = Some(req.clone());
                    if let Some(bridge) = self.action_bridge.as_ref() {
                        bridge.set_session_save(save);
                        bridge.set_map_transition(req);
                    }
                }
                self.quit_requested = true;
            }
        }
    }

    /// Transitions out of `Menumap.upk` into live gameplay on `target_map`, exporting a carryover
    /// `PlayerSaveGame` (preserving chosen Vault Hunter class & save state) and publishing a
    /// cross-map [`MapTransitionRequest`] onto [`ActionBridge`] (lane WE-INT; AI-assisted
    /// (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
    pub(super) fn trigger_menumap_live_transition(&mut self, target_map: String) {
        self.reset_echo_menu_audio_for_travel();
        self.entered_live_play = true;
        self.front_end_menu.open = false;
        self.front_end_menu.status_hint = None;
        self.fire = false;
        self.fire_latched = false;
        self.jump = false;
        self.turn = (0, 0);
        self.ads_held = false;
        self.interact_held = false;
        let target_upk_path = self
            .cooked_dir
            .as_deref()
            .and_then(|dir| {
                ow_core::install::resolve(dir, &format!("{target_map}.upk"))
                    .ok()
                    .flatten()
            })
            .unwrap_or_else(|| PathBuf::from(format!("{target_map}.upk")));
        let req = MapTransitionRequest {
            target_map_name: target_map.clone(),
            target_station_id: target_map.clone(),
            target_display_name: target_map.clone(),
            target_upk_path,
            is_same_map: false,
        };
        let carryover = self.export_host_save(self.save_slot_id.unwrap_or(0), &target_map);
        self.pending_map_transition = Some(req.clone());
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_session_save(carryover);
            bridge.set_map_transition(req);
        }
        self.quit_requested = true;
    }

    /// Applies a confirmed [`FrontEndMenuAction`] from keyboard or `Bl2PauseMovieDriver` mouse clicks
    /// (lane WAB-INT / WE-INT, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
    pub(super) fn execute_front_end_action(&mut self, action: FrontEndMenuAction) {
        match action {
            FrontEndMenuAction::ContinueSession { .. } => {
                // Prefer non-empty non-Menumap `save.campaign.current_map` first, then
                // `save.world.last_map_name`, then `DEFAULT_LIVE_PLAY_MAP_NAME` (lane STORY-C3;
                // AI-assisted (Antigravity / Gemini 4 Neon); UNVERIFIED).
                let saved_target_map = self.pending_continue_save.as_ref().and_then(|s| {
                    let camp_map = s.campaign.current_map.trim();
                    if !camp_map.is_empty() && !is_front_end_menu_map(camp_map) {
                        Some(camp_map.to_string())
                    } else {
                        let world_map = s.world.last_map_name.trim();
                        (!world_map.is_empty() && !is_front_end_menu_map(world_map))
                            .then(|| world_map.to_string())
                    }
                });
                if let Some(save) = self.pending_continue_save.take() {
                    self.import_host_save(&save);
                }
                self.pause_menu.class_icon = Some(
                    self.front_end_menu
                        .selected_class
                        .player_list_class_icon_url()
                        .to_string(),
                );
                if is_front_end_menu_map(&self.map_label) {
                    let target_map = saved_target_map
                        .unwrap_or_else(|| DEFAULT_LIVE_PLAY_MAP_NAME.to_string());
                    self.trigger_menumap_live_transition(target_map);
                    return;
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::OpenNewGame => {
                let class = self.front_end_menu.selected_class;
                self.execute_front_end_action(FrontEndMenuAction::StartNewGame { class });
            }
            FrontEndMenuAction::OpenMatchmaking => {
                self.front_end_menu.status_hint = Some(format!(
                    "Matchmaking unavailable ({} mode)",
                    self.front_end_menu.network_mode.label()
                ));
            }
            FrontEndMenuAction::OpenNetworkOptions => {
                self.front_end_menu.page = FrontEndPage::NetworkOptions;
                self.front_end_menu.selected_index = crate::pause_movie::PauseNetworkMode::ALL
                    .iter()
                    .position(|m| *m == self.front_end_menu.network_mode)
                    .unwrap_or(0);
                self.front_end_menu.status_hint = Some(format!(
                    "Network Mode: {}",
                    self.front_end_menu.network_mode.label()
                ));
            }
            FrontEndMenuAction::CycleNetworkMode => {
                let next = self.front_end_menu.cycle_network_mode();
                self.pause_menu.network_icon = Some(next.icon_frame().to_string());
            }
            FrontEndMenuAction::SetNetworkMode { mode } => {
                self.front_end_menu.network_mode = mode;
                self.pause_menu.network_icon = Some(mode.icon_frame().to_string());
                self.front_end_menu.status_hint = Some(format!("Network Mode: {}", mode.label()));
            }
            FrontEndMenuAction::OpenSocial => {
                self.front_end_menu.status_hint =
                    Some("Social / SHiFT services unavailable offline".to_string());
            }
            FrontEndMenuAction::OpenExtras => {
                self.front_end_menu.page = FrontEndPage::Extras;
                self.front_end_menu.selected_index = 0;
                self.front_end_menu.status_hint = Some("OpenWillow Engine — Offline Extras".to_string());
            }
            FrontEndMenuAction::OpenMods => {
                self.front_end_menu.page = FrontEndPage::Mods;
                self.front_end_menu.selected_index = 0;
                let count = self.front_end_menu.loaded_mods_count;
                self.front_end_menu.status_hint = Some(if count == 0 {
                    "No mods loaded (mod_sdk ready)".to_string()
                } else {
                    format!("{count} active mod(s) loaded via mod_sdk")
                });
            }
            FrontEndMenuAction::StartNewGame { class } => {
                // Guarantee `outgoing_front_end.selected_index == NewGame.index()` whenever
                // `StartNewGame` is triggered from `FrontEndPage::Main` (including mouse click,
                // bridge action, or script while `has_saved_session && selected_index == 0`) so
                // `CHARSELECT-EXACT-1::is_fresh_new_game_opening_transition` always distinguishes
                // `NEW GAME` from `CONTINUE` cleanly.
                if self.front_end_menu.page == FrontEndPage::Main {
                    self.front_end_menu.selected_index =
                        crate::pause_movie::FrontEndMenuEntry::NewGame.index();
                }
                self.front_end_menu.new_game_select = false;
                self.pending_continue_save = None;
                self.select_vault_hunter(class);
                self.saved_campaign_state = Some(CampaignSaveState::new_game_opening());
                self.pause_menu.class_icon = Some(class.player_list_class_icon_url().to_string());
                self.saved_skill_allocations.clear();
                self.saved_sanctuary_mission_state = None;
                self.saved_play_time_offset_sec = 0.0;
                self.player_experience = 0;
                if is_front_end_menu_map(&self.map_label) {
                    // Boot straight into Windshear Waste (`Glacial_P`), falling back to
                    // `DEFAULT_LIVE_PLAY_MAP_NAME` ONLY if `cooked_dir` is attached AND
                    // `Glacial_P.upk` is missing on disk (lane STORY-C3, AI-assisted
                    // (Antigravity / Gemini 4 Neon); UNVERIFIED).
                    let target_map = if let Some(cooked) = self.cooked_dir.as_deref() {
                        if ow_core::install::resolve(
                            cooked,
                            &format!("{NEW_GAME_OPENING_MAP_NAME}.upk"),
                        )
                        .ok()
                        .flatten()
                        .is_some()
                        {
                            NEW_GAME_OPENING_MAP_NAME.to_string()
                        } else {
                            DEFAULT_LIVE_PLAY_MAP_NAME.to_string()
                        }
                    } else {
                        NEW_GAME_OPENING_MAP_NAME.to_string()
                    };
                    let opening_profile =
                        crate::loadout::CampaignStartProfile::for_map(&target_map);
                    // Discard any prior sandbox loadout, gear, shield, or backpack items so
                    // `Menumap` -> `NEW GAME` -> `Glacial_P` writes a clean Lv 1 unarmed save.
                    self.loadout = None;
                    self.pending_gun_swap = None;
                    self.inventory.clear_for_new_game(&opening_profile);
                    self.last_equipped_shield_id = None;
                    self.host_base_max_shield = 0.0;
                    self.host_max_shield = 0.0;
                    self.host_shield = 0.0;
                    self.host_shield_delay_timer = 0.0;
                    self.visited_teleporters = vec![target_map.clone()];
                    self.last_travel_station = target_map.clone();
                    self.apply_campaign_start_profile(&opening_profile);
                    self.recompute_equipped_gear_stats(false);
                    self.trigger_menumap_live_transition(target_map);
                    return;
                }
                let current_profile =
                    crate::loadout::CampaignStartProfile::for_map(&self.map_label);
                if current_profile.starts_unarmed || !current_profile.equip_starter_shield {
                    self.loadout = None;
                    self.pending_gun_swap = None;
                    self.inventory.clear_for_new_game(&current_profile);
                    self.last_equipped_shield_id = None;
                    self.host_base_max_shield = 0.0;
                    self.host_max_shield = 0.0;
                    self.host_shield = 0.0;
                    self.host_shield_delay_timer = 0.0;
                }
                self.visited_teleporters = vec![self.map_label.clone()];
                self.last_travel_station = self.map_label.clone();
                self.apply_campaign_start_profile(&current_profile);
                self.recompute_equipped_gear_stats(false);
                if is_early_campaign_story_map(&self.map_label) {
                    self.rebuild_early_campaign_for_current_map();
                }
                self.front_end_menu.open = false;
                self.front_end_menu.status_hint = None;
                self.entered_live_play = true;
                self.fire = false;
                self.fire_latched = false;
                self.jump = false;
                self.turn = (0, 0);
                self.ads_held = false;
                self.interact_held = false;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.request_grab_restore();
                }
            }
            FrontEndMenuAction::OpenSelectCharacter => {
                self.front_end_menu.page = FrontEndPage::SelectCharacter;
                self.front_end_menu.new_game_select = false;
                self.front_end_menu.selected_index = VaultHunterClass::ALL
                    .iter()
                    .position(|c| *c == self.front_end_menu.selected_class)
                    .unwrap_or(0);
            }
            FrontEndMenuAction::SelectVaultHunter { class } => {
                self.select_vault_hunter(class);
                self.pause_menu.class_icon = Some(class.player_list_class_icon_url().to_string());
            }
            FrontEndMenuAction::OpenOptions => {
                self.front_end_menu.page = FrontEndPage::Options;
                self.front_end_menu.new_game_select = false;
                self.front_end_menu.selected_index = 0;
                self.pause_options_menu.set_options(self.user_options);
            }
            FrontEndMenuAction::ToggleFastWarpRespawn => {
                let new_mode = self.host_down.toggle_speed_mode();
                let is_fast = new_mode == RespawnSpeedMode::FastWarp;
                self.front_end_menu.fast_warp_respawn = is_fast;
                self.pause_menu.fast_warp_respawn = is_fast;
            }
            FrontEndMenuAction::BackToMain => {
                if self.front_end_menu.page != FrontEndPage::Main {
                    let _ = self.front_end_menu.back();
                } else {
                    self.front_end_menu.new_game_select = false;
                    self.front_end_menu.status_hint = None;
                }
                self.front_end_menu.move_selection(0);
            }
            FrontEndMenuAction::Quit => {
                self.front_end_menu.open = false;
                // Do not export/overwrite a save slot when quitting straight from the Front-End
                // without ever entering live play; if live play was already entered, `Drop` persists it.
                self.quit_requested = true;
            }
        }
    }

    /// Applies an existing saved character selected inside Track 1's real
    /// `UI_Lobby_LoadCharacter.LoadCharacter` SWF (`[C] Select Character`), updating the active
    /// Vault Hunter podium, Continue save slot, and top-right Party Card cleanly before returning
    /// to `FrontEndPage::Main`.
    pub(super) fn apply_loaded_character_entry(
        &mut self,
        entry: crate::load_character_movie::LoadCharacterEntry,
    ) {
        use crate::load_character_movie::LoadCharacterEntryKind;
        match entry.kind {
            LoadCharacterEntryKind::CreateNew { class } => {
                self.execute_front_end_action(FrontEndMenuAction::StartNewGame { class });
                return;
            }
            LoadCharacterEntryKind::SavedOwsv { slot, save, .. } => {
                let slot_id = slot.unwrap_or(self.front_end_menu.saved_slot_id.max(1));
                self.front_end_menu.saved_slot_id = slot_id;
                self.pending_continue_save = Some(*save);
            }
            LoadCharacterEntryKind::SavedBl2 { path, .. } => {
                match ow_save::bl2_sav::import_bl2_sav_file(&path) {
                    Ok((imported, _summary)) => {
                        self.pending_continue_save = Some(imported);
                    }
                    Err(err) => {
                        eprintln!(
                            "play: failed importing selected BL2 save {}: {err}",
                            path.display()
                        );
                        return;
                    }
                }
            }
        }
        self.select_vault_hunter(entry.class);
        self.front_end_menu.has_saved_session = true;
        self.front_end_menu.selected_class = entry.class;
        self.front_end_menu.saved_character_summary =
            format!("LV {} {}", entry.level.max(1), entry.character_name);
        if !entry.active_mission.trim().is_empty() {
            self.front_end_menu.active_mission_name = entry.active_mission;
        }
        self.pause_menu.class_icon = Some(entry.class.player_list_class_icon_url().to_string());
        self.front_end_menu.page = FrontEndPage::Main;
        self.front_end_menu.selected_index =
            crate::pause_movie::FrontEndMenuEntry::Continue.index();
        self.front_end_menu.status_hint = None;
    }

    /// Executes one vendor buy/sell confirmation (including Crazy Earl's Black Market Eridium SDU
    /// upgrades) and syncs loadout, backpack, ammo caps, grenade cap, and health side effects.
    pub(super) fn confirm_open_vendor(
        &mut self,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
        frame_arms_action: &mut Option<ArmsAction>,
    ) {
        if self.is_open_vendor_black_market() {
            let Some(kind) = self
                .black_market
                .rows
                .get(self.black_market_selected_index)
                .map(|r| r.kind)
            else {
                return;
            };
            match self.black_market.try_purchase(kind, &mut self.player_eridium) {
                Ok(updated) => {
                    let new_cap = updated.current_capacity;
                    let tier = updated.current_tier;
                    let max_tier = updated.max_tier;
                    match kind {
                        BlackMarketSduKind::Backpack => {
                            let target_cap = new_cap as usize;
                            let cur_cap = self.inventory.capacity();
                            if target_cap > cur_cap {
                                let _ = self.inventory.upgrade_capacity(target_cap - cur_cap);
                            }
                        }
                        BlackMarketSduKind::Bank => {}
                        BlackMarketSduKind::Pistol => {
                            let idx = family_index(WeaponFamily::Pistol);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Smg => {
                            let idx = family_index(WeaponFamily::Smg);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::AssaultRifle => {
                            let idx = family_index(WeaponFamily::AssaultRifle);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Shotgun => {
                            let idx = family_index(WeaponFamily::Shotgun);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Sniper => {
                            let idx = family_index(WeaponFamily::SniperRifle);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::RocketLauncher => {
                            let idx = family_index(WeaponFamily::Launcher);
                            self.ammo_caps[idx] = self.ammo_caps[idx].max(new_cap as i32);
                        }
                        BlackMarketSduKind::Grenade => {
                            self.grenade_max = self.grenade_max.max(new_cap);
                            self.inventory.set_grenades(
                                i32::try_from(self.grenade_count).unwrap_or(0),
                                i32::try_from(self.grenade_max).unwrap_or(3),
                            );
                        }
                    }
                    let msg = format!(
                        "Purchased {} (Tier {tier}/{max_tier} -> {new_cap} {})",
                        kind.display_name(),
                        kind.unit_label()
                    );
                    self.black_market_toast = Some((msg.clone(), false));
                    frame_world_audio_cues.push(WorldAudioCue::VendorBuy);
                    {
                        let mut stats = self.stats.borrow_mut();
                        stats.interact_uses = stats.interact_uses.saturating_add(1);
                    }
                    if self.echo {
                        println!(
                            "black market: {msg} (eridium: {})",
                            self.player_eridium
                        );
                    }
                }
                Err(BlackMarketPurchaseError::InsufficientEridium {
                    required,
                    available,
                }) => {
                    self.black_market_toast = Some((
                        format!("Need {required} Eridium (have {available})"),
                        true,
                    ));
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
                Err(BlackMarketPurchaseError::AlreadyMaxed) => {
                    self.black_market_toast = Some((
                        format!("{} already maxed", kind.display_name()),
                        true,
                    ));
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
                Err(BlackMarketPurchaseError::UnknownUpgrade) => {
                    frame_world_audio_cues.push(WorldAudioCue::VendorDenied);
                }
            }
            return;
        }
        let hp_before = self.host_health;
        let prev_bb_len = self.vendors.buy_back_entries().len();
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
        if let Some(outcome) = self.vendors.confirm(&mut ctx) {
            self.sync_vendor_buyback_stack_delta(prev_bb_len);
            frame_world_audio_cues.push(outcome.audio_cue);
            if outcome.succeeded {
                let mut stats = self.stats.borrow_mut();
                stats.interact_uses = stats.interact_uses.saturating_add(1);
            }
            if outcome.loadout_changed {
                self.sync_loadout_mutation(frame_arms_action);
            }
            if let Some(fam) = outcome.ammo_family_refilled {
                self.apply_ammo_reserve_to_loadout(fam);
            }
            if outcome.health_changed {
                let gained = (self.host_health - hp_before).max(0.0);
                self.host_heal_bonus = (self.host_heal_bonus + gained).min(self.host_max_health);
                let hp = self.host_health;
                let max_hp = self.host_max_health;
                if let Some(hud) = self.last_hud.as_mut() {
                    hud.health = Some(hp);
                    hud.max_health = Some(max_hp);
                }
            }
            if self.echo {
                println!(
                    "vendor: {} (wallet: ${}, eridium: {})",
                    outcome.toast, self.player_money, self.player_eridium
                );
            }
        }
    }

    /// Applies pending Quick-Change customizations (`#1402`), stores the applied head/skin/name
    /// for OWSV save persistence (`export_host_save`), and unlocks the chosen head/skin in the
    /// cross-character `profile.owpf` store (`UNVERIFIED` host stand-in).
    pub fn apply_and_persist_quick_change(
        &mut self,
    ) -> Option<QuickChangeApplyResult> {
        if self.is_live_quick_change_modal_open() {
            return match self.execute_quick_change_action(QuickChangeMenuAction::Apply) {
                QuickChangeMenuOutcome::Applied(res) => Some(res),
                _ => None,
            };
        }
        let result = self.quick_change_apply()?;
        let default_name = self.front_end_menu.selected_class.display_name();
        let custom_name = (!result.player_name.trim().is_empty()
            && !result.player_name.eq_ignore_ascii_case(default_name))
        .then(|| result.player_name.clone());
        self.set_applied_quick_change_customization(
            custom_name,
            result.head_name.clone(),
            result.skin_name.clone(),
        );
        let mut profile = self.player_profile_snapshot();
        if !result.head_name.trim().is_empty() {
            let _ = profile.unlock_cosmetic(&result.head_name);
        }
        if !result.skin_name.trim().is_empty() {
            let _ = profile.unlock_cosmetic(&result.skin_name);
        }
        self.attach_player_profile(profile);
        Some(result)
    }

    // -----------------------------------------------------------------------------------------
    // Wave 32: Live Quick-Change Station Menu & Level-Scaled Respec Controller (`UNVERIFIED`)
    //
    // AI-assisted (Antigravity / Gemini Helium).
    //
    // Keyed by `Rc::as_ptr(&self.mission_turn_in) as usize` with `Weak` owner pruning so
    // `PlayWorld` stays move-safe and requires zero field changes to `play/mod.rs`.
    // -----------------------------------------------------------------------------------------

    #[inline]
    fn quick_change_ui_key(&self) -> usize {
        Rc::as_ptr(&self.mission_turn_in) as usize
    }

    fn is_live_quick_change_modal_open(&self) -> bool {
        let key = self.quick_change_ui_key();
        QUICK_CHANGE_UI_STATE_MAP.with(|map| {
            let guard = map.borrow();
            guard
                .get(&key)
                .is_some_and(|e| e.is_live_for(&self.mission_turn_in) && e.session.is_some())
        })
    }

    fn build_quick_change_character_entry(
        class: VaultHunterClass,
        applied_head: &str,
        applied_skin: &str,
    ) -> (CharacterSelectEntry, usize, usize) {
        let state = CharacterSelectState::synthetic_default();
        let mut entry = state
            .characters
            .iter()
            .find(|e| e.class == class)
            .cloned()
            .unwrap_or_else(|| CharacterSelectEntry {
                class,
                character_name: class.display_name().to_string(),
                class_name: class.display_name().to_string(),
                action_skill_description: "Action Skill".to_string(),
                combat_style_description: "Vault Hunter".to_string(),
                portrait_swf_url: class.player_list_class_icon_url().to_string(),
                heads: vec![CustomizationOption {
                    display_name: "Default Head".to_string(),
                    package_path: None,
                    is_default: true,
                }],
                skins: vec![CustomizationOption {
                    display_name: "Default Skin".to_string(),
                    package_path: None,
                    is_default: true,
                }],
            });
        entry.character_name = class.display_name().to_string();

        let match_or_append = |opts: &mut Vec<CustomizationOption>, saved: &str| -> usize {
            let trimmed = saved.trim();
            if trimmed.is_empty() {
                return 0;
            }
            if let Some(pos) = opts.iter().position(|o| {
                o.display_name.eq_ignore_ascii_case(trimmed)
                    || o.package_path
                        .as_deref()
                        .and_then(|p| p.file_stem())
                        .and_then(|s| s.to_str())
                        .is_some_and(|stem| stem.eq_ignore_ascii_case(trimmed))
            }) {
                return pos;
            }
            let idx = opts.len();
            opts.push(CustomizationOption {
                display_name: trimmed.to_string(),
                package_path: None,
                is_default: false,
            });
            idx
        };

        let head_idx = match_or_append(&mut entry.heads, applied_head);
        let skin_idx = match_or_append(&mut entry.skins, applied_skin);
        (entry, head_idx, skin_idx)
    }

    fn sync_quick_change_modal_bridge_on_close(&self) {
        if let Some(bridge) = self.action_bridge.as_ref() {
            let other_modal_open = self.pause_menu.open
                || self.fast_travel_menu.open
                || self.vendors.is_open()
                || self.inventory.is_open()
                || self.front_end_menu.open;
            if !other_modal_open {
                bridge.set_modal_open(false);
            }
        }
    }

    fn request_quick_change_grab_restore_if_playable(&self) {
        self.sync_quick_change_modal_bridge_on_close();
        if self.host_down.phase() == DownPhase::Alive
            && !self.is_in_respawn_cinematic()
            && !self.pause_menu.open
            && !self.fast_travel_menu.open
            && !self.vendors.is_open()
            && !self.inventory.is_open()
            && !self.front_end_menu.open
            && let Some(bridge) = self.action_bridge.as_ref()
        {
            bridge.request_grab_restore();
        }
    }

    /// Number of live per-world Wave 32 Quick-Change side-table entries after pruning dead `Weak`
    /// owners (`UNVERIFIED` diagnostic helper).
    pub fn live_quick_change_ui_state_entries() -> usize {
        QUICK_CHANGE_UI_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, entry| entry.owner.strong_count() > 0);
            guard.len()
        })
    }

    /// Opens the live Quick-Change Station modal for `station_name` (Liar's Berg, Sanctuary, etc.).
    ///
    /// Returns `false` if the player is currently downed/dead/respawning or inside the front-end
    /// title shell. Otherwise closes mutually exclusive menus (`Inventory`, `Vendor`, `FastTravel`,
    /// `Pause`), seeds Head/Skin/Name from active customization state, filters cosmetics against
    /// `profile.owpf`, emits `PlayAudioCue::QuickChangeChime`, and shows a status toast
    /// (`UNVERIFIED` host stand-in).
    pub fn open_quick_change_menu(&mut self, station_name: &str) -> bool {
        if self.host_down.phase() != DownPhase::Alive
            || self.is_in_respawn_cinematic()
            || self.front_end_menu.open
        {
            return false;
        }

        if self.inventory.is_open() {
            let _ = self.inventory.close();
        }
        if self.vendors.is_open() {
            let _ = self.vendors.close();
        }
        self.fast_travel_menu.open = false;
        self.fast_travel_menu.status_note = None;
        self.pause_menu.open = false;
        self.pause_menu.status_note = None;
        // Ensure any parallel wave17 session stays cleanly superseded.
        let _ = self.quick_change_cancel();

        let resolved_station = resolve_quick_change_station_name(&self.map_label, Some(station_name));
        let class = self.front_end_menu.selected_class;
        let applied = self.applied_quick_change_customization();
        let (entry, head_idx, skin_idx) =
            Self::build_quick_change_character_entry(class, &applied.head_id, &applied.skin_id);
        let initial_name = applied
            .custom_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| class.display_name());
        let spent_points: u32 = self
            .saved_skill_allocations
            .iter()
            .map(|a| u32::from(a.grade))
            .sum();

        let mut session = QuickChangeSession::from_entry(
            resolved_station.clone(),
            entry,
            initial_name,
            head_idx,
            skin_idx,
            self.player_money,
            spent_points,
            self.saved_skill_points_unspent,
        );

        let profile = self.player_profile_snapshot();
        if !profile.unlocked_cosmetics.is_empty() {
            let mut unlocked: std::collections::BTreeSet<String> =
                profile.unlocked_cosmetics.iter().cloned().collect();
            if !applied.head_id.trim().is_empty() {
                unlocked.insert(applied.head_id.clone());
            }
            if !applied.skin_id.trim().is_empty() {
                unlocked.insert(applied.skin_id.clone());
            }
            session.set_unlocked_cosmetics(Some(unlocked.clone()), Some(unlocked));
        }

        let key = self.quick_change_ui_key();
        let handle = self.mission_turn_in.clone();
        QUICK_CHANGE_UI_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            guard.insert(
                key,
                QuickChangeUiEntry {
                    owner: Rc::downgrade(&handle),
                    session: Some(session),
                    respec_confirm_pending: false,
                    status_note: Some(format!("QUICK-CHANGE: {resolved_station}")),
                    status_is_error: false,
                },
            );
        });

        self.push_audio_cue(PlayAudioCue::QuickChangeChime);
        self.set_status_toast(format!("QUICK-CHANGE: {resolved_station}"));
        if let Some(bridge) = self.action_bridge.as_ref() {
            bridge.set_modal_open(true);
        }
        true
    }

    /// Opens the live Quick-Change Station modal using the canonical station label for the
    /// current map (`SouthernShelf_P` -> Liar's Berg, `Sanctuary_P` -> Sanctuary, etc.).
    pub fn open_quick_change_for_map(&mut self, station_hint: Option<&str>) -> bool {
        let name = resolve_quick_change_station_name(&self.map_label, station_hint);
        self.open_quick_change_menu(&name)
    }

    /// Interaction entry point for a world Quick-Change Station interactable (`[E] Customize`).
    pub fn try_interact_quick_change_station(&mut self, station_name: &str) -> bool {
        self.open_quick_change_menu(station_name)
    }

    /// Returns `true` when either the Wave 32 live Quick-Change modal or the legacy `wave17`
    /// Quick-Change session is open.
    pub fn is_quick_change_menu_open(&self) -> bool {
        self.is_live_quick_change_modal_open() || self.is_quick_change_open()
    }

    /// Returns `true` while Quick-Change holds modal input lock (parity with Pause/Vendor/Fast Travel).
    pub fn quick_change_modal_locked(&self) -> bool {
        self.is_quick_change_menu_open() && self.fly.is_none()
    }

    /// Returns `true` while Quick-Change requests a free unlocked mouse cursor for UI clicks.
    pub fn quick_change_wants_mouse_cursor(&self) -> bool {
        self.quick_change_modal_locked()
    }

    /// Returns an immutable [`QuickChangeMenuView`] snapshot for overlay rendering and tests.
    pub fn quick_change_menu_view(&self) -> Option<QuickChangeMenuView> {
        let key = self.quick_change_ui_key();
        let spent_live: u32 = self
            .saved_skill_allocations
            .iter()
            .map(|a| u32::from(a.grade))
            .sum();
        let player_level = self.player_level.clamp(MIN_LEVEL, MAX_LEVEL);
        let (_, respec_cost) = compute_respec_refund(spent_live, player_level);
        let can_respec = spent_live > 0 && self.player_money >= respec_cost;
        let modal_locked = self.fly.is_none();

        QUICK_CHANGE_UI_STATE_MAP.with(|map| {
            let guard = map.borrow();
            let entry = guard
                .get(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))?;
            let qc = entry.session.as_ref()?;
            let heads = qc
                .entry
                .heads
                .iter()
                .enumerate()
                .map(|(index, opt)| QuickChangeOptionView {
                    index,
                    display_name: opt.display_name.clone(),
                    is_default: opt.is_default,
                    unlocked: qc.is_head_unlocked(index),
                    selected: index == qc.preview_head_index,
                })
                .collect();
            let skins = qc
                .entry
                .skins
                .iter()
                .enumerate()
                .map(|(index, opt)| QuickChangeOptionView {
                    index,
                    display_name: opt.display_name.clone(),
                    is_default: opt.is_default,
                    unlocked: qc.is_skin_unlocked(index),
                    selected: index == qc.preview_skin_index,
                })
                .collect();
            let preview_head_name = qc
                .preview_head()
                .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
            let preview_skin_name = qc
                .preview_skin()
                .map_or_else(|| "Default".to_string(), |o| o.display_name.clone());
            Some(QuickChangeMenuView {
                open: true,
                station_name: qc.station_name.clone(),
                class: qc.entry.class,
                active_tab: qc.active_tab,
                preview_head_index: qc.preview_head_index,
                committed_head_index: qc.committed_head_index,
                preview_head_name,
                preview_skin_index: qc.preview_skin_index,
                committed_skin_index: qc.committed_skin_index,
                preview_skin_name,
                heads,
                skins,
                draft_name: qc.draft_name.clone(),
                committed_name: qc.committed_name.clone(),
                player_level,
                cash: self.player_money,
                spent_skill_points: spent_live,
                available_skill_points: self.saved_skill_points_unspent,
                respec_cost,
                can_respec,
                respec_confirm_pending: entry.respec_confirm_pending,
                total_respecs_performed: qc.total_respecs_performed,
                has_pending_changes: qc.has_pending_changes(),
                status_note: entry.status_note.clone(),
                status_is_error: entry.status_is_error,
                modal_locked,
                wants_mouse_cursor: modal_locked,
            })
        })
    }

    /// Executes a [`QuickChangeMenuAction`] against the live Quick-Change modal, enforcing
    /// unlocked-cosmetic checks, level-scaled Skill Respec guards (zero spent points and
    /// insufficient cash), immediate customization commit + `profile.owpf` unlock, and clean
    /// mouse-grab restore (`UNVERIFIED` host stand-in).
    pub fn execute_quick_change_action(
        &mut self,
        action: QuickChangeMenuAction,
    ) -> QuickChangeMenuOutcome {
        if !self.is_live_quick_change_modal_open() {
            return QuickChangeMenuOutcome::Ignored;
        }
        // Never allow interaction while dead/downed/respawning.
        if self.tick_quick_change_death_guard() {
            return QuickChangeMenuOutcome::Cancelled;
        }

        let key = self.quick_change_ui_key();
        match action {
            QuickChangeMenuAction::Escape => {
                let confirm_pending = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    map.borrow()
                        .get(&key)
                        .is_some_and(|e| e.is_live_for(&self.mission_turn_in) && e.respec_confirm_pending)
                });
                if confirm_pending {
                    self.execute_quick_change_action(QuickChangeMenuAction::CancelRespec)
                } else {
                    self.execute_quick_change_action(QuickChangeMenuAction::Cancel)
                }
            }
            QuickChangeMenuAction::SetTab(tab) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    if let Some(qc) = entry.session.as_mut() {
                        qc.set_tab(tab);
                        entry.respec_confirm_pending = false;
                        return true;
                    }
                    false
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::CycleTab(delta) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    if let Some(qc) = entry.session.as_mut() {
                        qc.cycle_tab(delta);
                        entry.respec_confirm_pending = false;
                        return true;
                    }
                    false
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::CycleHead(delta) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    let Some(qc) = entry.session.as_mut() else {
                        return false;
                    };
                    let ok = qc.cycle_head(delta);
                    if ok && let Some(opt) = qc.preview_head() {
                        entry.status_note = Some(format!("HEAD: {}", opt.display_name));
                        entry.status_is_error = false;
                    }
                    ok
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::SelectHead(idx) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    let Some(qc) = entry.session.as_mut() else {
                        return false;
                    };
                    let ok = qc.select_head(idx);
                    if ok && let Some(opt) = qc.preview_head() {
                        entry.status_note = Some(format!("HEAD: {}", opt.display_name));
                        entry.status_is_error = false;
                    } else if idx < qc.entry.heads.len() && !qc.is_head_unlocked(idx) {
                        entry.status_note = Some("HEAD LOCKED".to_string());
                        entry.status_is_error = true;
                    }
                    ok
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::CycleSkin(delta) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    let Some(qc) = entry.session.as_mut() else {
                        return false;
                    };
                    let ok = qc.cycle_skin(delta);
                    if ok && let Some(opt) = qc.preview_skin() {
                        entry.status_note = Some(format!("SKIN: {}", opt.display_name));
                        entry.status_is_error = false;
                    }
                    ok
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::SelectSkin(idx) => {
                let changed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    let Some(qc) = entry.session.as_mut() else {
                        return false;
                    };
                    let ok = qc.select_skin(idx);
                    if ok && let Some(opt) = qc.preview_skin() {
                        entry.status_note = Some(format!("SKIN: {}", opt.display_name));
                        entry.status_is_error = false;
                    } else if idx < qc.entry.skins.len() && !qc.is_skin_unlocked(idx) {
                        entry.status_note = Some("SKIN LOCKED".to_string());
                        entry.status_is_error = true;
                    }
                    ok
                });
                if changed {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::SetName(raw) => {
                let ok = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    if let Some(qc) = entry.session.as_mut() {
                        qc.set_draft_name(&raw);
                        entry.status_is_error = false;
                        return true;
                    }
                    false
                });
                if ok {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::PushNameChar(ch) => {
                let ok = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                        .and_then(|e| e.session.as_mut())
                        .is_some_and(|qc| qc.push_name_char(ch))
                });
                if ok {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::BackspaceName => {
                let ok = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                        .and_then(|e| e.session.as_mut())
                        .is_some_and(QuickChangeSession::backspace_name)
                });
                if ok {
                    QuickChangeMenuOutcome::Updated
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
            QuickChangeMenuAction::RevertPreview => {
                QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    if let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    {
                        if let Some(qc) = entry.session.as_mut() {
                            qc.revert_preview();
                        }
                        entry.respec_confirm_pending = false;
                        entry.status_note = Some("Preview reverted".to_string());
                        entry.status_is_error = false;
                    }
                });
                QuickChangeMenuOutcome::Updated
            }
            QuickChangeMenuAction::RequestRespec => {
                let spent_points: u32 = self
                    .saved_skill_allocations
                    .iter()
                    .map(|a| u32::from(a.grade))
                    .sum();
                let level = self.player_level.clamp(MIN_LEVEL, MAX_LEVEL);
                let (refunded, cost) = compute_respec_refund(spent_points, level);
                if refunded == 0 {
                    let msg = "No skill points invested to respec".to_string();
                    QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                        let mut guard = map.borrow_mut();
                        if let Some(entry) = guard
                            .get_mut(&key)
                            .filter(|e| e.is_live_for(&self.mission_turn_in))
                        {
                            entry.respec_confirm_pending = false;
                            entry.status_note = Some(msg.clone());
                            entry.status_is_error = true;
                        }
                    });
                    self.push_audio_cue(PlayAudioCue::VendorDenied);
                    self.set_status_toast(msg);
                    return QuickChangeMenuOutcome::RespecDenied {
                        reason: QuickChangeRespecDenyReason::ZeroSpentPoints,
                        cost: 0,
                        player_cash: self.player_money,
                    };
                }
                if self.player_money < cost {
                    let msg = format!("Need ${cost} to respec (have ${})", self.player_money);
                    QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                        let mut guard = map.borrow_mut();
                        if let Some(entry) = guard
                            .get_mut(&key)
                            .filter(|e| e.is_live_for(&self.mission_turn_in))
                        {
                            entry.respec_confirm_pending = false;
                            entry.status_note = Some(msg.clone());
                            entry.status_is_error = true;
                        }
                    });
                    self.push_audio_cue(PlayAudioCue::VendorDenied);
                    self.set_status_toast(msg);
                    return QuickChangeMenuOutcome::RespecDenied {
                        reason: QuickChangeRespecDenyReason::InsufficientCash,
                        cost,
                        player_cash: self.player_money,
                    };
                }
                let unit = if refunded == 1 { "point" } else { "points" };
                let msg = format!("Respec {refunded} {unit} for ${cost}? [Enter] Confirm / [Esc] Cancel");
                QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    if let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    {
                        entry.respec_confirm_pending = true;
                        entry.status_note = Some(msg.clone());
                        entry.status_is_error = false;
                    }
                });
                self.set_status_toast(msg);
                QuickChangeMenuOutcome::RespecConfirmRequested {
                    cost,
                    spent_points: refunded,
                }
            }
            QuickChangeMenuAction::CancelRespec => {
                QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    if let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    {
                        entry.respec_confirm_pending = false;
                        entry.status_note = Some("Respec cancelled".to_string());
                        entry.status_is_error = false;
                    }
                });
                QuickChangeMenuOutcome::RespecConfirmCancelled
            }
            QuickChangeMenuAction::ConfirmRespec => {
                let spent_points: u32 = self
                    .saved_skill_allocations
                    .iter()
                    .map(|a| u32::from(a.grade))
                    .sum();
                let level = self.player_level.clamp(MIN_LEVEL, MAX_LEVEL);
                let (refunded, cost) = compute_respec_refund(spent_points, level);
                if refunded == 0 {
                    let msg = "No skill points invested to respec".to_string();
                    QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                        let mut guard = map.borrow_mut();
                        if let Some(entry) = guard
                            .get_mut(&key)
                            .filter(|e| e.is_live_for(&self.mission_turn_in))
                        {
                            entry.respec_confirm_pending = false;
                            entry.status_note = Some(msg.clone());
                            entry.status_is_error = true;
                        }
                    });
                    self.push_audio_cue(PlayAudioCue::VendorDenied);
                    self.set_status_toast(msg);
                    return QuickChangeMenuOutcome::RespecDenied {
                        reason: QuickChangeRespecDenyReason::ZeroSpentPoints,
                        cost: 0,
                        player_cash: self.player_money,
                    };
                }
                if self.player_money < cost {
                    let msg = format!("Need ${cost} to respec (have ${})", self.player_money);
                    QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                        let mut guard = map.borrow_mut();
                        if let Some(entry) = guard
                            .get_mut(&key)
                            .filter(|e| e.is_live_for(&self.mission_turn_in))
                        {
                            entry.respec_confirm_pending = false;
                            entry.status_note = Some(msg.clone());
                            entry.status_is_error = true;
                        }
                    });
                    self.push_audio_cue(PlayAudioCue::VendorDenied);
                    self.set_status_toast(msg);
                    return QuickChangeMenuOutcome::RespecDenied {
                        reason: QuickChangeRespecDenyReason::InsufficientCash,
                        cost,
                        player_cash: self.player_money,
                    };
                }

                // Deduct level-scaled cash fee safely, clear invested ranks, refund all spent points,
                // and recompute live Maya skill modifiers + action-skill runtime profile.
                self.player_money = self.player_money.saturating_sub(cost);
                self.saved_skill_allocations.clear();
                self.saved_skill_points_unspent =
                    self.saved_skill_points_unspent.saturating_add(refunded);
                let _ = self.sync_skill_modifiers_from_allocations();
                if let Some(bridge) = self.action_bridge.as_ref() {
                    bridge.set_skill_allocations_to_ui(self.player_level, Vec::new());
                }

                let outcome = SkillRespecOutcome {
                    applied: true,
                    cost,
                    new_cash: self.player_money,
                    refunded_points: refunded,
                    new_available_points: self.saved_skill_points_unspent,
                };
                let msg = format!("SKILLS RESPEC'D (+{refunded} pts, -${cost})");
                QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    if let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    {
                        entry.respec_confirm_pending = false;
                        entry.status_note = Some(msg.clone());
                        entry.status_is_error = false;
                        if let Some(qc) = entry.session.as_mut() {
                            qc.cash = self.player_money;
                            qc.spent_skill_points = 0;
                            qc.available_skill_points = self.saved_skill_points_unspent;
                            qc.total_respecs_performed =
                                qc.total_respecs_performed.saturating_add(1);
                        }
                    }
                });
                self.push_audio_cue(PlayAudioCue::SkillRespecWhoosh);
                self.set_status_toast(msg);
                QuickChangeMenuOutcome::RespecApplied(outcome)
            }
            QuickChangeMenuAction::Apply => {
                let Some(result) = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let entry = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))?;
                    entry.respec_confirm_pending = false;
                    let mut qc = entry.session.take()?;
                    Some(qc.apply())
                }) else {
                    return QuickChangeMenuOutcome::Ignored;
                };

                let default_name = self.front_end_menu.selected_class.display_name();
                let custom_name = (!result.player_name.trim().is_empty()
                    && !result.player_name.eq_ignore_ascii_case(default_name))
                .then(|| result.player_name.clone());
                self.set_applied_quick_change_customization(
                    custom_name,
                    result.head_name.clone(),
                    result.skin_name.clone(),
                );
                let mut profile = self.player_profile_snapshot();
                if !result.head_name.trim().is_empty() {
                    let _ = profile.unlock_cosmetic(&result.head_name);
                }
                if !result.skin_name.trim().is_empty() {
                    let _ = profile.unlock_cosmetic(&result.skin_name);
                }
                self.attach_player_profile(profile);

                self.push_audio_cue(PlayAudioCue::QuickChangeChime);
                self.set_status_toast(format!("QUICK-CHANGE APPLIED: {}", result.player_name));
                self.request_quick_change_grab_restore_if_playable();
                QuickChangeMenuOutcome::Applied(result)
            }
            QuickChangeMenuAction::Cancel => {
                let closed = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
                    let mut guard = map.borrow_mut();
                    let Some(entry) = guard
                        .get_mut(&key)
                        .filter(|e| e.is_live_for(&self.mission_turn_in))
                    else {
                        return false;
                    };
                    entry.respec_confirm_pending = false;
                    if let Some(mut qc) = entry.session.take() {
                        qc.cancel();
                        true
                    } else {
                        false
                    }
                });
                if closed {
                    self.request_quick_change_grab_restore_if_playable();
                    QuickChangeMenuOutcome::Cancelled
                } else {
                    QuickChangeMenuOutcome::Ignored
                }
            }
        }
    }

    /// Applies pending Quick-Change customizations immediately, unlocks cosmetics in `profile.owpf`,
    /// closes the station, restores mouse grab, and exports an updated [`PlayerSaveGame`].
    pub fn apply_quick_change_and_save(
        &mut self,
        slot_id: u32,
    ) -> Option<(QuickChangeApplyResult, PlayerSaveGame)> {
        let result = match self.execute_quick_change_action(QuickChangeMenuAction::Apply) {
            QuickChangeMenuOutcome::Applied(res) => res,
            _ => return None,
        };
        let save = self.export_host_save(slot_id, &self.map_label);
        Some((result, save))
    }

    /// Handles `[Esc]` while Quick-Change is open: dismisses a pending Respec confirm modal first,
    /// otherwise reverts unapplied previews, closes Quick-Change, and restores mouse grab.
    pub fn handle_quick_change_escape(&mut self) -> bool {
        if !self.is_live_quick_change_modal_open() {
            return self.quick_change_cancel();
        }
        !matches!(
            self.execute_quick_change_action(QuickChangeMenuAction::Escape),
            QuickChangeMenuOutcome::Ignored
        )
    }

    /// Force-closes any open Quick-Change session during travel, death, or mutually-exclusive menu
    /// transitions, reverting unapplied previews and never leaving modal lock stuck open.
    pub fn force_close_quick_change_for_transition_or_death(&mut self) -> bool {
        let key = self.quick_change_ui_key();
        let closed_modal = QUICK_CHANGE_UI_STATE_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            let Some(entry) = guard
                .get_mut(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))
            else {
                return false;
            };
            entry.respec_confirm_pending = false;
            if let Some(mut qc) = entry.session.take() {
                qc.cancel();
                true
            } else {
                false
            }
        });
        let closed_legacy = self.quick_change_cancel();
        if closed_modal || closed_legacy {
            self.sync_quick_change_modal_bridge_on_close();
        }
        closed_modal || closed_legacy
    }

    /// Closes Quick-Change immediately if the player entered FFYL, died, or started respawning.
    pub fn tick_quick_change_death_guard(&mut self) -> bool {
        if !self.is_quick_change_menu_open() {
            return false;
        }
        if self.host_down.phase() != DownPhase::Alive || self.is_in_respawn_cinematic() {
            return self.force_close_quick_change_for_transition_or_death();
        }
        false
    }

    /// Handles the `[Delete]` Sell All Trash action while a non-Black-Market vending machine is
    /// open, delegating to [`Self::sell_all_trash_to_active_vendor`] (which credits cash, appends
    /// Buyback entries, updates the status toast, and queues `PlayAudioCue::VendorSell` or
    /// `PlayAudioCue::VendorDenied`; `UNVERIFIED`).
    pub fn handle_vendor_sell_trash_key(
        &mut self,
    ) -> Option<crate::vendor_movie::VendorSellTrashOutcome> {
        if !self.vendors.is_open() || self.is_open_vendor_black_market() {
            return None;
        }
        let outcome = self.sell_all_trash_to_active_vendor()?;
        if outcome.succeeded {
            let mut stats = self.stats.borrow_mut();
            stats.interact_uses = stats.interact_uses.saturating_add(1);
        }
        if self.echo {
            println!(
                "vendor: {} (wallet: ${}, eridium: {})",
                outcome.toast, self.player_money, self.player_eridium
            );
        }
        Some(outcome)
    }

    /// Opens the nearest vending machine to Maya regardless of distance (used by `vendor_open` play scripts).
    pub(super) fn open_nearest_vendor(&mut self, frame_world_audio_cues: &mut Vec<WorldAudioCue>) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let nearest = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        if let Some(idx) = nearest {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            let _ = self.force_close_quick_change_for_transition_or_death();
            if let Some(cue) = self.vendors.open_index(idx) {
                self.black_market_selected_index = 0;
                self.black_market_toast = None;
                frame_world_audio_cues.push(cue);
            }
        }
    }

    /// Opens the nearest vending machine matching `kind` to Maya regardless of distance,
    /// falling back to the nearest machine of any kind (used by `vendor_open_weapons` / `vendor_open_health` scripts).
    pub(super) fn open_nearest_vendor_of_kind(
        &mut self,
        kind: ow_mission::vendors::ShopKind,
        frame_world_audio_cues: &mut Vec<WorldAudioCue>,
    ) {
        if self.vendors.is_empty() {
            return;
        }
        let loc = self.mover.location;
        let dist_sq = |p: [f32; 3]| {
            let dx = f64::from(p[0]) - loc[0];
            let dy = f64::from(p[1]) - loc[1];
            let dz = f64::from(p[2]) - loc[2];
            dx * dx + dy * dy + dz * dz
        };
        let matching_idx = self
            .vendors
            .machines()
            .iter()
            .enumerate()
            .filter(|(_, m)| m.kind == kind)
            .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
            .map(|(idx, _)| idx);
        let chosen = matching_idx.or_else(|| {
            self.vendors
                .machines()
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| dist_sq(a.location).total_cmp(&dist_sq(b.location)))
                .map(|(idx, _)| idx)
        });
        if let Some(idx) = chosen {
            if self.inventory.is_open() {
                let _ = self.inventory.close();
            }
            self.pause_menu.open = false;
            self.fast_travel_menu.open = false;
            let _ = self.force_close_quick_change_for_transition_or_death();
            if let Some(cue) = self.vendors.open_index(idx) {
                self.black_market_selected_index = 0;
                self.black_market_toast = None;
                frame_world_audio_cues.push(cue);
            }
        }
    }

}

struct QuickChangeUiEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    session: Option<QuickChangeSession>,
    respec_confirm_pending: bool,
    status_note: Option<String>,
    status_is_error: bool,
}

impl QuickChangeUiEntry {
    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }
}

thread_local! {
    static QUICK_CHANGE_UI_STATE_MAP: RefCell<BTreeMap<usize, QuickChangeUiEntry>> =
        const { RefCell::new(BTreeMap::new()) };
    static ECHO_AUDIO_TRANSITION_MAP: RefCell<BTreeMap<usize, EchoAudioTransitionEntry>> =
        const { RefCell::new(BTreeMap::new()) };
}

/// Edge-triggered visibility tracker for ECHO `StatusMenu` open/close audio feedback
/// (`PlayAudioCue::EchoOpen` on `closed -> open`, `PlayAudioCue::EchoClose` on `open -> closed`,
/// zero re-fire on `open -> open` tab switches across `Tab`/`I`/`K`/`M`/`L`/`B`, and silent reset
/// on map travel/reload; `UNVERIFIED` host transition cadence).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct EchoMenuAudioTracker {
    last_open: bool,
    last_tab: StatusMenuTab,
}

impl EchoMenuAudioTracker {
    /// Creates a closed tracker initialized on the default [`StatusMenuTab::Inventory`] tab.
    pub const fn new() -> Self {
        Self {
            last_open: false,
            last_tab: StatusMenuTab::Inventory,
        }
    }

    /// Current tracked ECHO `StatusMenu` open visibility.
    pub const fn is_open(&self) -> bool {
        self.last_open
    }

    /// Most recently observed ECHO `StatusMenu` tab.
    pub const fn last_tab(&self) -> StatusMenuTab {
        self.last_tab
    }

    /// Evaluates one visibility/tab state sample (`UNVERIFIED` host transition cadence):
    /// - `closed -> open`: returns `Some(PlayAudioCue::EchoOpen)`
    /// - `open -> closed`: returns `Some(PlayAudioCue::EchoClose)`
    /// - `open -> open` (including switching between `MissionLog`/`Map`/`Inventory`/`Skills`/`BadassRank`
    ///   tabs while already open): returns `None` (NEVER re-fires `EchoOpen`)
    /// - `closed -> closed`: returns `None`
    pub fn update(
        &mut self,
        is_open: bool,
        active_tab: StatusMenuTab,
    ) -> Option<PlayAudioCue> {
        let prev_open = self.last_open;
        self.last_open = is_open;
        self.last_tab = active_tab;
        match (prev_open, is_open) {
            (false, true) => Some(PlayAudioCue::EchoOpen),
            (true, false) => Some(PlayAudioCue::EchoClose),
            _ => None,
        }
    }

    /// Resets tracked visibility silently on map travel or reload so the next ECHO open emits
    /// `PlayAudioCue::EchoOpen` without emitting a stale `EchoClose` during level unload.
    pub fn reset_for_map_travel(&mut self) {
        self.last_open = false;
        self.last_tab = StatusMenuTab::Inventory;
    }
}

struct EchoAudioTransitionEntry {
    owner: std::rc::Weak<RefCell<crate::missions_movie::MissionTurnInState>>,
    tracker: EchoMenuAudioTracker,
}

impl EchoAudioTransitionEntry {
    fn is_live_for(&self, handle: &MissionTurnInHandle) -> bool {
        self.owner.strong_count() > 0 && std::ptr::eq(self.owner.as_ptr(), Rc::as_ptr(handle))
    }
}

/// Applies ordered [`StatusMenuAction`] commands emitted by [`PlayWorld`] onto [`WindowedUiLayer`]
/// (tab switching plus Maya Skills Tree navigation, allocation, and respec; lane A6, **UNVERIFIED**).
pub fn apply_status_menu_actions(ui: &mut WindowedUiLayer, actions: &[StatusMenuAction]) {
    if actions.is_empty() {
        return;
    }
    let _ = ui.poll_background_menu_loads();
    for &action in actions {
        match action {
            StatusMenuAction::SetTab(tab) => {
                ui.ensure_status_tab_background_ready(tab);
                let _ = ui.set_status_tab(tab);
            }
            StatusMenuAction::SkillCycleTree(delta) => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().cycle_tree(delta as isize);
                }
            }
            StatusMenuAction::SkillSelectTree(tree_idx) => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().select_tree(usize::from(tree_idx));
                }
            }
            StatusMenuAction::SkillMoveCursor(delta) => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                if delta != 0 && !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().move_cursor(delta as isize);
                }
            }
            StatusMenuAction::SkillSpend => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                if !ui.skill_tree().is_overview_mode() {
                    let _ = ui.skill_tree_mut().allocate_selected();
                }
            }
            StatusMenuAction::SkillRespec => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                let _ = ui.skill_tree_mut().refund_all();
            }
            StatusMenuAction::SkillToggleOverview => {
                ui.ensure_status_tab_background_ready(StatusMenuTab::Skills);
                let _ = ui.skill_tree_mut().toggle_overview();
            }
            StatusMenuAction::MapPan { dx, dy } => {
                let _ = ui.status_tabs_mut().pan_map_steps(i32::from(dx), i32::from(dy));
            }
            StatusMenuAction::MapZoom(steps) => {
                let _ = ui.status_tabs_mut().zoom_map_steps(i32::from(steps));
            }
            StatusMenuAction::MapToggleLegend => {
                let _ = ui.status_tabs_mut().toggle_map_legend();
            }
            StatusMenuAction::MissionMoveSelection(delta) => {
                let _ = ui.status_tabs_mut().move_mission_selection(delta as isize);
            }
            StatusMenuAction::MissionTrackSelected => {
                let _ = ui.status_tabs_mut().track_selected_mission();
            }
            StatusMenuAction::MissionScrollDescription(lines) => {
                let _ = ui.status_tabs_mut().scroll_mission_description(i32::from(lines));
            }
            StatusMenuAction::BadassToggleBonusStats => {
                let _ = ui.status_tabs_mut().toggle_badass_bonus_stats();
            }
            StatusMenuAction::ChallengesTogglePanel => {
                let _ = ui.status_tabs_mut().toggle_challenges_panel();
            }
            StatusMenuAction::ChallengesMoveSelection(delta) => {
                if ui.status_tabs().challenges_panel() == ChallengesSubPanel::Challenges {
                    let _ = ui.status_tabs_mut().move_challenge_selection(delta as isize);
                }
            }
        }
    }
}

/// Pushes quantized finite player position & compass heading into `MapTabView` (preserving
/// zoom/pan/legend/landmarks cleanly).
pub(super) fn sync_map_live_pose(ui: &mut WindowedUiLayer, map_name: &str, view: Option<ViewPose>) {
    let quantize_pos = |v: f32| {
        if v.is_finite() {
            (v * 10.0).round() * 0.1
        } else {
            0.0
        }
    };
    let (player_position, compass_heading_deg) = match view {
        Some(v) => {
            let pos = [
                quantize_pos(v.eye[0]),
                quantize_pos(v.eye[1]),
                quantize_pos(v.eye[2]),
            ];
            let raw_deg = (v.rotation.yaw as f32 * (360.0 / 65536.0)).rem_euclid(360.0);
            let heading = if raw_deg.is_finite() {
                (raw_deg * 2.0).round() * 0.5
            } else {
                0.0
            };
            (pos, heading)
        }
        None => ([0.0; 3], 0.0),
    };
    let map_label = if map_name.trim().is_empty() {
        "Sanctuary".to_string()
    } else {
        map_name.trim().to_string()
    };
    let _ = ui
        .status_tabs_mut()
        .set_map_live_pose(map_label.clone(), player_position, compass_heading_deg);
    let _ = ui.sync_echo_map_pose_and_fog(
        &map_label,
        player_position,
        f64::from(compass_heading_deg),
    );
}

/// Synchronizes live read-only `MapTabView`, `MissionLogTabView`, and `BadassRankTabView` snapshots
/// plus initial level-based `MayaSkillTreeState` points into `ui.status_tabs_mut()` ONLY while
/// StatusMenu is open, preserving 0-render idle stability via revision-guarded setters (lane A6;
/// **UNVERIFIED**).
pub fn sync_status_menu_views(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
) {
    sync_status_menu_views_with_mission(ui, seeded_skill_level, map_name, view, hud, inv_view, None);
}

pub(super) fn sync_status_menu_views_with_mission(
    ui: &mut WindowedUiLayer,
    seeded_skill_level: &mut Option<u32>,
    map_name: &str,
    view: Option<ViewPose>,
    hud: Option<&HudSnapshot>,
    inv_view: &InventoryOverlayView,
    sanctuary_mission_log: Option<&MissionLogTabView>,
) {
    let _ = ui.poll_background_menu_loads();
    ui.ensure_status_tab_background_ready(ui.active_status_tab());

    // 1. Seed MayaSkillTreeState available points once per player level change without clobbering
    //    spent points or pre-configured pools.
    let raw_level = hud
        .and_then(|h| h.exp_level)
        .filter(|&lvl| lvl > 0)
        .map_or(inv_view.player_level.max(1), |lvl| lvl as u32);
    if *seeded_skill_level != Some(raw_level) {
        let earned = earned_points_for_level(raw_level);
        // UNVERIFIED host preview default: grant at least 6 preview points when level < 5 so
        // Phaselock and Maya's 3 trees are immediately interactive on early-level saves/sessions.
        let target_total = if raw_level < SKILL_TRAINING_LEVEL {
            earned.max(HOST_PREVIEW_MIN_SKILL_POINTS)
        } else {
            earned
        };
        let skills = ui.skill_tree_mut();
        let spent = skills.total_points_spent();
        let current_total = spent.saturating_add(skills.available_points());
        if raw_level >= SKILL_TRAINING_LEVEL {
            if current_total <= target_total || seeded_skill_level.is_some() {
                skills.set_player_level(raw_level);
            }
        } else {
            if skills.player_level() != raw_level
                && (current_total <= target_total || seeded_skill_level.is_some())
            {
                skills.set_player_level(raw_level);
            }
            if current_total < target_total || seeded_skill_level.is_some() {
                skills.set_available_points(target_total.saturating_sub(spent));
            }
        }
        *seeded_skill_level = Some(raw_level);
    }

    // 1b. Sync equipped Siren Class Mod title & `+N` skill bonuses into MayaSkillTreeState (revision-guarded, 0 idle churn),
    //     and refresh Wave 37 live Maya `0..=11/5` rank, Phaselock & Respec previews (`#1500`).
    let _ = ui.skill_tree_mut().sync_class_mod_from_inventory(inv_view);
    let _ = ui.sync_echo_skills_live_summary(inv_view.money);

    // 2. MapTabView (quantized finite coordinates & heading — seeded once on first open, then
    //    updated ONLY while on the Map tab so player pose changes never churn `status_tabs.revision`
    //    or force Ruffle re-renders on other tabs).
    if ui.active_status_tab() == StatusMenuTab::Map || ui.status_tabs().map().map_name.is_empty() {
        sync_map_live_pose(ui, map_name, view);
    }

    // 3. MissionLogTabView (Sanctuary slice view takes priority when attached; otherwise derived from live HudSnapshot).
    if let Some(mission_view) = sanctuary_mission_log {
        let _ = ui.set_mission_log_view(mission_view.clone());
    } else {
        let mission_text = hud
            .and_then(|h| h.mission_status.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let (active_mission_title, objectives, tracked_missions) = match mission_text {
            Some(text) => {
                let (title, obj_label) = match text.split_once(':') {
                    Some((t, rest)) if !t.trim().is_empty() && !rest.trim().is_empty() => {
                        (t.trim().to_string(), Some(rest.trim().to_string()))
                    }
                    _ => (text.to_string(), None),
                };
                let objectives = obj_label
                    .into_iter()
                    .map(|label| MissionObjectiveView {
                        label,
                        completed: false,
                        optional: false,
                        progress: None,
                    })
                    .collect();
                let tracked = vec![MissionEntryView {
                    title: title.clone(),
                    level: raw_level,
                    completed: false,
                    tracked: true,
                }];
                (title, objectives, tracked)
            }
            None => (String::new(), Vec::new(), Vec::new()),
        };
        // Preserve custom multi-mission views populated by tests or scripts when live HUD has no mission string.
        let preserve_existing_missions =
            mission_text.is_none() && !ui.status_tabs().mission_log().tracked_missions.is_empty();
        if !preserve_existing_missions {
            let _ = ui.set_mission_log_view(MissionLogTabView {
                active_mission_title,
                active_mission_summary: String::new(),
                active_mission_level: raw_level,
                objectives,
                tracked_missions,
                player_level: raw_level,
                xp_percent: 0,
                ..Default::default()
            });
        } else {
            let _ = ui.sync_echo_missions_from_tab_view();
        }
    }

    // 4. BadassRankTabView: preserve user `[Q]` bonus-stats toggle and populated stats across frames
    //    (StatusMenuTabState initializes with BadassRankTabView::default(); 0 churn when unchanged).
    let _ = ui.status_tabs().badass_rank();
}

/// Formats a compact one-line summary of Sanctuary living-world station state (Golden Keys,
/// Moxxi Tip Jar total/rewards, Slot Machine spins, and Michael Mamaril presence) for Pause /
/// Status menu presentation (`UNVERIFIED` host stand-in; Wave 14C).
pub(super) fn format_sanctuary_hub_status_line(
    summary: &super::world_impl_b::SanctuaryLivingWorldSummary,
) -> String {
    let moxxi_tag = if summary.moxxi_good_touch_count > 0 {
        format!("Good Touch x{}", summary.moxxi_good_touch_count)
    } else if summary.moxxi_bad_touch_awarded {
        "Bad Touch".to_string()
    } else {
        format!("${} tipped", summary.moxxi_cumulative_tipped)
    };
    let michael_tag = if summary.michael_present {
        if summary.michael_gift_claimed {
            "Michael: Gifted"
        } else {
            "Michael: Visiting"
        }
    } else {
        "Michael: Away"
    };
    format!(
        "Keys: {} | Moxxi: {} | Slots: {} | {}",
        summary.golden_keys, moxxi_tag, summary.slot_spin_count, michael_tag
    )
}

impl PlayWorld {
    /// Returns a formatted one-line Sanctuary Living World status summary (Golden Keys, Moxxi Tip
    /// Jar progress/rewards, Slot Machine spins, and Michael Mamaril visit status) for Pause /
    /// Status menus (`UNVERIFIED` host stand-in; Wave 14C).
    pub fn sanctuary_hub_status_line(&self) -> String {
        let summary = self.sanctuary_living_world_summary();
        format_sanctuary_hub_status_line(&summary)
    }

    // --------------------------------------------------------------------------------------------
    // Wave 35: Live #1486 Vendor Archetype Badges, Badass Challenge Banner & 4-Map Fast Travel Cards
    // --------------------------------------------------------------------------------------------

    /// Projects `#1486` shield/grenade archetype badges across all visible vendor rows in
    /// `vendor_view` using `details` (`UNVERIFIED` host display helper).
    pub fn vendor_row_archetype_badges(
        &self,
        vendor_view: &VendorOverlayView,
        details: &VendorMovieDetails,
    ) -> Vec<Option<crate::vendor_movie::GearArchetypeBadge>> {
        vendor_view
            .rows
            .iter()
            .enumerate()
            .map(|(idx, row)| {
                let detail = details.row_details.get(idx).and_then(Option::as_ref);
                crate::vendor_movie::GearArchetypeBadge::infer_from_vendor_card(row, detail)
            })
            .collect()
    }

    /// Computes a side-by-side shield/grenade archetype compare summary for `selected_index`
    /// (plus the featured Item-of-the-Day badge) in the open vending machine (`UNVERIFIED`).
    pub fn vendor_archetype_compare_summary(
        &self,
        vendor_view: &VendorOverlayView,
        details: &VendorMovieDetails,
        selected_index: usize,
    ) -> VendorArchetypeCompareSummary {
        let featured_badge = vendor_view
            .rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.featured)
            .and_then(|(idx, row)| {
                let detail = details
                    .featured_detail
                    .as_ref()
                    .or_else(|| details.row_details.get(idx).and_then(Option::as_ref));
                crate::vendor_movie::GearArchetypeBadge::infer_from_vendor_card(row, detail)
            })
            .or_else(|| {
                details.featured_detail.as_ref().and_then(|d| {
                    let type_icon = d.type_icon.as_deref();
                    crate::vendor_movie::GearShieldArchetype::infer_from_card(
                        type_icon,
                        "",
                        &d.fun_stats,
                    )
                    .map(crate::vendor_movie::GearArchetypeBadge::Shield)
                    .or_else(|| {
                        crate::vendor_movie::GearGrenadeDelivery::infer_from_card(
                            type_icon,
                            "",
                            &d.fun_stats,
                        )
                        .map(crate::vendor_movie::GearArchetypeBadge::Grenade)
                    })
                })
            });

        let selected_badge = vendor_view.rows.get(selected_index).and_then(|row| {
            let detail = details
                .row_details
                .get(selected_index)
                .and_then(Option::as_ref);
            crate::vendor_movie::GearArchetypeBadge::infer_from_vendor_card(row, detail)
        });

        let selected_slot = details
            .row_details
            .get(selected_index)
            .and_then(Option::as_ref)
            .and_then(|d| d.type_icon.as_deref())
            .and_then(crate::inventory::GearSlotKind::from_category_hint)
            .or_else(|| {
                vendor_view
                    .rows
                    .get(selected_index)
                    .and_then(|r| crate::inventory::GearSlotKind::from_category_hint(&r.subtitle))
            });

        let equipped_badge = selected_slot
            .and_then(|slot| self.inventory.equipped_gear[slot.index()].as_ref())
            .and_then(infer_gear_archetype_badge);

        let compare_readout = format_vendor_compare_archetype_line(selected_badge, equipped_badge);

        VendorArchetypeCompareSummary {
            featured_badge,
            selected_badge,
            equipped_badge,
            compare_readout,
        }
    }

    /// Builds a full live [`BadassRankTabView`] populated with all 14 canonical Badass Rank stat
    /// bonuses from `self.badass_rank` plus tracked challenges (`UNVERIFIED` host projection).
    pub fn build_badass_rank_tab_view(&self) -> BadassRankTabView {
        let mut view = self.challenge_tracker.to_tab_view();
        let existing = self.badass_rank_view.as_ref();

        view.badass_rank = self
            .badass_rank
            .rank
            .max(view.badass_rank)
            .max(existing.map_or(0, |v| v.badass_rank));
        let earned_tokens = crate::challenges_movie::badass_tokens_earned_for_rank(view.badass_rank);
        let tracker_tokens = view.badass_tokens;
        let existing_tokens = existing.map_or(0, |v| v.badass_tokens);
        view.badass_tokens = tracker_tokens.max(existing_tokens).min(earned_tokens.max(existing_tokens));
        view.bonus_stats_enabled = self.badass_rank.enabled;

        let mut bonuses = build_badass_stat_bonuses_from_profile(&self.badass_rank);
        if let Some(ex) = existing {
            for row in &mut bonuses {
                if row.bonus_percent_tenths == 0
                    && let Some(prev) = ex
                        .stat_bonuses
                        .iter()
                        .find(|b| b.stat_name.eq_ignore_ascii_case(&row.stat_name))
                {
                    row.bonus_percent_tenths = prev
                        .bonus_percent_tenths
                        .clamp(0, crate::challenges_movie::MAX_BADASS_STAT_BONUS_TENTHS);
                }
            }
            if !ex.challenges.is_empty() && view.challenges.len() < ex.challenges.len() {
                view.challenges = ex.challenges.clone();
                view.challenges_completed = ex.challenges_completed;
                view.challenges_total = ex.challenges_total.max(ex.challenges.len() as u32);
            }
        }
        view.stat_bonuses = bonuses;
        view
    }

    /// Synchronizes the live 14-stat [`BadassRankTabView`] into `ui` (revision-guarded inside
    /// `StatusMenuTabState::set_badass_rank` so unchanged state causes 0 re-render churn;
    /// `UNVERIFIED`).
    pub fn sync_badass_rank_to_ui(&self, ui: &mut WindowedUiLayer) -> bool {
        let view = self.build_badass_rank_tab_view();
        ui.sync_badass_rank_tab_view(view)
    }

    /// Returns the active `#1486` [`crate::challenges_movie::ChallengeProgressBannerView`] using
    /// the canonical `+1/+5/+10/+25/+100` tier reward scale, selecting the furthest-progressed
    /// incomplete challenge (or the most recently completed one when all are maxed; `UNVERIFIED`).
    pub fn active_challenge_progress_banner(
        &self,
    ) -> Option<crate::challenges_movie::ChallengeProgressBannerView> {
        let tab_view = self.build_badass_rank_tab_view();
        let selected = tab_view
            .challenges
            .iter()
            .filter(|c| !c.completed)
            .max_by(|a, b| {
                let ra = if a.goal == 0 {
                    0.0
                } else {
                    f64::from(a.progress) / f64::from(a.goal)
                };
                let rb = if b.goal == 0 {
                    0.0
                } else {
                    f64::from(b.progress) / f64::from(b.goal)
                };
                ra.total_cmp(&rb)
                    .then_with(|| a.current_tier.cmp(&b.current_tier))
            })
            .or_else(|| tab_view.challenges.iter().rev().find(|c| c.completed))?;

        Some(
            crate::challenges_movie::build_challenge_progress_banner_with_scale(
                selected,
                tab_view.badass_rank,
                tab_view.badass_tokens,
                true,
            ),
        )
    }

    /// Converts [`Self::active_challenge_progress_banner`] into an
    /// [`crate::overlay::ChallengeBannerOverlayView`] ready for `WindowedUiLayer` (`UNVERIFIED`).
    pub fn active_challenge_banner_overlay_view(
        &self,
    ) -> Option<crate::overlay::ChallengeBannerOverlayView> {
        let banner = self.active_challenge_progress_banner()?;
        let progress_frac = if banner.ratio_01.is_finite() {
            banner.ratio_01.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let next_token_frac = if banner.next_token_ratio_01.is_finite() {
            banner.next_token_ratio_01.clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        let next_token_label = if banner.tokens_available > 0 {
            format!(
                "NEXT TOKEN {} / {} ({} READY)",
                banner.badass_rank, banner.next_token_target_threshold, banner.tokens_available
            )
        } else {
            format!(
                "NEXT TOKEN {} / {} ({} PTS LEFT)",
                banner.badass_rank, banner.next_token_target_threshold, banner.points_to_next_token
            )
        };
        Some(crate::overlay::ChallengeBannerOverlayView {
            title: banner.title,
            tier_label: banner.tier_label,
            progress_label: banner.progress_label,
            reward_label: banner.bar_reward_label,
            progress_frac,
            next_token_frac,
            next_token_label,
            completed: banner.completed,
        })
    }

    /// Builds `#1486` First-Hour 4-map Fast Travel station summary cards for the current
    /// [`PlayWorld`] state (`Glacial_P` Windshear Waste, `SouthernShelf_P` Liar's Berg,
    /// `Ice_P` Three Horns - Divide, `Sanctuary_P` Sanctuary; `UNVERIFIED`).
    ///
    /// Discovered stations are derived strictly from the live `fast_travel_menu.locations` list
    /// (or `installed_travel_destinations` when the menu has not been opened yet) so undiscovered
    /// stations stay honestly `Locked` with a `locked_hint`.
    pub fn build_first_hour_fast_travel_cards(&self) -> FirstHourFastTravelCardsSnapshot {
        let installed_stems: Vec<&str> = if self.fast_travel_menu.locations.is_empty() {
            self.installed_travel_destinations
                .iter()
                .map(|d| d.map_package_name.as_str())
                .collect()
        } else {
            Vec::new()
        };
        build_first_hour_fast_travel_cards_for_menu(
            &self.fast_travel_menu,
            &self.map_label,
            &installed_stems,
        )
    }

    // --------------------------------------------------------------------------------------------
    // Wave 37: Live ECHO Map POIs, Exploration Sync & ECHO Open/Close Audio Edge Transitions
    // --------------------------------------------------------------------------------------------

    /// Tracks ECHO `StatusMenu` visibility edge transitions on this [`PlayWorld`] (`UNVERIFIED`
    /// host transition cadence):
    /// - `closed -> open`: pushes `PlayAudioCue::EchoOpen`
    /// - `open -> closed`: pushes `PlayAudioCue::EchoClose`
    /// - `open -> open` (including switching between `Tab`/`I`/`K`/`M`/`L`/`B` tabs): emits `None`
    pub fn sync_echo_menu_audio_transition(
        &mut self,
        is_open: bool,
        active_tab: StatusMenuTab,
    ) -> Option<PlayAudioCue> {
        let key = self.quick_change_ui_key();
        let handle = self.mission_turn_in.clone();
        let cue = ECHO_AUDIO_TRANSITION_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            let entry = guard
                .entry(key)
                .or_insert_with(|| EchoAudioTransitionEntry {
                    owner: Rc::downgrade(&handle),
                    tracker: EchoMenuAudioTracker::new(),
                });
            if !entry.is_live_for(&handle) {
                *entry = EchoAudioTransitionEntry {
                    owner: Rc::downgrade(&handle),
                    tracker: EchoMenuAudioTracker::new(),
                };
            }
            entry.tracker.update(is_open, active_tab)
        });
        if let Some(c) = cue {
            self.push_audio_cue(c);
        }
        cue
    }

    /// Resets the ECHO `StatusMenu` open/close audio edge tracker silently on map travel or reload
    /// so no stale `EchoClose` fires during level transition (`UNVERIFIED` host transition cadence).
    pub fn reset_echo_menu_audio_for_travel(&mut self) {
        let key = self.quick_change_ui_key();
        ECHO_AUDIO_TRANSITION_MAP.with(|map| {
            let mut guard = map.borrow_mut();
            guard.retain(|_, e| e.owner.strong_count() > 0);
            if let Some(entry) = guard
                .get_mut(&key)
                .filter(|e| e.is_live_for(&self.mission_turn_in))
            {
                entry.tracker.reset_for_map_travel();
            }
        });
    }

    /// Read-only view of queued one-shot extra audio cues pending drain on this [`PlayWorld`].
    pub fn pending_extra_audio_cues(&self) -> &[PlayAudioCue] {
        &self.pending_extra_audio_cues
    }

    /// Drains queued one-shot extra audio cues on this [`PlayWorld`] (used by tests and host bridges).
    pub fn drain_pending_extra_audio_cues(&mut self) -> Vec<PlayAudioCue> {
        std::mem::take(&mut self.pending_extra_audio_cues)
    }

    /// Collects active First-Hour ECHO Map POI markers from live [`PlayWorld`] subsystems
    /// (Vending Machines, First-Hour zone portals, and active Sanctuary mission objective/turn-in)
    /// bounded strictly to `MAX_MAP_POIS` (`512`; `UNVERIFIED` host projection).
    pub fn collect_live_echo_map_pois(&self) -> Vec<crate::map_movie::MapPoiMarker> {
        let mut pois: Vec<crate::map_movie::MapPoiMarker> = Vec::new();
        let cap = crate::map_movie::MAX_MAP_POIS;

        // 1. Live placed vending machines (Weapons / Meds / Ammo / Black Market).
        for (idx, machine) in self.vendors.machines().iter().enumerate() {
            if pois.len() >= cap {
                break;
            }
            let kind = match machine.kind {
                ow_mission::vendors::ShopKind::Weapons => crate::map_movie::MapPoiKind::GunVendor,
                ow_mission::vendors::ShopKind::Health => crate::map_movie::MapPoiKind::MedVendor,
                ow_mission::vendors::ShopKind::Items => crate::map_movie::MapPoiKind::AmmoVendor,
                ow_mission::vendors::ShopKind::BlackMarket => {
                    crate::map_movie::MapPoiKind::BlackMarket
                }
                _ => crate::map_movie::MapPoiKind::GunVendor,
            };
            pois.push(crate::map_movie::MapPoiMarker::new(
                format!("vendor_{idx}"),
                kind,
                machine.display_name.clone(),
                machine.location,
            ));
        }

        // 2. Active Sanctuary Fire Mission objective / turn-in marker when running.
        if let Some(mission) = self.sanctuary_mission.as_ref()
            && pois.len() < cap
        {
            let range_pos = [
                DEFAULT_RANGE_CENTER[0] as f32,
                DEFAULT_RANGE_CENTER[1] as f32,
                DEFAULT_RANGE_CENTER[2] as f32,
            ];
            match mission.stage() {
                SanctuaryFireMissionStage::GoToRange
                | SanctuaryFireMissionStage::KillTargetWithFire => {
                    pois.push(
                        crate::map_movie::MapPoiMarker::new(
                            "sanctuary_mission_obj",
                            crate::map_movie::MapPoiKind::MissionWaypoint,
                            "Shooting Range Objective",
                            range_pos,
                        )
                        .with_subtitle("Main"),
                    );
                }
                SanctuaryFireMissionStage::ReadyToTurnIn => {
                    pois.push(
                        crate::map_movie::MapPoiMarker::new(
                            "sanctuary_mission_turnin",
                            crate::map_movie::MapPoiKind::MissionTurnIn,
                            "Marcus Turn-In",
                            range_pos,
                        )
                        .with_subtitle("Main Turn-In"),
                    );
                }
                SanctuaryFireMissionStage::NotStarted | SanctuaryFireMissionStage::Complete => {}
            }
        }

        // 3. First-Hour outgoing zone-transition portals (`Glacial_P <-> SouthernShelf_P <-> Ice_P <-> Sanctuary_P`).
        for portal in crate::map_movie::first_hour_zone_portals(&self.map_label) {
            if pois.len() >= cap {
                break;
            }
            pois.push(portal.to_poi_marker([0.0, 0.0]));
        }

        pois.truncate(cap);
        pois
    }

    /// Synchronizes live player position, facing cone, fog-of-war reveal, active First-Hour POIs
    /// (plus any caller-supplied `extra_pois`), and custom waypoint toggle/clear into `ui` via
    /// `#1500`'s `sync_live_exploration_frame` (`UNVERIFIED` host live wire).
    pub fn sync_live_echo_map(
        &self,
        ui: &mut WindowedUiLayer,
        extra_pois: &[crate::map_movie::MapPoiMarker],
        toggle_waypoint_at_world: Option<[f32; 3]>,
        clear_waypoint: bool,
    ) -> crate::map_movie::LiveExplorationFrameState {
        let eye = self.mover.eye();
        let player_pos = [eye[0] as f32, eye[1] as f32, eye[2] as f32];
        let heading_deg = (f64::from(self.mover.view.yaw) * (360.0 / 65536.0)).rem_euclid(360.0);
        let mut pois = self.collect_live_echo_map_pois();
        for poi in extra_pois {
            if pois.len() >= crate::map_movie::MAX_MAP_POIS {
                break;
            }
            pois.push(poi.clone());
        }
        let map_label = if self.map_label.trim().is_empty() {
            "Sanctuary_P"
        } else {
            self.map_label.trim()
        };
        let _ = ui.status_tabs_mut().set_map_live_pose(
            map_label.to_string(),
            player_pos,
            heading_deg as f32,
        );
        ui.sync_echo_map_exploration_frame(
            map_label,
            player_pos,
            heading_deg,
            [0.0, 0.0],
            None,
            &pois,
            toggle_waypoint_at_world,
            clear_waypoint,
        )
    }
}

/// Side-by-side shield/grenade archetype compare summary for a live vendor selection (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct VendorArchetypeCompareSummary {
    pub featured_badge: Option<crate::vendor_movie::GearArchetypeBadge>,
    pub selected_badge: Option<crate::vendor_movie::GearArchetypeBadge>,
    pub equipped_badge: Option<crate::vendor_movie::GearArchetypeBadge>,
    pub compare_readout: Option<String>,
}

/// Projects all 14 canonical Badass Rank bonus stat rows from [`crate::loadout::BadassRankProfile`]
/// in `challenges_movie::DEFAULT_BADASS_BONUS_STAT_NAMES` order, clamped cleanly to
/// `0..=MAX_BADASS_STAT_BONUS_TENTHS` (`UNVERIFIED` host projection).
pub fn build_badass_stat_bonuses_from_profile(
    profile: &crate::loadout::BadassRankProfile,
) -> Vec<crate::inventory_movie::status_tabs::BadassStatBonusView> {
    crate::challenges_movie::DEFAULT_BADASS_BONUS_STAT_NAMES
        .iter()
        .map(|name| {
            let pct = BadassStat::ALL
                .iter()
                .find(|stat| stat.label().eq_ignore_ascii_case(name))
                .map_or(0.0, |stat| profile.tokens_spent.get_pct(*stat));
            let tenths = if pct.is_finite() && pct > 0.0 {
                (f64::from(pct) * 10.0)
                    .round()
                    .clamp(0.0, f64::from(crate::challenges_movie::MAX_BADASS_STAT_BONUS_TENTHS))
                    as i32
            } else {
                0
            };
            crate::inventory_movie::status_tabs::BadassStatBonusView {
                stat_name: (*name).to_string(),
                bonus_percent_tenths: tenths,
            }
        })
        .collect()
}

/// Single `#1486` First-Hour Fast Travel station summary card (`UNVERIFIED` host display view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourFastTravelCardView {
    pub map_stem: String,
    pub station_id: String,
    pub display_name: String,
    pub status: crate::fast_travel_movie::FastTravelDestinationStatus,
    pub status_tag: &'static str,
    pub row_badge_label: String,
    pub difficulty_label: String,
    pub biome_tag: &'static str,
    pub min_level: u8,
    pub max_level: u8,
    pub is_current: bool,
    pub is_discovered: bool,
    pub is_send_only: bool,
    pub is_self_travel_blocked: bool,
    pub is_story_destination: bool,
    pub travel_allowed: bool,
    pub locked_hint: Option<String>,
}

/// Complete 4-map First-Hour Fast Travel network summary snapshot (`Glacial_P`, `SouthernShelf_P`,
/// `Ice_P`, `Sanctuary_P`; `UNVERIFIED` host display view).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirstHourFastTravelCardsSnapshot {
    pub network_summary: crate::fast_travel_movie::FirstHourFastTravelNetworkSummary,
    pub header_badge: String,
    pub header_badge_html: String,
    pub cards: Vec<FirstHourFastTravelCardView>,
}

fn canonical_first_hour_stem_for_text(text: &str) -> Option<&'static str> {
    let lower = text.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return None;
    }
    if lower.contains("glacial") || lower.contains("windshear") || lower.contains("claptrap") {
        Some("Glacial_P")
    } else if lower.contains("southernshelf") || lower.contains("southern shelf") || lower.contains("liar") {
        Some("SouthernShelf_P")
    } else if lower.contains("threehorns") || lower.contains("three horns") || lower == "ice_p" || lower.ends_with("/ice_p") || lower.ends_with("\\ice_p") || lower == "ice" {
        Some("Ice_P")
    } else if lower.contains("sanctuary") {
        Some("Sanctuary_P")
    } else {
        None
    }
}

/// Builds 4-map First-Hour Fast Travel summary cards (`Glacial_P`, `SouthernShelf_P`, `Ice_P`,
/// `Sanctuary_P`) combining [`FastTravelMenuState`], `current_map`, and explicit discovered stems
/// via `#1486` helpers (`summarize_first_hour_fast_travel`, `guard_station_travel`,
/// `fast_travel_zone_badge_for_key`, `format_first_hour_station_row_badge`; `UNVERIFIED`).
pub fn build_first_hour_fast_travel_cards_for_menu(
    menu: &FastTravelMenuState,
    current_map: &str,
    discovered_stems: &[&str],
) -> FirstHourFastTravelCardsSnapshot {
    let current_canonical = canonical_first_hour_stem_for_text(current_map);
    let mut metas = Vec::with_capacity(crate::fast_travel_movie::VERTICAL_SLICE_MAPS.len());
    let mut cards = Vec::with_capacity(crate::fast_travel_movie::VERTICAL_SLICE_MAPS.len());

    for (idx, (map_stem, station_id, display_name)) in
        crate::fast_travel_movie::VERTICAL_SLICE_MAPS.iter().enumerate()
    {
        let matched = menu.locations.iter().find(|loc| {
            canonical_first_hour_stem_for_text(&loc.outpost_name) == Some(*map_stem)
                || canonical_first_hour_stem_for_text(&loc.id) == Some(*map_stem)
                || canonical_first_hour_stem_for_text(&loc.display_name) == Some(*map_stem)
        });

        let is_current = current_canonical == Some(*map_stem)
            || matched.is_some_and(|loc| loc.is_current);
        let explicitly_discovered = discovered_stems
            .iter()
            .any(|s| canonical_first_hour_stem_for_text(s) == Some(*map_stem));
        let is_discovered = matched.is_some() || explicitly_discovered || is_current;
        let missions = matched.map(|l| l.missions.clone()).unwrap_or_default();
        let is_story_destination = missions
            .iter()
            .any(|m| {
                matches!(
                    m.icon,
                    FastTravelMissionIcon::New
                        | FastTravelMissionIcon::InProgressPlot
                        | FastTravelMissionIcon::TurnIn
                )
            })
            || matched.is_some_and(|l| l.is_waypoint);

        let entry = FastTravelLocationEntry {
            id: (*station_id).to_string(),
            display_name: (*display_name).to_string(),
            outpost_name: (*map_stem).to_string(),
            category: "Borderlands 2".to_string(),
            is_current,
            is_waypoint: is_story_destination,
            missions,
        };
        let meta = crate::fast_travel_movie::FastTravelStationMeta::new(entry.clone())
            .with_discovered(is_discovered)
            .with_send_only(false)
            .with_discovery_order(idx as u32);

        let guard = crate::fast_travel_movie::guard_station_travel(&meta, current_canonical);
        let zone_badge =
            crate::fast_travel_movie::fast_travel_zone_badge_for_key(map_stem, &entry.missions);
        let difficulty_label = if *map_stem == "Sanctuary_P" && zone_badge.min_level == 0 {
            "Hub".to_string()
        } else if zone_badge.min_level == zone_badge.max_level {
            format!("Lv {}", zone_badge.min_level)
        } else {
            format!("Lv {}-{}", zone_badge.min_level, zone_badge.max_level)
        };
        let row_badge_label = crate::fast_travel_movie::format_first_hour_station_row_badge(
            &entry,
            guard.status,
            is_story_destination,
        );
        let locked_hint = (!guard.allowed && guard.status == crate::fast_travel_movie::FastTravelDestinationStatus::Locked)
            .then(|| crate::fast_travel_movie::format_locked_destination_hint(&meta));

        cards.push(FirstHourFastTravelCardView {
            map_stem: (*map_stem).to_string(),
            station_id: (*station_id).to_string(),
            display_name: (*display_name).to_string(),
            status: guard.status,
            status_tag: guard.status_tag,
            row_badge_label,
            difficulty_label,
            biome_tag: zone_badge.biome_tag,
            min_level: zone_badge.min_level,
            max_level: zone_badge.max_level,
            is_current,
            is_discovered,
            is_send_only: meta.send_only,
            is_self_travel_blocked: is_current && !guard.allowed,
            is_story_destination,
            travel_allowed: guard.allowed,
            locked_hint,
        });
        metas.push(meta);
    }

    let network_summary = crate::fast_travel_movie::summarize_first_hour_fast_travel(&metas);
    let header_badge = network_summary.format_header_badge();
    let header_badge_html = network_summary.format_header_badge_html();

    FirstHourFastTravelCardsSnapshot {
        network_summary,
        header_badge,
        header_badge_html,
        cards,
    }
}

/// Double-click window for Inventory mouse clicks (`<= 350 ms`; lane P5, **UNVERIFIED**).
pub const INVENTORY_DOUBLE_CLICK_MS: u64 = 350;
/// Holographic Inventory open tween duration in seconds (`0.0 -> 1.0` over 200 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_OPEN_TWEEN_SECS: f32 = 0.20;
/// Holographic Inventory close tween duration in seconds (`1.0 -> 0.0` over 140 ms; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_CLOSE_TWEEN_SECS: f32 = 0.14;
/// Maximum horizontal mouse-parallax yaw sway in degrees (`±1.5°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_YAW_DEG: f32 = 1.5;
/// Maximum vertical mouse-parallax pitch sway in degrees (`±0.9°`; lane T1-WIRE, **UNVERIFIED**).
pub const INVENTORY_SWAY_MAX_PITCH_DEG: f32 = 0.9;
/// Exponential smoothing rate (1/s) for mouse-parallax sway damping (~83 ms time constant; **UNVERIFIED**).
pub(super) const INVENTORY_SWAY_DAMP_RATE: f32 = 12.0;
/// Minimum closed-inventory presented frames before idle background pre-warm slices begin.
pub(super) const INVENTORY_PREWARM_START_FRAME: u64 = 5;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::movement::collide::Brush;
    use ow_save::model::{HOST_DETAIL_SECTION_MAGIC, decode_host_session};

    fn test_world() -> CollisionWorld {
        let lo = [-2000.0, -2000.0, -100.0];
        let hi = [2000.0, 2000.0, 0.0];
        let mut pts = Vec::with_capacity(8);
        for i in 0..8 {
            pts.push([
                if i & 4 == 0 { lo[0] } else { hi[0] },
                if i & 2 == 0 { lo[1] } else { hi[1] },
                if i & 1 == 0 { lo[2] } else { hi[2] },
            ]);
        }
        CollisionWorld::new(vec![Brush::from_hull(&pts, &[], 0).expect("floor brush")])
    }

    fn test_mover() -> Mover {
        Mover::spawn(MovementParams::maya(), [0.0, 0.0, 100.0], Rotator::new(0, 0, 0))
    }

    fn make_synthetic_weapon(
        title: &str,
        manufacturer: &str,
        family: WeaponFamily,
        rarity: &str,
        level: u32,
        damage: f64,
        fire_interval: f64,
        clip_size: i32,
        in_clip: i32,
        reload_time: f64,
        projectiles: Option<f64>,
        element: Option<&str>,
    ) -> LoadoutSlot {
        let mut stats = WeaponStats::new(damage, fire_interval, projectiles, Some(15_000.0));
        stats.clip_size = Some(clip_size);
        stats.initial_clip = Some(in_clip);
        stats.reload_time = Some(reload_time);
        stats.spread_degrees = 1.6;
        stats.shot_cost = 1;
        stats.automatic_burst_count = if manufacturer.eq_ignore_ascii_case("SynthDahl") {
            3
        } else {
            0
        };
        let mut fp = WeaponFiringProfile::default_hitscan();
        fp.fire_kind = if family == WeaponFamily::Launcher {
            WeaponFireKind::RocketProjectile
        } else {
            WeaponFireKind::LightBullet
        };
        fp.speed_uu_s = 4_800.0;
        fp.air_friction = -4.0;
        fp.trace_extent_uu = 3.5;
        fp.max_range_uu = 15_000.0;
        if let Some(el) = element {
            fp.element = DamageElement::from_str_lossy(el);
            if fp.element.has_status_effect() {
                fp.status = Some(StatusEffectSpec {
                    element: fp.element,
                    dps: 32.5,
                    duration_s: default_status_duration_s(fp.element),
                    base_chance: 0.18,
                });
            }
        }
        if family == WeaponFamily::Pistol {
            let mut sp = SplashSpec::default();
            sp.radius = 160.0;
            sp.damage_scale = 0.8;
            sp.full_damage = true;
            sp.element = fp.element;
            fp.impact_splash = Some(sp);
        }
        stats.firing_profile = fp;

        let mut gestalt = GestaltParts::default();
        gestalt.gestalt_def_path = Some(format!("Synth_Weap.GestaltDef_{}", family.label().replace(' ', "")));
        gestalt.gestalt_fragments = vec![
            format!("Synth_{}_Body", family.label().replace(' ', "")),
            format!("Synth_{}_Barrel", family.label().replace(' ', "")),
        ];
        gestalt.nongestalt_meshes = vec!["Synth_Weap.Extra_Sight".to_string()];
        gestalt.skin_material_path = Some(format!("Synth_Weap.Mat_{rarity}"));
        gestalt.part_vector_overrides = vec![("p_EmissiveColor".to_string(), [0.9, 0.3, 0.1, 1.0])];

        let mut slot = LoadoutSlot::new(
            title,
            manufacturer,
            family,
            rarity,
            level,
            stats,
            gestalt,
        );
        slot.balance_path = Some(format!("Synth_Weap.Balance.{title}"));
        slot.weapon_type_path = Some(format!("Synth_Weap.Type.{title}"));
        slot.monetary_value = 1_450 + (level as i32 * 50);
        slot.card_element = element.map(str::to_string);
        slot.card_status_dps = element.map(|_| 32.5);
        slot.card_status_chance = element.map(|_| 18.0);
        slot.card_accuracy = Some(91.5);
        slot.card_text_lines = vec![
            "+50% Critical Hit Damage".to_string(),
            "2.0x Weapon Zoom".to_string(),
        ];
        slot.card_fun_stats_markup =
            Some("<font color=\"#FF5500\">Synth Special Trait</font>".to_string());
        slot.grade_index = 3;
        slot
    }

    fn make_synthetic_shield(title: &str, capacity: f32, rate: f32, delay: f32, mark: ItemMark) -> GearItem {
        let visual = GearVisualSpec {
            gestalt_def_path: Some("Synth_Gear.GestaltDef_Shield".to_string()),
            gestalt_mesh_path: Some("Synth_Gear.GestaltMesh_Shield".to_string()),
            gestalt_fragments: vec!["Synth_Shield_Body".to_string(), "Synth_Shield_Battery".to_string()],
            skeletal_mesh_path: None,
            material_path: Some("Synth_Gear.Mat_Shield_Blue".to_string()),
        };
        let mut item = GearItem::new(
            0,
            GearSlotKind::Shield,
            title,
            "SynthMfg_Shield",
            "Rare",
            14,
            1_620,
            vec![
                GearStatRow::new("Capacity", "Capacity", capacity, format!("{}", capacity as i32), 0, Some(true)),
                GearStatRow::new("RechargeRate", "Recharge Rate", rate, format!("{}", rate as i32), 0, Some(true)),
                GearStatRow::new(
                    "RechargeDelay",
                    "Recharge Delay",
                    delay,
                    ow_core::fmt::fmt_f(f64::from(delay), 1),
                    1,
                    Some(false),
                ),
            ],
            Some("Synth Nova Flavor".to_string()),
        )
        .with_visual(visual)
        .with_element(Some("shock".to_string()))
        .with_fun_stats_markup(Some("<font color=\"#44AAFF\">Releases Shock Nova</font>".to_string()))
        .with_balance_path(Some("Synth_Gear.Balance.Shield_01".to_string()))
        .with_definition_path(Some("Synth_Gear.Def.Shield_01".to_string()))
        .with_grade_index(4);
        item.mark = mark;
        item
    }

    #[test]
    fn wa10_full_save_load_round_trip_preserves_weapons_backpack_gear_marks_sdus_and_badass_rank() {
        let pistol = make_synthetic_weapon(
            "Synth_Blaze_Pistol",
            "SynthMaliwan",
            WeaponFamily::Pistol,
            "Epic",
            15,
            142.0,
            0.18,
            14,
            7,
            1.4,
            None,
            Some("fire"),
        );
        let smg = make_synthetic_weapon(
            "Synth_Acid_SMG",
            "SynthDahl",
            WeaponFamily::Smg,
            "Rare",
            14,
            68.0,
            0.11,
            32,
            22,
            1.8,
            None,
            Some("corrosive"),
        );
        let shotgun = make_synthetic_weapon(
            "Synth_Scatter_SG",
            "SynthJakobs",
            WeaponFamily::Shotgun,
            "Legendary",
            15,
            54.0,
            0.65,
            6,
            4,
            2.1,
            Some(8.0),
            None,
        );
        let bp_sniper = make_synthetic_weapon(
            "Synth_Longshot_SR",
            "SynthVladof",
            WeaponFamily::SniperRifle,
            "Rare",
            13,
            310.0,
            0.75,
            8,
            8,
            2.5,
            None,
            Some("shock"),
        );
        let bp_launcher = make_synthetic_weapon(
            "Synth_Boom_RL",
            "SynthTorgue",
            WeaponFamily::Launcher,
            "Uncommon",
            12,
            890.0,
            1.35,
            3,
            2,
            3.9,
            None,
            Some("explosive"),
        );

        let mut loadout = PlayLoadout::new(vec![pistol.clone(), smg.clone(), shotgun.clone()]);
        loadout.select_slot(1); // SMG active!

        let mut inv = InventoryState::new();
        inv.equipped_weapon_marks = [ItemMark::Favorite, ItemMark::None, ItemMark::Junk, ItemMark::None];

        let mut eq_shield = make_synthetic_shield("Synth_Aegis_680", 680.0, 120.0, 2.1, ItemMark::Favorite);
        eq_shield.id = inv.alloc_id();
        let mut eq_grenade = GearItem::new(
            inv.alloc_id(),
            GearSlotKind::GrenadeMod,
            "Synth_Storm_Mod",
            "SynthMfg_G",
            "Rare",
            14,
            980,
            vec![
                GearStatRow::new("Damage", "Grenade Damage", 320.0, "320", 0, Some(true)),
                GearStatRow::new("BlastRadius", "Blast Radius", 510.0, "510", 0, Some(true)),
                GearStatRow::new("FuseTime", "Fuse Time", 1.2, "1.2", 1, Some(false)),
                GearStatRow::new("MaxGrenades", "Max Grenades", 2.0, "+2", 0, Some(true)),
            ],
            Some("Lobbed Shock".to_string()),
        )
        .with_element(Some("shock".to_string()))
        .with_balance_path(Some("Synth_Gear.Balance.Grenade_01".to_string()));
        eq_grenade.mark = ItemMark::None;

        let mut eq_com = GearItem::new(
            inv.alloc_id(),
            GearSlotKind::ClassMod,
            "Synth_Chrono_COM",
            "SynthMfg_C",
            "Epic",
            15,
            1_440,
            vec![
                GearStatRow::new("CooldownRate", "Cooldown Rate", 15.0, "+15%", 0, Some(true)),
                GearStatRow::new("SkillBonus", "+3 SynthWard", 3.0, "+3", 0, Some(true)),
            ],
            None,
        )
        .with_balance_path(Some("Synth_Gear.Balance.COM_01".to_string()));
        eq_com.mark = ItemMark::Favorite;

        let mut eq_relic = GearItem::new(
            inv.alloc_id(),
            GearSlotKind::Relic,
            "Synth_Vitality_Relic",
            "SynthMfg_R",
            "Rare",
            15,
            1_120,
            vec![GearStatRow::new("MaxHealth", "Max Health", 18.0, "+18%", 0, Some(true))],
            None,
        )
        .with_balance_path(Some("Synth_Gear.Balance.Relic_01".to_string()));
        eq_relic.mark = ItemMark::None;

        inv.equipped_gear = [Some(eq_shield), Some(eq_grenade), Some(eq_com), Some(eq_relic)];

        let bp_sniper_id = inv.add_weapon_to_backpack(bp_sniper.clone()).expect("bp sniper");
        let bp_launcher_id = inv.add_weapon_to_backpack(bp_launcher.clone()).expect("bp launcher");
        for item in &mut inv.backpack {
            if item.id() == bp_sniper_id {
                item.set_mark(ItemMark::Favorite);
            } else if item.id() == bp_launcher_id {
                item.set_mark(ItemMark::Junk);
            }
        }
        let bp_shield = make_synthetic_shield("Synth_Backup_Shield", 390.0, 75.0, 2.9, ItemMark::Junk);
        let mut bp_relic = GearItem::new(
            0,
            GearSlotKind::Relic,
            "Synth_Backup_Relic",
            "SynthMfg_R2",
            "Uncommon",
            12,
            510,
            vec![GearStatRow::new("FireRate", "Fire Rate", 9.0, "+9%", 0, Some(true))],
            None,
        );
        bp_relic.mark = ItemMark::Favorite;
        inv.add_gear_to_backpack(bp_shield).expect("bp shield");
        inv.add_gear_to_backpack(bp_relic).expect("bp relic");

        let mut bar = BadassRankProfile::default();
        bar.rank = 750;
        bar.enabled = true;
        bar.spend_token(BadassStat::GunDamage);
        bar.spend_token(BadassStat::GunDamage);
        bar.spend_token(BadassStat::ShieldCapacity);
        bar.spend_token(BadassStat::GrenadeDamage);
        bar.spend_token(BadassStat::CriticalDamage);

        let mut src = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Sanctuary_P")
        .with_loadout(loadout)
        .with_inventory(inv)
        .with_money(18_450)
        .with_eridium(80)
        .with_badass_rank(bar.clone());
        src.player_level = 15;
        src.player_experience = 55_000;
        src.badass_rank_view = Some(BadassRankTabView {
            badass_rank: 750,
            badass_tokens: 6,
            bonus_stats_enabled: true,
            ..BadassRankTabView::default()
        });

        // Upgrade Black Market SDUs (Backpack tier 2 -> 18, Bank tier 1 -> 8, Pistol tier 2 -> 400,
        // SMG tier 1 -> 480, Grenade tier 3 -> 6 base + 2 from GrenadeMod = 8 max).
        let _ = src.set_black_market_sdu_tier(BlackMarketSduKind::Backpack, 2);
        let _ = src.inventory.upgrade_capacity(6); // 12 -> 18
        let _ = src.set_black_market_sdu_tier(BlackMarketSduKind::Bank, 1);
        let pistol_cap = src.set_black_market_sdu_tier(BlackMarketSduKind::Pistol, 2) as i32;
        src.ammo_caps[0] = pistol_cap;
        src.ammo_reserves[0] = 265;
        src.apply_ammo_reserve_to_loadout(WeaponFamily::Pistol);
        let smg_cap = src.set_black_market_sdu_tier(BlackMarketSduKind::Smg, 1) as i32;
        src.ammo_caps[1] = smg_cap;
        src.ammo_reserves[1] = 311;
        src.apply_ammo_reserve_to_loadout(WeaponFamily::Smg);
        let _ = src.set_black_market_sdu_tier(BlackMarketSduKind::Grenade, 3);
        src.grenade_max = 8;
        src.grenade_count = 5;
        src.inventory.set_grenades(5, 8);

        let exported = src.export_host_save(4, "Sanctuary_P");
        assert_eq!(exported.weapons.len(), 5, "3 equipped + 2 backpack weapons");
        assert_eq!(exported.gear.len(), 6, "4 equipped + 2 backpack gear items");
        assert_eq!(exported.world.badass_rank, 750);
        assert_eq!(exported.world.badass_tokens, 6);
        assert_eq!(exported.world.backpack_sdu_level, 2);
        assert_eq!(exported.world.bank_sdu_level, 1);
        assert_eq!(exported.world.backpack_capacity, 18);
        assert!(
            exported
                .ammo_pools
                .iter()
                .any(|p| p.pool_key == "Grenade" && p.current == 5 && p.max == 8 && p.sdu_level == 3)
        );

        let encoded = exported.encode_host_session().expect("encode full save");
        assert!(
            encoded
                .windows(HOST_DETAIL_SECTION_MAGIC.len())
                .any(|w| w == HOST_DETAIL_SECTION_MAGIC),
            "full host save must include OWHD extension"
        );
        let decoded = decode_host_session(&encoded).expect("decode full save");
        assert_eq!(decoded, exported);

        // Import into a completely fresh PlayWorld with empty defaults.
        let mut dst = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Sanctuary_P");
        let rev_before = dst.loadout_revision();
        dst.import_host_save(&decoded);

        // 1. Equipped loadout, active slot, loadout_revision bump, magazine counts, marks, and visuals.
        assert!(
            dst.loadout_revision() > rev_before,
            "import_host_save must bump loadout_revision for PlayDrawer 3D upload"
        );
        let dst_lo = dst.loadout().expect("restored PlayLoadout");
        assert_eq!(dst_lo.len(), 3);
        assert_eq!(dst_lo.active_index(), 1);
        assert_eq!(dst_lo.slots[0].display_name, "Synth_Blaze_Pistol");
        assert_eq!(dst_lo.slots[0].manufacturer, "SynthMaliwan");
        assert_eq!(dst_lo.slots[0].weapon_type, WeaponFamily::Pistol);
        assert_eq!(dst_lo.slots[0].rarity_name, "Epic");
        assert_eq!(dst_lo.slots[0].level, 15);
        assert!((dst_lo.slots[0].stats.damage - 142.0).abs() < 1e-6);
        assert!((dst_lo.slots[0].stats.fire_interval - 0.18).abs() < 1e-6);
        assert_eq!(dst_lo.slots[0].stats.clip_size, Some(14));
        assert_eq!(dst_lo.slots[0].gun.ammo().map(|a| a.in_clip), Some(7));
        assert_eq!(dst_lo.slots[0].card_element.as_deref(), Some("fire"));
        assert_eq!(dst_lo.slots[0].card_text_lines.len(), 2);
        assert_eq!(dst_lo.slots[0].gestalt_fragments, pistol.gestalt_fragments);
        assert_eq!(dst_lo.slots[0].gestalt_def_path, pistol.gestalt_def_path);
        assert_eq!(dst_lo.slots[0].skin_material_path, pistol.skin_material_path);
        assert_eq!(dst_lo.slots[0].part_vector_overrides, pistol.part_vector_overrides);
        assert_eq!(dst_lo.slots[0].stats.firing_profile.fire_kind, WeaponFireKind::LightBullet);
        assert!(dst_lo.slots[0].stats.firing_profile.impact_splash.is_some());

        assert_eq!(dst_lo.slots[1].display_name, "Synth_Acid_SMG");
        assert_eq!(dst_lo.slots[1].gun.ammo().map(|a| a.in_clip), Some(22));
        assert_eq!(dst.gun.ammo().map(|a| a.in_clip), Some(22));
        assert_eq!(dst_lo.slots[2].display_name, "Synth_Scatter_SG");
        assert_eq!(dst_lo.slots[2].stats.projectiles, Some(8.0));
        assert_eq!(dst_lo.slots[2].gun.ammo().map(|a| a.in_clip), Some(4));

        assert_eq!(
            dst.inventory().equipped_weapon_marks,
            [ItemMark::Favorite, ItemMark::None, ItemMark::Junk, ItemMark::None]
        );

        // 2. Backpack weapons & gear + Favorite/Junk marks.
        let bp_weapons: Vec<_> = dst
            .inventory()
            .backpack
            .iter()
            .filter_map(|item| match item {
                BackpackItem::Weapon { slot, mark, .. } => Some((slot.display_name.as_str(), *mark)),
                _ => None,
            })
            .collect();
        assert_eq!(
            bp_weapons,
            vec![
                ("Synth_Longshot_SR", ItemMark::Favorite),
                ("Synth_Boom_RL", ItemMark::Junk),
            ]
        );
        let bp_gear: Vec<_> = dst
            .inventory()
            .backpack
            .iter()
            .filter_map(|item| match item {
                BackpackItem::Gear(g) => Some((g.title.as_str(), g.slot, g.mark)),
                _ => None,
            })
            .collect();
        assert_eq!(
            bp_gear,
            vec![
                ("Synth_Backup_Shield", GearSlotKind::Shield, ItemMark::Junk),
                ("Synth_Backup_Relic", GearSlotKind::Relic, ItemMark::Favorite),
            ]
        );

        // 3. Equipped gear slots & live combat stat propagation (Shield, GrenadeMod, COM, Relic).
        let restored_shield = dst.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .expect("equipped shield restored");
        assert_eq!(restored_shield.title, "Synth_Aegis_680");
        assert_eq!(restored_shield.mark, ItemMark::Favorite);
        assert_eq!(restored_shield.visual.gestalt_fragments.len(), 2);
        // 680 base shield * (1 + 1% BAR ShieldCapacity) = 686.8!
        assert!(
            dst.host_max_shield() > 680.0,
            "restored shield + Badass Rank bonus must update live host_max_shield, got {}",
            dst.host_max_shield()
        );
        assert!((dst.host_shield_recharge_delay() - 2.1).abs() < 1e-3);
        assert!(
            dst.equipped_gear_stats().cooldown_rate_bonus > 0.14,
            "restored Class Mod cooldown bonus must be active"
        );
        assert!(
            dst.equipped_gear_stats().max_health_bonus > 0.17,
            "restored Relic max health bonus must be active"
        );
        assert_eq!(dst.equipped_gear_stats().grenade.max_grenades_bonus, 2);

        // 4. Upgraded SDUs, ammo caps/reserves, and grenades.
        assert_eq!(dst.inventory().capacity(), 18);
        assert_eq!(dst.black_market().row(BlackMarketSduKind::Backpack).unwrap().current_tier, 2);
        assert_eq!(dst.black_market().row(BlackMarketSduKind::Bank).unwrap().current_tier, 1);
        assert_eq!(dst.black_market().row(BlackMarketSduKind::Pistol).unwrap().current_tier, 2);
        assert_eq!(dst.ammo_caps[0], 400);
        assert_eq!(dst.ammo_reserves[0], 265);
        assert_eq!(dst.black_market().row(BlackMarketSduKind::Smg).unwrap().current_tier, 1);
        assert_eq!(dst.ammo_caps[1], 480);
        assert_eq!(dst.ammo_reserves[1], 311);
        assert_eq!(dst.black_market().row(BlackMarketSduKind::Grenade).unwrap().current_tier, 3);
        assert_eq!(dst.grenade_max(), 8);
        assert_eq!(dst.grenade_count, 5);
        assert_eq!(dst.inventory().grenade_count, 5);
        assert_eq!(dst.inventory().grenade_cap, 8);

        // 5. Badass Rank, Tokens, toggle, and spent bonuses.
        assert_eq!(dst.badass_rank().rank, 750);
        assert!(dst.badass_rank().enabled);
        assert!(
            (dst.badass_rank().tokens_spent.gun_damage_pct - bar.tokens_spent.gun_damage_pct).abs()
                < 1e-5
        );
        assert!(
            (dst.badass_rank().tokens_spent.critical_damage_pct
                - bar.tokens_spent.critical_damage_pct)
                .abs()
                < 1e-5
        );
        let dst_bar_view = dst.badass_rank_view().expect("badass_rank_view restored");
        assert_eq!(dst_bar_view.badass_rank, 750);
        assert_eq!(dst_bar_view.badass_tokens, 6);
        assert!(dst_bar_view.bonus_stats_enabled);

        // 6. Second re-export is lossless (idempotent across map travel / restart).
        let reexported = dst.export_host_save(4, "Sanctuary_P");
        assert_eq!(reexported.weapons, exported.weapons);
        assert_eq!(reexported.gear, exported.gear);
        assert_eq!(reexported.ammo_pools, exported.ammo_pools);
        assert_eq!(reexported.world.badass_rank, exported.world.badass_rank);
        assert_eq!(reexported.world.badass_tokens, exported.world.badass_tokens);
        assert_eq!(reexported.world.backpack_sdu_level, exported.world.backpack_sdu_level);
        assert_eq!(reexported.world.bank_sdu_level, exported.world.bank_sdu_level);
        assert_eq!(
            reexported.world.badass_stat_bonuses_pct,
            exported.world.badass_stat_bonuses_pct
        );
    }

    #[test]
    fn wa10_continue_over_glacial_campaign_profile_preserves_grenade_sdu_and_equipped_shield() {
        let mut src = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Sanctuary_P")
        .with_money(5_000)
        .with_eridium(25);
        src.player_level = 16;
        src.player_experience = 60_000;
        let mut shield = make_synthetic_shield("Synth_Titan_550", 550.0, 95.0, 2.4, ItemMark::Favorite);
        shield.id = src.inventory.alloc_id();
        src.inventory.equipped_gear[GearSlotKind::Shield.index()] = Some(shield);
        let _ = src.set_black_market_sdu_tier(BlackMarketSduKind::Grenade, 3); // base 3 + 3 = 6
        src.grenade_max = 6;
        src.grenade_count = 4;
        src.inventory.set_grenades(4, 6);

        let exported = src.export_host_save(2, "Sanctuary_P");
        let bytes = exported.encode_host_session().expect("encode");
        let decoded = decode_host_session(&bytes).expect("decode");

        // Import into a PlayWorld that started with Glacial_P's Lv 1 / 0 shield / 0 grenade profile.
        let mut dst = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("Glacial_P")
        .with_campaign_start_profile(&CampaignStartProfile::for_map("Glacial_P"));
        assert!(dst.campaign_start_profile().is_some());
        assert_eq!(dst.grenade_max(), 0);
        assert!((dst.host_max_shield()).abs() < 1e-3);

        dst.import_host_save(&decoded);
        assert!(dst.campaign_start_profile().is_none());
        assert_eq!(
            dst.grenade_max(),
            6,
            "Grenade SDU tier 3 max (6) must NOT be overwritten with PLAY_FALLBACK_GRENADES (3)"
        );
        assert_eq!(dst.grenade_count, 4);
        assert_eq!(dst.inventory().grenade_count, 4);
        assert_eq!(dst.inventory().grenade_cap, 6);
        assert!(
            (dst.host_max_shield() - 550.0).abs() < 1e-2,
            "Equipped 550 shield must NOT be overwritten with PLAY_FALLBACK_SHIELD, got {}",
            dst.host_max_shield()
        );
    }

    #[test]
    fn wa10_legacy_empty_weapons_and_gear_save_preserves_starter_loadout_and_gear() {
        let starter_pistol = make_synthetic_weapon(
            "Synth_Starter_One",
            "SynthDahl",
            WeaponFamily::Pistol,
            "Common",
            8,
            30.0,
            0.22,
            12,
            12,
            1.4,
            None,
            None,
        );
        let starter_smg = make_synthetic_weapon(
            "Synth_Starter_Two",
            "SynthMaliwan",
            WeaponFamily::Smg,
            "Uncommon",
            8,
            22.0,
            0.12,
            28,
            28,
            1.8,
            None,
            Some("fire"),
        );

        let mut dst = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_loadout(PlayLoadout::new(vec![starter_pistol, starter_smg]))
        .with_inventory(InventoryState::with_starter_items(8, Vec::new()));

        let mut legacy = PlayerSaveGame::new(1);
        legacy.character.level = 12;
        legacy.character.experience = 24_000;
        legacy.wallet.money = 3_456;
        legacy.world.active_weapon_slot = 1;
        legacy.world.backpack_capacity = 15;
        assert!(legacy.weapons.is_empty());
        assert!(legacy.gear.is_empty());
        assert!(!legacy.has_host_detail_extension());

        let bytes = legacy.encode_host_session().expect("encode legacy");
        assert!(
            !bytes
                .windows(HOST_DETAIL_SECTION_MAGIC.len())
                .any(|w| w == HOST_DETAIL_SECTION_MAGIC)
        );
        let decoded = decode_host_session(&bytes).expect("decode legacy");
        dst.import_host_save(&decoded);

        // Starter loadout and starter equipped gear must stay intact!
        let lo = dst.loadout().expect("starter loadout preserved");
        assert_eq!(lo.len(), 2);
        assert_eq!(lo.active_index(), 1);
        assert_eq!(lo.slots[0].display_name, "Synth_Starter_One");
        assert_eq!(lo.slots[1].display_name, "Synth_Starter_Two");
        assert!(dst.inventory().equipped_gear[GearSlotKind::Shield.index()].is_some());
        assert!(dst.inventory().equipped_gear[GearSlotKind::GrenadeMod.index()].is_some());
        assert!(dst.inventory().equipped_gear[GearSlotKind::ClassMod.index()].is_some());
        assert!(dst.inventory().equipped_gear[GearSlotKind::Relic.index()].is_some());
        assert_eq!(dst.player_level(), 12);
        assert_eq!(dst.player_money(), 3_456);
        assert_eq!(dst.inventory().capacity(), 15);
    }

    #[test]
    fn wa10_legacy_v1_core_weapons_and_gear_without_owhd_reconstruct_cleanly() {
        let mut save = PlayerSaveGame::new(5);
        save.character.level = 10;
        save.world.active_weapon_slot = 2; // sparse slot 2 -> remaps to dense index 1!

        let mut w0 = SaveWeaponRecord::default();
        w0.title = "Synth_Legacy_Pistol".to_string();
        w0.manufacturer = "SynthMfg_A".to_string();
        w0.weapon_family = 0;
        w0.level = 10;
        w0.rarity_name = "Blue".to_string();
        w0.monetary_value = 600;
        w0.equipped_slot = Some(0);
        w0.mark = SaveItemMark::Favorite;
        save.weapons.push(w0);

        let mut w2 = SaveWeaponRecord::default();
        w2.title = "Synth_Legacy_Shotgun".to_string();
        w2.manufacturer = "SynthMfg_B".to_string();
        w2.weapon_family = 3;
        w2.level = 10;
        w2.rarity_name = "Purple".to_string();
        w2.monetary_value = 900;
        w2.equipped_slot = Some(2);
        w2.mark = SaveItemMark::Junk;
        save.weapons.push(w2);

        let mut g0 = SaveGearRecord::default();
        g0.slot_kind = SaveGearSlotKind::Shield;
        g0.title = "Synth_Legacy_Shield".to_string();
        g0.manufacturer = "SynthMfg_S".to_string();
        g0.level = 10;
        g0.rarity_name = "Green".to_string();
        g0.monetary_value = 450;
        g0.equipped = true;
        g0.mark = SaveItemMark::Favorite;
        save.gear.push(g0);

        assert!(!save.has_host_detail_extension());
        let bytes = save.encode_host_session().expect("encode legacy v1");
        let decoded = decode_host_session(&bytes).expect("decode legacy v1");

        let mut dst = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        dst.import_host_save(&decoded);

        let lo = dst.loadout().expect("reconstructed loadout");
        assert_eq!(lo.len(), 2);
        assert_eq!(lo.active_index(), 1, "sparse active_weapon_slot 2 must map to dense index 1");
        assert_eq!(lo.slots[0].display_name, "Synth_Legacy_Pistol");
        assert_eq!(lo.slots[1].display_name, "Synth_Legacy_Shotgun");
        assert_eq!(lo.slots[1].weapon_type, WeaponFamily::Shotgun);
        assert_eq!(lo.slots[1].stats.projectiles, Some(8.0));
        assert_eq!(dst.inventory().equipped_weapon_marks[0], ItemMark::Favorite);
        assert_eq!(dst.inventory().equipped_weapon_marks[1], ItemMark::Junk);
        let sh = dst.inventory().equipped_gear[GearSlotKind::Shield.index()]
            .as_ref()
            .expect("legacy shield restored");
        assert_eq!(sh.title, "Synth_Legacy_Shield");
        assert_eq!(sh.mark, ItemMark::Favorite);
        assert!(dst.host_max_shield() > 100.0);
    }

    #[test]
    fn wa10_menumap_continue_handoff_preserves_full_loadout_gear_sdus_and_badass_rank() {
        use crate::pause_movie::FRONT_END_MENU_MAP_NAME;

        let gun = make_synthetic_weapon(
            "Synth_Carryover_Rifle",
            "SynthVladof",
            WeaponFamily::AssaultRifle,
            "Epic",
            18,
            195.0,
            0.13,
            30,
            19,
            2.2,
            None,
            Some("slag"),
        );
        let mut src_inv = InventoryState::new();
        src_inv.equipped_weapon_marks[0] = ItemMark::Favorite;
        let mut sh = make_synthetic_shield("Synth_Carryover_Shield", 740.0, 140.0, 1.9, ItemMark::Favorite);
        sh.id = src_inv.alloc_id();
        src_inv.equipped_gear[GearSlotKind::Shield.index()] = Some(sh);

        let mut src = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_map_name("SouthernShelf_P")
        .with_loadout(PlayLoadout::new(vec![gun]))
        .with_inventory(src_inv)
        .with_money(7_777)
        .with_eridium(33);
        src.player_level = 18;
        src.badass_rank.rank = 999;
        src.badass_rank.spend_token(BadassStat::GunDamage);
        src.badass_rank_view = Some(BadassRankTabView {
            badass_rank: 999,
            badass_tokens: 5,
            bonus_stats_enabled: true,
            ..BadassRankTabView::default()
        });
        let _ = src.set_black_market_sdu_tier(BlackMarketSduKind::Grenade, 2);
        src.grenade_max = 5;
        src.grenade_count = 4;
        src.inventory.set_grenades(4, 5);

        let disk_save = decode_host_session(
            &src.export_host_save(3, "SouthernShelf_P")
                .encode_host_session()
                .expect("encode"),
        )
        .expect("decode");

        // Menumap_P starts with NO loadout and empty inventory; ContinueSession imports then
        // re-exports carryover via ActionBridge.
        let bridge = ActionBridge::default();
        let mut menumap = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        )
        .with_action_bridge(bridge.clone())
        .with_map_name(FRONT_END_MENU_MAP_NAME)
        .with_front_end_open(true, true, 3, Some("Lv 18 Maya".to_string()))
        .with_pending_continue_save(Some(disk_save));
        assert!(menumap.loadout().is_none());

        menumap.execute_front_end_action(FrontEndMenuAction::ContinueSession { save_slot: 3 });
        let carryover = bridge
            .take_session_save()
            .expect("Menumap ContinueSession must export carryover save");
        assert_eq!(carryover.weapons.len(), 1);
        assert_eq!(carryover.weapons[0].title, "Synth_Carryover_Rifle");
        assert_eq!(carryover.weapons[0].mark, SaveItemMark::Favorite);
        assert_eq!(carryover.gear.len(), 1);
        assert_eq!(carryover.gear[0].title, "Synth_Carryover_Shield");
        assert_eq!(carryover.world.badass_rank, 999);
        assert_eq!(carryover.world.badass_tokens, 5);
        assert!(
            carryover
                .ammo_pools
                .iter()
                .any(|p| p.pool_key == "Grenade" && p.current == 4 && p.max == 5 && p.sdu_level == 2)
        );
    }

    #[test]
    fn w6_3_menus_active_open_menu_kind_and_on_demand_background_readiness() {
        use crate::play::ui_layer::{BackgroundMenuExtractors, BackgroundMenuKind};
        use ow_assets::swf_movie::{PauseMenuSwfBundle, StatusMenuSwfBundle};

        let mut world = PlayWorld::new(
            test_world(),
            test_mover(),
            None,
            Rc::new(RefCell::new(PlayStats::default())),
        );
        assert_eq!(world.active_open_menu_kind(), None);

        world.pause_menu.open = true;
        assert_eq!(world.active_open_menu_kind(), Some(BackgroundMenuKind::Pause));
        world.pause_menu.open = false;

        world.fast_travel_menu.open = true;
        assert_eq!(
            world.active_open_menu_kind(),
            Some(BackgroundMenuKind::FastTravel)
        );
        world.fast_travel_menu.open = false;

        let _ = world.inventory.open(Some(0));
        world.active_status_tab = StatusMenuTab::Inventory;
        assert_eq!(
            world.active_open_menu_kind(),
            Some(BackgroundMenuKind::StatusMenu)
        );
        world.active_status_tab = StatusMenuTab::Skills;
        assert_eq!(world.active_open_menu_kind(), Some(BackgroundMenuKind::Skills));
        world.active_status_tab = StatusMenuTab::Map;
        assert_eq!(world.active_open_menu_kind(), Some(BackgroundMenuKind::Map));
        world.active_status_tab = StatusMenuTab::MissionLog;
        assert_eq!(
            world.active_open_menu_kind(),
            Some(BackgroundMenuKind::Missions)
        );

        // Verify `prepare_menu_for_open`, `poll_and_prepare_active_menu`, and
        // `apply_status_menu_actions` trigger on-demand readiness cleanly for background-queued
        // secondary menus.
        let mut ui = WindowedUiLayer::new();
        let empty_swf = vec![b'F', b'W', b'S', 9, 12, 0, 0, 0, 0, 0, 30, 0];
        let pause_swf = empty_swf.clone();
        let status_swf = empty_swf;
        let extractors = BackgroundMenuExtractors::new()
            .with_pause(move || {
                let mut assets = BTreeMap::new();
                assets.insert(
                    "UI_FrontEnd_TitleMenusClik/TitleMenusClik.swf".to_string(),
                    pause_swf.clone(),
                );
                Ok(PauseMenuSwfBundle::from_parts(pause_swf, assets, Vec::new()))
            })
            .with_status_menu(move || {
                let mut assets = BTreeMap::new();
                assets.insert("UI_StatusMenu/StatusMenu.swf".to_string(), status_swf.clone());
                Ok(StatusMenuSwfBundle::from_parts(
                    status_swf,
                    assets,
                    Vec::new(),
                    0,
                ))
            });
        ui.queue_background_menu_extractors(extractors);

        world.pause_menu.open = true;
        let _ = world.poll_and_prepare_active_menu(&mut ui);
        assert!(ui.has_bl2_pause());
        assert!(ui.prepare_menu_for_open(BackgroundMenuKind::Pause));

        apply_status_menu_actions(&mut ui, &[StatusMenuAction::SetTab(StatusMenuTab::Skills)]);
        assert_eq!(ui.active_status_tab(), StatusMenuTab::Skills);
        assert!(ui.has_bl2_inventory());
        assert_eq!(ui.poll_background_menu_loads().pending_remaining, 0);
    }
}
