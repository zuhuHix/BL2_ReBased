//! Submodule of play::drawer. Split mechanically without logic changes
//! (AI-assisted (Antigravity / Gemini Helium Low)).

use super::*;

/// Exponential doorway transition time constant (seconds) for smooth per-camera bounded
/// `PostProcessVolume` blending across indoor/outdoor thresholds (e.g. Claptrap's Place,
/// Liar's Berg, and Sanctuary interiors; Wave 12; **UNVERIFIED** host blend rate).
#[allow(dead_code)]
pub(in crate::play) const DOORWAY_POST_PROCESS_BLEND_TAU_SEC: f32 = 0.25;

/// Minimum continuous field delta required before uploading updated [`PostProcessSettings`]
/// into [`SceneRenderer`], preventing redundant uploads on idle/converged frames (**UNVERIFIED**).
#[allow(dead_code)]
pub(in crate::play) const POST_PROCESS_UPLOAD_EPSILON: f32 = 1e-5;

/// Single-frame camera translation (UE3 uu) treated as a teleport, respawn, or Fast Travel cut
/// that snaps bounded `PostProcessVolume` settings immediately instead of blending (**UNVERIFIED**).
pub(in crate::play) const POST_PROCESS_TELEPORT_SNAP_UU: f32 = 512.0;

/// Computes the frame-rate-independent doorway blend factor `1 - exp(-dt / tau)` in `[0.0, 1.0]`
/// (clamping per-frame `dt` to `0.25 s` so tab-switch hitches never jump; **UNVERIFIED**).
#[allow(dead_code)]
pub(in crate::play) fn doorway_post_process_blend_alpha(dt_sec: f32) -> f32 {
    if !dt_sec.is_finite() || dt_sec <= 0.0 {
        return 0.0;
    }
    let dt = f64::from(dt_sec.min(0.25));
    let tau = f64::from(DOORWAY_POST_PROCESS_BLEND_TAU_SEC);
    let alpha = (1.0 - ow_core::num::exp_f64(-dt / tau)) as f32;
    if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    }
}

fn approx_eq_f32(a: f32, b: f32, eps: f32) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= eps
}

fn approx_eq_rgb(a: [f32; 3], b: [f32; 3], eps: f32) -> bool {
    approx_eq_f32(a[0], b[0], eps)
        && approx_eq_f32(a[1], b[1], eps)
        && approx_eq_f32(a[2], b[2], eps)
}

/// Returns `true` when two [`PostProcessSettings`] agree on discrete toggles and every
/// continuous GPU-uploaded grading/bloom/DOF/rim parameter within `eps` (**UNVERIFIED**).
pub(in crate::play) fn post_process_settings_approx_eq(
    a: &PostProcessSettings,
    b: &PostProcessSettings,
    eps: f32,
) -> bool {
    let eps = if eps.is_finite() && eps >= 0.0 { eps } else { 0.0 };
    if a.enable_bloom != b.enable_bloom || a.enable_dof != b.enable_dof {
        return false;
    }
    let rim_eq = match (a.rim_shader_color, b.rim_shader_color) {
        (Some(ra), Some(rb)) => approx_eq_rgb(ra, rb, eps),
        (None, None) => true,
        _ => false,
    };
    rim_eq
        && approx_eq_f32(a.bloom_scale, b.bloom_scale, eps)
        && approx_eq_f32(a.bloom_threshold, b.bloom_threshold, eps)
        && approx_eq_rgb(a.bloom_tint, b.bloom_tint, eps)
        && approx_eq_f32(
            a.bloom_screen_blend_threshold,
            b.bloom_screen_blend_threshold,
            eps,
        )
        && approx_eq_f32(a.dof_focus_distance, b.dof_focus_distance, eps)
        && approx_eq_f32(a.dof_focus_inner_radius, b.dof_focus_inner_radius, eps)
        && approx_eq_f32(a.dof_falloff_exponent, b.dof_falloff_exponent, eps)
        && approx_eq_f32(a.dof_max_near_blur_amount, b.dof_max_near_blur_amount, eps)
        && approx_eq_f32(a.dof_max_far_blur_amount, b.dof_max_far_blur_amount, eps)
        && approx_eq_f32(a.dof_blur_kernel_size, b.dof_blur_kernel_size, eps)
        && approx_eq_f32(a.tonemapper_scale, b.tonemapper_scale, eps)
        && approx_eq_f32(a.desaturation, b.desaturation, eps)
        && approx_eq_rgb(a.shadows, b.shadows, eps)
        && approx_eq_rgb(a.mid_tones, b.mid_tones, eps)
        && approx_eq_rgb(a.high_lights, b.high_lights, eps)
        && approx_eq_rgb(a.colorize, b.colorize, eps)
}

/// Smoothly interpolates `current` toward `target` by `alpha` in `[0.0, 1.0]`, snapping cleanly
/// to `target` once all continuous parameters are within [`POST_PROCESS_UPLOAD_EPSILON`] so
/// exponential doorway transitions converge deterministically (**UNVERIFIED**).
pub(in crate::play) fn blend_post_process_settings(
    current: &PostProcessSettings,
    target: &PostProcessSettings,
    alpha: f32,
) -> PostProcessSettings {
    let cur = current.sanitized();
    let tgt = target.sanitized();
    if !alpha.is_finite() || alpha <= 0.0 {
        return cur;
    }
    if alpha >= 1.0 {
        return tgt;
    }
    let t = alpha.clamp(0.0, 1.0);
    let lerp1 = |a: f32, b: f32| a + (b - a) * t;
    let lerp3 = |a: [f32; 3], b: [f32; 3]| [lerp1(a[0], b[0]), lerp1(a[1], b[1]), lerp1(a[2], b[2])];

    let rim_shader_color = match (cur.rim_shader_color, tgt.rim_shader_color) {
        (Some(a), Some(b)) => Some(lerp3(a, b)),
        (None, Some(b)) => Some(lerp3([0.0, 0.0, 0.0], b)),
        (Some(a), None) => {
            let faded = lerp3(a, [0.0, 0.0, 0.0]);
            if faded[0].max(faded[1]).max(faded[2]) <= 1e-4 {
                None
            } else {
                Some(faded)
            }
        }
        (None, None) => None,
    };

    let mut blended = tgt.clone();
    blended.bloom_scale = lerp1(cur.bloom_scale, tgt.bloom_scale);
    blended.bloom_threshold = lerp1(cur.bloom_threshold, tgt.bloom_threshold);
    blended.bloom_tint = lerp3(cur.bloom_tint, tgt.bloom_tint);
    blended.bloom_screen_blend_threshold = lerp1(
        cur.bloom_screen_blend_threshold,
        tgt.bloom_screen_blend_threshold,
    );
    blended.dof_focus_distance = lerp1(cur.dof_focus_distance, tgt.dof_focus_distance);
    blended.dof_focus_inner_radius = lerp1(cur.dof_focus_inner_radius, tgt.dof_focus_inner_radius);
    blended.dof_falloff_exponent = lerp1(cur.dof_falloff_exponent, tgt.dof_falloff_exponent);
    blended.dof_max_near_blur_amount = lerp1(cur.dof_max_near_blur_amount, tgt.dof_max_near_blur_amount);
    blended.dof_max_far_blur_amount = lerp1(cur.dof_max_far_blur_amount, tgt.dof_max_far_blur_amount);
    blended.dof_blur_kernel_size = lerp1(cur.dof_blur_kernel_size, tgt.dof_blur_kernel_size);
    blended.tonemapper_scale = lerp1(cur.tonemapper_scale, tgt.tonemapper_scale);
    blended.desaturation = lerp1(cur.desaturation, tgt.desaturation);
    blended.shadows = lerp3(cur.shadows, tgt.shadows);
    blended.mid_tones = lerp3(cur.mid_tones, tgt.mid_tones);
    blended.high_lights = lerp3(cur.high_lights, tgt.high_lights);
    blended.colorize = lerp3(cur.colorize, tgt.colorize);
    blended.rim_shader_color = rim_shader_color;

    if post_process_settings_approx_eq(&blended, &tgt, POST_PROCESS_UPLOAD_EPSILON)
        || post_process_settings_approx_eq(&cur, &blended, POST_PROCESS_UPLOAD_EPSILON)
    {
        tgt
    } else {
        blended
    }
}

/// Pushes dynamically blended [`PostProcessSettings`] onto [`SceneRenderer`] without replacing
/// the uploaded 256x16 colour-grading LUT or stomping any active `--live-tune` overrides
/// (`PostProcessPass::live_overrides` stays authoritative on top of `config.settings`; Wave 12,
/// **UNVERIFIED**).
pub(in crate::play) fn apply_live_post_process_to_renderer(
    renderer: &mut SceneRenderer,
    settings: &PostProcessSettings,
) {
    let sanitized = settings.sanitized();
    let pp_pass = renderer.post_process_mut();
    pp_pass.config_mut().settings = sanitized.clone();
    pp_pass.set_world_dof_and_bloom_from_settings(&sanitized);
}

/// Pushes smoothly blended [`PostProcessSettings`] together with the active Wave 23B
/// [`crate::postprocess::PostProcessVolumeTarget`] (applying `Scene_HighLights`, `Scene_MidTones`,
/// `Scene_Shadows`, `Bloom_Scale`, `DOF_FocusDistance`, and `vignette_brightness` onto
/// [`crate::postprocess::PostProcessConfig`]) while preserving LUT & `--live-tune` overrides
/// (Wave 23B `#1446` Live Ordering Trap #4; **UNVERIFIED**).
pub(in crate::play) fn apply_live_post_process_to_renderer_with_target(
    renderer: &mut SceneRenderer,
    settings: &PostProcessSettings,
    blended_target: crate::postprocess::PostProcessVolumeTarget,
) {
    let mut sanitized = settings.sanitized();
    blended_target.apply_to_settings(&mut sanitized);
    let pp_pass = renderer.post_process_mut();
    pp_pass.config_mut().settings = sanitized.clone();
    blended_target.apply_to_config(pp_pass.config_mut());
    pp_pass.set_world_dof_and_bloom_from_settings(&sanitized);
}

/// Forwards the active Wave 23B [`crate::ink::InkDistanceProfile`] fade distances cleanly into
/// `SceneRenderer`'s [`crate::postprocess::PostProcessPass`] far-ink dissolve uniform without
/// altering `#1393` Sobel defaults or `--live-tune` overrides (`#1446`; **UNVERIFIED**).
pub(in crate::play) fn sync_ink_distance_profile_to_renderer(
    renderer: &mut SceneRenderer,
    profile: crate::ink::InkDistanceProfile,
) {
    let clean = profile.sanitized();
    renderer
        .post_process_mut()
        .set_fog_ink_far_dissolve(clean.near_fade_start_uu, clean.far_fade_end_uu);
}

/// Appends down-state fallback banners and non-redundant status toasts for interactive `--play`
/// (shared by live draw and PNG capture; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host presentation gating).
///
/// When native Scaleform `HUDMovie` (`bl2_hud_ready`) is active, `p1.dying1` renders BL2's authentic
/// Fight For Your Life skull + bleed-out bar across `Downed | BleedingOut`, `p1.secondwind` renders
/// BL2's animated Second Wind banner, and real BL2 (`docs/verification/NATIVE_HUD_RING_AND_NOTIFICATIONS.md`)
/// has **no** top-center host status-toast bar (mission/discovery/ECHO notifications use native
/// Scaleform clips). We therefore restrict the fallback overlay banner to `DownPhase::Respawning`
/// ("NEW-U RECONSTRUCTION...", where `p1.dying1` is `"off"`) and suppress `rects_status_toast`
/// completely while `bl2_hud_ready == true`, keeping toasts strictly as a `!bl2_hud_ready` fallback.
pub(in crate::play) fn append_down_and_toast_overlay_rects(
    rects: &mut Vec<crate::overlay::Rect>,
    width: u32,
    height: u32,
    down_phase: DownPhase,
    ffyl_remaining_ratio: Option<f32>,
    second_wind_active: bool,
    status_toast: Option<&str>,
    bl2_hud_ready: bool,
) {
    let draw_down_fallback = if bl2_hud_ready {
        down_phase == DownPhase::Respawning
    } else {
        down_phase != DownPhase::Alive || second_wind_active
    };
    if draw_down_fallback {
        rects.extend(crate::overlay::rects_down_state_overlay(
            width,
            height,
            down_phase,
            ffyl_remaining_ratio,
            second_wind_active,
        ));
    }
    if !bl2_hud_ready
        && let Some(toast) = status_toast.map(str::trim).filter(|s| !s.is_empty())
    {
        // Always suppress the plain `"SECOND WIND!"` toast box (the dedicated Second Wind banner
        // owns it and outlasts/precedes the 3.5 s toast timer without a stray 1 s pop-in).
        let is_redundant_down_toast = toast.eq_ignore_ascii_case("SECOND WIND!")
            || (matches!(down_phase, DownPhase::Downed | DownPhase::BleedingOut)
                && toast.eq_ignore_ascii_case("FIGHT FOR YOUR LIFE!"))
            || (matches!(down_phase, DownPhase::BleedingOut | DownPhase::Respawning)
                && toast.eq_ignore_ascii_case("NEW-U RECONSTRUCTION..."));
        if !is_redundant_down_toast {
            rects.extend(crate::overlay::rects_status_toast(width, height, toast));
        }
    }
}

/// Maps a [`crate::projectiles::ProjectileVisualStyle`] onto [`crate::vfx::ProjectileVfxKind`]
/// so Torgue gyrojets, rockets, thrown Tediore guns, E-Tech/elemental plasma, and standard tracers
/// all route through `W6-12`'s unified visible projectile FX pipeline (**UNVERIFIED**).
const fn projectile_visual_style_to_vfx_kind(
    style: crate::projectiles::ProjectileVisualStyle,
) -> crate::vfx::ProjectileVfxKind {
    use crate::projectiles::ProjectileVisualStyle;
    use crate::vfx::ProjectileVfxKind;
    match style {
        ProjectileVisualStyle::TorgueGyrojet => ProjectileVfxKind::TorgueGyrojet,
        ProjectileVisualStyle::Rocket => ProjectileVfxKind::Rocket,
        ProjectileVisualStyle::TedioreThrow => ProjectileVfxKind::TedioreThrow,
        ProjectileVisualStyle::ElementalPlasma => ProjectileVfxKind::EtechPlasma,
        ProjectileVisualStyle::BulletTracer => ProjectileVfxKind::BulletTracer,
    }
}

/// Feeds live [`ProjectileWorld`] render samples (Torgue gyrojets, rockets, spinning Tediore
/// throws, elemental plasma, and normal bullets) and [`ExplosionVfxEvent`] detonations into
/// [`VfxState`]'s `W6-12` visible 3D projectile trail & explosion VFX pipeline (zero overhead
/// when empty; clean-room host visual approximation, **UNVERIFIED**).
pub fn render_projectile_visual_frame(vfx: &mut VfxState, frame: &ProjectileVisualFrame) {
    render_projectile_visual_frame_with_surface(
        vfx,
        frame,
        crate::vfx::ImpactSurfaceKind::Metal,
        crate::vfx::ImpactDecalKind::BulletHole,
    );
}

/// Surface-aware variant of [`render_projectile_visual_frame`] that classifies impact particles
/// and decals from `impact_surface` / `impact_decal`, suppresses elemental sparks for
/// [`DamageElement::Normal`] impacts (preventing orange sparks inside snow puffs), and emits
/// clean dust trail puffs for 3D tumbling boulders (rendered as solid 3D meshes by
/// [`Dynamic3dPropRenderer`]; **UNVERIFIED**).
pub fn render_projectile_visual_frame_with_surface(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    impact_surface: crate::vfx::ImpactSurfaceKind,
    impact_decal: crate::vfx::ImpactDecalKind,
) {
    if frame.is_empty() {
        return;
    }
    for sample in &frame.samples {
        if sample.kind == crate::projectiles::ProjectileKind::ThrownRock {
            continue;
        }
        let pos = [sample.pos[0] as f32, sample.pos[1] as f32, sample.pos[2] as f32];
        let prev_pos = [
            sample.prev_pos[0] as f32,
            sample.prev_pos[1] as f32,
            sample.prev_pos[2] as f32,
        ];
        if !pos.iter().all(|c| c.is_finite()) || !prev_pos.iter().all(|c| c.is_finite()) {
            continue;
        }
        let vel_dir = [sample.vel[0] as f32, sample.vel[1] as f32, sample.vel[2] as f32];
        let vfx_kind = projectile_visual_style_to_vfx_kind(sample.visual_style());
        let vfx_elem = damage_element_to_vfx(sample.element);
        let _ = vfx.spawn_projectile_trail_fx(pos, prev_pos, vel_dir, vfx_kind, vfx_elem);
    }
    for rock in &frame.thrown_rocks {
        let pos = [rock.pos[0] as f32, rock.pos[1] as f32, rock.pos[2] as f32];
        let vel_dir = [rock.vel[0] as f32, rock.vel[1] as f32, rock.vel[2] as f32];
        if !pos.iter().all(|c| c.is_finite()) || !vel_dir.iter().all(|c| c.is_finite()) {
            continue;
        }
        // Solid 3D tumbling boulder mesh is rendered in `Dynamic3dPropRenderer`; emit clean
        // snow/rock dust trail puffs behind it instead of a glowing Tediore-throw ribbon.
        let dust_rgb = if rock.is_ice_rock {
            [0.72, 0.88, 1.0]
        } else {
            [0.64, 0.58, 0.50]
        };
        for &dust in &rock.dust_trail_points {
            if dust.iter().all(|c| c.is_finite()) {
                let _ = vfx.spawn_rocket_smoke_puff(dust, vel_dir, dust_rgb);
            }
        }
    }
    for exp in &frame.explosions {
        let origin = [exp.origin[0] as f32, exp.origin[1] as f32, exp.origin[2] as f32];
        let normal = [exp.normal[0] as f32, exp.normal[1] as f32, exp.normal[2] as f32];
        if !origin.iter().all(|c| c.is_finite()) {
            continue;
        }
        let radius_uu = if exp.radius.is_finite() && exp.radius > 0.0 {
            exp.radius as f32
        } else {
            96.0
        };
        let vfx_elem = damage_element_to_vfx(exp.element);
        if exp.element == DamageElement::Explosive && radius_uu >= 280.0 {
            let _ = vfx.spawn_boom_bewm_cannonball_burst(origin, normal, radius_uu);
        } else {
            let _ = vfx.spawn_projectile_explosion_fx(origin, normal, radius_uu, vfx_elem);
        }
    }
    for &(pos, normal, elem) in &frame.impacts {
        let is_normal = matches!(elem, DamageElement::Normal);
        if !is_normal {
            let vfx_elem = damage_element_to_vfx(elem);
            let _ = vfx.spawn_elemental_impact(pos, normal, vfx_elem);
        }
        let elem_rgb = if is_normal {
            None
        } else {
            Some(element_vfx_color(elem))
        };
        let _ = vfx.spawn_surface_bullet_impact(pos, normal, impact_surface);
        let _ = vfx.spawn_surface_impact(pos, normal, impact_surface, elem_rgb);
        let _ = vfx.spawn_impact_decal(pos, normal, 8.5, impact_decal);
    }
    for &(start, end, elem) in &frame.elemental_tracers {
        vfx.spawn_tracer(start, end, element_vfx_color(elem));
    }
    for &(pos, normal, elem) in &frame.shield_hits {
        let _ = vfx.spawn_shield_hit_ripple(pos, normal, damage_element_to_vfx(elem));
    }
    for &(center, radius, elem) in &frame.shield_breaks {
        let _ = vfx.spawn_shield_break_burst(center, radius, elem.map(damage_element_to_vfx));
    }
    for &(pos, normal, elem) in &frame.crit_sparks {
        let _ = vfx.spawn_crit_spark(pos, normal, damage_element_to_vfx(elem));
    }
    for &(pos, rarity_rgb) in &frame.loot_opens {
        let _ = vfx.spawn_loot_open_fx(pos, rarity_rgb);
    }
    for &next_target in &frame.phaselock_kills {
        let _ = vfx.interrupt_phaselock_timeline_for_kill(next_target);
    }
}

/// Duration (seconds) over which newly launched physical projectiles (e.g. Torgue gyrojets)
/// visually blend smoothly from the 3D weapon `Muzzle` socket onto their eye-aimed simulation
/// trajectory (`W6-12` / `W6-9`; **UNVERIFIED** host presentation polish).
const PROJECTILE_MUZZLE_BLEND_SEC: f64 = 0.08;

#[allow(dead_code)]
pub(in crate::play) fn render_projectile_visual_frame_with_muzzle(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    muzzle: Option<[f32; 3]>,
) {
    render_projectile_visual_frame_with_muzzle_and_surface(
        vfx,
        frame,
        muzzle,
        crate::vfx::ImpactSurfaceKind::Metal,
        crate::vfx::ImpactDecalKind::BulletHole,
    );
}

pub(in crate::play) fn render_projectile_visual_frame_with_muzzle_and_surface(
    vfx: &mut VfxState,
    frame: &ProjectileVisualFrame,
    muzzle: Option<[f32; 3]>,
    impact_surface: crate::vfx::ImpactSurfaceKind,
    impact_decal: crate::vfx::ImpactDecalKind,
) {
    if frame.is_empty() {
        return;
    }
    if !frame.elemental_tracers.is_empty()
        && let Some(m) = muzzle
    {
        vfx.spawn_muzzle_flash(m, 10.5);
    }
    let mut adjusted = frame.clone();
    if let Some(m) = muzzle
        && m.iter().all(|c| c.is_finite())
    {
        let m64 = [f64::from(m[0]), f64::from(m[1]), f64::from(m[2])];
        for (start, _, _) in &mut adjusted.elemental_tracers {
            *start = m;
        }
        for sample in &mut adjusted.samples {
            if sample.age_s.is_finite()
                && sample.age_s >= 0.0
                && sample.age_s < PROJECTILE_MUZZLE_BLEND_SEC
            {
                let t = (sample.age_s / PROJECTILE_MUZZLE_BLEND_SEC).clamp(0.0, 1.0);
                let prev_t = ((sample.age_s - 0.016).max(0.0) / PROJECTILE_MUZZLE_BLEND_SEC)
                    .clamp(0.0, 1.0);
                for axis in 0..3 {
                    sample.pos[axis] = m64[axis] + (sample.pos[axis] - m64[axis]) * t;
                    sample.prev_pos[axis] =
                        m64[axis] + (sample.prev_pos[axis] - m64[axis]) * prev_t;
                }
            }
        }
    }
    render_projectile_visual_frame_with_surface(vfx, &adjusted, impact_surface, impact_decal);
}

/// Primes equipped 3D weapon thumbnails directly from already-loaded [`LoadoutVisuals`] (zero `.upk` re-decode).
pub(in crate::play) fn prime_equipped_weapon_thumbs(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    thumbs: &mut InventoryThumbLayer,
    view: &InventoryOverlayView,
    weapons: Option<&LoadoutVisuals>,
) {
    let Some(weapons) = weapons else {
        return;
    };
    let refs: [Option<&WeaponVisualSlot>; MAX_LOADOUT_SLOTS] =
        std::array::from_fn(|idx| weapons.slot(idx));
    thumbs.prime_from_loadout_visuals(device, queue, view, &refs);
}

/// Builds [`InspectViewParams`] for a weapon or non-weapon gear item in Inspect mode, preserving user
/// `inspect_zoom` scaling on top of the calibrated base zoom and card-clearing NDC center offset (`UNVERIFIED`).
pub(in crate::play) fn inspect_view_params_for_item(
    yaw_deg: f32,
    pitch_deg: f32,
    inspect_zoom: f32,
    is_weapon: bool,
) -> InspectViewParams {
    let base_zoom = if is_weapon {
        INSPECT_WEAPON_BASE_ZOOM
    } else {
        INSPECT_GEAR_BASE_ZOOM
    };
    InspectViewParams::new(yaw_deg, pitch_deg, inspect_zoom * base_zoom)
        .with_center_offset_ndc(INSPECT_WEAPON_CENTER_OFFSET_NDC)
}

/// Renders the inspected 3D weapon or 3D gear item (`Shield`, `GrenadeMod`, `ClassMod`, `Relic`) large &
/// centered over the procedural BL2 Vault Arch SDF backdrop before `WindowedUiLayer` overlays the plain blue
/// `mainCard` and Inspect tooltip strip.
#[allow(clippy::too_many_arguments)]
pub(in crate::play) fn render_inspect_weapon_layer(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    format: wgpu::TextureFormat,
    size: (u32, u32),
    view: &InventoryOverlayView,
    cooked: &Option<PathBuf>,
    inventory_thumbs: &mut Option<InventoryThumbLayer>,
    weapons: Option<&LoadoutVisuals>,
    weapon_builder: Option<&mut crate::inventory_thumbs::ThumbWeaponAssembler<'_>>,
    gear_builder: Option<&mut ThumbGearAssembler<'_>>,
) {
    let Some(card) = view.selected_card.as_ref() else {
        return;
    };
    let params = inspect_view_params_for_item(
        view.inspect_yaw_deg,
        view.inspect_pitch_deg,
        view.inspect_zoom,
        card.is_weapon,
    );

    if !card.is_weapon {
        let (Some(gear_kind), Some(spec)) = (card.gear_slot, view.gear_visual(card.id)) else {
            return;
        };
        if !spec.has_3d_asset() {
            return;
        }
        let thumbs = inventory_thumbs
            .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));
        let _ = thumbs.render_inspect_gear_with_assembler(
            device,
            queue,
            encoder,
            target,
            format,
            size,
            card.id,
            gear_kind,
            spec,
            card.rarity_color,
            params,
            gear_builder,
        );
        return;
    }

    let Some(slot) = view.weapon_slot(card.id) else {
        return;
    };
    let thumbs = inventory_thumbs
        .get_or_insert_with(|| InventoryThumbLayer::new(device, format, cooked.clone()));

    // Zero-decode fast path: if the inspected weapon is currently in Maya's equipped 4-slot loadout,
    // reuse its already-assembled `WeaponVisualSlot` directly!
    if let Some(weapons) = weapons
        && let Some(eq_idx) = view
            .equipped_weapons
            .iter()
            .position(|c| c.as_ref().is_some_and(|w| w.id == card.id))
        && let Some(visual) = weapons.slot(eq_idx)
    {
        let _ = thumbs.render_inspect_weapon_from_visual(
            device, queue, encoder, target, format, size, card.id, slot, visual, params,
        );
        return;
    }

    let _ = thumbs.render_inspect_weapon(
        device,
        queue,
        encoder,
        target,
        format,
        size,
        card.id,
        slot,
        params,
        weapon_builder,
    );
}

/// Strips the 4 fallback 2D hip-fire crosshair ticks centered on the viewport when aiming down
/// sights or looking through a magnifying scope (`hide_hip_crosshair = true`), while keeping any
/// fallback status bars or ammo readout panels intact (lane WE-INT; **UNVERIFIED**).
pub(in crate::play) fn strip_center_hip_crosshair_rects(rects: &mut Vec<crate::overlay::Rect>, width: u32, height: u32) {
    if width == 0 || height == 0 {
        return;
    }
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    rects.retain(|rc| {
        let inside_center = rc.x0 >= cx - 12.0
            && rc.x1 <= cx + 12.0
            && rc.y0 >= cy - 12.0
            && rc.y1 <= cy + 12.0;
        !inside_center
    });
}

/// Encodes Maya's first-person arms and attached 3D Gestalt weapon onto `hdr_target`, returning
/// the shared first-person reverse-Z depth texture view (`arms.depth_texture_view()`) for
/// viewmodel-aware post-process / comic-ink passes (lane L8-2 handoff for L8-1).
#[allow(clippy::too_many_arguments)]
fn encode_viewmodel_pass<'a>(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    enc: &mut wgpu::CommandEncoder,
    hdr_target: &wgpu::TextureView,
    size: (u32, u32),
    view: &ViewPose,
    lighting: &crate::render::Lighting,
    feel_offset: ([f32; 3], [f32; 3]),
    combat_viewmodel_pose: CombatViewmodelPose,
    hide_viewmodel: bool,
    live_viewmodel_hfov_deg: Option<f32>,
    active_wake_elapsed: Option<f32>,
    arms: &'a mut Option<crate::anim::arms::ArmsLayer>,
    weapons: &mut Option<LoadoutVisuals>,
) -> Result<Option<&'a wgpu::TextureView>, String> {
    if hide_viewmodel {
        return Ok(None);
    }
    let weapon_family = weapons
        .as_ref()
        .map(LoadoutVisuals::active_family)
        .unwrap_or(WeaponFamily::Pistol);
    let arms_unarmed_pre = arms
        .as_ref()
        .is_some_and(crate::anim::arms::ArmsLayer::is_unarmed);
    let pose = combat_viewmodel_pose.sanitized();
    // Keep hipfire/sprint foreground FirstPersonMeshFOV locked (`45°` Pistol/Shotgun/AR/Sniper/Launcher,
    // `50°` SMG, `60°` Unarmed) while smoothly narrowing foreground viewmodel FOV during ADS (`0.78x`
    // base, e.g. `45° -> 35.1°`; `UNVERIFIED` host ADS feel polish) unless `--live-tune` overrides it.
    let locked_vm_vfov = live_viewmodel_hfov_deg
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(10.0, 120.0))
        .unwrap_or_else(|| {
            let base = crate::anim::arms::foreground_fov_for_stance(weapon_family, arms_unarmed_pre);
            let ads_narrow_fov = (!arms_unarmed_pre).then(|| (base * 0.78).max(28.0));
            crate::anim::arms::foreground_viewmodel_vfov_deg_for_stance(
                weapon_family,
                arms_unarmed_pre,
                pose.ads_blend,
                ads_narrow_fov,
            )
        });
    if let Some(arms) = arms.as_mut() {
        // Keep wake-up intro hands strictly on a single 1x clock across arbitrary render frame rates
        // (60/144/240+ FPS) so `ArmsLayer::encode` never double-advances `native_action_elapsed`.
        if let Some(elapsed) = active_wake_elapsed {
            arms.sync_unarmed_intro_time(elapsed);
        }
        arms.set_viewmodel_fov_deg(Some(locked_vm_vfov));
        // When native `Hands_Siren` clips drive the arms, zero procedural `melee_t` so the
        // procedural melee swing (`dx=+11, dy=-12, pitch=-0.24, roll=-0.38`) never double-stacks
        // on top of the cooked `Siren_1st.Melee` clip and levers shoulders into the viewport.
        let arms_pose = if arms.has_native_clips() {
            CombatViewmodelPose {
                melee_t: 0.0,
                ..pose
            }
        } else {
            pose
        };
        let locked_arms_feel = if arms_pose.is_neutral() {
            crate::viewmodel::clamp_viewmodel_offset_near_plane_safe(feel_offset.0, feel_offset.1)
        } else {
            let eye_socket_cam = arms
                .ads_reference_weapon_in_camera_space()
                .and_then(|aff| {
                    weapons
                        .as_ref()
                        .and_then(LoadoutVisuals::active_slot)
                        .and_then(|slot| crate::viewmodel::compute_eye_socket_camera_pos_uu(&aff, slot))
                });
            let (dpos, drot) = crate::viewmodel::ads_rig_camera_offset_for_arms(
                weapon_family,
                arms_pose,
                arms.native_sight_idle_weapon_delta(),
                eye_socket_cam,
            );
            let clean = |v: f32| if v.is_finite() { v } else { 0.0 };
            crate::viewmodel::clamp_viewmodel_offset_near_plane_safe(
                [
                    clean(feel_offset.0[0]) + dpos[0],
                    clean(feel_offset.0[1]) + dpos[1],
                    clean(feel_offset.0[2]) + dpos[2],
                ],
                [
                    clean(feel_offset.1[0]) + drot[0],
                    clean(feel_offset.1[1]) + drot[1],
                    clean(feel_offset.1[2]) + drot[2],
                ],
            )
        };
        arms.set_feel_offset(locked_arms_feel);
        arms.encode(device, queue, enc, hdr_target, size, lighting)?;
    }
    let arms_unarmed = arms
        .as_ref()
        .is_some_and(crate::anim::arms::ArmsLayer::is_unarmed);
    let vm_depth = arms
        .as_ref()
        .and_then(crate::anim::arms::ArmsLayer::depth_texture_view);
    if !arms_unarmed
        && let Some(weapons) = weapons.as_mut()
        && weapons.slot_count() > 0
    {
        let bone = arms
            .as_ref()
            .and_then(crate::anim::arms::ArmsLayer::weapon_attachment);
        let native_arms = arms
            .as_ref()
            .is_some_and(crate::anim::arms::ArmsLayer::has_native_clips);
        if bone.is_none() {
            weapons.set_combat_pose(
                combat_viewmodel_pose.ads_blend,
                combat_viewmodel_pose.melee_t,
                combat_viewmodel_pose.grenade_t,
            );
        } else {
            weapons.set_combat_pose(0.0, 0.0, 0.0);
        }
        if let Some((action, elapsed, duration)) = arms
            .as_ref()
            .map(crate::anim::arms::ArmsLayer::active_action_anim_state)
        {
            weapons.sync_action_animation(action, elapsed, duration);
        }
        weapons.set_viewmodel_fov_deg(Some(locked_vm_vfov));
        weapons.encode_with_arms_mode(
            device,
            queue,
            enc,
            hdr_target,
            size,
            view,
            lighting,
            bone.as_ref(),
            native_arms,
            vm_depth,
            feel_offset,
        )?;
    }
    Ok(vm_depth)
}

/// Extracts NaN-sanitized [`crate::render::AuroraSkyParams`] from the active frame [`Lighting`],
/// guaranteeing strict `0.0` emission during daytime or when `aurora_intensity <= 1e-4`
/// (zero `ORACLE-LIVE-3` daytime regression; Wave 32, **UNVERIFIED** host sky-dome wiring).
pub fn resolve_aurora_sky_params(lighting: &crate::render::Lighting) -> crate::render::AuroraSkyParams {
    let fog = lighting.fog.sanitized();
    let explicitly_disabled = fog
        .enable_aurora_override
        .is_some_and(|v| !v.is_finite() || v <= 1e-4);
    let intensity = if explicitly_disabled
        || !fog.aurora_intensity.is_finite()
        || fog.aurora_intensity <= 1e-4
    {
        0.0
    } else {
        fog.aurora_intensity
    };
    crate::render::AuroraSkyParams {
        primary_rgb: fog.aurora_primary_rgb,
        secondary_rgb: fog.aurora_secondary_rgb,
        ribbon_phase: fog.aurora_ribbon_phase,
        intensity,
    }
    .sanitized()
}

/// The scene with pawns and glowing 3D VFX drawn inside its reverse-Z pass, followed by Maya's first-person arms and
/// attached 3D Gestalt weapon sharing Maya's cleared first-person reverse-Z depth buffer (lanes H6-SKIN, H-PAWNS, G4).
/// When `hide_viewmodel` is true (e.g. Inventory open, Front-End menu, or magnifying scope zoom), first-person arms
/// and weapon are suppressed cleanly.
#[allow(clippy::too_many_arguments)]
pub(in crate::play) fn draw_world(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::TextureView,
    size: (u32, u32),
    vp: &Mat4,
    view: &ViewPose,
    lighting: &crate::render::Lighting,
    feel_offset: ([f32; 3], [f32; 3]),
    combat_viewmodel_pose: CombatViewmodelPose,
    backdrop: InventoryBackdropParams,
    hide_viewmodel: bool,
    live_viewmodel_hfov_deg: Option<f32>,
    active_wake_elapsed: Option<f32>,
    renderer: &mut SceneRenderer,
    bsp_renderer: &mut Option<BspRenderer>,
    arms: &mut Option<crate::anim::arms::ArmsLayer>,
    weapons: &mut Option<LoadoutVisuals>,
    vfx_renderer: &mut Option<VfxRenderer>,
    vfx_state: &VfxState,
    ambient_vfx: Option<&AmbientVfxState>,
    pawns: &mut Option<PawnLayer>,
    rerez_maya: &mut RerezMayaRenderer,
    podium_maya: &mut RerezMayaRenderer,
    story_actors: &mut crate::story_actors::StoryActorLayer,
    story_actor_instances: &[crate::story_actors::StoryActorDrawInstance],
    loot_container_meshes: &mut crate::loot_meshes::LootContainerMeshLayer,
    loot_container_updates: &[crate::interact::LootContainerTransformUpdate],
    world_pickups: &mut crate::loot_meshes::WorldPickupMeshLayer,
    loot_pickups_3d: &[crate::loot::LootPickup3dVisual],
    world_skeletal_props: &mut WorldSkeletalPropLayer,
    dynamic_3d_props: &mut Option<Dynamic3dPropRenderer>,
    thrown_rocks: &[crate::projectiles::ThrownRockVisualSample],
    claptrap_eye_pickup_pose: Option<([f32; 3], f32)>,
    world_elapsed_secs: f32,
    gear_builder: Option<&mut GearSlotBuilder>,
    weapon_builder: Option<&mut WeaponSlotBuilder>,
    prewarmed_startup: Option<&ow_package::package::Package>,
    rerez_visual: Option<RerezMayaVisual>,
    menu_podium_avatar: Option<([f32; 3], Rotator)>,
    active_podium_class: VaultHunterClass,
    cooked: Option<&Path>,
) -> Result<(), String> {
    renderer.set_world_time_sec(world_elapsed_secs);
    // Wave 32: feed live NaN-sanitized night-sky aurora borealis parameters into `SceneRenderer`
    // on every world frame (strict `0.0` during daytime -> bit-identical daytime sky; UNVERIFIED).
    renderer.set_aurora_sky(resolve_aurora_sky_params(lighting));
    // Wave 9C (#1338): forward live world sun direction into PostProcessPass so radial crepuscular
    // light shafts track active sun azimuth/elevation (and turn off cleanly at night / zero sun).
    {
        let sun_active = lighting.sun.iter().any(|&c| c.is_finite() && c > 1e-4);
        let live_sun_dir = if sun_active {
            let sd = lighting.sun_direction;
            let len_sq = f64::from(sd[0]) * f64::from(sd[0])
                + f64::from(sd[1]) * f64::from(sd[1])
                + f64::from(sd[2]) * f64::from(sd[2]);
            if sd.iter().all(|c| c.is_finite()) && len_sq.is_finite() && len_sq > 1e-6 {
                let inv = 1.0 / sqrt_f64(len_sq);
                Some([
                    (f64::from(sd[0]) * inv) as f32,
                    (f64::from(sd[1]) * inv) as f32,
                    (f64::from(sd[2]) * inv) as f32,
                ])
            } else {
                renderer.post_process().light_shafts().toward()
            }
        } else {
            None
        };
        renderer
            .post_process_mut()
            .set_light_shaft_sun_direction(live_sun_dir);
    }
    let scene_fmt = renderer.scene_color_format();
    let twilight_weight = lighting.fog.sky_twilight_weight.clamp(0.0, 1.0);
    // Wave 43 (#1458 Finding #3): `SceneRenderer::encode_with_hooks` runs Pass 3
    // (`fullscreen_height_fog`) over the entire Pass-2 opaque depth buffer right after
    // `hooks.world_opaque`. Disable inline fog on every Pass-2 world-opaque layer whenever Pass 3
    // is active (or fog is disabled by `DebugPassMode`) so story actors, pawns, Re-Rez/podium
    // Maya, world skeletal props, dynamic 3D props, loot/pickups, and `--play` BSP are never
    // double-fogged, while keeping `lighting` untouched for `post_ink_translucent` (`vfx` /
    // `ambient_vfx`) and standalone/non-invertible fallbacks (**UNVERIFIED** against live
    // `Borderlands2.exe` pass ordering).
    let pass_mode = renderer.debug_pass_mode();
    let fog_disabled_by_debug_mode = matches!(
        pass_mode,
        crate::render::DebugPassMode::NoFogNoPost
            | crate::render::DebugPassMode::NoDShadowNoFogNoPost
    );
    let fullscreen_fog_active = fullscreen_height_fog_active_for_pass(lighting, pass_mode, vp);
    let strip_opaque_inline_fog = fullscreen_fog_active || fog_disabled_by_debug_mode;
    let opaque_lighting =
        world_opaque_lighting_for_fullscreen_fog(lighting, strip_opaque_inline_fog);
    let prop_lighting = world_opaque_lighting_for_fullscreen_fog(
        &renderer.world_prop_lighting(),
        strip_opaque_inline_fog,
    );
    let (shadow_vp, shadow_params) = renderer.frame_directional_shadow(vp, view.eye, size);
    let draw_bsp = if let Some(bsp) = bsp_renderer.as_mut()
        && bsp.batch_count() > 0
    {
        // Wave 9C (#1334): ensure BSP binds SceneRenderer's real-time directional sun shadow map
        // (including after map reload / dynamic BSP attach) and syncs the per-frame shadow matrix.
        if !bsp.has_directional_shadow_map() {
            bsp.set_directional_shadow_map(
                device,
                renderer.directional_shadow_view(),
                renderer.directional_shadow_sampler(),
            );
        }
        bsp.set_directional_shadow(shadow_vp, shadow_params);
        let cam = crate::bsp_draw::BspCameraUniform::new(*vp, view.eye);
        let mut light = opaque_lighting.to_bsp_uniform();
        light.fog = light.fog.with_twilight_weight(twilight_weight);
        let _ = bsp.write_uniforms(&cam, &light);
        true
    } else {
        false
    };
    let prop_shadow = Some((
        renderer.directional_shadow_view(),
        renderer.directional_shadow_sampler(),
        shadow_vp,
        shadow_params,
    ));
    story_actors.prepare_with_renderer(
        device,
        queue,
        encoder,
        renderer,
        size,
        vp,
        view.eye,
        &opaque_lighting,
        world_elapsed_secs,
        prop_shadow,
        story_actor_instances,
    );
    // Route up to `MAX_SM3_BULLYMONG_PILES` finite `Skel_BullymongPile` containers to
    // `WorldSkeletalPropLayer`'s `Sm3SkinnedRuntime` whenever ALL sections bound cleanly;
    // any overflow or non-finite piles stay in `fallback_containers_owned` (zero dropped piles!).
    let use_sm3_piles = world_skeletal_props.has_active_sm3_bullymong_pile();
    let (sm3_piles, fallback_containers_owned) =
        split_bullymong_piles_for_sm3(loot_container_updates, use_sm3_piles);
    let fallback_containers_slice: &[crate::interact::LootContainerTransformUpdate] =
        &fallback_containers_owned;
    world_skeletal_props.prepare(
        device,
        queue,
        encoder,
        renderer,
        vp,
        &opaque_lighting,
        &sm3_piles,
    );
    if let Some(dyn_props) = dynamic_3d_props.as_mut() {
        dyn_props.prepare(
            queue,
            vp,
            &opaque_lighting,
            thrown_rocks,
            claptrap_eye_pickup_pose,
            world_elapsed_secs,
        );
    }
    loot_container_meshes.prepare_with_shadow(
        device,
        queue,
        encoder,
        scene_fmt,
        story_actors.shared_pipelines(),
        vp,
        view.eye,
        &prop_lighting,
        prop_shadow,
        fallback_containers_slice,
    );
    world_pickups.prepare_with_shadow(
        device,
        queue,
        encoder,
        scene_fmt,
        story_actors.shared_pipelines(),
        vp,
        view.eye,
        &prop_lighting,
        prop_shadow,
        loot_pickups_3d,
        gear_builder,
        weapon_builder,
        prewarmed_startup,
    );
    let mut draw_vfx = false;
    if let Some(vfx) = vfx_renderer.as_mut() {
        // Wave 40: keep front-end `Menumap` podium frames strictly neutral on direct `draw_world`
        // callers (e.g. screenshot capture) while preserving live `PlayDrawer::encode` fog, decal
        // lighting, and soft-particle feathering on gameplay maps.
        if menu_podium_avatar.is_some() {
            sync_vfx_renderer_atmosphere_and_decal_lighting(
                vfx,
                crate::vfx::VfxAtmosphereFog::default(),
                crate::vfx::VfxDecalLighting::default(),
                0.0,
                0.0,
            );
        }
        let [_, right_d, up_d] = rotator_axes(view.rotation);
        let right = [right_d[0] as f32, right_d[1] as f32, right_d[2] as f32];
        let up = [up_d[0] as f32, up_d[1] as f32, up_d[2] as f32];
        // Wave 9C (#1340): include Claptrap's live volumetric eye spotlight cones (suppressed
        // automatically inside `StoryActorLayer` when blinded / Eye-Rip `ToggleEyeOff`).
        if let Ok(quads) = vfx.update_with_ambient_actor_fx_and_cones(
            queue,
            vp,
            view.eye,
            right,
            up,
            vfx_state,
            ambient_vfx,
            story_actors.active_glow_flares(),
            story_actors.active_ground_shadows(),
            story_actors.active_eye_spotlight_cones(),
        ) {
            draw_vfx = quads > 0;
        }
    }
    if let Some(pawns) = pawns.as_mut() {
        pawns.prepare_with_device(device, queue, encoder, vp, &opaque_lighting)?;
    }
    if rerez_visual.is_some() {
        rerez_maya.prepare(
            device,
            queue,
            encoder,
            scene_fmt,
            vp,
            &opaque_lighting,
            cooked,
            rerez_visual,
        );
        podium_maya.ready_to_draw = false;
    } else if let Some((feet_pos, podium_rot)) = menu_podium_avatar {
        rerez_maya.ready_to_draw = false;
        podium_maya.set_active_vault_hunter(active_podium_class);
        // Match `SceneRenderer`'s Wave 8 HDR BasePass scale (`exposure = 1.0`) when drawing into
        // `Rgba16Float` HDR scene color so Maya's podium mesh is never triple-darkened by legacy
        // SDR `1 / peak` exposure (`~0.327` on `Menumap`), using subtle studio key lighting that
        // keeps skin/face readable without overblowing her chest (**UNVERIFIED** host calibration).
        let mut podium_lighting = opaque_lighting;
        if scene_fmt == wgpu::TextureFormat::Rgba16Float
            && let Some((raw_u, raw_l)) = podium_lighting.fog.raw_sky
        {
            podium_lighting.exposure = 1.0;
            podium_lighting.sky_upper = [
                (raw_u[0] * 0.88).clamp(0.36, 0.72),
                (raw_u[1] * 0.90).clamp(0.40, 0.76),
                (raw_u[2] * 0.94).clamp(0.46, 0.84),
            ];
            podium_lighting.sky_lower = [
                (raw_l[0] * 0.92).clamp(0.34, 0.62),
                (raw_l[1] * 0.84).clamp(0.28, 0.52),
                (raw_l[2] * 0.72).clamp(0.22, 0.42),
            ];
            podium_lighting.sun = [
                (podium_lighting.sun[0] * 0.96).min(1.65),
                (podium_lighting.sun[1] * 0.90).min(1.48),
                (podium_lighting.sun[2] * 0.82).min(1.30),
            ];
        }
        podium_maya.prepare_at_feet(
            device,
            queue,
            encoder,
            scene_fmt,
            vp,
            &podium_lighting,
            cooked,
            feet_pos,
            podium_rot,
            false,
        );
    } else {
        rerez_maya.ready_to_draw = false;
        podium_maya.ready_to_draw = false;
    }
    let draw_rerez = rerez_maya.ready_to_draw;
    let draw_podium = podium_maya.ready_to_draw;
    let draw_story_actors = story_actors.has_ready_draws();
    let draw_loot_containers = loot_container_meshes.has_ready_draws();
    let draw_world_pickups_opaque = world_pickups.has_ready_opaque_draws();
    let draw_world_pickup_beams = world_pickups.has_ready_beam_draws();
    let draw_vfx_post_ink =
        draw_vfx && vfx_renderer.as_ref().is_some_and(VfxRenderer::has_active_draws);
    let draw_world_skeletal_props = world_skeletal_props.has_ready_draws();
    let draw_dynamic_3d_props = dynamic_3d_props
        .as_ref()
        .is_some_and(Dynamic3dPropRenderer::has_ready_draws);
    let has_world_opaque_extras = draw_bsp
        || pawns.is_some()
        || draw_rerez
        || draw_podium
        || draw_story_actors
        || draw_loot_containers
        || draw_world_pickups_opaque
        || draw_world_skeletal_props
        || draw_dynamic_3d_props;
    let has_post_ink_translucent = draw_world_pickup_beams || draw_vfx_post_ink;
    let bsp_ref = bsp_renderer.as_ref();
    let vfx_ref = vfx_renderer.as_ref();
    let rerez_ref: &RerezMayaRenderer = rerez_maya;
    let podium_ref: &RerezMayaRenderer = podium_maya;
    let story_actors_ref: &crate::story_actors::StoryActorLayer = story_actors;
    let loot_containers_ref: &crate::loot_meshes::LootContainerMeshLayer = loot_container_meshes;
    let world_pickups_ref: &crate::loot_meshes::WorldPickupMeshLayer = world_pickups;
    let world_skeletal_ref: &WorldSkeletalPropLayer = world_skeletal_props;
    let dynamic_3d_ref = dynamic_3d_props.as_ref();
    let sm3_globals_group = renderer.globals_bind_group().clone();
    let sm3_sun_active = lighting.sun.iter().any(|&c| c.is_finite() && c > 1e-4);
    let mut vm_err: Option<String> = None;
    // `hdr_target` is allocated at the post-process scaled resolution (e.g. `0.75x` on integrated GPUs
    // or `OW_RENDER_SCALE < 1.0`), so `encode_viewmodel_pass` MUST draw arms/weapons and allocate
    // their shared `Depth32Float` attachment at `vm_size`, not the unscaled swapchain `size`.
    let vm_size = crate::postprocess::scaled_size(
        size.0,
        size.1,
        renderer.post_process().render_scale(),
    );
    let mut encode_vm = |enc: &mut wgpu::CommandEncoder, hdr_target: &wgpu::TextureView| {
        // Forward `arms.depth_texture_view()` into L8-1's post-process viewmodel-depth ink pass so
        // world ink/SSAO never bleed onto the viewmodel and foreground edges render cleanly.
        match encode_viewmodel_pass(
            device,
            queue,
            enc,
            hdr_target,
            vm_size,
            view,
            lighting,
            feel_offset,
            combat_viewmodel_pose,
            hide_viewmodel,
            live_viewmodel_hfov_deg,
            active_wake_elapsed,
            arms,
            weapons,
        ) {
            Ok(depth) => depth.cloned(),
            Err(err) => {
                vm_err = Some(err);
                None
            }
        }
    };
    let mut draw_shadow_casters = |spass: &mut wgpu::RenderPass<'_>, pass_shadow_vp: &Mat4| {
        if draw_story_actors {
            if pass_shadow_vp.is_finite() && pass_shadow_vp.cols != shadow_vp.cols {
                story_actors_ref.set_shadow_caster_view_proj(queue, pass_shadow_vp);
            }
            story_actors_ref.draw_shadows(spass);
        }
    };
    let mut draw_world_opaque = |pass: &mut wgpu::RenderPass<'_>| {
        if draw_bsp && let Some(bsp) = bsp_ref {
            bsp.draw_bound(pass);
        }
        if let Some(p) = pawns.as_ref() {
            p.draw(pass);
        }
        if draw_rerez {
            rerez_ref.draw(pass);
        }
        if draw_podium {
            podium_ref.draw(pass);
        }
        if draw_story_actors {
            story_actors_ref.draw_with_sm3(pass, &sm3_globals_group, sm3_sun_active);
        }
        if draw_world_skeletal_props {
            world_skeletal_ref.draw(pass, &sm3_globals_group, sm3_sun_active);
        }
        if draw_loot_containers {
            loot_containers_ref.draw(pass);
        }
        if draw_world_pickups_opaque {
            world_pickups_ref.draw_opaque_meshes(pass);
        }
        if draw_dynamic_3d_props && let Some(dyn_props) = dynamic_3d_ref {
            dyn_props.draw(pass);
        }
    };
    let mut draw_post_ink_translucent = |pass: &mut wgpu::RenderPass<'_>| {
        if draw_world_pickup_beams {
            world_pickups_ref.draw_loot_beams(pass);
        }
        if draw_vfx_post_ink && let Some(vfx) = vfx_ref {
            vfx.draw(pass);
        }
    };
    renderer.encode_with_hooks(
        device,
        queue,
        encoder,
        target,
        size,
        vp,
        view.eye,
        backdrop,
        crate::render::ScenePassHooks {
            shadow_casters: draw_story_actors.then_some(
                &mut draw_shadow_casters as &mut dyn FnMut(&mut wgpu::RenderPass<'_>, &Mat4),
            ),
            world_opaque: has_world_opaque_extras.then_some(
                &mut draw_world_opaque as &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
            ),
            post_ink_translucent: has_post_ink_translucent.then_some(
                &mut draw_post_ink_translucent as &mut dyn FnMut(&mut wgpu::RenderPass<'_>),
            ),
            viewmodel_pass: Some(&mut encode_vm),
        },
    );
    if let Some(err) = vm_err {
        return Err(err);
    }
    Ok(())
}

/// Subtle hero-left azimuth orbit (degrees) around the boss so the title card frames a heroic
/// three-quarter angle clear of the left-side banner (**UNVERIFIED** host calibration).
const TITLE_CARD_AZIMUTH_OFFSET_DEG: f64 = 12.0;
/// Screen-right NDC offset placing the boss cleanly in the right half of the viewport
/// (`x_norm = 0.62`, `x_ctr ~ 794 px` at `1280x720`, keeping left shoulder/arm `x_min >= 610 px`
/// clear of the left-side titlecard art and grunge fade; **UNVERIFIED** host calibration).
const TITLE_CARD_HERO_RIGHT_NDC: f64 = 0.24;
/// Multiplier over `capsule_height_uu()` for the reared roar silhouette height (for Knuckle
/// Dragger, `180.0 * 2.65 = 477.0 uu`, accounting for outstretched overhead claws at `~460-480 uu`
/// above feet; **UNVERIFIED** host calibration).
pub(super) const TITLE_CARD_REARED_HEIGHT_MUL: f64 = 2.65;
/// Vertical framing margin above/below the boss silhouette inside the letterbox bars
/// (`frame_fraction = 1.0 - 2.0 * (BOSS_BAR_FRACTION + 0.085) = 0.60`, placing the camera at
/// `~852-960 uu` across `50° -> 45°` VFOV instead of `1,313 uu` telephoto fog pullback while
/// keeping raised overhead claws well clear of the top letterbox bar; **UNVERIFIED** host
/// calibration).
const TITLE_CARD_FRAME_PADDING: f64 = 0.085;
/// Camera eye height as a fraction of the estimated reared silhouette (`0.56 * height`), keeping
/// foreground raised claws well below the top letterbox bar (`y_min >= 115`) while keeping feet
/// cleanly above the bottom bar (`y ~ 606-633`; **UNVERIFIED** host calibration).
pub(super) const TITLE_CARD_EYE_HEIGHT_FRACTION: f64 = 0.56;
/// Cooked `Glacial_Dynamic.upk` `InterpData_1` `Camera2` (`CameraActor_4`) vertical FOV across the
/// boss title-card hold (`50° -> 45°` vertical FOV, corresponding to `~79.3° -> ~72.7°` horizontal
/// FOV at 16:9 so the fitted camera sits crisp at `~852-960 uu`, cutting HeightFog optical depth
/// relative to the earlier `30°` pullback while maintaining `>= 30 px` top letterbox clearance;
/// **UNVERIFIED** host calibration).
const TITLE_CARD_VFOV_START_DEG: f64 = 50.0;
const TITLE_CARD_VFOV_END_DEG: f64 = 45.0;

/// Smoothly tightens camera vertical FOV from `50°` down to `45°` during the boss title-card
/// lead-in (`0.0..=BOSS_INTRO_TITLE_IN_END`) and returns the corresponding 16:9 horizontal FOV
/// (`~79.3° -> ~72.7°`) for [`view_projection_fov_render`] (**UNVERIFIED** host calibration).
pub(in crate::play) fn title_card_fov_deg(progress: f32) -> f64 {
    let vfov_deg = if !progress.is_finite() {
        TITLE_CARD_VFOV_END_DEG
    } else {
        let span = f64::from(crate::overlay::BOSS_INTRO_TITLE_IN_END).max(1e-4);
        let u = (f64::from(progress) / span).clamp(0.0, 1.0);
        let smooth = u * u * (3.0 - 2.0 * u);
        TITLE_CARD_VFOV_START_DEG + (TITLE_CARD_VFOV_END_DEG - TITLE_CARD_VFOV_START_DEG) * smooth
    };
    let half_v = vfov_deg.to_radians() * 0.5;
    (2.0 * ow_core::num::atan_f64(tan_f64(half_v) * (16.0 / 9.0)))
        .to_degrees()
        .clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
}

/// Converts a live [`crate::world::matinee::DirectorCameraState`] into a finite-guarded
/// `(ViewPose, Option<f64>)` (where the optional FOV is clamped to `MIN_RENDER_FOV_DEG..=MAX_FOV_DEG`;
/// **UNVERIFIED** host handoff).
pub(in crate::play) fn view_from_director_camera(
    base: ViewPose,
    state: &crate::world::matinee::DirectorCameraState,
) -> Option<(ViewPose, Option<f64>)> {
    if !state.location.iter().all(|c| c.is_finite()) {
        return None;
    }
    let fov_deg = state
        .fov_angle_deg
        .filter(|f| f.is_finite() && *f > 0.0)
        .map(|f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG));
    Some((
        ViewPose {
            eye: state.location,
            rotation: state.rotation,
            fly: base.fly,
        },
        fov_deg,
    ))
}

/// Appends a full-screen white fade-in quad (`SeqAct_CameraFade_2`, `5.0 s`) when
/// `alpha > 0.001` (lane W5-INT / W5-4; **UNVERIFIED**).
fn append_opening_fade_from_white_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    alpha: f32,
) {
    if !(alpha.is_finite() && alpha > 0.001) || size.0 == 0 || size.1 == 0 {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0 {
        return;
    }
    rects.push(crate::overlay::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: size.0 as f32,
        y1: size.1 as f32,
        srgb: [255, 255, 255, a],
    });
}

/// Appends a full-screen camera fade quad driven by live VM-native `SeqAct_CameraFade`
/// (`kismet_fade`, honoring sanitized `[0.0, 1.0]` RGB & alpha), falling back to
/// [`append_opening_fade_from_white_rect`] ONLY when no live Kismet fade state is attached
/// (`Phase 4A`; **UNVERIFIED**).
pub(in crate::play) fn append_kismet_or_opening_fade_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    kismet_fade: Option<&ow_mission::kismet::KismetCameraFadeState>,
    opening_fade_from_white_alpha: f32,
) {
    if size.0 == 0 || size.1 == 0 {
        return;
    }
    if let Some(fade) = kismet_fade {
        let alpha = sanitize_unit_f32(fade.alpha);
        if alpha <= 0.001 {
            return;
        }
        let a = (alpha * 255.0).round() as u8;
        if a == 0 {
            return;
        }
        let r = (sanitize_unit_f32(fade.color[0]) * 255.0).round() as u8;
        let g = (sanitize_unit_f32(fade.color[1]) * 255.0).round() as u8;
        let b = (sanitize_unit_f32(fade.color[2]) * 255.0).round() as u8;
        rects.push(crate::overlay::Rect {
            x0: 0.0,
            y0: 0.0,
            x1: size.0 as f32,
            y1: size.1 as f32,
            srgb: [r, g, b, a],
        });
        return;
    }
    append_opening_fade_from_white_rect(rects, size, opening_fade_from_white_alpha);
}

/// Appends a full-screen black Matinee `InterpTrackFade` quad when `fade_alpha > 0.001`
/// (lane W6B-INT-WIRE-ALL; **UNVERIFIED**).
pub(in crate::play) fn append_matinee_director_fade_rect(
    rects: &mut Vec<crate::overlay::Rect>,
    size: (u32, u32),
    fade_alpha: Option<f32>,
) {
    let Some(alpha) = fade_alpha else {
        return;
    };
    if !(alpha.is_finite() && alpha > 0.001) || size.0 == 0 || size.1 == 0 {
        return;
    }
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    if a == 0 {
        return;
    }
    rects.push(crate::overlay::Rect {
        x0: 0.0,
        y0: 0.0,
        x1: size.0 as f32,
        y1: size.1 as f32,
        srgb: [0, 0, 0, a],
    });
}

/// Standing player collision capsule half-height (uu above feet; Maya's `CollisionHeight = 80.0`).
pub(super) const PLAYER_CAPSULE_HALF_HEIGHT_UU: f64 = 80.0;
use crate::anim::arms::INTRO_CAMERA_MIN_FEET_CLEARANCE_UU;
/// Host horizontal sanity bound (`|dX|, |dY| <= 60 uu`) for cooked intro `Camera` bone displacement
/// (all 902 frames of `ClaptrapIntro` stay within `dX in [-0.01, +41.9]`, `dY in [-8.5, +7.2]`; **UNVERIFIED**).
const INTRO_CAMERA_MAX_HORIZ_OFFSET_UU: f64 = 60.0;

/// Resolves opening wake-up camera full 6-DOF `(world_pos_offset_uu, rot_offset)` from the cooked
/// `Camera` bone displacement (`ArmsLayer::active_intro_camera_delta_6dof`) across the full
/// `30.0667 s` `Act1SnowWake` duration with smooth `1.0 s` (`UNARMED_INTRO_BLEND_OUT_SECS`) tail
/// blend-out for position, early `rot_offset` blend-out completing cleanly by
/// [`crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC`] (`27.40 s`) so player mouse look never
/// fights `Camera` bone rotation during `27.40..30.07 s`, yaw rotation of `[dX, dY, dZ]`,
/// eye-height scaling (capped at `1.0` so standing `STANDING_EYE_HEIGHT = 70.0` does not over-scale
/// cooked `Camera` bone motion), horizontal sanity bounds (`±60 uu`), and a snow-surface
/// ground-clearance floor (`>= 18 uu` above spawn feet via [`INTRO_CAMERA_MIN_FEET_CLEARANCE_UU`];
/// **UNVERIFIED**).
///
/// Falls back to [`crate::early_campaign::wake_camera_offset`] ONLY when no native arms intro clip
/// delta is available (headless / synthetic tests; lane W5-INT / W5-2 / W5-4 / W6-3 / W4B; **UNVERIFIED**).
pub(crate) fn resolve_wake_camera_offset(
    elapsed: f32,
    clip_duration_secs: Option<f32>,
    intro_delta_6dof: Option<([f32; 3], Rotator)>,
    base_yaw: i32,
    eye_height_uu: f32,
) -> ([f32; 3], Rotator) {
    if !elapsed.is_finite() || elapsed < 0.0 {
        return ([0.0; 3], Rotator::new(0, 0, 0));
    }
    if let Some((dpos, drot)) = intro_delta_6dof
        && dpos.iter().all(|c| c.is_finite())
        && (dpos[0].abs() > 1e-2
            || dpos[1].abs() > 1e-2
            || dpos[2].abs() > 1e-2
            || drot.pitch != 0
            || drot.yaw != 0
            || drot.roll != 0)
    {
        let dur = clip_duration_secs
            .filter(|d| d.is_finite() && *d > 0.0)
            .unwrap_or(crate::early_campaign::OPENING_ACT1_DURATION_SEC);
        if elapsed >= dur {
            return ([0.0; 3], Rotator::new(0, 0, 0));
        }
        let blend_out = (crate::anim::arms::UNARMED_INTRO_BLEND_OUT_SECS as f32)
            .min(dur)
            .max(1e-4);
        let tail_weight = if elapsed > dur - blend_out {
            f64::from(((dur - elapsed) / blend_out).clamp(0.0, 1.0))
        } else {
            1.0
        };
        // Smoothly blend out `Camera` bone rotation offset to `0.0` before/by `27.40 s`
        // (`OPENING_ACT1_LOOK_UNLOCK_SEC`) so mouse turning never fights `rot_off` during
        // `27.40..30.0667 s` (`UNVERIFIED` host blend).
        let rot_end = crate::early_campaign::OPENING_ACT1_LOOK_UNLOCK_SEC.min(dur);
        let rot_blend = blend_out.min(rot_end).max(1e-4);
        let rot_weight = if elapsed >= rot_end {
            0.0
        } else if elapsed > rot_end - rot_blend {
            f64::from(((rot_end - elapsed) / rot_blend).clamp(0.0, 1.0))
        } else {
            1.0
        };
        let effective_eye_height = if eye_height_uu.is_finite() && eye_height_uu > 0.0 {
            f64::from(eye_height_uu)
        } else {
            64.0
        };
        // Cap eye_scale at 1.0 so Maya's 70 uu STANDING_EYE_HEIGHT does not amplify already-1:1
        // cooked `Hands_Siren` Camera bone drops by 70/64 (1.09375x), while still scaling down for
        // shorter/crouched eye heights.
        let eye_scale = (effective_eye_height / 64.0).clamp(0.5, 1.0);
        // Host snow-surface ground-clearance safety bound (UNVERIFIED): keep camera eye at least
        // `INTRO_CAMERA_MIN_FEET_CLEARANCE_UU` (18 uu) above spawn feet (`feet_z = eye_z - (80 + eye_height)`).
        let max_safe_drop_z = (PLAYER_CAPSULE_HALF_HEIGHT_UU + effective_eye_height
            - INTRO_CAMERA_MIN_FEET_CLEARANCE_UU)
            .max(0.0);
        let dx_local = (f64::from(dpos[0]) * eye_scale)
            .clamp(-INTRO_CAMERA_MAX_HORIZ_OFFSET_UU, INTRO_CAMERA_MAX_HORIZ_OFFSET_UU);
        let dy_local = (f64::from(dpos[1]) * eye_scale)
            .clamp(-INTRO_CAMERA_MAX_HORIZ_OFFSET_UU, INTRO_CAMERA_MAX_HORIZ_OFFSET_UU);
        let dz_local = (f64::from(dpos[2]) * eye_scale).max(-max_safe_drop_z);
        let [yaw_fwd, yaw_right, _] = rotator_axes(Rotator::new(0, base_yaw, 0));
        let world_offset = [
            ((yaw_fwd[0] * dx_local + yaw_right[0] * dy_local) * tail_weight) as f32,
            ((yaw_fwd[1] * dx_local + yaw_right[1] * dy_local) * tail_weight) as f32,
            (dz_local * tail_weight) as f32,
        ];
        if world_offset.iter().all(|c| c.is_finite()) {
            let rot_offset = Rotator::new(
                trunc_i32_f64(f64::from(drot.pitch) * rot_weight),
                trunc_i32_f64(f64::from(drot.yaw) * rot_weight),
                trunc_i32_f64(f64::from(drot.roll) * rot_weight),
            );
            return (world_offset, rot_offset);
        }
    }
    let (fb_dz, fb_pitch) = crate::early_campaign::wake_camera_offset(elapsed);
    let pitch_units = trunc_i32_f64(f64::from(fb_pitch) * ow_core::units::ROTATOR_UNITS_PER_DEGREE);
    ([0.0, 0.0, fb_dz], Rotator::new(pitch_units, 0, 0))
}

/// Fit an estimated reared silhouette between the fully extended letterbox bars, using the same
/// vertical projection as the scene. Cuts directly to `fit` (`~852-960 uu` at `50° -> 45°` VFOV,
/// matching `InterpData_1` `Camera2`) so bosses triggered from across the arena never stay washed
/// out in distant `HeightFog`. The padding (`0.085`), reared height multiplier (`2.65x`),
/// `+12°` hero-left azimuth orbit, right NDC offset (`0.24`), and eye height (`0.56 * height`) are
/// UNVERIFIED host estimates. This changes neither the actor transform nor the pawn's aim.
pub(in crate::play) fn title_view(mut view: ViewPose, actor: &StoryActorDrawInstance, fov: f64) -> ViewPose {
    let [x, y, z] = actor.feet_pos_uu;
    let dx = f64::from(x) - f64::from(view.eye[0]);
    let dy = f64::from(y) - f64::from(view.eye[1]);
    let distance = sqrt_f64(dx * dx + dy * dy);
    if !distance.is_finite() || distance < 0.01 || !z.is_finite() {
        return view;
    }
    let scale_mul = if actor.scale_mul.is_finite() {
        f64::from(actor.scale_mul.max(1.0))
    } else {
        1.0
    };
    let height = f64::from(actor.archetype.capsule_height_uu()) * scale_mul * TITLE_CARD_REARED_HEIGHT_MUL;
    let frame_fraction =
        1.0 - 2.0 * (f64::from(crate::overlay::BOSS_BAR_FRACTION) + TITLE_CARD_FRAME_PADDING);
    let tan_half = tan_f64(vertical_fov_deg_for_render(fov).to_radians() * 0.5);
    if !tan_half.is_finite() || tan_half <= 1e-6 || !frame_fraction.is_finite() || frame_fraction <= 0.0 {
        return view;
    }
    let fit = height / (2.0 * frame_fraction * tan_half);
    if !fit.is_finite() {
        return view;
    }
    let back_dist = fit;
    let ux = dx / distance;
    let uy = dy / distance;
    let az = TITLE_CARD_AZIMUTH_OFFSET_DEG.to_radians();
    let (sa, ca) = (ow_core::num::sin_f64(az), ow_core::num::cos_f64(az));
    let rx = ux * ca - uy * sa;
    let ry = ux * sa + uy * ca;
    let next_eye = [
        (f64::from(x) - rx * back_dist) as f32,
        (f64::from(y) - ry * back_dist) as f32,
        z + (height * TITLE_CARD_EYE_HEIGHT_FRACTION) as f32,
    ];
    if !next_eye.iter().all(|c| c.is_finite()) {
        return view;
    }
    let horiz_fov = if fov.is_finite() {
        fov.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
    } else {
        PLAY_DEFAULT_FOV_DEG
    };
    let aim_left = ow_core::num::atan_f64(
        TITLE_CARD_HERO_RIGHT_NDC * tan_f64(horiz_fov.to_radians() * 0.5),
    );
    let (sl, cl) = (ow_core::num::sin_f64(-aim_left), ow_core::num::cos_f64(-aim_left));
    let look_x = rx * cl - ry * sl;
    let look_y = rx * sl + ry * cl;
    view.eye = next_eye;
    view.rotation = frame::direction_to_rotator([look_x as f32, look_y as f32, 0.0]);
    view
}

/// Dispatches a bounded slice of Wave 13 live VFX events (`RiotShieldDeflect`, `TeslaArcPulse`,
/// `MirvSplitBurst`, `BouncingBettyPulse`) into [`VfxState`], returning per-kind successful
/// dispatch counts `(riot, tesla, mirv, betty)` (Wave 13C live wire; **UNVERIFIED**).
pub(super) fn dispatch_wave13_vfx_events(
    vfx: &mut VfxState,
    events: &[super::super::world_impl_b::Wave13VfxEvent],
) -> (usize, usize, usize, usize) {
    let mut riot = 0usize;
    let mut tesla = 0usize;
    let mut mirv = 0usize;
    let mut betty = 0usize;
    for ev in events
        .iter()
        .take(super::super::world_impl_b::MAX_PENDING_WAVE13_VFX_EVENTS)
    {
        match *ev {
            super::super::world_impl_b::Wave13VfxEvent::RiotShieldDeflect {
                hit_pos,
                shield_normal,
            } => {
                if vfx.spawn_riot_shield_deflect_fx(hit_pos, shield_normal) {
                    riot += 1;
                }
            }
            super::super::world_impl_b::Wave13VfxEvent::TeslaArcPulse { center, radius_uu } => {
                if vfx.spawn_tesla_arc_pulse_fx(center, radius_uu) {
                    tesla += 1;
                }
            }
            super::super::world_impl_b::Wave13VfxEvent::MirvSplitBurst {
                apex_pos,
                child_count,
            } => {
                if vfx.spawn_mirv_split_burst_fx(apex_pos, child_count) {
                    mirv += 1;
                }
            }
            super::super::world_impl_b::Wave13VfxEvent::BouncingBettyPulse {
                center,
                yaw_rad,
                element,
            } => {
                if vfx.spawn_bouncing_betty_pulse_fx(center, yaw_rad, element) {
                    betty += 1;
                }
            }
        }
    }
    (riot, tesla, mirv, betty)
}

/// Emits live vehicle damage smoke plumes (`smoke_intensity_01`), engine fire wisps
/// (`fire_intensity_01`), and critical eject-warning pulse flares (`eject_warning_active` /
/// `eject_warning_pulse_01`) into [`VfxState`] (Wave 13C live wire; **UNVERIFIED**).
///
/// Returns `(emitted_smoke, emitted_fire, emitted_eject_pulse)`.
pub(super) fn emit_vehicle_damage_telemetry_vfx(
    vfx: &mut VfxState,
    sample: &super::super::world_impl_b::VehicleDamageVfxSample,
) -> (bool, bool, bool) {
    if !sample.hood_pos_uu.iter().all(|c| c.is_finite())
        || !sample.velocity_uu_s.iter().all(|c| c.is_finite())
    {
        return (false, false, false);
    }
    let t = &sample.telemetry;
    let smoke_01 = if t.smoke_intensity_01.is_finite() {
        t.smoke_intensity_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let fire_01 = if t.fire_intensity_01.is_finite() {
        t.fire_intensity_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let pulse_01 = if t.eject_warning_pulse_01.is_finite() {
        t.eject_warning_pulse_01.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let mut emitted_smoke = false;
    let mut emitted_fire = false;
    let mut emitted_pulse = false;
    if smoke_01 > 0.05 {
        let shade = (0.34 - smoke_01 * 0.22).clamp(0.08, 0.36);
        let smoke_rgb = [shade, shade * 0.96, shade * 0.92];
        let smoke_vel = [
            sample.velocity_uu_s[0] * 0.15,
            sample.velocity_uu_s[1] * 0.15,
            55.0 + smoke_01 * 65.0,
        ];
        emitted_smoke = vfx.spawn_rocket_smoke_puff(sample.hood_pos_uu, smoke_vel, smoke_rgb);
        if smoke_01 >= 0.70 {
            let raised = [
                sample.hood_pos_uu[0],
                sample.hood_pos_uu[1],
                sample.hood_pos_uu[2] + 14.0,
            ];
            let _ = vfx.spawn_rocket_smoke_puff(raised, smoke_vel, smoke_rgb);
        }
    }
    if fire_01 > 0.05 {
        let fire_pos = [
            sample.hood_pos_uu[0],
            sample.hood_pos_uu[1],
            sample.hood_pos_uu[2] + 6.0,
        ];
        emitted_fire = vfx.spawn_status_tick_fx(fire_pos, VfxElement::Fire);
    }
    if t.eject_warning_active && pulse_01 > 0.5 {
        let flare_pos = [
            sample.hood_pos_uu[0],
            sample.hood_pos_uu[1],
            sample.hood_pos_uu[2] + 18.0,
        ];
        let radius = 14.0 + pulse_01 * 12.0;
        emitted_pulse = vfx.spawn_muzzle_flash(flare_pos, radius);
    }
    (emitted_smoke, emitted_fire, emitted_pulse)
}

/// Dispatches a bounded slice of Wave 14 enemy elemental death FX events into
/// [`VfxState::spawn_elemental_death_fx`] (`IncendiaryAsh`, `ShockElectrocute`, `CorrosiveMelt`,
/// `SlagShatter`, `ExplosiveGib`), returning the number of spawned bursts (`UNVERIFIED`).
pub(super) fn dispatch_wave14_elemental_death_fx(
    vfx: &mut VfxState,
    events: &[super::super::world_impl_b::Wave14ElementalDeathEvent],
) -> usize {
    let mut spawned = 0usize;
    for ev in events
        .iter()
        .take(super::super::world_impl_b::MAX_WAVE14_ELEMENTAL_DEATHS)
    {
        if let Some(kind) = ev.kind
            && vfx.spawn_elemental_death_fx(ev.origin_uu, kind, ev.scale)
        {
            spawned += 1;
        }
    }
    spawned
}

/// Fallback extraction of 3D [`crate::overlay::WorldMissionMarker`]s directly from a [`Snapshot`]
/// when no [`ActionBridge`] Wave 14 frame was attached (`UNVERIFIED` host stand-in).
pub(super) fn extract_fallback_world_mission_markers(
    snapshot: &Snapshot,
) -> Vec<crate::overlay::WorldMissionMarker> {
    use crate::overlay::{
        MAX_WORLD_MISSION_MARKERS, WorldMissionMarker, WorldMissionMarkerKind,
    };
    let Some(view) = snapshot.view else {
        return Vec::new();
    };
    if !view.eye.iter().all(|c| c.is_finite()) {
        return Vec::new();
    }
    let bob_phase = snapshot.sim_time.as_secs_f32();
    let mut out = Vec::new();
    for npc in &snapshot.campaign_npc_markers {
        if out.len() >= MAX_WORLD_MISSION_MARKERS {
            break;
        }
        if !npc.location_uu.iter().all(|c| c.is_finite()) {
            continue;
        }
        let pos = [
            npc.location_uu[0] as f32,
            npc.location_uu[1] as f32,
            npc.location_uu[2] as f32 + 105.0,
        ];
        let dx = f64::from(pos[0]) - f64::from(view.eye[0]);
        let dy = f64::from(pos[1]) - f64::from(view.eye[1]);
        let dz = f64::from(pos[2]) - f64::from(view.eye[2]);
        let d2 = dx * dx + dy * dy + dz * dz;
        let dist = if d2.is_finite() { sqrt_f64(d2) as f32 } else { 0.0 };
        let kind = match npc.kind {
            crate::sanctuary_slice::NpcMarkerKind::AvailableExclamation => {
                WorldMissionMarkerKind::AvailableGiver
            }
            crate::sanctuary_slice::NpcMarkerKind::TurnInQuestion => {
                WorldMissionMarkerKind::ReadyTurnIn
            }
        };
        out.push(WorldMissionMarker::new(
            pos,
            kind,
            dist,
            Some(npc.npc_name.clone()),
            bob_phase,
        ));
    }
    out
}

/// Dispatches a bounded slice of Wave 20 VFX events (`#1416`: Maya Phaselock orb/Converge/Helios/
/// Ruin/Sweet Release/Cloud Kill + barrel leak/detonation + pile smash + Suicide Psycho fuse)
/// directly into [`VfxState`], returning the count of bursts spawned (`UNVERIFIED` host stand-in).
pub(super) fn dispatch_wave17_vfx_events(
    vfx: &mut VfxState,
    events: &[super::super::wave17_20_glue::Wave17VfxEvent],
) -> usize {
    use super::super::wave17_20_glue::Wave17VfxEvent;
    let mut spawned = 0usize;
    for ev in events
        .iter()
        .take(super::super::wave17_20_glue::MAX_WAVE17_VFX_EVENTS)
    {
        let ok = match *ev {
            Wave17VfxEvent::PhaselockOrb { origin, scale } => {
                vfx.spawn_phaselock_orb_fx(origin, scale)
            }
            Wave17VfxEvent::ConvergeSingularity { origin, radius_uu } => {
                vfx.spawn_converge_singularity_fx(origin, radius_uu)
            }
            Wave17VfxEvent::HeliosFireball { origin, scale } => {
                vfx.spawn_helios_fireball_fx(origin, scale)
            }
            Wave17VfxEvent::RuinTriElement { origin, scale } => {
                vfx.spawn_ruin_tri_element_fx(origin, scale)
            }
            Wave17VfxEvent::SweetReleaseOrb {
                origin,
                target_hint,
            } => vfx.spawn_sweet_release_orb_fx(origin, target_hint),
            Wave17VfxEvent::CloudKillAcid { origin, radius_uu } => {
                vfx.spawn_cloud_kill_acid_fx(origin, radius_uu)
            }
            Wave17VfxEvent::BarrelLeakJet {
                origin,
                dir,
                element,
            } => vfx.spawn_barrel_leak_jet_fx(origin, dir, element),
            Wave17VfxEvent::BarrelDetonation {
                origin,
                radius_uu,
                element,
            } => vfx.spawn_barrel_detonation_fx(origin, radius_uu, element),
            Wave17VfxEvent::PileSmashDebris {
                origin,
                pile_kind_idx,
            } => vfx.spawn_pile_smash_debris_fx(origin, pile_kind_idx),
            Wave17VfxEvent::SuicidePsychoFuse { origin } => {
                vfx.spawn_suicide_psycho_fuse_fx(origin)
            }
        };
        if ok {
            spawned = spawned.saturating_add(1);
        }
    }
    spawned
}

// ------------------------------------------------------------------------------------------------
// Wave 40: Live VFX HeightFog, persistent surface decal sun/sky/shadow lighting, and soft-particle
// feathering wire-up (`#1531` -> `PlayDrawer`).
//
// AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host-side VFX atmospheric &
// surface decal lighting attenuation (AGENTS.md rules 4 & 7).
// ------------------------------------------------------------------------------------------------

/// Maximum per-channel linear sun irradiance forwarded to persistent surface decals so HDR sun
/// spikes never blow out snow footprints or bullet holes (**UNVERIFIED** host-side clamp).
const LIVE_VFX_DECAL_MAX_SUN_CHANNEL: f32 = 2.0;

/// Maximum per-channel linear sky/ground hemisphere irradiance forwarded to persistent surface
/// decals (**UNVERIFIED** host-side clamp).
const LIVE_VFX_DECAL_MAX_HEMI_CHANNEL: f32 = 1.5;

/// Minimum ambient floor multiplier applied to persistent surface decals in deep cliff/indoor
/// shadow so decals remain legible without turning pitch black (**UNVERIFIED** host tuning).
const LIVE_VFX_DECAL_MIN_AMBIENT_FLOOR: f32 = 0.14;

fn sanitize_vfx_rgb_scaled(rgb: [f32; 3], scale: f32, max_channel: f32) -> [f32; 3] {
    let s = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        0.0
    };
    let cap = if max_channel.is_finite() && max_channel > 0.0 {
        max_channel
    } else {
        0.0
    };
    [
        if rgb[0].is_finite() {
            (rgb[0] * s).clamp(0.0, cap)
        } else {
            0.0
        },
        if rgb[1].is_finite() {
            (rgb[1] * s).clamp(0.0, cap)
        } else {
            0.0
        },
        if rgb[2].is_finite() {
            (rgb[2] * s).clamp(0.0, cap)
        } else {
            0.0
        },
    ]
}

fn rgb_peak_f32(rgb: [f32; 3]) -> f32 {
    let r = if rgb[0].is_finite() && rgb[0] > 0.0 { rgb[0] } else { 0.0 };
    let g = if rgb[1].is_finite() && rgb[1] > 0.0 { rgb[1] } else { 0.0 };
    let b = if rgb[2].is_finite() && rgb[2] > 0.0 { rgb[2] } else { 0.0 };
    r.max(g).max(b)
}

/// Builds a finite-guarded [`crate::vfx::VfxAtmosphereFog`] from the live frame's [`Lighting`]
/// (which already reflects `DayNightCycle` progression and biome atmosphere tinting), optional
/// [`crate::lighting::SceneLights`] active classic/exponential `HeightFog` components, and
/// `camera_eye`.
///
/// Returns clean identity [`crate::vfx::VfxAtmosphereFog::default()`] (`T = 1.0`) on `Menumap`,
/// untitled/empty map names, non-finite camera positions, or scenes with no active height fog.
///
/// **Status: UNVERIFIED** host-side VFX atmospheric fog wire-up.
pub(in crate::play) fn build_live_vfx_atmosphere_fog(
    map_name: &str,
    lighting: &Lighting,
    scene_lights: Option<&crate::lighting::SceneLights>,
    camera_eye: [f32; 3],
) -> crate::vfx::VfxAtmosphereFog {
    if map_name.trim().is_empty() || is_front_end_menu_map(map_name) {
        return crate::vfx::VfxAtmosphereFog::default();
    }
    if !camera_eye.iter().all(|c| c.is_finite()) {
        return crate::vfx::VfxAtmosphereFog::default();
    }
    if lighting.fog.has_scene_fog
        && let Some(layer) = lighting.fog.bl2_active_fog
    {
        let clean = layer.sanitized();
        if clean.max_opacity > 0.0 && clean.density > 0.0 {
            return crate::vfx::VfxAtmosphereFog {
                color_rgb: clean.color,
                max_opacity: clean.max_opacity,
                density: clean.density,
                height_z: clean.height,
                height_falloff: clean.height_falloff,
                start_distance: clean.start,
                extinction_distance: if clean.is_slab {
                    clean.extinction_distance
                } else {
                    0.0
                },
                is_slab: clean.is_slab,
            }
            .sanitized();
        }
    }
    if lighting.fog.max_opacity.is_finite()
        && lighting.fog.max_opacity > 0.0
        && lighting.fog.density.is_finite()
        && lighting.fog.density > 0.0
    {
        return crate::vfx::VfxAtmosphereFog {
            color_rgb: lighting.fog.color,
            max_opacity: lighting.fog.max_opacity,
            density: lighting.fog.density,
            height_z: lighting.fog.height,
            height_falloff: lighting.fog.height_falloff,
            start_distance: lighting.fog.start,
            extinction_distance: if lighting.fog.is_slab {
                lighting.fog.extinction_distance
            } else {
                0.0
            },
            is_slab: lighting.fog.is_slab,
        }
        .sanitized();
    }
    if let Some(lights) = scene_lights {
        let active_fogs = lights.active_height_fogs();
        let chosen = active_fogs
            .iter()
            .find(|hf| hf.density.is_finite() && hf.density > 0.0)
            .or_else(|| {
                lights
                    .height_fog
                    .as_ref()
                    .filter(|hf| !hf.kismet_activated && hf.density.is_finite() && hf.density > 0.0)
            });
        if let Some(hf) = chosen {
            let brightness = if hf.brightness.is_finite() && hf.brightness > 0.0 {
                hf.brightness
            } else {
                1.0
            };
            let color_rgb = [
                hf.color[0] * brightness,
                hf.color[1] * brightness,
                hf.color[2] * brightness,
            ];
            let max_opacity = hf
                .max_opacity
                .filter(|v| v.is_finite())
                .map_or(1.0, |v| v.clamp(0.0, 1.0));
            let is_slab = !hf.is_exponential;
            let height_falloff = if hf.is_exponential {
                hf.height_falloff
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0002)
            } else {
                0.0
            };
            let extinction_distance = if is_slab
                && hf.extinction_distance.is_finite()
                && hf.extinction_distance > 0.0
            {
                hf.extinction_distance
            } else {
                0.0
            };
            return crate::vfx::VfxAtmosphereFog {
                color_rgb,
                max_opacity,
                density: hf.density,
                height_z: hf.height,
                height_falloff,
                start_distance: hf.start_distance,
                extinction_distance,
                is_slab,
            }
            .sanitized();
        }
    }
    crate::vfx::VfxAtmosphereFog::default()
}

/// Builds a finite-guarded [`crate::vfx::VfxDecalLighting`] from live [`Lighting`] /
/// [`crate::lighting::SceneLights`] sun direction/irradiance, upper/lower sky hemisphere bounce,
/// and indoor/outdoor `weather_exposure` attenuation (`1.0` = sunlit exterior, `0.0` = sheltered
/// interior / deep cliff shadow).
///
/// Returns clean identity [`crate::vfx::VfxDecalLighting::default()`] (`enabled = false`) on
/// `Menumap`, untitled/empty scenes, or unlit scenes.
///
/// **Status: UNVERIFIED** clean-room host-side lighting attenuation for persistent surface decals
/// (`BulletHole`, `ScorchRing`, `BloodSplat`, `IceCrack`, `SnowFootprint`).
pub(in crate::play) fn build_live_vfx_decal_lighting(
    map_name: &str,
    lighting: &Lighting,
    scene_lights: Option<&crate::lighting::SceneLights>,
    weather_exposure: f32,
) -> crate::vfx::VfxDecalLighting {
    if map_name.trim().is_empty() || is_front_end_menu_map(map_name) {
        return crate::vfx::VfxDecalLighting::default();
    }
    let exposure_01 = if weather_exposure.is_finite() {
        weather_exposure.clamp(0.0, 1.0)
    } else {
        1.0
    };
    let scene_exposure = if lighting.exposure.is_finite() && lighting.exposure > 0.0 {
        lighting.exposure.clamp(0.15, 2.5)
    } else {
        1.0
    };

    let sun_dir = {
        let sd = lighting.sun_direction;
        let len_sq = f64::from(sd[0]) * f64::from(sd[0])
            + f64::from(sd[1]) * f64::from(sd[1])
            + f64::from(sd[2]) * f64::from(sd[2]);
        if sd.iter().all(|c| c.is_finite()) && len_sq.is_finite() && len_sq > 1e-6 {
            sd
        } else if let Some(sun) = scene_lights.and_then(|l| l.sun.as_ref()) {
            let toward = sun.toward();
            if toward.iter().all(|c| c.is_finite()) {
                [toward[0] as f32, toward[1] as f32, toward[2] as f32]
            } else {
                [0.0, 0.0, 1.0]
            }
        } else {
            [0.0, 0.0, 1.0]
        }
    };

    let mut sun_rgb =
        sanitize_vfx_rgb_scaled(lighting.sun, scene_exposure, LIVE_VFX_DECAL_MAX_SUN_CHANNEL);
    if rgb_peak_f32(sun_rgb) <= 1e-5
        && let Some(sun) = scene_lights.and_then(|l| l.sun.as_ref())
    {
        sun_rgb = sanitize_vfx_rgb_scaled(
            sun.color,
            sun.brightness.max(0.0),
            LIVE_VFX_DECAL_MAX_SUN_CHANNEL,
        );
    }

    let mut sky_rgb = sanitize_vfx_rgb_scaled(
        lighting.sky_upper,
        scene_exposure,
        LIVE_VFX_DECAL_MAX_HEMI_CHANNEL,
    );
    let mut ground_rgb = sanitize_vfx_rgb_scaled(
        lighting.sky_lower,
        scene_exposure,
        LIVE_VFX_DECAL_MAX_HEMI_CHANNEL,
    );
    if rgb_peak_f32(sky_rgb) <= 1e-5
        && let Some(sky) = scene_lights.and_then(|l| l.sky.as_ref())
    {
        sky_rgb = sanitize_vfx_rgb_scaled(
            sky.color,
            sky.brightness.max(0.0),
            LIVE_VFX_DECAL_MAX_HEMI_CHANNEL,
        );
    }
    if rgb_peak_f32(ground_rgb) <= 1e-5
        && let Some(sky) = scene_lights.and_then(|l| l.sky.as_ref())
    {
        ground_rgb = sanitize_vfx_rgb_scaled(
            sky.lower_color,
            sky.lower_brightness.max(0.0),
            LIVE_VFX_DECAL_MAX_HEMI_CHANNEL,
        );
    }

    if rgb_peak_f32(sun_rgb) <= 1e-5
        && rgb_peak_f32(sky_rgb) <= 1e-5
        && rgb_peak_f32(ground_rgb) <= 1e-5
    {
        return crate::vfx::VfxDecalLighting::default();
    }

    // Attenuate exterior sky/ground hemisphere softly when sheltered indoors so decals inside
    // Claptrap's Place or Sanctuary interiors match ambient shadow depth (UNVERIFIED host tuning).
    let sky_indoor_scale = 0.45 + 0.55 * exposure_01;
    let ground_indoor_scale = 0.55 + 0.45 * exposure_01;
    sky_rgb = [
        sky_rgb[0] * sky_indoor_scale,
        sky_rgb[1] * sky_indoor_scale,
        sky_rgb[2] * sky_indoor_scale,
    ];
    ground_rgb = [
        ground_rgb[0] * ground_indoor_scale,
        ground_rgb[1] * ground_indoor_scale,
        ground_rgb[2] * ground_indoor_scale,
    ];

    crate::vfx::VfxDecalLighting {
        sun_dir,
        sun_color_rgb: sun_rgb,
        sky_color_rgb: sky_rgb,
        ground_color_rgb: ground_rgb,
        shadow_visibility: exposure_01,
        min_ambient_floor: LIVE_VFX_DECAL_MIN_AMBIENT_FLOOR,
        enabled: true,
    }
    .sanitized()
}

/// Computes live `(soft_range_uu, near_fade_start_uu)` soft-particle feathering parameters from
/// `ambient_vfx` via [`crate::ambient_vfx::recommended_weather_soft_particle_params`], returning
/// `(0.0, 0.0)` on `Menumap`, untitled scenes, or when no ambient weather state is attached
/// (**UNVERIFIED** host-side soft-particle approximation).
pub(in crate::play) fn build_live_vfx_soft_particle_params(
    map_name: &str,
    ambient_vfx: Option<&AmbientVfxState>,
) -> (f32, f32) {
    if map_name.trim().is_empty() || is_front_end_menu_map(map_name) {
        return (0.0, 0.0);
    }
    let Some(ambient) = ambient_vfx else {
        return (0.0, 0.0);
    };
    crate::ambient_vfx::recommended_weather_soft_particle_params(
        ambient.weather_mode(),
        ambient.effective_outdoor_exposure(),
    )
}

/// Pushes resolved atmospheric fog, persistent decal lighting, and soft-particle feathering
/// parameters into [`VfxRenderer`] right before world VFX uniform upload.
pub(in crate::play) fn sync_vfx_renderer_atmosphere_and_decal_lighting(
    vfx: &mut VfxRenderer,
    fog: crate::vfx::VfxAtmosphereFog,
    decal: crate::vfx::VfxDecalLighting,
    soft_range_uu: f32,
    near_fade_start_uu: f32,
) {
    vfx.set_atmosphere_fog(fog);
    vfx.set_decal_lighting(decal);
    vfx.set_soft_particle_range(soft_range_uu, near_fade_start_uu);
}

// ------------------------------------------------------------------------------------------------
// Wave 43 (#1458 Finding #3): Pass-2 world-opaque vs Pass-3 fullscreen HeightFog coupling helpers.
//
// AI-assisted (Antigravity / Gemini 4 Neon). Status: **UNVERIFIED** host pass-coupling rules
// against live `Borderlands2.exe` pass ordering (AGENTS.md rule 7).
// ------------------------------------------------------------------------------------------------

/// Returns `true` iff `vp` is finite and invertible in `f64` (matching `render/types.rs`'s
/// `invert_mat4_f64` guard that gates Pass 3 `fullscreen_height_fog` inside
/// [`SceneRenderer::encode_with_hooks`]; **UNVERIFIED** host pass-coupling check).
fn view_proj_is_invertible(vp: &Mat4) -> bool {
    if !vp.is_finite() {
        return false;
    }
    let mut aug = [[0.0_f64; 8]; 4];
    for r in 0..4 {
        for c in 0..4 {
            aug[r][c] = f64::from(vp.cols[c][r]);
        }
        aug[r][4 + r] = 1.0;
    }
    for col in 0..4 {
        let mut pivot = col;
        let mut best = aug[col][col].abs();
        for (r, row) in aug.iter().enumerate().skip(col + 1) {
            let v = row[col].abs();
            if v > best {
                best = v;
                pivot = r;
            }
        }
        if !best.is_finite() || best <= 1e-18 {
            return false;
        }
        if pivot != col {
            aug.swap(col, pivot);
        }
        let inv_diag = 1.0 / aug[col][col];
        for j in 0..8 {
            aug[col][j] *= inv_diag;
        }
        for r in 0..4 {
            if r == col {
                continue;
            }
            let f = aug[r][col];
            if f != 0.0 {
                for j in 0..8 {
                    aug[r][j] -= f * aug[col][j];
                }
            }
        }
    }
    for row in &aug {
        for &v in &row[4..8] {
            if !(v as f32).is_finite() {
                return false;
            }
        }
    }
    true
}

/// Returns `true` when `lighting` carries any active finite primary or secondary HeightFog layer
/// (`max_opacity > 0.0`, covering both cooked `has_scene_fog` BL2 layers and manual/synthetic
/// [`crate::render::FogParams`]; **UNVERIFIED** host pass-coupling helper).
pub(in crate::play) fn lighting_has_active_height_fog(lighting: &Lighting) -> bool {
    let fog = lighting.fog.sanitized();
    if fog.has_scene_fog {
        fog.bl2_active_fog.is_some_and(|l| l.max_opacity > 0.0)
            || fog.bl2_active_fog2.is_some_and(|l| l.max_opacity > 0.0)
            || fog.max_opacity > 0.0
            || fog.secondary.is_some_and(|l2| l2.max_opacity > 0.0)
    } else {
        fog.max_opacity > 0.0 || fog.secondary.is_some_and(|l2| l2.max_opacity > 0.0)
    }
}

/// Returns `true` iff Pass 3 (`fullscreen_height_fog` inside [`SceneRenderer::encode_with_hooks`])
/// will execute over the Pass-2 opaque depth buffer for `(lighting, pass_mode, vp)`:
/// fog is enabled by `pass_mode` (`Final | NoOutline | NoPost`), `lighting` has active fog, and
/// `vp` is finite and invertible (**UNVERIFIED** against live `Borderlands2.exe` pass ordering).
pub(in crate::play) fn fullscreen_height_fog_active_for_pass(
    lighting: &Lighting,
    pass_mode: crate::render::DebugPassMode,
    vp: &Mat4,
) -> bool {
    let run_fog = matches!(
        pass_mode,
        crate::render::DebugPassMode::Final
            | crate::render::DebugPassMode::NoOutline
            | crate::render::DebugPassMode::NoPost
    );
    run_fog && lighting_has_active_height_fog(lighting) && view_proj_is_invertible(vp)
}

/// Resolves the [`Lighting`] passed to Pass-2 (`hooks.world_opaque`) opaque renderers
/// (`bsp_renderer`, `story_actors`, `world_skeletal_props`, `dynamic_3d_props`, `pawns`,
/// `rerez_maya`, `podium_maya`, loot containers, and opaque world pickups):
/// - When `fullscreen_fog_active` is `true`, replaces fog with [`crate::render::FogParams::disabled`]
///   (while preserving `sun`, `sky_upper`, `sky_lower`, `exposure`, `raw_sky`, `lightmap_tint`,
///   `sky_twilight_weight`, `tod_specular_tint`, `sdf_shadow_params`, `rim_color`, and sky
///   metadata) so Pass-3 `fullscreen_height_fog` applies HeightFog strictly ONCE (no
///   double-fogging).
/// - When `fullscreen_fog_active` is `false`, preserves `*lighting` unchanged so standalone or
///   fallback inline HeightFog remains intact.
///
/// **Status: UNVERIFIED** host pass-coupling rule against live `Borderlands2.exe`.
pub(in crate::play) fn world_opaque_lighting_for_fullscreen_fog(
    lighting: &Lighting,
    fullscreen_fog_active: bool,
) -> Lighting {
    if fullscreen_fog_active {
        lighting.with_fog(crate::render::FogParams::disabled())
    } else {
        *lighting
    }
}

impl PlayDrawer {
    /// Pure-CPU helper exposing [`world_opaque_lighting_for_fullscreen_fog`]: disables inline fog
    /// on Pass-2 opaque layers whenever Pass-3 `fullscreen_height_fog` is active while preserving
    /// lighting metadata and standalone inline fog when Pass 3 is inactive (**UNVERIFIED**).
    pub fn world_opaque_lighting_for_fullscreen_fog(
        lighting: &Lighting,
        fullscreen_fog_active: bool,
    ) -> Lighting {
        world_opaque_lighting_for_fullscreen_fog(lighting, fullscreen_fog_active)
    }

    /// Pure-CPU helper exposing [`fullscreen_height_fog_active_for_pass`]: matches
    /// [`SceneRenderer::encode_with_hooks`]'s Pass-3 `fullscreen_height_fog` activation predicate
    /// (**UNVERIFIED** against live `Borderlands2.exe` pass ordering).
    pub fn fullscreen_height_fog_active_for_pass(
        lighting: &Lighting,
        pass_mode: crate::render::DebugPassMode,
        vp: &Mat4,
    ) -> bool {
        fullscreen_height_fog_active_for_pass(lighting, pass_mode, vp)
    }

    /// Pure-CPU helper exposing [`lighting_has_active_height_fog`] (**UNVERIFIED**).
    pub fn lighting_has_active_height_fog(lighting: &Lighting) -> bool {
        lighting_has_active_height_fog(lighting)
    }

    /// Builds a finite-guarded [`crate::vfx::VfxAtmosphereFog`] from live [`Lighting`], optional
    /// [`crate::lighting::SceneLights`], and `camera_eye` (`Menumap` and untitled scenes return
    /// exact `T = 1.0` identity; **UNVERIFIED** host wire-up).
    pub fn build_live_vfx_atmosphere_fog(
        map_name: &str,
        lighting: &Lighting,
        scene_lights: Option<&crate::lighting::SceneLights>,
        camera_eye: [f32; 3],
    ) -> crate::vfx::VfxAtmosphereFog {
        build_live_vfx_atmosphere_fog(map_name, lighting, scene_lights, camera_eye)
    }

    /// Builds a finite-guarded [`crate::vfx::VfxDecalLighting`] from live [`Lighting`], optional
    /// [`crate::lighting::SceneLights`], and indoor/outdoor `weather_exposure` (`Menumap` and
    /// untitled scenes return exact `[1.0, 1.0, 1.0]` identity; **UNVERIFIED** host wire-up).
    pub fn build_live_vfx_decal_lighting(
        map_name: &str,
        lighting: &Lighting,
        scene_lights: Option<&crate::lighting::SceneLights>,
        weather_exposure: f32,
    ) -> crate::vfx::VfxDecalLighting {
        build_live_vfx_decal_lighting(map_name, lighting, scene_lights, weather_exposure)
    }

    /// Builds live `(soft_range_uu, near_fade_start_uu)` soft-particle feathering parameters via
    /// [`crate::ambient_vfx::recommended_weather_soft_particle_params`] (`(0.0, 0.0)` on `Menumap`
    /// or untitled scenes; **UNVERIFIED** host wire-up).
    pub fn build_live_vfx_soft_particle_params(
        map_name: &str,
        ambient_vfx: Option<&AmbientVfxState>,
    ) -> (f32, f32) {
        build_live_vfx_soft_particle_params(map_name, ambient_vfx)
    }

    /// Resolves the live `(VfxAtmosphereFog, VfxDecalLighting, (soft_range_uu, near_fade_start_uu))`
    /// tuple for this [`PlayDrawer`]'s active map, `SceneLights`, `AmbientVfxState`, `lighting`,
    /// and `camera_eye` without requiring a GPU device (pure-CPU; **UNVERIFIED**).
    pub fn resolve_live_vfx_frame_params(
        &self,
        lighting: &Lighting,
        camera_eye: [f32; 3],
    ) -> (
        crate::vfx::VfxAtmosphereFog,
        crate::vfx::VfxDecalLighting,
        (f32, f32),
    ) {
        let active_lights = self
            .bounded_pp_lights
            .as_deref()
            .or_else(|| self.day_night.as_ref().map(|dn| dn.base_lights.as_ref()));
        let weather_exposure = self
            .ambient_vfx
            .as_ref()
            .map_or(1.0, AmbientVfxState::effective_outdoor_exposure);
        let fog = build_live_vfx_atmosphere_fog(&self.map_name, lighting, active_lights, camera_eye);
        let decal =
            build_live_vfx_decal_lighting(&self.map_name, lighting, active_lights, weather_exposure);
        let soft = build_live_vfx_soft_particle_params(&self.map_name, self.ambient_vfx.as_ref());
        (fog, decal, soft)
    }

    /// Resolves and pushes live atmospheric fog, persistent decal lighting, and soft-particle
    /// feathering into the attached [`VfxRenderer`] (no-op on GPU when headless; **UNVERIFIED**).
    pub fn sync_live_vfx_renderer_atmosphere(
        &mut self,
        lighting: &Lighting,
        camera_eye: [f32; 3],
    ) -> (
        crate::vfx::VfxAtmosphereFog,
        crate::vfx::VfxDecalLighting,
        (f32, f32),
    ) {
        let (fog, decal, (soft_range_uu, near_fade_start_uu)) =
            self.resolve_live_vfx_frame_params(lighting, camera_eye);
        if let Some(vfx) = self.vfx_renderer.as_mut() {
            sync_vfx_renderer_atmosphere_and_decal_lighting(
                vfx,
                fog,
                decal,
                soft_range_uu,
                near_fade_start_uu,
            );
        }
        (fog, decal, (soft_range_uu, near_fade_start_uu))
    }

    /// Resets attached [`VfxRenderer`] atmospheric fog, decal lighting, and soft-particle
    /// feathering back to exact identity defaults (called on map transition / reload).
    pub fn reset_vfx_atmosphere_and_decal_lighting(&mut self) {
        if let Some(vfx) = self.vfx_renderer.as_mut() {
            sync_vfx_renderer_atmosphere_and_decal_lighting(
                vfx,
                crate::vfx::VfxAtmosphereFog::default(),
                crate::vfx::VfxDecalLighting::default(),
                0.0,
                0.0,
            );
        }
    }
}

