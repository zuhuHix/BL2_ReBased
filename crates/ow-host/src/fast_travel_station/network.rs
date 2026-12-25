use super::*;

impl LevelTravelPortal {
    /// Constructs a clean-room synthetic or built-in [`LevelTravelPortal`].
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<String>,
        label: impl Into<String>,
        source_map: impl Into<String>,
        destination_map: impl Into<String>,
        destination_spawn_tag: impl Into<String>,
        position: [f32; 3],
        trigger_radius_uu: f32,
        interact_required: bool,
        locked_by_story_flag: Option<String>,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            source_map: source_map.into(),
            destination_map: destination_map.into(),
            destination_spawn_tag: destination_spawn_tag.into(),
            position,
            trigger_radius_uu,
            interact_required,
            locked_by_story_flag,
            locked_hint: None,
            from_cooked_package: false,
            source_export_path: None,
        }
    }

    /// Attaches an explicit human-readable lock hint (e.g. `"Defeat Knuckle Dragger"`).
    pub fn with_locked_hint(mut self, hint: impl Into<String>) -> Self {
        let trimmed = hint.into().trim().to_string();
        self.locked_hint = (!trimmed.is_empty()).then_some(trimmed);
        self
    }

    /// Returns the reciprocal arrival spawn tag for walking back from `destination_map` to
    /// `source_map` through the paired return portal (e.g. `"Glacial_P" -> "SouthernShelf_P"`
    /// yields `"GlacialFromSouthernShelf"`; `UNVERIFIED`; lane WD-9).
    pub fn return_arrival_tag(&self) -> String {
        return_portal_arrival_tag(&self.source_map, &self.destination_map)
    }

    /// Returns true when the portal has finite geometry, a positive bounded trigger radius, and
    /// safe non-empty identifiers.
    pub fn is_valid(&self) -> bool {
        !self.id.trim().is_empty()
            && !self.destination_map.trim().is_empty()
            && is_safe_package_stem(self.destination_map.trim())
            && self.position.iter().all(|c| c.is_finite())
            && self.trigger_radius_uu.is_finite()
            && self.trigger_radius_uu > 0.0
            && self.trigger_radius_uu <= MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU
    }

    /// Returns true when `completed_story_flags` satisfies this portal's optional story lock.
    pub fn is_unlocked<I, S>(&self, completed_story_flags: I) -> bool
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let Some(required) = self.locked_by_story_flag.as_deref().map(str::trim) else {
            return true;
        };
        if required.is_empty() {
            return true;
        }
        completed_story_flags
            .into_iter()
            .any(|flag| flag.as_ref().trim().eq_ignore_ascii_case(required))
    }

    fn is_unlocked_normalized(&self, normalized_flags: &DetSet<String>) -> bool {
        let Some(required) = self.locked_by_story_flag.as_deref().map(str::trim) else {
            return true;
        };
        if required.is_empty() {
            return true;
        }
        normalized_flags.contains(&required.to_ascii_lowercase())
    }

    /// Computes squared Euclidean distance in `f64` from `player_pos` to this portal's origin,
    /// returning `None` if either position contains NaN or infinity.
    pub fn distance_sq_to(&self, player_pos: [f32; 3]) -> Option<f64> {
        if !player_pos.iter().all(|c| c.is_finite()) || !self.position.iter().all(|c| c.is_finite())
        {
            return None;
        }
        let dx = f64::from(player_pos[0]) - f64::from(self.position[0]);
        let dy = f64::from(player_pos[1]) - f64::from(self.position[1]);
        let dz = f64::from(player_pos[2]) - f64::from(self.position[2]);
        let dist_sq = dx * dx + dy * dy + dz * dz;
        dist_sq.is_finite().then_some(dist_sq)
    }

    /// Computes Euclidean distance in Unreal units from `player_pos` to this portal's origin via
    /// `ow_core::num::sqrt_f64`, returning `None` for non-finite inputs.
    pub fn distance_to(&self, player_pos: [f32; 3]) -> Option<f32> {
        let d2 = self.distance_sq_to(player_pos)?;
        let d = sqrt_f64(d2) as f32;
        d.is_finite().then_some(d)
    }

    /// Formats the active HUD prompt when the player is within this portal's trigger radius
    /// (`UNVERIFIED` host wording):
    /// - Locked: `"LOCKED: <reason>"`
    /// - Unlocked & interact-required: `"[E] <label>"` (unless `label` already begins with `[E]`)
    /// - Unlocked & walk-in: `"<label>"`
    pub fn hud_prompt(&self, unlocked: bool) -> String {
        if !unlocked {
            let reason = self
                .locked_hint
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| {
                    self.locked_by_story_flag
                        .as_deref()
                        .map(humanize_story_flag)
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "Story Progression Required".to_string())
                });
            return format!("LOCKED: {reason}");
        }

        let label = self.label.trim();
        if self.interact_required {
            if label.len() >= 3 && label.as_bytes()[..3].eq_ignore_ascii_case(b"[e]") {
                label.to_string()
            } else if label.is_empty() {
                format!("[E] Travel to {}", map_display_name(&self.destination_map))
            } else {
                format!("[E] {label}")
            }
        } else if label.is_empty() {
            format!("Travel to {}", map_display_name(&self.destination_map))
        } else {
            label.to_string()
        }
    }
}

/// Emitted when the player activates an unlocked physical [`LevelTravelPortal`]
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelTravelRequest {
    /// Canonical destination persistent map stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub destination_map: String,
    /// Logical arrival spawn tag on the destination map (e.g. `"SouthernShelfFromGlacial"`).
    pub destination_spawn_tag: String,
    /// Triggered portal's unique identifier.
    pub portal_id: String,
    /// Triggered portal's human-readable label.
    pub portal_label: String,
}

impl LevelTravelRequest {
    /// Converts this physical portal request into a validated [`MapTransitionRequest`] against
    /// `cooked_dir` so `ow-host` can reuse its cross-map transition and warp-tunnel pipeline
    /// (**UNVERIFIED** host stand-in).
    pub fn to_map_transition_request(
        &self,
        current_map: &str,
        cooked_dir: &Path,
    ) -> Result<MapTransitionRequest, String> {
        let display = map_zone_profile_for(&self.destination_map).display_name;
        plan_fast_travel_transition(current_map, &self.destination_map, &display, cooked_dir)
    }

    /// Returns the canonical return arrival spawn tag for walking back from `destination_map` to
    /// `source_map` (`UNVERIFIED`; lane WD-9).
    pub fn return_arrival_tag(&self, source_map: &str) -> String {
        return_portal_arrival_tag(source_map, &self.destination_map)
    }

    /// Builds a portal [`ArrivalSpawnRequest`] carrying this request's exact destination map,
    /// arrival spawn tag, and `source_map` (`UNVERIFIED`; lane WD-9).
    pub fn to_arrival_spawn_request(
        &self,
        source_map: &str,
        fallback_spawn: ([f32; 3], f32),
    ) -> ArrivalSpawnRequest {
        let tag = {
            let trimmed = self.destination_spawn_tag.trim();
            if trimmed.is_empty() {
                canonical_portal_arrival_tag(source_map, &self.destination_map)
            } else {
                trimmed.to_string()
            }
        };
        ArrivalSpawnRequest::for_portal(source_map, &self.destination_map, Some(tag.as_str()), fallback_spawn)
    }
}

/// Per-frame proximity & activation evaluation returned by [`LevelTravelPortalSet::update`]
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelTravelTrigger {
    /// Active HUD prompt when inside a portal's trigger radius
    /// (e.g. `Some("[E] Travel to Southern Shelf")` or `Some("LOCKED: Defeat Knuckle Dragger")`).
    pub prompt: Option<String>,
    /// Emitted zone-transition request when an unlocked portal was activated and not debounced.
    pub request: Option<LevelTravelRequest>,
    /// Identifier of the closest portal currently inside trigger radius, if any.
    pub nearby_portal_id: Option<String>,
    /// True when the nearby portal is currently locked by an unmet story flag.
    pub locked: bool,
    /// True when activation is currently suppressed by arrival or trigger debounce.
    pub debounced: bool,
}

impl LevelTravelTrigger {
    /// Empty trigger result (no portal in range).
    pub const fn empty() -> Self {
        Self {
            prompt: None,
            request: None,
            nearby_portal_id: None,
            locked: false,
            debounced: false,
        }
    }

    /// True when this update emitted a [`LevelTravelRequest`].
    pub const fn has_request(&self) -> bool {
        self.request.is_some()
    }

    /// Splits this trigger result into `(active_hud_prompt, level_travel_request)`.
    pub fn into_pair(self) -> (Option<String>, Option<LevelTravelRequest>) {
        (self.prompt, self.request)
    }
}

/// Active set of physical [`LevelTravelPortal`] gateways for the current map, managing proximity
/// prompts, story-flag locks, NaN/Inf position guards, and post-arrival / post-trigger debounce
/// (**UNVERIFIED** host stand-in; lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone)]
pub struct LevelTravelPortalSet {
    portals: Vec<LevelTravelPortal>,
    cooldown_remaining_s: f32,
    trigger_cooldown_s: f32,
    arrival_suppressed_portals: DetSet<usize>,
}

impl Default for LevelTravelPortalSet {
    fn default() -> Self {
        Self::empty()
    }
}

impl LevelTravelPortalSet {
    /// Empty portal set with no gateways.
    pub fn empty() -> Self {
        Self {
            portals: Vec::new(),
            cooldown_remaining_s: 0.0,
            trigger_cooldown_s: DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS,
            arrival_suppressed_portals: DetSet::new(),
        }
    }

    /// Builds a deterministic portal set from caller-supplied portals, discarding invalid or
    /// non-finite entries and sorting deterministically by `id`.
    pub fn new(portals: Vec<LevelTravelPortal>) -> Self {
        let mut valid: Vec<LevelTravelPortal> =
            portals.into_iter().filter(LevelTravelPortal::is_valid).collect();
        valid.sort_by(|a, b| {
            a.id.to_ascii_lowercase()
                .cmp(&b.id.to_ascii_lowercase())
                .then_with(|| a.id.cmp(&b.id))
                .then_with(|| a.destination_map.cmp(&b.destination_map))
        });
        Self {
            portals: valid,
            cooldown_remaining_s: 0.0,
            trigger_cooldown_s: DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS,
            arrival_suppressed_portals: DetSet::new(),
        }
    }

    /// Builds a portal set from built-in early-game campaign portal stand-ins for `map_stem`
    /// (**UNVERIFIED** host stand-in coordinates).
    pub fn for_map_builtin(map_stem: &str) -> Self {
        Self::new(early_game_level_portals_for_map(map_stem))
    }

    /// Extracts cooked `LevelTravelStation` / `LevelTravelTrigger` actors from `pkg` when present,
    /// merging known early-game story-flag locks onto matching routes and falling back cleanly to
    /// [`early_game_level_portals_for_map`] when `pkg` is `None` or contains no usable portals
    /// (**UNVERIFIED** host stand-in).
    pub fn from_package_or_builtin(pkg: Option<&Package>, map_stem: &str) -> Self {
        let extracted = pkg
            .map(|p| extract_level_travel_portals_from_package(p, map_stem))
            .unwrap_or_default();
        if extracted.is_empty() {
            return Self::for_map_builtin(map_stem);
        }
        Self::new(merge_builtin_story_locks(extracted, map_stem))
    }

    /// Extracts cooked `LevelTravelStation` / `LevelTravelTrigger` actors across every loaded
    /// level in `scene`, falling back cleanly to [`early_game_level_portals_for_map`] if none are
    /// present (**UNVERIFIED** host stand-in).
    pub fn from_scene_or_builtin(scene: &Scene, defs: &DefStore, map_stem: &str) -> Self {
        let mut extracted = Vec::new();
        for level in &scene.levels {
            let pkg = defs.packages().get(level.package);
            extracted.extend(extract_level_travel_portals_from_package(pkg, map_stem));
        }
        if extracted.is_empty() {
            return Self::for_map_builtin(map_stem);
        }
        Self::new(merge_builtin_story_locks(extracted, map_stem))
    }

    /// Sets an initial post-arrival debounce cooldown (seconds), falling back cleanly to
    /// [`DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS`] on non-finite or negative input.
    pub fn with_arrival_debounce(mut self, seconds: f32) -> Self {
        self.cooldown_remaining_s =
            sanitize_nonneg_secs(seconds, DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS);
        self
    }

    /// Configures the cooldown applied after a portal triggers a [`LevelTravelRequest`].
    pub fn with_trigger_cooldown(mut self, seconds: f32) -> Self {
        self.trigger_cooldown_s = sanitize_nonneg_secs(seconds, DEFAULT_LEVEL_TRAVEL_TRIGGER_COOLDOWN_SECS);
        self
    }

    /// Records that the player just arrived at `spawn_pos` on this map: starts a time-based
    /// debounce cooldown AND latches any walk-in portal currently enclosing `spawn_pos` until the
    /// player exits its trigger volume (preventing accidental bounce-back on spawn).
    pub fn mark_arrived_at(&mut self, spawn_pos: [f32; 3], debounce_s: f32) {
        let safe_debounce = sanitize_nonneg_secs(debounce_s, DEFAULT_LEVEL_TRAVEL_ARRIVAL_DEBOUNCE_SECS);
        if safe_debounce > self.cooldown_remaining_s {
            self.cooldown_remaining_s = safe_debounce;
        }
        if !spawn_pos.iter().all(|c| c.is_finite()) {
            return;
        }
        for (idx, portal) in self.portals.iter().enumerate() {
            if !portal.interact_required
                && let Some(dist_sq) = portal.distance_sq_to(spawn_pos)
            {
                let r = f64::from(portal.trigger_radius_uu) * WALKIN_EXIT_HYSTERESIS_FACTOR;
                if dist_sq <= r * r {
                    self.arrival_suppressed_portals.insert(idx);
                }
            }
        }
    }

    /// Sets the debounce cooldown directly (non-finite or negative values clamp to `0.0`).
    pub fn set_cooldown(&mut self, seconds: f32) {
        self.cooldown_remaining_s = if seconds.is_finite() && seconds > 0.0 {
            seconds.min(60.0)
        } else {
            0.0
        };
    }

    /// Remaining debounce cooldown in seconds (`0.0` when clear).
    pub fn cooldown_remaining_s(&self) -> f32 {
        self.cooldown_remaining_s
    }

    /// Advances the debounce timer by `dt_s` seconds (NaN, infinity, and non-positive values are
    /// ignored safely).
    pub fn tick(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let next = self.cooldown_remaining_s - dt_s;
        self.cooldown_remaining_s = if next.is_finite() && next > 0.0 {
            next
        } else {
            0.0
        };
    }

    /// Read-only view of all active portals in deterministic order.
    pub fn portals(&self) -> &[LevelTravelPortal] {
        &self.portals
    }

    /// Looks up a portal by `id` (case-insensitive).
    pub fn find_portal(&self, id: &str) -> Option<&LevelTravelPortal> {
        let trimmed = id.trim();
        if trimmed.is_empty() {
            return None;
        }
        self.portals
            .iter()
            .find(|p| p.id.eq_ignore_ascii_case(trimmed))
    }

    /// Evaluates proximity to all portals for `player_pos`, returning the active HUD prompt
    /// (`Some("[E] Travel to Southern Shelf")` or `Some("LOCKED: Defeat Knuckle Dragger")`) and,
    /// when an unlocked portal is activated and debounce is clear, a [`LevelTravelRequest`].
    ///
    /// Non-finite (`NaN`/`Inf`) `player_pos` inputs return [`LevelTravelTrigger::empty`] cleanly
    /// without panicking or mutating debounce state.
    pub fn update<I, S>(
        &mut self,
        player_pos: [f32; 3],
        interact_pressed: bool,
        completed_story_flags: I,
    ) -> LevelTravelTrigger
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        if !player_pos.iter().all(|c| c.is_finite()) {
            return LevelTravelTrigger::empty();
        }

        // Release any walk-in arrival latch once the player steps clearly outside its trigger zone.
        if !self.arrival_suppressed_portals.is_empty() {
            let mut to_release = Vec::new();
            for (idx, portal) in self.portals.iter().enumerate() {
                if self.arrival_suppressed_portals.contains(&idx)
                    && let Some(dist_sq) = portal.distance_sq_to(player_pos)
                {
                    let release_r = f64::from(portal.trigger_radius_uu) * WALKIN_EXIT_HYSTERESIS_FACTOR;
                    if dist_sq > release_r * release_r {
                        to_release.push(idx);
                    }
                }
            }
            for idx in to_release {
                self.arrival_suppressed_portals.remove(&idx);
            }
        }

        // Pick the closest valid portal whose spherical trigger encloses `player_pos`.
        let mut best: Option<(usize, f64)> = None;
        for (idx, portal) in self.portals.iter().enumerate() {
            if !portal.is_valid() {
                continue;
            }
            let Some(dist_sq) = portal.distance_sq_to(player_pos) else {
                continue;
            };
            let radius = f64::from(portal.trigger_radius_uu);
            if dist_sq <= radius * radius {
                let replace = match best {
                    None => true,
                    Some((best_idx, best_d2)) => {
                        dist_sq < best_d2
                            || (dist_sq == best_d2 && portal.id < self.portals[best_idx].id)
                    }
                };
                if replace {
                    best = Some((idx, dist_sq));
                }
            }
        }

        let Some((portal_idx, _)) = best else {
            return LevelTravelTrigger::empty();
        };

        let normalized_flags: DetSet<String> = completed_story_flags
            .into_iter()
            .filter_map(|f| {
                let trimmed = f.as_ref().trim();
                (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
            })
            .collect();

        let portal = &self.portals[portal_idx];
        let unlocked = portal.is_unlocked_normalized(&normalized_flags);
        let prompt = Some(portal.hud_prompt(unlocked));
        let portal_id = portal.id.clone();

        if !unlocked {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: true,
                debounced: false,
            };
        }

        let timer_debounced = self.cooldown_remaining_s > 0.0;
        let walkin_suppressed =
            !portal.interact_required && self.arrival_suppressed_portals.contains(&portal_idx);
        if timer_debounced || walkin_suppressed {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: false,
                debounced: true,
            };
        }

        let activated = if portal.interact_required {
            interact_pressed
        } else {
            true
        };

        if !activated {
            return LevelTravelTrigger {
                prompt,
                request: None,
                nearby_portal_id: Some(portal_id),
                locked: false,
                debounced: false,
            };
        }

        let request = LevelTravelRequest {
            destination_map: portal.destination_map.clone(),
            destination_spawn_tag: portal.destination_spawn_tag.clone(),
            portal_id: portal.id.clone(),
            portal_label: portal.label.clone(),
        };
        let is_walkin = !portal.interact_required;
        self.cooldown_remaining_s = self.trigger_cooldown_s;
        if is_walkin {
            self.arrival_suppressed_portals.insert(portal_idx);
        }

        LevelTravelTrigger {
            prompt,
            request: Some(request),
            nearby_portal_id: Some(portal_id),
            locked: false,
            debounced: false,
        }
    }
}

/// Returns the built-in early-game campaign [`LevelTravelPortal`] stand-ins for `map_stem`
/// (**UNVERIFIED** stand-in coordinates until matched against cooked `LevelTravelStation` actors;
/// lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Covers the opening Borderlands 2 progression graph:
/// - `GlacialIntro_P` / `Glacial_P` (Windshear Waste) <-> `SouthernShelf_P` (Southern Shelf)
/// - `SouthernShelf_P` (Claptrap's Ship dock) -> `Ice_P` (Three Horns Divide)
/// - `Ice_P` (Three Horns Divide Sanctuary Gate) <-> `Sanctuary_P` (Sanctuary)
/// - `SouthernShelf_P` <-> `Frost_P` (Three Horns Valley, optional) and `Ice_P` <-> `Frost_P`
///
/// Per `AGENTS.md` rule 1, coordinates below are clean-room synthetic host stand-ins (never
/// game-derived coordinates).
pub fn early_game_level_portals_for_map(map_stem: &str) -> Vec<LevelTravelPortal> {
    let canonical = canonicalize_portal_map_stem(map_stem);
    match canonical.as_str() {
        "Glacial_P" => vec![
            LevelTravelPortal::new(
                "glacial_to_southern_shelf",
                "Travel to Southern Shelf",
                "Glacial_P",
                "SouthernShelf_P",
                "SouthernShelfFromGlacial",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [4600.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(STORY_FLAG_KNUCKLE_DRAGGER_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Knuckle Dragger"),
        ],
        "SouthernShelf_P" => vec![
            LevelTravelPortal::new(
                "southern_shelf_ship_to_ice",
                "Travel to Three Horns Divide",
                "SouthernShelf_P",
                "Ice_P",
                "IceFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [7000.0, 200.0, 120.0],
                320.0,
                true,
                Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
            LevelTravelPortal::new(
                "southern_shelf_to_frost",
                "Travel to Three Horns Valley",
                "SouthernShelf_P",
                "Frost_P",
                "FrostFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [5200.0, -1400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                Some(STORY_FLAG_CAPTAIN_FLYNT_DEFEATED.to_string()),
            )
            .with_locked_hint("Defeat Captain Flynt"),
            LevelTravelPortal::new(
                "southern_shelf_to_glacial",
                "Travel to Windshear Waste",
                "SouthernShelf_P",
                "Glacial_P",
                "GlacialFromSouthernShelf",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-600.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        "Ice_P" => vec![
            LevelTravelPortal::new(
                "ice_to_frost",
                "Travel to Three Horns Valley",
                "Ice_P",
                "Frost_P",
                "FrostFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [1400.0, -2400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
            LevelTravelPortal::new(
                "ice_to_sanctuary",
                "Travel to Sanctuary",
                "Ice_P",
                "Sanctuary_P",
                "SanctuaryFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [3600.0, 0.0, 120.0],
                300.0,
                true,
                Some(STORY_FLAG_SANCTUARY_POWER_CORE_INSTALLED.to_string()),
            )
            .with_locked_hint("Install Sanctuary Power Core"),
            LevelTravelPortal::new(
                "ice_to_southern_shelf",
                "Travel to Southern Shelf",
                "Ice_P",
                "SouthernShelf_P",
                "SouthernShelfFromIce",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-800.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        "Sanctuary_P" => vec![LevelTravelPortal::new(
            "sanctuary_to_ice",
            "Travel to Three Horns Divide",
            "Sanctuary_P",
            "Ice_P",
            "IceFromSanctuary",
            // UNVERIFIED clean-room stand-in coordinate (not game-derived).
            [0.0, -1800.0, 120.0],
            DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
            true,
            None,
        )],
        "Frost_P" => vec![
            LevelTravelPortal::new(
                "frost_to_ice",
                "Travel to Three Horns Divide",
                "Frost_P",
                "Ice_P",
                "IceFromFrost",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [2200.0, 0.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
            LevelTravelPortal::new(
                "frost_to_southern_shelf",
                "Travel to Southern Shelf",
                "Frost_P",
                "SouthernShelf_P",
                "SouthernShelfFromFrost",
                // UNVERIFIED clean-room stand-in coordinate (not game-derived).
                [-600.0, 400.0, 120.0],
                DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU,
                true,
                None,
            ),
        ],
        _ => Vec::new(),
    }
}

/// Extracts physical `LevelTravelStation` / `WillowLevelTravelStation` / `LevelTravelTrigger`
/// actors from a decoded [`Package`] in deterministic order (**UNVERIFIED** in the running game;
/// clean-room structural property read, lane STORY-B3, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Returns an empty vector cleanly if `pkg` contains no level-travel portal exports or if required
/// transform / destination properties are missing or unsafe.
pub fn extract_level_travel_portals_from_package(
    pkg: &Package,
    source_map: &str,
) -> Vec<LevelTravelPortal> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let canonical_source = canonicalize_portal_map_stem(source_map);
    let mut portals = Vec::new();

    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls) = pkg.path_of(entry.class) else {
            continue;
        };
        if !is_level_travel_actor_class(&cls) {
            continue;
        }
        let Ok(export_path) = pkg.path_of(idx) else {
            continue;
        };
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };

        // Optional linked `LevelTravelStationDefinition` / `TravelStationDefinition` export inside
        // the same package.
        let travel_def_ref = find_object_prop(&entries, "TravelDefinition")
            .filter(|r| *r != 0)
            .or_else(|| find_object_prop(&entries, "StationDefinition").filter(|r| *r != 0))
            .or_else(|| find_object_prop(&entries, "TravelStationDefinition").filter(|r| *r != 0))
            .unwrap_or(0);
        let travel_def_path = (travel_def_ref != 0)
            .then(|| pkg.path_of(travel_def_ref).ok())
            .flatten()
            .or_else(|| {
                find_text_prop(&entries, "TravelDefinition")
                    .or_else(|| find_text_prop(&entries, "StationDefinition"))
                    .or_else(|| find_text_prop(&entries, "TravelStationDefinition"))
                    .map(str::to_string)
            });
        let def_entries = (travel_def_ref > 0)
            .then(|| read_travel_def_props(pkg, travel_def_ref))
            .flatten();

        let dest_station_path = find_object_prop(&entries, "DestinationStation")
            .and_then(|r| (r != 0).then(|| pkg.path_of(r).ok()).flatten())
            .or_else(|| find_text_prop(&entries, "DestinationStation").map(str::to_string))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_object_prop(d, "DestinationStation")
                        .and_then(|r| (r != 0).then(|| pkg.path_of(r).ok()).flatten())
                        .or_else(|| find_text_prop(d, "DestinationStation").map(str::to_string))
                })
            });

        let raw_dest_level = find_text_prop(&entries, "DestinationMap")
            .or_else(|| find_text_prop(&entries, "DestinationLevel"))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_text_prop(d, "DestinationMap")
                        .or_else(|| find_text_prop(d, "DestinationLevel"))
                })
            })
            .or_else(|| {
                // Only use `StationLevelName` / `LevelName` on the actor itself if it differs from
                // the current source map (in UE3 `TravelDefinition.LevelName` names the station's
                // own host map rather than its destination).
                find_text_prop(&entries, "StationLevelName")
                    .or_else(|| find_text_prop(&entries, "LevelName"))
                    .filter(|lvl| !canonicalize_portal_map_stem(lvl).eq_ignore_ascii_case(&canonical_source))
            });

        let destination_map = infer_portal_destination_map(
            raw_dest_level,
            dest_station_path.as_deref(),
            travel_def_path.as_deref(),
            &entry.name,
            &canonical_source,
        );
        let Some(destination_map) = destination_map else {
            continue;
        };
        if !is_safe_package_stem(&destination_map)
            || destination_map.eq_ignore_ascii_case(&canonical_source)
        {
            continue;
        }

        let radius = find_f32_prop(&entries, "StationTouchRadius")
            .or_else(|| find_f32_prop(&entries, "TriggerRadius"))
            .or_else(|| find_f32_prop(&entries, "TouchRadius"))
            .filter(|r| r.is_finite() && *r > 0.0 && *r <= MAX_LEVEL_TRAVEL_TRIGGER_RADIUS_UU)
            .unwrap_or(DEFAULT_LEVEL_TRAVEL_TRIGGER_RADIUS_UU);

        let is_trigger_class = cls.to_ascii_lowercase().contains("trigger");
        let interact_required = find_bool_prop(&entries, "bInteractRequired")
            .or_else(|| find_bool_prop(&entries, "bRequireInteract"))
            .unwrap_or(!is_trigger_class);

        let locked_by_story_flag = find_text_prop(&entries, "LockedByStoryFlag")
            .or_else(|| find_text_prop(&entries, "RequiredStoryFlag"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let locked_hint = find_text_prop(&entries, "LockedHint")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let destination_spawn_tag = find_text_prop(&entries, "DestinationSpawnTag")
            .or_else(|| find_text_prop(&entries, "DestinationTag"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .or_else(|| {
                dest_station_path
                    .as_deref()
                    .and_then(extract_safe_leaf_token)
                    .map(str::to_string)
            })
            .or_else(|| {
                travel_def_path
                    .as_deref()
                    .and_then(extract_safe_leaf_token)
                    .map(str::to_string)
            })
            .unwrap_or_else(|| {
                let dest_base = strip_ascii_suffix_ignore_case(&destination_map, "_P")
                    .unwrap_or(&destination_map);
                let src_base = strip_ascii_suffix_ignore_case(&canonical_source, "_P")
                    .unwrap_or(&canonical_source);
                format!("{dest_base}From{src_base}")
            });

        let dest_display = map_zone_profile_for(&destination_map).display_name;
        let label = find_text_prop(&entries, "PortalLabel")
            .or_else(|| find_text_prop(&entries, "Label"))
            .or_else(|| find_text_prop(&entries, "StationDisplayName"))
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| {
                def_entries.as_deref().and_then(|d| {
                    find_text_prop(d, "StationDisplayName")
                        .or_else(|| find_text_prop(d, "OutpostDisplayName"))
                })
            })
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| format!("Travel to {dest_display}"));

        let id = travel_def_path
            .as_deref()
            .and_then(extract_safe_leaf_token)
            .map(|leaf| format!("{}_{}", entry.name, leaf))
            .unwrap_or_else(|| entry.name.clone());

        let portal = LevelTravelPortal {
            id,
            label,
            source_map: canonical_source.clone(),
            destination_map,
            destination_spawn_tag,
            position: location,
            trigger_radius_uu: radius,
            interact_required,
            locked_by_story_flag,
            locked_hint,
            from_cooked_package: true,
            source_export_path: Some(export_path),
        };
        if portal.is_valid() {
            portals.push(portal);
        }
    }

    portals.sort_by(|a, b| {
        a.id.to_ascii_lowercase()
            .cmp(&b.id.to_ascii_lowercase())
            .then_with(|| a.source_export_path.cmp(&b.source_export_path))
    });
    portals
}

pub(super) fn is_level_travel_actor_class(cls: &str) -> bool {
    let leaf = cls.rsplit('.').next().unwrap_or(cls);
    leaf.eq_ignore_ascii_case("LevelTravelStation")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStation")
        || leaf.eq_ignore_ascii_case("LevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelStationObject")
        || leaf.eq_ignore_ascii_case("LevelTravelTrigger")
        || leaf.eq_ignore_ascii_case("WillowLevelTravelTrigger")
}

pub(super) fn canonicalize_portal_map_stem(map_stem: &str) -> String {
    if let Some(spec) = lookup_known_zone_spec(map_stem) {
        return spec.map_stem.to_string();
    }
    if let Some(tok) = normalize_zone_lookup_token(map_stem)
        && is_safe_package_stem(tok)
    {
        return normalize_map_stem_casing(tok);
    }
    "Unknown".to_string()
}

pub(super) fn infer_portal_destination_map(
    raw_dest_level: Option<&str>,
    dest_station_path: Option<&str>,
    travel_def_path: Option<&str>,
    export_name: &str,
    canonical_source: &str,
) -> Option<String> {
    if let Some(raw) = raw_dest_level {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            if has_unsafe_path_chars(trimmed) {
                return None;
            }
            if let Some(known) = lookup_portal_destination_alias(trimmed) {
                return Some(known.to_string());
            }
            if let Some(spec) = lookup_known_zone_spec(trimmed) {
                return Some(spec.map_stem.to_string());
            }
            if let Some(dest) = resolve_travel_map_package(trimmed, "", None) {
                return Some(dest.map_package_name);
            }
            let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
            if is_safe_package_stem(stem) {
                return Some(normalize_map_stem_casing(stem));
            }
            return None;
        }
    }

    // Try `<Source>To<Dest>` naming conventions (e.g. `SanctuaryToIce`, `GlacialToWaterfront`,
    // `IceToFrost2`) preferring `TravelDefinition` and actor export name before `DestinationStation`
    // (which often names the return station on the destination map, e.g. `IceToSanctuary`), and
    // skipping any candidate that would self-loop back to `canonical_source`.
    for candidate in [travel_def_path, Some(export_name), dest_station_path]
        .into_iter()
        .flatten()
    {
        let Some(leaf) = extract_safe_leaf_token(candidate) else {
            continue;
        };
        let resolved = if let Some(after_to) = extract_destination_after_to(leaf) {
            if let Some(known) = lookup_portal_destination_alias(after_to) {
                Some(known.to_string())
            } else if let Some(spec) = lookup_known_zone_spec(after_to) {
                Some(spec.map_stem.to_string())
            } else if let Some(known) = lookup_known_station_map(after_to) {
                Some(known.to_string())
            } else if is_safe_package_stem(after_to) {
                Some(normalize_map_stem_casing(&format!("{after_to}_P")))
            } else {
                None
            }
        } else if let Some(known) = lookup_portal_destination_alias(leaf) {
            Some(known.to_string())
        } else if let Some(spec) = lookup_known_zone_spec(leaf) {
            Some(spec.map_stem.to_string())
        } else {
            lookup_known_station_map(leaf).map(str::to_string)
        };
        if let Some(dest) = resolved
            && !dest.eq_ignore_ascii_case(canonical_source)
        {
            return Some(dest);
        }
    }

    None
}

/// Maps BL2 internal `LevelTravelStationDefinition` destination codenames (object names allowed
/// per `AGENTS.md` rule 1) to their canonical persistent map package stems (`UNVERIFIED`).
pub(super) fn lookup_portal_destination_alias(token: &str) -> Option<&'static str> {
    let base = strip_ascii_suffix_ignore_case(token.trim(), "_P").unwrap_or(token.trim());
    let base = trim_trailing_digits_underscore(base);
    if base.eq_ignore_ascii_case("Waterfront") {
        Some("SouthernShelf_P")
    } else {
        None
    }
}

pub(super) fn extract_destination_after_to(token: &str) -> Option<&str> {
    // Handle underscore form (`glacial_to_southernshelf`) first.
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_to_") {
        let rest = token.get(pos + 4..)?;
        let cleaned = trim_trailing_digits_underscore(rest);
        if !cleaned.is_empty() {
            return Some(cleaned);
        }
    }
    // Handle PascalCase form (`SanctuaryToIce`, `GlacialToWaterfront`, `IceToFrost2`).
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(2) {
        if bytes[i] == b'T'
            && bytes[i + 1] == b'o'
            && bytes[i + 2].is_ascii_uppercase()
        {
            let rest = token.get(i + 2..)?;
            let cleaned = trim_trailing_digits_underscore(rest);
            if !cleaned.is_empty() {
                return Some(cleaned);
            }
        }
    }
    None
}

pub(super) fn trim_trailing_digits_underscore(s: &str) -> &str {
    let mut trimmed = s.trim_end_matches(|c: char| c.is_ascii_digit());
    if let Some(stripped) = trimmed.strip_suffix('_') {
        trimmed = stripped;
    }
    if trimmed.is_empty() { s } else { trimmed }
}

pub(super) fn merge_builtin_story_locks(
    mut extracted: Vec<LevelTravelPortal>,
    map_stem: &str,
) -> Vec<LevelTravelPortal> {
    let builtins = early_game_level_portals_for_map(map_stem);
    for portal in &mut extracted {
        if portal.locked_by_story_flag.is_none()
            && let Some(matched) = builtins.iter().find(|b| {
                b.source_map.eq_ignore_ascii_case(&portal.source_map)
                    && b.destination_map
                        .eq_ignore_ascii_case(&portal.destination_map)
            })
        {
            portal.locked_by_story_flag = matched.locked_by_story_flag.clone();
            if portal.locked_hint.is_none() {
                portal.locked_hint = matched.locked_hint.clone();
            }
        }
    }
    extracted
}

pub(super) fn humanize_story_flag(flag: &str) -> String {
    let trimmed = flag.trim();
    let stripped = trimmed
        .strip_prefix("story_")
        .or_else(|| trimmed.strip_prefix("STORY_"))
        .unwrap_or(trimmed);
    let mut out = String::new();
    for part in stripped.split(['_', '-', ' ']).filter(|p| !p.is_empty()) {
        if !out.is_empty() {
            out.push(' ');
        }
        let mut chars = part.chars();
        if let Some(first) = chars.next() {
            for up in first.to_uppercase() {
                out.push(up);
            }
            for ch in chars {
                for lo in ch.to_lowercase() {
                    out.push(lo);
                }
            }
        }
    }
    out
}

pub(super) fn sanitize_nonneg_secs(val: f32, default_val: f32) -> f32 {
    if val.is_finite() && val >= 0.0 {
        val.min(60.0)
    } else {
        default_val
    }
}

// ------------------------------------------------------------------------------------------------ persistent cross-map campaign carryover (lane STORY-B3; UNVERIFIED host stand-in)

/// Header version line for [`CampaignTravelCarryover::encode_kv_text`] / `decode_kv_text`.
pub(super) const CARRYOVER_KV_HEADER: &str = "ow_carryover_v1";
/// Strict byte cap accepted by [`CampaignTravelCarryover::decode_kv_text`] (128 KiB).
pub(super) const MAX_CARRYOVER_TEXT_BYTES: usize = 128 * 1024;
/// Strict line cap accepted by [`CampaignTravelCarryover::decode_kv_text`] (covers a maximally
/// populated sanitized bundle: 5 * 512 list items + 64 ammo pools + 4 weapons + 17 scalar/header lines).
pub(super) const MAX_CARRYOVER_TEXT_LINES: usize = 4096;
/// Maximum byte length for any single sanitized string token in [`CampaignTravelCarryover`].
pub(super) const MAX_CARRYOVER_TOKEN_BYTES: usize = 256;
/// Maximum entries in repeated list fields (`allocated_skill_ranks`, `backpack_item_ids`,
/// `completed_missions`, `story_flags`, `discovered_zones`).
pub(super) const MAX_CARRYOVER_LIST_ITEMS: usize = 512;
/// Maximum distinct ammo reserve pools preserved in [`CampaignTravelCarryover`].
pub(super) const MAX_CARRYOVER_AMMO_TYPES: usize = 64;
/// Maximum equipped weapon slots in Borderlands 2 (`UNVERIFIED` host cap).
pub(super) const MAX_CARRYOVER_EQUIPPED_WEAPONS: usize = 4;
/// Maximum player level accepted by [`CampaignTravelCarryover::sanitize`] (`UNVERIFIED`).
pub(super) const MAX_CARRYOVER_LEVEL: u32 = 80;
/// Maximum grenades capacity accepted by [`CampaignTravelCarryover::sanitize`] (`UNVERIFIED`).
pub(super) const MAX_CARRYOVER_GRENADES: u32 = 255;
/// Upper bound on finite health/shield capacities accepted by [`CampaignTravelCarryover::sanitize`].
pub(super) const MAX_CARRYOVER_VITAL_CAP: f32 = 10_000_000.0;
/// Fallback `max_health` used when an input carryover has NaN, infinity, or non-positive capacity.
pub(super) const DEFAULT_CARRYOVER_MAX_HEALTH: f32 = 100.0;

/// Persistent cross-map campaign carryover bundle capturing player stats, skills, resources,
/// inventory IDs, mission state, story flags, discovered zones, and destination spawn tag across
/// both Fast Travel and physical [`LevelTravelPortal`] map transitions.
///
/// **Status: UNVERIFIED** in the running game (clean-room deterministic host representation using
/// plain Rust fields and zero third-party serialization crates; lane STORY-B3, AI-assisted
/// (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct CampaignTravelCarryover {
    pub vault_hunter_class: String,
    pub player_name: String,
    pub level: u32,
    pub xp: u32,
    pub skill_points: u32,
    pub allocated_skill_ranks: Vec<(String, u8)>,
    pub health: f32,
    pub max_health: f32,
    pub shield: f32,
    pub max_shield: f32,
    pub money: u32,
    pub eridium: u32,
    pub grenades: u32,
    pub max_grenades: u32,
    pub ammo_reserves: DetMap<String, u32>,
    pub equipped_weapon_slot: usize,
    pub equipped_weapon_ids: Vec<String>,
    pub backpack_item_ids: Vec<String>,
    pub active_mission_id: Option<String>,
    pub completed_missions: Vec<String>,
    pub story_flags: Vec<String>,
    pub discovered_zones: Vec<String>,
    pub target_spawn_tag: Option<String>,
}

impl Default for CampaignTravelCarryover {
    fn default() -> Self {
        Self {
            vault_hunter_class: "Siren".to_string(),
            player_name: "Maya".to_string(),
            level: 1,
            xp: 0,
            skill_points: 0,
            allocated_skill_ranks: Vec::new(),
            health: DEFAULT_CARRYOVER_MAX_HEALTH,
            max_health: DEFAULT_CARRYOVER_MAX_HEALTH,
            shield: 0.0,
            max_shield: 0.0,
            money: 0,
            eridium: 0,
            grenades: 3,
            max_grenades: 3,
            ammo_reserves: DetMap::new(),
            equipped_weapon_slot: 0,
            equipped_weapon_ids: Vec::new(),
            backpack_item_ids: Vec::new(),
            active_mission_id: None,
            completed_missions: Vec::new(),
            story_flags: Vec::new(),
            discovered_zones: Vec::new(),
            target_spawn_tag: None,
        }
    }
}

impl CampaignTravelCarryover {
    /// Creates a baseline carryover bundle for the given Vault Hunter class and player name.
    pub fn new(vault_hunter_class: impl Into<String>, player_name: impl Into<String>) -> Self {
        let mut out = Self {
            vault_hunter_class: vault_hunter_class.into(),
            player_name: player_name.into(),
            ..Self::default()
        };
        out.sanitize();
        out
    }

    /// Returns true if `story_flags` contains `flag` (case-insensitive, trimmed).
    pub fn has_story_flag(&self, flag: &str) -> bool {
        let target = flag.trim();
        !target.is_empty()
            && self
                .story_flags
                .iter()
                .any(|f| f.trim().eq_ignore_ascii_case(target))
    }

    /// Records a story progression flag (sanitized and deduplicated deterministically).
    pub fn add_story_flag(&mut self, flag: impl Into<String>) {
        self.story_flags.push(flag.into());
        self.story_flags = dedup_sorted_tokens(&self.story_flags, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Records a completed mission ID (sanitized and deduplicated deterministically).
    pub fn mark_mission_completed(&mut self, mission_id: impl Into<String>) {
        self.completed_missions.push(mission_id.into());
        self.completed_missions =
            dedup_sorted_tokens(&self.completed_missions, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Records a discovered zone stem (sanitized and deduplicated deterministically).
    pub fn mark_zone_discovered(&mut self, zone_stem: impl Into<String>) {
        self.discovered_zones.push(zone_stem.into());
        self.discovered_zones =
            dedup_sorted_tokens(&self.discovered_zones, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Clamped `[0.0, 1.0]` health ratio (NaN-safe).
    pub fn health_ratio(&self) -> f32 {
        safe_vital_ratio(self.health, self.max_health)
    }

    /// Clamped `[0.0, 1.0]` shield ratio (NaN-safe).
    pub fn shield_ratio(&self) -> f32 {
        safe_vital_ratio(self.shield, self.max_shield)
    }

    /// Deterministically sanitizes every field in place:
    /// - strips ASCII control characters and trims/caps all strings;
    /// - clamps NaN, infinity, and negative health/shield values into valid finite ranges;
    /// - clamps level, grenade count, and equipped weapon slot index;
    /// - deduplicates and sorts `allocated_skill_ranks`, `completed_missions`, `story_flags`, and
    ///   `discovered_zones` deterministically.
    pub fn sanitize(&mut self) {
        self.vault_hunter_class =
            sanitize_carryover_token(&self.vault_hunter_class, MAX_CARRYOVER_TOKEN_BYTES);
        if self.vault_hunter_class.is_empty() {
            self.vault_hunter_class = "Siren".to_string();
        }
        self.player_name = sanitize_carryover_token(&self.player_name, MAX_CARRYOVER_TOKEN_BYTES);
        if self.player_name.is_empty() {
            self.player_name = "VaultHunter".to_string();
        }

        self.level = self.level.clamp(1, MAX_CARRYOVER_LEVEL);
        self.max_grenades = self.max_grenades.min(MAX_CARRYOVER_GRENADES);
        self.grenades = self.grenades.min(self.max_grenades);

        let canon_nonneg = |v: f32, hi: f32| -> f32 {
            if v.is_finite() && v >= 0.0 {
                let c = v.clamp(0.0, hi);
                if c == 0.0 { 0.0 } else { c }
            } else {
                0.0
            }
        };
        self.max_health = if self.max_health.is_finite() && self.max_health > 0.0 {
            self.max_health.clamp(1.0, MAX_CARRYOVER_VITAL_CAP)
        } else {
            DEFAULT_CARRYOVER_MAX_HEALTH
        };
        self.health = canon_nonneg(self.health, self.max_health);
        self.max_shield = canon_nonneg(self.max_shield, MAX_CARRYOVER_VITAL_CAP);
        self.shield = canon_nonneg(self.shield, self.max_shield);

        // Deduplicate and deterministically sort allocated skills (dropping rank 0 / empty names).
        let mut skill_map: DetMap<String, u8> = DetMap::new();
        for (skill_name, rank) in &self.allocated_skill_ranks {
            if *rank == 0 {
                continue;
            }
            let clean = sanitize_carryover_token(skill_name, MAX_CARRYOVER_TOKEN_BYTES);
            if clean.is_empty() {
                continue;
            }
            let entry = skill_map.entry(clean).or_insert(0);
            if *rank > *entry {
                *entry = *rank;
            }
        }
        self.allocated_skill_ranks = skill_map
            .into_iter()
            .take(MAX_CARRYOVER_LIST_ITEMS)
            .collect();

        // Sanitize ammo reserve pool names deterministically.
        let mut clean_ammo: DetMap<String, u32> = DetMap::new();
        for (ammo_type, count) in &self.ammo_reserves {
            let clean = sanitize_carryover_token(ammo_type, MAX_CARRYOVER_TOKEN_BYTES);
            if clean.is_empty() {
                continue;
            }
            if clean_ammo.len() >= MAX_CARRYOVER_AMMO_TYPES && !clean_ammo.contains_key(&clean) {
                continue;
            }
            let entry = clean_ammo.entry(clean).or_insert(0);
            *entry = (*entry).max(*count);
        }
        self.ammo_reserves = clean_ammo;

        // Preserve order and duplicates for equipped weapons and backpack items, while sanitizing
        // each ID and capping sizes.
        self.equipped_weapon_ids = self
            .equipped_weapon_ids
            .iter()
            .map(|id| sanitize_carryover_token(id, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|id| !id.is_empty())
            .take(MAX_CARRYOVER_EQUIPPED_WEAPONS)
            .collect();
        self.equipped_weapon_slot = if self.equipped_weapon_ids.is_empty() {
            0
        } else {
            self.equipped_weapon_slot
                .min(self.equipped_weapon_ids.len() - 1)
        };

        self.backpack_item_ids = self
            .backpack_item_ids
            .iter()
            .map(|id| sanitize_carryover_token(id, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|id| !id.is_empty())
            .take(MAX_CARRYOVER_LIST_ITEMS)
            .collect();

        self.active_mission_id = self
            .active_mission_id
            .as_deref()
            .map(|s| sanitize_carryover_token(s, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|s| !s.is_empty());

        self.target_spawn_tag = self
            .target_spawn_tag
            .as_deref()
            .map(|s| sanitize_carryover_token(s, MAX_CARRYOVER_TOKEN_BYTES))
            .filter(|s| !s.is_empty());

        self.completed_missions =
            dedup_sorted_tokens(&self.completed_missions, MAX_CARRYOVER_LIST_ITEMS);
        self.story_flags = dedup_sorted_tokens(&self.story_flags, MAX_CARRYOVER_LIST_ITEMS);
        self.discovered_zones =
            dedup_sorted_tokens(&self.discovered_zones, MAX_CARRYOVER_LIST_ITEMS);
    }

    /// Encodes a sanitized copy of this carryover bundle into a deterministic clean-room
    /// line-oriented `key=value` text format (zero third-party serialization crates).
    pub fn encode_kv_text(&self) -> String {
        let mut clean = self.clone();
        clean.sanitize();

        let mut out = String::with_capacity(512);
        out.push_str(CARRYOVER_KV_HEADER);
        out.push('\n');
        push_kv_escaped(&mut out, "vault_hunter_class", &clean.vault_hunter_class);
        push_kv_escaped(&mut out, "player_name", &clean.player_name);
        push_kv_plain(&mut out, "level", clean.level);
        push_kv_plain(&mut out, "xp", clean.xp);
        push_kv_plain(&mut out, "skill_points", clean.skill_points);
        push_kv_escaped(&mut out, "health", &ow_core::fmt::fmt_g(f64::from(clean.health), 9));
        push_kv_escaped(&mut out, "max_health", &ow_core::fmt::fmt_g(f64::from(clean.max_health), 9));
        push_kv_escaped(&mut out, "shield", &ow_core::fmt::fmt_g(f64::from(clean.shield), 9));
        push_kv_escaped(&mut out, "max_shield", &ow_core::fmt::fmt_g(f64::from(clean.max_shield), 9));
        push_kv_plain(&mut out, "money", clean.money);
        push_kv_plain(&mut out, "eridium", clean.eridium);
        push_kv_plain(&mut out, "grenades", clean.grenades);
        push_kv_plain(&mut out, "max_grenades", clean.max_grenades);
        push_kv_plain(&mut out, "equipped_weapon_slot", clean.equipped_weapon_slot);

        if let Some(mission_id) = &clean.active_mission_id {
            push_kv_escaped(&mut out, "active_mission_id", mission_id);
        }
        if let Some(spawn_tag) = &clean.target_spawn_tag {
            push_kv_escaped(&mut out, "target_spawn_tag", spawn_tag);
        }
        for (skill_name, rank) in &clean.allocated_skill_ranks {
            out.push_str("skill=");
            out.push_str(&escape_carryover_value(skill_name));
            out.push('|');
            out.push_str(&rank.to_string());
            out.push('\n');
        }
        for (ammo_type, count) in &clean.ammo_reserves {
            out.push_str("ammo=");
            out.push_str(&escape_carryover_value(ammo_type));
            out.push('|');
            out.push_str(&count.to_string());
            out.push('\n');
        }
        for weapon_id in &clean.equipped_weapon_ids {
            push_kv_escaped(&mut out, "equipped_weapon", weapon_id);
        }
        for item_id in &clean.backpack_item_ids {
            push_kv_escaped(&mut out, "backpack_item", item_id);
        }
        for mission_id in &clean.completed_missions {
            push_kv_escaped(&mut out, "completed_mission", mission_id);
        }
        for flag in &clean.story_flags {
            push_kv_escaped(&mut out, "story_flag", flag);
        }
        for zone in &clean.discovered_zones {
            push_kv_escaped(&mut out, "discovered_zone", zone);
        }
        out
    }

    /// Decodes a carryover bundle produced by [`Self::encode_kv_text`], enforcing strict byte/line
    /// caps, rejecting NUL bytes, non-finite floats, unknown keys, and malformed escapes, and
    /// applying [`Self::sanitize`] before returning.
    pub fn decode_kv_text(s: &str) -> Option<Self> {
        if s.is_empty() || s.len() > MAX_CARRYOVER_TEXT_BYTES || s.contains('\0') {
            return None;
        }

        let mut lines_seen = 0usize;
        let mut saw_header = false;
        let mut saw_class = false;
        let mut saw_level = false;
        let mut out = Self::default();

        for raw_line in s.lines() {
            lines_seen += 1;
            if lines_seen > MAX_CARRYOVER_TEXT_LINES {
                return None;
            }
            let line = raw_line.trim();
            if line.is_empty() {
                continue;
            }
            if !saw_header {
                if line != CARRYOVER_KV_HEADER {
                    return None;
                }
                saw_header = true;
                continue;
            }

            let (key, val) = line.split_once('=')?;
            match key {
                "vault_hunter_class" => {
                    out.vault_hunter_class = unescape_carryover_value(val)?;
                    saw_class = true;
                }
                "player_name" => {
                    out.player_name = unescape_carryover_value(val)?;
                }
                "level" => {
                    out.level = val.parse::<u32>().ok()?;
                    saw_level = true;
                }
                "xp" => out.xp = val.parse::<u32>().ok()?,
                "skill_points" => out.skill_points = val.parse::<u32>().ok()?,
                "health" => out.health = parse_finite_f32(val)?,
                "max_health" => out.max_health = parse_finite_f32(val)?,
                "shield" => out.shield = parse_finite_f32(val)?,
                "max_shield" => out.max_shield = parse_finite_f32(val)?,
                "money" => out.money = val.parse::<u32>().ok()?,
                "eridium" => out.eridium = val.parse::<u32>().ok()?,
                "grenades" => out.grenades = val.parse::<u32>().ok()?,
                "max_grenades" => out.max_grenades = val.parse::<u32>().ok()?,
                "equipped_weapon_slot" => out.equipped_weapon_slot = val.parse::<usize>().ok()?,
                "active_mission_id" => {
                    out.active_mission_id = Some(unescape_carryover_value(val)?);
                }
                "target_spawn_tag" => {
                    out.target_spawn_tag = Some(unescape_carryover_value(val)?);
                }
                "skill" => {
                    if out.allocated_skill_ranks.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    let (raw_name, raw_rank) = split_unescaped_pipe(val)?;
                    let name = unescape_carryover_value(raw_name)?;
                    let rank = raw_rank.parse::<u8>().ok()?;
                    out.allocated_skill_ranks.push((name, rank));
                }
                "ammo" => {
                    if out.ammo_reserves.len() >= MAX_CARRYOVER_AMMO_TYPES {
                        return None;
                    }
                    let (raw_type, raw_count) = split_unescaped_pipe(val)?;
                    let ammo_type = unescape_carryover_value(raw_type)?;
                    let count = raw_count.parse::<u32>().ok()?;
                    out.ammo_reserves.insert(ammo_type, count);
                }
                "equipped_weapon" => {
                    if out.equipped_weapon_ids.len() >= MAX_CARRYOVER_EQUIPPED_WEAPONS {
                        return None;
                    }
                    out.equipped_weapon_ids.push(unescape_carryover_value(val)?);
                }
                "backpack_item" => {
                    if out.backpack_item_ids.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.backpack_item_ids.push(unescape_carryover_value(val)?);
                }
                "completed_mission" => {
                    if out.completed_missions.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.completed_missions.push(unescape_carryover_value(val)?);
                }
                "story_flag" => {
                    if out.story_flags.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.story_flags.push(unescape_carryover_value(val)?);
                }
                "discovered_zone" => {
                    if out.discovered_zones.len() >= MAX_CARRYOVER_LIST_ITEMS {
                        return None;
                    }
                    out.discovered_zones.push(unescape_carryover_value(val)?);
                }
                _ => return None,
            }
        }

        if !saw_header || !saw_class || !saw_level {
            return None;
        }
        out.sanitize();
        Some(out)
    }
}

pub(super) fn safe_vital_ratio(current: f32, max_val: f32) -> f32 {
    if !current.is_finite() || !max_val.is_finite() || max_val <= 0.0 || current <= 0.0 {
        return 0.0;
    }
    let ratio = current / max_val;
    if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

pub(super) fn sanitize_carryover_token(raw: &str, max_bytes: usize) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    trimmed[..end].trim_end().to_string()
}

pub(super) fn dedup_sorted_tokens(items: &[String], cap: usize) -> Vec<String> {
    let mut set: DetSet<String> = DetSet::new();
    for item in items {
        let clean = sanitize_carryover_token(item, MAX_CARRYOVER_TOKEN_BYTES);
        if !clean.is_empty() {
            set.insert(clean);
        }
    }
    set.into_iter().take(cap).collect()
}

pub(super) fn escape_carryover_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\p"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other => out.push(other),
        }
    }
    out
}

pub(super) fn unescape_carryover_value(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            match chars.next()? {
                '\\' => out.push('\\'),
                'p' => out.push('|'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                _ => return None,
            }
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

pub(super) fn split_unescaped_pipe(raw: &str) -> Option<(&str, &str)> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'|' {
            return Some((raw.get(..i)?, raw.get(i + 1..)?));
        }
        i += 1;
    }
    None
}

pub(super) fn parse_finite_f32(raw: &str) -> Option<f32> {
    let v = raw.parse::<f32>().ok()?;
    v.is_finite().then_some(v)
}

pub(super) fn push_kv_escaped(out: &mut String, key: &str, value: &str) {
    out.push_str(key);
    out.push('=');
    out.push_str(&escape_carryover_value(value));
    out.push('\n');
}

pub(super) fn push_kv_plain<T: fmt::Display>(out: &mut String, key: &str, value: T) {
    out.push_str(key);
    out.push('=');
    out.push_str(&value.to_string());
    out.push('\n');
}

// ------------------------------------------------------------------------------------------------ Fast Travel network discovery, sorting, arrival spawn matching & activation timing (lane W1-SANCTUARY-SLICE-FT; UNVERIFIED host stand-in)

/// Canonical vertical-slice Fast Travel spine `(station_id, display_name, map_package_name)`
/// supporting seamless bidirectional travel across Windshear Waste, Liar's Berg, and Sanctuary
/// (`UNVERIFIED` host stand-in; object names and map stems are allowed per `AGENTS.md` rule 1).
pub const VERTICAL_SLICE_TRAVEL_NODES: &[(&str, &str, &str)] = &[
    ("GlacialIgloo", "Windshear Waste", "Glacial_P"),
    ("SouthernShelfTown", "Liar's Berg", "SouthernShelf_P"),
    ("Sanctuary", "Sanctuary", "Sanctuary_P"),
];

/// Full opening-campaign Fast Travel spine `(station_id, display_name, map_package_name)` covering
/// all four Chapter 1-3 + hub maps (`Glacial_P`, `SouthernShelf_P`, `Ice_P` / Three Horns -
/// Divide, and `Sanctuary_P`; `UNVERIFIED` host stand-in; lane WD-9).
pub const EARLY_CAMPAIGN_TRAVEL_NODES: &[(&str, &str, &str)] = &[
    ("GlacialIgloo", "Windshear Waste", "Glacial_P"),
    ("SouthernShelfTown", "Liar's Berg", "SouthernShelf_P"),
    ("IceEast", "Three Horns - Divide", "Ice_P"),
    ("Sanctuary", "Sanctuary", "Sanctuary_P"),
];

/// Default pedestal deploy / wing-opening duration (seconds) when activating a Fast Travel station
/// (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_STATION_DEPLOY_SECS: f32 = 0.45;

/// Default cancellable pre-warp beam countdown duration (seconds) before entering the blue
/// Fast Travel warp tunnel (`UNVERIFIED` host stand-in timing).
pub const DEFAULT_STATION_WARP_COUNTDOWN_SECS: f32 = 0.35;

/// Upper bound (seconds) clamped on station deploy / countdown / warp timing durations
/// (`UNVERIFIED` host guard).
pub const MAX_STATION_TIMING_SECS: f32 = 30.0;

/// How [`FastTravelStationsState::resolve_arrival_spawn`] matched a destination spawn point
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalSpawnMatchKind {
    /// Matched both the target station identifier and the requested spawn exit tag.
    ExactStationExit,
    /// Matched the target station identifier and selected its primary finite exit point.
    MatchedStationPrimaryExit,
    /// Matched an exit point path/leaf on a station against `target_spawn_tag`.
    MatchedExitTag,
    /// Fell back to the map's primary interactive `FastTravelStation` exit `0`.
    PrimaryFastTravelFallback,
    /// Fell back to a station's finite pedestal location + yaw when no exit points exist.
    StationPedestalFallback,
    /// Fell back to a resurrect-capable checkpoint station's first finite exit point.
    ResurrectCheckpointFallback,
}

/// Validated finite spawn pose returned by [`FastTravelStationsState::resolve_arrival_spawn`]
/// (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnMatch {
    pub station_path: String,
    pub exit_point_path: Option<String>,
    pub location: [f32; 3],
    pub yaw_deg: f32,
    pub matched_by: ArrivalSpawnMatchKind,
}

/// Origin category for an [`ArrivalSpawnRequest`] (`UNVERIFIED` host arrival routing; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ArrivalTravelKind {
    /// Infers portal vs Fast Travel station preference from `arrival_tag` and `source_map`.
    #[default]
    Auto,
    /// Physical zone-to-zone portal transition (barge, Claptrap's ship, Sanctuary outer gate, etc.).
    LevelPortal,
    /// Fast Travel network warp to a discovered Fast Travel station.
    FastTravelStation,
}

/// How [`resolve_arrival_spawn`] / [`FastTravelStationsState::resolve_arrival_pose`] chose the
/// returned [`ArrivalSpawnPose`] (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrivalSpawnSource {
    /// Matched a cooked `LevelTravelStation` / `LevelTravelStationObject` gateway for this route.
    MatchedLevelTravelStation,
    /// Matched a cooked interactive `FastTravelStation` / `FastTravelStationObject` for this tag.
    MatchedFastTravelStation,
    /// Matched a cooked `PlayerStart` / `WillowPlayerStart` actor by tag or path.
    MatchedPlayerStart,
    /// Matched an individual `StationTeleporterExitPoint` by exit tag.
    MatchedExitTag,
    /// Fell back to the map's primary interactive `FastTravelStation` exit `0` / pedestal.
    PrimaryFastTravelFallback,
    /// Fell back to a resurrect-capable checkpoint station's first finite exit point.
    ResurrectCheckpointFallback,
    /// Fell back to the caller-supplied (and finite-sanitized) `fallback_spawn`.
    CallerFallback,
}

/// Input parameters for deterministic cross-map arrival spawn resolution (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnRequest {
    /// Target persistent map name or alias (e.g. `"SouthernShelf_P"`, `"Ice_P"`, `"Sanctuary_P"`).
    pub target_map: String,
    /// Optional arrival portal tag or Fast Travel station identifier
    /// (e.g. `"SouthernShelfFromGlacial"`, `"IceFromSouthernShelf"`, `"SanctuaryFromIce"`,
    /// `"GlacialFromSouthernShelf"`, `"SouthernShelfTown"`, `"Sanctuary"`).
    pub arrival_tag: Option<String>,
    /// Optional source map stem for bidirectional portal transitions (used to derive a canonical
    /// arrival tag when `arrival_tag` is absent).
    pub source_map: Option<String>,
    /// Distinguishes physical level-portal arrivals from Fast Travel station warps.
    pub travel_kind: ArrivalTravelKind,
    /// Caller fallback `(location_uu, yaw_deg)` used only when no cooked station or `PlayerStart`
    /// spawn exists on the target map.
    pub fallback_spawn: ([f32; 3], f32),
}

impl ArrivalSpawnRequest {
    /// Creates an [`ArrivalSpawnRequest`] with automatic portal vs Fast Travel tag detection.
    pub fn new(
        target_map: impl Into<String>,
        arrival_tag: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        Self {
            target_map: target_map.into(),
            arrival_tag: arrival_tag
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            source_map: None,
            travel_kind: ArrivalTravelKind::Auto,
            fallback_spawn,
        }
    }

    /// Creates a physical zone-portal [`ArrivalSpawnRequest`] from `source_map` into `target_map`.
    /// When `arrival_tag` is `None`, automatically derives the canonical bidirectional portal tag
    /// via [`canonical_portal_arrival_tag`].
    pub fn for_portal(
        source_map: impl Into<String>,
        target_map: impl Into<String>,
        arrival_tag: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        let src = source_map.into();
        let dst = target_map.into();
        let tag = arrival_tag
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| {
                (!src.trim().is_empty() && !dst.trim().is_empty())
                    .then(|| canonical_portal_arrival_tag(&src, &dst))
            });
        Self {
            target_map: dst,
            arrival_tag: tag,
            source_map: (!src.trim().is_empty()).then_some(src),
            travel_kind: ArrivalTravelKind::LevelPortal,
            fallback_spawn,
        }
    }

    /// Creates a Fast Travel station [`ArrivalSpawnRequest`] targeting `station_id` on `target_map`.
    pub fn for_fast_travel(
        target_map: impl Into<String>,
        station_id: Option<&str>,
        fallback_spawn: ([f32; 3], f32),
    ) -> Self {
        Self {
            target_map: target_map.into(),
            arrival_tag: station_id
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            source_map: None,
            travel_kind: ArrivalTravelKind::FastTravelStation,
            fallback_spawn,
        }
    }
}

/// Deterministic, finite-validated arrival spawn pose produced by [`resolve_arrival_spawn`] and
/// [`FastTravelStationsState::resolve_arrival_pose`] (`UNVERIFIED`; lane WD-9).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ArrivalSpawnPose {
    /// Canonical target map stem without `.upk` (e.g. `"SouthernShelf_P"`).
    pub target_map: String,
    /// World-space arrival coordinates `[x, y, z]` in Unreal units (guaranteed finite).
    pub location: [f32; 3],
    /// Facing yaw in degrees `[0.0, 360.0)` (guaranteed finite).
    pub yaw_deg: f32,
    /// UE3 rotator corresponding to `yaw_deg`.
    pub rotation: Rotator,
    /// Matched cooked station or `PlayerStart` actor path, if resolved from loaded map data.
    pub matched_actor_path: Option<String>,
    /// Matched `StationTeleporterExitPoint` path, if resolved from a station exit point.
    pub matched_exit_path: Option<String>,
    /// Effective arrival tag used during resolution, if any.
    pub resolved_tag: Option<String>,
    /// Resolution strategy that selected this pose.
    pub source: ArrivalSpawnSource,
}

/// Clean, deterministic arrival-spawn resolution across `Glacial_P`, `SouthernShelf_P`, `Ice_P`
/// (`Three Horns - Divide`), `Sanctuary_P`, and any synthetic map (`UNVERIFIED` host stand-in;
/// lane WD-9).
///
/// Resolves exact matching cooked destination `PlayerStart` / `FastTravelStation` /
/// `LevelTravelStation` spawn poses + facing yaw using normalized station/portal tag matching,
/// falling back safely to the map's primary station / `PlayerStart` / sanitized `fallback_spawn`
/// when `arrival_tag` is absent or unmatched.
pub fn resolve_arrival_spawn(
    stations: &FastTravelStationsState,
    target_map: &str,
    arrival_tag: Option<&str>,
    fallback_spawn: ([f32; 3], f32),
) -> ArrivalSpawnPose {
    let request = ArrivalSpawnRequest::new(target_map, arrival_tag, fallback_spawn);
    stations.resolve_arrival_pose(&request)
}

/// Normalizes an arrival/station/portal tag into lowercase ASCII alphanumeric form for
/// punctuation- and case-insensitive matching (`"Three Horns - Divide"` -> `"threehornsdivide"`;
/// `UNVERIFIED`; lane WD-9).
pub fn normalize_arrival_tag(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect()
}

/// Derives the canonical portal arrival tag on `destination_map` when arriving from `source_map`
/// (e.g. `("Glacial_P", "SouthernShelf_P") -> "SouthernShelfFromGlacial"`,
/// `("SouthernShelf_P", "Glacial_P") -> "GlacialFromSouthernShelf"`; `UNVERIFIED`; lane WD-9).
pub fn canonical_portal_arrival_tag(source_map: &str, destination_map: &str) -> String {
    let src_canon = canonicalize_portal_map_stem(source_map);
    let dst_canon = canonicalize_portal_map_stem(destination_map);
    let src_base = strip_ascii_suffix_ignore_case(&src_canon, "_P").unwrap_or(&src_canon);
    let dst_base = strip_ascii_suffix_ignore_case(&dst_canon, "_P").unwrap_or(&dst_canon);
    format!("{dst_base}From{src_base}")
}

/// Derives the reciprocal return portal arrival tag for walking back from `destination_map` to
/// `source_map` (`UNVERIFIED`; lane WD-9).
pub fn return_portal_arrival_tag(source_map: &str, destination_map: &str) -> String {
    canonical_portal_arrival_tag(destination_map, source_map)
}

/// Derives the reciprocal return arrival tag for `arrival_tag` when standing on `current_map`
/// (e.g. arriving on `SouthernShelf_P` via `"SouthernShelfFromGlacial"` or
/// `"WaterfrontToGlacial"` yields `Some("GlacialFromSouthernShelf")`; `UNVERIFIED`; lane WD-9).
pub fn inverse_arrival_tag(arrival_tag: &str, current_map: &str) -> Option<String> {
    let trimmed = arrival_tag.trim();
    if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
        return None;
    }
    let clean = strip_station_tag_prefix(trimmed);
    let leaf = clean.rsplit('.').next().unwrap_or(clean);
    if let Some((dst_tok, src_tok)) = split_dest_from_src(leaf) {
        return Some(canonical_portal_arrival_tag(dst_tok, src_tok));
    }
    if let Some((a_tok, b_tok)) = split_a_to_b(leaf) {
        let cur = canonicalize_portal_map_stem(current_map);
        let a_map = resolve_route_endpoint_map(a_tok);
        let b_map = resolve_route_endpoint_map(b_tok);
        if let (Some(am), Some(bm)) = (a_map, b_map) {
            if am.eq_ignore_ascii_case(&cur) {
                return Some(canonical_portal_arrival_tag(&am, &bm));
            }
            if bm.eq_ignore_ascii_case(&cur) {
                return Some(canonical_portal_arrival_tag(&bm, &am));
            }
            return Some(canonical_portal_arrival_tag(&bm, &am));
        }
    }
    None
}

pub(super) struct BidirectionalPortalRoute {
    target_map: &'static str,
    source_map: &'static str,
    canonical_tag: &'static str,
    aliases: &'static [&'static str],
}

/// Canonical bidirectional portal routes across the opening BL2 campaign spine (`Glacial_P` <->
/// `SouthernShelf_P` <-> `Ice_P` <-> `Sanctuary_P`, plus `Frost_P` links; `UNVERIFIED` host
/// stand-in; map/station object names permitted per `AGENTS.md` rule 1).
pub(super) const BIDIRECTIONAL_PORTAL_ROUTES: &[BidirectionalPortalRoute] = &[
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Glacial_P",
        canonical_tag: "SouthernShelfFromGlacial",
        aliases: &[
            "SouthernShelfFromGlacial",
            "WaterfrontToGlacial",
            "SouthernShelfToGlacial",
            "GlacialToWaterfront",
            "GlacialToSouthernShelf",
            "WaterfrontFromGlacial",
            "BargeArrival",
            "WaterfrontDock",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Glacial_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "GlacialFromSouthernShelf",
        aliases: &[
            "GlacialFromSouthernShelf",
            "GlacialToWaterfront",
            "GlacialToSouthernShelf",
            "GlacialFromWaterfront",
            "WaterfrontToGlacial",
            "SouthernShelfToGlacial",
            "BargeExit",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "IceFromSouthernShelf",
        aliases: &[
            "IceFromSouthernShelf",
            "IceEastToWaterfront",
            "IceToWaterfront",
            "IceEastToSouthernShelf",
            "IceToSouthernShelf",
            "IceFromWaterfront",
            "SouthernShelfToIce",
            "SouthernShelfShipToIce",
            "WaterfrontToIce",
            "WaterfrontToIceEast",
            "ClaptrapShipArrival",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Ice_P",
        canonical_tag: "SouthernShelfFromIce",
        aliases: &[
            "SouthernShelfFromIce",
            "WaterfrontToIce",
            "WaterfrontToIceEast",
            "SouthernShelfToIce",
            "SouthernShelfToIceEast",
            "SouthernShelfShipToIce",
            "IceToWaterfront",
            "IceEastToWaterfront",
            "IceToSouthernShelf",
            "ClaptrapShipDock",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Sanctuary_P",
        source_map: "Ice_P",
        canonical_tag: "SanctuaryFromIce",
        aliases: &[
            "SanctuaryFromIce",
            "SanctuaryToIce",
            "SanctuaryToIceEast",
            "IceToSanctuary",
            "IceEastToSanctuary",
            "SanctuaryOuterGate",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Sanctuary_P",
        canonical_tag: "IceFromSanctuary",
        aliases: &[
            "IceFromSanctuary",
            "IceToSanctuary",
            "IceEastToSanctuary",
            "SanctuaryToIce",
            "SanctuaryToIceEast",
            "SanctuaryGateExit",
            "SanctuaryOuterGate",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Frost_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "FrostFromSouthernShelf",
        aliases: &[
            "FrostFromSouthernShelf",
            "FrostToWaterfront",
            "IceWestToWaterfront",
            "FrostToSouthernShelf",
            "SouthernShelfToFrost",
            "WaterfrontToFrost",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Frost_P",
        canonical_tag: "SouthernShelfFromFrost",
        aliases: &[
            "SouthernShelfFromFrost",
            "WaterfrontToFrost",
            "WaterfrontToIceWest",
            "SouthernShelfToFrost",
            "FrostToWaterfront",
            "FrostToSouthernShelf",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Frost_P",
        source_map: "Ice_P",
        canonical_tag: "FrostFromIce",
        aliases: &[
            "FrostFromIce",
            "FrostToIce",
            "FrostToIce2",
            "FrostToIceEast",
            "IceWestToIceEast",
            "IceWestToIce",
            "IceToFrost",
            "IceToFrost2",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Frost_P",
        canonical_tag: "IceFromFrost",
        aliases: &[
            "IceFromFrost",
            "IceToFrost",
            "IceToFrost2",
            "IceEastToFrost",
            "IceEastToIceWest",
            "IceToIceWest",
            "FrostToIce",
            "FrostToIce2",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Cove_P",
        source_map: "SouthernShelf_P",
        canonical_tag: "CoveFromSouthernShelf",
        aliases: &[
            "CoveFromSouthernShelf",
            "CoveToWaterfront",
            "WaterfrontToCove",
            "SouthernShelfToCove",
            "CoveFromWaterfront",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "SouthernShelf_P",
        source_map: "Cove_P",
        canonical_tag: "SouthernShelfFromCove",
        aliases: &[
            "SouthernShelfFromCove",
            "WaterfrontToCove",
            "CoveToWaterfront",
            "SouthernShelfToCove",
            "WaterfrontFromCove",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "IceCanyon_P",
        source_map: "Ice_P",
        canonical_tag: "IceCanyonFromIce",
        aliases: &[
            "IceCanyonFromIce",
            "IceCanyonToIce",
            "IceToIceCanyon",
            "IceEastToIceCanyon",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "IceCanyon_P",
        canonical_tag: "IceFromIceCanyon",
        aliases: &[
            "IceFromIceCanyon",
            "IceToIceCanyon",
            "IceCanyonToIce",
            "IceEastToIceCanyon",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "TundraExpress_P",
        source_map: "Ice_P",
        canonical_tag: "TundraExpressFromIce",
        aliases: &[
            "TundraExpressFromIce",
            "TundraExpressToIce",
            "IceToTundraExpress",
            "IceEastToTundraExpress",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "TundraExpress_P",
        canonical_tag: "IceFromTundraExpress",
        aliases: &[
            "IceFromTundraExpress",
            "IceToTundraExpress",
            "TundraExpressToIce",
            "IceEastToTundraExpress",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Sanctuary_Hole_P",
        source_map: "Ice_P",
        canonical_tag: "SanctuaryHoleFromIce",
        aliases: &[
            "SanctuaryHoleFromIce",
            "SanctuaryHoleToIce",
            "IceToSanctuaryHole",
            "IceEastToSanctuaryHole",
        ],
    },
    BidirectionalPortalRoute {
        target_map: "Ice_P",
        source_map: "Sanctuary_Hole_P",
        canonical_tag: "IceFromSanctuaryHole",
        aliases: &[
            "IceFromSanctuaryHole",
            "IceToSanctuaryHole",
            "SanctuaryHoleToIce",
            "IceEastToSanctuaryHole",
        ],
    },
];

pub(super) fn strip_station_tag_prefix(raw: &str) -> &str {
    let trimmed = raw.trim();
    for prefix in [
        "fast_travel:",
        "fasttravel:",
        "ft:",
        "portal:",
        "spawn:",
        "station_",
        "station:",
    ] {
        if trimmed.len() > prefix.len()
            && trimmed.as_bytes()[..prefix.len()].eq_ignore_ascii_case(prefix.as_bytes())
        {
            return trimmed[prefix.len()..].trim();
        }
    }
    trimmed
}

pub(super) fn split_dest_from_src(token: &str) -> Option<(&str, &str)> {
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_from_") {
        let dst = trim_trailing_digits_underscore(&token[..pos]);
        let src = trim_trailing_digits_underscore(&token[pos + 6..]);
        if !dst.is_empty() && !src.is_empty() {
            return Some((dst, src));
        }
    }
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(4) {
        if bytes[i] == b'F'
            && bytes[i + 1] == b'r'
            && bytes[i + 2] == b'o'
            && bytes[i + 3] == b'm'
            && bytes[i + 4].is_ascii_uppercase()
        {
            let dst = trim_trailing_digits_underscore(token.get(..i)?);
            let src = trim_trailing_digits_underscore(token.get(i + 4..)?);
            if !dst.is_empty() && !src.is_empty() {
                return Some((dst, src));
            }
        }
    }
    None
}

pub(super) fn split_a_to_b(token: &str) -> Option<(&str, &str)> {
    let lower = token.to_ascii_lowercase();
    if let Some(pos) = lower.find("_to_") {
        let a = trim_trailing_digits_underscore(&token[..pos]);
        let b = trim_trailing_digits_underscore(&token[pos + 4..]);
        if !a.is_empty() && !b.is_empty() {
            return Some((a, b));
        }
    }
    let bytes = token.as_bytes();
    for i in 1..bytes.len().saturating_sub(2) {
        if bytes[i] == b'T'
            && bytes[i + 1] == b'o'
            && bytes[i + 2].is_ascii_uppercase()
        {
            let a = trim_trailing_digits_underscore(token.get(..i)?);
            let b = trim_trailing_digits_underscore(token.get(i + 2..)?);
            if !a.is_empty() && !b.is_empty() {
                return Some((a, b));
            }
        }
    }
    None
}

pub(super) fn resolve_route_endpoint_map(token: &str) -> Option<String> {
    let cleaned = trim_trailing_digits_underscore(token.trim());
    if cleaned.is_empty() {
        return None;
    }
    if let Some(alias) = lookup_portal_destination_alias(cleaned) {
        return Some(alias.to_string());
    }
    if let Some(spec) = lookup_known_zone_spec(cleaned) {
        return Some(spec.map_stem.to_string());
    }
    if let Some(known) = lookup_known_station_map(cleaned) {
        return Some(known.to_string());
    }
    if is_safe_package_stem(cleaned) {
        if strip_ascii_suffix_ignore_case(cleaned, "_P").is_some() {
            Some(normalize_map_stem_casing(cleaned))
        } else {
            Some(format!("{cleaned}_P"))
        }
    } else {
        None
    }
}

pub(super) fn infer_arrival_travel_kind(arrival_tag: &str, has_source_map: bool) -> ArrivalTravelKind {
    let trimmed = arrival_tag.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("fast_travel:")
        || lower.starts_with("fasttravel:")
        || lower.starts_with("ft:")
        || lower.starts_with("station_")
        || lower.starts_with("station:")
        || lower.contains("fasttravelstation")
    {
        return ArrivalTravelKind::FastTravelStation;
    }
    if lower.starts_with("portal:")
        || lower.contains("leveltravelstation")
        || split_dest_from_src(trimmed.rsplit('.').next().unwrap_or(trimmed)).is_some()
        || split_a_to_b(trimmed.rsplit('.').next().unwrap_or(trimmed)).is_some()
    {
        return ArrivalTravelKind::LevelPortal;
    }
    let stripped = strip_station_tag_prefix(trimmed);
    if EARLY_CAMPAIGN_TRAVEL_NODES.iter().any(|&(sid, disp, _)| {
        sid.eq_ignore_ascii_case(stripped) || disp.eq_ignore_ascii_case(stripped)
    }) || KNOWN_STATION_TO_MAP
        .iter()
        .any(|&(sid, _)| sid.eq_ignore_ascii_case(stripped))
    {
        return ArrivalTravelKind::FastTravelStation;
    }
    if has_source_map {
        ArrivalTravelKind::LevelPortal
    } else {
        ArrivalTravelKind::Auto
    }
}

pub(super) fn expand_arrival_candidate_tokens(
    target_map: &str,
    arrival_tag: Option<&str>,
    source_map: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push_unique = |tok: &str| {
        let trimmed = tok.trim();
        if trimmed.is_empty() {
            return;
        }
        let norm = normalize_arrival_tag(trimmed);
        if norm.is_empty() {
            return;
        }
        if !out
            .iter()
            .any(|existing| normalize_arrival_tag(existing) == norm)
        {
            out.push(trimmed.to_string());
        }
    };

    let canonical_target = canonicalize_portal_map_stem(target_map);
    let canonical_source = source_map
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(canonicalize_portal_map_stem);

    if let Some(raw) = arrival_tag.map(str::trim).filter(|s| !s.is_empty()) {
        push_unique(raw);
        let stripped = strip_station_tag_prefix(raw);
        push_unique(stripped);
        let leaf = stripped.rsplit('.').next().unwrap_or(stripped);
        push_unique(leaf);

        // Match against canonical bidirectional portal route aliases first.
        let leaf_norm = normalize_arrival_tag(leaf);
        for route in BIDIRECTIONAL_PORTAL_ROUTES {
            if !route.target_map.eq_ignore_ascii_case(&canonical_target) {
                continue;
            }
            if route
                .aliases
                .iter()
                .any(|a| normalize_arrival_tag(a) == leaf_norm)
            {
                push_unique(route.canonical_tag);
                for &alias in route.aliases {
                    push_unique(alias);
                }
            }
        }

        // Generic `<Dest>From<Src>` expansion for arbitrary/synthetic maps.
        if let Some((dst_tok, src_tok)) = split_dest_from_src(leaf) {
            push_unique(&format!("{dst_tok}From{src_tok}"));
            push_unique(&format!("{dst_tok}To{src_tok}"));
            push_unique(&format!("{src_tok}To{dst_tok}"));
            if let (Some(dm), Some(sm)) = (
                resolve_route_endpoint_map(dst_tok),
                resolve_route_endpoint_map(src_tok),
            ) {
                let d_base = strip_ascii_suffix_ignore_case(&dm, "_P").unwrap_or(&dm);
                let s_base = strip_ascii_suffix_ignore_case(&sm, "_P").unwrap_or(&sm);
                push_unique(&format!("{d_base}From{s_base}"));
                push_unique(&format!("{d_base}To{s_base}"));
                push_unique(&format!("{s_base}To{d_base}"));
            }
        } else if let Some((a_tok, b_tok)) = split_a_to_b(leaf) {
            // Generic `<A>To<B>` expansion (handles cooked `WaterfrontToGlacial` / `GlacialToWaterfront`).
            push_unique(&format!("{a_tok}To{b_tok}"));
            push_unique(&format!("{b_tok}To{a_tok}"));
            if let (Some(am), Some(bm)) = (
                resolve_route_endpoint_map(a_tok),
                resolve_route_endpoint_map(b_tok),
            ) {
                let a_base = strip_ascii_suffix_ignore_case(&am, "_P").unwrap_or(&am);
                let b_base = strip_ascii_suffix_ignore_case(&bm, "_P").unwrap_or(&bm);
                if am.eq_ignore_ascii_case(&canonical_target) {
                    push_unique(&format!("{a_base}From{b_base}"));
                } else if bm.eq_ignore_ascii_case(&canonical_target) {
                    push_unique(&format!("{b_base}From{a_base}"));
                }
                push_unique(&format!("{a_base}To{b_base}"));
                push_unique(&format!("{b_base}To{a_base}"));
            }
        }

        // Fast Travel station alias expansion across all 4 opening maps (`Glacial_P` ->
        // `GlacialIgloo`, `SouthernShelf_P` -> `SouthernShelfTown`, `Ice_P` -> `IceEast`,
        // `Sanctuary_P` -> `Sanctuary`), covering cooked `TravelDefinition` leaves, display names
        // (`"Claptrap's Place"`, `"Southern Shelf"`, `"Three Horns Divide"`), and map stems.
        for &(sid, display, map_stem) in EARLY_CAMPAIGN_TRAVEL_NODES {
            let map_base = strip_ascii_suffix_ignore_case(map_stem, "_P").unwrap_or(map_stem);
            let spec_matches = lookup_known_zone_spec(leaf)
                .is_some_and(|spec| spec.map_stem.eq_ignore_ascii_case(map_stem));
            let matches_node = normalize_arrival_tag(sid) == leaf_norm
                || normalize_arrival_tag(display) == leaf_norm
                || normalize_arrival_tag(map_stem) == leaf_norm
                || normalize_arrival_tag(map_base) == leaf_norm
                || spec_matches;
            if matches_node && map_stem.eq_ignore_ascii_case(&canonical_target) {
                push_unique(sid);
                push_unique(display);
                push_unique(map_base);
                if let Some(spec) = lookup_known_zone_spec(map_stem) {
                    push_unique(spec.display_name);
                }
            }
        }
    }

    // If source_map is known, also include the canonical route aliases for `(source_map -> target_map)`.
    if let Some(ref src) = canonical_source
        && !src.eq_ignore_ascii_case(&canonical_target)
    {
        let canon = canonical_portal_arrival_tag(src, &canonical_target);
        push_unique(&canon);
        for route in BIDIRECTIONAL_PORTAL_ROUTES {
            if route.target_map.eq_ignore_ascii_case(&canonical_target)
                && route.source_map.eq_ignore_ascii_case(src)
            {
                for &alias in route.aliases {
                    push_unique(alias);
                }
            }
        }
    }

    out
}

pub(super) fn normalize_yaw_deg_0_360(yaw_deg: f32) -> f32 {
    if !yaw_deg.is_finite() {
        return 0.0;
    }
    let mut out = (((f64::from(yaw_deg) % 360.0) + 360.0) % 360.0) as f32;
    if !out.is_finite() || out >= 360.0 || out == 0.0 {
        out = 0.0;
    }
    out
}

pub(super) fn rotator_from_yaw_deg(yaw_deg: f32) -> Rotator {
    let norm = normalize_yaw_deg_0_360(yaw_deg);
    let yaw_ru = (f64::from(norm) * (65536.0 / 360.0)).round() as i32;
    Rotator::new(0, yaw_ru.rem_euclid(65536), 0)
}

pub(super) fn sanitize_fallback_spawn(target_map: &str, fallback: ([f32; 3], f32)) -> ([f32; 3], f32) {
    let loc = if fallback.0.iter().all(|c| c.is_finite()) {
        fallback.0
    } else if let Some(zone) = campaign_zone_for_map(target_map) {
        [
            zone.fallback_spawn_uu[0] as f32,
            zone.fallback_spawn_uu[1] as f32,
            zone.fallback_spawn_uu[2] as f32,
        ]
    } else {
        [0.0, 0.0, 128.0]
    };
    let yaw = normalize_yaw_deg_0_360(fallback.1);
    (loc, yaw)
}

pub(super) fn player_start_matches_token(ps: &PlacedPlayerStart, token: &str, allow_substring: bool) -> bool {
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let check = |raw: &str| -> bool {
        let leaf = raw.rsplit('.').next().unwrap_or(raw);
        let full_norm = normalize_arrival_tag(raw);
        let leaf_norm = normalize_arrival_tag(leaf);
        if full_norm == target_norm || leaf_norm == target_norm {
            return true;
        }
        allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm)
    };
    ps.tag.as_deref().is_some_and(check) || check(&ps.path)
}

pub(super) fn exit_matches_normalized_token(
    exit: &StationExitPoint,
    token: &str,
    allow_substring: bool,
) -> bool {
    if exit_matches_tag(exit, token) {
        return true;
    }
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let leaf = exit.path.rsplit('.').next().unwrap_or(&exit.path);
    let leaf_norm = normalize_arrival_tag(leaf);
    leaf_norm == target_norm
        || (allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm))
}

pub(super) fn station_matches_token_exact_or_sub(
    state: &FastTravelStationsState,
    station: &PlacedTravelStation,
    token: &str,
    allow_substring: bool,
) -> bool {
    if station_matches_identifier(station, token) {
        return true;
    }
    let target_norm = normalize_arrival_tag(strip_station_tag_prefix(token));
    if target_norm.is_empty() {
        return false;
    }
    let check = |raw: &str| -> bool {
        let leaf = raw.rsplit('.').next().unwrap_or(raw);
        let full_norm = normalize_arrival_tag(raw);
        let leaf_norm = normalize_arrival_tag(leaf);
        let leaf_no_p = strip_ascii_suffix_ignore_case(leaf, "_P")
            .map(normalize_arrival_tag)
            .unwrap_or_default();
        if full_norm == target_norm
            || leaf_norm == target_norm
            || (!leaf_no_p.is_empty() && leaf_no_p == target_norm)
        {
            return true;
        }
        allow_substring && target_norm.len() >= 6 && leaf_norm.contains(&target_norm)
    };
    if check(&station.path)
        || station.travel_definition.as_deref().is_some_and(check)
        || station.teleport_dest_path.as_deref().is_some_and(check)
    {
        return true;
    }
    if let Some(tags) = state.station_tags.get(&station.path)
        && tags.iter().any(|t| check(t))
    {
        return true;
    }
    if let Some(display) = state.station_display_names.get(&station.path)
        && check(display)
    {
        return true;
    }
    false
}

pub(super) fn pose_from_station(
    canonical_target: &str,
    station: &PlacedTravelStation,
    source: ArrivalSpawnSource,
    resolved_tag: Option<String>,
) -> Option<ArrivalSpawnPose> {
    if let Some(exit) = station.exit_points.iter().find(|e| is_finite_exit_point(e)) {
        let yaw_deg = normalize_yaw_deg_0_360(exit.yaw_deg);
        return Some(ArrivalSpawnPose {
            target_map: canonical_target.to_string(),
            location: exit.location,
            yaw_deg,
            rotation: exit.rotation,
            matched_actor_path: Some(station.path.clone()),
            matched_exit_path: Some(exit.path.clone()),
            resolved_tag,
            source,
        });
    }
    if station.location.iter().all(|c| c.is_finite()) {
        let yaw = station.yaw_deg();
        if yaw.is_finite() {
            let yaw_deg = normalize_yaw_deg_0_360(yaw);
            return Some(ArrivalSpawnPose {
                target_map: canonical_target.to_string(),
                location: station.location,
                yaw_deg,
                rotation: station.rotation,
                matched_actor_path: Some(station.path.clone()),
                matched_exit_path: None,
                resolved_tag,
                source,
            });
        }
    }
    None
}

pub(super) fn pose_from_exit(
    canonical_target: &str,
    station: &PlacedTravelStation,
    exit: &StationExitPoint,
    source: ArrivalSpawnSource,
    resolved_tag: Option<String>,
) -> ArrivalSpawnPose {
    let yaw_deg = normalize_yaw_deg_0_360(exit.yaw_deg);
    ArrivalSpawnPose {
        target_map: canonical_target.to_string(),
        location: exit.location,
        yaw_deg,
        rotation: exit.rotation,
        matched_actor_path: Some(station.path.clone()),
        matched_exit_path: Some(exit.path.clone()),
        resolved_tag,
        source,
    }
}

pub(super) fn pose_from_player_start(
    canonical_target: &str,
    ps: &PlacedPlayerStart,
    resolved_tag: Option<String>,
) -> ArrivalSpawnPose {
    let yaw_deg = normalize_yaw_deg_0_360(ps.yaw_deg);
    ArrivalSpawnPose {
        target_map: canonical_target.to_string(),
        location: ps.location,
        yaw_deg,
        rotation: ps.rotation,
        matched_actor_path: Some(ps.path.clone()),
        matched_exit_path: None,
        resolved_tag,
        source: ArrivalSpawnSource::MatchedPlayerStart,
    }
}

pub(super) fn resolve_arrival_pose_inner(
    state: &FastTravelStationsState,
    request: &ArrivalSpawnRequest,
) -> ArrivalSpawnPose {
    let canonical_target = canonicalize_portal_map_stem(&request.target_map);
    let clean_tag = request
        .arrival_tag
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));
    let clean_source = request
        .source_map
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty() && !has_unsafe_path_chars(s));

    let effective_kind = match request.travel_kind {
        ArrivalTravelKind::Auto => match clean_tag {
            Some(tag) => infer_arrival_travel_kind(tag, clean_source.is_some()),
            None if clean_source.is_some() => ArrivalTravelKind::LevelPortal,
            None => ArrivalTravelKind::Auto,
        },
        other => other,
    };

    let candidate_tokens =
        expand_arrival_candidate_tokens(&canonical_target, clean_tag, clean_source);
    let resolved_tag = clean_tag
        .map(str::to_string)
        .or_else(|| candidate_tokens.first().cloned());

    // Helper: search a station slice for matching exit tags or station identifiers (exact pass
    // first, then substring pass so exact route/station names always win).
    let search_stations = |list: &[PlacedTravelStation],
                           only_fast_travel: bool,
                           match_source: ArrivalSpawnSource|
     -> Option<ArrivalSpawnPose> {
        for allow_sub in [false, true] {
            for tok in &candidate_tokens {
                // 1. Check explicit exit-point tags on matching stations.
                for st in list {
                    if only_fast_travel && !st.kind.is_fast_travel() {
                        continue;
                    }
                    if let Some(exit) = st
                        .exit_points
                        .iter()
                        .find(|e| is_finite_exit_point(e) && exit_matches_normalized_token(e, tok, allow_sub))
                    {
                        return Some(pose_from_exit(
                            &canonical_target,
                            st,
                            exit,
                            ArrivalSpawnSource::MatchedExitTag,
                            resolved_tag.clone(),
                        ));
                    }
                }
                // 2. Check station path / TravelDefinition / TeleportDest / Tag.
                for st in list {
                    if only_fast_travel && !st.kind.is_fast_travel() {
                        continue;
                    }
                    if station_matches_token_exact_or_sub(state, st, tok, allow_sub)
                        && let Some(pose) =
                            pose_from_station(&canonical_target, st, match_source, resolved_tag.clone())
                    {
                        return Some(pose);
                    }
                }
            }
        }
        None
    };

    let search_player_starts = || -> Option<ArrivalSpawnPose> {
        for allow_sub in [false, true] {
            for tok in &candidate_tokens {
                if let Some(ps) = state
                    .player_starts
                    .iter()
                    .find(|p| p.is_finite() && player_start_matches_token(p, tok, allow_sub))
                {
                    return Some(pose_from_player_start(
                        &canonical_target,
                        ps,
                        resolved_tag.clone(),
                    ));
                }
            }
        }
        None
    };

    if !candidate_tokens.is_empty() {
        match effective_kind {
            ArrivalTravelKind::LevelPortal => {
                // 1. Prefer cooked `LevelTravelStation` arrival gateways first.
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                // 2. Next check tagged cooked `PlayerStart`s (e.g. `PlayerStartTag = SouthernShelfFromGlacial`).
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                // 3. Next check placed `stations` (in case a level travel entry or tagged exit
                //    was passed in `from_stations`).
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                // 4. For Windshear Waste -> Southern Shelf specifically, allow `LevelTravelStation_0`
                //    dock fallback if `WaterfrontToGlacial` tag wasn't set on the actor.
                let is_shelf_from_glacial = is_southern_shelf_map_name(&canonical_target)
                    && candidate_tokens.iter().any(|t| {
                        let n = normalize_arrival_tag(t);
                        n == "southernshelffromglacial" || n == "waterfronttoglacial"
                    });
                if is_shelf_from_glacial
                    && let Some(m) = state.southern_shelf_preferred_arrival_match()
                {
                    let yaw_deg = normalize_yaw_deg_0_360(m.yaw_deg);
                    return ArrivalSpawnPose {
                        target_map: canonical_target,
                        location: m.location,
                        yaw_deg,
                        rotation: rotator_from_yaw_deg(yaw_deg),
                        matched_actor_path: Some(m.station_path),
                        matched_exit_path: m.exit_point_path,
                        resolved_tag,
                        source: ArrivalSpawnSource::MatchedLevelTravelStation,
                    };
                }
            }
            ArrivalTravelKind::FastTravelStation => {
                // On `Glacial_P`, Fast Travel warps must land at Claptrap's Place (`GlacialIgloo` /
                // `FastTravelStation_0`), NOT the send-only intro cliff (`Glacial` / `FastTravelStation_2`).
                if canonical_target.eq_ignore_ascii_case("Glacial_P")
                    && let Some(igloo) = state.stations.iter().find(|st| {
                        st.kind.is_fast_travel() && station_mentions_token(st, "GlacialIgloo")
                    })
                    && let Some(pose) = pose_from_station(
                        &canonical_target,
                        igloo,
                        ArrivalSpawnSource::MatchedFastTravelStation,
                        resolved_tag.clone(),
                    )
                {
                    return pose;
                }
                // 1. Prefer interactive `TravelStationKind::FastTravel` stations first so Fast
                //    Travel warps never land at a zone-border `LevelTravelStation` dock!
                if let Some(pose) = search_stations(
                    &state.stations,
                    true,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                // 2. Next check tagged `PlayerStart`s.
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                // 3. Next check remaining stations / level-travel arrivals.
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
            }
            ArrivalTravelKind::Auto => {
                if let Some(pose) = search_stations(
                    &state.level_travel_arrivals,
                    false,
                    ArrivalSpawnSource::MatchedLevelTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.stations,
                    true,
                    ArrivalSpawnSource::MatchedFastTravelStation,
                ) {
                    return pose;
                }
                if let Some(pose) = search_player_starts() {
                    return pose;
                }
                if let Some(pose) = search_stations(
                    &state.stations,
                    false,
                    ArrivalSpawnSource::ResurrectCheckpointFallback,
                ) {
                    return pose;
                }
            }
        }
    }

    // Untagged fallback chain (never drops back to origin if a cooked spawn exists on this map).
    if clean_tag.is_none()
        && effective_kind != ArrivalTravelKind::FastTravelStation
        && is_southern_shelf_map_name(&canonical_target)
        && let Some(m) = state.southern_shelf_preferred_arrival_match()
    {
        let yaw_deg = normalize_yaw_deg_0_360(m.yaw_deg);
        return ArrivalSpawnPose {
            target_map: canonical_target,
            location: m.location,
            yaw_deg,
            rotation: rotator_from_yaw_deg(yaw_deg),
            matched_actor_path: Some(m.station_path),
            matched_exit_path: m.exit_point_path,
            resolved_tag,
            source: ArrivalSpawnSource::MatchedLevelTravelStation,
        };
    }

    if let Some(primary) = state.primary_fast_travel()
        && let Some(pose) = pose_from_station(
            &canonical_target,
            primary,
            ArrivalSpawnSource::PrimaryFastTravelFallback,
            resolved_tag.clone(),
        )
    {
        return pose;
    }

    for station in &state.stations {
        if !station.can_resurrect {
            continue;
        }
        if let Some(pose) = pose_from_station(
            &canonical_target,
            station,
            ArrivalSpawnSource::ResurrectCheckpointFallback,
            resolved_tag.clone(),
        ) {
            return pose;
        }
    }

    if let Some(ps) = state.player_starts.iter().find(|p| p.is_finite()) {
        return pose_from_player_start(&canonical_target, ps, resolved_tag);
    }

    let (fallback_loc, fallback_yaw) = sanitize_fallback_spawn(&canonical_target, request.fallback_spawn);
    ArrivalSpawnPose {
        target_map: canonical_target,
        location: fallback_loc,
        yaw_deg: fallback_yaw,
        rotation: rotator_from_yaw_deg(fallback_yaw),
        matched_actor_path: None,
        matched_exit_path: None,
        resolved_tag,
        source: ArrivalSpawnSource::CallerFallback,
    }
}

pub(super) fn is_finite_exit_point(exit: &StationExitPoint) -> bool {
    exit.location.iter().all(|c| c.is_finite()) && exit.yaw_deg.is_finite()
}

pub(super) fn token_leaf_matches(haystack: &str, needle: &str) -> bool {
    let h = haystack.trim();
    let n = needle.trim();
    if h.is_empty() || n.is_empty() {
        return false;
    }
    if h.eq_ignore_ascii_case(n) {
        return true;
    }
    let h_leaf = h.rsplit('.').next().unwrap_or(h);
    let n_leaf = n.rsplit('.').next().unwrap_or(n);
    h_leaf.eq_ignore_ascii_case(n_leaf)
}

pub(super) fn station_matches_identifier(station: &PlacedTravelStation, target_id: &str) -> bool {
    let norm_target = strip_ascii_suffix_ignore_case(target_id.trim(), "_P")
        .unwrap_or(target_id.trim());
    if token_leaf_matches(&station.path, target_id)
        || token_leaf_matches(&station.path, norm_target)
    {
        return true;
    }
    if let Some(def) = station.travel_definition.as_deref() {
        if token_leaf_matches(def, target_id) || token_leaf_matches(def, norm_target) {
            return true;
        }
    }
    if let Some(dest) = station.teleport_dest_path.as_deref() {
        if token_leaf_matches(dest, target_id) || token_leaf_matches(dest, norm_target) {
            return true;
        }
    }
    false
}

pub(super) fn exit_matches_tag(exit: &StationExitPoint, tag: &str) -> bool {
    token_leaf_matches(&exit.path, tag)
}

pub(super) fn contains_ascii_ignore_case(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

pub(super) fn is_southern_shelf_map_name(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "southernshelf_p" | "southernshelf" | "southern_shelf" | "southern_shelf_p"
    )
}

pub(super) fn is_southern_shelf_level_name(level_name: &str) -> bool {
    let trimmed = level_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    lower == "southernshelf_p"
        || lower == "southernshelf"
        || lower == "southern_shelf"
        || lower == "southern_shelf_p"
        || lower.starts_with("southernshelf_")
        || lower.starts_with("southern_shelf_")
}

pub(super) fn is_glacial_map_name(map_name: &str) -> bool {
    let trimmed = map_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    matches!(
        stem.to_ascii_lowercase().as_str(),
        "glacial_p" | "glacial" | "windshear_waste" | "windshearwaste"
    )
}

pub(super) fn is_glacial_level_name(level_name: &str) -> bool {
    let trimmed = level_name.trim();
    let stem = strip_ascii_suffix_ignore_case(trimmed, ".upk").unwrap_or(trimmed);
    let lower = stem.to_ascii_lowercase();
    is_glacial_map_name(&lower) || lower.starts_with("glacial_")
}

pub(super) fn station_mentions_token(station: &PlacedTravelStation, token: &str) -> bool {
    contains_ascii_ignore_case(&station.path, token)
        || station
            .travel_definition
            .as_deref()
            .is_some_and(|def| contains_ascii_ignore_case(def, token))
        || station
            .teleport_dest_path
            .as_deref()
            .is_some_and(|dest| contains_ascii_ignore_case(dest, token))
}

pub(super) fn station_primary_arrival_match(
    station: &PlacedTravelStation,
    exit_match_kind: ArrivalSpawnMatchKind,
) -> Option<ArrivalSpawnMatch> {
    if let Some(exit) = station.exit_points.iter().find(|e| is_finite_exit_point(e)) {
        return Some(ArrivalSpawnMatch {
            station_path: station.path.clone(),
            exit_point_path: Some(exit.path.clone()),
            location: exit.location,
            yaw_deg: exit.yaw_deg,
            matched_by: exit_match_kind,
        });
    }
    if station.location.iter().all(|c| c.is_finite()) {
        let yaw = station.yaw_deg();
        if yaw.is_finite() {
            return Some(ArrivalSpawnMatch {
                station_path: station.path.clone(),
                exit_point_path: None,
                location: station.location,
                yaw_deg: yaw,
                matched_by: ArrivalSpawnMatchKind::StationPedestalFallback,
            });
        }
    }
    None
}

/// Deterministic sorting modes for [`FastTravelNetworkState`] destination listings (`UNVERIFIED`).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FastTravelDestinationSort {
    /// Campaign progression order (`Glacial_P -> SouthernShelf_P -> Ice_P -> Sanctuary_P -> ...`),
    /// tie-breaking alphabetically by display name and station ID.
    #[default]
    StoryOrder,
    /// Sanctuary first, then alphabetical by display name (matches
    /// [`discover_installed_travel_destinations_sorted`]).
    SanctuaryFirst,
    /// Case-insensitive alphabetical by display name, then station ID and map package name.
    Alphabetical,
    /// Discovered & travelable destinations first (ordered by story rank), then locked entries.
    DiscoveredFirst,
}

/// Errors returned by [`FastTravelNetworkState::select_destination`] (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FastTravelSelectionError {
    UnsafeOrEmptyInput(String),
    UnknownDestination(String),
    UndiscoveredDestination {
        station_id: String,
        map_package_name: String,
    },
    AlreadyAtDestination {
        station_id: String,
        map_package_name: String,
    },
    NotInstalled {
        map_package_name: String,
    },
    SendOnlyStation {
        station_id: String,
    },
}

impl fmt::Display for FastTravelSelectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsafeOrEmptyInput(msg) => write!(f, "invalid fast travel input: {msg}"),
            Self::UnknownDestination(id) => write!(f, "unknown fast travel destination '{id}'"),
            Self::UndiscoveredDestination {
                station_id,
                map_package_name,
            } => write!(
                f,
                "fast travel destination '{station_id}' ({map_package_name}) has not been discovered yet"
            ),
            Self::AlreadyAtDestination {
                station_id,
                map_package_name,
            } => write!(
                f,
                "player is already at fast travel destination '{station_id}' ({map_package_name})"
            ),
            Self::NotInstalled { map_package_name } => {
                write!(f, "map package '{map_package_name}.upk' is not installed")
            }
            Self::SendOnlyStation { station_id } => {
                write!(f, "station '{station_id}' is send-only and cannot be selected as a destination")
            }
        }
    }
}

impl std::error::Error for FastTravelSelectionError {}

/// One station entry inside [`FastTravelNetworkState`] combining vertical-slice defaults,
/// runtime-discovered cooked `FastTravelStationDefinition` metadata, installation status, and
/// player discovery state (`UNVERIFIED` host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelNetworkNode {
    pub station_id: String,
    pub display_name: String,
    pub map_package_name: String,
    pub upk_path: Option<PathBuf>,
    pub story_order_rank: u16,
    pub recommended_level: u8,
    pub is_safe_hub: bool,
    pub installed: bool,
    pub discovered: bool,
    pub initially_active: bool,
    pub send_only: bool,
    pub is_current_map: bool,
}

impl FastTravelNetworkNode {
    /// Returns `true` when this node is currently selectable as a Fast Travel warp destination.
    pub const fn can_travel_to(&self, discovery_gating: bool, allow_same_map: bool) -> bool {
        self.can_travel_to_with_policy(discovery_gating, false, allow_same_map)
    }

    /// Returns `true` when this node is selectable under `strict_discovery` policy: in real BL2
    /// (`02_real_fast_travel_menu.png` + `Startup.upk`), `bInitiallyActive` only enables a station
    /// as a respawn checkpoint on entering its map and does NOT bypass Fast Travel discovery.
    pub const fn can_travel_to_with_policy(
        &self,
        discovery_gating: bool,
        strict_discovery: bool,
        allow_same_map: bool,
    ) -> bool {
        if self.send_only {
            return false;
        }
        if !allow_same_map && self.is_current_map {
            return false;
        }
        let effective_discovered = if strict_discovery {
            self.discovered || self.is_current_map
        } else {
            self.discovered || self.initially_active || self.is_current_map
        };
        if discovery_gating && !effective_discovered {
            return false;
        }
        true
    }
}

/// Stateful Fast Travel network & discovery controller supporting seamless bidirectional travel
/// across the vertical-slice spine (`Glacial_P` / Windshear Waste <-> `SouthernShelf_P` / Liar's
/// Berg <-> `Sanctuary_P` / Sanctuary) plus any cooked `FastTravelStationDefinition` stations
/// discovered at runtime (`UNVERIFIED` host stand-in; lane W1-SANCTUARY-SLICE-FT, AI-assisted
/// (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FastTravelNetworkState {
    nodes: DetMap<String, FastTravelNetworkNode>,
    discovered_maps: DetSet<String>,
    discovered_stations: DetSet<String>,
    current_map: String,
    discovery_gating_enabled: bool,
    /// When true (matching real BL2 `02_real_fast_travel_menu.png` + `Startup.upk`),
    /// `bInitiallyActive` is treated strictly as a respawn-checkpoint flag and never auto-unlocks
    /// an unvisited map for Fast Travel.
    strict_discovery_gating: bool,
    allow_same_map_warp: bool,
    sort_mode: FastTravelDestinationSort,
    revision: u64,
}

impl Default for FastTravelNetworkState {
    fn default() -> Self {
        Self::new_vertical_slice()
    }
}

impl FastTravelNetworkState {
    /// Creates a network state pre-seeded with the playable vertical-slice spine
    /// (`Glacial_P` / Windshear Waste, `SouthernShelf_P` / Liar's Berg, `Sanctuary_P` / Sanctuary).
    /// Discovery gating starts enabled with no maps discovered until [`Self::set_current_map`],
    /// [`Self::discover_map`], [`Self::discover_station`], or [`Self::unlock_vertical_slice_network`]
    /// is called.
    pub fn new_vertical_slice() -> Self {
        let mut state = Self {
            nodes: DetMap::new(),
            discovered_maps: DetSet::new(),
            discovered_stations: DetSet::new(),
            current_map: String::new(),
            discovery_gating_enabled: true,
            strict_discovery_gating: false,
            allow_same_map_warp: true,
            sort_mode: FastTravelDestinationSort::StoryOrder,
            revision: 1,
        };
        for &(station_id, display_name, map_stem) in VERTICAL_SLICE_TRAVEL_NODES {
            state.upsert_node(
                station_id,
                display_name,
                map_stem,
                None,
                false,
                false,
                false,
            );
        }
        state
    }

    /// Creates a network state pre-seeded with the full four-map opening campaign spine
    /// (`Glacial_P` / Windshear Waste, `SouthernShelf_P` / Liar's Berg, `Ice_P` / Three Horns -
    /// Divide, and `Sanctuary_P` / Sanctuary; `UNVERIFIED` host stand-in; lane WD-9).
    pub fn new_early_campaign() -> Self {
        let mut state = Self::new_vertical_slice();
        for &(station_id, display_name, map_stem) in EARLY_CAMPAIGN_TRAVEL_NODES {
            state.upsert_node(
                station_id,
                display_name,
                map_stem,
                None,
                false,
                false,
                false,
            );
        }
        state
    }

    /// Creates a four-map opening campaign network with real-BL2 strict discovery gating enabled
    /// (`02_real_fast_travel_menu.png`: cooked `bInitiallyActive` definitions stay locked for Fast
    /// Travel until explicitly discovered by proximity, save sync, or visiting their map).
    pub fn new_strict_early_campaign() -> Self {
        let mut state = Self::new_early_campaign();
        state.strict_discovery_gating = true;
        state
    }

    /// Creates a network state seeded with the vertical-slice spine, ingests cooked
    /// `FastTravelStationDefinition` exports and installed `*_P.upk` maps from `cooked_dir`
    /// (filtering non-playable menu maps) with real-BL2 strict discovery gating enabled, and marks
    /// `current_map` active & discovered.
    pub fn from_cooked_dir(cooked_dir: &Path, current_map: &str) -> Self {
        let mut state = Self::new_strict_early_campaign();
        let upk_index = scan_cooked_upk_index(cooked_dir);

        // Update installation status of pre-seeded vertical-slice nodes against `cooked_dir`.
        for node in state.nodes.values_mut() {
            if let Some((disk_stem, disk_path)) =
                lookup_upk_in_index(&node.map_package_name, &upk_index)
            {
                node.map_package_name = disk_stem;
                node.upk_path = Some(disk_path);
                node.installed = true;
            }
        }

        // Ingest raw cooked `FastTravelStationDefinition` exports from Startup / FastTravel packages.
        for def_pkg_key in ["startup", "gd_fasttravelstations_sf"] {
            if let Some((_, pkg_path)) = upk_index.get(def_pkg_key)
                && let Ok(pkg) = Package::load(pkg_path)
            {
                let defs = extract_travel_definitions_from_package(&pkg);
                state.ingest_cooked_definitions(&defs, Some(cooked_dir));
            }
        }

        // Ingest any remaining playable installed `*_P.upk` destinations.
        let installed = discover_installed_travel_destinations(cooked_dir, current_map);
        state.ingest_installed_destinations(&installed);

        if !current_map.trim().is_empty() {
            state.set_current_map(current_map);
        }
        state
    }

    fn node_key(map_package_name: &str, station_id: &str) -> String {
        format!(
            "{}::{}",
            map_package_name.to_ascii_lowercase(),
            station_id.to_ascii_lowercase()
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn upsert_node(
        &mut self,
        station_id: &str,
        display_name: &str,
        map_package_name: &str,
        upk_path: Option<PathBuf>,
        installed: bool,
        initially_active: bool,
        send_only: bool,
    ) -> bool {
        let sid = station_id.trim();
        let map_stem = normalize_map_stem_casing(map_package_name.trim());
        if sid.is_empty()
            || map_stem.is_empty()
            || !is_safe_package_stem(&map_stem)
            || has_unsafe_path_chars(sid)
            || is_non_playable_menu_map(&map_stem)
            || is_non_playable_menu_map(sid)
        {
            return false;
        }

        let profile = map_zone_profile_for(&map_stem);
        let clean_display = if !display_name.trim().is_empty() {
            display_name.trim().to_string()
        } else {
            profile.display_name.clone()
        };

        // If an entry for the exact same `(map, station)` exists, update it in place; if a generic
        // base-stem placeholder exists for the same map and a cooked station arrives, upgrade it.
        let key = Self::node_key(&map_stem, sid);
        let map_lower = map_stem.to_ascii_lowercase();
        let sid_lower = sid.to_ascii_lowercase();
        let is_current = !self.current_map.is_empty()
            && self.current_map.eq_ignore_ascii_case(&map_stem);
        let auto_unlock_initial = initially_active && !self.strict_discovery_gating;
        if auto_unlock_initial {
            self.discovered_maps.insert(map_lower.clone());
            self.discovered_stations.insert(sid_lower.clone());
            for sibling in self.nodes.values_mut() {
                if sibling.map_package_name.to_ascii_lowercase() == map_lower {
                    sibling.discovered = true;
                }
            }
        }
        let discovered = self.discovered_maps.contains(&map_lower)
            || self.discovered_stations.contains(&sid_lower)
            || auto_unlock_initial
            || is_current;

        if let Some(existing) = self.nodes.get_mut(&key) {
            if !clean_display.is_empty() {
                existing.display_name = clean_display;
            }
            if upk_path.is_some() {
                existing.upk_path = upk_path;
            }
            existing.installed |= installed;
            existing.initially_active |= initially_active;
            existing.send_only = send_only;
            existing.discovered |= discovered;
            existing.is_current_map = is_current;
        } else {
            self.nodes.insert(
                key,
                FastTravelNetworkNode {
                    station_id: sid.to_string(),
                    display_name: clean_display,
                    map_package_name: map_stem.clone(),
                    upk_path,
                    story_order_rank: map_story_order_rank(&map_stem),
                    recommended_level: profile.recommended_level,
                    is_safe_hub: profile.is_safe_hub,
                    installed,
                    discovered,
                    initially_active,
                    send_only,
                    is_current_map: is_current,
                },
            );
        }
        self.bump_revision();
        true
    }

    fn bump_revision(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }

    /// Monotonic revision bumped on any network/discovery mutation.
    pub const fn revision(&self) -> u64 {
        self.revision
    }

    /// Current canonical map package stem (empty if unset).
    pub fn current_map(&self) -> &str {
        &self.current_map
    }

    /// Whether discovery gating is enforced when selecting destinations (default `true`).
    pub const fn discovery_gating_enabled(&self) -> bool {
        self.discovery_gating_enabled
    }

    /// Enables or disables discovery gating for destination selection (`UNVERIFIED`).
    pub fn set_discovery_gating(&mut self, enabled: bool) {
        if self.discovery_gating_enabled != enabled {
            self.discovery_gating_enabled = enabled;
            self.bump_revision();
        }
    }

    /// Whether real-BL2 strict discovery gating is active (`bInitiallyActive` does NOT bypass
    /// Fast Travel discovery; `02_real_fast_travel_menu.png`).
    pub const fn strict_discovery_gating(&self) -> bool {
        self.strict_discovery_gating
    }

    /// Enables or disables real-BL2 strict discovery gating (`bInitiallyActive` treated strictly as
    /// a respawn-checkpoint flag rather than auto-unlocking Fast Travel).
    pub fn set_strict_discovery_gating(&mut self, strict: bool) {
        if self.strict_discovery_gating != strict {
            self.strict_discovery_gating = strict;
            self.bump_revision();
        }
    }

    /// Enables or disables same-map Fast Travel warps (default `true`).
    pub fn set_allow_same_map_warp(&mut self, allow: bool) {
        if self.allow_same_map_warp != allow {
            self.allow_same_map_warp = allow;
            self.bump_revision();
        }
    }

    /// Configures the default destination sort mode returned by [`Self::all_destinations`].
    pub fn set_sort_mode(&mut self, mode: FastTravelDestinationSort) {
        if self.sort_mode != mode {
            self.sort_mode = mode;
            self.bump_revision();
        }
    }

    /// Ingests runtime-extracted cooked [`ExtractedTravelDef`] definitions (`Startup.upk`,
    /// `GD_FastTravelStations_SF.upk`, or synthetic packages), resolving `.upk` availability when
    /// `cooked_dir` is provided and auto-discovering any `bInitiallyActive` stations.
    pub fn ingest_cooked_definitions(
        &mut self,
        defs: &[ExtractedTravelDef],
        cooked_dir: Option<&Path>,
    ) -> usize {
        let upk_index = cooked_dir.map(scan_cooked_upk_index);
        let mut added = 0usize;
        for def in defs {
            if is_non_playable_menu_map(&def.level_name) || is_non_playable_menu_map(&def.station_id)
            {
                continue;
            }
            let (map_stem, upk_path, installed) = match upk_index.as_ref() {
                Some(idx) => match lookup_upk_in_index(&def.level_name, idx) {
                    Some((disk_stem, disk_path)) => (disk_stem, Some(disk_path), true),
                    None => (normalize_map_stem_casing(&def.level_name), None, false),
                },
                None => (normalize_map_stem_casing(&def.level_name), None, true),
            };
            if self.upsert_node(
                &def.station_id,
                &def.display_name,
                &map_stem,
                upk_path,
                installed,
                def.initially_active,
                def.send_only,
            ) {
                added += 1;
            }
        }
        added
    }

    /// Ingests [`InstalledTravelDestination`]s discovered on disk, avoiding duplicate generic
    /// entries when a map already has a registered station node.
    pub fn ingest_installed_destinations(
        &mut self,
        destinations: &[InstalledTravelDestination],
    ) -> usize {
        let mut added = 0usize;
        for dest in destinations {
            if is_non_playable_menu_map(&dest.map_package_name)
                || is_non_playable_menu_map(&dest.station_id)
            {
                continue;
            }
            let map_lower = dest.map_package_name.to_ascii_lowercase();
            let already_has_map = self
                .nodes
                .values()
                .any(|n| n.map_package_name.to_ascii_lowercase() == map_lower);
            if already_has_map {
                // Update `upk_path` & `installed` on existing nodes for this map.
                for node in self.nodes.values_mut() {
                    if node.map_package_name.to_ascii_lowercase() == map_lower {
                        if node.upk_path.is_none() && dest.upk_path.is_some() {
                            node.upk_path = dest.upk_path.clone();
                        }
                        node.installed |= dest.installed;
                    }
                }
                continue;
            }
            if self.upsert_node(
                &dest.station_id,
                &dest.display_name,
                &dest.map_package_name,
                dest.upk_path.clone(),
                dest.installed,
                false,
                false,
            ) {
                added += 1;
            }
        }
        added
    }

    fn resolve_canonical_map(&self, raw: &str) -> Option<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return None;
        }
        // Check display names & registered node aliases first.
        if let Some(node) = self.nodes.values().find(|n| {
            n.station_id.eq_ignore_ascii_case(trimmed)
                || n.map_package_name.eq_ignore_ascii_case(trimmed)
                || n.display_name.eq_ignore_ascii_case(trimmed)
        }) {
            return Some(node.map_package_name.clone());
        }
        if let Some(spec) = lookup_known_zone_spec(trimmed) {
            return Some(spec.map_stem.to_string());
        }
        let tok = extract_safe_leaf_token(trimmed)?;
        if let Some(known) = lookup_known_station_map(tok) {
            return Some(known.to_string());
        }
        if strip_ascii_suffix_ignore_case(tok, "_P").is_some() {
            Some(normalize_map_stem_casing(tok))
        } else {
            Some(format!("{tok}_P"))
        }
    }

    /// Sets the currently loaded map and automatically marks it discovered (`UNVERIFIED`).
    pub fn set_current_map(&mut self, map_name: &str) -> bool {
        let Some(canonical) = self.resolve_canonical_map(map_name) else {
            return false;
        };
        if is_non_playable_menu_map(&canonical) {
            return false;
        }
        self.current_map = canonical.clone();
        self.discovered_maps.insert(canonical.to_ascii_lowercase());
        for node in self.nodes.values_mut() {
            let is_cur = node.map_package_name.eq_ignore_ascii_case(&canonical);
            node.is_current_map = is_cur;
            if is_cur {
                node.discovered = true;
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
            }
        }
        self.bump_revision();
        true
    }

    /// Marks a map (by canonical stem, station alias, or display name) as discovered.
    pub fn discover_map(&mut self, map_name: &str) -> bool {
        let Some(canonical) = self.resolve_canonical_map(map_name) else {
            return false;
        };
        if is_non_playable_menu_map(&canonical) {
            return false;
        }
        let map_lower = canonical.to_ascii_lowercase();
        let inserted = self.discovered_maps.insert(map_lower.clone());
        let mut touched = inserted;
        for node in self.nodes.values_mut() {
            if node.map_package_name.to_ascii_lowercase() == map_lower {
                if !node.discovered {
                    node.discovered = true;
                    touched = true;
                }
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
            }
        }
        if touched {
            self.bump_revision();
        }
        true
    }

    /// Marks a specific station identifier (or map alias) as discovered.
    pub fn discover_station(&mut self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        let mut matched_any = false;
        for node in self.nodes.values_mut() {
            if node.station_id.eq_ignore_ascii_case(trimmed)
                || node.display_name.eq_ignore_ascii_case(trimmed)
                || node.map_package_name.eq_ignore_ascii_case(trimmed)
            {
                node.discovered = true;
                self.discovered_stations
                    .insert(node.station_id.to_ascii_lowercase());
                self.discovered_maps
                    .insert(node.map_package_name.to_ascii_lowercase());
                matched_any = true;
            }
        }
        if matched_any {
            self.bump_revision();
            return true;
        }
        self.discover_map(trimmed)
    }

    /// Discovers every interactive `FastTravelStation` present in a loaded map's
    /// [`FastTravelStationsState`], returning how many stations matched (`UNVERIFIED`).
    pub fn discover_from_placed_stations(&mut self, placed: &FastTravelStationsState) -> usize {
        let mut count = 0usize;
        for station in placed.stations() {
            if !station.kind.is_fast_travel() || placed.is_station_hidden(station) {
                continue;
            }
            if let Some(def) = station.travel_definition.as_deref()
                && let Some(leaf) = def.rsplit('.').next()
                && self.discover_station(leaf)
            {
                count += 1;
                continue;
            }
            if !station.level.trim().is_empty() && self.discover_map(&station.level) {
                count += 1;
            }
        }
        count
    }

    /// Proximity auto-discovery helper: checks `placed` for interactive `FastTravelStation`
    /// actors within `radius_uu` of `player_pos`, marks newly approached stations discovered once
    /// (idempotent), unlocks them as travelable destinations in this network, and returns newly
    /// discovered station display names for HUD notifications + save persistence (`UNVERIFIED`;
    /// lane WD-9).
    pub fn discover_nearby_stations(
        &mut self,
        placed: &mut FastTravelStationsState,
        player_pos: [f32; 3],
        radius_uu: f32,
    ) -> Vec<String> {
        placed.discover_nearby_stations_into_network(player_pos, radius_uu, self)
    }

    /// Hydrates discovered stations/maps from persisted save identifiers (e.g.
    /// `PlayerSaveGame::visited_teleporters` or `CampaignSaveState::unlocked_fast_travel`,
    /// accepting `"Station_Sanctuary"` prefix as well as raw station IDs or map stems;
    /// `UNVERIFIED`; lane WD-9).
    pub fn sync_from_station_ids<I, S>(&mut self, station_ids: I)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for raw in station_ids {
            let trimmed = raw.as_ref().trim();
            if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
                continue;
            }
            let stripped = strip_station_tag_prefix(trimmed);
            if !self.discover_station(stripped) {
                let _ = self.discover_map(stripped);
            }
        }
    }

    /// Exports all discovered station identifiers in deterministic sorted order for save
    /// persistence (`UNVERIFIED`; lane WD-9).
    pub fn export_discovered_station_ids(&self) -> Vec<String> {
        let mut out: DetSet<String> = DetSet::new();
        for node in self.nodes.values() {
            let unlocked = if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
            if unlocked {
                out.insert(node.station_id.clone());
            }
        }
        out.into_iter().collect()
    }

    /// Encodes all discovered station identifiers into a deterministic line-oriented text list
    /// (`ow_ft_discovered_v1`) for lightweight save persistence (zero third-party crates).
    pub fn encode_discovered_stations_text(&self) -> String {
        let mut out = String::from("ow_ft_discovered_v1\n");
        for id in self.export_discovered_station_ids() {
            out.push_str(&id);
            out.push('\n');
        }
        out
    }

    /// Decodes a line-oriented discovered-station list produced by
    /// [`Self::encode_discovered_stations_text`], skipping blank/unsafe lines and returning how
    /// many stations were hydrated cleanly.
    pub fn decode_discovered_stations_text(&mut self, text: &str) -> usize {
        if text.len() > MAX_CARRYOVER_TEXT_BYTES {
            return 0;
        }
        let mut count = 0usize;
        for (idx, line) in text.lines().take(MAX_CARRYOVER_LIST_ITEMS + 4).enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty()
                || (idx == 0 && trimmed == "ow_ft_discovered_v1")
                || has_unsafe_path_chars(trimmed)
            {
                continue;
            }
            let stripped = strip_station_tag_prefix(trimmed);
            if self.discover_station(stripped) || self.discover_map(stripped) {
                count += 1;
            }
        }
        count
    }

    /// Explicitly locks a destination station/map (clearing its discovered flag unless it is the
    /// current map), returning `true` if any node changed state.
    pub fn lock_destination(&mut self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        let canonical = self.resolve_canonical_map(trimmed);
        let mut changed = false;
        for node in self.nodes.values_mut() {
            let matches = node.station_id.eq_ignore_ascii_case(trimmed)
                || node.display_name.eq_ignore_ascii_case(trimmed)
                || node.map_package_name.eq_ignore_ascii_case(trimmed)
                || canonical
                    .as_deref()
                    .is_some_and(|c| node.map_package_name.eq_ignore_ascii_case(c));
            if matches && !node.is_current_map {
                if node.discovered || node.initially_active {
                    node.discovered = false;
                    if self.strict_discovery_gating {
                        // In strict mode `initially_active` already doesn't bypass discovery.
                    } else {
                        node.initially_active = false;
                    }
                    changed = true;
                }
                self.discovered_stations
                    .remove(&node.station_id.to_ascii_lowercase());
                self.discovered_maps
                    .remove(&node.map_package_name.to_ascii_lowercase());
            }
        }
        if changed {
            self.bump_revision();
        }
        changed
    }

    pub(super) fn unlock_discovered_station_entry(
        &mut self,
        canonical_id: &str,
        display_name: &str,
        map_hint: &str,
    ) {
        let map_stem = self
            .resolve_canonical_map(canonical_id)
            .or_else(|| self.resolve_canonical_map(map_hint))
            .unwrap_or_else(|| canonicalize_portal_map_stem(map_hint));
        let already_present = self.nodes.values().any(|n| {
            n.station_id.eq_ignore_ascii_case(canonical_id)
                || n.map_package_name.eq_ignore_ascii_case(&map_stem)
        });
        if !already_present && is_safe_package_stem(&map_stem) {
            let _ = self.upsert_node(
                canonical_id,
                display_name,
                &map_stem,
                None,
                true,
                false,
                false,
            );
        }
        let _ = self.discover_station(canonical_id);
        let _ = self.discover_map(&map_stem);
    }

    /// Returns `true` when `station_id_or_map` has been discovered (respecting
    /// [`Self::strict_discovery_gating`] so `bInitiallyActive` does not bypass Fast Travel
    /// discovery in strict BL2 mode).
    pub fn is_discovered(&self, station_id_or_map: &str) -> bool {
        let trimmed = station_id_or_map.trim();
        if trimmed.is_empty() || has_unsafe_path_chars(trimmed) {
            return false;
        }
        if let Some(node) = self.find_node(trimmed) {
            return if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
        }
        if let Some(canonical) = self.resolve_canonical_map(trimmed) {
            return self.discovered_maps.contains(&canonical.to_ascii_lowercase());
        }
        false
    }

    /// Unlocks all three playable vertical-slice hubs (`Glacial_P`, `SouthernShelf_P`,
    /// `Sanctuary_P`) for seamless bidirectional round-trip travel (`UNVERIFIED`).
    pub fn unlock_vertical_slice_network(&mut self) {
        for &(_, _, map_stem) in VERTICAL_SLICE_TRAVEL_NODES {
            self.discover_map(map_stem);
        }
    }

    /// Hydrates discovered maps from a [`CampaignTravelCarryover`] bundle.
    pub fn sync_from_carryover(&mut self, carryover: &CampaignTravelCarryover) {
        for zone in &carryover.discovered_zones {
            let _ = self.discover_map(zone);
        }
    }

    /// Exports all discovered canonical map stems into a [`CampaignTravelCarryover`] bundle.
    pub fn export_to_carryover(&self, carryover: &mut CampaignTravelCarryover) {
        for node in self.nodes.values() {
            let unlocked = if self.strict_discovery_gating {
                node.discovered || node.is_current_map
            } else {
                node.discovered || node.initially_active || node.is_current_map
            };
            if unlocked {
                carryover.mark_zone_discovered(node.map_package_name.clone());
            }
        }
    }

    fn find_node(&self, query: &str) -> Option<&FastTravelNetworkNode> {
        let q = query.trim();
        if q.is_empty() || has_unsafe_path_chars(q) {
            return None;
        }
        // 1. Exact station_id or display_name match.
        if let Some(node) = self
            .nodes
            .values()
            .find(|n| n.station_id.eq_ignore_ascii_case(q) || n.display_name.eq_ignore_ascii_case(q))
        {
            return Some(node);
        }
        // 2. Canonical map match (handles aliases like "Windshear Waste", "LiarsBerg", "Sanctuary").
        let canonical = self.resolve_canonical_map(q)?;
        self.nodes
            .values()
            .find(|n| !n.send_only && n.map_package_name.eq_ignore_ascii_case(&canonical))
            .or_else(|| {
                self.nodes
                    .values()
                    .find(|n| n.map_package_name.eq_ignore_ascii_case(&canonical))
            })
    }

    /// Returns all non-send-only destinations sorted deterministically according to `mode`.
    pub fn destinations_sorted(&self, mode: FastTravelDestinationSort) -> Vec<FastTravelNetworkNode> {
        let mut out: Vec<FastTravelNetworkNode> = self
            .nodes
            .values()
            .filter(|n| !n.send_only)
            .cloned()
            .collect();
        sort_network_nodes(
            &mut out,
            mode,
            self.discovery_gating_enabled,
            self.strict_discovery_gating,
            self.allow_same_map_warp,
        );
        out
    }

    /// Returns only destinations currently unlocked & travelable under active gating rules.
    pub fn unlocked_destinations_sorted(
        &self,
        mode: FastTravelDestinationSort,
    ) -> Vec<FastTravelNetworkNode> {
        let mut out: Vec<FastTravelNetworkNode> = self
            .nodes
            .values()
            .filter(|n| {
                n.can_travel_to_with_policy(
                    self.discovery_gating_enabled,
                    self.strict_discovery_gating,
                    self.allow_same_map_warp,
                )
            })
            .cloned()
            .collect();
        sort_network_nodes(
            &mut out,
            mode,
            self.discovery_gating_enabled,
            self.strict_discovery_gating,
            self.allow_same_map_warp,
        );
        out
    }

    /// Returns all non-send-only destinations using [`Self::sort_mode`].
    pub fn all_destinations(&self) -> Vec<FastTravelNetworkNode> {
        self.destinations_sorted(self.sort_mode)
    }

    /// Validates discovery gating, send-only rules, same-map policy, and installation status,
    /// returning a ready [`MapTransitionRequest`] for seamless bidirectional map travel
    /// (`UNVERIFIED` host stand-in).
    pub fn select_destination(
        &self,
        target_station_or_map: &str,
        cooked_dir: Option<&Path>,
    ) -> Result<MapTransitionRequest, FastTravelSelectionError> {
        let trimmed = target_station_or_map.trim();
        if trimmed.is_empty() {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "destination is empty".to_string(),
            ));
        }
        if has_unsafe_path_chars(trimmed) {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "destination contains forbidden traversal or path separator characters".to_string(),
            ));
        }

        let node = self
            .find_node(trimmed)
            .ok_or_else(|| FastTravelSelectionError::UnknownDestination(trimmed.to_string()))?;

        if node.send_only {
            return Err(FastTravelSelectionError::SendOnlyStation {
                station_id: node.station_id.clone(),
            });
        }

        let is_same_map = !self.current_map.is_empty()
            && self
                .current_map
                .eq_ignore_ascii_case(&node.map_package_name);
        if is_same_map && !self.allow_same_map_warp {
            return Err(FastTravelSelectionError::AlreadyAtDestination {
                station_id: node.station_id.clone(),
                map_package_name: node.map_package_name.clone(),
            });
        }

        let effectively_discovered = if self.strict_discovery_gating {
            node.discovered || is_same_map
        } else {
            node.discovered || node.initially_active || is_same_map
        };
        if self.discovery_gating_enabled && !effectively_discovered {
            return Err(FastTravelSelectionError::UndiscoveredDestination {
                station_id: node.station_id.clone(),
                map_package_name: node.map_package_name.clone(),
            });
        }

        let target_upk_path = if let Some(dir) = cooked_dir {
            if is_same_map {
                find_installed_upk_in_dir(dir, &node.map_package_name)
                    .map(|(_, p)| p)
                    .unwrap_or_else(|| dir.join(format!("{}.upk", node.map_package_name)))
            } else {
                let Some((_, disk_path)) = find_installed_upk_in_dir(dir, &node.map_package_name)
                    .filter(|(_, p)| p.is_file() && p.parent() == Some(dir))
                else {
                    return Err(FastTravelSelectionError::NotInstalled {
                        map_package_name: node.map_package_name.clone(),
                    });
                };
                disk_path
            }
        } else {
            node.upk_path
                .clone()
                .unwrap_or_else(|| PathBuf::from(format!("{}.upk", node.map_package_name)))
        };

        Ok(MapTransitionRequest {
            target_map_name: node.map_package_name.clone(),
            target_station_id: node.station_id.clone(),
            target_display_name: node.display_name.clone(),
            target_upk_path,
            is_same_map,
        })
    }
}

/// Discovery-gated companion to [`plan_fast_travel_transition`]: prevents traveling to any locked,
/// undiscovered, or send-only destination unless discovered inside `network`, while validating
/// path safety and on-disk `.upk` installation under `cooked_dir` (`UNVERIFIED` host guard).
pub fn plan_fast_travel_transition_checked(
    network: &FastTravelNetworkState,
    current_map: &str,
    location_id: &str,
    outpost_name: &str,
    cooked_dir: &Path,
) -> Result<MapTransitionRequest, FastTravelSelectionError> {
    if current_map.trim().is_empty()
        || (location_id.trim().is_empty() && outpost_name.trim().is_empty())
    {
        return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
            "current map or destination is empty".to_string(),
        ));
    }
    if has_unsafe_path_chars(current_map)
        || has_unsafe_path_chars(location_id)
        || has_unsafe_path_chars(outpost_name)
    {
        return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
            "fast travel path contains forbidden traversal or separator characters".to_string(),
        ));
    }

    let query = extract_safe_leaf_token(location_id)
        .or_else(|| extract_safe_leaf_token(outpost_name))
        .unwrap_or_else(|| {
            if !location_id.trim().is_empty() {
                location_id.trim()
            } else {
                outpost_name.trim()
            }
        });
    let mut req = network.select_destination(query, Some(cooked_dir))?;
    // Re-evaluate `is_same_map` against the explicit `current_map` argument in case `network`
    // hasn't called `set_current_map` yet.
    if let Some(cur_tok) = extract_safe_leaf_token(current_map)
        && let Some((cur_canon, _)) = resolve_tokens_to_map_package(cur_tok, None, Some(cooked_dir))
    {
        req.is_same_map = req.target_map_name.eq_ignore_ascii_case(&cur_canon);
    }
    Ok(req)
}

pub(super) fn sort_network_nodes(
    nodes: &mut [FastTravelNetworkNode],
    mode: FastTravelDestinationSort,
    discovery_gating: bool,
    strict_discovery: bool,
    allow_same_map: bool,
) {
    let alpha_cmp = |a: &FastTravelNetworkNode, b: &FastTravelNetworkNode| {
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
    };

    match mode {
        FastTravelDestinationSort::StoryOrder => {
            nodes.sort_by(|a, b| {
                a.story_order_rank
                    .cmp(&b.story_order_rank)
                    .then_with(|| alpha_cmp(a, b))
            });
        }
        FastTravelDestinationSort::SanctuaryFirst => {
            nodes.sort_by(|a, b| {
                let a_sanc = a.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
                let b_sanc = b.map_package_name.eq_ignore_ascii_case("Sanctuary_P");
                b_sanc.cmp(&a_sanc).then_with(|| alpha_cmp(a, b))
            });
        }
        FastTravelDestinationSort::Alphabetical => {
            nodes.sort_by(alpha_cmp);
        }
        FastTravelDestinationSort::DiscoveredFirst => {
            nodes.sort_by(|a, b| {
                let a_ok =
                    a.can_travel_to_with_policy(discovery_gating, strict_discovery, allow_same_map);
                let b_ok =
                    b.can_travel_to_with_policy(discovery_gating, strict_discovery, allow_same_map);
                b_ok.cmp(&a_ok)
                    .then_with(|| a.story_order_rank.cmp(&b.story_order_rank))
                    .then_with(|| alpha_cmp(a, b))
            });
        }
    }
}

/// High-level phase of a Fast Travel station activation and warp sequence (`UNVERIFIED` host
/// stand-in; lane W1-SANCTUARY-SLICE-FT).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FastTravelStationPhase {
    Dormant,
    Deploying,
    MenuOpen,
    Countdown,
    Warping,
    ReadyToLoad,
    Arriving,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum StationActivationInner {
    Dormant,
    Deploying {
        station_path: String,
        elapsed_s: f32,
        duration_s: f32,
    },
    MenuOpen {
        station_path: String,
    },
    Countdown {
        station_path: String,
        elapsed_s: f32,
        duration_s: f32,
        warp_duration_s: f32,
        request: MapTransitionRequest,
    },
    WarpActive {
        station_path: Option<String>,
    },
}

/// Stateful Fast Travel station activation & warp timing controller coordinating pedestal wing
/// deploy, interactive menu open, cancellable pre-warp countdown, Hyperion blue warp tunnel
/// ([`FastTravelWarpState::WarpTunnelIn`]), ready-to-load handoff, and post-arrival materialization
/// flash (`UNVERIFIED` host stand-in; lane W1-SANCTUARY-SLICE-FT, AI-assisted (Antigravity / Gemini 4 Neon)).
#[derive(Debug, Clone, PartialEq)]
pub struct FastTravelActivationState {
    inner: StationActivationInner,
    warp: FastTravelWarpState,
}

impl Default for FastTravelActivationState {
    fn default() -> Self {
        Self::new()
    }
}

pub(super) fn sanitize_station_duration(duration_s: f32, fallback: f32) -> f32 {
    if duration_s.is_finite() && duration_s > 0.0 {
        duration_s.min(MAX_STATION_TIMING_SECS)
    } else {
        fallback
    }
}

impl FastTravelActivationState {
    /// Creates a dormant station activation state.
    pub fn new() -> Self {
        Self {
            inner: StationActivationInner::Dormant,
            warp: FastTravelWarpState::Idle,
        }
    }

    /// Current high-level station activation / warp phase.
    pub fn phase(&self) -> FastTravelStationPhase {
        match &self.inner {
            StationActivationInner::Dormant => FastTravelStationPhase::Dormant,
            StationActivationInner::Deploying { .. } => FastTravelStationPhase::Deploying,
            StationActivationInner::MenuOpen { .. } => FastTravelStationPhase::MenuOpen,
            StationActivationInner::Countdown { .. } => FastTravelStationPhase::Countdown,
            StationActivationInner::WarpActive { .. } => match self.warp {
                FastTravelWarpState::WarpTunnelIn { .. } => FastTravelStationPhase::Warping,
                FastTravelWarpState::ReadyToLoad { .. } => FastTravelStationPhase::ReadyToLoad,
                FastTravelWarpState::ArrivalFlash { .. } => FastTravelStationPhase::Arriving,
                FastTravelWarpState::Idle => FastTravelStationPhase::Dormant,
            },
        }
    }

    /// Station path currently deploying, open, counting down, or warping, if any.
    pub fn active_station_path(&self) -> Option<&str> {
        match &self.inner {
            StationActivationInner::Dormant => None,
            StationActivationInner::Deploying { station_path, .. }
            | StationActivationInner::MenuOpen { station_path }
            | StationActivationInner::Countdown { station_path, .. } => Some(station_path.as_str()),
            StationActivationInner::WarpActive { station_path } => station_path.as_deref(),
        }
    }

    /// Underlying [`FastTravelWarpState`] for overlay/renderer handoff.
    pub const fn warp_state(&self) -> &FastTravelWarpState {
        &self.warp
    }

    /// True while player input should be locked during tunnel warp or map reload handoff.
    pub fn is_input_locked(&self) -> bool {
        matches!(
            self.phase(),
            FastTravelStationPhase::Warping | FastTravelStationPhase::ReadyToLoad
        )
    }

    /// Begins deploying a Fast Travel station pedestal (`Dormant -> Deploying -> MenuOpen`).
    /// Ignored while a warp tunnel or reload is already locked in.
    pub fn begin_deploy(&mut self, station_path: impl Into<String>, duration_s: f32) -> bool {
        if self.is_input_locked() {
            return false;
        }
        let path = station_path.into();
        if path.trim().is_empty() {
            return false;
        }
        let safe_dur = sanitize_station_duration(duration_s, DEFAULT_STATION_DEPLOY_SECS);
        self.warp.cancel();
        self.inner = StationActivationInner::Deploying {
            station_path: path,
            elapsed_s: 0.0,
            duration_s: safe_dur,
        };
        true
    }

    /// Immediately opens the Fast Travel station menu (`MenuOpen`), bypassing deploy animation.
    pub fn open_menu(&mut self, station_path: impl Into<String>) -> bool {
        if self.is_input_locked() {
            return false;
        }
        let path = station_path.into();
        if path.trim().is_empty() {
            return false;
        }
        self.warp.cancel();
        self.inner = StationActivationInner::MenuOpen { station_path: path };
        true
    }

    /// Confirms a destination from `MenuOpen` (or `Deploying`), starting a cancellable pre-warp
    /// countdown before entering [`FastTravelWarpState::WarpTunnelIn`].
    ///
    /// If `countdown_s == 0.0`, enters [`FastTravelWarpState::WarpTunnelIn`] immediately.
    pub fn confirm_destination(
        &mut self,
        request: MapTransitionRequest,
        countdown_s: f32,
        warp_duration_s: f32,
    ) -> bool {
        let station_path = match &self.inner {
            StationActivationInner::MenuOpen { station_path }
            | StationActivationInner::Deploying { station_path, .. } => station_path.clone(),
            _ => return false,
        };
        let safe_warp = sanitize_station_duration(warp_duration_s, DEFAULT_WARP_TUNNEL_IN_SECS);
        if countdown_s.is_finite() && countdown_s == 0.0 {
            self.warp.start_warp(request, safe_warp);
            self.inner = StationActivationInner::WarpActive {
                station_path: Some(station_path),
            };
            return true;
        }
        let safe_cd =
            sanitize_station_duration(countdown_s, DEFAULT_STATION_WARP_COUNTDOWN_SECS);
        self.inner = StationActivationInner::Countdown {
            station_path,
            elapsed_s: 0.0,
            duration_s: safe_cd,
            warp_duration_s: safe_warp,
            request,
        };
        true
    }

    /// Validates `target_station_or_map` against `network` (refusing locked/undiscovered,
    /// send-only, or un-installed targets) and only begins the pre-warp countdown/warp tunnel if
    /// discovery gating permits travel (`UNVERIFIED` host guard).
    pub fn confirm_destination_checked(
        &mut self,
        network: &FastTravelNetworkState,
        target_station_or_map: &str,
        cooked_dir: Option<&Path>,
        countdown_s: f32,
        warp_duration_s: f32,
    ) -> Result<MapTransitionRequest, FastTravelSelectionError> {
        let req = network.select_destination(target_station_or_map, cooked_dir)?;
        if !self.confirm_destination(req.clone(), countdown_s, warp_duration_s) {
            return Err(FastTravelSelectionError::UnsafeOrEmptyInput(
                "fast travel station menu is not open".to_string(),
            ));
        }
        Ok(req)
    }

    /// Cancels an active pre-warp countdown and returns cleanly to [`FastTravelStationPhase::MenuOpen`].
    /// Returns `false` if not in `Countdown` (once `Warping` begins, cancellation is disallowed).
    pub fn cancel_countdown(&mut self) -> bool {
        let station_path = match &self.inner {
            StationActivationInner::Countdown { station_path, .. } => station_path.clone(),
            _ => return false,
        };
        self.inner = StationActivationInner::MenuOpen { station_path };
        true
    }

    /// Closes the station menu or deploy animation back to [`FastTravelStationPhase::Dormant`].
    /// Returns `false` if a warp tunnel is already locked in.
    pub fn close_menu(&mut self) -> bool {
        if self.is_input_locked() {
            return false;
        }
        self.warp.cancel();
        self.inner = StationActivationInner::Dormant;
        true
    }

    /// Hard-resets any phase (including active warp) back to [`FastTravelStationPhase::Dormant`].
    pub fn cancel_all(&mut self) {
        self.warp.cancel();
        self.inner = StationActivationInner::Dormant;
    }

    /// Starts the post-arrival materialization flash fade-out in the destination map.
    pub fn begin_arrival_flash(&mut self, duration_s: f32) {
        let safe_dur = sanitize_station_duration(duration_s, DEFAULT_WARP_ARRIVAL_FLASH_SECS);
        self.warp.begin_arrival_flash(safe_dur);
        self.inner = StationActivationInner::WarpActive { station_path: None };
    }

    /// Advances active deploy, countdown, warp tunnel, or arrival flash timers by `dt_s` seconds
    /// (NaN/Inf/non-positive `dt_s` safely ignored).
    pub fn advance(&mut self, dt_s: f32) {
        if !dt_s.is_finite() || dt_s <= 0.0 {
            return;
        }
        let step_dt = dt_s.min(MAX_STATION_TIMING_SECS);
        let prev = std::mem::replace(&mut self.inner, StationActivationInner::Dormant);
        match prev {
            StationActivationInner::Dormant => {
                self.inner = StationActivationInner::Dormant;
            }
            StationActivationInner::Deploying {
                station_path,
                elapsed_s,
                duration_s,
            } => {
                let safe_dur = sanitize_station_duration(duration_s, DEFAULT_STATION_DEPLOY_SECS);
                let safe_el = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_el + step_dt;
                if !next.is_finite() || next >= safe_dur {
                    self.inner = StationActivationInner::MenuOpen { station_path };
                } else {
                    self.inner = StationActivationInner::Deploying {
                        station_path,
                        elapsed_s: next,
                        duration_s: safe_dur,
                    };
                }
            }
            StationActivationInner::MenuOpen { station_path } => {
                self.inner = StationActivationInner::MenuOpen { station_path };
            }
            StationActivationInner::Countdown {
                station_path,
                elapsed_s,
                duration_s,
                warp_duration_s,
                request,
            } => {
                let safe_dur =
                    sanitize_station_duration(duration_s, DEFAULT_STATION_WARP_COUNTDOWN_SECS);
                let safe_el = if elapsed_s.is_finite() && elapsed_s >= 0.0 {
                    elapsed_s
                } else {
                    0.0
                };
                let next = safe_el + step_dt;
                if !next.is_finite() || next >= safe_dur {
                    let overflow = (next - safe_dur).max(0.0);
                    let safe_warp =
                        sanitize_station_duration(warp_duration_s, DEFAULT_WARP_TUNNEL_IN_SECS);
                    self.warp.start_warp(request, safe_warp);
                    if overflow > 0.0 {
                        self.warp.advance(overflow);
                    }
                    self.inner = StationActivationInner::WarpActive {
                        station_path: Some(station_path),
                    };
                } else {
                    self.inner = StationActivationInner::Countdown {
                        station_path,
                        elapsed_s: next,
                        duration_s: safe_dur,
                        warp_duration_s,
                        request,
                    };
                }
            }
            StationActivationInner::WarpActive { station_path } => {
                self.warp.advance(step_dt);
                if self.warp.is_idle() {
                    self.inner = StationActivationInner::Dormant;
                } else {
                    self.inner = StationActivationInner::WarpActive { station_path };
                }
            }
        }
    }

    /// Consumes the ready [`MapTransitionRequest`] once the warp tunnel completes, resetting to
    /// [`FastTravelStationPhase::Dormant`].
    pub fn take_ready_request(&mut self) -> Option<MapTransitionRequest> {
        let req = self.warp.take_ready_request()?;
        self.inner = StationActivationInner::Dormant;
        Some(req)
    }

    /// Clamped `[0.0, 1.0]` wing/hologram deploy progress (`1.0` when `MenuOpen`/`Countdown`/`Warping`).
    pub fn deploy_progress(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Dormant => 0.0,
            StationActivationInner::Deploying {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*elapsed_s / *duration_s).clamp(0.0, 1.0)
            }
            StationActivationInner::MenuOpen { .. }
            | StationActivationInner::Countdown { .. }
            | StationActivationInner::WarpActive { .. } => 1.0,
        }
    }

    /// Clamped `[0.0, 1.0]` countdown progress during [`FastTravelStationPhase::Countdown`].
    pub fn countdown_progress(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Countdown {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*elapsed_s / *duration_s).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    /// Remaining seconds in [`FastTravelStationPhase::Countdown`] (`0.0` outside countdown).
    pub fn countdown_remaining_secs(&self) -> f32 {
        match &self.inner {
            StationActivationInner::Countdown {
                elapsed_s,
                duration_s,
                ..
            } => {
                if !elapsed_s.is_finite() || !duration_s.is_finite() || *duration_s <= 0.0 {
                    return 0.0;
                }
                (*duration_s - *elapsed_s).max(0.0)
            }
            _ => 0.0,
        }
    }

    /// Blue Fast Travel warp tunnel opacity `[0.0, 1.0]` (NaN-safe).
    pub fn tunnel_alpha(&self) -> f32 {
        self.warp.tunnel_alpha()
    }

    /// Post-arrival materialization flash opacity `[0.0, 1.0]` (NaN-safe).
    pub fn arrival_flash_alpha(&self) -> f32 {
        self.warp.arrival_flash_alpha()
    }
}

