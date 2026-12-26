use super::*;


/// Traces a world line-of-sight segment from `from` to `to` against `world` using a small 1 uu capsule probe
/// (so both convex hull brushes and zero-thickness `Brush::from_triangle` walls/cliffs block sightlines cleanly).
/// Returns `false` if non-finite, starting inside solid geometry, or occluded at `fraction < AI_LOS_OCCLUDED_FRACTION`
/// (`0.98`; HOST STAND-IN, UNVERIFIED in game).
pub fn has_line_of_sight_world(world: &CollisionWorld, from: V3, to: V3) -> bool {
    if !from.iter().chain(to.iter()).all(|c| c.is_finite()) {
        return false;
    }
    let hit = world.trace(&AI_LOS_PROBE_SHAPE, from, to);
    if hit.start_solid {
        return false;
    }
    !(hit.blocked() && hit.fraction < AI_LOS_OCCLUDED_FRACTION)
}

/// Computes ballistic launch velocity `(vx, vy, vz)` and flight duration `T` solving parabolic flight under
/// downward gravity `gravity_uu_s2` from `origin` to `target` over
/// `T = clamp(dist / nominal_speed_uu_s, 0.35, 1.8)` with `vz = (dz + 0.5 * g * T * T) / T`
/// (HOST STAND-IN, UNVERIFIED in game).
///
/// Returns `None` for non-finite inputs, `nominal_speed_uu_s <= 0.0`, `gravity_uu_s2 < 0.0`, or coincident
/// endpoints (`dist < 1e-3`).
pub fn solve_ballistic_velocity(
    origin: [f64; 3],
    target: [f64; 3],
    nominal_speed_uu_s: f64,
    gravity_uu_s2: f64,
) -> Option<([f64; 3], f64)> {
    if !origin.iter().chain(target.iter()).all(|c| c.is_finite())
        || !nominal_speed_uu_s.is_finite()
        || nominal_speed_uu_s <= 0.0
        || !gravity_uu_s2.is_finite()
        || gravity_uu_s2 < 0.0
    {
        return None;
    }
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let dz = target[2] - origin[2];
    let dist = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !dist.is_finite() || dist < 1e-3 {
        return None;
    }
    let t_flight = (dist / nominal_speed_uu_s).clamp(
        f64::from(BOULDER_MIN_FLIGHT_TIME_SEC),
        f64::from(BOULDER_MAX_FLIGHT_TIME_SEC),
    );
    let vx = dx / t_flight;
    let vy = dy / t_flight;
    let vz = (dz + 0.5 * gravity_uu_s2 * t_flight * t_flight) / t_flight;
    let vel = [vx, vy, vz];
    if vel.iter().all(|c| c.is_finite()) && t_flight.is_finite() {
        Some((vel, t_flight))
    } else {
        None
    }
}

/// Returns `true` when a target at 3D distance `dist_3d_uu` with collision cylinder radius `target_radius_uu`
/// satisfies BL2's live-confirmed close-proximity threat condition `dist_3d - radius < 768.0`
/// (`AI_AWARENESS_LIVE.md` sec 0 & 8: `GD_Globals.General.Globals.AICloseThreatRadius`).
pub fn is_within_bl2_close_threat(dist_3d_uu: f64, target_radius_uu: f64) -> bool {
    if !dist_3d_uu.is_finite() || dist_3d_uu < 0.0 || !target_radius_uu.is_finite() || target_radius_uu < 0.0 {
        return false;
    }
    (dist_3d_uu - target_radius_uu).max(0.0) < BL2_AI_CLOSE_THREAT_RADIUS_UU
}

/// Evaluates the live-confirmed BL2 Phaselock hover bob target Z at `elapsed_sec` after lift completion:
/// `lift_end_z + 30.0 * sin(elapsed_sec * 0.5 * PI)` (`REALGAME_GROUND_TRUTH.md`, `0.001 uu` RMS over 435 frames).
pub fn phaselock_bob_target_z(lift_end_z: f64, elapsed_sec: f64) -> f64 {
    if !lift_end_z.is_finite() || !elapsed_sec.is_finite() {
        return lift_end_z;
    }
    lift_end_z + BL2_PHASELOCK_BOB_AMPLITUDE_UU * sin_f64(elapsed_sec * BL2_PHASELOCK_BOB_FREQ_RAD_PER_SEC)
}

/// Evaluates one frame of BL2's live-confirmed Phaselock vertical bob smoothing `VInterpTo(current_z, target_z, dt, 1.0)`
/// (`REALGAME_GROUND_TRUTH.md`, `0.001 uu` RMS over 435 frames).
pub fn phaselock_bob_vinterp(current_z: f64, target_z: f64, dt_sec: f64) -> f64 {
    if !current_z.is_finite() || !target_z.is_finite() || !dt_sec.is_finite() || dt_sec <= 0.0 {
        return current_z;
    }
    let alpha = (dt_sec * BL2_PHASELOCK_BOB_INTERP_SPEED).clamp(0.0, 1.0);
    current_z + (target_z - current_z) * alpha
}

/// Result of BL2's fixed-speed custom-gravity trajectory solver (`NATIVE_AI_LEAP_THROW.md` sec 3.2 & 4.2;
/// read from `Borderlands2.exe` / `WillowGame.upk`; UNVERIFIED live).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bl2FixedSpeedArc {
    /// Launch velocity `(vx, vy, vz)` (uu/s) with fixed magnitude `speed_uu_s`.
    pub initial_velocity: [f64; 3],
    /// Exact horizontal flight duration `d_horiz / v_horiz` (seconds).
    pub flight_time_sec: f64,
    /// Solved downward gravity magnitude (uu/s^2, positive downward) landing the arc on `target`.
    pub gravity_uu_s2: f64,
    /// Equivalent UE3 custom gravity scale `gravity_uu_s2 / 1000.0`.
    pub custom_gravity_scale: f64,
    /// Launch elevation angle (radians), clamped to `[1 deg, 85 deg]`.
    pub launch_angle_rad: f64,
    /// Peak height above `origin[2]` reached along the arc (uu; `d_horiz * tan(angle) / 4` on flat ground).
    pub apex_height_above_origin_uu: f64,
}

/// Solves BL2's fixed-speed, custom-gravity ballistic arc used by Bullymong leaps (`Action_LeapAtTarget`) and
/// thrown ice rocks (`Behavior_AIThrowProjectileAtTarget`):
/// - `angle = elev + angle_pct * (PI/2 - elev)`, clamped to `[1 deg, 85 deg]`;
/// - `v_horiz = speed * cos(angle)`, `v_vert = speed * sin(angle)`;
/// - `t = d_horiz / v_horiz`;
/// - `g_down = -2 * (dz - t * v_vert) / t^2`, `custom_gravity_scale = g_down / 1000`.
///
/// Read from `Borderlands2.exe` & `WillowGame.upk` (`NATIVE_AI_LEAP_THROW.md` sec 3.2 & 4.2; UNVERIFIED live).
pub fn solve_bl2_fixed_speed_arc(
    origin: [f64; 3],
    target: [f64; 3],
    speed_uu_s: f64,
    angle_pct: f64,
) -> Option<Bl2FixedSpeedArc> {
    if !origin.iter().chain(target.iter()).all(|c| c.is_finite())
        || !speed_uu_s.is_finite()
        || speed_uu_s <= 1.0
        || !angle_pct.is_finite()
        || angle_pct <= 0.0
        || angle_pct >= 1.0
    {
        return None;
    }
    let dx = target[0] - origin[0];
    let dy = target[1] - origin[1];
    let dz = target[2] - origin[2];
    let d_horiz = sqrt_f64(dx * dx + dy * dy);
    if !d_horiz.is_finite() || d_horiz < 1.0 {
        return None;
    }
    let elev = atan2_f64(dz, d_horiz);
    let min_rad = std::f64::consts::PI / 180.0;
    let max_rad = 85.0 * (std::f64::consts::PI / 180.0);
    let launch_angle_rad = (elev + angle_pct * (std::f64::consts::FRAC_PI_2 - elev)).clamp(min_rad, max_rad);
    let v_horiz = speed_uu_s * cos_f64(launch_angle_rad);
    let v_vert = speed_uu_s * sin_f64(launch_angle_rad);
    if !v_horiz.is_finite() || v_horiz <= 1e-3 || !v_vert.is_finite() {
        return None;
    }
    let flight_time_sec = d_horiz / v_horiz;
    if !flight_time_sec.is_finite() || flight_time_sec <= 1e-4 {
        return None;
    }
    let gravity_uu_s2 = -2.0 * (dz - flight_time_sec * v_vert) / (flight_time_sec * flight_time_sec);
    if !gravity_uu_s2.is_finite() || gravity_uu_s2 <= 1e-3 {
        return None;
    }
    let ux = dx / d_horiz;
    let uy = dy / d_horiz;
    let initial_velocity = [ux * v_horiz, uy * v_horiz, v_vert];
    let apex_height_above_origin_uu = if v_vert > 0.0 {
        (v_vert * v_vert) / (2.0 * gravity_uu_s2)
    } else {
        0.0
    };
    if !initial_velocity.iter().all(|c| c.is_finite()) || !apex_height_above_origin_uu.is_finite() {
        return None;
    }
    Some(Bl2FixedSpeedArc {
        initial_velocity,
        flight_time_sec,
        gravity_uu_s2,
        custom_gravity_scale: gravity_uu_s2 / 1000.0,
        launch_angle_rad,
        apex_height_above_origin_uu,
    })
}

/// Probes downward for a walkable floor surface Z beneath `(pos[0], pos[1])` using a thin center-line probe
/// (`radius = 0, half_height = 8`) followed by a character-footprint probe (`radius = 24, half_height = 8`)
/// so both box brushes and zero-thickness `Brush::from_triangle` terrain meshes register cleanly (HOST STAND-IN, UNVERIFIED).
pub(super) fn probe_walkable_floor_z(
    world: &CollisionWorld,
    pos: V3,
    half_height: f64,
    probe_up: f64,
    probe_down: f64,
) -> Option<(f64, V3)> {
    if !pos.iter().all(|c| c.is_finite()) || world.brushes().is_empty() {
        return None;
    }
    const PROBE_HH: f64 = 8.0;
    const PROBES: [Shape; 2] = [
        Shape::Cylinder { radius: 0.0, half_height: PROBE_HH },
        Shape::Cylinder { radius: 24.0, half_height: PROBE_HH },
    ];
    let x = pos[0];
    let y = pos[1];
    let z = pos[2];
    for probe in &PROBES {
        // Choose a ceiling-safe start Z: trace upward from current Z if clear, else lift above floor surface.
        let start_z = if !world.trace(probe, [x, y, z], [x, y, z]).start_solid {
            let up = world.trace(probe, [x, y, z], [x, y, z + probe_up]);
            up.end[2]
        } else {
            let mut found = None;
            for lift in [half_height + PROBE_HH, 2.0 * half_height + PROBE_HH] {
                let cand = [x, y, z + lift];
                if !world.trace(probe, cand, cand).start_solid {
                    found = Some(cand[2]);
                    break;
                }
            }
            match found {
                Some(sz) => sz,
                None => continue,
            }
        };
        let end_z = z - half_height - probe_down;
        if end_z >= start_z {
            continue;
        }
        let tr = world.trace(probe, [x, y, start_z], [x, y, end_z]);
        if !tr.start_solid
            && tr.blocked()
            && tr.end[2].is_finite()
            && tr.normal[2].is_finite()
            && tr.normal[2] >= AI_WALKABLE_FLOOR_Z
        {
            let floor_surface_z = tr.end[2] - PROBE_HH;
            if floor_surface_z.is_finite() {
                return Some((floor_surface_z, tr.normal));
            }
        }
    }
    None
}

/// Computes a non-penetrating standing centre Z on a walkable floor surface for `shape` (exact on both flat
/// floors and sloped ramps; HOST STAND-IN, UNVERIFIED in game).
pub(super) fn resting_center_on_floor(world: &CollisionWorld, shape: &Shape, x: f64, y: f64, floor_surface_z: f64) -> Option<V3> {
    let hh = shape.half_height();
    let flat_cand = [x, y, floor_surface_z + hh + SKIN];
    if !world.trace(shape, flat_cand, flat_cand).start_solid {
        return Some(flat_cand);
    }
    // On a tilted ramp, the cylinder rim reaches lower than its centre; sweep shape downward from above the ramp.
    let radius = shape.extent()[0];
    let lift_z = floor_surface_z + hh + radius + 16.0;
    let start = [x, y, lift_z];
    if !world.trace(shape, start, start).start_solid {
        let down = world.trace(shape, start, [x, y, floor_surface_z]);
        if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
            return Some(down.end);
        }
    }
    None
}

/// Clamps a solved Bullymong/ground-enemy leap arc to strict physical safety bounds:
/// - gravity `>= AI_GRAVITY_UU_S2` (`980 uu/s^2`),
/// - airborne duration `<= MAX_BULLYMONG_LEAP_AIRBORNE_SEC` (`1.35 s`),
/// - peak apex `<= MAX_BULLYMONG_LEAP_APEX_UU` (`220 uu`) above launch floor `origin[2]`.
///
/// Guarantees a leaping enemy can never fly unboundedly into the sky on long or uphill arcs
/// (HOST STAND-IN guardrail, UNVERIFIED in game).
pub(super) fn clamp_leap_arc_to_physical_bounds(
    origin: [f64; 3],
    target: [f64; 3],
    arc: Bl2FixedSpeedArc,
) -> ([f64; 3], f64, f32) {
    if !origin.iter().all(|c| c.is_finite())
        || !target.iter().all(|c| c.is_finite())
        || !arc.flight_time_sec.is_finite()
        || !arc.gravity_uu_s2.is_finite()
        || !arc.initial_velocity.iter().all(|c| c.is_finite())
    {
        return ([0.0, 0.0, 0.0], AI_GRAVITY_UU_S2, 0.18);
    }
    let max_t_for_apex = sqrt_f64((8.0 * MAX_BULLYMONG_LEAP_APEX_UU) / AI_GRAVITY_UU_S2);
    let max_t = max_t_for_apex.min(f64::from(MAX_BULLYMONG_LEAP_AIRBORNE_SEC));
    let mut t = arc.flight_time_sec.clamp(0.18, max_t);
    let mut vx = arc.initial_velocity[0];
    let mut vy = arc.initial_velocity[1];
    let mut g = arc.gravity_uu_s2.max(AI_GRAVITY_UU_S2);
    let dz = (target[2] - origin[2]).clamp(-AI_GROUND_RECOVERY_DOWN_UU, MAX_BULLYMONG_LEAP_APEX_UU * 0.90);

    // Re-solve vertical velocity for `(dz, t, g)` and cap apex strictly to `<= MAX_BULLYMONG_LEAP_APEX_UU`.
    let mut vz = (dz / t) + 0.5 * g * t;
    let apex = if vz > 0.0 { (vz * vz) / (2.0 * g) } else { 0.0 };
    if apex > MAX_BULLYMONG_LEAP_APEX_UU {
        // Compute the exact gravity `g_cap >= AI_GRAVITY_UU_S2` keeping apex <= MAX_BULLYMONG_LEAP_APEX_UU.
        let target_apex = MAX_BULLYMONG_LEAP_APEX_UU;
        let flat_g = (8.0 * target_apex) / (t * t);
        if flat_g >= AI_GRAVITY_UU_S2 {
            g = flat_g;
            vz = ((dz / t) + 0.5 * g * t).min(sqrt_f64(2.0 * g * target_apex));
        } else {
            g = AI_GRAVITY_UU_S2;
            t = t.min(max_t_for_apex);
            vz = ((dz / t) + 0.5 * g * t).min(sqrt_f64(2.0 * g * target_apex));
        }
    }

    // Keep horizontal launch speed finite and sane if flight time was clamped.
    let h_speed = sqrt_f64(vx * vx + vy * vy);
    if !h_speed.is_finite() {
        vx = 0.0;
        vy = 0.0;
    } else if h_speed > BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S {
        let scale = BL2_BULLYMONG_LEAP_SPEED_ADULT_UU_S / h_speed;
        vx *= scale;
        vy *= scale;
    }
    if !(vx.is_finite() && vy.is_finite() && vz.is_finite() && g.is_finite() && t.is_finite()) {
        return ([0.0, 0.0, 0.0], AI_GRAVITY_UU_S2, 0.18);
    }
    ([vx, vy, vz], g, t as f32)
}

/// Sweeps a leaping enemy cleanly down onto the nearest walkable floor on leap timeout/wall-stall,
/// falling back to `fallback_grounded_z` only when no floor brush exists beneath it (HOST STAND-IN, UNVERIFIED).
pub(super) fn ground_after_leap_timeout(
    world: &CollisionWorld,
    shape: &Shape,
    pos: V3,
    fallback_grounded_z: f64,
) -> V3 {
    let down = world.trace(shape, pos, [pos[0], pos[1], pos[2] - AI_GROUND_RECOVERY_DOWN_UU]);
    if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
        return down.end;
    }
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, AI_MAX_STEP_HEIGHT_UU, AI_GROUND_RECOVERY_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return grounded;
    }
    [pos[0], pos[1], pos[2].min(fallback_grounded_z)]
}

/// Grounds a newly spawned enemy location onto walkable collision geometry if present (HOST STAND-IN, UNVERIFIED).
pub(super) fn ground_spawn_point(world: &CollisionWorld, shape: &Shape, loc: V3) -> V3 {
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, loc, hh, 256.0, 2048.0)
        && let Some(grounded) = resting_center_on_floor(world, shape, loc[0], loc[1], floor_z)
    {
        return grounded;
    }
    ensure_enemy_floor_clearance(world, shape, loc)
}

/// Lifts a pawn sitting flush on or embedded in a floor brush onto the standing skin margin without teleporting
/// through walls or ceilings (HOST STAND-IN, UNVERIFIED in game).
pub(super) fn ensure_enemy_floor_clearance(world: &CollisionWorld, shape: &Shape, pos: V3) -> V3 {
    if !world.trace(shape, pos, pos).start_solid {
        return pos;
    }
    let skin_lift = [pos[0], pos[1], pos[2] + 2.0 * SKIN];
    if !world.trace(shape, skin_lift, skin_lift).start_solid {
        return skin_lift;
    }
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, 48.0, AI_GROUND_RECOVERY_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return grounded;
    }
    pos
}

/// Traces downward from a grounded enemy's position by [`AI_FLOOR_SNAP_DOWN_UU`] to keep it seated on terrain,
/// slopes, and descending stairs (HOST STAND-IN, UNVERIFIED in game).
pub(super) fn snap_grounded_enemy_to_floor(world: &CollisionWorld, shape: &Shape, pos: V3) -> Option<V3> {
    if world.brushes().is_empty() {
        return None;
    }
    let down = world.trace(shape, pos, [pos[0], pos[1], pos[2] - AI_FLOOR_SNAP_DOWN_UU]);
    if !down.start_solid && down.blocked() && down.normal[2] >= AI_WALKABLE_FLOOR_Z {
        return Some(down.end);
    }
    // Also retry with the thin/footprint floor probe when the cylinder grazed a steep edge or started flush.
    let hh = shape.half_height();
    if let Some((floor_z, _)) = probe_walkable_floor_z(world, pos, hh, 48.0, AI_FLOOR_SNAP_DOWN_UU)
        && let Some(grounded) = resting_center_on_floor(world, shape, pos[0], pos[1], floor_z)
    {
        return Some(grounded);
    }
    None
}

/// Attempts a bounded stair/curb step-up (`AI_MAX_STEP_HEIGHT_UU`) over a blocking riser onto a walkable floor
/// (HOST STAND-IN, UNVERIFIED in game). Returns `Some((new_pos, remaining_after_over))` on success.
pub(super) fn try_enemy_step_up(world: &CollisionWorld, shape: &Shape, pos: V3, across_xy: [f64; 2]) -> Option<(V3, V3)> {
    let across_len = sqrt_f64(across_xy[0] * across_xy[0] + across_xy[1] * across_xy[1]);
    if across_len <= 1e-6 {
        return None;
    }
    let up = world.trace(shape, pos, [pos[0], pos[1], pos[2] + AI_MAX_STEP_HEIGHT_UU]);
    if up.start_solid {
        return None;
    }
    let lifted = up.end[2] - pos[2];
    if lifted <= SKIN {
        return None;
    }
    let over = world.trace(
        shape,
        up.end,
        [up.end[0] + across_xy[0], up.end[1] + across_xy[1], up.end[2]],
    );
    if over.start_solid {
        return None;
    }
    let moved_xy = dist_2d(up.end, over.end);
    if moved_xy < 0.25 * across_len.min(1.0) {
        return None;
    }
    let down = world.trace(
        shape,
        over.end,
        [over.end[0], over.end[1], over.end[2] - lifted - 2.0 * SKIN],
    );
    if down.start_solid || !down.blocked() || down.normal[2] < AI_WALKABLE_FLOOR_Z {
        return None;
    }
    let rem_frac = (1.0 - over.fraction).max(0.0);
    let rem = if over.blocked() && rem_frac > 1e-6 {
        // Project remaining move along the upper wall normal hit during `over`.
        let n_len = sqrt_f64(over.normal[0] * over.normal[0] + over.normal[1] * over.normal[1]);
        if n_len > 1e-6 {
            let nx = over.normal[0] / n_len;
            let ny = over.normal[1] / n_len;
            let lx = across_xy[0] * rem_frac;
            let ly = across_xy[1] * rem_frac;
            let into = lx * nx + ly * ny;
            if into < 0.0 {
                [lx - nx * into, ly - ny * into, 0.0]
            } else {
                [lx, ly, 0.0]
            }
        } else {
            [0.0; 3]
        }
    } else {
        [0.0; 3]
    };
    Some((down.end, rem))
}

/// Sweeps an enemy collision cylinder horizontally through `world` with ramp deflection, stair step-up, and up
/// to 2 wall-slide iterations along hit normals (HOST STAND-IN, UNVERIFIED in game).
/// Returns `(final_pos, hit_wall)`.
pub(super) fn move_enemy_horizontal_with_slide(
    world: &CollisionWorld,
    shape: &Shape,
    start: V3,
    delta_xy: [f64; 2],
) -> (V3, bool) {
    if !start.iter().all(|c| c.is_finite())
        || !delta_xy[0].is_finite()
        || !delta_xy[1].is_finite()
    {
        return (start, false);
    }
    let mut pos = start;
    let mut remaining = [delta_xy[0], delta_xy[1], 0.0];
    let mut wall_normals: [[f64; 2]; 2] = [[0.0; 2]; 2];
    let mut wall_count = 0usize;
    let mut hit_wall = false;
    let mut stepped = false;

    // 1 initial sweep + up to 2 slide iterations.
    for _ in 0..3 {
        let rem_len = sqrt_f64(
            remaining[0] * remaining[0] + remaining[1] * remaining[1] + remaining[2] * remaining[2],
        );
        if rem_len <= 1e-6 {
            break;
        }
        let target = [
            pos[0] + remaining[0],
            pos[1] + remaining[1],
            pos[2] + remaining[2],
        ];
        let hit = world.trace(shape, pos, target);
        if hit.start_solid {
            if !hit.blocked() {
                pos = hit.end;
            } else {
                hit_wall = true;
            }
            break;
        }
        pos = hit.end;
        if !hit.blocked() {
            break;
        }

        let rem_frac = (1.0 - hit.fraction).max(0.0);
        let left = [
            remaining[0] * rem_frac,
            remaining[1] * rem_frac,
            remaining[2] * rem_frac,
        ];

        // Walkable ramp: redirect horizontal remainder up along the ramp plane.
        if hit.normal[2] >= AI_WALKABLE_FLOOR_Z {
            let rise = -(hit.normal[0] * left[0] + hit.normal[1] * left[1]) / hit.normal[2];
            if rise.is_finite() {
                remaining = [left[0], left[1], rise];
                continue;
            }
        }

        // Low riser / stair step: attempt one bounded step-up before sliding as a wall.
        if !stepped {
            stepped = true;
            if let Some((stepped_pos, after_step_rem)) = try_enemy_step_up(world, shape, pos, [left[0], left[1]]) {
                pos = stepped_pos;
                remaining = after_step_rem;
                continue;
            }
        }

        // Solid wall: slide horizontally along the wall tangent plane.
        hit_wall = true;
        let n_len = sqrt_f64(hit.normal[0] * hit.normal[0] + hit.normal[1] * hit.normal[1]);
        if n_len <= 1e-6 {
            break;
        }
        let nx = hit.normal[0] / n_len;
        let ny = hit.normal[1] / n_len;
        let into = left[0] * nx + left[1] * ny;
        let mut sx = if into < 0.0 { left[0] - nx * into } else { left[0] };
        let mut sy = if into < 0.0 { left[1] - ny * into } else { left[1] };

        // Corner crease guard: if the slide pushes back into a previously hit wall, stop cleanly.
        for prev in &wall_normals[..wall_count] {
            if sx * prev[0] + sy * prev[1] < -1e-9 {
                sx = 0.0;
                sy = 0.0;
                break;
            }
        }
        if wall_count < wall_normals.len() {
            wall_normals[wall_count] = [nx, ny];
            wall_count += 1;
        }
        remaining = [sx, sy, 0.0];
    }

    (pos, hit_wall)
}

pub(super) fn unit_dir_2d(from: [f64; 3], to: [f64; 3]) -> Option<(f64, f64)> {
    let dx = to[0] - from[0];
    let dy = to[1] - from[1];
    let len = sqrt_f64(dx * dx + dy * dy);
    if !len.is_finite() || len <= 1e-6 {
        None
    } else {
        Some((dx / len, dy / len))
    }
}

pub(super) fn dist_3d(a: [f64; 3], b: [f64; 3]) -> f64 {
    let (dx, dy, dz) = (a[0] - b[0], a[1] - b[1], a[2] - b[2]);
    sqrt_f64(dx * dx + dy * dy + dz * dz)
}

pub(super) fn unit_dir_3d(from: [f64; 3], to: [f64; 3]) -> Option<[f64; 3]> {
    let (dx, dy, dz) = (to[0] - from[0], to[1] - from[1], to[2] - from[2]);
    let len = sqrt_f64(dx * dx + dy * dy + dz * dz);
    if !len.is_finite() || len <= 1e-6 {
        None
    } else {
        Some([dx / len, dy / len, dz / len])
    }
}

pub(super) fn yaw_deg_from_xy(dx: f64, dy: f64) -> f32 {
    if !dx.is_finite() || !dy.is_finite() || (dx.abs() < 1e-9 && dy.abs() < 1e-9) {
        return 0.0;
    }
    let deg = atan2_f64(dy, dx) * (180.0 / std::f64::consts::PI);
    if deg.is_finite() { deg as f32 } else { 0.0 }
}

pub(super) fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}
