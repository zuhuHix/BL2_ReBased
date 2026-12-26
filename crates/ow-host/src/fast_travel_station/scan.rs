use super::*;

pub(super) struct ScannedLevelStations {
    pub(super) stations: Vec<PlacedTravelStation>,
    pub(super) level_travel_arrivals: Vec<PlacedTravelStation>,
    pub(super) player_starts: Vec<PlacedPlayerStart>,
    pub(super) station_tags: DetMap<String, Vec<String>>,
    pub(super) station_display_names: DetMap<String, String>,
    pub(super) hidden_station_paths: DetSet<String>,
}

pub(super) fn scan_level_stations(
    pkg: &Package,
    level_name: &str,
    open_bounds_pts: &[[f32; 3]],
    closed_bounds_pts: &[[f32; 3]],
) -> Result<ScannedLevelStations, FastTravelStationError> {
    let export_count = i32::try_from(pkg.exports.len()).unwrap_or(i32::MAX);
    let mut stations = Vec::new();
    let mut level_travel_arrivals = Vec::new();
    let mut player_starts = Vec::new();
    let mut station_tags: DetMap<String, Vec<String>> = DetMap::new();
    let mut station_display_names: DetMap<String, String> = DetMap::new();
    let mut hidden_station_paths: DetSet<String> = DetSet::new();
    let mut exit_points_by_owner: DetMap<i32, Vec<(i32, StationExitPoint)>> = DetMap::new();
    let mut exit_points_by_index: DetMap<i32, StationExitPoint> = DetMap::new();

    // First pass: decode every `StationTeleporterExitPoint` and `PlayerStart` actor.
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        let is_exit = cls_obj.name == "StationTeleporterExitPoint"
            && pkg
                .path_of(entry.class)
                .ok()
                .is_some_and(|cls| cls == STATION_TELEPORTER_EXIT_CLASS);
        let is_start = !is_exit && is_player_start_class(&cls_obj.name);
        if !is_exit && !is_start {
            continue;
        }
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        if !path.starts_with(LEVEL_PREFIX) {
            continue;
        }
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };
        let rotation = find_rotator_prop(&entries, "Rotation").unwrap_or_default();
        if is_exit {
            let owner_ref = find_object_prop(&entries, "Owner").unwrap_or(0);
            let ep = StationExitPoint::new(path, location, rotation);
            exit_points_by_index.insert(idx, ep.clone());
            if owner_ref > 0 {
                exit_points_by_owner
                    .entry(owner_ref)
                    .or_default()
                    .push((idx, ep));
            }
        } else {
            let tag = find_text_prop(&entries, "PlayerStartTag")
                .or_else(|| find_text_prop(&entries, "Tag"))
                .map(str::to_string);
            let start = PlacedPlayerStart::new(level_name, path, tag, location, rotation);
            if start.is_finite() {
                player_starts.push(start);
            }
        }
    }

    // Second pass: decode every placed `FastTravelStation`, `ResurrectTravelStation`, and
    // `LevelTravelStation` arrival gateway.
    for idx in 1..=export_count {
        let Ok(entry) = pkg.object(idx) else {
            continue;
        };
        if entry.class == 0 || entry.name.starts_with("Default__") {
            continue;
        }
        let Ok(cls_obj) = pkg.object(entry.class) else {
            continue;
        };
        let (is_level_travel, kind) = if is_fast_travel_station_class(&cls_obj.name) {
            (false, TravelStationKind::FastTravel)
        } else if is_resurrect_travel_station_class(&cls_obj.name) {
            (false, TravelStationKind::ResurrectCheckpoint)
        } else if is_level_travel_station_class(&cls_obj.name) {
            (true, TravelStationKind::ResurrectCheckpoint)
        } else {
            continue;
        };
        let Ok(path) = pkg.path_of(idx) else {
            continue;
        };
        if !path.starts_with(LEVEL_PREFIX) {
            continue;
        }
        let Some(entries) = read_actor_props(pkg, idx) else {
            continue;
        };
        let Some(location) = find_vec3_prop(&entries, "Location") else {
            continue;
        };
        let rotation = find_rotator_prop(&entries, "Rotation").unwrap_or_default();
        let draw_scale = find_f32_prop(&entries, "DrawScale").unwrap_or(1.0);
        let draw_scale3d = find_vec3_prop(&entries, "DrawScale3D").unwrap_or([1.0, 1.0, 1.0]);
        let travel_def_ref = find_object_prop(&entries, "TravelDefinition")
            .filter(|r| *r != 0)
            .or_else(|| find_object_prop(&entries, "StationDefinition").filter(|r| *r != 0))
            .or_else(|| find_object_prop(&entries, "TravelStationDefinition").filter(|r| *r != 0));
        let travel_definition = travel_def_ref
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| {
                find_text_prop(&entries, "TravelDefinition")
                    .or_else(|| find_text_prop(&entries, "StationDefinition"))
                    .or_else(|| find_text_prop(&entries, "TravelStationDefinition"))
                    .map(str::to_string)
            });
        let teleport_dest_ref = find_object_prop(&entries, "TeleportDest").unwrap_or(0);
        let teleport_dest_path = (teleport_dest_ref != 0)
            .then(|| pkg.path_of(teleport_dest_ref).ok())
            .flatten();
        let touch_radius = find_f32_prop(&entries, "StationTouchRadius");
        let touch_height = find_f32_prop(&entries, "StationTouchHeight");
        let actor_hidden = find_bool_prop(&entries, "bHidden").unwrap_or(false);
        let io_def_hidden = find_object_prop(&entries, "InteractiveObjectDefinition")
            .filter(|r| *r != 0)
            .and_then(|r| pkg.path_of(r).ok())
            .or_else(|| {
                find_text_prop(&entries, "InteractiveObjectDefinition").map(str::to_string)
            })
            .is_some_and(|p| p.to_ascii_lowercase().contains("fasttravelmachine_hidden"));
        if !is_level_travel && (actor_hidden || io_def_hidden) {
            hidden_station_paths.insert(path.trim().to_ascii_lowercase());
        }

        // Record actor-level tags and optional display name for normalized arrival matching and
        // proximity discovery (`UNVERIFIED`; lane WD-9).
        let mut extra_tags = Vec::new();
        for prop_name in ["Tag", "StationTag", "DestinationTag", "ArrivalTag"] {
            if let Some(val) = find_text_prop(&entries, prop_name) {
                let trimmed = val.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    extra_tags.push(trimmed.to_string());
                }
            }
        }
        let mut explicit_display = find_text_prop(&entries, "StationDisplayName")
            .or_else(|| find_text_prop(&entries, "OutpostDisplayName"))
            .or_else(|| find_text_prop(&entries, "StationSign"))
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
        if let Some(def_ref) = travel_def_ref
            && def_ref > 0
            && let Some(def_entries) = read_travel_def_props(pkg, def_ref)
        {
            if explicit_display.is_none() {
                explicit_display = find_text_prop(&def_entries, "StationDisplayName")
                    .or_else(|| find_text_prop(&def_entries, "OutpostDisplayName"))
                    .or_else(|| find_text_prop(&def_entries, "StationSign"))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("None"));
            }
            if let Some(lvl) = find_text_prop(&def_entries, "StationLevelName")
                .or_else(|| find_text_prop(&def_entries, "LevelName"))
            {
                let trimmed = lvl.trim();
                if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("None") {
                    extra_tags.push(trimmed.to_string());
                }
            }
        }
        if !extra_tags.is_empty() {
            station_tags.insert(path.clone(), extra_tags);
        }
        if let Some(disp) = explicit_display {
            station_display_names.insert(path.clone(), disp);
        }

        let actor_place = Placement::new(location, rotation, draw_scale, draw_scale3d);
        let comp_place = Placement::new([0.0; 3], Rotator::default(), 1.0, [1.0, 1.0, 1.0]);
        let Some(world_affine) = component_to_world(&comp_place, &actor_place) else {
            continue;
        };
        let bounds_pts = match kind {
            TravelStationKind::FastTravel => open_bounds_pts,
            TravelStationKind::ResurrectCheckpoint => closed_bounds_pts,
        };
        let Some(world_aabb) = Aabb::from_transformed_points(bounds_pts, &world_affine) else {
            continue;
        };

        let exit_points = extract_ordered_exit_points(
            pkg,
            teleport_dest_ref,
            &exit_points_by_index,
            &exit_points_by_owner,
        );

        let placed = PlacedTravelStation {
            level: level_name.to_string(),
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
            // Both `FastTravelStation` (Sanctuary) and `ResurrectTravelStation` can resurrect
            // (`SLICE_WORLD_PLACEMENT.md` §1e); per-actor definition overrides remain `UNVERIFIED`.
            can_resurrect: !is_level_travel,
            touch_radius,
            touch_height,
        };
        if is_level_travel {
            level_travel_arrivals.push(placed);
        } else {
            stations.push(placed);
        }
    }

    Ok(ScannedLevelStations {
        stations,
        level_travel_arrivals,
        player_starts,
        station_tags,
        station_display_names,
        hidden_station_paths,
    })
}

pub(super) fn extract_ordered_exit_points(
    pkg: &Package,
    teleport_dest_ref: i32,
    by_index: &DetMap<i32, StationExitPoint>,
    by_owner: &DetMap<i32, Vec<(i32, StationExitPoint)>>,
) -> Vec<StationExitPoint> {
    if teleport_dest_ref <= 0 {
        return Vec::new();
    }
    let mut ordered = Vec::new();
    if let Some(dest_props) = read_actor_props(pkg, teleport_dest_ref) {
        for entry in &dest_props {
            if entry.name == "ExitPoints"
                && let PropValue::Array(items) = &entry.value
            {
                for item in items {
                    if let PropValue::Object(ep_ref) = *item
                        && let Some(ep) = by_index.get(&ep_ref)
                    {
                        ordered.push(ep.clone());
                    }
                }
            }
        }
    }
    if !ordered.is_empty() {
        return ordered;
    }
    if let Some(owned) = by_owner.get(&teleport_dest_ref) {
        let mut sorted: Vec<&StationExitPoint> = owned.iter().map(|(_, ep)| ep).collect();
        sorted.sort_by(|a, b| {
            natural_suffix(&a.path)
                .cmp(&natural_suffix(&b.path))
                .then_with(|| a.path.cmp(&b.path))
        });
        return sorted.into_iter().cloned().collect();
    }
    // Fallback: if `TeleportDest` exists with a finite `Location` but has no `ExitPoints`
    // array or owned `StationTeleporterExitPoint` actors, use the destination actor's own pose
    // instead of dropping back to the station/door pivot (`UNVERIFIED`).
    if let Some(dest_props) = read_actor_props(pkg, teleport_dest_ref)
        && let Some(location) = find_vec3_prop(&dest_props, "Location")
        && location.iter().all(|c| c.is_finite())
    {
        let rotation = find_rotator_prop(&dest_props, "Rotation").unwrap_or_default();
        let dest_path = pkg
            .path_of(teleport_dest_ref)
            .unwrap_or_else(|_| format!("TeleportDest_{teleport_dest_ref}"));
        return vec![StationExitPoint::new(dest_path, location, rotation)];
    }
    Vec::new()
}

pub(super) fn natural_suffix(path: &str) -> u64 {
    path.rsplit('_')
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(u64::MAX)
}

pub(super) fn read_actor_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    for prefix in [
        PropertyPrefix::PlacedActor.bytes(),
        PropertyPrefix::Component.bytes(),
        PropertyPrefix::Ordinary.bytes(),
    ] {
        if let Ok(walked) = props::read_tagged(pkg, export_idx, prefix, &TravelStationArrayTyper)
            && !walked.entries.is_empty()
        {
            return Some(walked.entries);
        }
    }
    None
}

pub(super) fn find_vec3_prop(entries: &[PropEntry], name: &str) -> Option<[f32; 3]> {
    let entry = entries.iter().find(|e| e.name == name)?;
    let PropValue::Struct { fields, .. } = &entry.value else {
        return None;
    };
    let read_axis = |axis: &str, idx: usize| -> Option<f32> {
        if let Some(f) = fields.iter().find(|f| f.name == axis)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        if let Some(f) = fields.get(idx)
            && let PropValue::Float(v) = f.value
        {
            return Some(v);
        }
        None
    };
    let x = read_axis("X", 0)?;
    let y = read_axis("Y", 1)?;
    let z = read_axis("Z", 2)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

pub(super) fn find_rotator_prop(entries: &[PropEntry], name: &str) -> Option<Rotator> {
    let entry = entries.iter().find(|e| e.name == name)?;
    let PropValue::Struct { fields, .. } = &entry.value else {
        return None;
    };
    let read_axis = |axis: &str, idx: usize| -> Option<i32> {
        if let Some(f) = fields.iter().find(|f| f.name == axis)
            && let PropValue::Int(v) = f.value
        {
            return Some(v);
        }
        if let Some(f) = fields.get(idx)
            && let PropValue::Int(v) = f.value
        {
            return Some(v);
        }
        None
    };
    Some(Rotator {
        pitch: read_axis("Pitch", 0)?,
        yaw: read_axis("Yaw", 1)?,
        roll: read_axis("Roll", 2)?,
    })
}

pub(super) fn find_f32_prop(entries: &[PropEntry], name: &str) -> Option<f32> {
    let entry = entries.iter().find(|e| e.name == name)?;
    match entry.value {
        PropValue::Float(v) if v.is_finite() => Some(v),
        _ => None,
    }
}

pub(super) fn find_object_prop(entries: &[PropEntry], name: &str) -> Option<i32> {
    let entry = entries.iter().find(|e| e.name == name)?;
    match entry.value {
        PropValue::Object(obj) => Some(obj),
        _ => None,
    }
}

// ------------------------------------------------------------------------------------------------ skeletal posing & socket extraction

pub(super) struct BuiltStationMeshes {
    pub(super) open_mesh: MeshData,
    pub(super) closed_mesh: MeshData,
    pub(super) open_positions: Vec<[f32; 3]>,
    pub(super) closed_positions: Vec<[f32; 3]>,
    pub(super) section_slots: Vec<usize>,
    pub(super) material_paths: Vec<String>,
    pub(super) bone_count: usize,
    pub(super) anchors: StationVisualAnchors,
}

pub(super) fn sample_named_sequence(
    skeleton: &Skeleton,
    mesh: &SkeletalMesh,
    anim_set: Option<&ow_assets::animation::AnimSet>,
    seq_name: &str,
) -> Option<Pose> {
    let set = anim_set?;
    let seq_idx = set
        .sequences
        .iter()
        .position(|s| s.name.eq_ignore_ascii_case(seq_name))?;
    let clip = set.bind(seq_idx, mesh).ok()?;
    skeleton.sample(&clip, 0.0, Wrap::Loop).ok()
}

pub(super) fn build_open_and_closed_meshes(
    level_name: &str,
    native_mesh: NativeSkeletalMesh,
    anim_set: Option<&ow_assets::animation::AnimSet>,
) -> Result<BuiltStationMeshes, FastTravelStationError> {
    if native_mesh.mesh.vertices.is_empty() || native_mesh.mesh.indices.is_empty() {
        return Err(FastTravelStationError::UnexpectedShape(
            "Skel_FastTravel LOD 0 has empty geometry".to_string(),
        ));
    }

    let skeleton = Skeleton::new(&native_mesh.mesh).ok();
    let open_pose = skeleton.as_ref().map(|skel| {
        sample_named_sequence(skel, &native_mesh.mesh, anim_set, FAST_TRAVEL_OPEN_SEQUENCE)
            .unwrap_or_else(|| skel.bind_pose())
    });
    let closed_pose = skeleton.as_ref().map(|skel| {
        sample_named_sequence(
            skel,
            &native_mesh.mesh,
            anim_set,
            FAST_TRAVEL_CLOSED_SEQUENCE,
        )
        .unwrap_or_else(|| skel.bind_pose())
    });

    let (open_mesh, open_positions, section_slots) = build_posed_mesh(
        &format!("{level_name}:{FAST_TRAVEL_MESH_PATH}"),
        &native_mesh,
        skeleton.as_ref(),
        open_pose.as_ref(),
    )?;
    let (closed_mesh, closed_positions, _) = build_posed_mesh(
        &format!("{level_name}:{FAST_TRAVEL_MESH_PATH}:Closed"),
        &native_mesh,
        skeleton.as_ref(),
        closed_pose.as_ref(),
    )?;

    let anchors = match (skeleton.as_ref(), open_pose.as_ref()) {
        (Some(skel), Some(pose)) => {
            extract_station_anchors(&native_mesh, skel, pose, &open_positions)
        }
        _ => StationVisualAnchors::default(),
    };

    Ok(BuiltStationMeshes {
        open_mesh,
        closed_mesh,
        open_positions,
        closed_positions,
        section_slots,
        material_paths: native_mesh.material_paths,
        bone_count: native_mesh.mesh.bones.len(),
        anchors,
    })
}

/// Skins a [`NativeSkeletalMesh`] into a static [`MeshData`] at `pose` (or bind pose when `pose`
/// is `None`), rotating authored per-vertex normals by the blended bone rotation matrices and
/// falling back to smooth area-weighted vertex normals if any normal degenerates.
pub fn build_posed_mesh(
    mesh_path: &str,
    native_mesh: &NativeSkeletalMesh,
    skeleton: Option<&Skeleton>,
    pose: Option<&Pose>,
) -> Result<(MeshData, Vec<[f32; 3]>, Vec<usize>), FastTravelStationError> {
    if native_mesh.mesh.vertices.is_empty() || native_mesh.mesh.indices.is_empty() {
        return Err(FastTravelStationError::UnexpectedShape(
            "skeletal mesh has empty geometry".to_string(),
        ));
    }

    let (positions, normals) = match (skeleton, pose) {
        (Some(skel), Some(p)) if skel.bone_count() == p.model.len() => {
            let matrices = skin::skin_matrices(skel, p);
            let pts = skin::skin(&native_mesh.mesh, &matrices)
                .map_err(|e| FastTravelStationError::Decode(format!("skinning pose: {e}")))?;
            let nrms = skin_normals(&native_mesh.mesh, &native_mesh.normals, &matrices, &pts);
            (pts, nrms)
        }
        _ => {
            let mut pts = Vec::with_capacity(native_mesh.mesh.vertices.len());
            let mut nrms = Vec::with_capacity(native_mesh.mesh.vertices.len());
            for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
                if !v.position.iter().all(|c| c.is_finite()) {
                    return Err(FastTravelStationError::UnexpectedShape(format!(
                        "vertex {vi} has non-finite position"
                    )));
                }
                pts.push(v.position);
                let n = native_mesh
                    .normals
                    .get(vi)
                    .copied()
                    .and_then(|n| normalize_vec3_f64([f64::from(n[0]), f64::from(n[1]), f64::from(n[2])]))
                    .unwrap_or([0.0, 0.0, 1.0]);
                nrms.push(n);
            }
            (pts, nrms)
        }
    };

    let mut vertices = Vec::with_capacity(native_mesh.mesh.vertices.len());
    for (vi, v) in native_mesh.mesh.vertices.iter().enumerate() {
        let pos = positions[vi];
        if !pos.iter().all(|c| c.is_finite()) {
            return Err(FastTravelStationError::UnexpectedShape(format!(
                "posed vertex {vi} has non-finite position"
            )));
        }
        let uv = if v.uv.iter().all(|c| c.is_finite()) {
            v.uv
        } else {
            [0.0, 0.0]
        };
        vertices.push(Vertex {
            position: pos,
            normal: normals[vi],
            uv,
            lightmap_uv: uv,
        });
    }

    let mut sections = Vec::with_capacity(native_mesh.mesh.sections.len());
    let mut section_slots = Vec::with_capacity(native_mesh.mesh.sections.len());
    for s in &native_mesh.mesh.sections {
        let first_index = u32::try_from(s.first_index).map_err(|_| {
            FastTravelStationError::UnexpectedShape("section first_index overflow".to_string())
        })?;
        let index_count = u32::try_from(s.triangle_count.saturating_mul(3)).map_err(|_| {
            FastTravelStationError::UnexpectedShape("section index_count overflow".to_string())
        })?;
        sections.push(SectionRange {
            first_index,
            index_count,
        });
        section_slots.push(s.material);
    }

    let mesh = MeshData {
        path: mesh_path.to_string(),
        vertices,
        indices: native_mesh.mesh.indices.clone(),
        sections,
        lightmap_uvs: false,
    };

    Ok((mesh, positions, section_slots))
}

/// Transforms authored per-vertex normals by linear-blended bone rotation matrices (preserving hard
/// mechanical creases) and falls back to smooth area-weighted vertex normals whenever an authored
/// normal is missing or degenerates.
pub fn skin_normals(
    mesh: &SkeletalMesh,
    bind_normals: &[[f32; 3]],
    matrices: &[Affine],
    posed_positions: &[[f32; 3]],
) -> Vec<[f32; 3]> {
    let mut smooth_fallback: Option<Vec<[f32; 3]>> = None;
    let mut out = Vec::with_capacity(mesh.vertices.len());

    for (vi, v) in mesh.vertices.iter().enumerate() {
        let authored = bind_normals
            .get(vi)
            .copied()
            .filter(|n| n.iter().all(|c| c.is_finite()));
        let mut rotated = None;
        if let Some(n) = authored {
            let n64 = [f64::from(n[0]), f64::from(n[1]), f64::from(n[2])];
            let mut acc = [0.0f64; 3];
            for inf in &v.influences {
                if let Some(m) = matrices.get(inf.bone) {
                    let r = rotate_dir(m, n64);
                    let w = f64::from(inf.weight);
                    acc[0] += w * r[0];
                    acc[1] += w * r[1];
                    acc[2] += w * r[2];
                }
            }
            rotated = normalize_vec3_f64(acc);
        }

        if let Some(unit) = rotated {
            out.push(unit);
        } else {
            let smooth = smooth_fallback
                .get_or_insert_with(|| compute_smooth_vertex_normals(posed_positions, &mesh.indices));
            out.push(smooth.get(vi).copied().unwrap_or([0.0, 0.0, 1.0]));
        }
    }

    out
}

pub(super) fn rotate_dir(m: &Affine, d: [f64; 3]) -> [f64; 3] {
    let r = m.rows;
    [
        d[0] * r[0][0] + d[1] * r[1][0] + d[2] * r[2][0],
        d[0] * r[0][1] + d[1] * r[1][1] + d[2] * r[2][1],
        d[0] * r[0][2] + d[1] * r[1][2] + d[2] * r[2][2],
    ]
}

pub(super) fn normalize_vec3_f64(v: [f64; 3]) -> Option<[f32; 3]> {
    let len_sq = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !len_sq.is_finite() || len_sq <= 1e-12 {
        return None;
    }
    let len = sqrt_f64(len_sq);
    if !len.is_finite() || len <= 1e-6 {
        return None;
    }
    let out = [(v[0] / len) as f32, (v[1] / len) as f32, (v[2] / len) as f32];
    out.iter().all(|c| c.is_finite()).then_some(out)
}

pub(super) fn compute_smooth_vertex_normals(positions: &[[f32; 3]], indices: &[u32]) -> Vec<[f32; 3]> {
    let mut accum = vec![[0.0f64; 3]; positions.len()];
    for tri in indices.chunks_exact(3) {
        let (ia, ib, ic) = (tri[0] as usize, tri[1] as usize, tri[2] as usize);
        let (Some(&pa), Some(&pb), Some(&pc)) = (
            positions.get(ia),
            positions.get(ib),
            positions.get(ic),
        ) else {
            continue;
        };
        let ab = [
            f64::from(pb[0]) - f64::from(pa[0]),
            f64::from(pb[1]) - f64::from(pa[1]),
            f64::from(pb[2]) - f64::from(pa[2]),
        ];
        let ac = [
            f64::from(pc[0]) - f64::from(pa[0]),
            f64::from(pc[1]) - f64::from(pa[1]),
            f64::from(pc[2]) - f64::from(pa[2]),
        ];
        // UE3 index winding gives `ac x ab` aligned with outward face normals (`frame.rs`).
        let n = [
            ac[1] * ab[2] - ac[2] * ab[1],
            ac[2] * ab[0] - ac[0] * ab[2],
            ac[0] * ab[1] - ac[1] * ab[0],
        ];
        for idx in [ia, ib, ic] {
            accum[idx][0] += n[0];
            accum[idx][1] += n[1];
            accum[idx][2] += n[2];
        }
    }
    accum
        .into_iter()
        .map(|a| normalize_vec3_f64(a).unwrap_or([0.0, 0.0, 1.0]))
        .collect()
}

/// Evaluates posed local-space positions of `Skel_FastTravel`'s real `SkeletalMeshSocket`
/// attachments (`FX_Player1Projector..4Projector`, `FX_DataOrb`) and front visual bones (`Eye`,
/// `MonitorBase`/`L_MonitorHinge02`/`R_MonitorHinge02`, `EyeLid`, `Antenna3`), falling back
/// cleanly to bone names and then defaults when sockets or bones are absent.
pub fn extract_station_anchors(
    native_mesh: &NativeSkeletalMesh,
    skeleton: &Skeleton,
    pose: &Pose,
    posed_positions: &[[f32; 3]],
) -> StationVisualAnchors {
    let find_bone = |name: &str| -> Option<usize> {
        skeleton
            .names
            .iter()
            .position(|b| b.eq_ignore_ascii_case(name))
    };

    let resolve_socket = |socket_name: &str, fallback_bone: &str, fallback_rel: [f32; 3]| -> Option<[f32; 3]> {
        if let Some(sock) = native_mesh
            .sockets
            .iter()
            .find(|s| s.socket_name.eq_ignore_ascii_case(socket_name))
            && let Some(bi) = find_bone(&sock.bone_name)
            && let Some(m) = pose.model.get(bi)
        {
            let p = transform_point_f32(m, sock.relative_location);
            if p.iter().all(|c| c.is_finite()) {
                return Some(p);
            }
        }
        let bi = find_bone(fallback_bone)?;
        let m = pose.model.get(bi)?;
        let p = transform_point_f32(m, fallback_rel);
        p.iter().all(|c| c.is_finite()).then_some(p)
    };

    let mut projectors = DEFAULT_PROJECTOR_OFFSETS;
    for (idx, &(sock_name, fb_bone, fb_rel)) in PROJECTOR_SOCKET_SPECS.iter().enumerate() {
        if let Some(p) = resolve_socket(sock_name, fb_bone, fb_rel) {
            // Offset 0.6 uu along `+X` so lens discs sit cleanly proud of each projector housing.
            projectors[idx] = [p[0] + 0.6, p[1], p[2]];
        }
    }

    let antenna_tip = find_bone(DATA_ORB_FALLBACK_BONE)
        .and_then(|bi| pose.bone_position(bi))
        .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
        .filter(|p| p.iter().all(|c| c.is_finite()));

    let data_orb = resolve_socket(
        DATA_ORB_SOCKET_NAME,
        DATA_ORB_FALLBACK_BONE,
        DATA_ORB_FALLBACK_OFFSET,
    )
    .unwrap_or_else(|| {
        antenna_tip
            .map(|t| [t[0], t[1], t[2] + DATA_ORB_FALLBACK_OFFSET[2]])
            .unwrap_or(DEFAULT_DATA_ORB_LOCAL)
    });

    let antenna_tip_resolved = antenna_tip.unwrap_or([
        data_orb[0],
        data_orb[1],
        data_orb[2] - DATA_ORB_FALLBACK_OFFSET[2],
    ]);

    // Compute posed front face of `Eye` from its influenced vertices when present.
    let eye_aabb = find_bone("Eye").and_then(|bi| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &[bi]));
    let eye_lens = if let Some(aabb) = eye_aabb {
        [
            aabb.max[0] + 0.8,
            0.5 * (aabb.min[1] + aabb.max[1]),
            0.5 * (aabb.min[2] + aabb.max[2]),
        ]
    } else if let Some(bi) = find_bone("Eye")
        && let Some(p) = pose.bone_position(bi)
        && p.iter().all(|c| c.is_finite() && (*c as f32).is_finite())
    {
        [(p[0] as f32) + 16.0, p[1] as f32, p[2] as f32]
    } else {
        DEFAULT_EYE_LENS_LOCAL
    };

    // Compute posed front console pad center from `L_MonitorHinge02` & `R_MonitorHinge02` (or `MonitorBase`).
    let hinge_bones: Vec<usize> = ["L_MonitorHinge02", "R_MonitorHinge02"]
        .iter()
        .filter_map(|name| find_bone(name))
        .collect();
    let console_pad = if let Some(aabb) =
        (!hinge_bones.is_empty()).then(|| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &hinge_bones)).flatten()
    {
        [
            0.5 * (aabb.min[0] + aabb.max[0]) + 1.0,
            0.5 * (aabb.min[1] + aabb.max[1]),
            0.5 * (aabb.min[2] + aabb.max[2]),
        ]
    } else if let Some(bi) = find_bone("MonitorBase")
        && let Some(p) = pose.bone_position(bi)
        && p.iter().all(|c| c.is_finite() && (*c as f32).is_finite())
    {
        [(p[0] as f32) + 6.0, p[1] as f32, (p[2] as f32) + 14.0]
    } else {
        DEFAULT_CONSOLE_PAD_LOCAL
    };

    // Place floating map-name holographic banner right above the station's front head (`EyeLid` /
    // `TopHull`, staying below interior rotunda ceilings) when those bones exist, falling back to
    // `Antenna3 + 28 uu` when head bones are absent.
    let eyelid_aabb =
        find_bone("EyeLid").and_then(|bi| bone_vertex_aabb(&native_mesh.mesh, posed_positions, &[bi]));
    let holo_banner = if let Some(lid) = eyelid_aabb {
        [
            eye_lens[0] + 2.5,
            eye_lens[1],
            lid.max[2] + 16.0,
        ]
    } else if let Some(tip) = antenna_tip {
        [tip[0], tip[1], tip[2] + 28.0]
    } else {
        DEFAULT_HOLO_BANNER_LOCAL
    };

    StationVisualAnchors {
        projectors,
        data_orb,
        antenna_tip: antenna_tip_resolved,
        eye_lens,
        console_pad,
        holo_banner,
        front_dir: [1.0, 0.0, 0.0],
    }
}

pub(super) fn bone_vertex_aabb(
    mesh: &SkeletalMesh,
    posed_positions: &[[f32; 3]],
    bones: &[usize],
) -> Option<Aabb> {
    let mut pts = Vec::new();
    for (vi, v) in mesh.vertices.iter().enumerate() {
        if v.influences
            .iter()
            .any(|inf| inf.weight > 0.25 && bones.contains(&inf.bone))
            && let Some(&pos) = posed_positions.get(vi)
        {
            pts.push(pos);
        }
    }
    Aabb::from_points(&pts)
}

// ------------------------------------------------------------------------------------------------ hologram & banner geometry builders

/// Builds the authentic 3-section translucent Fast Travel holographic mesh using default anchors
/// (`UNVERIFIED` host visual approximation):
/// - Section 0: 4 projector pod lens quads + circular Eye lens quad + compact `FX_DataOrb` lens
/// - Section 1: subtle open-ended translucent cyan beam cone at `FX_DataOrb`
/// - Section 2: front green status console pad quad
pub fn build_hologram_mesh() -> MeshData {
    build_hologram_mesh_for_anchors(&StationVisualAnchors::default())
}

/// Builds the authentic 3-section translucent Fast Travel holographic mesh anchored to `anchors`
/// (`UNVERIFIED` host visual approximation).
pub fn build_hologram_mesh_for_anchors(anchors: &StationVisualAnchors) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let mut sections = Vec::with_capacity(3);

    // Section 0: 4 posed projector pod lenses + Eye lens + compact FX_DataOrb crossed lenses.
    let sec0_start = indices.len() as u32;
    for &center in &anchors.projectors {
        append_front_quad(
            &mut vertices,
            &mut indices,
            center,
            PROJECTOR_LENS_HALF_SIZE,
            PROJECTOR_LENS_HALF_SIZE,
        );
    }
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.eye_lens,
        EYE_LENS_HALF_SIZE,
        EYE_LENS_HALF_SIZE,
    );
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_ORB_LENS_HALF_SIZE,
        DATA_ORB_LENS_HALF_SIZE,
    );
    append_side_quad(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_ORB_LENS_HALF_SIZE,
        DATA_ORB_LENS_HALF_SIZE,
    );
    sections.push(SectionRange {
        first_index: sec0_start,
        index_count: (indices.len() as u32) - sec0_start,
    });

    // Section 1: subtle translucent cyan beam cone at FX_DataOrb.
    let sec1_start = indices.len() as u32;
    append_open_beam_cone(
        &mut vertices,
        &mut indices,
        anchors.data_orb,
        DATA_BEAM_BASE_RADIUS,
        DATA_BEAM_TOP_RADIUS,
        DATA_BEAM_HEIGHT,
        12,
    );
    sections.push(SectionRange {
        first_index: sec1_start,
        index_count: (indices.len() as u32) - sec1_start,
    });

    // Section 2: front green status console pad quad facing +X local.
    let sec2_start = indices.len() as u32;
    append_front_quad(
        &mut vertices,
        &mut indices,
        anchors.console_pad,
        CONSOLE_PAD_HALF_SIZE,
        CONSOLE_PAD_HALF_SIZE,
    );
    sections.push(SectionRange {
        first_index: sec2_start,
        index_count: (indices.len() as u32) - sec2_start,
    });

    MeshData {
        path: "Procedural:FastTravelHologram".to_string(),
        vertices,
        indices,
        sections,
        lightmap_uvs: false,
    }
}

/// Builds a single front-facing translucent quad for the floating glowing cyan map-name banner.
pub fn build_holo_banner_mesh(anchors: &StationVisualAnchors, width: f32) -> MeshData {
    let mut vertices = Vec::new();
    let mut indices = Vec::new();
    let safe_w = if width.is_finite() {
        width.clamp(HOLO_BANNER_MIN_WIDTH, HOLO_BANNER_MAX_WIDTH)
    } else {
        HOLO_BANNER_MIN_WIDTH
    };
    let half_w = safe_w * 0.5;
    let half_h = HOLO_BANNER_HEIGHT * 0.5;
    append_front_quad(&mut vertices, &mut indices, anchors.holo_banner, half_w, half_h);
    let index_count = indices.len() as u32;
    MeshData {
        path: "Procedural:FastTravelHoloBanner".to_string(),
        vertices,
        indices,
        sections: vec![SectionRange {
            first_index: 0,
            index_count,
        }],
        lightmap_uvs: false,
    }
}

/// Emits a quad facing `+X` local with viewer-consistent left-to-right UVs in UE3's left-handed
/// frame (`+Y` = viewer left `u=0`, `-Y` = viewer right `u=1`, `+Z` = top `v=0`, `-Z` = bottom `v=1`).
pub(super) fn append_front_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    half_w: f32,
    half_h: f32,
) {
    let base = vertices.len() as u32;
    let normal = [1.0, 0.0, 0.0];
    let corners = [
        ([center[0], center[1] + half_w, center[2] - half_h], [0.0, 1.0]), // bottom-left
        ([center[0], center[1] - half_w, center[2] - half_h], [1.0, 1.0]), // bottom-right
        ([center[0], center[1] - half_w, center[2] + half_h], [1.0, 0.0]), // top-right
        ([center[0], center[1] + half_w, center[2] + half_h], [0.0, 0.0]), // top-left
    ];
    for (pos, uv) in corners {
        vertices.push(Vertex {
            position: pos,
            normal,
            uv,
            lightmap_uv: uv,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

/// Emits a vertical crossed quad facing `+Y` local so the compact `FX_DataOrb` lens reads cleanly
/// from oblique side angles as well as head-on.
pub(super) fn append_side_quad(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    center: [f32; 3],
    half_w: f32,
    half_h: f32,
) {
    let base = vertices.len() as u32;
    let normal = [0.0, 1.0, 0.0];
    let corners = [
        ([center[0] - half_w, center[1], center[2] - half_h], [0.0, 1.0]),
        ([center[0] + half_w, center[1], center[2] - half_h], [1.0, 1.0]),
        ([center[0] + half_w, center[1], center[2] + half_h], [1.0, 0.0]),
        ([center[0] - half_w, center[1], center[2] + half_h], [0.0, 0.0]),
    ];
    for (pos, uv) in corners {
        vertices.push(Vertex {
            position: pos,
            normal,
            uv,
            lightmap_uv: uv,
        });
    }
    indices.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
}

pub(super) fn append_open_beam_cone(
    vertices: &mut Vec<Vertex>,
    indices: &mut Vec<u32>,
    base_center: [f32; 3],
    base_radius: f32,
    top_radius: f32,
    height: f32,
    segs: u32,
) {
    let base = vertices.len() as u32;
    let slope_len = sqrt_f64(
        f64::from(height) * f64::from(height)
            + f64::from(top_radius - base_radius) * f64::from(top_radius - base_radius),
    )
    .max(1e-6);
    let nz = (-f64::from(top_radius - base_radius) / slope_len) as f32;
    let nr = (f64::from(height) / slope_len) as f32;

    for i in 0..=segs {
        let u = f64::from(i) / f64::from(segs);
        let theta = u * std::f64::consts::TAU;
        let c = cos_f64(theta) as f32;
        let s = sin_f64(theta) as f32;
        let normal = [c * nr, s * nr, nz];

        vertices.push(Vertex {
            position: [
                base_center[0] + c * base_radius,
                base_center[1] + s * base_radius,
                base_center[2],
            ],
            normal,
            uv: [u as f32, 1.0],
            lightmap_uv: [u as f32, 1.0],
        });
        vertices.push(Vertex {
            position: [
                base_center[0] + c * top_radius,
                base_center[1] + s * top_radius,
                base_center[2] + height,
            ],
            normal,
            uv: [u as f32, 0.0],
            lightmap_uv: [u as f32, 0.0],
        });
    }

    for i in 0..segs {
        let a = base + i * 2;
        let b = a + 1;
        let c = a + 2;
        let d = a + 3;
        indices.extend_from_slice(&[a, c, b, b, c, d]);
    }
}

// ------------------------------------------------------------------------------------------------ procedural alpha textures & holographic map banner

/// Derives a human-readable holographic banner label from a cooked UE3 level name at runtime
/// (e.g., `"Sanctuary_P"` -> `"Sanctuary"`, `"SouthernShelf_P"` -> `"Southern Shelf"`).
pub fn map_display_name(level_name: &str) -> String {
    let base = level_name
        .rsplit([':', '/', '\\', '.'])
        .next()
        .unwrap_or(level_name)
        .trim();

    let mut stem = base.to_string();
    for suffix in ["_Dynamic", "_Light", "_Audio", "_Combat", "_Terrain", "_SF", "_P"] {
        let bytes = stem.as_bytes();
        let sbytes = suffix.as_bytes();
        if bytes.len() > sbytes.len()
            && bytes[bytes.len() - sbytes.len()..].eq_ignore_ascii_case(sbytes)
        {
            stem.truncate(bytes.len() - sbytes.len());
            break;
        }
    }

    let mut out = String::with_capacity(stem.len() + 4);
    let mut prev_lower = false;
    let mut start_of_word = true;
    for ch in stem.chars() {
        if ch == '_' || ch == '-' || ch.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
            prev_lower = false;
            start_of_word = true;
            continue;
        }
        if prev_lower && ch.is_ascii_uppercase() && !out.ends_with(' ') {
            out.push(' ');
            start_of_word = true;
        }
        if start_of_word {
            out.push(ch.to_ascii_uppercase());
            start_of_word = false;
        } else {
            out.push(ch);
        }
        prev_lower = ch.is_ascii_lowercase();
    }

    let trimmed = out.trim();
    if trimmed.is_empty() {
        "Fast Travel".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn banner_width_for_label(label: &str) -> f32 {
    let chars = label.chars().count().max(4) as f32;
    (chars * HOLO_BANNER_CHAR_WIDTH + 12.0).clamp(HOLO_BANNER_MIN_WIDTH, HOLO_BANNER_MAX_WIDTH)
}

pub(super) fn sanitize_texture_slug(label: &str) -> String {
    let mut slug = String::with_capacity(label.len());
    for ch in label.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
        } else if !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let trimmed = slug.trim_matches('_');
    if trimmed.is_empty() {
        "station".to_string()
    } else {
        trimmed.to_string()
    }
}

pub(super) fn resolve_station_banner_label(
    station: &PlacedTravelStation,
    station_display_names: &DetMap<String, String>,
) -> String {
    if let Some(explicit) = station_display_names.get(&station.path)
        && !explicit.trim().is_empty()
    {
        return explicit.trim().to_string();
    }
    if let Some(def) = station.travel_definition.as_deref()
        && let Some(leaf) = extract_safe_leaf_token(def)
    {
        if leaf.eq_ignore_ascii_case("GlacialIgloo") {
            return "Claptrap's Place".to_string();
        }
        if let Some(spec) = lookup_known_zone_spec(leaf) {
            return spec.display_name.to_string();
        }
    }
    if !station.level.eq_ignore_ascii_case("Synthetic")
        && let Some(spec) = lookup_known_zone_spec(&station.level)
    {
        return spec.display_name.to_string();
    }
    map_display_name(&station.level)
}

#[cfg(test)]
pub(super) fn populate_procedural_hologram_textures(
    stations: &[PlacedTravelStation],
    textures: &mut DetMap<String, TextureAsset>,
) {
    let empty_names = DetMap::new();
    populate_procedural_hologram_textures_with_names(stations, &empty_names, textures);
}

pub(super) fn populate_procedural_hologram_textures_with_names(
    stations: &[PlacedTravelStation],
    station_display_names: &DetMap<String, String>,
    textures: &mut DetMap<String, TextureAsset>,
) {
    if !stations.iter().any(|s| s.kind.is_fast_travel()) {
        return;
    }

    let lens_key = FastTravelStationsState::projector_lens_texture_key();
    textures
        .entry(lens_key.clone())
        .or_insert_with(|| build_projector_lens_texture(&lens_key));

    let beam_key = FastTravelStationsState::data_beam_texture_key();
    textures
        .entry(beam_key.clone())
        .or_insert_with(|| build_data_beam_texture(&beam_key));

    let pad_key = FastTravelStationsState::console_pad_texture_key();
    textures
        .entry(pad_key.clone())
        .or_insert_with(|| build_console_pad_texture(&pad_key));

    for station in stations.iter().filter(|s| s.kind.is_fast_travel()) {
        let label = resolve_station_banner_label(station, station_display_names);
        let sign_key = FastTravelStationsState::holo_sign_texture_key(&label);
        textures
            .entry(sign_key.clone())
            .or_insert_with(|| rasterize_holo_banner_texture(&sign_key, &label));
    }
}

/// Generates a `64x64` RGBA radial glowing cyan-white projector lens texture with smooth alpha
/// falloff to `0` at the border (ensuring alpha blending without cel-ink outlines).
pub fn build_projector_lens_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let half = f64::from(SIZE) * 0.5;
    for y in 0..SIZE {
        let dy = (f64::from(y) + 0.5 - half) / half;
        for x in 0..SIZE {
            let dx = (f64::from(x) + 0.5 - half) / half;
            let r = sqrt_f64(dx * dx + dy * dy);
            let off = ((y * SIZE + x) * 4) as usize;
            if r >= 0.98 {
                continue;
            }
            let core = exp_f64(-(r * r) / 0.10);
            let halo = exp_f64(-(r * r) / 0.34);
            let edge_fade = ((0.98 - r) / 0.22).clamp(0.0, 1.0);
            let alpha = ((core * 0.95 + halo * 0.65) * edge_fade).clamp(0.0, 1.0);
            let cr = (0.14 + 0.84 * core).clamp(0.0, 1.0);
            let cg = (0.86 + 0.14 * core).clamp(0.0, 1.0);
            let cb = 1.0;
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Generates a `64x64` RGBA subtle translucent cyan projector beam texture fading cleanly to
/// `alpha = 0` along its top tip and silhouette edges.
pub fn build_data_beam_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 64;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        let v = (f64::from(y) + 0.5) / f64::from(SIZE); // 0 at top tip, 1 at base emitter
        let v_fade = v * v;
        for x in 0..SIZE {
            let u = (f64::from(x) + 0.5) / f64::from(SIZE);
            let band = 0.72 + 0.28 * sin_f64(u * std::f64::consts::TAU * 3.0);
            let alpha = (0.38 * v_fade * band).clamp(0.0, 0.45);
            let off = ((y * SIZE + x) * 4) as usize;
            rgba[off] = f64_to_u8(0.18 + 0.25 * v_fade);
            rgba[off + 1] = f64_to_u8(0.88 + 0.10 * v_fade);
            rgba[off + 2] = 255;
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Generates a `128x128` RGBA glowing green front status console screen texture matching the
/// Fast Travel station's illuminated green console pad (`UNVERIFIED` host approximation).
pub fn build_console_pad_texture(path: &str) -> TextureAsset {
    const SIZE: u32 = 128;
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let inv = 1.0 / f64::from(SIZE);
    for y in 0..SIZE {
        let ny = (f64::from(y) + 0.5) * inv * 2.0 - 1.0; // -1..1
        for x in 0..SIZE {
            let nx = (f64::from(x) + 0.5) * inv * 2.0 - 1.0;
            let off = ((y * SIZE + x) * 4) as usize;
            let ax = nx.abs();
            let ay = ny.abs();
            if ax > 0.94 || ay > 0.94 {
                continue;
            }
            // Outer rounded-box soft glow + bright green glass backing.
            let box_edge = ax.max(ay);
            let frame_glow = exp_f64(-((box_edge - 0.80) * (box_edge - 0.80)) / 0.004);
            let inner_glass = if box_edge < 0.82 { 0.36 } else { 0.0 };

            // Two glowing side indicator tabs (left/right middle).
            let side_bar = if ax > 0.60 && ax < 0.86 && ay < 0.18 {
                0.85
            } else {
                0.0
            };

            // Central circular emblem + glowing green thumbs-up silhouette matching
            // `01_real_fast_travel_station.png` (`UNVERIFIED` procedural shape).
            let r = sqrt_f64(nx * nx + ny * ny);
            let circle_ring = exp_f64(-((r - 0.44) * (r - 0.44)) / 0.0045);
            let emblem_fill = if r < 0.38 { 0.62 } else { 0.0 };
            // Thumbs-up palm box + raised thumb stroke (`y` increases downward).
            let in_cuff = nx > -0.22 && nx < -0.10 && ny > -0.02 && ny < 0.22;
            let in_palm = nx > -0.09 && nx < 0.19 && ny > -0.03 && ny < 0.21;
            let thumb_d = dist_point_to_segment(nx, ny, -0.04, -0.02, 0.02, -0.22);
            let thumb_glow = exp_f64(-(thumb_d * thumb_d) / 0.0042);
            let icon_glow = if in_cuff || in_palm {
                0.92f64.max(thumb_glow)
            } else {
                thumb_glow
            };

            let intensity = (inner_glass
                + frame_glow * 0.70
                + side_bar
                + circle_ring * 0.78
                + emblem_fill * 0.40
                + icon_glow * 0.96)
                .clamp(0.0, 1.0);
            let edge_mask = ((0.94 - box_edge) / 0.10).clamp(0.0, 1.0);
            let alpha = (intensity * edge_mask).clamp(0.0, 0.92);

            let cr = (0.14 + 0.56 * icon_glow + 0.16 * emblem_fill).clamp(0.0, 1.0);
            let cg = (0.74 + 0.26 * (frame_glow.max(icon_glow).max(emblem_fill))).clamp(0.0, 1.0);
            let cb = (0.26 + 0.30 * icon_glow).clamp(0.0, 1.0);
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }
    rgba_texture_asset(path, SIZE, SIZE, rgba)
}

/// Procedurally rasterizes `label` into a `512x128` alpha-blended glowing cyan holographic banner
/// [`TextureAsset`] using clean geometric SDF stroke polylines + soft cyan outer halo (zero
/// embedded bitmaps or hardcoded map names; works for any level name).
pub fn rasterize_holo_banner_texture(path: &str, label: &str) -> TextureAsset {
    const W: u32 = 512;
    const H: u32 = 128;

    let chars: Vec<char> = label.chars().take(24).collect();
    let count = chars.len().max(1);

    // Compute centered horizontal glyph layout in pixel coordinates.
    let margin_x = 26.0f64;
    let usable_w = f64::from(W) - 2.0 * margin_x;
    let raw_step = usable_w / (count as f64);
    let step = raw_step.clamp(18.0, 50.0);
    let glyph_w = step * 0.76;
    let glyph_h = (step * 1.48).clamp(44.0, 74.0);
    let total_w = (count as f64 - 1.0) * step + glyph_w;
    let start_x = (f64::from(W) - total_w) * 0.5;
    let top_y = (f64::from(H) - glyph_h) * 0.5;

    // Collect world-pixel stroke segments for every glyph in the string.
    let mut segments: Vec<[f64; 4]> = Vec::with_capacity(count * 6);
    for (idx, &ch) in chars.iter().enumerate() {
        let ox = start_x + (idx as f64) * step;
        let is_lower = ch.is_ascii_lowercase();
        let (y0, h) = if is_lower {
            (top_y + glyph_h * 0.24, glyph_h * 0.76)
        } else {
            (top_y, glyph_h)
        };
        push_glyph_segments(ch, ox, y0, glyph_w, h, &mut segments);
    }

    let mut rgba = vec![0u8; (W * H * 4) as usize];
    if segments.is_empty() {
        return rgba_texture_asset(path, W, H, rgba);
    }

    let core_r = (glyph_h * 0.044).clamp(2.0, 3.2);
    let halo_sigma = (glyph_h * 0.068).clamp(3.0, 4.8);
    let max_d = core_r + halo_sigma * 2.1;
    let max_d_sq = max_d * max_d;

    for py in 0..H {
        let fy = f64::from(py) + 0.5;
        let row = (py * W) as usize;
        for px in 0..W {
            let fx = f64::from(px) + 0.5;
            let mut min_d_sq = max_d_sq;
            for seg in &segments {
                // Fast bounding-box rejection per segment.
                let min_x = seg[0].min(seg[2]) - max_d;
                let max_x = seg[0].max(seg[2]) + max_d;
                if fx < min_x || fx > max_x {
                    continue;
                }
                let min_y = seg[1].min(seg[3]) - max_d;
                let max_y = seg[1].max(seg[3]) + max_d;
                if fy < min_y || fy > max_y {
                    continue;
                }
                let d_sq = dist_sq_point_to_segment(fx, fy, seg[0], seg[1], seg[2], seg[3]);
                if d_sq < min_d_sq {
                    min_d_sq = d_sq;
                }
            }
            if min_d_sq >= max_d_sq {
                continue;
            }
            let d = sqrt_f64(min_d_sq);
            let core_cov = ((core_r + 0.9 - d) / 1.3).clamp(0.0, 1.0);
            // Bright cyan-mint rim around a softly translucent teal-blue stroke interior,
            // matching the outlined neon lettering in `01_real_fast_travel_station.png`.
            let rim_band = exp_f64(-((d - core_r * 0.92) * (d - core_r * 0.92)) / 2.2);
            let rim_glow = if d > core_r {
                let t = (d - core_r) / halo_sigma;
                exp_f64(-(t * t))
            } else {
                1.0
            };
            // Subtle holographic scanline modulation for Borderlands 2 ECHO/Fast-Travel feel.
            let scan = if (py & 1) == 0 { 1.0 } else { 0.88 };
            let alpha = ((core_cov * 0.94 + rim_band * 0.35 + (1.0 - core_cov) * rim_glow * 0.52)
                * scan)
                .clamp(0.0, 1.0);
            if alpha <= 0.025 {
                continue;
            }
            let cr = (0.10 + 0.38 * core_cov + 0.32 * rim_band).clamp(0.0, 1.0);
            let cg = (0.80 + 0.14 * core_cov + 0.06 * rim_band).clamp(0.0, 1.0);
            let cb = (0.90 + 0.10 * core_cov.max(rim_band)).clamp(0.0, 1.0);
            let off = (row + px as usize) * 4;
            rgba[off] = f64_to_u8(cr);
            rgba[off + 1] = f64_to_u8(cg);
            rgba[off + 2] = f64_to_u8(cb);
            rgba[off + 3] = f64_to_u8(alpha);
        }
    }

    rgba_texture_asset(path, W, H, rgba)
}

/// Decodes symbolic polyline strings (space-separated polylines of `-`-joined `xy` pairs on an
/// `a..i` x `a..m` grid where `c = 0.0` top and `k = 1.0` baseline) into pixel-space segments.
pub(super) fn push_glyph_segments(ch: char, ox: f64, y0: f64, gw: f64, gh: f64, out: &mut Vec<[f64; 4]>) {
    let decode_pt = |pair: &str| -> Option<(f64, f64)> {
        let mut bs = pair.bytes();
        let bx = bs.next()?;
        let by = bs.next()?;
        if !bx.is_ascii_lowercase() || !by.is_ascii_lowercase() {
            return None;
        }
        let x = f64::from(bx - b'a') / 8.0;
        let y = (f64::from(by - b'a') - 2.0) / 8.0;
        Some((ox + x * gw, y0 + y * gh))
    };
    for poly in glyph_polylines(ch).split_whitespace() {
        let mut prev: Option<(f64, f64)> = None;
        for pt in poly.split('-') {
            if let Some(cur) = decode_pt(pt) {
                if let Some(p) = prev {
                    out.push([p.0, p.1, cur.0, cur.1]);
                }
                prev = Some(cur);
            }
        }
    }
}

/// Clean geometric sans-serif polylines for procedural holographic banner lettering (`A-Z`,
/// `a-z`, `0-9`, `-`, `'`). Coordinates use lowercase grid letters (`x` in `a..i`, `y` in `a..m`
/// with `c` = top, `k` = baseline, `a` = ascender, `m` = descender).
pub(super) fn glyph_polylines(ch: char) -> &'static str {
    match ch {
        'A' => "ak-dc-fc-ik bh-hh",
        'B' => "bc-bk bc-gc-he-gg-bc gg-hi-gk-bk",
        'C' => "hd-gc-cc-bd-bj-ck-gk-hj",
        'D' => "bc-bk bc-fc-he-hi-fk-bk",
        'E' => "bc-bk bc-hc bg-gg bk-hk",
        'F' => "bc-bk bc-hc bg-gg",
        'G' => "hd-gc-cc-bd-bj-ck-hk-hg-eg",
        'H' => "bc-bk hc-hk bg-hg",
        'I' => "cc-gc ec-ek ck-gk",
        'J' => "hc-hi-gk-ck-bi",
        'K' => "bc-bk hc-bg df-hk",
        'L' => "bc-bk-hk",
        'M' => "ak-ac-eg-ic-ik",
        'N' => "bk-bc-hk-hc",
        'O' | '0' => "cc-gc-hd-hj-gk-ck-bj-bd-cc",
        'P' => "bk-bc-gc-hd-hf-gg-bg",
        'Q' => "cc-gc-hd-hj-gk-ck-bj-bd-cc fh-il",
        'R' => "bk-bc-gc-hd-hf-gg-bg eg-hk",
        'S' | '5' => "hd-gc-cc-bd-bf-cg-gg-hh-hj-gk-ck-bj",
        'T' => "ac-ic ec-ek",
        'U' => "bc-bj-ck-gk-hj-hc",
        'V' => "bc-ek-hc",
        'W' => "ac-ck-ef-gk-ic",
        'X' => "bc-hk hc-bk",
        'Y' => "bc-eg-hc eg-ek",
        'Z' => "bc-hc-bk-hk",
        // Complete geometric lowercase letters matching BL2's rounded-square Fast Travel title style.
        'a' => "cd-gd-he-hk hg-cg-bh-bj-ck-hk",
        'b' => "ba-bk bd-gd-he-hj-gk-bk",
        'c' => "he-gd-cd-be-bj-ck-gk-hj",
        'd' => "ha-hk hd-cd-be-bj-ck-hk",
        'e' => "bh-hh-he-gd-cd-be-bj-ck-gk-hj",
        'f' => "ga-ea-db-dk bd-gd",
        'g' => "hd-cd-be-bi-cj-hj hd-hl-gm-cm",
        'h' => "ba-bk bf-cd-gd-he-hk",
        'i' => "eb-ec ed-ek",
        'j' => "fb-fc fd-fl-em-cm",
        'k' => "ba-bk hd-bh eg-hk",
        'l' => "ea-ej-fk-gk",
        'm' => "bk-bd be-cd-ed-ee-ek ee-fd-gd-he-hk",
        'n' => "bk-bd be-cd-gd-he-hk",
        'o' => "cd-gd-he-hj-gk-ck-bj-be-cd",
        'p' => "bd-bm bd-gd-he-hj-gk-bk",
        'q' => "hd-hm hd-cd-be-bj-ck-hk",
        'r' => "bk-bd bf-dd-hd",
        's' => "he-gd-cd-be-bf-cg-gg-hh-hj-gk-ck-bj",
        't' => "ea-ej-fk-hk bd-hd",
        'u' => "bd-bj-ck-gk-hj hd-hk",
        'v' => "bd-ek-hd",
        'w' => "bd-ck-ef-gk-hd",
        'x' => "bd-hk hd-bk",
        'y' => "bd-bi-cj-hj hd-hl-gm-cm",
        'z' => "bd-hd-bk-hk",
        '1' => "cd-ec-ek ck-gk",
        '2' => "bd-cc-gc-hd-hf-bk-hk",
        '3' => "bc-gc-hd-gg-dg gg-hi-gk-bk",
        '4' => "gk-gc-bh-hh",
        '6' => "gc-cc-bd-bj-ck-gk-hj-hh-gg-bg",
        '7' => "bc-hc-dk",
        '8' => "cc-gc-hd-gg-cg-bd-cc cg-bi-ck-gk-hi-gg",
        '9' => "ck-gk-hj-hd-gc-cc-bd-bf-cg-hg",
        '-' => "bg-hg",
        '\'' => "ec-de",
        _ => "",
    }
}

pub(super) fn dist_sq_point_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len_sq = dx * dx + dy * dy;
    let t = if len_sq <= 1e-12 {
        0.0
    } else {
        (((px - x1) * dx + (py - y1) * dy) / len_sq).clamp(0.0, 1.0)
    };
    let cx = x1 + t * dx;
    let cy = y1 + t * dy;
    let ex = px - cx;
    let ey = py - cy;
    ex * ex + ey * ey
}

pub(super) fn dist_point_to_segment(px: f64, py: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    sqrt_f64(dist_sq_point_to_segment(px, py, x1, y1, x2, y2))
}

pub(super) fn try_blank_rgba_texture_template() -> Option<&'static TextureAsset> {
    static TEMPLATE: OnceLock<Option<TextureAsset>> = OnceLock::new();
    TEMPLATE
        .get_or_init(|| {
        // Build a minimal valid 832/46 1-export 1x1 PF_A8R8G8B8 Texture2D package in memory so
        // procedural RGBA TextureAssets can be cloned cleanly without exposing internal constructors.
        let names = [
            "None",
            "Core",
            "Class",
            "Texture2D",
            "Format",
            "ByteProperty",
            "EPixelFormat",
            "PF_A8R8G8B8",
            "ProceduralTex",
        ];
        let mut table = Vec::new();
        for name in names {
            let len = (name.len() + 1) as i32;
            table.extend_from_slice(&len.to_le_bytes());
            table.extend_from_slice(name.as_bytes());
            table.push(0);
            table.extend_from_slice(&[0u8; 8]);
        }
        let header_size: usize = 48;
        let imports_at = header_size + table.len();
        // One import: Core.Class -> Texture2D (index -1).
        for word in [1i32, 0, 2, 0, 0, 3, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        let exports_at = header_size + table.len();
        let payload_at = exports_at + 68;

        // Export payload: 4-byte NetIndex + Format ByteProperty + None + 16 zero bytes + 1x1 BGRA mip.
        let mut payload = Vec::new();
        payload.extend_from_slice(&0u32.to_le_bytes());
        // Tag: Format (4), ByteProperty (5), size=8, idx=0, detail=EPixelFormat (6), value=PF_A8R8G8B8 (7).
        for word in [4i32, 0, 5, 0, 8, 0, 6, 0, 7, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        // None terminator (name 0, number 0).
        payload.extend_from_slice(&0i32.to_le_bytes());
        payload.extend_from_slice(&0i32.to_le_bytes());
        // 16-byte pre-mip header + mip count (1) + flags (0) + decoded (4) + stored (4) + offset (0) + 4 px + w (1) + h (1).
        payload.extend_from_slice(&[0u8; 16]);
        for word in [1u32, 0, 4, 4, 0] {
            payload.extend_from_slice(&word.to_le_bytes());
        }
        payload.extend_from_slice(&[0u8; 4]);
        payload.extend_from_slice(&1u32.to_le_bytes());
        payload.extend_from_slice(&1u32.to_le_bytes());

        // Export row (68 bytes): class=-1, super=0, outer=0, name=8, number=0, archetype=0, flags=0.
        for word in [-1i32, 0, 0, 8, 0, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        table.extend_from_slice(&0u64.to_le_bytes());
        for word in [payload.len() as i32, payload_at as i32, 0, 0] {
            table.extend_from_slice(&word.to_le_bytes());
        }
        table.extend_from_slice(&[0u8; 20]);
        table.extend_from_slice(&payload);

        let version_word: u32 = 832 | (46 << 16);
        let summary_words: [u32; 12] = [
            0x9e2a_83c1,
            version_word,
            header_size as u32,
            0,
            0,
            names.len() as u32,
            header_size as u32,
            1,
            exports_at as u32,
            1,
            imports_at as u32,
            0,
        ];
        let mut data = Vec::with_capacity(header_size + table.len());
        for w in summary_words {
            data.extend_from_slice(&w.to_le_bytes());
        }
        data.extend_from_slice(&table);

        let pkg = Package::from_decoded(PathBuf::new(), "procedural_fast_travel".to_string(), data)
            .ok()?;
        read_texture(&pkg, 1, 4, &NoArrayTypes, Path::new(".")).ok()
    })
    .as_ref()
}

pub(super) fn rgba_texture_asset(path: &str, width: u32, height: u32, rgba: Vec<u8>) -> TextureAsset {
    // `ow_assets::texture::TextureAsset` is `#[non_exhaustive]` with no infallible constructor,
    // so `rasterize_holo_banner_texture` relies on the static minimal 1x1 package template;
    // cache decoding uses `try_blank_rgba_texture_template()` directly with zero panic path.
    let template = try_blank_rgba_texture_template()
        .expect("minimal 1x1 procedural Texture2D template must decode");
    let mut tex = template.clone();
    tex.path = path.to_string();
    tex.format = PixelFormat::A8R8G8B8;
    tex.cache_name.clear();
    tex.serialized_mip_count = 1;
    tex.mips.truncate(1);
    if let Some(mip) = tex.mips.first_mut() {
        let byte_len = u32::try_from(rgba.len()).unwrap_or(u32::MAX);
        mip.index = 0;
        mip.flags = 0;
        mip.decoded_bytes = byte_len;
        mip.stored_bytes = byte_len;
        mip.offset = 0;
        mip.width = width;
        mip.height = height;
        mip.rgba = rgba;
    }
    tex
}

// ------------------------------------------------------------------------------------------------ multi-map travel resolution & discovery (UNVERIFIED host stand-in)

/// Clean-room table mapping Borderlands 2 Fast Travel station / outpost object names to their
/// canonical base-game persistent map package stems (`<MapName>_P`, without `.upk`).
///
/// Object names and map package filenames are permitted by `AGENTS.md` rule 1.
/// **Status: UNVERIFIED** host stand-in (live cross-map transition carryover is unverified in the
/// running game).
pub(super) const KNOWN_STATION_TO_MAP: &[(&str, &str)] = &[
    ("Sanctuary", "Sanctuary_P"),
    ("SanctuaryAir", "SanctuaryAir_P"),
    ("Sanctuary_Hole", "Sanctuary_Hole_P"),
    ("SanctuaryHole", "Sanctuary_Hole_P"),
    ("SouthernShelf", "SouthernShelf_P"),
    ("SouthernShelfTown", "SouthernShelf_P"),
    ("LiarsBerg", "SouthernShelf_P"),
    ("Glacial", "Glacial_P"),
    ("GlacialIgloo", "Glacial_P"),
    ("GlacialIntro", "Glacial_P"),
    ("WindshearWaste", "Glacial_P"),
    ("ClaptrapsPlace", "Glacial_P"),
    ("IceEast", "Ice_P"),
    ("ThreeHornsDivide", "Ice_P"),
    ("Ice", "Ice_P"),
    ("IceWest", "Frost_P"),
    ("ThreeHornsValley", "Frost_P"),
    ("Frost", "Frost_P"),
    ("IceCanyon", "IceCanyon_P"),
    ("GoshDam", "Dam_P"),
    ("Dam", "Dam_P"),
    ("DamTop", "DamTop_P"),
    ("Interlude", "Interlude_P"),
    ("TundraExpress", "TundraExpress_P"),
    ("TundraExpressSecret", "TundraExpress_P"),
    ("Wilhelm", "TundraTrain_P"),
    ("TundraTrain", "TundraTrain_P"),
    ("TheFridge", "Fridge_P"),
    ("Fridge", "Fridge_P"),
    ("Outwash", "Outwash_P"),
    ("Grass", "Grass_P"),
    ("Grass_A", "Grass_P"),
    ("Grass_B", "Grass_P"),
    ("Grass_C", "Grass_P"),
    ("Caverns", "Caverns_P"),
    ("PandoraPark", "PandoraPark_P"),
    ("Cliffs", "Grass_Cliffs_P"),
    ("Grass_Cliffs", "Grass_Cliffs_P"),
    ("Cliffs_Boss", "Boss_Cliffs_P"),
    ("Boss_Cliffs", "Boss_Cliffs_P"),
    ("Lynchwood", "Grass_Lynchwood_P"),
    ("Grass_Lynchwood", "Grass_Lynchwood_P"),
    ("HyperionCity", "HyperionCity_P"),
    ("Ash", "Ash_P"),
    ("CraterLake", "CraterLake_P"),
    ("OnFireStone", "Fyrestone_P"),
    ("Fyrestone", "Fyrestone_P"),
    ("FyrestoneOneWay", "Stockade_P"),
    ("Stockade", "Stockade_P"),
    ("FinalBossAscent", "FinalBossAscent_P"),
    ("SouthpawFactory", "SouthpawFactory_P"),
    ("Cove", "Cove_P"),
    ("Luckys", "Luckys_P"),
    ("HypInterlude", "HypInterlude_P"),
    ("Boss_Volcano", "Boss_Volcano_P"),
    ("Volcano_Boss_A", "Boss_Volcano_P"),
    ("Volcano_Boss_B", "Boss_Volcano_P"),
];

/// Raw `FastTravelStationDefinition` properties decoded from a UE3 package (`Startup.upk`,
/// `GD_FastTravelStations_SF.upk`, or a synthetic test fixture).
///
/// **Status: UNVERIFIED** in the running game (property extraction is structural only).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedTravelDef {
    /// Full UE3 object path of the export (e.g. `"GD_FastTravelStations.Sanctuary.Sanctuary"`).
    pub export_path: String,
    /// Leaf station object name (e.g. `"Sanctuary"`, `"IceEast"`, `"GlacialIgloo"`).
    pub station_id: String,
    /// Display label from `StationDisplayName`, `OutpostDisplayName`, `StationSign`, or fallback.
    pub display_name: String,
    /// Persistent map package name from `StationLevelName` / `LevelName` (without `.upk`).
    pub level_name: String,
    /// True when `bInitiallyActive` is set on the definition export.
    pub initially_active: bool,
    /// True when `bSendOnly` is set (one-way exit station that is not a normal destination).
    pub send_only: bool,
}

/// One resolved or installed Fast Travel destination mapped to its persistent map `.upk` package
/// (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledTravelDestination {
    /// Station / outpost identifier (e.g. `"Sanctuary"`, `"SouthernShelf"`, `"ThreeHornsDivide"`,
    /// `"WindshearWaste"`).
    pub station_id: String,
    /// Human-readable outpost display name.
    pub display_name: String,
    /// Canonical persistent map package name without `.upk` (e.g. `"Sanctuary_P"`,
    /// `"SouthernShelf_P"`, `"Ice_P"`, `"Glacial_P"`).
    pub map_package_name: String,
    /// Resolved `<cooked_dir>/<map_package_name>.upk` path when present on disk.
    pub upk_path: Option<PathBuf>,
    /// True when this destination's map matches the currently loaded map.
    pub is_current_map: bool,
    /// True when `<map_package_name>.upk` exists on disk under `cooked_dir`.
    pub installed: bool,
}

/// Validated cross-map (or same-map) Fast Travel transition plan (**UNVERIFIED** host stand-in).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapTransitionRequest {
    /// Canonical target map package name without `.upk` (e.g. `"SouthernShelf_P"`).
    pub target_map_name: String,
    /// Target station / outpost identifier.
    pub target_station_id: String,
    /// Human-readable target display name.
    pub target_display_name: String,
    /// Target `<cooked_dir>/<target_map_name>.upk` path.
    pub target_upk_path: PathBuf,
    /// True when the destination resolves to the currently loaded map (in-map warp).
    pub is_same_map: bool,
}

impl MapTransitionRequest {
    /// Builds a deterministic [`ArrivalSpawnRequest`] for the destination map from this
    /// transition request and optional [`CampaignTravelCarryover`] (`UNVERIFIED`; lane WD-9).
    pub fn to_arrival_spawn_request(
        &self,
        source_map: Option<&str>,
        carryover: Option<&CampaignTravelCarryover>,
        fallback_spawn: ([f32; 3], f32),
    ) -> ArrivalSpawnRequest {
        let carryover_tag = carryover
            .and_then(|c| c.target_spawn_tag.as_deref())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let station_tag = {
            let trimmed = self.target_station_id.trim();
            (!trimmed.is_empty()).then_some(trimmed)
        };
        let arrival_tag = carryover_tag.or(station_tag);
        let travel_kind = if let Some(tag) = arrival_tag {
            infer_arrival_travel_kind(tag, source_map.is_some())
        } else if source_map.is_some() {
            ArrivalTravelKind::LevelPortal
        } else {
            ArrivalTravelKind::FastTravelStation
        };
        ArrivalSpawnRequest {
            target_map: self.target_map_name.clone(),
            arrival_tag: arrival_tag.map(str::to_string),
            source_map: source_map
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            travel_kind,
            fallback_spawn,
        }
    }
}

// ------------------------------------------------------------------------------------------------ map zone profiles & warp sequence state (lane WG1; UNVERIFIED host stand-in)

/// High-level biome / environment classification for Borderlands 2 maps
/// (**UNVERIFIED** host stand-in; lane WG1, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MapBiomeKind {
    SanctuaryHub,
    GlacialSnow,
    Tundra,
    AridBadlands,
    Industrial,
    CaveFacility,
    FrontEnd,
}

/// Host-side linear lighting and atmosphere tint hints for a [`MapBiomeKind`]
/// (**UNVERIFIED** host stand-in; lane PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
#[non_exhaustive]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BiomeAtmosphereHint {
    /// Ambient sky/fill linear RGB tint (`UNVERIFIED`).
    pub ambient_tint: [f32; 3],
    /// Directional sunlight linear RGB tint (`UNVERIFIED`).
    pub sun_tint: [f32; 3],
    /// Distance / height fog linear RGB tint (`UNVERIFIED`).
    pub fog_tint: [f32; 3],
    /// Baseline fog density scalar in `[0.0, 1.0]` (`UNVERIFIED`).
    pub fog_density: f32,
    /// Snowfall / cold-air particle intensity in `[0.0, 1.0]` (`UNVERIFIED`).
    pub snowfall_intensity: f32,
}

impl MapBiomeKind {
    /// Concise display label for menus and zone subtitles (`UNVERIFIED` host wording).
    pub const fn label(self) -> &'static str {
        match self {
            MapBiomeKind::SanctuaryHub => "Sanctuary Hub",
            MapBiomeKind::GlacialSnow => "Glacial Snow",
            MapBiomeKind::Tundra => "Tundra",
            MapBiomeKind::AridBadlands => "Arid Badlands",
            MapBiomeKind::Industrial => "Industrial",
            MapBiomeKind::CaveFacility => "Cave Facility",
            MapBiomeKind::FrontEnd => "Front End",
        }
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(self) -> BiomeAtmosphereHint {
        match self {
            MapBiomeKind::GlacialSnow => BiomeAtmosphereHint {
                ambient_tint: [0.76, 0.86, 1.0],
                sun_tint: [0.92, 0.96, 1.0],
                fog_tint: [0.72, 0.82, 0.94],
                fog_density: 0.35,
                snowfall_intensity: 0.75,
            },
            MapBiomeKind::Tundra => BiomeAtmosphereHint {
                ambient_tint: [0.78, 0.84, 0.92],
                sun_tint: [0.95, 0.94, 0.90],
                fog_tint: [0.68, 0.75, 0.82],
                fog_density: 0.28,
                snowfall_intensity: 0.30,
            },
            MapBiomeKind::AridBadlands => BiomeAtmosphereHint {
                ambient_tint: [0.94, 0.84, 0.72],
                sun_tint: [1.0, 0.92, 0.78],
                fog_tint: [0.86, 0.74, 0.60],
                fog_density: 0.22,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::Industrial => BiomeAtmosphereHint {
                ambient_tint: [0.80, 0.82, 0.86],
                sun_tint: [0.98, 0.94, 0.88],
                fog_tint: [0.64, 0.66, 0.70],
                fog_density: 0.25,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::CaveFacility => BiomeAtmosphereHint {
                ambient_tint: [0.58, 0.66, 0.74],
                sun_tint: [0.82, 0.86, 0.92],
                fog_tint: [0.42, 0.48, 0.54],
                fog_density: 0.42,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::SanctuaryHub => BiomeAtmosphereHint {
                ambient_tint: [0.88, 0.90, 0.94],
                sun_tint: [1.0, 0.96, 0.90],
                fog_tint: [0.78, 0.82, 0.88],
                fog_density: 0.18,
                snowfall_intensity: 0.0,
            },
            MapBiomeKind::FrontEnd => BiomeAtmosphereHint {
                ambient_tint: [0.85, 0.88, 0.92],
                sun_tint: [1.0, 0.95, 0.88],
                fog_tint: [0.74, 0.78, 0.84],
                fog_density: 0.20,
                snowfall_intensity: 0.0,
            },
        }
    }
}

/// Host-side zone profile metadata for a Borderlands 2 map (**UNVERIFIED** host stand-in;
/// lane WG1 / PHASE-B1-OPENING-MAPS, AI-assisted (Antigravity / Gemini 4 Neon)).
///
/// Map package stems and zone names are permitted by `AGENTS.md` rule 1; biome buckets,
/// recommended levels, music cues, vehicle/link flags, and enemy archetype hints are own-words
/// clean-room stand-ins (`UNVERIFIED` in the running game).
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapZoneProfile {
    /// Canonical map package stem without `.upk` (e.g. `"Sanctuary_P"`, `"Glacial_P"`).
    pub map_stem: String,
    /// Human-readable display name for the zone (e.g. `"Sanctuary"`, `"Windshear Waste"`).
    pub display_name: String,
    /// High-level biome classification (`UNVERIFIED`).
    pub biome: MapBiomeKind,
    /// Recommended Normal Mode level (`UNVERIFIED` host stand-in).
    pub recommended_level: u8,
    /// True for non-hostile hubs and front-end menus (`UNVERIFIED`).
    pub is_safe_hub: bool,
    /// True when the zone supports Catch-A-Ride vehicles (`UNVERIFIED` host stand-in).
    pub supports_vehicles: bool,
    /// Ordered adjacent / Fast Travel linked map stems (`UNVERIFIED` host stand-in).
    pub linked_travel_maps: Vec<String>,
    /// Clean-room host music track hint (`UNVERIFIED`).
    pub default_music_track_hint: String,
    /// Clean-room host enemy archetype hint, or `None` for safe hubs / front-end (`UNVERIFIED`).
    pub default_enemy_archetype_hint: Option<String>,
}

impl MapZoneProfile {
    /// Concise subtitle summarizing biome and level/hub status (`UNVERIFIED` host wording).
    pub fn subtitle(&self) -> String {
        if self.biome == MapBiomeKind::FrontEnd {
            format!("{} • Menu", self.biome.label())
        } else if self.is_safe_hub {
            format!("{} • Safe Hub", self.biome.label())
        } else {
            format!("{} • Lv. {}", self.biome.label(), self.recommended_level)
        }
    }

    /// Host-side biome lighting and atmosphere stand-in profile (`UNVERIFIED`).
    pub const fn atmosphere_hint(&self) -> BiomeAtmosphereHint {
        self.biome.atmosphere_hint()
    }
}

pub(super) struct KnownZoneSpec {
    pub(super) map_stem: &'static str,
    pub(super) display_name: &'static str,
    pub(super) biome: MapBiomeKind,
    pub(super) recommended_level: u8,
    pub(super) is_safe_hub: bool,
    pub(super) supports_vehicles: bool,
    pub(super) linked_maps: &'static [&'static str],
    pub(super) music_hint: &'static str,
    pub(super) enemy_hint: Option<&'static str>,
    pub(super) story_rank: u16,
    pub(super) aliases: &'static [&'static str],
}

