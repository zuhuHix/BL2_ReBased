//! Owner: lane FIX-FIRE-TO-HIT. The held weapon's steps of `--combat-run`: `weapon:<file>` and `fire:<pawn>`.
//! AI-assisted (Claude Code). Decision 2026-11-19-06.
//!
//! The C++ run has neither step (it has the scripted `hit`), so both behave the same in the two parity modes; what
//! differs by mode is the hit chain they feed (`crate::hit`, `crate::damage`).
//!
//! - **`weapon:<file>`**: a weapon file (`ow_items::data::parse_weapon_spec`, the format of `ow-host --weapon`; it
//!   names game objects, so keep it under ignored `local/`; the path is everything after the first `:`) is built with
//!   W4-STATS (`ow_items::stats::instantiate_stats`) in the run's own VM at the file's level, then held
//!   ([`Run::hold_weapon`]). Result: the weapon's path, `damage` (its `InstantHitDamage`), `projectiles`, the fire
//!   mode 0 `source`, `damage_type` and `impact`, the firing mode and its `fire_type`.
//! - **[`Run::hold_weapon`]**: the script's fire mode 0 setup (`crate::hit::shot::initialize_fire_mode`) and the
//!   firing mode (`crate::hit::shot::firing_mode`). Tests hold an invented weapon this way.
//! - **`fire:<pawn>`**: one shot of the held weapon at pawn `<pawn>`: `crate::hit::shot::shot` (its `NotYet`s stop
//!   the step), then the player's hit with the shot's damage, damage class, damage type, impact definition and the
//!   weapon as causer: the `hit` step's chain and bookkeeping, with rows `fire.<class>.L<level>.<n>.arriving`,
//!   `.applied` and `.health_after` counted apart from the `hit` rows. It needs a player (`player:` or `maya:`) and a
//!   held weapon. The shot always reaches the pawn: aim, spread, range and the bullet's flight are not modelled
//!   (`crate::hit::shot`, "Not modelled").

use std::fmt::Write as _;

use ow_attr::api::EvalCx;
use ow_core::{DetMap, ParityMode};
use ow_core::fmt::{fmt_g, json_quote};
use ow_items::ItemError;
use ow_items::data::{WeaponSlot, parse_weapon_spec, weapon_definition_data};
use ow_items::stats::instantiate_stats;
use ow_object::ids::ObjRef;
use ow_vm::error::VmError;

use super::Run;
use crate::hit::access::{array, error, get, integer, label_of, number, object_of, path_of};
use crate::hit::shot::{self, FIRE_TYPES, ImpactRecord, WeaponParts};
use crate::hit::{self, HitReport};
use super::player;

/// An `ow-items` error as the step's error: a `NotYet` stays one.
fn item_error(e: ItemError) -> VmError {
    match e {
        ItemError::NotYet(n) => VmError::NotYet(n),
        other => error(format!("combat-run: the weapon: {other}")),
    }
}

impl Run {
    /// Holds `weapon` (a `WillowWeapon` instance) built from `parts` as the player's weapon (module documentation).
    pub fn hold_weapon(&mut self, weapon: ObjRef, parts: &WeaponParts) -> Result<(), VmError> {
        let vm = &mut self.world.vm;
        shot::initialize_fire_mode(vm, weapon, parts)?;
        let mode = shot::firing_mode(vm, parts)?;
        self.held = Some((weapon, mode));
        Ok(())
    }

    /// The `weapon:<file>` step (module documentation).
    pub(super) fn weapon_step(&mut self, parts: &[&str]) -> Result<String, VmError> {
        if parts.len() < 2 || parts[1..].join(":").is_empty() {
            return Err(error("combat-run: weapon:<weapon file>"));
        }
        let file = parts[1..].join(":");
        let text = std::fs::read_to_string(&file)
            .map_err(|e| error(format!("combat-run: the weapon file {file}: {e}")))?;
        let spec = parse_weapon_spec(&text).map_err(|e| error(format!("combat-run: {e}")))?;
        let data = weapon_definition_data(&spec).map_err(item_error)?;
        let sys = self.world.vm.attrs.clone();
        let weapon = {
            let mut cx = EvalCx::new(&mut self.world.vm);
            instantiate_stats(&data, spec.level, &sys, &mut cx, &DetMap::new())
                .map_err(item_error)?
                .object
        };
        let vm = &mut self.world.vm;
        let weapon_type = hit::stock_object(vm, data.definition.as_str())?;
        let mut part = |slot: WeaponSlot| -> Result<Option<ObjRef>, VmError> {
            match data.weapon_part(slot) {
                Ok(Some(p)) => Ok(Some(hit::stock_object(vm, p.as_str())?)),
                Ok(None) => Ok(None),
                Err(e) => Err(error(format!("combat-run: the weapon: {e}"))),
            }
        };
        let parts = WeaponParts::new(weapon_type, part(WeaponSlot::Elemental)?, part(WeaponSlot::Barrel)?);
        self.hold_weapon(weapon, &parts)?;
        self.weapon_json(weapon)
    }

    /// The held weapon's report: its numbers and fire mode 0's objects.
    fn weapon_json(&mut self, weapon: ObjRef) -> Result<String, VmError> {
        let mode = self.held.and_then(|(_, m)| m);
        let vm = &mut self.world.vm;
        let damage = get(vm, weapon, "InstantHitDamage")?.map_or(0.0, |v| number(&v));
        let projectiles = get(vm, weapon, "ProjectilesPerShot")?.map_or(0, |v| integer(&v));
        let first = |vm: &mut ow_vm::api::Vm, name: &str| -> Result<String, VmError> {
            let items = array(vm, weapon, name)?;
            Ok(match items.first() {
                Some(ow_object::value::Value::Class(Some(c))) => vm
                    .space
                    .classes
                    .get_layout(*c)
                    .map(|l| l.path().to_string())
                    .unwrap_or_default(),
                Some(v) => path_of(vm, object_of(v)),
                None => String::new(),
            })
        };
        let source = first(vm, "InstantHitDamageTypes")?;
        let damage_type = first(vm, "InstantHitDamageTypeDefinitions")?;
        let impact = first(vm, "InstantHitImpactDefinitions")?;
        let fire_type = match mode {
            Some(m) => {
                let m = crate::hit::access::loaded(vm, m)?;
                let k = get(vm, m, "FireType")?.map_or(0, |v| integer(&v));
                usize::try_from(k)
                    .ok()
                    .and_then(|i| FIRE_TYPES.get(i))
                    .map_or_else(|| k.to_string(), |n| (*n).to_string())
            }
            None => String::new(),
        };
        let mut out = String::new();
        let _ = write!(
            out,
            "{{\"weapon\":{},\"damage\":{},\"projectiles\":{projectiles},\"source\":{},\"damage_type\":{},\
             \"impact\":{},\"firing_mode\":{},\"fire_type\":{}}}",
            json_quote(&label_of(vm, Some(weapon))),
            fmt_g(damage, 6),
            json_quote(&source),
            json_quote(&damage_type),
            json_quote(&impact),
            json_quote(&path_of(vm, mode)),
            json_quote(&fire_type),
        );
        Ok(out)
    }

    /// The `fire:<pawn>` step (module documentation).
    pub(super) fn fire(&mut self, parts: &[&str]) -> Result<String, VmError> {
        if parts.len() != 2 {
            return Err(error("combat-run: fire:<pawn>"));
        }
        if self.players.is_empty() && self.bridge.is_none() {
            return Err(error(
                "combat-run: a shot needs a player (the step player:<level> or maya:<level>) first",
            ));
        }
        let Some((weapon, mode)) = self.held else {
            return Err(error(
                "combat-run: a shot needs a held weapon (the step weapon:<file>) first",
            ));
        };
        let index = self.pawn(parts[1])?;
        if self.world.vm.parity == ParityMode::Reference {
            let s = shot::shot(&mut self.world.vm, weapon, mode)?;
            return self.player_hit(
                index,
                s.damage,
                super::DamageTypeOf::Object(s.damage_type),
                s.source,
                s.parts,
                "fire",
            );
        }
        // Off (Sol r1 finding 1 + Sol r2 findings 2, 3, 5): route `fire:<pawn>` through the full Off multi-pellet /
        // no-firing-mode / HitScan trace-before-damage / ImpactResponses + RunBehaviorsForImpact pipeline.
        let mode = match mode {
            Some(m) => Some(crate::hit::access::loaded(&mut self.world.vm, m)?),
            None => None,
        };
        let target_pawn = self.pawns[index].enemy.pawn;
        let bridge = self.bridge.clone();
        let (shooter_controller, shooter_pawn) = match &bridge {
            Some(b) => (b.player_controller(), self.bridge_pawn(&**b)?),
            None => (self.players[0].controller, self.players[0].pawn),
        };
        // Sol r2 finding 2: resolve `IDamageSurface` table and build typed harness `HitInfo` + `ImpactInfo` payload
        // when the fixture/cooked packages declare them, so parameterized `GetDamageSurfaceTypeFromHit` and impact
        // behaviors receive typed hit data instead of `None`.
        let harness_impact = harness_impact_record(&mut self.world.vm, target_pawn)?;
        struct PelletRecord {
            regular: Option<Result<HitReport, VmError>>,
            kills: Vec<crate::xp::Kill>,
            drops: Vec<crate::loot::LootDrop>,
            pool_before: f32,
            pool_after: f32,
            level_before: i32,
        }
        let mut pellet_records: Vec<PelletRecord> = Vec::new();
        let current_regular: std::cell::RefCell<Option<(Result<HitReport, VmError>, f32, i32)>> =
            std::cell::RefCell::new(None);
        let mut drops_cursor = self.drops_seen;
        let mut kills_cursor = self.kills_seen;
        let mut pellet_pool_before = match &bridge {
            Some(b) => (b.experience_pool(), b.player_level(&self.world.vm)?),
            None => (0.0, 0),
        };
        // Sol r3 finding 2: snapshot pre-shot state counters so a later-pellet `StepLimit` after any committed write,
        // kill, loot drop, RNG draw, or load latches `CombatState.partial_commit_stop` at the shot boundary.
        let pre_writes = self.world.vm.space.heap.committed_writes();
        let pre_draws = self.world.vm.rng.draws();
        let pre_loads = self.world.vm.defs.load_transitions() + self.world.vm.class_code_loads();
        let pre_kills = hit::with_state(&self.world.vm, |st| st.kills.len()).unwrap_or(self.kills_seen);
        let pre_drops = crate::loot::drop_count(&self.world.vm).unwrap_or(self.drops_seen);

        let fired_res = shot::fire_instant_shot_with_after(
            &mut self.world.vm,
            weapon,
            mode,
            Some(shooter_pawn),
            Some(weapon),
            Some(shooter_controller),
            None,
            |_vm, _pellet_idx| Ok(Some(harness_impact.clone())),
            |vm, _pellet_idx, s| {
                let (pool_before, level_before) = match &bridge {
                    Some(b) => (b.experience_pool(), b.player_level(vm)?),
                    None => (0.0, 0),
                };
                let res = match &bridge {
                    Some(_) => player::with_player_pawn(vm, shooter_controller, shooter_pawn, |vm, _| {
                        hit::hit_with(
                            vm,
                            target_pawn,
                            Some(shooter_controller),
                            s.damage,
                            s.damage_type,
                            Some(s.source),
                            s.parts,
                        )
                    }),
                    None => hit::hit_with(
                        vm,
                        target_pawn,
                        Some(shooter_controller),
                        s.damage,
                        s.damage_type,
                        Some(s.source),
                        s.parts,
                    ),
                };
                // Sol r2 finding 3: propagate any latched terminal combat stop (e.g. `StepLimit`) IMMEDIATELY before
                // impact behaviors or additional pellets can run, even for bridged runs!
                if let Some(stop) = hit::partial_commit_stop(vm) {
                    return Err(stop);
                }
                let entry_res = match res {
                    Ok(report) => Ok(report),
                    Err(VmError::NotYet(n)) => return Err(VmError::NotYet(n)),
                    Err(e @ VmError::StepLimit) => return Err(e),
                    Err(e) if bridge.is_some() => Err(e),
                    Err(e) => return Err(e),
                };
                *current_regular.borrow_mut() = Some((entry_res, pool_before, level_before));
                Ok(())
            },
            |vm, _pellet_idx, _outcome| {
                // Sol r2 finding 5 + Sol r3 finding 3: drain kills & loot right AFTER each pellet's full impact
                // dispatch (regular damage + `OnAnyImpact` + `ImpactResponses[idx].Behaviors`), including pellets
                // whose impact response set `bDisableRegularBulletDamage = true`.
                let _ = crate::loot::observe_off_drop(vm, target_pawn)?;
                let pellet_drops = crate::loot::drops_from(vm, drops_cursor)?;
                drops_cursor += pellet_drops.len();
                let pellet_kills = hit::with_state(vm, |st| {
                    st.kills.get(kills_cursor..).map(<[crate::xp::Kill]>::to_vec).unwrap_or_default()
                })?;
                kills_cursor += pellet_kills.len();
                let (pool_after, level_after) = match &bridge {
                    Some(b) => (b.experience_pool(), b.player_level(vm)?),
                    None => (0.0, 0),
                };
                let (regular, pool_before, level_before) = match current_regular.borrow_mut().take() {
                    Some((r, pb, lb)) => (Some(r), pb, lb),
                    None => (None, pellet_pool_before.0, pellet_pool_before.1),
                };
                pellet_pool_before = (pool_after, level_after);
                pellet_records.push(PelletRecord {
                    regular,
                    kills: pellet_kills,
                    drops: pellet_drops,
                    pool_before,
                    pool_after,
                    level_before,
                });
                Ok(())
            },
        );
        let fired = match fired_res {
            Ok(f) => f,
            Err(e) => {
                // Sol r3 finding 2: if a later pellet (or post-write step) hits `StepLimit` after combat state has
                // already changed, latch the original `StepLimit` on `CombatState.partial_commit_stop` so `Run::apply`
                // latches its sticky stop, skips the scripted snapshot, and blocks later steps.
                let state_changed = self.world.vm.space.heap.committed_writes() != pre_writes
                    || self.world.vm.rng.draws() != pre_draws
                    || (self.world.vm.defs.load_transitions() + self.world.vm.class_code_loads()) != pre_loads
                    || hit::with_state(&self.world.vm, |st| st.kills.len() != pre_kills).unwrap_or(false)
                    || crate::loot::drop_count(&self.world.vm).unwrap_or(pre_drops) != pre_drops
                    || !pellet_records.is_empty();
                if matches!(e, VmError::StepLimit) && state_changed {
                    let _ = hit::with_state(&self.world.vm, |st| {
                        if st.partial_commit_stop.is_none() {
                            st.partial_commit_stop = Some(e.clone());
                        }
                    });
                }
                return Err(e);
            }
        };
        self.check_partial_commit_stop()?;
        self.drops_seen = drops_cursor;
        self.kills_seen = kills_cursor;
        if fired.pellets_fired == 0 {
            return Ok(r#"{"pellets":0}"#.to_string());
        }
        let mut last_json: Option<String> = None;
        let mut last_loot_json: Option<String> = None;
        let mut last_had_loot = false;
        for entry in pellet_records {
            if let Some(regular_res) = entry.regular {
                let report = match regular_res {
                    Ok(r) => r,
                    Err(e) => {
                        self.script_error(&e);
                        HitReport::default()
                    }
                };
                let (json, loot_json) = self.record_player_hit_with(
                    index,
                    report,
                    &entry.kills,
                    &entry.drops,
                    entry.pool_before,
                    entry.pool_after,
                    entry.level_before,
                    "fire",
                )?;
                last_had_loot = loot_json.is_some();
                if loot_json.is_some() {
                    last_loot_json = loot_json;
                }
                last_json = Some(json);
            } else {
                let loot_json = self.record_impact_only_pellet(
                    index,
                    &entry.kills,
                    &entry.drops,
                    entry.pool_before,
                    entry.pool_after,
                    entry.level_before,
                    "fire",
                )?;
                if loot_json.is_some() {
                    last_had_loot = false;
                    last_loot_json = loot_json;
                }
            }
        }
        if let Some(mut json) = last_json {
            // Retain the last pellet's loot JSON in the fire result if an earlier pellet dropped loot and the final
            // pellet hit an already-dead pawn without dropping new loot.
            if !last_had_loot && let Some(loot) = last_loot_json {
                json.pop();
                let _ = write!(json, ",\"loot\":{loot}}}");
            }
            Ok(json)
        } else {
            let batches: usize = fired.outcomes.iter().map(|o| o.behavior_batches_run).sum();
            let mut json = format!(
                r#"{{"pellets":{},"regular_damage_applied":false,"behavior_batches_run":{batches}}}"#,
                fired.pellets_fired
            );
            if let Some(loot) = last_loot_json {
                json.pop();
                let _ = write!(json, ",\"loot\":{loot}}}");
            }
            Ok(json)
        }
    }
}

/// Builds a typed harness [`ImpactRecord`] for `fire:<pawn>` (Sol r2 finding 2): resolves `WillowGame.IDamageSurface`
/// when present, instantiates `HitInfo` matching `GetDamageSurfaceTypeFromHit`'s parameter struct (or
/// `Engine.Actor.TraceHitInfo`), and instantiates `ImpactInfo` matching `BehaviorParameterUnion.ImpactInfoData` (or
/// `Engine.Weapon.ImpactInfo`) with `HitActor = target_pawn` and `HitInfo` populated.
fn harness_impact_record(vm: &mut ow_vm::api::Vm, target_pawn: ObjRef) -> Result<ImpactRecord, VmError> {
    use ow_object::layout::PropKind;
    use ow_object::value::Value;

    let (target_class, target_state) = {
        let obj = vm.space.heap.get(target_pawn)?;
        (obj.class, obj.state)
    };
    if let Ok(iface) = vm.find_class("WillowGame.IDamageSurface") {
        let _ = vm.implements_checked(target_class, iface)?;
    }

    let mut hit_info_ty = None;
    if let Some(f) = vm.find_method(target_class, "GetDamageSurfaceTypeFromHit", target_state)?
        && let Some(PropKind::Struct(ty)) = vm.function(f).and_then(|d| d.params.first()).map(|p| &p.kind)
    {
        hit_info_ty = Some(*ty);
    }
    if hit_info_ty.is_none() {
        hit_info_ty = vm.space.classes.struct_by_path("Engine.Actor.TraceHitInfo");
    }
    let mut hit_info = match hit_info_ty {
        Some(ty) => Some(
            vm.space
                .classes
                .struct_defaults(ty)
                .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?,
        ),
        None => None,
    };

    let mut impact_ty = None;
    if let Ok(run_fn) = vm.find_function("Engine.BehaviorBase.RunBehaviors")
        && let Some(PropKind::Struct(event_ty)) = vm.function(run_fn).and_then(|d| d.params.get(4)).map(|p| &p.kind)
        && let Some(ev_layout) = vm.space.classes.struct_layout(*event_ty)
        && let Some((_, params_decl)) = vm.space.names.find("Parameters").and_then(|id| ev_layout.field(id))
        && let PropKind::Array(inner) = &params_decl.kind
        && let PropKind::Struct(union_ty) = **inner
        && let Some(u_layout) = vm.space.classes.struct_layout(union_ty)
        && let Some((_, imp_decl)) = vm.space.names.find("ImpactInfoData").and_then(|id| u_layout.field(id))
        && let PropKind::Struct(ty) = imp_decl.kind
    {
        impact_ty = Some(ty);
    }
    if impact_ty.is_none() {
        impact_ty = vm.space.classes.struct_by_path("Engine.Weapon.ImpactInfo");
    }

    let impact_value = match impact_ty {
        Some(ty) => {
            let mut val = vm
                .space
                .classes
                .struct_defaults(ty)
                .map_err(|e| VmError::from(ow_object::heap::HeapError::Layout(e)))?;
            if let Some(layout) = vm.space.classes.struct_layout(ty).cloned() {
                if let Some((idx, decl)) = vm.space.names.find("HitActor").and_then(|id| layout.field(id))
                    && matches!(decl.kind, PropKind::Object { .. })
                    && let Some(s) = val.struct_mut()
                    && let Some(slot) = s.fields.get_mut(idx as usize)
                {
                    *slot = Value::Object(Some(target_pawn));
                }
                if let Some((idx, decl)) = vm.space.names.find("HitInfo").and_then(|id| layout.field(id))
                    && let PropKind::Struct(expected_hi_ty) = decl.kind
                {
                    if let Some(ref hi) = hit_info {
                        if hi.as_struct().is_some_and(|s| s.ty == expected_hi_ty)
                            && let Some(s) = val.struct_mut()
                            && let Some(slot) = s.fields.get_mut(idx as usize)
                        {
                            *slot = hi.clone();
                        }
                    } else if let Some(default_hi) = val.as_struct().and_then(|s| s.fields.get(idx as usize)).cloned() {
                        hit_info = Some(default_hi);
                    }
                }
            }
            Some(val)
        }
        None => None,
    };

    Ok(ImpactRecord::new(Some(target_pawn), hit_info, impact_value))
}

#[cfg(test)]
mod tests;
