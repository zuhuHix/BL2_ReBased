use super::*;


/// One extracted or fallback world enemy spawn point (den or population point).
#[derive(Debug, Clone, PartialEq)]
pub struct WorldEnemySpawnPoint {
    pub id: String,
    pub level_name: String,
    pub location: [f64; 3],
    pub yaw_deg: f32,
    pub archetype: WorldEnemyKind,
    pub is_boss: bool,
    pub den_radius_uu: f32,
    pub max_active: usize,
    pub respawn_delay_sec: f32,
    /// Optional cooked [`EnemyBlueprint`] decoded directly from the map's `.upk` packages.
    /// When `Some`, overrides legacy [`WorldEnemyKind`] stat tables; `None` keeps synthetic tests working.
    pub blueprint: Option<Arc<EnemyBlueprint>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PopulationExportKind {
    Den,
    Point,
}

fn classify_population_export_class(class_path: &str) -> Option<PopulationExportKind> {
    let leaf = class_path.rsplit('.').next().unwrap_or(class_path);
    match leaf {
        "PopulationOpportunityDen" | "WillowPopulationOpportunityDen" => Some(PopulationExportKind::Den),
        "WillowPopulationPoint"
        | "PopulationPoint"
        | "WillowPopulationOpportunityPoint"
        | "PopulationOpportunityPoint" => Some(PopulationExportKind::Point),
        _ => None,
    }
}

fn read_population_export_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::PlacedActor, PropertyPrefix::Ordinary] {
        if let Ok(stream) = props::read_tagged(pkg, export_idx, prefix.bytes(), &NoArrayTypes) {
            return Some(stream.entries);
        }
    }
    None
}

fn pop_prop_vec3(entries: &[PropEntry], name: &str) -> Option<[f64; 3]> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    let axis = |k: &str| match fields.iter().find(|f| f.name == k).map(|f| &f.value) {
        Some(PropValue::Float(v)) if v.is_finite() => Some(f64::from(*v)),
        _ => None,
    };
    let coords = [axis("X")?, axis("Y")?, axis("Z")?];
    if coords.iter().all(|c| c.is_finite()) {
        Some(coords)
    } else {
        None
    }
}

fn pop_prop_yaw_deg(entries: &[PropEntry], name: &str) -> Option<f32> {
    let PropValue::Struct { fields, .. } = &entries.iter().find(|e| e.name == name)?.value else {
        return None;
    };
    match fields.iter().find(|f| f.name == "Yaw").map(|f| &f.value) {
        Some(PropValue::Int(yaw)) => {
            let norm = normalize_axis(*yaw);
            let deg = (f64::from(norm) * (360.0 / 65536.0)) as f32;
            if deg.is_finite() { Some(deg) } else { None }
        }
        _ => None,
    }
}

fn pop_prop_f32(entries: &[PropEntry], names: &[&str]) -> Option<f32> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name == name) else {
            continue;
        };
        match &entry.value {
            PropValue::Float(v) if v.is_finite() => return Some(*v),
            PropValue::Int(v) => return Some(*v as f32),
            PropValue::Byte(v) => return Some(f32::from(*v)),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields.iter().find(|f| f.name == "BaseValueConstant") {
                    match base.value {
                        PropValue::Float(v) if v.is_finite() => return Some(v),
                        PropValue::Int(v) => return Some(v as f32),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn pop_prop_usize(entries: &[PropEntry], names: &[&str]) -> Option<usize> {
    for &name in names {
        let Some(entry) = entries.iter().find(|e| e.name == name) else {
            continue;
        };
        match &entry.value {
            PropValue::Int(v) if *v > 0 => return Some(*v as usize),
            PropValue::Byte(v) if *v > 0 => return Some(usize::from(*v)),
            PropValue::Float(v) if v.is_finite() && *v >= 1.0 && *v <= 1024.0 => return Some(*v as usize),
            PropValue::Struct { fields, .. } => {
                if let Some(base) = fields.iter().find(|f| f.name == "BaseValueConstant") {
                    match base.value {
                        PropValue::Int(v) if v > 0 => return Some(v as usize),
                        PropValue::Float(v) if v.is_finite() && v >= 1.0 && v <= 1024.0 => return Some(v as usize),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    None
}

fn pop_prop_object(entries: &[PropEntry], name: &str) -> Option<i32> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Object(r)) if *r != 0 => Some(*r),
        _ => None,
    }
}

fn pop_prop_bool(entries: &[PropEntry], name: &str) -> Option<bool> {
    match entries.iter().find(|e| e.name == name).map(|e| &e.value) {
        Some(PropValue::Bool(v)) => Some(*v),
        _ => None,
    }
}

/// Deterministically classifies combined object, class, archetype, and `PopulationDef` path hints into a
/// [`WorldEnemyKind`], excluding non-enemy props, loot containers, vending machines, vehicles, and friendly NPCs
/// (HOST STAND-IN heuristic, UNVERIFIED in game).
pub fn classify_world_enemy_hints(hints: &[String], level_name: &str, is_den: bool) -> Option<WorldEnemyKind> {
    let mut combined = String::new();
    for h in hints {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(&h.to_ascii_lowercase());
    }

    const NON_ENEMY_EXCLUDE: &[&str] = &[
        "treasure",
        "chest",
        "locker",
        "cardboard",
        "trashpile",
        "vending",
        "shopping",
        "ammobox",
        "ammocrate",
        "moneybox",
        "strongbox",
        "firebarrel",
        "gastank",
        "explosivebarrel",
        "fasttravel",
        "travelstation",
        "catcharide",
        "vehicle",
        "friendly",
        "townsfolk",
        "citizen",
        "sanctuarycitizen",
        "claptrap",
        "hammerlock",
        "roland",
        "lilith",
        "mordecai",
        "brick",
        "tannis",
        "marcus",
        "scooter",
        "moxxi",
        "drzed",
        "earl",
        "tinytina",
        "tiny_tina",
        "interactiveobject",
        "vendingmachine",
        "mailbox",
        "echo_recorder",
        "slotmachine",
        "customization",
        // Southern Shelf / Episode 2 non-enemy prop population points (breakable arena plates, gates, fuse boxes, turrets).
        "flyntplate",
        "pop_gate",
        "electricalbox",
        "cannonturret",
    ];
    if NON_ENEMY_EXCLUDE.iter().any(|kw| combined.contains(kw)) {
        return None;
    }

    // Named boss hints first (highest priority).
    if combined.contains("knuckledragger")
        || combined.contains("knuckle_dragger")
        || combined.contains("primalbeast_boss")
    {
        return Some(WorldEnemyKind::BossKnuckleDragger);
    }
    if combined.contains("boombewm") || combined.contains("boom_bewm") || combined.contains("bewm") || combined.contains("boom") {
        return Some(WorldEnemyKind::BossBoomBewm);
    }
    if combined.contains("captainflynt")
        || combined.contains("captain_flynt")
        || combined.contains("boss_flynt")
        || combined.contains("flynt_boss")
        || combined.contains("popdef_flynt")
        || combined.contains("pawn_flynt")
        || (combined.contains("flynt")
            && !combined.contains("psycho")
            && !combined.contains("marauder")
            && !combined.contains("bandit")
            && !combined.contains("nomad")
            && !combined.contains("bruiser")
            && !combined.contains("midget")
            && !combined.contains("bullymong")
            && !combined.contains("primalbeast")
            && !combined.contains("monglet"))
    {
        return Some(WorldEnemyKind::BossCaptainFlynt);
    }

    // Regular enemy archetype hints.
    if combined.contains("monglet")
        || combined.contains("primalbeast_baby")
        || combined.contains("primalbeast_small")
        || combined.contains("bullymong_small")
    {
        return Some(WorldEnemyKind::BullymongMonglet);
    }
    if combined.contains("bullymong") || combined.contains("primalbeast") || combined.contains("primal_beast") {
        return Some(WorldEnemyKind::BullymongAdult);
    }
    if combined.contains("psycho") {
        return Some(WorldEnemyKind::PsychoMelee);
    }
    if combined.contains("marauder")
        || combined.contains("bandit")
        || combined.contains("nomad")
        || combined.contains("bruiser")
        || combined.contains("midget")
        || combined.contains("badmaw")
        || combined.contains("bad_maw")
    {
        return Some(WorldEnemyKind::MarauderRanged);
    }
    if combined.contains("skag") {
        return Some(WorldEnemyKind::SkagPup);
    }
    if combined.contains("loader") || combined.contains("hyperion") {
        return Some(WorldEnemyKind::LoaderBot);
    }
    // HOST STAND-IN (UNVERIFIED): open-world Rakk (`PopDef_Rakk`) uses the ranged archetype stand-in
    // until a dedicated flyer archetype exists, keeping Rakk dens preserved across Southern Shelf.
    if combined.contains("rakk") {
        return Some(WorldEnemyKind::MarauderRanged);
    }

    // Dedicated PopulationOpportunityDen exports with generic encounter names fall back by zone family;
    // generic WillowPopulationPoint / OpportunityPoint exports require an explicit enemy keyword above.
    if is_den {
        let lvl = level_name.to_ascii_lowercase();
        if lvl.contains("glacial") {
            return Some(WorldEnemyKind::BullymongMonglet);
        }
        if lvl.contains("ice") || lvl.contains("threehorns") || lvl.contains("frost") {
            return Some(WorldEnemyKind::SkagPup);
        }
        if lvl.contains("southernshelf") || lvl.contains("southern_shelf") {
            return Some(WorldEnemyKind::MarauderRanged);
        }
        return Some(WorldEnemyKind::PsychoMelee);
    }

    None
}

fn collect_population_hints(pkg: &Package, export_idx: i32, entries: &[PropEntry], hints: &mut Vec<String>) {
    for field in [
        "PopulationDef",
        "ParentEncounter",
        "Encounter",
        "PawnBalanceDefinition",
        "BalanceDefinition",
        "SpawnedActorClass",
    ] {
        if let Some(obj_ref) = pop_prop_object(entries, field) {
            if let Ok(path) = pkg.path_of(obj_ref) {
                hints.push(path);
            }
            // Follow one local export hop (e.g., local PopulationDefinition / PopulationEncounter) for richer hints.
            if obj_ref > 0
                && obj_ref != export_idx
                && let Some(sub_entries) = read_population_export_props(pkg, obj_ref)
            {
                for sub_field in ["PopulationDef", "BalanceDefinition", "PawnBalanceDefinition", "SpawnFactory"] {
                    if let Some(sub_ref) = pop_prop_object(&sub_entries, sub_field)
                        && let Ok(sub_path) = pkg.path_of(sub_ref)
                    {
                        hints.push(sub_path);
                    }
                }
            }
        }
    }
    for text_field in ["Tag", "PopulationTag", "DenName"] {
        if let Some(entry) = entries.iter().find(|e| e.name == text_field) {
            match &entry.value {
                PropValue::Name(s) | PropValue::Str(s) if !s.is_empty() && !s.eq_ignore_ascii_case("None") => {
                    hints.push(s.clone());
                }
                _ => {}
            }
        }
    }
}

/// Scans a single loaded `.upk` [`Package`] for placed `PopulationOpportunityDen` and `WillowPopulationPoint`
/// enemy spawn points, resolving cooked [`EnemyBlueprint`]s when present and skipping non-finite coordinates
/// and hidden/non-enemy points (HOST STAND-IN, UNVERIFIED).
pub fn extract_population_dens_from_package(pkg: &Package) -> Vec<WorldEnemySpawnPoint> {
    let pkgs = [pkg];
    let resolver = MultiPackageExportResolver::new(&pkgs, None);
    let mut cache = EnemyBlueprintCache::new();
    extract_population_dens_from_pkg_with_resolver(
        &resolver,
        0,
        &mut cache,
        MAX_WORLD_ENEMY_SPAWN_POINTS,
    )
}

fn extract_population_dens_from_pkg_with_resolver(
    resolver: &MultiPackageExportResolver<'_>,
    pkg_idx: usize,
    cache: &mut EnemyBlueprintCache,
    max_spawns: usize,
) -> Vec<WorldEnemySpawnPoint> {
    let pkg = resolver.packages[pkg_idx];
    let mut out = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();
    let cap = max_spawns.min(MAX_WORLD_ENEMY_SPAWN_POINTS);

    for idx in 1..=pkg.exports.len() as i32 {
        if out.len() >= cap {
            break;
        }
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let Some(kind) = classify_population_export_class(&class_path) else {
            continue;
        };
        let Some(entries) = read_population_export_props(pkg, idx) else {
            continue;
        };
        if pop_prop_bool(&entries, "bHidden").unwrap_or(false)
            && pop_prop_bool(&entries, "bInitiallyDisabled").unwrap_or(false)
        {
            continue;
        }
        let Some(location) = pop_prop_vec3(&entries, "Location") else {
            continue;
        };
        if !location.iter().all(|c| c.is_finite()) {
            continue;
        }

        let Ok(obj_path) = pkg.path_of(idx) else {
            continue;
        };
        let mut hints = vec![obj_path.clone(), class_path];
        if exp.archetype != 0
            && let Ok(arch_path) = pkg.path_of(exp.archetype)
        {
            hints.push(arch_path);
        }
        collect_population_hints(pkg, idx, &entries, &mut hints);

        // Pre-classify from lightweight population hints FIRST so non-enemy props/plates never
        // wastefully walk full `EnemyBlueprint` chains; then decode & refine archetype with the
        // cooked `balance_path` / `display_name` (e.g. `PawnBalance_PrimalBeast_Monglet`).
        let is_den = kind == PopulationExportKind::Den;
        let Some(mut archetype) = classify_world_enemy_hints(&hints, &pkg.name, is_den) else {
            continue;
        };
        let blueprint = extract_enemy_blueprint_with_resolver(resolver, pkg_idx, idx, cache);
        if let Some(bp) = blueprint.as_ref() {
            hints.push(bp.balance_path.clone());
            if let Some(ref dn) = bp.display_name {
                hints.push(dn.clone());
            }
            if let Some(ref ac) = bp.ai_class_path {
                hints.push(ac.clone());
            }
            if let Some(refined) = classify_world_enemy_hints(&hints, &pkg.name, is_den) {
                archetype = refined;
            }
        }
        let is_boss = archetype.is_boss() || blueprint.as_ref().is_some_and(|b| b.is_champion);

        let yaw_deg = pop_prop_yaw_deg(&entries, "Rotation").unwrap_or(0.0);
        let den_radius_uu = pop_prop_f32(&entries, &["OpportunityRadius", "SpawnRadius", "ActivationRadius"])
            .filter(|&r| r.is_finite() && r > 0.0)
            .map_or(DEFAULT_DEN_RADIUS_UU, |r| r.clamp(64.0, 4096.0));
        let default_max = if is_boss {
            1
        } else if is_den {
            3
        } else {
            2
        };
        let max_active = pop_prop_usize(
            &entries,
            &["MaxActiveActors", "MaxActiveActorsIsNormal", "MaxActiveActorsInDen", "MaxActors"],
        )
        .map_or(default_max, |n| n.clamp(1, MAX_ACTIVE_ENEMIES_PER_DEN));
        let default_respawn = if is_boss {
            DEFAULT_BOSS_RESPAWN_DELAY_SEC
        } else {
            DEFAULT_DEN_RESPAWN_DELAY_SEC
        };
        let respawn_delay_sec = pop_prop_f32(&entries, &["RespawnDelay", "RespawnTime", "CooldownTime"])
            .filter(|&s| s.is_finite() && s >= 0.0)
            .unwrap_or(default_respawn);

        let pop_def_leaf = pop_prop_object(&entries, "PopulationDef")
            .and_then(|r| pkg.path_of(r).ok())
            .and_then(|p| p.rsplit('.').next().map(str::to_string))
            .filter(|leaf| {
                !leaf.is_empty()
                    && !obj_path
                        .to_ascii_lowercase()
                        .contains(&leaf.to_ascii_lowercase())
            });
        let id = match pop_def_leaf {
            Some(leaf) => format!("{}.{obj_path}.{leaf}", pkg.name),
            None => format!("{}.{obj_path}", pkg.name),
        };
        if !seen_ids.insert(id.clone()) {
            continue;
        }

        out.push(WorldEnemySpawnPoint {
            id,
            level_name: pkg.name.clone(),
            location,
            yaw_deg,
            archetype,
            is_boss,
            den_radius_uu,
            max_active,
            respawn_delay_sec,
            blueprint,
        });
    }

    out
}

fn canonical_level_stem(raw: &str) -> String {
    let trimmed = raw.trim();
    let no_ext = trimmed
        .strip_suffix(".upk")
        .or_else(|| trimmed.strip_suffix(".UPK"))
        .unwrap_or(trimmed);
    match no_ext.to_ascii_lowercase().as_str() {
        "glacialintro_p" | "glacialintro" | "windshearwaste" => "Glacial_P".to_string(),
        "threehornsdivide_p" | "threehornsdivide" => "Ice_P".to_string(),
        "threehornsvalley_p" | "threehornsvalley" => "Frost_P".to_string(),
        _ => no_ext.to_string(),
    }
}

fn discover_streaming_sublevels(pkg: &Package) -> Vec<String> {
    let mut sublevels = Vec::new();
    for idx in 1..=pkg.exports.len() as i32 {
        let Ok(exp) = pkg.object(idx) else {
            continue;
        };
        if exp.class == 0 {
            continue;
        }
        let Ok(class_path) = pkg.path_of(exp.class) else {
            continue;
        };
        let leaf = class_path.rsplit('.').next().unwrap_or(&class_path);
        if !leaf.starts_with("LevelStreaming") {
            continue;
        }
        if let Ok(stream) = props::read_tagged(pkg, idx, PropertyPrefix::Ordinary.bytes(), &NoArrayTypes)
            && let Some(PropValue::Name(name) | PropValue::Str(name)) = stream
                .entries
                .iter()
                .find(|e| e.name == "PackageName")
                .map(|e| &e.value)
            && !name.is_empty()
            && !name.eq_ignore_ascii_case("None")
        {
            sublevels.push(name.clone());
        }
    }
    sublevels
}

fn resolve_level_upk(cooked: &Path, stem: &str) -> Option<std::path::PathBuf> {
    let filename = if stem.ends_with(".upk") || stem.ends_with(".UPK") {
        stem.to_string()
    } else {
        format!("{stem}.upk")
    };
    let candidate = ow_core::install::resolve_or_join(cooked, &filename).ok()?;
    if candidate.is_file() {
        return Some(candidate);
    }
    let aliased = canonical_level_stem(stem);
    if !aliased.eq_ignore_ascii_case(stem) {
        let alias_file = format!("{aliased}.upk");
        let alias_path = ow_core::install::resolve_or_join(cooked, &alias_file).ok()?;
        if alias_path.is_file() {
            return Some(alias_path);
        }
    }
    None
}

/// Extracts world enemy spawn points from one or more installed level `.upk` packages (and any streaming sublevels
/// referenced by `LevelStreaming*` exports inside persistent `*_P.upk` packages), scanning `PopulationOpportunityDen`
/// and `WillowPopulationPoint` exports read-only via `ow_package::Package::load`.
///
/// Deterministically caps output at [`MAX_WORLD_ENEMY_SPAWN_POINTS`] (`64`) and skips missing files, unreadable
/// exports, non-enemy points, and non-finite coordinates (HOST STAND-IN extraction, UNVERIFIED in game).
pub fn extract_population_dens_from_packages(cooked: &Path, level_names: &[&str]) -> Vec<WorldEnemySpawnPoint> {
    let mut loaded: Vec<Arc<Package>> = Vec::new();
    let mut seen_packages: DetSet<String> = DetSet::new();
    let mut queued_keys: DetSet<String> = DetSet::new();
    let mut queue: Vec<String> = Vec::new();
    for &name in level_names {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            continue;
        }
        let key = canonical_level_stem(trimmed).to_ascii_lowercase();
        if queued_keys.insert(key) {
            queue.push(trimmed.to_string());
        }
    }
    let mut cursor = 0usize;

    while cursor < queue.len() && loaded.len() < MAX_POPULATION_SUBLEVEL_PACKAGES {
        let raw_name = queue[cursor].clone();
        cursor += 1;
        let Some(pkg_path) = resolve_level_upk(cooked, &raw_name) else {
            continue;
        };
        let key = pkg_path
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !seen_packages.insert(key) {
            continue;
        }
        let Ok(pkg) = Package::load(&pkg_path) else {
            continue;
        };
        for sub in discover_streaming_sublevels(&pkg) {
            if queue.len() >= MAX_POPULATION_SUBLEVEL_PACKAGES.saturating_mul(4) {
                break;
            }
            let sub_key = canonical_level_stem(&sub).to_ascii_lowercase();
            if !seen_packages.contains(&sub_key) && queued_keys.insert(sub_key) {
                queue.push(sub);
            }
        }
        loaded.push(pkg);
    }

    // Dynamically read `GearboxFramework.BehaviorProviderDefinition.EBehaviorVariableType` once
    // (never assuming enum positions; `AGENTS.md` Rule 4).
    let var_type_enum = resolve_level_upk(cooked, ow_behavior::provider::ENUM_PACKAGE)
        .and_then(|p| Package::load(&p).ok())
        .and_then(|gfw| read_behavior_variable_type_enum_from_package(&gfw));

    let pkg_refs: Vec<&Package> = loaded.iter().map(Arc::as_ref).collect();
    let resolver = MultiPackageExportResolver::new(&pkg_refs, var_type_enum);
    let mut cache = EnemyBlueprintCache::new();
    let mut out = Vec::new();
    let mut seen_ids: DetSet<String> = DetSet::new();

    for pkg_idx in 0..pkg_refs.len() {
        let remaining = MAX_WORLD_ENEMY_SPAWN_POINTS.saturating_sub(out.len());
        if remaining == 0 {
            break;
        }
        for sp in extract_population_dens_from_pkg_with_resolver(
            &resolver,
            pkg_idx,
            &mut cache,
            remaining,
        ) {
            if out.len() >= MAX_WORLD_ENEMY_SPAWN_POINTS {
                break;
            }
            if seen_ids.insert(sp.id.clone()) {
                out.push(sp);
            }
        }
    }

    out
}

/// Returns `true` when `map_name` identifies Chapter 1's Windshear Waste (`Glacial_P` / `GlacialIntro_P`
/// or a streamed `Glacial_*` sublevel).
pub fn is_glacial_story_map(map_name: &str) -> bool {
    let trimmed = map_name.trim().to_ascii_lowercase();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "glacial_p" | "glacial" | "glacialintro_p" | "glacialintro" | "windshearwaste"
    ) || stem.starts_with("glacial_")
}

/// Returns `true` when `map_name` identifies Chapter 2's Southern Shelf (`SouthernShelf_P` or a
/// streamed `SouthernShelf_*` sublevel).
pub fn is_southern_shelf_story_map(map_name: &str) -> bool {
    let trimmed = map_name.trim().to_ascii_lowercase();
    let leaf = trimmed.rsplit(['/', '\\']).next().unwrap_or(&trimmed);
    let stem = leaf.strip_suffix(".upk").unwrap_or(leaf);
    matches!(
        stem,
        "southernshelf_p" | "southernshelf" | "southern_shelf_p" | "southern_shelf"
    ) || stem.starts_with("southernshelf_")
        || stem.starts_with("southern_shelf_")
}

/// Convenience wrapper over [`extract_population_dens_from_packages`] that extracts world enemy spawn points for
/// every level currently loaded in `scene` (HOST STAND-IN, UNVERIFIED in game).
pub fn extract_world_enemy_spawns_from_scene(cooked: &Path, scene: &crate::scene::Scene) -> Vec<WorldEnemySpawnPoint> {
    let names: Vec<&str> = scene.levels.iter().map(|lvl| lvl.name.as_str()).collect();
    if names.is_empty() {
        extract_population_dens_from_packages(cooked, &[scene.map.as_str()])
    } else {
        extract_population_dens_from_packages(cooked, &names)
    }
}

/// Host stand-in fallback spawns when a synthetic or empty map contains no extracted population dens
/// (**UNVERIFIED** coordinates and tuning; never replaces real installed map extractions when dens are present).
pub fn fallback_opening_zone_spawns(map_name: &str) -> Vec<WorldEnemySpawnPoint> {
    let key = map_name.to_ascii_lowercase();
    let level_name = if map_name.trim().is_empty() {
        "SyntheticZone".to_string()
    } else {
        map_name.to_string()
    };

    let make = |suffix: &str, location: [f64; 3], yaw_deg: f32, archetype: WorldEnemyKind, max_active: usize| {
        let is_boss = archetype.is_boss();
        WorldEnemySpawnPoint {
            id: format!("fallback.{level_name}.{suffix}"),
            level_name: level_name.clone(),
            location,
            yaw_deg,
            archetype,
            is_boss,
            den_radius_uu: DEFAULT_DEN_RADIUS_UU,
            max_active,
            respawn_delay_sec: if is_boss {
                DEFAULT_BOSS_RESPAWN_DELAY_SEC
            } else {
                DEFAULT_DEN_RESPAWN_DELAY_SEC
            },
            blueprint: None,
        }
    };

    if key.contains("glacial") || key.contains("windshear") {
        vec![
            make("monglet_den_0", [1200.0, 200.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 3),
            make("bullymong_den_1", [2600.0, -450.0, 0.0], 150.0, WorldEnemyKind::BullymongAdult, 2),
            make("boss_knuckledragger", [4200.0, 0.0, 0.0], 180.0, WorldEnemyKind::BossKnuckleDragger, 1),
        ]
    } else if key.contains("southernshelf") || key.contains("southern_shelf") {
        vec![
            make("monglet_den_0", [1100.0, 350.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 3),
            make("psycho_den_1", [2400.0, -300.0, 0.0], 135.0, WorldEnemyKind::PsychoMelee, 2),
            make("marauder_den_2", [3100.0, 500.0, 0.0], 210.0, WorldEnemyKind::MarauderRanged, 2),
            make("boss_boombewm", [4800.0, -200.0, 0.0], 180.0, WorldEnemyKind::BossBoomBewm, 1),
            make("boss_flynt", [6400.0, 150.0, 0.0], 180.0, WorldEnemyKind::BossCaptainFlynt, 1),
        ]
    } else if key.contains("threehorns") || key.contains("ice_p") || key.contains("frost") {
        vec![
            make("skag_den_0", [1000.0, 150.0, 0.0], 180.0, WorldEnemyKind::SkagPup, 3),
            make("bullymong_den_1", [2300.0, -400.0, 0.0], 160.0, WorldEnemyKind::BullymongAdult, 2),
            make("marauder_den_2", [3600.0, 250.0, 0.0], 195.0, WorldEnemyKind::MarauderRanged, 2),
        ]
    } else {
        vec![
            make("monglet_den_0", [900.0, 0.0, 0.0], 180.0, WorldEnemyKind::BullymongMonglet, 2),
            make("psycho_den_1", [1700.0, 300.0, 0.0], 200.0, WorldEnemyKind::PsychoMelee, 2),
            make("marauder_den_2", [2300.0, -250.0, 0.0], 160.0, WorldEnemyKind::MarauderRanged, 2),
        ]
    }
}
