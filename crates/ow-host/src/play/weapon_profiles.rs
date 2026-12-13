//! Weapon firing profile extraction and slot-part resolution for [`PlayWorld`].
//! Extracted from `play.rs` without behaviour change (AI-assisted (Antigravity / Gemini 4 Neon)).

use super::*;

/// Builds a clean fallback [`WeaponFiringProfile`] from a [`LoadoutSlot`]'s manufacturer and card metadata when no
/// cooked `.upk` packages are available (e.g. synthetic tests; manufacturer quirks & default durations **UNVERIFIED**).
pub fn fallback_firing_profile_for_slot(slot: &LoadoutSlot) -> WeaponFiringProfile {
    let mut profile = WeaponFiringProfile::default_hitscan();
    let mfr_hint = if !slot.manufacturer.trim().is_empty() && !slot.manufacturer.eq_ignore_ascii_case("Unknown") {
        slot.manufacturer.as_str()
    } else {
        slot.weapon_type_path.as_deref().unwrap_or("")
    };
    profile.quirks = ManufacturerQuirks::for_manufacturer_name(mfr_hint);
    if let Some(elem) = slot.card_element.as_deref().map(DamageElement::from_str_lossy) {
        profile.element = elem;
    }
    let status_dps = slot.card_status_dps.map(f64::from).filter(|v| v.is_finite() && *v > 0.0).unwrap_or(0.0);
    let status_chance = slot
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
    profile
}

/// Attaches `profile` to `slot.stats` and rebuilds `slot.gun` while preserving any current magazine/reserve ammo.
pub fn attach_firing_profile_to_slot(slot: &mut LoadoutSlot, profile: WeaponFiringProfile) {
    let prev_ammo = slot.gun.ammo();
    slot.stats.firing_profile = profile;
    let mut gun = Gun::new(Ok(slot.stats.clone()));
    if let Some(a) = prev_ammo {
        gun.sync_ammo(a.in_clip, a.total_ammo);
    }
    slot.gun = gun;
}

pub(super) fn part_list_typer() -> SchemaTyper {
    let mut typer = SchemaTyper::new_empty();
    let _ = typer.add_text("WeightedParts=StructProperty:WeightedPart\n");
    typer
}

pub(super) fn find_export_ci(pkg: &Package, object_path: &str) -> Option<i32> {
    if object_path.is_empty() {
        return None;
    }
    for idx in 1..=pkg.exports.len() {
        let Ok(export_i32) = i32::try_from(idx) else {
            break;
        };
        if let Ok(p) = pkg.path_of(export_i32)
            && p.eq_ignore_ascii_case(object_path)
        {
            return Some(export_i32);
        }
    }
    pkg.find_export(object_path).ok().flatten()
}

pub(super) fn export_class_short_name(pkg: &Package, export_idx: i32) -> String {
    let Ok(obj) = pkg.object(export_idx) else {
        return String::new();
    };
    if obj.class == 0 {
        return String::new();
    }
    pkg.object(obj.class).map(|c| c.name.clone()).unwrap_or_default()
}

pub(super) fn read_entries_with_typer(pkg: &Package, export_idx: i32, typer: &SchemaTyper) -> Option<Vec<PropEntry>> {
    props::read_tagged(pkg, export_idx, 4, typer)
        .or_else(|_| props::read_tagged(pkg, export_idx, 4, &props::NoArrayTypes))
        .ok()
        .map(|t| t.entries)
}

pub(super) fn collect_weighted_part_paths(pkg: &Package, entries: &[PropEntry], field_name: &str, out: &mut Vec<String>) {
    let Some(PropValue::Struct { fields, .. }) = entries
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(field_name))
        .map(|e| &e.value)
    else {
        return;
    };
    let Some(PropValue::Array(items)) = fields
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case("WeightedParts"))
        .map(|e| &e.value)
    else {
        return;
    };
    for item in items {
        let PropValue::Struct { fields: wf, .. } = item else {
            continue;
        };
        if let Some(PropValue::Object(r)) = wf
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case("Part"))
            .map(|e| &e.value)
            && *r != 0
            && let Ok(path) = pkg.path_of(*r)
            && !path.is_empty()
            && !path.rsplit('.').next().unwrap_or(&path).to_ascii_lowercase().ends_with("_none")
            && !out.iter().any(|existing| existing.eq_ignore_ascii_case(&path))
        {
            out.push(path);
        }
    }
}

pub(super) fn export_matches_slot_fragments(pkg: &Package, idx: i32, slot: &LoadoutSlot) -> bool {
    let Ok(tagged) = props::read_tagged(pkg, idx, 4, &props::NoArrayTypes) else {
        return false;
    };
    let entries = tagged.entries;
    for e in &entries {
        match (e.name.as_str(), &e.value) {
            ("GestaltModeSkeletalMeshName", PropValue::Name(n) | PropValue::Str(n)) => {
                if slot.gestalt_fragments.iter().any(|f| f.eq_ignore_ascii_case(n.trim())) {
                    return true;
                }
            }
            ("NongestaltSkeletalMesh", PropValue::Object(r)) if *r != 0 => {
                if let Ok(ng_path) = pkg.path_of(*r) {
                    let short = ng_path.rsplit('.').next().unwrap_or(&ng_path);
                    if slot.nongestalt_meshes.iter().any(|m| m.eq_ignore_ascii_case(&ng_path))
                        || slot.gestalt_fragments.iter().any(|f| f.eq_ignore_ascii_case(short))
                    {
                        return true;
                    }
                }
            }
            _ => {}
        }
    }
    false
}

pub(super) fn part_matches_slot_fragments(pkg: &Package, part_path: &str, slot: &LoadoutSlot) -> bool {
    let Some(idx) = find_export_ci(pkg, part_path) else {
        return false;
    };
    export_matches_slot_fragments(pkg, idx, slot)
}

/// Resolves a rolled [`LoadoutSlot`]'s `(barrel_part, elemental_part)` UE3 object paths from `pkg` using the
/// balance's `WeaponPartListCollection` / `RuntimePartListCollection` (`BarrelPartData` / `ElementalPartData`)
/// and matching against `slot.gestalt_fragments` / `slot.nongestalt_meshes` / `slot.card_element` (**UNVERIFIED**
/// host lookup helper; zero hardcoded per-gun names).
pub fn resolve_slot_parts_from_package(pkg: &Package, slot: &LoadoutSlot) -> (Option<String>, Option<String>) {
    let typer = part_list_typer();
    let mut barrel_candidates: Vec<String> = Vec::new();
    let mut elem_candidates: Vec<String> = Vec::new();

    // 1. Walk WeaponBalanceDefinition -> BaseDefinition chain (up to 4 hops) collecting BarrelPartData / ElementalPartData.
    // Child balances own their overridden part lists: never let a BaseDefinition clobber an already-populated slot list.
    if let Some(mut cur_path) = slot.balance_path.clone() {
        for _ in 0..4 {
            let Some(bal_idx) = find_export_ci(pkg, &cur_path) else {
                break;
            };
            let Some(bal_entries) = read_entries_with_typer(pkg, bal_idx, &typer) else {
                break;
            };
            let mut level_barrels: Vec<String> = Vec::new();
            let mut level_elems: Vec<String> = Vec::new();
            // Inline RuntimePartListCollection (if present on balance).
            if let Some(PropValue::Struct { fields, .. }) = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("RuntimePartListCollection"))
                .map(|e| &e.value)
            {
                if barrel_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, fields, "BarrelPartData", &mut level_barrels);
                }
                if elem_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, fields, "ElementalPartData", &mut level_elems);
                }
            }
            // Referenced WeaponPartListCollection object.
            if let Some(PropValue::Object(r)) = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("WeaponPartListCollection"))
                .map(|e| &e.value)
                && *r != 0
                && let Ok(coll_path) = pkg.path_of(*r)
                && let Some(coll_idx) = find_export_ci(pkg, &coll_path)
                && let Some(coll_entries) = read_entries_with_typer(pkg, coll_idx, &typer)
            {
                if barrel_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, &coll_entries, "BarrelPartData", &mut level_barrels);
                }
                if elem_candidates.is_empty() {
                    collect_weighted_part_paths(pkg, &coll_entries, "ElementalPartData", &mut level_elems);
                }
            }
            if barrel_candidates.is_empty() {
                barrel_candidates = level_barrels;
            }
            if elem_candidates.is_empty() {
                elem_candidates = level_elems;
            }
            if !barrel_candidates.is_empty() && !elem_candidates.is_empty() {
                break;
            }
            let next_base = bal_entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case("BaseDefinition"))
                .and_then(|e| match e.value {
                    PropValue::Object(r) if r != 0 => pkg.path_of(r).ok(),
                    _ => None,
                });
            match next_base {
                Some(b) if !b.eq_ignore_ascii_case(&cur_path) => cur_path = b,
                _ => break,
            }
        }
    }

    let barrel = if barrel_candidates.len() == 1 {
        Some(barrel_candidates.remove(0))
    } else if !barrel_candidates.is_empty() {
        barrel_candidates
            .iter()
            .find(|p| part_matches_slot_fragments(pkg, p, slot))
            .cloned()
            .or_else(|| barrel_candidates.into_iter().next())
    } else {
        None
    };

    let elem_hint = slot.card_element.as_deref().map(DamageElement::from_str_lossy);
    let wants_element = elem_hint.is_some_and(|e| e != DamageElement::Normal);
    let elemental = if elem_candidates.is_empty() {
        None
    } else if wants_element {
        if elem_candidates.len() == 1 {
            Some(elem_candidates.remove(0))
        } else {
            elem_candidates
                .iter()
                .find(|p| {
                    elem_hint
                        .is_some_and(|want| want != DamageElement::Normal && DamageElement::from_str_lossy(p) == want)
                })
                .or_else(|| elem_candidates.iter().find(|p| part_matches_slot_fragments(pkg, p, slot)))
                .cloned()
        }
    } else {
        // Non-elemental card: only bind an elemental part if the rolled weapon explicitly carries its mesh fragment.
        elem_candidates
            .iter()
            .find(|p| part_matches_slot_fragments(pkg, p, slot))
            .cloned()
    };

    if barrel.is_some() && (elemental.is_some() || !wants_element) {
        return (barrel, elemental);
    }

    // 2. Fallback: match WeaponPartDefinition exports in `pkg` against `slot.gestalt_fragments` / `nongestalt_meshes`.
    let mut found_barrel = barrel;
    let mut found_elem = elemental;
    if !slot.gestalt_fragments.is_empty() || !slot.nongestalt_meshes.is_empty() {
        for idx in 1..=pkg.exports.len() {
            if found_barrel.is_some() && (found_elem.is_some() || !wants_element) {
                break;
            }
            let Ok(export_i32) = i32::try_from(idx) else {
                break;
            };
            if !export_class_short_name(pkg, export_i32).eq_ignore_ascii_case("WeaponPartDefinition") {
                continue;
            }
            let Ok(path) = pkg.path_of(export_i32) else {
                continue;
            };
            let lower = path.to_ascii_lowercase();
            let looks_barrel = lower.contains("barrel") && found_barrel.is_none();
            let looks_elem = lower.contains("elemental") && found_elem.is_none() && wants_element;
            if !looks_barrel && !looks_elem {
                continue;
            }
            if export_matches_slot_fragments(pkg, export_i32, slot) {
                if looks_barrel {
                    found_barrel = Some(path);
                } else if looks_elem {
                    found_elem = Some(path);
                }
            }
        }
    }

    (found_barrel, found_elem)
}

pub(super) fn slot_query<'a>(
    slot: &'a LoadoutSlot,
    barrel_part: Option<&'a str>,
    elemental_part: Option<&'a str>,
) -> WeaponPackageQuery<'a> {
    let elem_hint = slot.card_element.as_deref().map(DamageElement::from_str_lossy);
    let status_dps = slot
        .card_status_dps
        .map(f64::from)
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let status_chance = slot
        .card_status_chance
        .map(|c| (f64::from(c) / 100.0).clamp(0.0, 1.0))
        .filter(|v| v.is_finite() && *v > 0.0)
        .unwrap_or(0.0);
    let status_duration_s = if status_dps > 0.0 || status_chance > 0.0 {
        elem_hint.map_or(0.0, default_status_duration_s)
    } else {
        0.0
    };
    let mut q = WeaponPackageQuery::new(slot.weapon_type_path.as_deref().unwrap_or(""));
    q.barrel_part = barrel_part;
    q.elemental_part = elemental_part;
    q.manufacturer = Some(slot.manufacturer.as_str());
    q.element_hint = elem_hint;
    q.card_damage = slot.stats.damage;
    q.status_dps = status_dps;
    q.status_duration_s = status_duration_s;
    q.status_chance = status_chance;
    q
}

/// Extracts a generic, part-driven [`WeaponFiringProfile`] for `slot` from its owning package `primary_pkg` and
/// optional base `startup_pkg` (used for `Default__<Class>` defaults and cross-package base `WeaponTypeDefinition`
/// inheritance on DLC weapons).
pub fn extract_slot_firing_profile_from_packages(
    slot: &LoadoutSlot,
    primary_pkg: &Package,
    startup_pkg: Option<&Package>,
    explicit_parts: Option<&[(String, String)]>,
) -> WeaponFiringProfile {
    let (explicit_barrel, explicit_elem) = match explicit_parts {
        Some(parts) => (
            parts
                .iter()
                .find(|(s, _)| s.eq_ignore_ascii_case("Barrel"))
                .map(|(_, p)| p.clone()),
            parts
                .iter()
                .find(|(s, _)| s.eq_ignore_ascii_case("Elemental"))
                .map(|(_, p)| p.clone()),
        ),
        None => (None, None),
    };

    let (mut barrel, mut elem) = (explicit_barrel, explicit_elem);
    if barrel.is_none() || (elem.is_none() && slot.card_element.is_some()) {
        let (b, e) = resolve_slot_parts_from_package(primary_pkg, slot);
        if barrel.is_none() {
            barrel = b;
        }
        if elem.is_none() {
            elem = e;
        }
        if (barrel.is_none() || (elem.is_none() && slot.card_element.is_some()))
            && let Some(sp) = startup_pkg
            && !std::ptr::eq(primary_pkg, sp)
        {
            let (sb, se) = resolve_slot_parts_from_package(sp, slot);
            if barrel.is_none() {
                barrel = sb;
            }
            if elem.is_none() {
                elem = se;
            }
        }
    }

    let query = slot_query(slot, barrel.as_deref(), elem.as_deref());
    let defaults = startup_pkg.or(Some(primary_pkg));
    let mut profile = extract_firing_profile_from_package_objects(primary_pkg, defaults, &query);

    // Cross-package DLC weapon: WeaponTypeDefinition often lives in Startup.upk while the unique barrel/firing mode
    // lives in the DLC package. Merge WeaponType defaults from Startup.upk without overriding DLC barrel firing mode.
    if let Some(sp) = startup_pkg
        && !std::ptr::eq(primary_pkg, sp)
    {
        let wt_in_primary = slot
            .weapon_type_path
            .as_deref()
            .is_some_and(|wt| find_export_ci(primary_pkg, wt).is_some());
        if !wt_in_primary {
            let base = extract_firing_profile_from_package_objects(sp, Some(sp), &query);
            let default_hitscan = WeaponFiringProfile::default_hitscan();
            if (profile.max_range_uu - default_hitscan.max_range_uu).abs() < 1e-6 {
                profile.max_range_uu = base.max_range_uu;
            }
            if profile.quirks.dahl_ads_burst_count == 0 {
                profile.quirks.dahl_ads_burst_count = base.quirks.dahl_ads_burst_count;
            }
            profile.quirks.hyperion_reverse_recoil |= base.quirks.hyperion_reverse_recoil;
            profile.quirks.jakobs_semi_auto |= base.quirks.jakobs_semi_auto;
            if !profile.quirks.tediore_reload_throw.enabled && base.quirks.tediore_reload_throw.enabled {
                profile.quirks.tediore_reload_throw = base.quirks.tediore_reload_throw;
            }
            if !profile.spin_up.spins_up_to_full_rate && base.spin_up.spins_up_to_full_rate {
                profile.spin_up = base.spin_up;
            }
            let primary_had_custom_fm = profile.fire_kind != WeaponFireKind::InstantHit
                || profile.impact_splash.is_some()
                || !profile.pattern.lines.is_empty()
                || profile.trace_extent_uu > 0.0
                || profile.air_friction != 0.0
                || profile.max_bounces > 0;
            if !primary_had_custom_fm {
                profile.fire_kind = base.fire_kind;
                profile.speed_uu_s = base.speed_uu_s;
                profile.air_friction = base.air_friction;
                profile.gravity_scale = base.gravity_scale;
                profile.trace_extent_uu = base.trace_extent_uu;
                profile.max_lifetime_s = base.max_lifetime_s;
                profile.pattern = base.pattern;
                profile.impact_splash = base.impact_splash;
                profile.max_bounces = base.max_bounces;
            }
            if profile.element == DamageElement::Normal && base.element != DamageElement::Normal {
                profile.element = base.element;
            }
            if profile.status.is_none() && base.status.is_some() {
                profile.status = base.status;
            }
        }
    }

    profile
}

/// Extracts and attaches a generic part-driven [`WeaponFiringProfile`] onto every slot in `loadout` from the
/// installed cooked `.upk` packages (using `Startup.upk` only when `scope == BaseStartupOnly`, and also loading the
/// owning DLC `.upk` for any DLC balance when `scope == BaseAndDlc`). Falls back cleanly to
/// [`fallback_firing_profile_for_slot`] when packages are absent (e.g. synthetic tests).
pub fn populate_loadout_firing_profiles(
    loadout: &mut PlayLoadout,
    cooked_or_install: &std::path::Path,
    scope: WeaponRegistryScope,
    weapon_override_spec: Option<&WeaponSpec>,
) {
    let startup_path = crate::loadout::discover_weapon_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly)
        .into_iter()
        .next();
    let startup_pkg = startup_path.as_deref().and_then(|p| Package::load(p).ok());

    let mut balance_to_pkg_path: DetMap<String, PathBuf> = DetMap::new();
    let needs_dlc_catalog = scope == WeaponRegistryScope::BaseAndDlc
        && loadout.slots.iter().any(|slot| {
            slot.balance_path.as_deref().is_some_and(|bp| {
                startup_pkg
                    .as_deref()
                    .is_none_or(|sp| find_export_ci(sp, bp).is_none())
            })
        });
    if needs_dlc_catalog
        && let Ok(catalog) = crate::loadout::list_weapon_balances(cooked_or_install, WeaponRegistryScope::BaseAndDlc)
    {
        for entry in catalog {
            if !entry.source_package.as_os_str().is_empty() {
                balance_to_pkg_path.insert(entry.balance_path.to_ascii_lowercase(), entry.source_package);
            }
        }
    }
    let mut extra_pkgs: DetMap<PathBuf, Arc<Package>> = DetMap::new();

    for (idx, slot) in loadout.slots.iter_mut().enumerate() {
        let explicit_parts = if idx == 0 {
            weapon_override_spec.map(|s| s.parts.as_slice())
        } else {
            None
        };
        let owner_path = slot
            .balance_path
            .as_deref()
            .and_then(|bp| balance_to_pkg_path.get(&bp.to_ascii_lowercase()))
            .cloned();
        let owner_pkg = owner_path.and_then(|p| {
            if startup_path.as_ref() == Some(&p) {
                startup_pkg.clone()
            } else if let Some(cached) = extra_pkgs.get(&p) {
                Some(Arc::clone(cached))
            } else {
                let loaded = Package::load(&p).ok()?;
                extra_pkgs.insert(p, Arc::clone(&loaded));
                Some(loaded)
            }
        });
        let primary = owner_pkg.as_deref().or(startup_pkg.as_deref());
        let profile = match primary {
            Some(pkg) => extract_slot_firing_profile_from_packages(
                slot,
                pkg,
                startup_pkg.as_deref(),
                explicit_parts,
            ),
            None => fallback_firing_profile_for_slot(slot),
        };
        attach_firing_profile_to_slot(slot, profile);
    }
}

/// Extracts a [`WeaponFiringProfile`] for a standalone `--weapon FILE` [`WeaponSpec`] from `Startup.upk` (falling back
/// cleanly to manufacturer quirks + hitscan when packages are absent).
pub fn extract_weapon_spec_firing_profile(
    cooked_or_install: &std::path::Path,
    spec: &WeaponSpec,
    stats: &WeaponStats,
) -> WeaponFiringProfile {
    let barrel = spec
        .parts
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case("Barrel"))
        .map(|(_, p)| p.as_str());
    let elem = spec
        .parts
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case("Elemental"))
        .map(|(_, p)| p.as_str());
    let mut query = WeaponPackageQuery::new(&spec.definition);
    query.barrel_part = barrel;
    query.elemental_part = elem;
    query.manufacturer = spec.manufacturer.as_deref();
    query.card_damage = stats.damage;
    if let Some(startup_path) =
        crate::loadout::discover_weapon_packages(cooked_or_install, WeaponRegistryScope::BaseStartupOnly)
            .into_iter()
            .next()
        && let Ok(pkg) = Package::load(&startup_path)
    {
        return extract_firing_profile_from_package_objects(&pkg, Some(&pkg), &query);
    }
    let mut fallback = WeaponFiringProfile::default_hitscan();
    if let Some(mfr) = spec.manufacturer.as_deref() {
        fallback.quirks = ManufacturerQuirks::for_manufacturer_name(mfr);
    } else {
        fallback.quirks = ManufacturerQuirks::for_manufacturer_name(&spec.definition);
    }
    fallback
}

