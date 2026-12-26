use super::*;

/// Clean-room table of major Borderlands 2 map zone profiles (`UNVERIFIED` host stand-in;
/// map package stems and zone names are allowed per `AGENTS.md` rule 1).
pub(super) const KNOWN_MAP_ZONE_SPECS: &[KnownZoneSpec] = &[
    KnownZoneSpec {
        map_stem: "Glacial_P",
        display_name: "Windshear Waste",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 1,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["SouthernShelf_P"],
        music_hint: "glacial_ambient",
        enemy_hint: Some("bullymong"),
        story_rank: 10,
        aliases: &[
            "Glacial_P",
            "Glacial",
            "GlacialIntro_P",
            "GlacialIntro",
            "GlacialIgloo",
            "WindshearWaste",
            "Claptrap's Place",
            "ClaptrapsPlace",
        ],
    },
    KnownZoneSpec {
        map_stem: "SouthernShelf_P",
        display_name: "Southern Shelf",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 4,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Glacial_P", "Cove_P", "Ice_P", "Sanctuary_P"],
        music_hint: "southern_shelf_ambient",
        enemy_hint: Some("bandit_marauder"),
        story_rank: 20,
        aliases: &[
            "SouthernShelf_P",
            "SouthernShelf",
            "SouthernShelfTown",
            "LiarsBerg",
            "Liar's Berg",
        ],
    },
    KnownZoneSpec {
        map_stem: "Cove_P",
        display_name: "Southern Shelf Bay",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 6,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["SouthernShelf_P"],
        music_hint: "southern_shelf_bay_ambient",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 30,
        aliases: &["Cove_P", "Cove", "SouthernShelfBay"],
    },
    KnownZoneSpec {
        map_stem: "Ice_P",
        display_name: "Three Horns Divide",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 7,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["SouthernShelf_P", "Sanctuary_P", "Frost_P"],
        music_hint: "three_horns_ambient",
        enemy_hint: Some("bullymong"),
        story_rank: 40,
        aliases: &[
            "Ice_P",
            "Ice",
            "IceEast",
            "IceEast_P",
            "ThreeHornsDivide",
            "ThreeHornsDivide_P",
            "Three Horns - Divide",
        ],
    },
    KnownZoneSpec {
        map_stem: "Sanctuary_P",
        display_name: "Sanctuary",
        biome: MapBiomeKind::SanctuaryHub,
        recommended_level: 1,
        is_safe_hub: true,
        supports_vehicles: false,
        linked_maps: &["Ice_P", "SouthernShelf_P", "Glacial_P"],
        music_hint: "sanctuary_hub",
        enemy_hint: None,
        story_rank: 50,
        aliases: &["Sanctuary_P", "Sanctuary", "SanctuaryAir_P", "SanctuaryAir"],
    },
    KnownZoneSpec {
        map_stem: "IceCanyon_P",
        display_name: "Frostburn Canyon",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 9,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P"],
        music_hint: "frostburn_canyon_ambient",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 60,
        aliases: &["IceCanyon_P", "IceCanyon", "FrostburnCanyon"],
    },
    KnownZoneSpec {
        map_stem: "Frost_P",
        display_name: "Three Horns Valley",
        biome: MapBiomeKind::GlacialSnow,
        recommended_level: 9,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Ice_P", "Interlude_P"],
        music_hint: "three_horns_ambient",
        enemy_hint: Some("skag"),
        story_rank: 70,
        aliases: &["Frost_P", "Frost", "IceWest", "IceWest_P", "ThreeHornsValley"],
    },
    KnownZoneSpec {
        map_stem: "Dam_P",
        display_name: "Bloodshot Stronghold",
        biome: MapBiomeKind::Industrial,
        recommended_level: 11,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P", "DamTop_P"],
        music_hint: "bloodshot_industrial",
        enemy_hint: Some("bandit_psycho"),
        story_rank: 80,
        aliases: &["Dam_P", "Dam", "GoshDam", "BloodshotStronghold"],
    },
    KnownZoneSpec {
        map_stem: "DamTop_P",
        display_name: "Bloodshot Ramparts",
        biome: MapBiomeKind::Industrial,
        recommended_level: 12,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Dam_P"],
        music_hint: "bloodshot_industrial",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 90,
        aliases: &["DamTop_P", "DamTop", "BloodshotRamparts"],
    },
    KnownZoneSpec {
        map_stem: "TundraExpress_P",
        display_name: "Tundra Express",
        biome: MapBiomeKind::Tundra,
        recommended_level: 13,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Ice_P"],
        music_hint: "tundra_express_ambient",
        enemy_hint: Some("varkid"),
        story_rank: 100,
        aliases: &["TundraExpress_P", "TundraExpress", "TundraExpressSecret"],
    },
    KnownZoneSpec {
        map_stem: "Interlude_P",
        display_name: "The Dust",
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 14,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Frost_P"],
        music_hint: "dust_badlands_ambient",
        enemy_hint: Some("spiderant"),
        story_rank: 110,
        aliases: &["Interlude_P", "Interlude", "TheDust"],
    },
    KnownZoneSpec {
        map_stem: "Sanctuary_Hole_P",
        display_name: "Sanctuary Hole",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 16,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Fridge_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("bandit_marauder"),
        story_rank: 120,
        aliases: &["Sanctuary_Hole_P", "Sanctuary_Hole", "SanctuaryHole"],
    },
    KnownZoneSpec {
        map_stem: "Fridge_P",
        display_name: "The Fridge",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 17,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Sanctuary_Hole_P", "Grass_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("rat_scavenger"),
        story_rank: 130,
        aliases: &["Fridge_P", "Fridge", "TheFridge"],
    },
    KnownZoneSpec {
        map_stem: "Caverns_P",
        display_name: "Caustic Caverns",
        biome: MapBiomeKind::CaveFacility,
        recommended_level: 17,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Sanctuary_Hole_P"],
        music_hint: "cave_facility_ambient",
        enemy_hint: Some("varkid"),
        story_rank: 140,
        aliases: &["Caverns_P", "Caverns", "CausticCaverns"],
    },
    KnownZoneSpec {
        map_stem: "Grass_P",
        display_name: "The Highlands",
        biome: MapBiomeKind::Tundra,
        recommended_level: 18,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &["Fridge_P", "HyperionCity_P"],
        music_hint: "highlands_tundra_ambient",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 150,
        aliases: &["Grass_P", "Grass", "Grass_A", "Grass_B", "Grass_C"],
    },
    KnownZoneSpec {
        map_stem: "HyperionCity_P",
        display_name: "Opportunity",
        biome: MapBiomeKind::Industrial,
        recommended_level: 22,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_maps: &["Grass_P"],
        music_hint: "hyperion_industrial",
        enemy_hint: Some("hyperion_loader"),
        story_rank: 160,
        aliases: &["HyperionCity_P", "HyperionCity", "Opportunity"],
    },
    KnownZoneSpec {
        map_stem: "Fyrestone_P",
        display_name: "Arid Nexus Badlands",
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 27,
        is_safe_hub: false,
        supports_vehicles: true,
        linked_maps: &[],
        music_hint: "arid_badlands_ambient",
        enemy_hint: Some("skag"),
        story_rank: 170,
        aliases: &["Fyrestone_P", "Fyrestone", "OnFireStone"],
    },
    KnownZoneSpec {
        map_stem: "Menumap",
        display_name: "Main Menu",
        biome: MapBiomeKind::FrontEnd,
        recommended_level: 1,
        is_safe_hub: true,
        supports_vehicles: false,
        linked_maps: &[],
        music_hint: "frontend_title",
        enemy_hint: None,
        story_rank: u16::MAX,
        aliases: &["Menumap", "Menumap_P", "FakeEntry", "FakeEntry_P"],
    },
];

pub(super) fn normalize_zone_lookup_token(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let after_sep = trimmed
        .rsplit(['/', '\\', ':'])
        .next()
        .unwrap_or(trimmed)
        .trim();
    if after_sep.is_empty() {
        return None;
    }
    let without_ext = strip_ascii_suffix_ignore_case(after_sep, ".upk")
        .or_else(|| strip_ascii_suffix_ignore_case(after_sep, ".umap"))
        .unwrap_or(after_sep);
    let leaf = without_ext
        .rsplit('.')
        .next()
        .unwrap_or(without_ext)
        .trim();
    (!leaf.is_empty()).then_some(leaf)
}

pub(super) fn lookup_known_zone_spec(map_name: &str) -> Option<&'static KnownZoneSpec> {
    let token = normalize_zone_lookup_token(map_name)?;
    KNOWN_MAP_ZONE_SPECS.iter().find(|spec| {
        spec.aliases
            .iter()
            .any(|alias| token.eq_ignore_ascii_case(alias))
            || token.eq_ignore_ascii_case(spec.display_name)
    })
}

/// Returns true when `map_name` matches one of the known BL2 map zone specs (`UNVERIFIED`).
pub fn is_known_map_zone(map_name: &str) -> bool {
    lookup_known_zone_spec(map_name).is_some()
}

/// Returns the campaign progression rank for `map_name`, or `u16::MAX` for unknown / menu maps
/// (`UNVERIFIED` host stand-in ordering).
pub fn map_story_order_rank(map_name: &str) -> u16 {
    lookup_known_zone_spec(map_name).map_or(u16::MAX, |spec| spec.story_rank)
}

/// Returns true when `map_name` refers to a non-playable front-end or engine entry map
/// (`Menumap`, `FakeEntry`, with or without `_P` / `.upk`; `UNVERIFIED` host filter).
pub fn is_non_playable_menu_map(map_name: &str) -> bool {
    let Some(token) = normalize_zone_lookup_token(map_name) else {
        return false;
    };
    let base = strip_ascii_suffix_ignore_case(token, "_P").unwrap_or(token);
    base.eq_ignore_ascii_case("Menumap") || base.eq_ignore_ascii_case("FakeEntry")
}

/// Resolves a [`MapZoneProfile`] for `map_name` with case-insensitive matching across canonical
/// BL2 map stems, `.upk` paths, and station aliases, falling back safely to a generic profile
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn map_zone_profile_for(map_name: &str) -> MapZoneProfile {
    if let Some(spec) = lookup_known_zone_spec(map_name) {
        return MapZoneProfile {
            map_stem: spec.map_stem.to_string(),
            display_name: spec.display_name.to_string(),
            biome: spec.biome,
            recommended_level: spec.recommended_level,
            is_safe_hub: spec.is_safe_hub,
            supports_vehicles: spec.supports_vehicles,
            linked_travel_maps: spec.linked_maps.iter().map(|s| (*s).to_string()).collect(),
            default_music_track_hint: spec.music_hint.to_string(),
            default_enemy_archetype_hint: spec.enemy_hint.map(str::to_string),
        };
    }

    let token = normalize_zone_lookup_token(map_name);
    let (map_stem, display_name) = match token {
        Some(tok) if is_safe_package_stem(tok) => {
            (normalize_map_stem_casing(tok), map_display_name(tok))
        }
        Some(tok) => ("Unknown".to_string(), map_display_name(tok)),
        None => ("Unknown".to_string(), "Unknown Zone".to_string()),
    };

    MapZoneProfile {
        map_stem,
        display_name,
        biome: MapBiomeKind::AridBadlands,
        recommended_level: 1,
        is_safe_hub: false,
        supports_vehicles: false,
        linked_travel_maps: Vec::new(),
        default_music_track_hint: "pandora_ambient".to_string(),
        default_enemy_archetype_hint: Some("bandit_marauder".to_string()),
    }
}

// ------------------------------------------------------------------------------------------------ opening campaign progression chain & map resolver (lane PHASE-B1-OPENING-MAPS; UNVERIFIED host stand-in)

/// One node in the opening Borderlands 2 campaign progression chain
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Map package stems and zone display names are permitted by `AGENTS.md` rule 1; recommended
/// levels, combat/vehicle flags, progression links, and `fallback_spawn_uu` are clean-room host
/// stand-ins (`UNVERIFIED` in the running game — live spawns are always read dynamically from
/// installed `PlayerStart` / `FastTravelStation` actors via `sanctuary::spawn`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CampaignZoneNode {
    /// Canonical persistent map package stem without `.upk` (`"Glacial_P"`, `"SouthernShelf_P"`,
    /// `"Ice_P"`, `"Sanctuary_P"`).
    pub map_name: &'static str,
    /// Human-readable display name (`"Windshear Waste"`, `"Southern Shelf"`,
    /// `"Three Horns - Divide"`, `"Sanctuary"`).
    pub display_name: &'static str,
    /// Recommended Normal Mode level (`UNVERIFIED` host stand-in).
    pub recommended_level: u8,
    /// True for active combat zones; false for safe hubs such as Sanctuary (`UNVERIFIED`).
    pub is_combat_zone: bool,
    /// True when the zone includes Catch-A-Ride vehicle stations (`UNVERIFIED`).
    pub supports_vehicles: bool,
    /// Previous map stem in the opening campaign progression chain, if any (`UNVERIFIED`).
    pub prev_campaign_map: Option<&'static str>,
    /// Next map stem in the opening campaign progression chain, if any (`UNVERIFIED`).
    pub next_campaign_map: Option<&'static str>,
    /// Linked adjacent / Fast Travel target map stems (`UNVERIFIED`).
    pub linked_travel_maps: &'static [&'static str],
    /// High-level biome classification (`UNVERIFIED`).
    pub biome: MapBiomeKind,
    /// Clean-room elevated origin spawn fallback in Unreal units used only when a map lacks
    /// decoded `PlayerStart` / `FastTravelStation` spawns (`UNVERIFIED` host stand-in; never
    /// game-derived coordinates per `AGENTS.md` rule 1).
    pub fallback_spawn_uu: [f64; 3],
    /// Accepted lookup aliases (matched case-insensitively with optional `_P` / `.upk` stripping).
    pub aliases: &'static [&'static str],
}

impl CampaignZoneNode {
    /// True when this zone exposes a Catch-A-Ride vehicle station (`UNVERIFIED` host stand-in).
    pub const fn has_catch_a_ride(&self) -> bool {
        self.supports_vehicles
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(&self) -> BiomeAtmosphereHint {
        self.biome.atmosphere_hint()
    }

    /// Resolves the next [`CampaignZoneNode`] in the opening campaign sequence, if any (`UNVERIFIED`).
    pub fn next_zone(&self) -> Option<&'static CampaignZoneNode> {
        self.next_campaign_map.and_then(campaign_zone_for_map)
    }

    /// Resolves the previous [`CampaignZoneNode`] in the opening campaign sequence, if any (`UNVERIFIED`).
    pub fn prev_zone(&self) -> Option<&'static CampaignZoneNode> {
        self.prev_campaign_map.and_then(campaign_zone_for_map)
    }
}

/// Ordered opening Borderlands 2 campaign zone progression chain:
/// **Windshear Waste (`Glacial_P` / `GlacialIntro_P`) -> Southern Shelf (`SouthernShelf_P`) ->
/// Three Horns - Divide (`Ice_P` / `ThreeHornsDivide_P`) -> Sanctuary (`Sanctuary_P`)**
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
pub const OPENING_CAMPAIGN_ZONES: &[CampaignZoneNode] = &[
    CampaignZoneNode {
        map_name: "Glacial_P",
        display_name: "Windshear Waste",
        recommended_level: 1,
        is_combat_zone: true,
        supports_vehicles: false,
        prev_campaign_map: None,
        next_campaign_map: Some("SouthernShelf_P"),
        linked_travel_maps: &["SouthernShelf_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "Glacial_P",
            "Glacial",
            "GlacialIntro_P",
            "GlacialIntro",
            "GlacialIgloo",
            "WindshearWaste",
            "Windshear Waste",
            "Claptrap's Place",
            "ClaptrapsPlace",
        ],
    },
    CampaignZoneNode {
        map_name: "SouthernShelf_P",
        display_name: "Southern Shelf",
        recommended_level: 4,
        is_combat_zone: true,
        supports_vehicles: false,
        prev_campaign_map: Some("Glacial_P"),
        next_campaign_map: Some("Ice_P"),
        linked_travel_maps: &["Glacial_P", "Ice_P", "Sanctuary_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "SouthernShelf_P",
            "SouthernShelf",
            "SouthernShelfTown",
            "LiarsBerg",
            "Liar's Berg",
            "Southern Shelf",
        ],
    },
    CampaignZoneNode {
        map_name: "Ice_P",
        display_name: "Three Horns - Divide",
        recommended_level: 7,
        is_combat_zone: true,
        supports_vehicles: true,
        prev_campaign_map: Some("SouthernShelf_P"),
        next_campaign_map: Some("Sanctuary_P"),
        linked_travel_maps: &["SouthernShelf_P", "Sanctuary_P"],
        biome: MapBiomeKind::GlacialSnow,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &[
            "Ice_P",
            "Ice",
            "IceEast",
            "IceEast_P",
            "ThreeHornsDivide_P",
            "ThreeHornsDivide",
            "Three Horns - Divide",
            "Three Horns Divide",
        ],
    },
    CampaignZoneNode {
        map_name: "Sanctuary_P",
        display_name: "Sanctuary",
        recommended_level: 1,
        is_combat_zone: false,
        supports_vehicles: false,
        prev_campaign_map: Some("Ice_P"),
        next_campaign_map: None,
        linked_travel_maps: &["Ice_P", "SouthernShelf_P", "Glacial_P"],
        biome: MapBiomeKind::SanctuaryHub,
        fallback_spawn_uu: [0.0, 0.0, 128.0],
        aliases: &["Sanctuary_P", "Sanctuary", "SanctuaryAir_P", "SanctuaryAir"],
    },
];

/// Looks up the opening campaign [`CampaignZoneNode`] for `map_name` with case-insensitive
/// matching across canonical map stems, `.upk` paths, UE3 object paths, display names, and
/// optional `_P` suffix normalization (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn campaign_zone_for_map(map_name: &str) -> Option<&'static CampaignZoneNode> {
    let token = normalize_zone_lookup_token(map_name)?;
    let token_base = strip_ascii_suffix_ignore_case(token, "_P").unwrap_or(token);
    if token_base.is_empty() {
        return None;
    }

    OPENING_CAMPAIGN_ZONES.iter().find(|node| {
        let map_base = strip_ascii_suffix_ignore_case(node.map_name, "_P").unwrap_or(node.map_name);
        token.eq_ignore_ascii_case(node.map_name)
            || token_base.eq_ignore_ascii_case(map_base)
            || token.eq_ignore_ascii_case(node.display_name)
            || node.aliases.iter().any(|alias| {
                let alias_base = strip_ascii_suffix_ignore_case(alias, "_P").unwrap_or(alias);
                token.eq_ignore_ascii_case(alias) || token_base.eq_ignore_ascii_case(alias_base)
            })
    })
}

/// Probes an installed Borderlands 2 `CookedPCConsole` directory case-insensitively via
/// [`ow_core::install::resolve`] for the opening combat map packages (`SouthernShelf_P.upk`,
/// `GlacialIntro_P.upk`, `Glacial_P.upk`) and returns the first installed map package stem
/// (without `.upk`) so the host can safely jump into an installed opening combat zone
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn resolve_opening_combat_map(cooked: &Path) -> Option<String> {
    const CANDIDATES: [&str; 3] = ["SouthernShelf_P", "GlacialIntro_P", "Glacial_P"];
    for stem in CANDIDATES {
        let file_name = format!("{stem}.upk");
        if let Ok(Some(path)) = ow_core::install::resolve(cooked, &file_name)
            && path.is_file()
        {
            return Some(stem.to_string());
        }
    }
    None
}

/// Probes an installed Borderlands 2 `CookedPCConsole` directory case-insensitively via
/// [`ow_core::install::resolve`] starting from Windshear Waste (`GlacialIntro_P.upk`,
/// `Glacial_P.upk`) and falling back to `SouthernShelf_P.upk`, returning the first installed map
/// package stem (without `.upk`) (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS,
/// AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn resolve_opening_intro_map(cooked: &Path) -> Option<String> {
    const CANDIDATES: [&str; 3] = ["GlacialIntro_P", "Glacial_P", "SouthernShelf_P"];
    for stem in CANDIDATES {
        let file_name = format!("{stem}.upk");
        if let Ok(Some(path)) = ow_core::install::resolve(cooked, &file_name)
            && path.is_file()
        {
            return Some(stem.to_string());
        }
    }
    None
}

/// Default duration (seconds) of the Fast Travel blue warp-tunnel fade-in before map reload
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_WARP_TUNNEL_IN_SECS: f32 = 1.25;

/// Default duration (seconds) of the post-arrival blue/white flash decay after spawning in a map
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_WARP_ARRIVAL_FLASH_SECS: f32 = 0.65;

/// Pure host transition timer state machine for Borderlands 2's Fast Travel warp tunnel
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Lifecycle:
/// `Idle` -> `WarpTunnelIn { elapsed_s, duration_s, request }` -> `ReadyToLoad { request }`
/// -> `ArrivalFlash { elapsed_s, duration_s }` -> `Idle`.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Default)]
pub enum FastTravelWarpState {
    /// No warp sequence in progress.
    #[default]
    Idle,
    /// Blue Fast Travel warp tunnel ramping in before handing off `request` to `main.rs`.
    WarpTunnelIn {
        elapsed_s: f32,
        duration_s: f32,
        request: MapTransitionRequest,
    },
    /// Warp tunnel reached full opacity and `request` is ready for the host map-reload loop.
    ReadyToLoad {
        request: MapTransitionRequest,
    },
    /// Post-arrival bright flash fading out in the destination map.
    ArrivalFlash {
        elapsed_s: f32,
        duration_s: f32,
    },
}

impl FastTravelWarpState {
    /// Starts a new warp-tunnel ramp into `request` over `duration_s` seconds (falling back to
    /// [`DEFAULT_WARP_TUNNEL_IN_SECS`] when `duration_s` is non-finite or `<= 0.0`).
    pub fn start_warp(&mut self, request: MapTransitionRequest, duration_s: f32) {
        let safe_duration = if duration_s.is_finite() && duration_s > 0.0 {
            duration_s
        } else {
            DEFAULT_WARP_TUNNEL_IN_SECS
        };
        *self = FastTravelWarpState::WarpTunnelIn {
            elapsed_s: 0.0,
            duration_s: safe_duration,
            request,
        };
    }

    /// Starts the post-arrival flash fade-out over `duration_s` seconds (falling back to
    /// [`DEFAULT_WARP_ARRIVAL_FLASH_SECS`] when `duration_s` is non-finite or `<= 0.0`).
    pub fn begin_arrival_flash(&mut self, duration_s: f32) {
        let safe_duration = if duration_s.is_finite() && duration_s > 0.0 {
            duration_s
        } else {
            DEFAULT_WARP_ARRIVAL_FLASH_SECS
        };
        *self = FastTravelWarpState::ArrivalFlash {
            elapsed_s: 0.0,
            duration_s: safe_duration,
        };
    }

    /// Cancels any active warp or arrival flash and returns to [`Self::Idle`].
    pub fn cancel(&mut self) {
        *self = FastTravelWarpState::Idle;
    }

    /// Advances the warp sequence timer by `dt_s` seconds (NaN-safe, ignores non-finite or
    /// non-positive `dt_s`).
    pub fn advance(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let state = std::mem::take(self);
        *self = match state {
            FastTravelWarpState::Idle => FastTravelWarpState::Idle,
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                request,
            } => {
                let safe_dur = if duration_s.is_finite() && duration_s > 0.0 {
                    duration_s
                } else {
                    DEFAULT_WARP_TUNNEL_IN_SECS
                };
                let safe_elapsed = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_elapsed + dt_s;
                if !next.is_finite() || next >= safe_dur {
                    FastTravelWarpState::ReadyToLoad { request }
                } else {
                    FastTravelWarpState::WarpTunnelIn {
                        elapsed_s: next,
                        duration_s: safe_dur,
                        request,
                    }
                }
            }
            FastTravelWarpState::ReadyToLoad { request } => {
                FastTravelWarpState::ReadyToLoad { request }
            }
            FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                let safe_dur = if duration_s.is_finite() && duration_s > 0.0 {
                    duration_s
                } else {
                    DEFAULT_WARP_ARRIVAL_FLASH_SECS
                };
                let safe_elapsed = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_elapsed + dt_s;
                if !next.is_finite() || next >= safe_dur {
                    FastTravelWarpState::Idle
                } else {
                    FastTravelWarpState::ArrivalFlash {
                        elapsed_s: next,
                        duration_s: safe_dur,
                    }
                }
            }
        };
    }

    /// Consumes and returns the ready [`MapTransitionRequest`] when in [`Self::ReadyToLoad`],
    /// resetting the state to [`Self::Idle`].
    pub fn take_ready_request(&mut self) -> Option<MapTransitionRequest> {
        if matches!(self, FastTravelWarpState::ReadyToLoad { .. }) {
            match std::mem::take(self) {
                FastTravelWarpState::ReadyToLoad { request } => Some(request),
                _ => None,
            }
        } else {
            None
        }
    }

    /// Borrows the ready [`MapTransitionRequest`] when in [`Self::ReadyToLoad`].
    pub fn ready_request(&self) -> Option<&MapTransitionRequest> {
        match self {
            FastTravelWarpState::ReadyToLoad { request } => Some(request),
            _ => None,
        }
    }

    /// Borrows the pending [`MapTransitionRequest`] during [`Self::WarpTunnelIn`] or
    /// [`Self::ReadyToLoad`].
    pub fn pending_request(&self) -> Option<&MapTransitionRequest> {
        match self {
            FastTravelWarpState::WarpTunnelIn { request, .. }
            | FastTravelWarpState::ReadyToLoad { request } => Some(request),
            _ => None,
        }
    }

    /// True when no warp transition is active.
    pub const fn is_idle(&self) -> bool {
        matches!(self, FastTravelWarpState::Idle)
    }

    /// True when any warp or arrival flash phase is active.
    pub const fn is_active(&self) -> bool {
        !self.is_idle()
    }

    /// True when the warp tunnel has completed and the transition request is ready to load.
    pub const fn is_ready_to_load(&self) -> bool {
        matches!(self, FastTravelWarpState::ReadyToLoad { .. })
    }

    /// Clamped `[0.0, 1.0]` opacity for the blue Fast Travel warp tunnel overlay (NaN-safe).
    pub fn tunnel_alpha(&self) -> f32 {
        match self {
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                let raw = *elapsed_s / *duration_s;
                if raw.is_finite() {
                    raw.clamp(0.0, 1.0)
                } else {
                    0.0
                }
            }
            FastTravelWarpState::ReadyToLoad { .. } => 1.0,
            FastTravelWarpState::Idle | FastTravelWarpState::ArrivalFlash { .. } => 0.0,
        }
    }

    /// Clamped `[0.0, 1.0]` opacity for the post-arrival flash fade-out overlay (NaN-safe).
    pub fn arrival_flash_alpha(&self) -> f32 {
        match self {
            FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                let raw = *elapsed_s / *duration_s;
                if !raw.is_finite() {
                    return 0.0;
                }
                (1.0 - raw.clamp(0.0, 1.0)).clamp(0.0, 1.0)
            }
            FastTravelWarpState::Idle
            | FastTravelWarpState::WarpTunnelIn { .. }
            | FastTravelWarpState::ReadyToLoad { .. } => 0.0,
        }
    }

    /// Starts a warp tunnel using [`DEFAULT_WARP_TUNNEL_IN_SECS`] (`UNVERIFIED` host timing).
    pub fn start_warp_default(&mut self, request: MapTransitionRequest) {
        self.start_warp(request, DEFAULT_WARP_TUNNEL_IN_SECS);
    }

    /// Starts the post-arrival flash fade-out using [`DEFAULT_WARP_ARRIVAL_FLASH_SECS`] (`UNVERIFIED`).
    pub fn begin_arrival_flash_default(&mut self) {
        self.begin_arrival_flash(DEFAULT_WARP_ARRIVAL_FLASH_SECS);
    }

    /// Remaining seconds in the current timed warp phase (`0.0` when idle, ready, or non-finite).
    pub fn remaining_secs(&self) -> f32 {
        match self {
            FastTravelWarpState::WarpTunnelIn {
                elapsed_s,
                duration_s,
                ..
            }
            | FastTravelWarpState::ArrivalFlash {
                elapsed_s,
                duration_s,
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*duration_s - *elapsed_s).max(0.0)
            }
            FastTravelWarpState::Idle | FastTravelWarpState::ReadyToLoad { .. } => 0.0,
        }
    }

    /// Short human-readable label for the active warp phase (`UNVERIFIED` host telemetry).
    pub const fn phase_label(&self) -> &'static str {
        match self {
            FastTravelWarpState::Idle => "idle",
            FastTravelWarpState::WarpTunnelIn { .. } => "warp_tunnel_in",
            FastTravelWarpState::ReadyToLoad { .. } => "ready_to_load",
            FastTravelWarpState::ArrivalFlash { .. } => "arrival_flash",
        }
    }
}

/// Extracts `FastTravelStationDefinition` exports (`StationLevelName` / `LevelName`,
/// `StationDisplayName` / `OutpostDisplayName` / `StationSign`, `bInitiallyActive`, `bSendOnly`)
/// from a decoded [`Package`] in deterministic export order.
///
/// **Status: UNVERIFIED** in the running game (clean-room structural property read).
pub fn extract_travel_definitions_from_package(pkg: &Package) -> Vec<ExtractedTravelDef> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut defs = Vec::new();

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        if cls_obj.name != "FastTravelStationDefinition" {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !is_fast_travel_def_class(&cls) {
            continue;
        }
        let Some(entries) = read_travel_def_props(pkg, idx) else {
            continue;
        };

        let raw_level = find_text_prop(&entries, "StationLevelName")
            .or_else(|| find_text_prop(&entries, "LevelName"));
        let Some(raw_level) = raw_level else {
            continue;
        };
        let raw_level = raw_level.trim();
        if raw_level.is_empty() || has_unsafe_path_chars(raw_level) {
            continue;
        }
        let level_stem = strip_ascii_suffix_ignore_case(raw_level, ".upk").unwrap_or(raw_level);
        if !is_safe_package_stem(level_stem) {
            continue;
        }
        let level_name = normalize_map_stem_casing(level_stem);

        let export_path = pkg.path_of(idx).unwrap_or_else(|_| entry.name.clone());
        let station_id = entry.name.trim().to_string();
        if station_id.is_empty() || has_unsafe_path_chars(&station_id) {
            continue;
        }

        let display_name = find_text_prop(&entries, "StationDisplayName")
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| find_text_prop(&entries, "StationSign"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| map_display_name(&level_name));

        let initially_active = find_bool_prop(&entries, "bInitiallyActive").unwrap_or(false);
        let send_only = find_bool_prop(&entries, "bSendOnly").unwrap_or(false);

        defs.push(ExtractedTravelDef {
            export_path,
            station_id,
            display_name,
            level_name,
            initially_active,
            send_only,
        });
    }

    defs.sort_by(|a, b| {
        a.export_path
            .to_ascii_lowercase()
            .cmp(&b.export_path.to_ascii_lowercase())
            .then_with(|| a.station_id.cmp(&b.station_id))
    });
    defs
}

/// Resolves a Fast Travel menu entry's `(location_id, outpost_name)` to its canonical
/// `<MapName>_P` package name and checks whether `<cooked_dir>/<MapName>_P.upk` exists on disk
/// when `cooked_dir` is provided (**UNVERIFIED** host stand-in).
///
/// Rejects empty inputs and any path traversal or unsafe path characters (`..`, `/`, `\`, NUL, `:`)
/// cleanly by returning `None`.
pub fn resolve_travel_map_package(
    location_id: &str,
    outpost_name: &str,
    cooked_dir: Option<&Path>,
) -> Option<InstalledTravelDestination> {
    let loc_trimmed = location_id.trim();
    let outpost_trimmed = outpost_name.trim();

    if loc_trimmed.is_empty() && outpost_trimmed.is_empty() {
        return None;
    }
    if has_unsafe_path_chars(loc_trimmed) || has_unsafe_path_chars(outpost_trimmed) {
        return None;
    }

    let loc_token = if loc_trimmed.is_empty() {
        None
    } else {
        extract_safe_leaf_token(loc_trimmed)
    };
    let outpost_token = if outpost_trimmed.is_empty() {
        None
    } else {
        extract_safe_leaf_token(outpost_trimmed)
    };

    // If a non-empty `location_id` was supplied, it must yield a valid safe token (prevents
    // malformed or non-ASCII `location_id` values from silently falling through).
    if !loc_trimmed.is_empty() && loc_token.is_none() {
        return None;
    }

    let primary_token = loc_token.or(outpost_token)?;
    let secondary_token = outpost_token;

    // Resolve the canonical map package stem and optional on-disk `.upk` path.
    let (map_package_name, upk_path) =
        resolve_tokens_to_map_package(primary_token, secondary_token, cooked_dir)?;

    let station_id_raw = strip_ascii_suffix_ignore_case(primary_token, "_P").unwrap_or(primary_token);
    let station_id = if station_id_raw.is_empty() {
        primary_token.to_string()
    } else {
        station_id_raw.to_string()
    };

    let display_name = if !outpost_trimmed.is_empty() {
        if outpost_trimmed.contains(' ') {
            outpost_trimmed.to_string()
        } else {
            map_display_name(outpost_trimmed)
        }
    } else {
        map_display_name(&station_id)
    };

    let installed = upk_path.is_some();
    Some(InstalledTravelDestination {
        station_id,
        display_name,
        map_package_name,
        upk_path,
        is_current_map: false,
        installed,
    })
}

/// Deterministically discovers installed Fast Travel destinations in `cooked_dir`, reading real
/// `FastTravelStationDefinition` exports from `Startup.upk` (and `GD_FastTravelStations_SF.upk`
/// when present) plus any remaining installed `*_P.upk` map packages on disk (**UNVERIFIED** host
/// stand-in).
///
/// Entries are sorted deterministically (using `DetMap`, never std random-state maps) and
/// destinations whose map matches `current_map` are marked `is_current_map: true`. Outside
/// `#[cfg(test)]` (and unless `OPENWILLOW_DISABLE_DISK_CACHE=1`), persists and reuses a versioned
/// binary disk cache under `OPENWILLOW_CACHE_DIR` or `<repo_root>/local/cache/meta_v1/`.
pub fn discover_installed_travel_destinations(
    cooked_dir: &Path,
    current_map: &str,
) -> Vec<InstalledTravelDestination> {
    let disk_dir = ft_default_disk_cache_dir();
    discover_installed_travel_destinations_with_cache_dir(
        cooked_dir,
        current_map,
        disk_dir.as_deref(),
    )
}

/// Same as [`discover_installed_travel_destinations`], using an explicit on-disk cache directory
/// when `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
pub fn discover_installed_travel_destinations_with_cache_dir(
    cooked_dir: &Path,
    current_map: &str,
    cache_dir: Option<&Path>,
) -> Vec<InstalledTravelDestination> {
    let upk_index = scan_cooked_upk_index(cooked_dir);
    if upk_index.is_empty() {
        return Vec::new();
    }

    let current_canonical = canonicalize_current_map(current_map, &upk_index);

    let effective_disk_dir = if ft_disk_cache_disabled_by_env() {
        None
    } else {
        cache_dir
    };
    let dest_manifest = effective_disk_dir
        .map(|_| build_ft_dest_disk_manifest(cooked_dir, &upk_index));
    if let (Some(dir), Some(manifest)) = (effective_disk_dir, dest_manifest.as_ref())
        && let Some(mut cached) = load_ft_dest_disk_cache(dir, manifest)
    {
        for dest in &mut cached {
            dest.is_current_map = current_canonical
                .as_deref()
                .is_some_and(|cur| cur.eq_ignore_ascii_case(&dest.map_package_name));
        }
        return cached;
    }

    // 1. Read real `FastTravelStationDefinition` exports from `Startup.upk` (and
    //    `GD_FastTravelStations_SF.upk` when present).
    let mut extracted_defs = Vec::new();
    for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
        if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
            && let Ok(pkg) = Package::load(pkg_path)
        {
            extracted_defs.extend(extract_travel_definitions_from_package(&pkg));
        }
    }

    let mut destinations: Vec<InstalledTravelDestination> = Vec::new();
    let mut seen_station_map: DetMap<(String, String), ()> = DetMap::new();
    let mut covered_maps: DetMap<String, ()> = DetMap::new();

    for def in extracted_defs {
        if def.send_only {
            continue;
        }
        let Some((disk_stem, disk_path)) = lookup_upk_in_index(&def.level_name, &upk_index) else {
            continue;
        };
        let map_lower = disk_stem.to_ascii_lowercase();
        let dedup_key = (def.station_id.to_ascii_lowercase(), map_lower.clone());
        if seen_station_map.contains_key(&dedup_key) {
            continue;
        }
        seen_station_map.insert(dedup_key, ());
        covered_maps.insert(map_lower.clone(), ());

        destinations.push(InstalledTravelDestination {
            station_id: def.station_id,
            display_name: def.display_name,
            map_package_name: disk_stem,
            upk_path: Some(disk_path),
            is_current_map: false,
            installed: true,
        });
    }

    // 2. Include any remaining installed `*_P.upk` map files not already covered by a loaded
    //    `FastTravelStationDefinition` (handles synthetic directories without `Startup.upk` and
    //    extra base-game / DLC persistent maps).
    for (stem_lower, (disk_stem, disk_path)) in &upk_index {
        if covered_maps.contains_key(stem_lower) {
            continue;
        }
        let Some(base_id) = strip_ascii_suffix_ignore_case(disk_stem, "_P") else {
            continue;
        };
        if base_id.is_empty() || !is_safe_package_stem(disk_stem) {
            continue;
        }
        destinations.push(InstalledTravelDestination {
            station_id: base_id.to_string(),
            display_name: map_display_name(disk_stem),
            map_package_name: disk_stem.clone(),
            upk_path: Some(disk_path.clone()),
            is_current_map: false,
            installed: true,
        });
    }

    destinations.sort_by(|a, b| {
        a.display_name
            .to_ascii_lowercase()
            .cmp(&b.display_name.to_ascii_lowercase())
            .then_with(|| {
                a.station_id
                    .to_ascii_lowercase()
                    .cmp(&b.station_id.to_ascii_lowercase())
            })
            .then_with(|| {
                a.map_package_name
                    .to_ascii_lowercase()
                    .cmp(&b.map_package_name.to_ascii_lowercase())
            })
    });

    if let (Some(dir), Some(manifest)) = (effective_disk_dir, dest_manifest.as_ref()) {
        save_ft_dest_disk_cache(dir, manifest, &destinations);
    }

    for dest in &mut destinations {
        dest.is_current_map = current_canonical
            .as_deref()
            .is_some_and(|cur| cur.eq_ignore_ascii_case(&dest.map_package_name));
    }
    destinations
}

/// Deterministically discovers installed playable Fast Travel destinations in `cooked_dir`,
/// filtering out non-playable front-end / engine entry maps (`Menumap`, `FakeEntry`) and sorting
/// deterministically with Sanctuary first, then alphabetical by display name
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
pub fn discover_installed_travel_destinations_sorted(
    cooked_dir: &Path,
) -> Vec<InstalledTravelDestination> {
    let disk_dir = ft_default_disk_cache_dir();
    discover_installed_travel_destinations_sorted_with_cache_dir(cooked_dir, disk_dir.as_deref())
}

/// Same as [`discover_installed_travel_destinations_sorted`], using an explicit on-disk cache
/// directory when `cache_dir` is `Some` (bypassed when `OPENWILLOW_DISABLE_DISK_CACHE=1`).
pub fn discover_installed_travel_destinations_sorted_with_cache_dir(
    cooked_dir: &Path,
    cache_dir: Option<&Path>,
) -> Vec<InstalledTravelDestination> {
    let mut destinations: Vec<InstalledTravelDestination> =
        discover_installed_travel_destinations_with_cache_dir(cooked_dir, "", cache_dir)
            .into_iter()
            .filter(|dest| {
                !is_non_playable_menu_map(&dest.map_package_name)
                    && !is_non_playable_menu_map(&dest.station_id)
            })
            .collect();

    destinations.sort_by(|a, b| {
        let a_is_sanctuary = a.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
        let b_is_sanctuary = b.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
        b_is_sanctuary
            .cmp(&a_is_sanctuary)
            .then_with(|| {
                a.display_name
                    .to_ascii_lowercase()
                    .cmp(&b.display_name.to_ascii_lowercase())
            })
            .then_with(|| {
                a.station_id
                    .to_ascii_lowercase()
                    .cmp(&b.station_id.to_ascii_lowercase())
            })
            .then_with(|| {
                a.map_package_name
                    .to_ascii_lowercase()
                    .cmp(&b.map_package_name.to_ascii_lowercase())
            })
    });
    destinations
}

// ------------------------------------------------------------------------------------------------ Versioned on-disk meta caches

/// Versioned binary disk caches for Fast Travel destination discovery (`OWFTDS01`) and per-map
/// station meshes/textures/exit points (`OWFTST01`) (lane W6-4, AI-assisted (Antigravity /
/// Gemini 4 Neon); `UNVERIFIED` host cache format).
pub(super) const FT_DEST_DISK_CACHE_MAGIC: &[u8; 8] = b"OWFTDS01";
pub(super) const FT_SCENE_DISK_CACHE_MAGIC: &[u8; 8] = b"OWFTST01";
pub(super) const FT_DISK_CACHE_VERSION: u32 = 2;
pub(super) const FT_DISK_CACHE_HEADER_LEN: usize = 8 + 4 + 8;
pub(super) const FT_DEST_DISK_CACHE_MAX_BYTES: u64 = 16 * 1024 * 1024;
pub(super) const FT_SCENE_DISK_CACHE_MAX_BYTES: u64 = 64 * 1024 * 1024;
pub(super) const FT_DISK_CACHE_MAX_SOURCES: usize = 512;
pub(super) const FT_DISK_CACHE_MAX_DESTS: usize = 4_096;
pub(super) const FT_DISK_CACHE_MAX_STATIONS: usize = 1_024;
pub(super) const FT_DISK_CACHE_MAX_EXITS: usize = 256;
pub(super) const FT_DISK_CACHE_MAX_VERTS: usize = 262_144;
pub(super) const FT_DISK_CACHE_MAX_INDICES: usize = 1_048_576;
pub(super) const FT_DISK_CACHE_MAX_SECTIONS: usize = 1_024;
pub(super) const FT_DISK_CACHE_MAX_TEXTURES: usize = 256;
pub(super) const FT_DISK_CACHE_MAX_MIPS: usize = 32;
pub(super) const FT_DISK_CACHE_MAX_RGBA_BYTES: usize = 32 * 1024 * 1024;
pub(super) const FT_DISK_CACHE_MAX_STR_BYTES: usize = 16 * 1024;

pub(super) static FT_DISK_CACHE_SEQ: AtomicU64 = AtomicU64::new(1);
#[cfg(test)]
pub(super) static FT_DEST_DISK_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
pub(super) static FT_SCENE_DISK_CACHE_HITS: AtomicU64 = AtomicU64::new(0);

pub(super) fn ft_fnv1a_64(bytes: &[u8]) -> u64 {
    const PRIME_128: u128 = 0x0000_0000_0100_0000_0000_0000_0000_013b_u128;
    const PRIME_64: u64 = 0x0000_0100_0000_01b3_u64;
    let mut h0 = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let mut h1 = 0x9e37_79b9_7f4a_7c15_bf58_476d_1ce4_e5b9_u128;
    let mut h2 = 0x94d0_49bb_1331_11eb_cbf2_9ce4_8422_2325_u128;
    let mut h3 = 0xff51_afd7_ed55_8ccd_c4ce_b9fe_1a85_ec53_u128;
    let (blocks, rem_bytes) = bytes.as_chunks::<16>();
    let (quads, rem_blocks) = blocks.as_chunks::<4>();
    for &[b0, b1, b2, b3] in quads {
        h0 = (h0 ^ u128::from_le_bytes(b0)).wrapping_mul(PRIME_128);
        h1 = (h1 ^ u128::from_le_bytes(b1)).wrapping_mul(PRIME_128);
        h2 = (h2 ^ u128::from_le_bytes(b2)).wrapping_mul(PRIME_128);
        h3 = (h3 ^ u128::from_le_bytes(b3)).wrapping_mul(PRIME_128);
    }
    let mut acc = h0 ^ h1.rotate_left(29) ^ h2.rotate_left(61) ^ h3.rotate_left(97);
    for &b in rem_blocks {
        acc = (acc ^ u128::from_le_bytes(b)).wrapping_mul(PRIME_128);
    }
    let mut hash = (acc as u64) ^ ((acc >> 64) as u64) ^ (bytes.len() as u64);
    for &b in rem_bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(PRIME_64);
    }
    hash ^= hash >> 33;
    hash = hash.wrapping_mul(0xff51_afd7_ed55_8ccd_u64);
    hash ^= hash >> 33;
    hash
}

pub(super) fn ft_system_time_to_nanos(time: SystemTime) -> i128 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(dur) => i128::try_from(dur.as_nanos()).unwrap_or(i128::MAX),
        Err(err) => {
            let neg = i128::try_from(err.duration().as_nanos()).unwrap_or(i128::MAX);
            -neg
        }
    }
}

pub(super) fn ft_parse_disable_disk_cache_flag(val: Option<&std::ffi::OsStr>) -> bool {
    val.and_then(|s| s.to_str())
        .map(str::trim)
        .is_some_and(|s| matches!(s, "1" | "true" | "TRUE" | "yes" | "YES"))
}

pub(super) fn ft_disk_cache_disabled_by_env() -> bool {
    ft_parse_disable_disk_cache_flag(std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE").as_deref())
}

pub(super) fn ft_find_repo_root_from(start: &Path) -> Option<PathBuf> {
    let mut cur = Some(start);
    for _ in 0..16 {
        let dir = cur?;
        if dir.join("Cargo.toml").is_file() && dir.join("crates").is_dir() {
            return Some(dir.to_path_buf());
        }
        cur = dir.parent();
    }
    None
}

pub(super) fn ft_resolve_default_disk_cache_dir_from(
    disable_env: Option<&std::ffi::OsStr>,
    cache_dir_env: Option<&std::ffi::OsStr>,
    cwd: Option<&Path>,
    exe_dir: Option<&Path>,
) -> Option<PathBuf> {
    if ft_parse_disable_disk_cache_flag(disable_env) {
        return None;
    }
    if let Some(dir) = cache_dir_env.filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(dir));
    }
    let repo_root = cwd
        .and_then(ft_find_repo_root_from)
        .or_else(|| exe_dir.and_then(ft_find_repo_root_from))?;
    Some(repo_root.join("local").join("cache").join("meta_v1"))
}

pub(super) fn ft_default_disk_cache_dir() -> Option<PathBuf> {
    #[cfg(test)]
    {
        None
    }
    #[cfg(not(test))]
    {
        let disable = std::env::var_os("OPENWILLOW_DISABLE_DISK_CACHE");
        let explicit_env = std::env::var_os("OPENWILLOW_CACHE_DIR");
        let cwd = std::env::current_dir().ok();
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf));
        ft_resolve_default_disk_cache_dir_from(
            disable.as_deref(),
            explicit_env.as_deref(),
            cwd.as_deref(),
            exe_dir.as_deref(),
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct FtDiskSourceEntry {
    pub(super) path: String,
    pub(super) file_len: u64,
    pub(super) modified_nanos: i128,
}

pub(super) fn ft_normalize_path_string(path: &Path) -> String {
    let norm = fs::canonicalize(path)
        .or_else(|_| std::path::absolute(path))
        .unwrap_or_else(|_| path.to_path_buf());
    norm.to_string_lossy().into_owned()
}

pub(super) fn ft_stat_existing_file(path: &Path) -> Option<FtDiskSourceEntry> {
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let modified_nanos = meta
        .modified()
        .ok()
        .map(ft_system_time_to_nanos)
        .unwrap_or(0);
    Some(FtDiskSourceEntry {
        path: ft_normalize_path_string(path),
        file_len: meta.len(),
        modified_nanos,
    })
}

pub(super) struct FtBinWriter {
    buf: Vec<u8>,
}

impl FtBinWriter {
    fn new() -> Self {
        Self { buf: Vec::new() }
    }

    fn write_u8(&mut self, v: u8) {
        self.buf.push(v);
    }

    fn write_bool(&mut self, v: bool) {
        self.write_u8(u8::from(v));
    }

    fn write_i32(&mut self, v: i32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u32(&mut self, v: u32) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_u64(&mut self, v: u64) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_i128(&mut self, v: i128) {
        self.buf.extend_from_slice(&v.to_le_bytes());
    }

    fn write_f32(&mut self, v: f32) {
        self.write_u32(v.to_bits());
    }

    fn write_f64(&mut self, v: f64) {
        self.write_u64(v.to_bits());
    }

    fn write_vec3_f32(&mut self, v: [f32; 3]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
        self.write_f32(v[2]);
    }

    fn write_vec2_f32(&mut self, v: [f32; 2]) {
        self.write_f32(v[0]);
        self.write_f32(v[1]);
    }

    fn write_rotator(&mut self, r: Rotator) {
        self.write_i32(r.pitch);
        self.write_i32(r.yaw);
        self.write_i32(r.roll);
    }

    fn write_str(&mut self, s: &str) -> Option<()> {
        if s.len() > FT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        self.write_u32(u32::try_from(s.len()).ok()?);
        self.buf.extend_from_slice(s.as_bytes());
        Some(())
    }

    fn write_opt_str(&mut self, s: Option<&str>) -> Option<()> {
        match s {
            Some(text) => {
                self.write_u8(1);
                self.write_str(text)
            }
            None => {
                self.write_u8(0);
                Some(())
            }
        }
    }

    fn write_opt_f32(&mut self, v: Option<f32>) {
        match v {
            Some(f) => {
                self.write_u8(1);
                self.write_f32(f);
            }
            None => self.write_u8(0),
        }
    }
}

pub(super) struct FtBinReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> FtBinReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.remaining() < n {
            return None;
        }
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Some(slice)
    }

    fn read_u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn read_bool(&mut self) -> Option<bool> {
        match self.read_u8()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    fn read_i32(&mut self) -> Option<i32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(i32::from_le_bytes(b))
    }

    fn read_u32(&mut self) -> Option<u32> {
        let b: [u8; 4] = self.take(4)?.try_into().ok()?;
        Some(u32::from_le_bytes(b))
    }

    fn read_u64(&mut self) -> Option<u64> {
        let b: [u8; 8] = self.take(8)?.try_into().ok()?;
        Some(u64::from_le_bytes(b))
    }

    fn read_i128(&mut self) -> Option<i128> {
        let b: [u8; 16] = self.take(16)?.try_into().ok()?;
        Some(i128::from_le_bytes(b))
    }

    fn read_f32(&mut self) -> Option<f32> {
        Some(f32::from_bits(self.read_u32()?))
    }

    fn read_f64(&mut self) -> Option<f64> {
        Some(f64::from_bits(self.read_u64()?))
    }

    fn read_vec3_f32(&mut self) -> Option<[f32; 3]> {
        Some([self.read_f32()?, self.read_f32()?, self.read_f32()?])
    }

    fn read_rotator(&mut self) -> Option<Rotator> {
        Some(Rotator::new(
            self.read_i32()?,
            self.read_i32()?,
            self.read_i32()?,
        ))
    }

    fn read_str(&mut self) -> Option<String> {
        let len = usize::try_from(self.read_u32()?).ok()?;
        if len > FT_DISK_CACHE_MAX_STR_BYTES {
            return None;
        }
        let bytes = self.take(len)?;
        std::str::from_utf8(bytes).ok().map(str::to_string)
    }

    fn read_opt_str(&mut self) -> Option<Option<String>> {
        match self.read_u8()? {
            0 => Some(None),
            1 => Some(Some(self.read_str()?)),
            _ => None,
        }
    }

    fn read_opt_f32(&mut self) -> Option<Option<f32>> {
        match self.read_u8()? {
            0 => Some(None),
            1 => Some(Some(self.read_f32()?)),
            _ => None,
        }
    }
}

pub(super) fn ft_write_atomic_cache_file(path: &Path, bytes: &[u8]) {
    let Some(parent) = path.parent() else {
        return;
    };
    if fs::create_dir_all(parent).is_err() {
        return;
    }
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("ft_cache.bin");
    let seq = FT_DISK_CACHE_SEQ.fetch_add(1, AtomicOrdering::Relaxed);
    let tmp_path = parent.join(format!("{file_name}.{}.{seq}.tmp", std::process::id()));
    if fs::write(&tmp_path, bytes).is_err() {
        let _ = fs::remove_file(&tmp_path);
        return;
    }
    if fs::rename(&tmp_path, path).is_err() {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp_path, path).is_err() {
            let _ = fs::remove_file(&tmp_path);
        }
    }
}

// ---- Installed destinations cache (`OWFTDS01`) ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FtDestDiskManifest {
    cache_key_hash: u64,
    upk_index_count: u32,
    upk_index_hash: u64,
    sources: Vec<FtDiskSourceEntry>,
}

pub(super) fn build_ft_dest_disk_manifest(
    cooked_dir: &Path,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> FtDestDiskManifest {
    let cooked_norm = ft_normalize_path_string(cooked_dir);
    let cache_key_hash = ft_fnv1a_64(cooked_norm.as_bytes());

    let mut idx_buf = Vec::with_capacity(upk_index.len().saturating_mul(32));
    for (stem_lower, (disk_stem, disk_path)) in upk_index {
        idx_buf.extend_from_slice(stem_lower.as_bytes());
        idx_buf.push(0);
        idx_buf.extend_from_slice(disk_stem.as_bytes());
        idx_buf.push(0);
        idx_buf.extend_from_slice(disk_path.to_string_lossy().as_bytes());
        idx_buf.push(0);
    }

    let mut sources = Vec::new();
    for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
        if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
            && let Some(entry) = ft_stat_existing_file(pkg_path)
        {
            sources.push(entry);
        }
    }
    sources.sort();
    sources.dedup();

    FtDestDiskManifest {
        cache_key_hash,
        upk_index_count: u32::try_from(upk_index.len()).unwrap_or(u32::MAX),
        upk_index_hash: ft_fnv1a_64(&idx_buf),
        sources,
    }
}

pub(super) fn ft_dest_disk_cache_path(cache_dir: &Path, manifest: &FtDestDiskManifest) -> PathBuf {
    cache_dir.join(format!("ft_destinations_{:016x}.bin", manifest.cache_key_hash))
}

pub(super) fn encode_ft_dest_disk_cache(
    manifest: &FtDestDiskManifest,
    dests: &[InstalledTravelDestination],
) -> Option<Vec<u8>> {
    if manifest.sources.len() > FT_DISK_CACHE_MAX_SOURCES || dests.len() > FT_DISK_CACHE_MAX_DESTS {
        return None;
    }
    let mut body = FtBinWriter::new();
    body.write_u32(manifest.upk_index_count);
    body.write_u64(manifest.upk_index_hash);
    body.write_u32(u32::try_from(manifest.sources.len()).ok()?);
    for src in &manifest.sources {
        body.write_str(&src.path)?;
        body.write_u64(src.file_len);
        body.write_i128(src.modified_nanos);
    }
    body.write_u32(u32::try_from(dests.len()).ok()?);
    for d in dests {
        body.write_str(&d.station_id)?;
        body.write_str(&d.display_name)?;
        body.write_str(&d.map_package_name)?;
        body.write_opt_str(d.upk_path.as_deref().map(|p| p.to_string_lossy()).as_deref())?;
        body.write_bool(d.installed);
    }

    let total_len = FT_DISK_CACHE_HEADER_LEN.checked_add(body.buf.len())?;
    if total_len as u64 > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let checksum = ft_fnv1a_64(&body.buf);
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(FT_DEST_DISK_CACHE_MAGIC);
    out.extend_from_slice(&FT_DISK_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&body.buf);
    Some(out)
}

pub(super) fn decode_ft_dest_disk_cache(
    raw: &[u8],
    expected: &FtDestDiskManifest,
) -> Option<Vec<InstalledTravelDestination>> {
    if raw.len() < FT_DISK_CACHE_HEADER_LEN || raw.len() as u64 > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    if &raw[0..8] != FT_DEST_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if version != FT_DISK_CACHE_VERSION {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    let body = &raw[FT_DISK_CACHE_HEADER_LEN..];
    if ft_fnv1a_64(body) != stored_checksum {
        return None;
    }

    let mut r = FtBinReader::new(body);
    if r.read_u32()? != expected.upk_index_count || r.read_u64()? != expected.upk_index_hash {
        return None;
    }
    let src_count = usize::try_from(r.read_u32()?).ok()?;
    if src_count != expected.sources.len() || src_count > FT_DISK_CACHE_MAX_SOURCES {
        return None;
    }
    for exp in &expected.sources {
        let p = r.read_str()?;
        let len = r.read_u64()?;
        let mtime = r.read_i128()?;
        if p != exp.path || len != exp.file_len || mtime != exp.modified_nanos {
            return None;
        }
    }

    let dest_count = usize::try_from(r.read_u32()?).ok()?;
    if dest_count > FT_DISK_CACHE_MAX_DESTS || r.remaining() < dest_count.saturating_mul(14) {
        return None;
    }
    let mut out = Vec::with_capacity(dest_count);
    for _ in 0..dest_count {
        let station_id = r.read_str()?;
        let display_name = r.read_str()?;
        let map_package_name = r.read_str()?;
        let upk_path = r.read_opt_str()?.map(PathBuf::from);
        let installed = r.read_bool()?;
        out.push(InstalledTravelDestination {
            station_id,
            display_name,
            map_package_name,
            upk_path,
            is_current_map: false,
            installed,
        });
    }
    if r.remaining() != 0 {
        return None;
    }
    Some(out)
}

pub(super) fn load_ft_dest_disk_cache(
    cache_dir: &Path,
    manifest: &FtDestDiskManifest,
) -> Option<Vec<InstalledTravelDestination>> {
    let path = ft_dest_disk_cache_path(cache_dir, manifest);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > FT_DEST_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let dests = decode_ft_dest_disk_cache(&raw, manifest)?;
    #[cfg(test)]
    FT_DEST_DISK_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(dests)
}

pub(super) fn save_ft_dest_disk_cache(
    cache_dir: &Path,
    manifest: &FtDestDiskManifest,
    dests: &[InstalledTravelDestination],
) {
    if let Some(bytes) = encode_ft_dest_disk_cache(manifest, dests) {
        let path = ft_dest_disk_cache_path(cache_dir, manifest);
        ft_write_atomic_cache_file(&path, &bytes);
    }
}

// ---- Per-map FastTravelStationsState cache (`OWFTST01`) ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FtSceneDiskManifest {
    pub(super) cache_key_hash: u64,
    pub(super) scene_map: String,
    pub(super) level_order_hash: u64,
    pub(super) player_starts_hash: u64,
    pub(super) sources: Vec<FtDiskSourceEntry>,
}

pub(super) fn build_ft_scene_disk_manifest(scene: &Scene, defs: &DefStore) -> Option<FtSceneDiskManifest> {
    if scene.levels.is_empty() {
        return None;
    }
    let mut sources: Vec<FtDiskSourceEntry> = Vec::with_capacity(scene.levels.len() + 8);
    let mut order_buf: Vec<u8> = Vec::new();
    let mut key_buf: Vec<u8> = Vec::new();
    key_buf.extend_from_slice(scene.map.as_bytes());
    key_buf.push(0);

    for level in &scene.levels {
        let pkg = defs.packages().get(level.package);
        // Skip disk cache cleanly for synthetic in-memory packages not backed by a real file.
        let src = ft_stat_existing_file(&pkg.source)?;
        order_buf.extend_from_slice(level.name.as_bytes());
        order_buf.push(0);
        order_buf.extend_from_slice(src.path.as_bytes());
        order_buf.push(0);
        key_buf.extend_from_slice(src.path.as_bytes());
        key_buf.push(0);
        sources.push(src);
    }

    // Track `*.tfc` files in `tfc_root` so texture streaming edits invalidate cached painted diffuse maps.
    let tfc_root = scene.assets.tfc_root.as_path();
    if let Ok(read_dir) = fs::read_dir(tfc_root) {
        for entry in read_dir.flatten() {
            let fname = entry.file_name();
            if fname
                .to_str()
                .is_some_and(|n| strip_ascii_suffix_ignore_case(n, ".tfc").is_some())
            {
                let p = entry.path();
                if let Some(src) = ft_stat_existing_file(&p) {
                    sources.push(src);
                }
            }
        }
    }
    sources.sort();
    sources.dedup();

    // Deterministic digest of `scene.player_starts` (`OrderedMap` iteration order).
    let mut ps_buf: Vec<u8> = Vec::new();
    for (k, start) in scene.player_starts.iter() {
        ps_buf.extend_from_slice(&k.level.to_le_bytes());
        ps_buf.extend_from_slice(&k.export.to_le_bytes());
        ps_buf.extend_from_slice(start.path.as_bytes());
        ps_buf.push(0);
        for c in start.pose.location {
            ps_buf.extend_from_slice(&c.to_bits().to_le_bytes());
        }
        ps_buf.extend_from_slice(&start.pose.rotation.pitch.to_le_bytes());
        ps_buf.extend_from_slice(&start.pose.rotation.yaw.to_le_bytes());
        ps_buf.extend_from_slice(&start.pose.rotation.roll.to_le_bytes());
    }

    Some(FtSceneDiskManifest {
        cache_key_hash: ft_fnv1a_64(&key_buf),
        scene_map: scene.map.clone(),
        level_order_hash: ft_fnv1a_64(&order_buf),
        player_starts_hash: ft_fnv1a_64(&ps_buf),
        sources,
    })
}

pub(super) fn ft_scene_disk_cache_path(cache_dir: &Path, manifest: &FtSceneDiskManifest) -> PathBuf {
    let slug = sanitize_texture_slug(&manifest.scene_map);
    cache_dir.join(format!("ft_scene_{slug}_{:016x}.bin", manifest.cache_key_hash))
}

pub(super) fn write_placed_station(w: &mut FtBinWriter, st: &PlacedTravelStation) -> Option<()> {
    w.write_str(&st.level)?;
    w.write_str(&st.path)?;
    w.write_u8(match st.kind {
        TravelStationKind::FastTravel => 0,
        TravelStationKind::ResurrectCheckpoint => 1,
    });
    w.write_opt_str(st.travel_definition.as_deref())?;
    w.write_opt_str(st.teleport_dest_path.as_deref())?;
    w.write_vec3_f32(st.location);
    w.write_rotator(st.rotation);
    w.write_f32(st.draw_scale);
    w.write_vec3_f32(st.draw_scale3d);
    for row in st.world_affine.rows {
        for c in row {
            w.write_f64(c);
        }
    }
    for c in st.world_affine.translation {
        w.write_f64(c);
    }
    w.write_vec3_f32(st.world_aabb.min);
    w.write_vec3_f32(st.world_aabb.max);
    if st.exit_points.len() > FT_DISK_CACHE_MAX_EXITS {
        return None;
    }
    w.write_u32(u32::try_from(st.exit_points.len()).ok()?);
    for ep in &st.exit_points {
        w.write_str(&ep.path)?;
        w.write_vec3_f32(ep.location);
        w.write_rotator(ep.rotation);
        w.write_f32(ep.yaw_deg);
    }
    w.write_bool(st.can_resurrect);
    w.write_opt_f32(st.touch_radius);
    w.write_opt_f32(st.touch_height);
    Some(())
}

pub(super) fn read_placed_station(r: &mut FtBinReader<'_>) -> Option<PlacedTravelStation> {
    let level = r.read_str()?;
    let path = r.read_str()?;
    let kind = match r.read_u8()? {
        0 => TravelStationKind::FastTravel,
        1 => TravelStationKind::ResurrectCheckpoint,
        _ => return None,
    };
    let travel_definition = r.read_opt_str()?;
    let teleport_dest_path = r.read_opt_str()?;
    let location = r.read_vec3_f32()?;
    let rotation = r.read_rotator()?;
    let draw_scale = r.read_f32()?;
    let draw_scale3d = r.read_vec3_f32()?;
    let mut rows = [[0.0f64; 3]; 3];
    for row in &mut rows {
        for c in row {
            *c = r.read_f64()?;
        }
    }
    let translation = [r.read_f64()?, r.read_f64()?, r.read_f64()?];
    let world_affine = Affine { rows, translation };
    let world_aabb = Aabb {
        min: r.read_vec3_f32()?,
        max: r.read_vec3_f32()?,
    };
    let exit_count = usize::try_from(r.read_u32()?).ok()?;
    if exit_count > FT_DISK_CACHE_MAX_EXITS || r.remaining() < exit_count.saturating_mul(32) {
        return None;
    }
    let mut exit_points = Vec::with_capacity(exit_count);
    for _ in 0..exit_count {
        let ep_path = r.read_str()?;
        let ep_loc = r.read_vec3_f32()?;
        let ep_rot = r.read_rotator()?;
        let ep_yaw = r.read_f32()?;
        exit_points.push(StationExitPoint {
            path: ep_path,
            location: ep_loc,
            rotation: ep_rot,
            yaw_deg: ep_yaw,
        });
    }
    let can_resurrect = r.read_bool()?;
    let touch_radius = r.read_opt_f32()?;
    let touch_height = r.read_opt_f32()?;
    Some(PlacedTravelStation {
        level,
        path,
        kind,
        travel_definition,
        teleport_dest_path,
        location,
        rotation,
        draw_scale,
        draw_scale3d,
        world_affine,
        world_aabb,
        exit_points,
        can_resurrect,
        touch_radius,
        touch_height,
    })
}

pub(super) fn write_opt_mesh_data(w: &mut FtBinWriter, mesh: Option<&MeshData>) -> Option<()> {
    let Some(m) = mesh else {
        w.write_u8(0);
        return Some(());
    };
    if m.vertices.len() > FT_DISK_CACHE_MAX_VERTS
        || m.indices.len() > FT_DISK_CACHE_MAX_INDICES
        || m.sections.len() > FT_DISK_CACHE_MAX_SECTIONS
    {
        return None;
    }
    w.write_u8(1);
    w.write_str(&m.path)?;
    w.write_bool(m.lightmap_uvs);
    w.write_u32(u32::try_from(m.vertices.len()).ok()?);
    for v in &m.vertices {
        w.write_vec3_f32(v.position);
        w.write_vec3_f32(v.normal);
        w.write_vec2_f32(v.uv);
        w.write_vec2_f32(v.lightmap_uv);
    }
    w.write_u32(u32::try_from(m.indices.len()).ok()?);
    for &idx in &m.indices {
        w.write_u32(idx);
    }
    w.write_u32(u32::try_from(m.sections.len()).ok()?);
    for sec in &m.sections {
        w.write_u32(sec.first_index);
        w.write_u32(sec.index_count);
    }
    Some(())
}

pub(super) fn read_opt_mesh_data(r: &mut FtBinReader<'_>) -> Option<Option<MeshData>> {
    match r.read_u8()? {
        0 => Some(None),
        1 => {
            let path = r.read_str()?;
            let lightmap_uvs = r.read_bool()?;
            let vert_count = usize::try_from(r.read_u32()?).ok()?;
            let vert_bytes = vert_count.checked_mul(40)?;
            if vert_count > FT_DISK_CACHE_MAX_VERTS || r.remaining() < vert_bytes {
                return None;
            }
            let raw_verts = r.take(vert_bytes)?;
            let (vfields, _) = raw_verts.as_chunks::<4>();
            let (vrows, _) = vfields.as_chunks::<10>();
            let mut vertices = Vec::with_capacity(vert_count);
            for &[px, py, pz, nx, ny, nz, u, v, lu, lv] in vrows {
                vertices.push(Vertex {
                    position: [
                        f32::from_le_bytes(px),
                        f32::from_le_bytes(py),
                        f32::from_le_bytes(pz),
                    ],
                    normal: [
                        f32::from_le_bytes(nx),
                        f32::from_le_bytes(ny),
                        f32::from_le_bytes(nz),
                    ],
                    uv: [f32::from_le_bytes(u), f32::from_le_bytes(v)],
                    lightmap_uv: [f32::from_le_bytes(lu), f32::from_le_bytes(lv)],
                });
            }
            let idx_count = usize::try_from(r.read_u32()?).ok()?;
            let idx_bytes = idx_count.checked_mul(4)?;
            if idx_count > FT_DISK_CACHE_MAX_INDICES || r.remaining() < idx_bytes {
                return None;
            }
            let raw_indices = r.take(idx_bytes)?;
            let (iwords, _) = raw_indices.as_chunks::<4>();
            let mut indices = Vec::with_capacity(idx_count);
            for &w in iwords {
                indices.push(u32::from_le_bytes(w));
            }
            let sec_count = usize::try_from(r.read_u32()?).ok()?;
            if sec_count > FT_DISK_CACHE_MAX_SECTIONS || r.remaining() < sec_count.saturating_mul(8) {
                return None;
            }
            let mut sections = Vec::with_capacity(sec_count);
            for _ in 0..sec_count {
                sections.push(SectionRange {
                    first_index: r.read_u32()?,
                    index_count: r.read_u32()?,
                });
            }
            Some(Some(MeshData {
                path,
                vertices,
                indices,
                sections,
                lightmap_uvs,
            }))
        }
        _ => None,
    }
}

pub(super) fn write_texture_asset(w: &mut FtBinWriter, tex: &TextureAsset) -> Option<()> {
    if tex.mips.len() > FT_DISK_CACHE_MAX_MIPS {
        return None;
    }
    w.write_str(&tex.path)?;
    let fmt_tag = match tex.format {
        PixelFormat::Dxt1 => 0u8,
        PixelFormat::Dxt5 => 1u8,
        PixelFormat::A8R8G8B8 => 2u8,
        PixelFormat::G8 => 3u8,
        _ => return None,
    };
    w.write_u8(fmt_tag);
    w.write_str(&tex.cache_name)?;
    w.write_u32(u32::try_from(tex.serialized_mip_count).ok()?);
    w.write_u32(u32::try_from(tex.mips.len()).ok()?);
    for mip in &tex.mips {
        if mip.rgba.len() > FT_DISK_CACHE_MAX_RGBA_BYTES {
            return None;
        }
        w.write_u32(u32::try_from(mip.index).ok()?);
        w.write_u32(mip.flags);
        w.write_u32(mip.decoded_bytes);
        w.write_u32(mip.stored_bytes);
        w.write_u32(mip.offset);
        w.write_u32(mip.width);
        w.write_u32(mip.height);
        w.write_u32(u32::try_from(mip.rgba.len()).ok()?);
        w.buf.extend_from_slice(&mip.rgba);
    }
    Some(())
}

pub(super) fn read_texture_asset(r: &mut FtBinReader<'_>) -> Option<TextureAsset> {
    let path = r.read_str()?;
    let format = match r.read_u8()? {
        0 => PixelFormat::Dxt1,
        1 => PixelFormat::Dxt5,
        2 => PixelFormat::A8R8G8B8,
        3 => PixelFormat::G8,
        _ => return None,
    };
    let cache_name = r.read_str()?;
    let serialized_mip_count = usize::try_from(r.read_u32()?).ok()?;
    let mip_count = usize::try_from(r.read_u32()?).ok()?;
    if mip_count > FT_DISK_CACHE_MAX_MIPS || r.remaining() < mip_count.saturating_mul(32) {
        return None;
    }
    let template = try_blank_rgba_texture_template()?;
    let mip_template = template.mips.first()?.clone();
    let mut tex = template.clone();
    tex.path = path;
    tex.format = format;
    tex.cache_name = cache_name;
    tex.serialized_mip_count = serialized_mip_count;
    tex.mips.clear();
    tex.mips.reserve(mip_count);
    for _ in 0..mip_count {
        let index = usize::try_from(r.read_u32()?).ok()?;
        let flags = r.read_u32()?;
        let decoded_bytes = r.read_u32()?;
        let stored_bytes = r.read_u32()?;
        let offset = r.read_u32()?;
        let width = r.read_u32()?;
        let height = r.read_u32()?;
        let rgba_len = usize::try_from(r.read_u32()?).ok()?;
        if rgba_len > FT_DISK_CACHE_MAX_RGBA_BYTES {
            return None;
        }
        let rgba = r.take(rgba_len)?.to_vec();
        let mut mip = mip_template.clone();
        mip.index = index;
        mip.flags = flags;
        mip.decoded_bytes = decoded_bytes;
        mip.stored_bytes = stored_bytes;
        mip.offset = offset;
        mip.width = width;
        mip.height = height;
        mip.rgba = rgba;
        tex.mips.push(mip);
    }
    Some(tex)
}

pub(super) fn encode_ft_scene_disk_cache(
    manifest: &FtSceneDiskManifest,
    state: &FastTravelStationsState,
) -> Option<Vec<u8>> {
    if manifest.sources.len() > FT_DISK_CACHE_MAX_SOURCES
        || state.stations.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.level_travel_arrivals.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.player_starts.len() > FT_DISK_CACHE_MAX_STATIONS
        || state.textures.len() > FT_DISK_CACHE_MAX_TEXTURES
    {
        return None;
    }

    let mut body = FtBinWriter::new();
    body.write_str(&manifest.scene_map)?;
    body.write_u64(manifest.level_order_hash);
    body.write_u64(manifest.player_starts_hash);
    body.write_u32(u32::try_from(manifest.sources.len()).ok()?);
    for src in &manifest.sources {
        body.write_str(&src.path)?;
        body.write_u64(src.file_len);
        body.write_i128(src.modified_nanos);
    }

    body.write_opt_str(state.map_name.as_deref())?;

    body.write_u32(u32::try_from(state.stations.len()).ok()?);
    for st in &state.stations {
        write_placed_station(&mut body, st)?;
    }
    body.write_u32(u32::try_from(state.level_travel_arrivals.len()).ok()?);
    for st in &state.level_travel_arrivals {
        write_placed_station(&mut body, st)?;
    }

    body.write_u32(u32::try_from(state.player_starts.len()).ok()?);
    for ps in &state.player_starts {
        body.write_str(&ps.level)?;
        body.write_str(&ps.path)?;
        body.write_opt_str(ps.tag.as_deref())?;
        body.write_vec3_f32(ps.location);
        body.write_rotator(ps.rotation);
        body.write_f32(ps.yaw_deg);
    }

    body.write_u32(u32::try_from(state.station_tags.len()).ok()?);
    for (path, tags) in &state.station_tags {
        body.write_str(path)?;
        body.write_u32(u32::try_from(tags.len()).ok()?);
        for t in tags {
            body.write_str(t)?;
        }
    }
    body.write_u32(u32::try_from(state.station_display_names.len()).ok()?);
    for (path, name) in &state.station_display_names {
        body.write_str(path)?;
        body.write_str(name)?;
    }

    write_opt_mesh_data(&mut body, state.mesh.as_ref())?;
    write_opt_mesh_data(&mut body, state.checkpoint_mesh.as_ref())?;

    for p in state.anchors.projectors {
        body.write_vec3_f32(p);
    }
    body.write_vec3_f32(state.anchors.data_orb);
    body.write_vec3_f32(state.anchors.antenna_tip);
    body.write_vec3_f32(state.anchors.eye_lens);
    body.write_vec3_f32(state.anchors.console_pad);
    body.write_vec3_f32(state.anchors.holo_banner);
    body.write_vec3_f32(state.anchors.front_dir);

    body.write_u32(u32::try_from(state.section_slots.len()).ok()?);
    for &slot in &state.section_slots {
        body.write_u32(u32::try_from(slot).ok()?);
    }
    body.write_u32(u32::try_from(state.material_paths.len()).ok()?);
    for mp in &state.material_paths {
        body.write_str(mp)?;
    }
    body.write_u32(u32::try_from(state.bone_count).ok()?);

    body.write_u32(u32::try_from(state.textures.len()).ok()?);
    for (key, tex) in &state.textures {
        body.write_str(key)?;
        write_texture_asset(&mut body, tex)?;
    }
    body.write_opt_str(state.fast_travel_texture_key.as_deref())?;
    body.write_opt_str(state.checkpoint_texture_key.as_deref())?;
    body.write_bool(state.has_distinct_checkpoint_material);
    body.write_u32(u32::try_from(state.respawn_exit_cursor).ok()?);
    if state.hidden_station_paths.len() > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    body.write_u32(u32::try_from(state.hidden_station_paths.len()).ok()?);
    for hidden_path in &state.hidden_station_paths {
        body.write_str(hidden_path)?;
    }

    let total_len = FT_DISK_CACHE_HEADER_LEN.checked_add(body.buf.len())?;
    if total_len as u64 > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let checksum = ft_fnv1a_64(&body.buf);
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(FT_SCENE_DISK_CACHE_MAGIC);
    out.extend_from_slice(&FT_DISK_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&body.buf);
    Some(out)
}

pub(super) fn decode_ft_scene_disk_cache(
    raw: &[u8],
    expected: &FtSceneDiskManifest,
) -> Option<FastTravelStationsState> {
    if raw.len() < FT_DISK_CACHE_HEADER_LEN || raw.len() as u64 > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    if &raw[0..8] != FT_SCENE_DISK_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw[8..12].try_into().ok()?);
    if version != FT_DISK_CACHE_VERSION {
        return None;
    }
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    let body = &raw[FT_DISK_CACHE_HEADER_LEN..];
    if ft_fnv1a_64(body) != stored_checksum {
        return None;
    }

    let mut r = FtBinReader::new(body);
    if r.read_str()? != expected.scene_map
        || r.read_u64()? != expected.level_order_hash
        || r.read_u64()? != expected.player_starts_hash
    {
        return None;
    }
    let src_count = usize::try_from(r.read_u32()?).ok()?;
    if src_count != expected.sources.len() || src_count > FT_DISK_CACHE_MAX_SOURCES {
        return None;
    }
    for exp in &expected.sources {
        let p = r.read_str()?;
        let len = r.read_u64()?;
        let mtime = r.read_i128()?;
        if p != exp.path || len != exp.file_len || mtime != exp.modified_nanos {
            return None;
        }
    }

    let map_name = r.read_opt_str()?;

    let st_count = usize::try_from(r.read_u32()?).ok()?;
    if st_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < st_count.saturating_mul(160) {
        return None;
    }
    let mut stations = Vec::with_capacity(st_count);
    for _ in 0..st_count {
        stations.push(read_placed_station(&mut r)?);
    }

    let arr_count = usize::try_from(r.read_u32()?).ok()?;
    if arr_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < arr_count.saturating_mul(160) {
        return None;
    }
    let mut level_travel_arrivals = Vec::with_capacity(arr_count);
    for _ in 0..arr_count {
        level_travel_arrivals.push(read_placed_station(&mut r)?);
    }

    let ps_count = usize::try_from(r.read_u32()?).ok()?;
    if ps_count > FT_DISK_CACHE_MAX_STATIONS || r.remaining() < ps_count.saturating_mul(36) {
        return None;
    }
    let mut player_starts = Vec::with_capacity(ps_count);
    for _ in 0..ps_count {
        player_starts.push(PlacedPlayerStart {
            level: r.read_str()?,
            path: r.read_str()?,
            tag: r.read_opt_str()?,
            location: r.read_vec3_f32()?,
            rotation: r.read_rotator()?,
            yaw_deg: r.read_f32()?,
        });
    }

    let tag_map_count = usize::try_from(r.read_u32()?).ok()?;
    if tag_map_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut station_tags: DetMap<String, Vec<String>> = DetMap::new();
    for _ in 0..tag_map_count {
        let path = r.read_str()?;
        let t_count = usize::try_from(r.read_u32()?).ok()?;
        if t_count > 256 {
            return None;
        }
        let mut tags = Vec::with_capacity(t_count);
        for _ in 0..t_count {
            tags.push(r.read_str()?);
        }
        station_tags.insert(path, tags);
    }

    let disp_count = usize::try_from(r.read_u32()?).ok()?;
    if disp_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut station_display_names: DetMap<String, String> = DetMap::new();
    for _ in 0..disp_count {
        let path = r.read_str()?;
        let name = r.read_str()?;
        station_display_names.insert(path, name);
    }

    let mesh = read_opt_mesh_data(&mut r)?;
    let checkpoint_mesh = read_opt_mesh_data(&mut r)?;

    let anchors = StationVisualAnchors {
        projectors: [
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
            r.read_vec3_f32()?,
        ],
        data_orb: r.read_vec3_f32()?,
        antenna_tip: r.read_vec3_f32()?,
        eye_lens: r.read_vec3_f32()?,
        console_pad: r.read_vec3_f32()?,
        holo_banner: r.read_vec3_f32()?,
        front_dir: r.read_vec3_f32()?,
    };

    let slot_count = usize::try_from(r.read_u32()?).ok()?;
    if slot_count > FT_DISK_CACHE_MAX_SECTIONS || r.remaining() < slot_count.saturating_mul(4) {
        return None;
    }
    let mut section_slots = Vec::with_capacity(slot_count);
    for _ in 0..slot_count {
        section_slots.push(usize::try_from(r.read_u32()?).ok()?);
    }

    let mat_count = usize::try_from(r.read_u32()?).ok()?;
    if mat_count > FT_DISK_CACHE_MAX_SECTIONS {
        return None;
    }
    let mut material_paths = Vec::with_capacity(mat_count);
    for _ in 0..mat_count {
        material_paths.push(r.read_str()?);
    }
    let bone_count = usize::try_from(r.read_u32()?).ok()?;

    let tex_count = usize::try_from(r.read_u32()?).ok()?;
    if tex_count > FT_DISK_CACHE_MAX_TEXTURES {
        return None;
    }
    let mut textures: DetMap<String, TextureAsset> = DetMap::new();
    for _ in 0..tex_count {
        let key = r.read_str()?;
        let tex = read_texture_asset(&mut r)?;
        textures.insert(key, tex);
    }

    let fast_travel_texture_key = r.read_opt_str()?;
    let checkpoint_texture_key = r.read_opt_str()?;
    let has_distinct_checkpoint_material = r.read_bool()?;
    let respawn_exit_cursor = usize::try_from(r.read_u32()?).ok()?;
    let hidden_count = usize::try_from(r.read_u32()?).ok()?;
    if hidden_count > FT_DISK_CACHE_MAX_STATIONS {
        return None;
    }
    let mut hidden_station_paths: DetSet<String> = DetSet::new();
    for _ in 0..hidden_count {
        hidden_station_paths.insert(r.read_str()?);
    }

    if r.remaining() != 0 {
        return None;
    }
    Some(FastTravelStationsState {
        map_name,
        stations,
        level_travel_arrivals,
        player_starts,
        station_tags,
        station_display_names,
        discovered_station_keys: DetSet::new(),
        hidden_station_paths,
        mesh,
        checkpoint_mesh,
        anchors,
        section_slots,
        material_paths,
        bone_count,
        textures,
        fast_travel_texture_key,
        checkpoint_texture_key,
        has_distinct_checkpoint_material,
        respawn_exit_cursor,
    })
}

pub(super) fn load_ft_scene_disk_cache(
    cache_dir: &Path,
    manifest: &FtSceneDiskManifest,
) -> Option<FastTravelStationsState> {
    let path = ft_scene_disk_cache_path(cache_dir, manifest);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > FT_SCENE_DISK_CACHE_MAX_BYTES {
        return None;
    }
    let raw = fs::read(&path).ok()?;
    let state = decode_ft_scene_disk_cache(&raw, manifest)?;
    #[cfg(test)]
    FT_SCENE_DISK_CACHE_HITS.fetch_add(1, AtomicOrdering::Relaxed);
    Some(state)
}

pub(super) fn save_ft_scene_disk_cache(
    cache_dir: &Path,
    manifest: &FtSceneDiskManifest,
    state: &FastTravelStationsState,
) {
    if let Some(bytes) = encode_ft_scene_disk_cache(manifest, state) {
        let path = ft_scene_disk_cache_path(cache_dir, manifest);
        ft_write_atomic_cache_file(&path, &bytes);
    }
}

/// Validates and plans a Fast Travel transition from `current_map` to `(location_id, outpost_name)`
/// against `cooked_dir` (**UNVERIFIED** host stand-in).
///
/// - Rejects empty strings and path-traversal / unsafe characters (`..`, `/`, `\`, NUL, `:`).
/// - Returns `Ok(MapTransitionRequest { is_same_map: true, .. })` when the destination resolves to
///   `current_map` (preserving existing in-Sanctuary fast-travel warp).
/// - Returns `Ok(MapTransitionRequest { is_same_map: false, .. })` when `<target_map_name>.upk`
///   exists inside `cooked_dir`, and `Err(...)` if the target map package is not installed.
pub fn plan_fast_travel_transition(
    current_map: &str,
    location_id: &str,
    outpost_name: &str,
    cooked_dir: &Path,
) -> Result<MapTransitionRequest, String> {
    let current_trimmed = current_map.trim();
    if current_trimmed.is_empty() {
        return Err("current map name is empty".to_string());
    }
    if has_unsafe_path_chars(current_trimmed)
        || has_unsafe_path_chars(location_id)
        || has_unsafe_path_chars(outpost_name)
    {
        return Err("fast travel path contains forbidden traversal or separator characters".to_string());
    }
    if location_id.trim().is_empty() && outpost_name.trim().is_empty() {
        return Err("fast travel destination is empty".to_string());
    }

    let current_token = extract_safe_leaf_token(current_trimmed)
        .ok_or_else(|| format!("invalid current map identifier '{current_trimmed}'"))?;
    let (current_canonical, _) =
        resolve_tokens_to_map_package(current_token, None, Some(cooked_dir))
            .ok_or_else(|| format!("cannot resolve current map '{current_trimmed}'"))?;

    let dest = resolve_travel_map_package(location_id, outpost_name, Some(cooked_dir)).ok_or_else(
        || {
            format!(
                "cannot resolve fast travel destination (location_id='{location_id}', outpost_name='{outpost_name}')"
            )
        },
    )?;

    if !is_safe_package_stem(&dest.map_package_name) {
        return Err(format!(
            "resolved map package name '{}' failed path safety check",
            dest.map_package_name
        ));
    }

    let is_same_map = dest.map_package_name.eq_ignore_ascii_case(&current_canonical);
    if is_same_map {
        let target_upk_path = dest
            .upk_path
            .unwrap_or_else(|| cooked_dir.join(format!("{}.upk", dest.map_package_name)));
        return Ok(MapTransitionRequest {
            target_map_name: dest.map_package_name,
            target_station_id: dest.station_id,
            target_display_name: dest.display_name,
            target_upk_path,
            is_same_map: true,
        });
    }

    let Some(target_upk_path) = dest.upk_path.filter(|p| p.is_file() && p.parent() == Some(cooked_dir))
    else {
        return Err(format!(
            "target map package '{}.upk' is not installed in '{}'",
            dest.map_package_name,
            cooked_dir.display()
        ));
    };

    Ok(MapTransitionRequest {
        target_map_name: dest.map_package_name,
        target_station_id: dest.station_id,
        target_display_name: dest.display_name,
        target_upk_path,
        is_same_map: false,
    })
}

pub(super) fn is_fast_travel_def_class(cls: &str) -> bool {
    cls == FAST_TRAVEL_STATION_DEF_CLASS
        || cls == "FastTravelStationDefinition"
        || cls.ends_with(".FastTravelStationDefinition")
}

pub(super) fn read_travel_def_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [PropertyPrefix::Ordinary.bytes(), 0usize] {
        if let Ok(walked) = props::read_tagged(pkg, export_idx, prefix, &NoArrayTypes)
            && !walked.entries.is_empty()
        {
            return Some(walked.entries);
        }
    }
    None
}

pub(super) fn find_text_prop<'a>(entries: &'a [PropEntry], name: &str) -> Option<&'a str> {
    let entry = entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))?;
    match &entry.value {
        PropValue::Str(s) | PropValue::Name(s) => Some(s.as_str()),
        _ => None,
    }
}

pub(super) fn find_bool_prop(entries: &[PropEntry], name: &str) -> Option<bool> {
    let entry = entries
        .iter()
        .find(|e| e.index == 0 && e.name.eq_ignore_ascii_case(name))?;
    match entry.value {
        PropValue::Bool(b) => Some(b),
        _ => None,
    }
}

/// Returns true if `raw` contains any path traversal (`..`), separator (`/`, `\`), NUL, or drive
/// delimiter (`:`). Pure byte/char check: panic-free on arbitrary UTF-8.
pub(super) fn has_unsafe_path_chars(raw: &str) -> bool {
    raw.contains("..")
        || raw
            .chars()
            .any(|ch| matches!(ch, '/' | '\\' | '\0' | ':'))
}

/// Strips an ASCII `suffix` from `s` case-insensitively without slicing inside multi-byte UTF-8.
pub(super) fn strip_ascii_suffix_ignore_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    debug_assert!(suffix.is_ascii());
    let sb = s.as_bytes();
    let suf = suffix.as_bytes();
    if sb.len() >= suf.len() && sb[sb.len() - suf.len()..].eq_ignore_ascii_case(suf) {
        s.get(..sb.len() - suf.len())
    } else {
        None
    }
}

/// Returns true when `stem` is a safe single filename stem (`[A-Za-z0-9_-]+`).
pub(super) fn is_safe_package_stem(stem: &str) -> bool {
    !stem.is_empty()
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Extracts a safe leaf identifier from a UE3 object path or package name (stripping optional
/// `.upk` suffix first so `"Sanctuary_P.upk"` keeps `"Sanctuary_P"` intact).
pub(super) fn extract_safe_leaf_token(raw: &str) -> Option<&str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
        return None;
    }
    let without_upk = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    if without_upk.is_empty() {
        return None;
    }
    let mut leaf = without_upk;
    if without_upk.contains('.') {
        for seg in without_upk.split('.') {
            if !is_safe_package_stem(seg) {
                return None;
            }
            leaf = seg;
        }
    }
    is_safe_package_stem(leaf).then_some(leaf)
}

pub(super) fn lookup_known_station_map(token: &str) -> Option<&'static str> {
    for &(station, map_pkg) in KNOWN_STATION_TO_MAP {
        if token.eq_ignore_ascii_case(station) || token.eq_ignore_ascii_case(map_pkg) {
            return Some(map_pkg);
        }
    }
    None
}

pub(super) fn lookup_known_map_package(stem: &str) -> Option<&'static str> {
    for &(_, map_pkg) in KNOWN_STATION_TO_MAP {
        if stem.eq_ignore_ascii_case(map_pkg) {
            return Some(map_pkg);
        }
    }
    None
}

pub(super) fn normalize_map_stem_casing(stem: &str) -> String {
    if let Some(known) = lookup_known_map_package(stem) {
        return known.to_string();
    }
    if let Some(prefix) = strip_ascii_suffix_ignore_case(stem, "_P")
        && !prefix.is_empty()
    {
        return format!("{prefix}_P");
    }
    stem.to_string()
}

pub(super) fn resolve_tokens_to_map_package(
    primary_token: &str,
    secondary_token: Option<&str>,
    cooked_dir: Option<&Path>,
) -> Option<(String, Option<PathBuf>)> {
    if !is_safe_package_stem(primary_token) {
        return None;
    }

    let explicit_p = strip_ascii_suffix_ignore_case(primary_token, "_P")
        .is_some_and(|prefix| !prefix.is_empty());

    // Build an ordered list of candidate map package stems (without `.upk`).
    let mut candidates: Vec<String> = Vec::with_capacity(4);
    let mut push_unique = |cand: String| {
        if is_safe_package_stem(&cand)
            && !candidates
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(&cand))
        {
            candidates.push(cand);
        }
    };

    if explicit_p {
        // Explicit `_P` package name (e.g. `"Sanctuary_P"`, `"sanctuary_p.upk"`, `"IceEast_P"`).
        push_unique(normalize_map_stem_casing(primary_token));
    } else {
        // Check direct `<token>_P` on disk first when `cooked_dir` is provided, so synthetic or
        // custom `<Token>_P.upk` fixtures work immediately; otherwise prefer known BL2 aliases.
        if cooked_dir.is_some() {
            push_unique(format!("{primary_token}_P"));
        }
        if let Some(known) = lookup_known_station_map(primary_token) {
            push_unique(known.to_string());
        }
        if let Some(sec) = secondary_token
            && is_safe_package_stem(sec)
        {
            if let Some(known) = lookup_known_station_map(sec) {
                push_unique(known.to_string());
            } else if strip_ascii_suffix_ignore_case(sec, "_P")
                .is_some_and(|prefix| !prefix.is_empty())
            {
                push_unique(normalize_map_stem_casing(sec));
            }
        }
        push_unique(format!("{primary_token}_P"));
    }

    let default_stem = candidates.first()?.clone();

    if let Some(dir) = cooked_dir {
        for cand in &candidates {
            if let Some((disk_stem, disk_path)) = find_installed_upk_in_dir(dir, cand) {
                return Some((disk_stem, Some(disk_path)));
            }
        }
        // Not installed on disk: prefer the known BL2 alias when one exists (e.g.
        // `"ThreeHornsDivide"` -> `"Ice_P"` instead of `"ThreeHornsDivide_P"`).
        if !explicit_p {
            if let Some(known) = lookup_known_station_map(primary_token) {
                return Some((known.to_string(), None));
            }
            if let Some(sec) = secondary_token
                && let Some(known) = lookup_known_station_map(sec)
            {
                return Some((known.to_string(), None));
            }
        }
    }

    Some((default_stem, None))
}

pub(super) fn find_installed_upk_in_dir(cooked_dir: &Path, map_stem: &str) -> Option<(String, PathBuf)> {
    if !is_safe_package_stem(map_stem) {
        return None;
    }
    // Check directory entries deterministically so case-insensitive matching works on both
    // case-sensitive and case-insensitive filesystems and recovers the exact on-disk casing.
    if let Ok(entries) = std::fs::read_dir(cooked_dir) {
        let mut matched: Option<(String, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(stem) = strip_ascii_suffix_ignore_case(file_name, ".upk") else {
                continue;
            };
            if stem.eq_ignore_ascii_case(map_stem) && path.is_file() {
                let candidate = (stem.to_string(), path);
                if matched
                    .as_ref()
                    .is_none_or(|(prev, _)| candidate.0 < *prev)
                {
                    matched = Some(candidate);
                }
            }
        }
        if matched.is_some() {
            return matched;
        }
    }

    let direct = cooked_dir.join(format!("{map_stem}.upk"));
    direct
        .is_file()
        .then(|| (map_stem.to_string(), direct))
}

pub(super) fn scan_cooked_upk_index(cooked_dir: &Path) -> DetMap<String, (String, PathBuf)> {
    let mut index: DetMap<String, (String, PathBuf)> = DetMap::new();
    let Ok(entries) = std::fs::read_dir(cooked_dir) else {
        return index;
    };
    let mut files: Vec<(String, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let file_name_os = entry.file_name();
        let Some(file_name) = file_name_os.to_str() else {
            continue;
        };
        let Some(stem) = strip_ascii_suffix_ignore_case(file_name, ".upk") else {
            continue;
        };
        if !is_safe_package_stem(stem) {
            continue;
        }
        let path = entry.path();
        let is_file = match entry.file_type() {
            Ok(ft) if ft.is_file() => true,
            Ok(ft) if ft.is_symlink() => path.is_file(),
            Ok(_) => false,
            Err(_) => path.is_file(),
        };
        if !is_file {
            continue;
        }
        files.push((stem.to_string(), path));
    }
    files.sort_by(|a, b| a.0.cmp(&b.0));
    for (stem, path) in files {
        index
            .entry(stem.to_ascii_lowercase())
            .or_insert((stem, path));
    }
    index
}

pub(super) fn lookup_upk_in_index(
    raw_level: &str,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> Option<(String, PathBuf)> {
    let stem = strip_ascii_suffix_ignore_case(raw_level.trim(), ".upk").unwrap_or(raw_level.trim());
    if !is_safe_package_stem(stem) {
        return None;
    }
    if let Some(found) = upk_index.get(&stem.to_ascii_lowercase()) {
        return Some(found.clone());
    }
    let with_p = if strip_ascii_suffix_ignore_case(stem, "_P").is_some() {
        stem.to_ascii_lowercase()
    } else {
        format!("{}_p", stem.to_ascii_lowercase())
    };
    upk_index.get(&with_p).cloned()
}

pub(super) fn canonicalize_current_map(
    current_map: &str,
    upk_index: &DetMap<String, (String, PathBuf)>,
) -> Option<String> {
    let token = extract_safe_leaf_token(current_map)?;
    if let Some((disk_stem, _)) = lookup_upk_in_index(token, upk_index) {
        return Some(disk_stem);
    }
    if let Some(known) = lookup_known_station_map(token) {
        if let Some((disk_stem, _)) = lookup_upk_in_index(known, upk_index) {
            return Some(disk_stem);
        }
        return Some(known.to_string());
    }
    if strip_ascii_suffix_ignore_case(token, "_P").is_some() {
        Some(normalize_map_stem_casing(token))
    } else {
        Some(format!("{token}_P"))
    }
}

// ------------------------------------------------------------------------------------------------ draw-slot & math helpers

pub(super) fn texture_candidate(path: Option<&str>) -> Vec<DiffuseCandidate> {
    match path {
        Some(p) => vec![DiffuseCandidate {
            path: p.to_string(),
            priority: 100,
            stub: false,
        }],
        None => Vec::new(),
    }
}

pub(super) fn translucent_holo_slot(
    mat_path: &str,
    tex_path: Option<&str>,
    tint: [f32; 3],
    emissive: [f32; 3],
) -> MaterialSlot {
    let candidates = texture_candidate(tex_path);
    MaterialSlot {
        path: mat_path.to_string(),
        diffuse: candidates.clone(),
        constant: candidates.is_empty().then_some(tint),
        blend: Blend::Translucent,
        unlit: true,
        clip: DEFAULT_CLIP,
        sky: None,
        normal_candidates: Vec::new(),
        emissive_candidates: candidates,
        specular_candidates: Vec::new(),
        diffuse_tint: tint,
        emissive_color: emissive,
        specular_color: [0.0; 3],
        specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        snow_overlay: [0.0; 4],
        extra: None,
    }
}

pub(super) fn build_local_bounds_corners(
    mesh_positions: Option<&[[f32; 3]]>,
    extra: Option<Aabb>,
) -> Vec<[f32; 3]> {
    let mut aabb = mesh_positions
        .and_then(Aabb::from_points)
        .unwrap_or(Aabb {
            min: FALLBACK_LOCAL_MIN,
            max: FALLBACK_LOCAL_MAX,
        });
    if let Some(h) = extra {
        for axis in 0..3 {
            aabb.min[axis] = aabb.min[axis].min(h.min[axis]);
            aabb.max[axis] = aabb.max[axis].max(h.max[axis]);
        }
    }
    aabb_corners(aabb.min, aabb.max).to_vec()
}

pub(super) fn initial_respawn_cursor(stations: &[PlacedTravelStation]) -> usize {
    let primary = stations
        .iter()
        .find(|s| s.kind == TravelStationKind::FastTravel && !s.exit_points.is_empty())
        .or_else(|| {
            stations
                .iter()
                .find(|s| s.can_resurrect && !s.exit_points.is_empty())
        });
    match primary {
        Some(s) if s.exit_points.len() > 1 => 1,
        _ => 0,
    }
}

/// Converts a UE3 rotator yaw into degrees (`yaw * 360 / 65536`).
pub fn rotator_yaw_deg(rot: Rotator) -> f32 {
    (f64::from(rot.yaw) * (360.0 / 65536.0)) as f32
}

pub(super) fn transform_point_f32(affine: &Affine, pt: [f32; 3]) -> [f32; 3] {
    let p = affine.point([f64::from(pt[0]), f64::from(pt[1]), f64::from(pt[2])]);
    [p[0] as f32, p[1] as f32, p[2] as f32]
}

pub(super) fn aabb_corners(min: [f32; 3], max: [f32; 3]) -> [[f32; 3]; 8] {
    [
        [min[0], min[1], min[2]],
        [max[0], min[1], min[2]],
        [min[0], max[1], min[2]],
        [max[0], max[1], min[2]],
        [min[0], min[1], max[2]],
        [max[0], min[1], max[2]],
        [min[0], max[1], max[2]],
        [max[0], max[1], max[2]],
    ]
}

pub(super) fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let inv = 1.0 - t;
    [
        a[0] * inv + b[0] * t,
        a[1] * inv + b[1] * t,
        a[2] * inv + b[2] * t,
    ]
}

pub(super) fn srgb_u8_to_linear(v: u8) -> f32 {
    pow_f32(f32::from(v) / 255.0, 2.2)
}

pub(super) fn linear_to_srgb_u8(v: f32) -> u8 {
    let s = pow_f32(v.clamp(0.0, 1.0), 1.0 / 2.2);
    f64_to_u8(f64::from(s))
}

pub(super) fn f64_to_u8(v: f64) -> u8 {
    let q = trunc_i32_f64(v.clamp(0.0, 1.0) * 255.0 + 0.5);
    q.clamp(0, 255) as u8
}

pub(super) fn best_mip(tex: &TextureAsset) -> Option<&TextureMip> {
    tex.mips
        .iter()
        .filter(|m| {
            m.width > 0
                && m.height > 0
                && (m.width as usize)
                    .checked_mul(m.height as usize)
                    .and_then(|px| px.checked_mul(4))
                    == Some(m.rgba.len())
        })
        .max_by_key(|m| u64::from(m.width) * u64::from(m.height))
}

// ------------------------------------------------------------------------------------------------ physical level travel portals (lane STORY-B3; UNVERIFIED host stand-in)

/// Clean-room host story flag unlocked once Knuckle Dragger is defeated and Claptrap's eye is
/// recovered in Windshear Waste (`Glacial_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED: &str = "story_knuckle_dragger_defeated";
/// Clean-room host story flag unlocked once Captain Flynt is defeated at Claptrap's Ship dock in
/// Southern Shelf (`SouthernShelf_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_CAPTAIN_FLYNT_DEFEATED: &str = "story_captain_flynt_defeated";
/// Clean-room host story flag unlocked once the Sanctuary Power Core is installed at the Three
/// Horns Divide gate (`Ice_P`; **UNVERIFIED** host stand-in).
pub const STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED: &str = "story_sanctuary_power_core_installed";

/// Default trigger radius (uu) for physical zone-transition gateways (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU: f32 = 280.0;
/// Default post-arrival debounce cooldown (seconds) preventing immediate bounce-back upon zone
/// entry (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS: f32 = 2.0;
/// Default post-trigger cooldown (seconds) preventing duplicate travel requests across consecutive
/// frames (**UNVERIFIED** host calibration).
pub const DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS: f32 = 1.5;

/// Exit hysteresis factor for walk-in portal arrival latches (`UNVERIFIED` host calibration).
pub(super) const WALKIN_EXIT_HYSTERESIS_FACTOR: f64 = 1.15;

/// Maximum accepted radius (uu) for a single level travel trigger (**UNVERIFIED** safety cap).
pub(super) const MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU: f32 = 10_000.0;

/// One physical zone-to-zone travel gateway (e.g. a glowing blue `LevelTravelStation` doorway,
/// gate, or ship dock between adjacent Borderlands 2 maps).
///
/// **Status: UNVERIFIED** in the running game (lane STORY-B3, AI-assisted (Antigravity / Gemini 4
/// Neon)). When extracted from a cooked `.upk` package via
/// [`extract_level_travel_portals_from_package`], `position` and `source_export_path` come from
/// the package; built-in entries from [`early_game_level_portals_for_map`] use clean-room
/// `UNVERIFIED` stand-in coordinates only (never game-derived coordinates per `AGENTS.md` rule 1).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct LevelTravelPortal {
    /// Deterministic unique portal identifier within a map (e.g. `"glacial_to_southern_shelf"`).
    pub id: String,
    /// Human-readable portal action label (e.g. `"Travel to Southern Shelf"`).
    pub label: String,
    /// Canonical source map package stem without `.upk` (e.g. `"Glacial_P"`).
    pub source_map: String,
    /// Canonical destination map package stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub destination_map: String,
    /// Logical arrival spawn tag on the destination map (e.g. `"SouthernShelfFromGlacial"`).
    pub destination_spawn_tag: String,
    /// World-space portal trigger origin `[x, y, z]` in Unreal units.
    pub position: [f32; 3],
    /// Spherical trigger radius in Unreal units (`> 0.0`).
    pub trigger_radius_uu: f32,
    /// True when the player must press `[E]` inside range; false for walk-in proximity triggers.
    pub interact_required: bool,
    /// Optional story progression flag that must be present in `completed_story_flags` to unlock
    /// this gateway (e.g. `Some("story_knuckle_dragger_defeated")`).
    pub locked_by_story_flag: Option<String>,
    /// Optional human-readable lock reason shown when `locked_by_story_flag` is unmet
    /// (e.g. `Some("Defeat Knuckle Dragger")`).
    pub locked_hint: Option<String>,
    /// True when decoded from a cooked `ow_package::Package`; false for built-in stand-ins.
    pub from_cooked_package: bool,
    /// Full UE3 export path when decoded from a cooked package.
    pub source_export_path: Option<String>,
}

