//! Vending machine card detail builders and GPU 3D thumbnail encoding.
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Deterministic synthetic item ID for vendor stock/sell thumbnails (`>= 0x9000_0000_0000_0000` so
/// it never collides with live [`InventoryState`] monotonic IDs; **UNVERIFIED**).
pub(super) fn vendor_synthetic_item_id(machine_id: &str, tab_tag: u8, idx: usize, title: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    mix(&mut h, machine_id.as_bytes());
    mix(&mut h, &[0xff, tab_tag]);
    mix(&mut h, &(idx as u64).to_le_bytes());
    mix(&mut h, title.as_bytes());
    h | 0x9000_0000_0000_0000
}

pub(super) fn vendor_weapon_type_icon(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::AssaultRifle => "ar",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::SniperRifle => "Sniper",
        WeaponFamily::Launcher => "Rocket",
    }
}

pub(super) fn vendor_ammo_family_label(family: WeaponFamily) -> &'static str {
    match family {
        WeaponFamily::Pistol => "Pistol",
        WeaponFamily::Smg => "SMG",
        WeaponFamily::AssaultRifle => "Assault Rifle",
        WeaponFamily::Shotgun => "Shotgun",
        WeaponFamily::SniperRifle => "Sniper Rifle",
        WeaponFamily::Launcher => "Rocket",
    }
}

pub(super) fn vendor_compare_f64(cand: f64, equip: f64, higher_is_better: bool) -> VendorCompareArrow {
    if !cand.is_finite() || !equip.is_finite() {
        return VendorCompareArrow::None;
    }
    let delta = cand - equip;
    if delta.abs() < 1e-4 {
        return VendorCompareArrow::Equal;
    }
    let better = if higher_is_better { delta > 0.0 } else { delta < 0.0 };
    if better {
        VendorCompareArrow::Better
    } else {
        VendorCompareArrow::Worse
    }
}

/// Builds a rich BL2 [`VendorCardDetail`] for a rolled weapon [`LoadoutSlot`] (matching Inventory's
/// `ItemCard` stat layout & compare arrows; Wave 2, AI-assisted (Antigravity / Gemini 4 Neon);
/// **UNVERIFIED**).
pub(super) fn build_vendor_weapon_card_detail(
    slot: &LoadoutSlot,
    equipped_compare: Option<&LoadoutSlot>,
    has_external_thumbnail: bool,
) -> VendorCardDetail {
    let ws = &slot.stats;
    let dmg = if ws.damage.is_finite() { ws.damage.ceil().max(0.0) } else { 0.0 };
    let pellets = ws
        .projectiles
        .filter(|p| p.is_finite() && *p > 1.5)
        .map(|p| p.round() as u32);
    let dmg_display = match pellets {
        Some(n) => format!("{}x{n}", ow_core::fmt::fmt_f(dmg, 0)),
        None => ow_core::fmt::fmt_f(dmg, 0),
    };
    let acc = slot
        .card_accuracy
        .filter(|v| v.is_finite())
        .map(f64::from)
        .unwrap_or_else(|| {
            if !ws.spread_degrees.is_finite() || ws.spread_degrees <= 0.0 {
                100.0
            } else {
                (100.0 - ws.spread_degrees * 10.0).clamp(0.0, 100.0)
            }
        });
    let fire_rate = if ws.fire_interval.is_finite() && ws.fire_interval > 1e-4 {
        1.0 / ws.fire_interval
    } else {
        0.0
    };
    let reload = ws.reload_time.unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
    let mag = f64::from(ws.clip_size.unwrap_or(0).max(0));

    // Compare every vendor weapon against Maya's active equipped weapon regardless of weapon family
    // (confirmed visually in `05_real_vendor_weapons_buy.png`: Pistol equipped vs Sniper/SMG/AR vendor cards).
    let cmp = equipped_compare;
    let dmg_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        if !ws.damage.is_finite() || !eq.stats.damage.is_finite() {
            return VendorCompareArrow::None;
        }
        let cand_total = dmg * f64::from(pellets.unwrap_or(1));
        let eq_pellets = eq
            .stats
            .projectiles
            .filter(|p| p.is_finite() && *p > 1.5)
            .map_or(1.0, f64::round);
        let eq_total = eq.stats.damage.ceil().max(0.0) * eq_pellets;
        vendor_compare_f64(cand_total, eq_total, true)
    });
    let acc_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let eq_acc = eq
            .card_accuracy
            .filter(|v| v.is_finite())
            .map(f64::from)
            .unwrap_or_else(|| {
                if !eq.stats.spread_degrees.is_finite() || eq.stats.spread_degrees <= 0.0 {
                    100.0
                } else {
                    (100.0 - eq.stats.spread_degrees * 10.0).clamp(0.0, 100.0)
                }
            });
        vendor_compare_f64(acc, eq_acc, true)
    });
    let fr_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        if !ws.fire_interval.is_finite()
            || ws.fire_interval <= 1e-4
            || !eq.stats.fire_interval.is_finite()
            || eq.stats.fire_interval <= 1e-4
        {
            return VendorCompareArrow::None;
        }
        let eq_fr = 1.0 / eq.stats.fire_interval;
        vendor_compare_f64(fire_rate, eq_fr, true)
    });
    let rel_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        let eq_rel = eq
            .stats
            .reload_time
            .filter(|v| v.is_finite() && *v > 0.0)
            .unwrap_or(crate::weapon::DEFAULT_RELOAD_TIME);
        vendor_compare_f64(reload, eq_rel, false)
    });
    let mag_cmp = cmp.map_or(VendorCompareArrow::None, |eq| {
        vendor_compare_f64(mag, f64::from(eq.stats.clip_size.unwrap_or(0).max(0)), true)
    });

    let mut dmg_stat = VendorCardStat::new("Damage", dmg_display, "weaponDamage").with_compare(dmg_cmp);
    if let Some(p) = pellets {
        dmg_stat = dmg_stat.with_pellets(p);
    }
    let mut stats = vec![
        dmg_stat,
        VendorCardStat::new("Accuracy", ow_core::fmt::fmt_f(acc, 1), "weaponAccuracy")
            .with_compare(acc_cmp),
        VendorCardStat::new("Fire Rate", ow_core::fmt::fmt_f(fire_rate, 1), "weaponFireRate")
            .with_compare(fr_cmp),
        VendorCardStat::new("Reload Speed", ow_core::fmt::fmt_f(reload, 1), "weaponsReloadSpeed")
            .with_compare(rel_cmp),
        VendorCardStat::new("Magazine Size", ow_core::fmt::fmt_f(mag, 0), "weaponClipSize")
            .with_compare(mag_cmp),
    ];

    let element = slot
        .card_element
        .as_deref()
        .and_then(crate::loadout::normalize_card_element);
    let status_meta: Option<(Option<&'static str>, &'static str, &'static str)> = match element.as_deref() {
        Some("fire") => Some((Some("Burn Damage / sec."), "Ignite Chance", "elementFire")),
        Some("shock") => Some((Some("Shock Damage / sec."), "Electrocute Chance", "elementShock")),
        Some("corrosive") => Some((Some("Corrode Damage / sec."), "Corrode Chance", "elementCorrosive")),
        Some("slag") => Some((None, "Chance to Slag", "elementSlag")),
        _ => None,
    };
    if let Some((dps_label, chance_label, icon)) = status_meta {
        if let (Some(label), Some(raw_dps)) = (
            dps_label,
            slot.card_status_dps.filter(|v| v.is_finite() && *v > 0.0),
        ) {
            stats.push(VendorCardStat::new(
                label,
                ow_core::fmt::fmt_f(f64::from(raw_dps), 1),
                icon,
            ));
        }
        if let Some(raw_chance) = slot.card_status_chance.filter(|v| v.is_finite() && *v > 0.0) {
            stats.push(VendorCardStat::new(
                chance_label,
                format!("{}%", ow_core::fmt::fmt_f(f64::from(raw_chance), 1)),
                icon,
            ));
        }
    }

    let fun_stats: Vec<VendorFunStatLine> = slot
        .card_text_lines
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| VendorFunStatLine::bullet(l.trim()))
        .collect();

    VendorCardDetail {
        manufacturer: slot.manufacturer.trim().to_ascii_lowercase(),
        type_icon: Some(vendor_weapon_type_icon(slot.weapon_type).to_string()),
        element,
        level_requirement: (slot.level > 1).then_some(slot.level),
        stats,
        consumable_subtitle: None,
        fun_stats,
        fun_stats_markup: slot.card_fun_stats_markup.clone(),
        thumbnail_url: None,
        has_external_thumbnail,
    }
}

/// Strips `<...>` Flash HTML tags on UTF-8 boundaries so markup attributes never cause false
/// keyword matches during archetype inference (`UNVERIFIED` host helper).
fn strip_flash_html_tags(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_tag = false;
    for ch in input.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Maps a combat [`crate::stats::ShieldArchetype`] onto its vendor/HUD display badge
/// [`crate::vendor_movie::GearShieldArchetype`] (`None` for `Standard`; `UNVERIFIED` host mapping).
pub fn gear_shield_archetype_from_stats(
    arch: crate::stats::ShieldArchetype,
) -> Option<crate::vendor_movie::GearShieldArchetype> {
    use crate::stats::ShieldArchetype;
    use crate::vendor_movie::GearShieldArchetype;
    match arch {
        ShieldArchetype::Standard => None,
        ShieldArchetype::Amp { .. } => Some(GearShieldArchetype::Amp),
        ShieldArchetype::Nova { .. } => Some(GearShieldArchetype::Nova),
        ShieldArchetype::Spike { .. } => Some(GearShieldArchetype::Spike),
        ShieldArchetype::Turtle { .. } => Some(GearShieldArchetype::Turtle),
        ShieldArchetype::Booster { .. } => Some(GearShieldArchetype::Booster),
        ShieldArchetype::TedioreFastRecharge => Some(GearShieldArchetype::FastRecharge),
    }
}

/// Maps a combat [`crate::projectiles::GrenadeDeliveryKind`] onto its vendor/HUD display badge
/// [`crate::vendor_movie::GearGrenadeDelivery`] (`UNVERIFIED` host mapping).
pub fn gear_grenade_delivery_from_kind(
    kind: crate::projectiles::GrenadeDeliveryKind,
) -> crate::vendor_movie::GearGrenadeDelivery {
    use crate::projectiles::GrenadeDeliveryKind;
    use crate::vendor_movie::GearGrenadeDelivery;
    match kind {
        GrenadeDeliveryKind::Lobbed => GearGrenadeDelivery::Lobbed,
        GrenadeDeliveryKind::Longbow => GearGrenadeDelivery::Longbow,
        GrenadeDeliveryKind::Rubberized => GearGrenadeDelivery::Rubberized,
        GrenadeDeliveryKind::Homing => GearGrenadeDelivery::Homing,
        GrenadeDeliveryKind::Mirv { .. } => GearGrenadeDelivery::Mirv,
    }
}

fn infer_shield_archetype_from_text(text: &str) -> Option<crate::vendor_movie::GearShieldArchetype> {
    use crate::vendor_movie::GearShieldArchetype;
    if let Some(hit) = GearShieldArchetype::from_keywords(text) {
        return Some(hit);
    }
    let lower = text.to_ascii_lowercase();
    if lower.contains("tediorefastrecharge") || lower.contains("fastrecharge") {
        Some(GearShieldArchetype::FastRecharge)
    } else {
        None
    }
}

/// Infers a `#1486` [`crate::vendor_movie::GearArchetypeBadge`] for a shield or grenade mod
/// [`crate::inventory::GearItem`], inspecting title, flavor, stat labels/keys, tag-stripped
/// markup, and Tediore fast-recharge shield fallback (`UNVERIFIED` host heuristic).
pub fn infer_gear_archetype_badge(
    gear: &crate::inventory::GearItem,
) -> Option<crate::vendor_movie::GearArchetypeBadge> {
    use crate::inventory::GearSlotKind;
    use crate::vendor_movie::{GearArchetypeBadge, GearGrenadeDelivery};
    match gear.slot {
        GearSlotKind::Shield => {
            if let Some(hit) = infer_shield_archetype_from_text(&gear.title) {
                return Some(GearArchetypeBadge::Shield(hit));
            }
            if let Some(flavor) = gear.flavor.as_deref()
                && let Some(hit) = infer_shield_archetype_from_text(flavor)
            {
                return Some(GearArchetypeBadge::Shield(hit));
            }
            for st in &gear.stats {
                if let Some(hit) = infer_shield_archetype_from_text(&st.label)
                    .or_else(|| infer_shield_archetype_from_text(&st.key))
                {
                    return Some(GearArchetypeBadge::Shield(hit));
                }
            }
            if let Some(markup) = gear.fun_stats_markup.as_deref() {
                let plain = strip_flash_html_tags(markup);
                if let Some(hit) = infer_shield_archetype_from_text(&plain) {
                    return Some(GearArchetypeBadge::Shield(hit));
                }
            }
            if gear.manufacturer.trim().eq_ignore_ascii_case("tediore") {
                return Some(GearArchetypeBadge::Shield(
                    crate::vendor_movie::GearShieldArchetype::FastRecharge,
                ));
            }
            None
        }
        GearSlotKind::GrenadeMod => {
            if let Some(hit) = GearGrenadeDelivery::from_keywords(&gear.title) {
                return Some(GearArchetypeBadge::Grenade(hit));
            }
            if let Some(flavor) = gear.flavor.as_deref()
                && let Some(hit) = GearGrenadeDelivery::from_keywords(flavor)
            {
                return Some(GearArchetypeBadge::Grenade(hit));
            }
            for st in &gear.stats {
                if let Some(hit) = GearGrenadeDelivery::from_keywords(&st.label)
                    .or_else(|| GearGrenadeDelivery::from_keywords(&st.key))
                {
                    return Some(GearArchetypeBadge::Grenade(hit));
                }
            }
            if let Some(markup) = gear.fun_stats_markup.as_deref() {
                let plain = strip_flash_html_tags(markup);
                if let Some(hit) = GearGrenadeDelivery::from_keywords(&plain) {
                    return Some(GearArchetypeBadge::Grenade(hit));
                }
            }
            None
        }
        GearSlotKind::ClassMod | GearSlotKind::Relic => None,
    }
}

/// Formats a vendor list row HTML snippet with an appended `#1486` shield/grenade archetype badge
/// when one applies (`UNVERIFIED` host markup).
pub fn format_vendor_row_with_archetype_badge(
    row: &crate::vendors::VendorRowView,
    detail: Option<&VendorCardDetail>,
    selected: bool,
) -> String {
    crate::vendor_movie::format_vendor_row_html_with_archetype(row, detail, selected)
}

/// Formats a concise compare-panel archetype readout comparing candidate vs equipped gear badges
/// (e.g. `"[NOVA] vs [AMP]"` or `"[LONGBOW]"`; `UNVERIFIED` host wording).
pub fn format_vendor_compare_archetype_line(
    candidate: Option<crate::vendor_movie::GearArchetypeBadge>,
    equipped: Option<crate::vendor_movie::GearArchetypeBadge>,
) -> Option<String> {
    match (candidate, equipped) {
        (Some(cand), Some(eq)) => Some(format!("{} vs {}", cand.short_tag(), eq.short_tag())),
        (Some(cand), None) => Some(cand.short_tag().to_string()),
        (None, Some(eq)) => Some(format!("vs {}", eq.short_tag())),
        (None, None) => None,
    }
}

/// Builds a rich BL2 [`VendorCardDetail`] for a non-weapon [`crate::inventory::GearItem`], including
/// stat compare arrows against Maya's currently equipped gear in the same slot (PP4; **UNVERIFIED**)
/// and `#1486` shield/grenade archetype badge lines (Wave 35; **UNVERIFIED**).
pub(super) fn build_vendor_gear_card_detail(
    gear: &crate::inventory::GearItem,
    equipped_compare: Option<&crate::inventory::GearItem>,
    has_external_thumbnail: bool,
) -> VendorCardDetail {
    let cmp_gear = equipped_compare.filter(|eq| eq.slot == gear.slot);
    let stats: Vec<VendorCardStat> = gear
        .stats
        .iter()
        .map(|st| {
            let norm_key = st.key.trim().to_ascii_lowercase();
            let icon = crate::inventory::gear_stat_icon(&norm_key);
            let arrow = cmp_gear
                .and_then(|eq| {
                    eq.stats
                        .iter()
                        .find(|es| {
                            (!st.key.is_empty() && es.key.eq_ignore_ascii_case(&st.key))
                                || (!st.label.is_empty() && es.label.eq_ignore_ascii_case(&st.label))
                        })
                        .and_then(|es| {
                            st.higher_is_better
                                .or(es.higher_is_better)
                                .map(|hib| vendor_compare_f64(f64::from(st.value), f64::from(es.value), hib))
                        })
                })
                .unwrap_or(VendorCompareArrow::None);
            VendorCardStat::new(st.label.clone(), st.display.clone(), icon).with_compare(arrow)
        })
        .collect();
    let archetype_badge = infer_gear_archetype_badge(gear);
    let mut fun_stats = Vec::with_capacity(2);
    if let Some(badge) = archetype_badge {
        fun_stats.push(VendorFunStatLine {
            text: format!("{} {}", badge.short_tag(), badge.summary_hint()),
            color_hex: Some(badge.color_hex() & 0x00FF_FFFF),
            bulleted: false,
        });
    }
    if let Some(flavor) = gear
        .flavor
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        fun_stats.push(VendorFunStatLine::bullet(flavor));
    }
    let fun_stats_markup = match (archetype_badge, gear.fun_stats_markup.as_deref()) {
        (Some(badge), Some(markup)) if !markup.trim().is_empty() => {
            if markup.contains(badge.short_tag()) {
                Some(markup.to_string())
            } else {
                Some(format!(
                    "{}\n{markup}",
                    crate::vendor_movie::format_gear_archetype_card_line_html(&badge)
                ))
            }
        }
        (_, markup) => markup.map(str::to_string),
    };
    VendorCardDetail {
        manufacturer: gear.manufacturer.trim().to_ascii_lowercase(),
        type_icon: Some(gear.slot.movie_type_icon().to_string()),
        element: gear.element.clone(),
        level_requirement: (gear.level > 1).then_some(gear.level),
        stats,
        consumable_subtitle: None,
        fun_stats,
        fun_stats_markup,
        thumbnail_url: None,
        has_external_thumbnail,
    }
}

/// Builds a [`VendorCardDetail`] and optional 3D [`VendorThumbItem`] for a single vending machine
/// stock row (Wave 2 & PP4, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
pub(super) fn build_vendor_stock_card_detail(
    stock: &crate::vendors::VendorStockItem,
    synth_id: u64,
    equipped_compare: Option<&LoadoutSlot>,
    equipped_gear: &[Option<crate::inventory::GearItem>; 4],
) -> (VendorCardDetail, Option<VendorThumbItem>) {
    match &stock.kind {
        VendorItemKind::Weapon { slot } => {
            let detail = build_vendor_weapon_card_detail(slot, equipped_compare, true);
            let thumb = VendorThumbItem::Weapon {
                item_id: synth_id,
                slot: (**slot).clone(),
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Ammo { family, amount } => {
            let is_grenade = stock.title.to_ascii_lowercase().contains("grenade");
            let type_icon = if is_grenade {
                "Grenade"
            } else {
                vendor_weapon_type_icon(*family)
            };
            let bullet = if is_grenade {
                format!("Contains {amount} grenades.")
            } else {
                format!("Contains {amount} {} rounds.", vendor_ammo_family_label(*family))
            };
            let spec = crate::gear_visuals::GearVisualSpec::ammo_pickup(*family, is_grenade);
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: if is_grenade {
                    crate::inventory::GearSlotKind::GrenadeMod
                } else {
                    crate::inventory::GearSlotKind::Relic
                },
                spec,
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: Some(type_icon.to_string()),
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Ammunition".to_string()),
                fun_stats: vec![VendorFunStatLine::bullet(bullet)],
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Health { heal_fraction } => {
            let pct = if heal_fraction.is_finite() {
                (heal_fraction.clamp(0.0, 1.0) * 100.0).round() as u32
            } else {
                100
            };
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Shield,
                spec: crate::gear_visuals::GearVisualSpec::health_vial(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: Some("health".to_string()),
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Health".to_string()),
                fun_stats: vec![VendorFunStatLine::bullet(format!("Restores {pct}% Health."))],
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::Gear {
            category,
            description,
        } => {
            if let Some(slot_kind) = crate::inventory::GearSlotKind::from_category_hint(category) {
                let gear = crate::inventory::gear_item_from_vendor(
                    synth_id,
                    slot_kind,
                    &stock.title,
                    &stock.rarity_name,
                    stock.item_level.max(1) as u32,
                    stock.monetary_value,
                    description,
                );
                let has_3d = gear.visual.has_3d_asset();
                let eq_gear = equipped_gear[slot_kind.index()].as_ref();
                let detail = build_vendor_gear_card_detail(&gear, eq_gear, has_3d);
                let thumb = has_3d.then(|| VendorThumbItem::Gear {
                    item_id: synth_id,
                    kind: gear.slot,
                    spec: gear.visual.clone(),
                    rarity_color: gear.rarity_color,
                });
                (detail, thumb)
            } else {
                let detail = VendorCardDetail {
                    manufacturer: String::new(),
                    type_icon: None,
                    element: None,
                    level_requirement: (stock.item_level > 1).then_some(stock.item_level as u32),
                    stats: Vec::new(),
                    consumable_subtitle: Some(category.clone()),
                    fun_stats: (!description.trim().is_empty())
                        .then(|| vec![VendorFunStatLine::bullet(description.trim())])
                        .unwrap_or_default(),
                    fun_stats_markup: None,
                    thumbnail_url: None,
                    has_external_thumbnail: false,
                };
                (detail, None)
            }
        }
        VendorItemKind::BackpackSdu {
            extra_slots,
            description,
        } => {
            let mut fun_stats = vec![VendorFunStatLine::bullet(format!(
                "Adds +{extra_slots} Backpack slots."
            ))];
            if !description.trim().is_empty() {
                fun_stats.push(VendorFunStatLine::bullet(description.trim()));
            }
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Relic,
                spec: crate::gear_visuals::GearVisualSpec::eridium_container(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: None,
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Storage Deck Upgrade".to_string()),
                fun_stats,
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
        VendorItemKind::EridiumPreview { description } => {
            let thumb = VendorThumbItem::Gear {
                item_id: synth_id,
                kind: crate::inventory::GearSlotKind::Relic,
                spec: crate::gear_visuals::GearVisualSpec::eridium_bar(),
                rarity_color: stock.rarity_color,
            };
            let detail = VendorCardDetail {
                manufacturer: String::new(),
                type_icon: None,
                element: None,
                level_requirement: None,
                stats: Vec::new(),
                consumable_subtitle: Some("Black Market".to_string()),
                fun_stats: (!description.trim().is_empty())
                    .then(|| vec![VendorFunStatLine::bullet(description.trim())])
                    .unwrap_or_default(),
                fun_stats_markup: None,
                thumbnail_url: None,
                has_external_thumbnail: true,
            };
            (detail, Some(thumb))
        }
    }
}


/// Renders GPU 3D thumbnails onto visible Vending Machine stock cells & `ITEM OF THE DAY` box
/// reusing [`InventoryThumbLayer::encode_with_tilt`] (`Bl2VendorMovieDriver::visual_layout()`;
/// Wave 2, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
#[allow(clippy::too_many_arguments)]
pub(super) fn encode_vendor_3d_thumbs(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    vendor_layout: &VendorVisualLayout,
    payload: &VendorThumbPayload,
    cooked: &Option<PathBuf>,
    inventory_thumbs: &mut Option<InventoryThumbLayer>,
    weapon_builder: Option<&mut crate::inventory_thumbs::ThumbWeaponAssembler<'_>>,
    gear_builder: Option<&mut ThumbGearAssembler<'_>>,
) {
    if payload.featured.is_none() && payload.rows.is_empty() {
        return;
    }
    let mut weapon_slots = BTreeMap::new();
    let mut gear_visuals = BTreeMap::new();
    let mut inv_layout = InventoryVisualLayout {
        tilt: vendor_layout.tilt,
        backpack_clip_rect: vendor_layout.list_clip_rect,
        card_occluders: vendor_layout.card_occluders.clone(),
        is_compare_or_inspect: false,
        ..InventoryVisualLayout::default()
    };

    let mut register_cell = |vcell: &crate::vendor_movie::VendorCellVisualSlot,
                             item: &VendorThumbItem|
     -> CellVisualSlot {
        match item {
            VendorThumbItem::Weapon { item_id, slot } => {
                weapon_slots.insert(*item_id, slot.clone());
                CellVisualSlot {
                    screen_rect: vcell.screen_rect,
                    item_id: Some(*item_id),
                    is_weapon: true,
                    weapon_family: Some(slot.weapon_type),
                    gear_slot: None,
                    rarity_color: vcell.rarity_color,
                    selected: vcell.selected,
                    empty: false,
                    locked: false,
                    favorite_rect: None,
                    trash_rect: None,
                }
            }
            VendorThumbItem::Gear {
                item_id,
                kind,
                spec,
                rarity_color,
            } => {
                gear_visuals.insert(*item_id, spec.clone());
                CellVisualSlot {
                    screen_rect: vcell.screen_rect,
                    item_id: Some(*item_id),
                    is_weapon: false,
                    weapon_family: None,
                    gear_slot: Some(*kind),
                    rarity_color: *rarity_color,
                    selected: vcell.selected,
                    empty: false,
                    locked: false,
                    favorite_rect: None,
                    trash_rect: None,
                }
            }
        }
    };

    if let (Some(iotd_slot), Some(feat_item)) = (vendor_layout.iotd_cell.as_ref(), payload.featured.as_ref())
        && !iotd_slot.sold_out
    {
        inv_layout.equipped_cells[0] = Some(register_cell(iotd_slot, feat_item));
    }
    for cell in &vendor_layout.stock_cells {
        if !cell.sold_out
            && let Some(row_idx) = cell.row_index
            && let Some(item) = payload.rows.get(&row_idx)
        {
            inv_layout.backpack_cells.push(register_cell(cell, item));
        }
    }
    if inv_layout.equipped_cells[0].is_none() && inv_layout.backpack_cells.is_empty() {
        return;
    }

    let synth_view = InventoryOverlayView {
        focus: crate::inventory::InventoryPanelFocus::Backpack,
        equipped_cursor: 0,
        backpack_cursor: 0,
        backpack_scroll: 0,
        sort_mode: crate::inventory::InventorySortMode::All,
        compare_active: false,
        pending_swap_label: None,
        backpack_used: 0,
        backpack_capacity: 12,
        money: 0,
        eridium: 0,
        player_level: 8,
        ammo_pools: Vec::new(),
        equipped_weapons: [None, None, None, None],
        equipped_gear: [None, None, None, None],
        backpack_rows: Vec::new(),
        selected_card: None,
        compare_card: None,
        toast: None,
        weapon_slots,
        gear_visuals,
        revision: 1,
        transfer_from_equipped: false,
        slots_unlocked: 4,
        inspect_open: false,
        inspect_yaw_deg: 0.0,
        inspect_pitch_deg: 0.0,
        inspect_zoom: 1.0,
        selected_empty_backpack_slot: false,
    };

    // Render all visible vendor shelf cells + Item of the Day immediately so opening Marcus's
    // Ammo Dump / Weapons / Zed's Meds never leaves trailing rows stuck on a 2D fallback icon
    // (`04_real_vendor_ammo_buy.png`; `UNVERIFIED` host budget).
    const VENDOR_MAX_THUMBS_PER_FRAME: usize = 8;
    let thumbs = inventory_thumbs
        .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
    thumbs.encode_with_tilt(
        device,
        queue,
        encoder,
        target,
        format,
        size,
        &synth_view,
        &inv_layout,
        Some(vendor_layout.tilt),
        VENDOR_MAX_THUMBS_PER_FRAME,
        weapon_builder,
        gear_builder,
    );
}

/// Host preview minimum skill points granted when `player_level < SKILL_TRAINING_LEVEL` (level 5)
/// so opening `K` / `Skills` immediately lets the player unlock Phaselock and invest points across
/// `Motion`, `Harmony`, and `Cataclysm` (**UNVERIFIED** host preview default; lane A6).
pub const HOST_PREVIEW_MIN_SKILL_POINTS: u32 = 6;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::{GearItem, GearSlotKind, GearStatRow};
    use crate::loadout::GestaltParts;

    fn make_weapon(
        name: &str,
        family: WeaponFamily,
        damage: f64,
        fire_interval: f64,
        reload_time: f64,
        clip_size: i32,
        spread: f64,
    ) -> LoadoutSlot {
        let mut stats = WeaponStats::new(damage, fire_interval, None, Some(10000.0));
        stats.reload_time = Some(reload_time);
        stats.clip_size = Some(clip_size);
        stats.spread_degrees = spread;
        LoadoutSlot::new(
            name.to_string(),
            "Dahl".to_string(),
            family,
            "Common".to_string(),
            3,
            stats,
            GestaltParts::default(),
        )
    }

    #[test]
    fn vendor_weapon_card_handles_non_finite_equipped_stats_without_false_arrows() {
        let cand = make_weapon("Repeater", WeaponFamily::Pistol, 20.0, 0.25, 1.8, 12, 2.0);
        let mut broken_eq = make_weapon("Broken", WeaponFamily::Pistol, f64::NAN, 0.0, f64::NAN, 12, f64::NAN);
        broken_eq.stats.damage = f64::NAN;
        broken_eq.stats.fire_interval = 0.0;
        broken_eq.stats.reload_time = Some(f64::NAN);
        broken_eq.stats.spread_degrees = f64::NAN;

        let detail = build_vendor_weapon_card_detail(&cand, Some(&broken_eq), false);
        let by_label = |lbl: &str| {
            detail
                .stats
                .iter()
                .find(|s| s.label == lbl)
                .map(|s| s.compare)
                .unwrap_or(VendorCompareArrow::None)
        };
        assert_eq!(by_label("Damage"), VendorCompareArrow::None);
        assert_eq!(by_label("Fire Rate"), VendorCompareArrow::None);
        // NaN reload falls back to DEFAULT_RELOAD_TIME, still finite and valid.
        assert_ne!(by_label("Reload Speed"), VendorCompareArrow::None);
        assert_eq!(by_label("Magazine Size"), VendorCompareArrow::Equal);
    }

    #[test]
    fn vendor_gear_card_normalizes_stat_key_case_for_icons_and_lower_is_better_arrows() {
        let eq_shield = GearItem::new(
            1,
            GearSlotKind::Shield,
            "Basic Shield".to_string(),
            "Pangolin".to_string(),
            "Common".to_string(),
            2,
            50,
            vec![
                GearStatRow::new("Capacity", "Capacity", 60.0, "60", 0, Some(true)),
                GearStatRow::new("RechargeRate", "Recharge Rate", 12.0, "12", 0, Some(true)),
                GearStatRow::new("RechargeDelay", "Recharge Delay", 3.5, "3.5", 1, Some(false)),
            ],
            None,
        );
        let cand_shield = GearItem::new(
            2,
            GearSlotKind::Shield,
            "Quick Shield".to_string(),
            "Tediore".to_string(),
            "Uncommon".to_string(),
            3,
            90,
            vec![
                GearStatRow::new("Capacity", "Capacity", 80.0, "80", 0, Some(true)),
                GearStatRow::new("RechargeRate", "Recharge Rate", 10.0, "10", 0, Some(true)),
                GearStatRow::new("RechargeDelay", "Recharge Delay", 2.1, "2.1", 1, Some(false)),
            ],
            None,
        );

        let detail = build_vendor_gear_card_detail(&cand_shield, Some(&eq_shield), false);
        assert_eq!(detail.stats.len(), 3);
        assert_eq!(detail.stats[0].icon, "shieldCapacity");
        assert_eq!(detail.stats[0].compare, VendorCompareArrow::Better);
        assert_eq!(detail.stats[1].icon, "shieldRechargeRate");
        assert_eq!(detail.stats[1].compare, VendorCompareArrow::Worse);
        assert_eq!(detail.stats[2].icon, "shieldRechargeDelay");
        // Lower recharge delay (2.1 < 3.5) is Better.
        assert_eq!(detail.stats[2].compare, VendorCompareArrow::Better);
    }

    #[test]
    fn vendor_grenade_card_lower_fuse_time_is_better() {
        let eq_gren = GearItem::new(
            10,
            GearSlotKind::GrenadeMod,
            "Lobbed Frag".to_string(),
            "Vladof".to_string(),
            "Common".to_string(),
            3,
            40,
            vec![
                GearStatRow::new("damage", "Grenade Damage", 120.0, "120", 0, Some(true)),
                GearStatRow::new("fusetime", "Fuse Time", 2.2, "2.2", 1, Some(false)),
            ],
            None,
        );
        let cand_gren = GearItem::new(
            11,
            GearSlotKind::GrenadeMod,
            "Bonus Package MIRV".to_string(),
            "Torgue".to_string(),
            "Rare".to_string(),
            4,
            180,
            vec![
                GearStatRow::new("damage", "Grenade Damage", 160.0, "160", 0, Some(true)),
                GearStatRow::new("fusetime", "Fuse Time", 1.1, "1.1", 1, Some(false)),
            ],
            None,
        );

        let detail = build_vendor_gear_card_detail(&cand_gren, Some(&eq_gren), false);
        assert_eq!(detail.stats[0].icon, "weaponDamage");
        assert_eq!(detail.stats[0].compare, VendorCompareArrow::Better);
        assert_eq!(detail.stats[1].compare, VendorCompareArrow::Better);
    }
}

