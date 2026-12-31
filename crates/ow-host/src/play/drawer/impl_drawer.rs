//! Submodule of play::drawer. Split mechanically without logic changes
//! (AI-assisted (Antigravity / Gemini Helium Low)).

use super::*;

impl Drawer for PlayDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.window
    }

    fn attach(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, format: wgpu::TextureFormat) -> Result<(), String> {
        let started = Instant::now();
        let plan = self.plan.take().ok_or("the scene is attached already")?;
        let mut textures = self.textures.take().ok_or("the scene is attached already")?;
        let mut gpu_textures = self.gpu_textures.take();
        let post_process_lut = self.post_process_lut.take();
        let owtx_cache = crate::render::GpuTextureDiskCache::default_dir().and_then(|dir| {
            let stamps = self
                .cooked
                .as_deref()
                .map(collect_cooked_tfc_source_stamps)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(crate::render::GpuTextureDiskCache::discover_install_source_stamps);
            (!stamps.is_empty()).then(|| (crate::render::GpuTextureDiskCache::at_dir(dir), stamps))
        });
        let used_owtx_cache = owtx_cache.is_some();
        // Calibrate `Menumap`'s shadowed canyon indirect bounce and daylight tonemapping so the
        // home screen opens in bright, crisp Pandora daylight (lifting Menumap's near-black
        // `lower_brightness = 0.1` ground bounce and `tonemap_scale = 1.0 / desat = 0.20`
        // bounded volume without clipping the sky; **UNVERIFIED** host calibration).
        if is_front_end_menu_map(&self.map_name) {
            if let Some((raw_u, raw_l)) = self.lighting.fog.raw_sky {
                let lifted_u = [
                    raw_u[0].max(0.55),
                    raw_u[1].max(0.62),
                    raw_u[2].max(0.76),
                ];
                let lifted_l = [
                    raw_l[0].max(0.62),
                    raw_l[1].max(0.54),
                    raw_l[2].max(0.46),
                ];
                self.lighting.fog.raw_sky = Some((lifted_u, lifted_l));
            }
            if let Some(pp) = self.post_process.as_mut() {
                pp.tonemapper_scale = pp.tonemapper_scale.max(1.55);
                pp.desaturation = pp.desaturation.min(0.06);
                if pp.rim_shader_color.is_none() {
                    pp.rim_shader_color = Some([0.47, 0.59, 0.83]);
                }
            }
            if self.lighting.rim_color().is_none() {
                self.lighting = self.lighting.with_rim_color(Some([0.47, 0.59, 0.83]));
            }
            if self.ambient_vfx.is_none() {
                let mut vfx = Self::menumap_waterfall_ambient_vfx();
                vfx.step(1.25);
                self.ambient_vfx = Some(vfx);
            }
        }
        let mut renderer = if let Some(gpu_textures) = &mut gpu_textures {
            if let Some((ref cache, ref stamps)) = owtx_cache {
                SceneRenderer::new_with_gpu_textures_with_cache(
                    device,
                    queue,
                    format,
                    &plan,
                    self.lighting,
                    gpu_textures,
                    cache,
                    stamps,
                    None,
                )?
            } else {
                SceneRenderer::new_with_gpu_textures(
                    device,
                    queue,
                    format,
                    &plan,
                    self.lighting,
                    gpu_textures,
                )?
            }
        } else {
            SceneRenderer::new(device, queue, format, &plan, self.lighting, &mut textures)?
        };
        // Spawn background `UI_Mission.MissionInterface` SWF extraction off-thread so interactive
        // mission turn-ins display real BL2 Scaleform with zero Frame 1 cost (Wave 6 W6-11 / W6-9).
        if self.mission_turn_in.is_some()
            && self.mission_turn_in_swf_rx.is_none()
            && self.mission_turn_in_bundle.is_none()
            && self.ui.is_some()
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let (tx, rx) = std::sync::mpsc::channel();
            if std::thread::Builder::new()
                .name("ow-mission-turnin-swf".into())
                .spawn(move || {
                    let res = crate::missions_movie::prepare_mission_turnin_swf_bundle(&cooked_dir)
                        .map_err(|e| e.to_string());
                    let _ = tx.send(res);
                })
                .is_ok()
            {
                self.mission_turn_in_swf_rx = Some(rx);
            }
        }
        let profile_startup = std::env::var_os("OPENWILLOW_PROFILE_STARTUP")
            .is_some_and(|v| !v.is_empty() && v != "0");
        if profile_startup {
            eprintln!(
                "[STARTUP_PROFILE] STAGE gpu_scene_upload_ms={} (owtx_cache={})",
                ow_core::fmt::fmt_f(started.elapsed().as_secs_f64() * 1000.0, 2),
                used_owtx_cache,
            );
        }
        // Release CPU DrawPlan buffers immediately after static mesh upload; keep `gpu_textures`
        // alive across terrain upload so `TerrainRenderer::from_meshes_with_gpu_textures_and_normals`
        // uploads native BC1/BC3 terrain diffuse + cooked companion normal maps, then drop immediately!
        drop(plan);
        let t_pp = Instant::now();
        // Auto-wire real GPU DeviceType (honoring OW_GPU_PROFILE) before initial dynamic-light upload.
        if self.adapter_device_type.is_none()
            && let Some(detected) = crate::app::attaching_adapter_device_type()
        {
            self.adapter_device_type = Some(resolve_effective_device_type_from_env(detected));
        }
        if let Some(effective) = self.adapter_device_type {
            renderer.configure_for_device_type(effective);
            self.emit_gpu_profile_notice_once(effective);
        }
        let pp = self.post_process.clone().unwrap_or_default();
        if self.lighting.rim_color().is_none()
            && let Some(rim) = pp.rim_shader_color
        {
            self.lighting = self.lighting.with_rim_color(Some(rim));
            if self.base_rim_color.is_none() {
                self.base_rim_color = self.lighting.rim_color();
            }
        }
        renderer.set_post_process(device, queue, pp.clone(), post_process_lut.as_ref());
        renderer
            .post_process_mut()
            .set_world_dof_and_bloom_from_settings(&pp);
        // Wave 23B (#1446): forward active InkDistanceProfile fade bounds onto PostProcessPass
        // when explicitly configured (preserving cooked defaults on untouched drawers).
        let pending_ink_profile = super::wave21_25_drawer_glue::with_wave21_25_drawer_ref(
            &self.report,
            |w| w.filter(|st| st.ink_profile_dirty).map(|st| st.ink_distance_profile),
        );
        if let Some(ink_prof) = pending_ink_profile {
            super::draw_world::sync_ink_distance_profile_to_renderer(&mut renderer, ink_prof);
            super::wave21_25_drawer_glue::with_wave21_25_drawer_mut(&self.report, |w| {
                w.ink_profile_dirty = false;
            });
        }
        // Wave 9C (#1338): forward cooked `SceneLights::light_shafts` into `PostProcessPass`
        // (clearing cleanly to disabled defaults on maps without light shafts).
        let initial_light_shafts = self.active_scene_light_shafts().unwrap_or_default();
        renderer
            .post_process_mut()
            .set_light_shafts(initial_light_shafts);
        // Load & upload cooked `Common_Textures.Gray.Vignette_Gray` from installed `Startup.upk`
        // (gracefully falling back to the analytic 256x128 vignette on synthetic/missing installs).
        if let Some(cooked_dir) = self.cooked.as_deref()
            && let Some(vignette_tex) =
                crate::postprocess::decode_cooked_vignette_gray_from_dir(cooked_dir)
        {
            let _ = renderer
                .post_process_mut()
                .set_vignette_texture(device, queue, Some(&vignette_tex));
        }
        drop(post_process_lut);
        if !self.dynamic_lights.is_empty() {
            renderer.set_dynamic_lights(queue, &self.dynamic_lights);
        }
        let pp_ms = t_pp.elapsed().as_secs_f64() * 1000.0;
        let t_terrain = Instant::now();
        let scene_fmt = renderer.scene_color_format();
        let initial_light_cap = renderer.max_dynamic_lights();
        let initial_twilight = self.lighting.fog.sky_twilight_weight.clamp(0.0, 1.0);
        let terrain_meshes = std::mem::take(&mut self.terrain_meshes);
        let (uploaded_terrain_meshes, uploaded_terrain_tris, uploaded_terrain_normals) =
            if !terrain_meshes.is_empty() {
                let mut terrain = Self::upload_terrain_with_gpu_textures_and_normals(
                    device,
                    queue,
                    scene_fmt,
                    &terrain_meshes,
                    gpu_textures.as_mut(),
                    &mut textures,
                    &self.terrain_layer_normal_overrides,
                )
                .map_err(|e| format!("uploading terrain: {e}"))?;
                terrain.set_twilight_weight(initial_twilight);
                if !self.dynamic_lights.is_empty() {
                    let _ = terrain.set_dynamic_lights_capped(
                        queue,
                        &self.dynamic_lights,
                        initial_light_cap,
                    );
                }
                let stats = terrain.stats();
                renderer.set_terrain(Some(terrain));
                (stats.meshes, stats.triangles, stats.normal_maps_uploaded)
            } else {
                (0, 0, 0)
            };
        self.uploaded_terrain_normal_maps = uploaded_terrain_normals;
        drop(terrain_meshes);
        drop(gpu_textures);
        let terrain_ms = t_terrain.elapsed().as_secs_f64() * 1000.0;
        let bsp_batches = std::mem::take(&mut self.bsp_batches);
        let bsp_materials = std::mem::take(&mut self.bsp_materials);
        let (uploaded_bsp_batches, uploaded_bsp_tris) = if !bsp_batches.is_empty() {
            let textures_ref = &mut textures;
            let mut bsp = BspRenderer::from_batches(
                device,
                queue,
                scene_fmt,
                &bsp_batches,
                |mat_path| {
                    let paths = mat_path.and_then(|p| bsp_materials.get(p));
                    resolve_bsp_material_input(paths, textures_ref)
                },
            )
            .map_err(|e| format!("uploading BSP: {e}"))?;
            if !self.dynamic_lights.is_empty() {
                let _ = bsp.set_dynamic_lights_capped(queue, &self.dynamic_lights, initial_light_cap);
            }
            // Wave 9C (#1334): bind SceneRenderer's real-time directional sun shadow map onto
            // `BspRenderer` so indoor/outdoor BSP walls & floors receive live sun shadows.
            bsp.set_directional_shadow_map(
                device,
                renderer.directional_shadow_view(),
                renderer.directional_shadow_sampler(),
            );
            let count = bsp.batch_count();
            let tris = bsp.triangle_count();
            self.bsp_renderer = Some(bsp);
            (count, tris)
        } else {
            self.bsp_renderer = None;
            (0, 0)
        };
        drop(bsp_batches);
        drop(bsp_materials);
        // Release the remaining CPU texture decoder closure (and its captured DefStore/Scene/MaterialLibrary/
        // SceneLighting/pillar/FT buffers) immediately before the first gameplay frame!
        drop(textures);
        let t_arms = Instant::now();
        if let Some(arms) = &mut self.arms {
            arms.attach_with_queue(device, queue, scene_fmt)?;
        }
        if let Some(weapons) = &mut self.weapons {
            weapons.attach(device, queue, scene_fmt)?;
        }
        if let Ok(mut vfx) = VfxRenderer::new(device, scene_fmt) {
            if let Some(textures) = self.pending_weather_textures.take() {
                let _ = vfx.upload_cooked_weather_textures(device, queue, &textures);
            }
            self.vfx_renderer = Some(vfx);
        }
        self.dynamic_3d_props = Some(Dynamic3dPropRenderer::new(device, scene_fmt));
        if let Some(pawns) = &mut self.pawns {
            pawns.attach(device, scene_fmt)?;
        }
        let arms_weap_vfx_ms = t_arms.elapsed().as_secs_f64() * 1000.0;
        let t_ui = Instant::now();
        if let Some(ui) = &mut self.ui {
            if let Some(effective) = self.adapter_device_type {
                ui.set_integrated_gpu(is_integrated_or_cpu_device(effective));
            }
            let initial_size = self.window.unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE);
            ui.attach(device, queue, format, initial_size)?;
            // Pre-warm map boss title cards asynchronously so first boss intro has zero hitch.
            if !self.map_name.is_empty() && !is_front_end_menu_map(&self.map_name) {
                let _ = ui.start_background_titlecard_prewarm(&self.map_name);
            }
        }
        let ui_attach_ms = t_ui.elapsed().as_secs_f64() * 1000.0;
        if profile_startup {
            eprintln!(
                "[STARTUP_PROFILE] STAGE attach_sub_ms pp={} terrain={} arms_weap_vfx={} ui_attach={}",
                ow_core::fmt::fmt_f(pp_ms, 2),
                ow_core::fmt::fmt_f(terrain_ms, 2),
                ow_core::fmt::fmt_f(arms_weap_vfx_ms, 2),
                ow_core::fmt::fmt_f(ui_attach_ms, 2),
            );
        }
        self.format = Some(format);
        let mut report = self.report.borrow_mut();
        report.draw.upload_time = started.elapsed();
        report.draw.upload = renderer.upload;
        report.draw.draw_calls = renderer.draw_calls();
        report.draw.blended_instances = renderer.blended_instances();
        report.draw.terrain_meshes = uploaded_terrain_meshes;
        report.draw.terrain_triangles = uploaded_terrain_tris;
        report.draw.bsp_batches = uploaded_bsp_batches;
        report.draw.bsp_triangles = uploaded_bsp_tris;
        report.draw.dynamic_lights = renderer.dynamic_light_count();
        if let Some(sc) = self.dynamic_actors_scene.as_ref() {
            let _ = renderer.register_dynamic_actors_from_scene(sc);
            renderer.reset_actor_visibility();
            self.story_actors.reset_actor_visibility_overrides();
            for (path, visible) in &self.replay_visibility_overrides {
                let _ = resolve_and_apply_actor_visibility(&mut renderer, Some(sc), path, *visible);
                self.story_actors
                    .set_actor_visibility_override(path, *visible);
            }
        }
        if self.pending_visibility_reset {
            renderer.reset_actor_visibility();
            self.story_actors.reset_actor_visibility_overrides();
            self.pending_visibility_reset = false;
        }
        if !self.pending_visibility_overrides.is_empty() {
            let queued = std::mem::take(&mut self.pending_visibility_overrides);
            for (path, visible) in queued {
                let _ = resolve_and_apply_actor_visibility(
                    &mut renderer,
                    self.dynamic_actors_scene.as_ref(),
                    &path,
                    visible,
                );
                self.story_actors
                    .set_actor_visibility_override(&path, visible);
            }
        }
        self.renderer = Some(renderer);
        self.overlay = Some(crate::overlay::Overlay::new(device, format));
        // Initialize translucent screen-space `Part_VoG_Echo` Angel/Lilith hologram pass with
        // cooked `Echo_Masks`, `electric_light`, and `Tex_StaticAngelMonitor` when BL2 packages
        // are available, falling back cleanly to procedural stand-ins (Wave 5 P5-01 / P5-19).
        if let Some(cooked_dir) = self.cooked.as_deref()
            && let Some(install_root) = cooked_dir.parent().and_then(Path::parent)
        {
            self.angel_vog_state.set_movies_root(install_root);
        }
        if self.angel_vog_assets.is_none()
            && let Some(cooked_dir) = self.cooked.as_deref()
            && let Ok(assets) = ow_assets::vog_assets::extract_vog_echo_assets(cooked_dir)
        {
            self.angel_vog_state.apply_assets(&assets);
            self.angel_vog_assets = Some(assets);
        }
        let mut vog_pass = crate::angel_vog::AngelVogPass::new(
            device,
            queue,
            format,
            self.angel_vog_assets.as_ref(),
        );
        vog_pass.set_live_overrides(self.live_angel_overrides);
        self.angel_vog_pass = Some(vog_pass);
        if let Some(arms) = self.arms.as_mut() {
            arms.set_player_view_offset(self.live_viewmodel_offset_xyz);
        }
        // Auto-start background cooked 3D story actor cast loading if not already spawned in `main.rs`
        // (lane STORY-C3 + `MENUMAP-EXACT-1` background Claptrap on `Menumap`; UNVERIFIED).
        if self.story_cast_handle.is_none()
            && !self.story_actors.is_loading()
            && self.story_actors.loaded_archetype_count() == 0
            && !self.map_name.is_empty()
            && let Some(cooked_dir) = self.cooked.as_deref()
        {
            if is_front_end_menu_map(&self.map_name) {
                self.story_cast_handle = Some(crate::story_actors::spawn_story_cast_loader(
                    cooked_dir.to_path_buf(),
                    self.map_name.clone(),
                    vec![ow_assets::story_cast::StoryActorArchetype::Claptrap],
                ));
            } else {
                self.story_actors.start_background_load(cooked_dir, &self.map_name);
            }
        }
        // Spawn background extractor for environment `SkeletalMeshActor` placements (den holes,
        // cloth/banners), `Skel_BullymongPile` SM3 materials, cooked `ClaptrapEye`, and 3D
        // `AkAmbientSound` emitters with zero Frame 1 stall.
        if self.world_map_extras_handle.is_none()
            && !self.map_name.is_empty()
            && !is_front_end_menu_map(&self.map_name)
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let exclude_positions: Vec<[f32; 3]> = self
                .pending_loot_container_updates
                .iter()
                .map(|u| u.pos)
                .collect();
            self.world_map_extras_handle = Some(spawn_world_map_extras_loader(
                cooked_dir,
                self.map_name.clone(),
                exclude_positions,
            ));
        }
        if self.inventory_prewarm_enabled
            && self.prewarm_maya_rx.is_none()
            && self.prewarm_startup_rx.is_none()
            && let Some(cooked_dir) = self.cooked.clone()
        {
            let maya_cfg = self.maya_stage_config;
            let (maya_tx, maya_rx) = mpsc::channel();
            let (startup_tx, startup_rx) = mpsc::channel();
            match std::thread::Builder::new()
                .name("ow-inv-prewarm".to_string())
                .spawn(move || {
                    let _ = maya_tx.send(PreparedMayaAssets::load_cpu(&cooked_dir, &maya_cfg));
                    let _ = startup_tx.send(PrewarmedStartupContext::open_startup(&cooked_dir));
                }) {
                Ok(_) => {
                    self.prewarm_maya_rx = Some(maya_rx);
                    self.prewarm_startup_rx = Some(startup_rx);
                }
                Err(err) => {
                    eprintln!("play: failed to spawn ow-inv-prewarm thread ({err}); using lazy inventory load");
                }
            }
        }
        Ok(())
    }

    /// Routes pointer events into Front-End, Pause Menu, Fast Travel, Vending Machine, or Inventory UI hit-testers
    /// while open (zero cost during closed gameplay; Wave 2 / WAB-INT, AI-assisted (Antigravity / Gemini 4 Neon)).
    fn window_event(&mut self, event: &winit::event::WindowEvent) {
        use winit::event::{ElementState, MouseButton, WindowEvent};
        if let WindowEvent::KeyboardInput { event: key_ev, .. } = event
            && key_ev.state == ElementState::Pressed
            && !key_ev.repeat
            && matches!(
                key_ev.physical_key,
                winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::F9)
            )
        {
            self.request_live_tune_snapshot(None);
            return;
        }
        if self.front_end_menu.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.vendor_ui.is_some()
        {
            // When Track 1's real `UI_Lobby_LoadCharacter.LoadCharacter` SWF is open for
            // `[C] Select Character` / `SELECT CHARACTER`, route all keyboard/mouse input
            // directly into `LoadCharacterMovieStage`.
            if self.front_end_menu.as_ref().is_some_and(|fe| {
                fe.open && fe.page == crate::pause_movie::FrontEndPage::SelectCharacter
            }) && self
                .ui
                .as_ref()
                .is_some_and(WindowedUiLayer::is_load_character_open)
            {
                let outcome = self
                    .ui
                    .as_mut()
                    .and_then(|u| u.handle_load_character_window_event(event));
                if let (Some(outcome), Some(bridge)) = (outcome, self.action_bridge.as_ref()) {
                    if let Some(u) = self.ui.as_mut() {
                        u.close_load_character();
                    }
                    super::set_load_character_active(bridge, false);
                    match outcome {
                        crate::load_character_movie::LoadCharacterOutcome::Cancelled => {
                            bridge.push_front_end_action(FrontEndMenuAction::BackToMain);
                        }
                        crate::load_character_movie::LoadCharacterOutcome::Selected(entry) => {
                            if entry.is_create_new() {
                                bridge.push_front_end_action(FrontEndMenuAction::StartNewGame {
                                    class: entry.class,
                                });
                            } else {
                                super::push_loaded_character_selection(bridge, entry);
                            }
                        }
                    }
                }
                return;
            }
            match event {
                WindowEvent::KeyboardInput { event: key_ev, .. }
                    if key_ev.state == ElementState::Pressed
                        && self.front_end_menu.is_some() =>
                {
                    if let (Some(fe_state), Some(bridge)) =
                        (self.front_end_menu.as_ref(), self.action_bridge.as_ref())
                    {
                        match key_ev.physical_key {
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyN)
                                if !key_ev.repeat
                                    && fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                bridge.push_front_end_action(
                                    FrontEndMenuAction::CycleNetworkMode,
                                );
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyM)
                                if !key_ev.repeat
                                    && fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                bridge.push_front_end_action(FrontEndMenuAction::OpenMods);
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyQ)
                                if fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                super::push_menumap_orbit_delta(bridge, -6.0, 0.0);
                            }
                            winit::keyboard::PhysicalKey::Code(winit::keyboard::KeyCode::KeyE)
                                if fe_state.page == crate::pause_movie::FrontEndPage::Main =>
                            {
                                super::push_menumap_orbit_delta(bridge, 6.0, 0.0);
                            }
                            _ => {}
                        }
                    }
                }
                WindowEvent::CursorMoved { position, .. } => {
                    if position.x.is_finite() && position.y.is_finite() {
                        let px = position.x as f32;
                        let py = position.y as f32;
                        let prev_drag = self.menumap_drag_last_pos;
                        self.last_cursor_physical_pos = Some((px, py));
                        if self.menumap_orbit_dragging {
                            self.menumap_drag_last_pos = Some((px, py));
                            if let (Some((lx, ly)), Some(bridge)) =
                                (prev_drag, self.action_bridge.as_ref())
                            {
                                let dx = (px - lx).clamp(-120.0, 120.0);
                                let dy = (py - ly).clamp(-120.0, 120.0);
                                if dx.abs() > 0.01 || dy.abs() > 0.01 {
                                    // Host manual orbit drag sensitivity (`0.25 deg/px` yaw,
                                    // `0.12 deg/px` pitch; **UNVERIFIED** in running game).
                                    super::push_menumap_orbit_delta(
                                        bridge,
                                        dx * 0.25,
                                        -dy * 0.12,
                                    );
                                }
                            }
                        }
                        let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                        let in_bounds = viewport.0 > 0
                            && viewport.1 > 0
                            && px >= 0.0
                            && py >= 0.0
                            && px <= viewport.0 as f32
                            && py <= viewport.1 as f32;
                        if in_bounds && self.action_bridge.is_some() {
                            // Suppress touchpad 1px micro-jitter (< 1.5 px squared distance from
                            // last hover anchor) so keyboard navigation never gets hijacked.
                            let moved_enough = self.with_wave17_drawer_mut(|st| {
                                match st.last_menu_hover_px {
                                    None => {
                                        st.last_menu_hover_px = Some((px, py));
                                        true
                                    }
                                    Some((lx, ly)) => {
                                        let dx = px - lx;
                                        let dy = py - ly;
                                        if dx * dx + dy * dy >= 2.25 {
                                            st.last_menu_hover_px = Some((px, py));
                                            true
                                        } else {
                                            false
                                        }
                                    }
                                }
                            });
                            if moved_enough {
                                let norm_x = px / viewport.0 as f32;
                                let norm_y = py / viewport.1 as f32;
                                let last_target = self.with_wave17_drawer_ref(|e| {
                                    e.and_then(|st| st.last_menu_hover_target)
                                });
                                let mut next_target: Option<(u8, usize)> = None;
                                // Read-only hit-testing: never mutate drawer-side selection on
                                // hover so snapshots never snap back for 1 frame; only publish
                                // when the hovered row differs from current selection or last sent.
                                if let Some(ref fe_state) = self.front_end_menu {
                                    if fe_state.page == crate::pause_movie::FrontEndPage::Options
                                        && let Some(ref opts_state) = self.front_end_options_menu
                                    {
                                        if let Some(idx) = self
                                            .ui
                                            .as_ref()
                                            .filter(|u| {
                                                u.is_bl2_options_ready() || u.is_bl2_pause_ready()
                                            })
                                            .and_then(|u| {
                                                u.hit_test_options_hover(norm_x, norm_y, opts_state)
                                            })
                                        {
                                            next_target = Some((1, idx));
                                            if (idx != opts_state.selected
                                                || last_target != Some((1, idx)))
                                                && let Some(bridge) = self.action_bridge.as_ref()
                                            {
                                                bridge.set_front_end_hover(idx);
                                            }
                                        }
                                    } else if let Some(idx) = self
                                        .ui
                                        .as_ref()
                                        .filter(|u| u.is_bl2_pause_ready())
                                        .and_then(|u| {
                                            u.hit_test_front_end_hover(norm_x, norm_y, fe_state)
                                        })
                                    {
                                        next_target = Some((2, idx));
                                        if (idx != fe_state.selected_index
                                            || last_target != Some((2, idx)))
                                            && let Some(bridge) = self.action_bridge.as_ref()
                                        {
                                            bridge.set_front_end_hover(idx);
                                        }
                                    }
                                } else if self.pause_menu.is_some()
                                    && self.pause_options_open
                                    && let Some(ref opts_state) = self.pause_options_menu
                                {
                                    if let Some(idx) = self
                                        .ui
                                        .as_ref()
                                        .filter(|u| {
                                            u.is_bl2_options_ready() || u.is_bl2_pause_ready()
                                        })
                                        .and_then(|u| {
                                            u.hit_test_options_hover(norm_x, norm_y, opts_state)
                                        })
                                    {
                                        next_target = Some((3, idx));
                                        if (idx != opts_state.selected
                                            || last_target != Some((3, idx)))
                                            && let Some(bridge) = self.action_bridge.as_ref()
                                        {
                                            bridge.set_front_end_hover(idx);
                                        }
                                    }
                                } else if let Some(ref pause_state) = self.pause_menu
                                    && !self.pause_options_open
                                {
                                    let bl2_pause_ready = self
                                        .ui
                                        .as_ref()
                                        .is_some_and(WindowedUiLayer::is_bl2_pause_ready);
                                    let hit = if bl2_pause_ready {
                                        self.ui.as_ref().and_then(|u| {
                                            u.handle_pause_hover(norm_x, norm_y, pause_state)
                                        })
                                    } else {
                                        crate::overlay::hit_test_pause_menu_overlay(
                                            viewport.0,
                                            viewport.1,
                                            px,
                                            py,
                                            pause_state,
                                        )
                                    };
                                    if let Some(idx) = hit {
                                        next_target = Some((4, idx));
                                        if (idx != pause_state.selected
                                            || last_target != Some((4, idx)))
                                            && let Some(bridge) = self.action_bridge.as_ref()
                                        {
                                            bridge.set_pause_hover(idx);
                                        }
                                    }
                                } else if self.pause_menu.is_none()
                                    && let Some(ref mut ft_state) = self.fast_travel_menu
                                    && let Some(
                                        FastTravelClickTarget::LocationRow(idx)
                                        | FastTravelClickTarget::MapPin(idx),
                                    ) = self
                                        .ui
                                        .as_mut()
                                        .filter(|u| u.is_bl2_fast_travel_ready())
                                        .and_then(|u| {
                                            u.handle_fast_travel_hover(norm_x, norm_y, ft_state)
                                        })
                                {
                                    next_target = Some((5, idx));
                                    if let Some(bridge) = self.action_bridge.as_ref() {
                                        bridge.set_fast_travel_hover(idx);
                                    }
                                }
                                self.with_wave17_drawer_mut(|st| {
                                    st.last_menu_hover_target = next_target;
                                });
                            }
                        }
                    }
                }
                WindowEvent::Focused(false) => {
                    self.last_cursor_physical_pos = None;
                    self.menumap_orbit_dragging = false;
                    self.menumap_drag_last_pos = None;
                    self.with_wave17_drawer_mut(|st| {
                        st.last_menu_hover_px = None;
                        st.last_menu_hover_target = None;
                    });
                }
                WindowEvent::MouseInput {
                    state: ElementState::Released,
                    button: MouseButton::Right | MouseButton::Left,
                    ..
                } => {
                    self.menumap_orbit_dragging = false;
                    self.menumap_drag_last_pos = None;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Right,
                    ..
                } if self.front_end_menu.as_ref().is_some_and(|fe| {
                    fe.page == crate::pause_movie::FrontEndPage::Main
                }) => {
                    self.menumap_orbit_dragging = true;
                    self.menumap_drag_last_pos = self.last_cursor_physical_pos;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let viewport = self.size.or(self.window).unwrap_or((1280, 720));
                    if viewport.0 > 0
                        && viewport.1 > 0
                        && let Some((px, py)) = self.last_cursor_physical_pos
                        && px.is_finite()
                        && py.is_finite()
                        && px >= 0.0
                        && py >= 0.0
                        && px <= viewport.0 as f32
                        && py <= viewport.1 as f32
                        && let Some(bridge) = self.action_bridge.as_ref()
                    {
                        let norm_x = px / viewport.0 as f32;
                        let norm_y = py / viewport.1 as f32;
                        if let Some(ref mut fe_state) = self.front_end_menu {
                            if fe_state.page == crate::pause_movie::FrontEndPage::Options
                                && let Some(ref mut opts_state) = self.front_end_options_menu
                            {
                                if let Some(action) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                    .and_then(|u| {
                                        u.handle_options_click(norm_x, norm_y, opts_state)
                                    })
                                {
                                    super::push_front_end_options_action(bridge, action);
                                }
                            } else if let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_pause_ready())
                                .and_then(|u| u.handle_front_end_click(norm_x, norm_y, fe_state))
                            {
                                bridge.push_front_end_action(action);
                            } else if norm_x > 0.45
                                && fe_state.page == crate::pause_movie::FrontEndPage::Main
                            {
                                // Dragging on the right 55% 3D viewport orbits `Menumap`'s camera.
                                self.menumap_orbit_dragging = true;
                                self.menumap_drag_last_pos = Some((px, py));
                            }
                        } else if let Some(ref pause_state) = self.pause_menu {
                            if self.pause_options_open
                                && let Some(ref mut opts_state) = self.pause_options_menu
                            {
                                if let Some(action) = self
                                    .ui
                                    .as_ref()
                                    .filter(|u| u.is_bl2_options_ready() || u.is_bl2_pause_ready())
                                    .and_then(|u| {
                                        u.handle_options_click(norm_x, norm_y, opts_state)
                                    })
                                {
                                    super::push_front_end_options_action(bridge, action);
                                }
                            } else {
                                // Never fall through to invisible centered fallback hitboxes when native
                                // Scaleform `TitleMenusClik` is rendering the Pause Menu.
                                let bl2_pause_ready =
                                    self.ui.as_ref().is_some_and(WindowedUiLayer::is_bl2_pause_ready);
                                let hit = if bl2_pause_ready {
                                    self.ui
                                        .as_ref()
                                        .and_then(|u| u.handle_pause_click(norm_x, norm_y, pause_state))
                                } else {
                                    crate::overlay::hit_test_pause_menu_overlay(
                                        viewport.0,
                                        viewport.1,
                                        px,
                                        py,
                                        pause_state,
                                    )
                                };
                                if let Some(idx) = hit {
                                    bridge.push_pause_click(idx);
                                }
                            }
                        } else if let Some(ref mut ft_state) = self.fast_travel_menu
                            && let Some(action) = self
                                .ui
                                .as_mut()
                                .filter(|u| u.is_bl2_fast_travel_ready())
                                .and_then(|u| u.handle_fast_travel_click(norm_x, norm_y, ft_state))
                        {
                            bridge.push_fast_travel_action(action);
                        } else if self.vendor_ui.is_some()
                            && let Some(action) = self
                                .ui
                                .as_ref()
                                .filter(|u| u.is_bl2_vendor_ready())
                                .and_then(|u| u.handle_vendor_click(norm_x, norm_y))
                        {
                            bridge.push_vendor_click(action);
                        }
                    }
                }
                _ => {}
            }
            return;
        }
        if self.inventory_ui.is_some() {
            self.handle_inventory_window_event(event);
        }
    }

    fn snapshot(&mut self, snapshot: &Snapshot) {
        // The controller publishes the one-shot phase and clock in the actor
        // pose. Never infer it from being unarmed or from HUD visibility.
        let wake = snapshot.story_actors.iter()
            .find(|a| a.visible && a.anim_role == StoryAnimRole::IntroDig)
            .map(|a| a.anim_time_sec)
            .filter(|t| t.is_finite() && *t >= 0.0);
        self.active_wake_elapsed = wake;
        self.feel_offset = snapshot.weapon_feel_offset;
        self.footstep_surface = snapshot.footstep_surface;
        self.has_cooked_eye_rip_audio_authority = snapshot.has_cooked_eye_rip_audio_authority;
        self.eye_rip_color_scale = snapshot.eye_rip_color_scale;
        self.hide_rotating_fan = snapshot.hide_rotating_fan;
        self.world_skeletal_props
            .set_hide_rotating_fan(snapshot.hide_rotating_fan);
        let prev_eye_sparks_active = self.eye_sparks_active;
        self.eye_sparks_active = snapshot.eye_sparks_active;
        if snapshot.eye_sparks_active {
            self.hammerlock_eye_fix_dispatched = false;
        }
        self.last_dispatched_boss_sfx_events.clear();
        self.level_up_count = snapshot.level_up_count;
        self.pause_options_open = snapshot.pause_options_open;
        self.pause_options_menu = snapshot.pause_options_menu.clone();
        self.claptrap_eye_pickup_pose = snapshot.claptrap_eye_pickup_pose;
        if !snapshot.has_cooked_eye_rip_audio_authority {
            self.played_eye_rip_cinematic_events.clear();
        }
        self.pending_active_slot = snapshot.active_weapon_slot;
        if let Some(slot_idx) = snapshot.active_weapon_slot
            && let Some(weapons) = &mut self.weapons
        {
            weapons.set_active(slot_idx);
        }
        // Sync arms stance, manufacturer, ADS/walk blends, reload duration, and intro clock BEFORE
        // querying `active_intro_camera_delta_6dof()` so there is zero 1-frame camera-vs-arms lag.
        if let Some(arms) = &mut self.arms {
            arms.set_feel_offset(self.feel_offset);
            arms.set_sprinting(snapshot.player_sprinting);
            arms.set_weapon_manufacturer(snapshot.active_weapon_manufacturer.as_deref());
            arms.set_ads_blend(snapshot.active_ads_blend);
            arms.set_walk_blend(snapshot.active_walk_blend);
            arms.set_reload_duration_secs(snapshot.active_reload_duration_secs);
            if let Some(slot_idx) = snapshot.active_weapon_slot {
                let has_uploaded_weapon = self.weapons.as_ref().is_some_and(|w| w.slot_count() > 0);
                arms.set_unarmed(!has_uploaded_weapon);
                if let Some(sync_slot) = snapshot
                    .loadout_slots_sync
                    .as_ref()
                    .and_then(|slots| slots.get(slot_idx))
                {
                    arms.set_weapon_family(sync_slot.weapon_type);
                } else if let Some(weapons) = &self.weapons
                    && weapons.slot_count() > 0
                {
                    arms.set_weapon_family(weapons.active_family());
                }
            } else if wake.is_some()
                || self.weapons.as_ref().is_some_and(|w| w.slot_count() == 0)
                || snapshot
                    .loadout_slots_sync
                    .as_ref()
                    .is_some_and(Vec::is_empty)
            {
                arms.set_unarmed(true);
            }
            if let Some(elapsed) = wake {
                arms.sync_unarmed_intro_time(elapsed);
            }
        }
        self.set_matinee_director_camera(snapshot.matinee_director_camera.clone());
        let current_bridge_key = self.action_bridge.as_ref().map(wave5_bridge_key);
        if current_bridge_key != self.last_kismet_bridge_key {
            self.kismet_camera_fade = None;
            self.live_matinee_fade_alpha = None;
            self.last_kismet_bridge_key = current_bridge_key;
        }
        let mut bridged_matinee_ak_events: Vec<String> = Vec::new();
        if let Some(kismet_pres) = self.action_bridge.as_ref().and_then(take_kismet_presentation) {
            self.set_kismet_camera_fade(kismet_pres.camera_fade);
            self.live_matinee_fade_alpha = kismet_pres.matinee_fade_alpha.map(sanitize_unit_f32);
            bridged_matinee_ak_events = kismet_pres.matinee_ak_events;
            if kismet_pres.reset_actor_visibility {
                self.pending_visibility_overrides.clear();
                self.replay_visibility_overrides.clear();
                self.pending_visibility_reset = true;
            }
            if !kismet_pres.visibility_overrides.is_empty() {
                for (path, visible) in kismet_pres.visibility_overrides {
                    let trimmed = path.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if self.replay_visibility_overrides.len() < MAX_DRAWER_VISIBILITY_QUEUE
                        || self.replay_visibility_overrides.contains_key(trimmed)
                    {
                        self.replay_visibility_overrides
                            .insert(trimmed.to_string(), visible);
                    }
                    if self.pending_visibility_overrides.len() >= MAX_DRAWER_VISIBILITY_QUEUE {
                        self.pending_visibility_overrides.remove(0);
                    }
                    self.pending_visibility_overrides
                        .push((trimmed.to_string(), visible));
                }
            }
        }
        self.last_bridged_matinee_ak_events = bridged_matinee_ak_events.clone();
        self.title_card_fov_deg = None;
        let wave32_cam_dt = snapshot
            .sim_time
            .saturating_sub(self.vfx_sim_time)
            .as_secs_f32();
        if let Some(mut view) = snapshot.view {
            if view.fly {
                self.cancel_wave32_boss_card_blend();
            } else if let Some(director_cam) = self.matinee_director_camera.as_ref()
                && let Some((matinee_view, matinee_fov)) =
                    view_from_director_camera(view, director_cam)
            {
                self.cancel_wave32_boss_card_blend();
                self.title_card_fov_deg = matinee_fov;
                view = matinee_view;
            } else if let Some(elapsed) = wake {
                self.cancel_wave32_boss_card_blend();
                let (intro_delta_6dof, clip_duration) =
                    self.arms.as_ref().map_or((None, None), |arms| {
                        (
                            arms.active_intro_camera_delta_6dof(),
                            arms.unarmed_intro_duration_secs(),
                        )
                    });
                let (pos_off, rot_off) = resolve_wake_camera_offset(
                    elapsed,
                    clip_duration,
                    intro_delta_6dof,
                    view.rotation.yaw,
                    snapshot.down_camera.eye_height_uu as f32,
                );
                view.eye[0] += pos_off[0];
                view.eye[1] += pos_off[1];
                view.eye[2] += pos_off[2];
                view.rotation.pitch = view.rotation.pitch.wrapping_add(rot_off.pitch);
                view.rotation.yaw = view.rotation.yaw.wrapping_add(rot_off.yaw);
                view.rotation.roll = view.rotation.roll.wrapping_add(rot_off.roll);
            } else {
                let (eval_view, boss_fov) =
                    self.evaluate_wave32_live_camera(view, snapshot, wave32_cam_dt);
                self.title_card_fov_deg = boss_fov;
                view = eval_view;
            }
            self.view = Some(view);
        }
        if let Some(arms) = &mut self.arms {
            let paused = snapshot.pause_menu.is_some() || snapshot.front_end_menu.is_some();
            if let Some(elapsed) = wake {
                self.arms_time = Duration::from_secs_f32(elapsed);
            } else if !paused {
                self.arms_time = self.arms_time.saturating_add(snapshot.sim_time.saturating_sub(self.vfx_sim_time));
            }
            arms.snapshot(self.view, self.arms_time);
            if let Some(action) = snapshot.arms_action {
                if action == ArmsAction::Equip {
                    arms.begin_draw_raise();
                }
                let res = if action == ArmsAction::Reload
                    && let Some(dur) = snapshot.active_reload_duration_secs
                {
                    arms.trigger_reload_with_duration(dur)
                } else {
                    arms.trigger_action(action)
                };
                if let Err(err) = res {
                    self.report.borrow_mut().arms_action_errors.push(err.to_string());
                }
            }
            if !paused {
                let arms_dt = snapshot
                    .sim_time
                    .saturating_sub(self.vfx_sim_time)
                    .as_secs_f64();
                if arms_dt.is_finite() && arms_dt > 0.0 {
                    let _ = arms.step_draw_raise(arms_dt);
                }
            }
            // Cancel only the opening slot. A melee, sprint or weapon equip
            // started on the handoff frame must survive.
            if wake.is_none() && !paused && arms.is_unarmed() && arms.action() == ArmsAction::Equip
                && arms.active_action().slot.as_deref() == Some("native_unarmed_intro")
                && let Err(err) = arms.trigger_action(ArmsAction::Idle)
            {
                self.report.borrow_mut().arms_action_errors.push(err.to_string());
            }
        }
        self.active_ads_blend = if snapshot.active_ads_blend.is_finite() {
            snapshot.active_ads_blend.clamp(0.0, 1.0)
        } else {
            0.0
        };
        self.player_sprinting = snapshot.player_sprinting;
        if let Some(bridge) = self.action_bridge.as_ref()
            && let Some((rev, opts)) = read_wave5_user_options(bridge)
            && rev > self.last_applied_options_rev
        {
            self.last_applied_options_rev = rev;
            self.apply_user_options(&opts);
        }
        let vfx_dt = snapshot.sim_time.saturating_sub(self.vfx_sim_time).as_secs_f32();
        self.vfx_sim_time = snapshot.sim_time;
        let clamped_vfx_dt = if vfx_dt.is_finite() && vfx_dt > 0.0 {
            vfx_dt.min(0.25)
        } else {
            0.0
        };
        let camera_vel_uu_s = if let (Some(prev), Some(view)) = (self.last_ambient_cam_pos, self.view)
            && clamped_vfx_dt > 1e-4
        {
            let dx = view.eye[0] - prev[0];
            let dy = view.eye[1] - prev[1];
            let dz = view.eye[2] - prev[2];
            let jump_sq = dx * dx + dy * dy + dz * dz;
            if jump_sq.is_finite()
                && jump_sq <= WEATHER_CAM_TELEPORT_CLAMP_UU * WEATHER_CAM_TELEPORT_CLAMP_UU
            {
                [
                    (dx / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                    (dy / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                    (dz / clamped_vfx_dt).clamp(-4_000.0, 4_000.0),
                ]
            } else {
                [0.0; 3]
            }
        } else {
            [0.0; 3]
        };
        self.last_ambient_cam_pos = self.view.map(|v| v.eye);
        if let Some(ambient) = &mut self.ambient_vfx {
            let (vp_w, vp_h) = self
                .size
                .or(self.window)
                .unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE);
            ambient.set_screen_splat_viewport_aspect(vp_w as f32 / vp_h.max(1) as f32);
            // Propagate indoor/outdoor weather exposure so snowfall stops cleanly inside
            // Claptrap's Place and resumes outdoors (Wave G2-2 P0-D9 / Wave A2-1).
            ambient.update_weather_exposure(clamped_vfx_dt, snapshot.weather_exposure);
            // Propagate live `ads_blend` so `VfxRenderer`'s `CameraViewFilter` keeps blizzard snow
            // clear of the crosshair and ADS sights (`220/420 uu` clear cone; Wave 5B P5-14 / P5-19).
            ambient.set_ads_blend(self.active_ads_blend);
            if clamped_vfx_dt > 0.0 {
                ambient.step_with_camera_velocity(clamped_vfx_dt, camera_vel_uu_s);
            } else {
                ambient.set_camera_velocity(camera_vel_uu_s);
            }
        }
        if clamped_vfx_dt > 0.0 {
            self.vfx_state.step(clamped_vfx_dt);
            // Spawn periodic electric cyan/gold sparks at Claptrap's damaged eye socket while
            // `Snapshot::eye_sparks_active` is true (Wave G2-2 P0-B5).
            if self.eye_sparks_active {
                self.eye_sparks_accum += clamped_vfx_dt;
                if self.eye_sparks_accum >= 0.14 {
                    self.eye_sparks_accum = 0.0;
                    if let Some(ct) = snapshot
                        .story_actors
                        .iter()
                        .find(|a| a.visible && a.archetype == ow_assets::story_cast::StoryActorArchetype::Claptrap)
                    {
                        let eye_world = [
                            ct.feet_pos_uu[0],
                            ct.feet_pos_uu[1],
                            ct.feet_pos_uu[2] + 54.0,
                        ];
                        let dir = [
                            ow_core::num::cos_f64(f64::from(ct.yaw_rad)) as f32,
                            ow_core::num::sin_f64(f64::from(ct.yaw_rad)) as f32,
                            0.25,
                        ];
                        let _ = self.vfx_state.spawn_crit_spark(eye_world, dir, VfxElement::Shock);
                    }
                }
            } else {
                self.eye_sparks_accum = 0.0;
            }
        }
        let (w14_spatial_audio_cues, w14_draw_began) = if let Some(w14_frame) = self
            .action_bridge
            .as_ref()
            .and_then(super::super::world_impl_b::take_wave14_bridge_frame)
        {
            self.ingest_wave14_bridge_frame(w14_frame)
        } else if self.action_bridge.is_none() {
            let fallback_markers = draw_world::extract_fallback_world_mission_markers(snapshot);
            self.with_wave14_drawer_mut(|entry| {
                entry.world_mission_markers = fallback_markers;
            });
            (Vec::new(), false)
        } else {
            (Vec::new(), false)
        };
        if w14_draw_began
            && let Some(arms) = self.arms.as_mut()
        {
            arms.begin_draw_raise();
        }
        self.tick_wave14_drawer_state(clamped_vfx_dt, snapshot.boss_intro_card.as_ref());
        if let Some(w17_frame) = self
            .action_bridge
            .as_ref()
            .and_then(super::super::wave17_20_glue::take_wave17_bridge_frame)
        {
            self.ingest_wave17_bridge_frame(w17_frame);
        }
        // Wave 18B (#1407): animate rarity-differentiated loot beams, crown glints, and hover/spin.
        self.world_pickups
            .set_beam_fx_elapsed_s(self.vfx_sim_time.as_secs_f32());
        let audio_dt = match self.audio_sim_time.replace(snapshot.sim_time) {
            Some(prev) => {
                let raw = snapshot.sim_time.saturating_sub(prev).as_secs_f32();
                if raw.is_finite() && raw > 0.0 { raw.min(0.25) } else { 0.0 }
            }
            None => 0.0,
        };
        let mut sound_volume_shelter_target: Option<f32> = None;
        let mut spatial_dispatched_count = 0usize;
        let (w17_music_sig, w17_duck_hint) = self.with_wave17_drawer_ref(|e| {
            e.map_or((Default::default(), false), |st| {
                (st.music_signals, st.dialogue_duck_hint)
            })
        });
        let mut w17_audio_music_update: Option<(crate::audio::cues::MusicIntensityState, bool)> =
            None;
        if let Some(audio) = &mut self.audio {
            audio.tick_cue_cooldowns(audio_dt);
            audio.set_zone_music(snapshot.zone_music_track);
            // Propagate per-surface floor classification every frame so Snow / Ice / Metal / Wood
            // footsteps play their authentic Wwise switch (Wave G2-2 P1-D12).
            audio.set_footstep_surface(snapshot.footstep_surface);
            // Update bounded 3D `AkAmbientSound` spatial loop manager AND cooked `SoundVolumeManager`
            // (`WillowReplicatedAmbientSound` + `WwiseSoundVolume`) around the live listener, stopping
            // legacy `GlacialAmbience` whenever a non-empty cooked soundscape is active (Wave A2-1).
            let cooked_soundscape_active = self.soundscape_active
                || audio.sound_volume_manager().volume_count() > 0
                || audio.sound_volume_manager().replicated_sound_count() > 0;
            if cooked_soundscape_active {
                self.soundscape_active = true;
                if audio.stats().ambience_active {
                    let _ = audio.stop_ambience();
                }
            }
            if let Some(view) = self.view {
                let [fwd, right, _] = rotator_axes(view.rotation);
                let listener = crate::audio::SpatialAudioListener {
                    eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                    forward: fwd,
                    right,
                };
                audio.set_listener_pose(
                    [
                        listener.eye[0] as f32,
                        listener.eye[1] as f32,
                        listener.eye[2] as f32,
                    ],
                    [
                        listener.forward[0] as f32,
                        listener.forward[1] as f32,
                        listener.forward[2] as f32,
                    ],
                    [
                        listener.right[0] as f32,
                        listener.right[1] as f32,
                        listener.right[2] as f32,
                    ],
                );
                let _ = audio.update_spatial_ambient_loops(&listener, audio_dt);
                if cooked_soundscape_active {
                    let _ = audio.update_sound_volumes(&listener, snapshot.weather_exposure, audio_dt);
                    let svm = audio.sound_volume_manager();
                    sound_volume_shelter_target = Some(if svm.active_interior_zone().is_some() {
                        1.0
                    } else {
                        svm.interior_blend()
                    });
                }
            }
            let cooked_eye_rip_auth = snapshot.has_cooked_eye_rip_audio_authority;
            // Play 3D spatial world/container Wwise SFX first so generic `ChestOpen` cues can be
            // suppressed whenever a per-archetype container open event actually played (zero double audio).
            let mut played_container_open_sfx = false;
            for sfx in &snapshot.story_world_sfx_events {
                let is_container_open =
                    crate::interact::LootContainerMeshHint::is_container_open_wwise_event(
                        sfx.event_name,
                    );
                let is_eye_rip_cin = sfx
                    .event_name
                    .to_ascii_lowercase()
                    .contains("claptrap_eye_stolen");
                let eye_rip_cin_key = if cooked_eye_rip_auth && is_eye_rip_cin {
                    let key = sfx.event_name.to_ascii_lowercase();
                    if self.played_eye_rip_cinematic_events.contains(&key) {
                        continue;
                    }
                    Some(key)
                } else {
                    None
                };
                let play_2d_cinematic = !is_container_open
                    && (sfx.is_cinematic_2d()
                        || crate::audio::is_cinematic_2d_event_name(sfx.event_name)
                        || self.matinee_director_camera.is_some());
                let played = if play_2d_cinematic {
                    audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                } else if let Some(view) = self.view {
                    let [fwd, right, _] = rotator_axes(view.rotation);
                    let listener = crate::audio::SpatialAudioListener {
                        eye: [f64::from(view.eye[0]), f64::from(view.eye[1]), f64::from(view.eye[2])],
                        forward: fwd,
                        right,
                    };
                    let spatial_ok = audio.engine_mut().play_event_spatial(
                        sfx.event_name,
                        &[ow_assets::wwise::SWITCH_FIRST_PERSON],
                        &listener,
                        [
                            f64::from(sfx.position_uu[0]),
                            f64::from(sfx.position_uu[1]),
                            f64::from(sfx.position_uu[2]),
                        ],
                        sfx.gain,
                        sfx.max_distance_uu,
                    );
                    if spatial_ok {
                        true
                    } else if is_container_open {
                        // Single 2D fallback ONLY when 3D spatial playback returns `false`.
                        audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                    } else {
                        false
                    }
                } else {
                    audio.engine_mut().play_event(sfx.event_name, sfx.gain)
                };
                if played && let Some(key) = eye_rip_cin_key {
                    self.played_eye_rip_cinematic_events.insert(key);
                }
                if played && is_container_open {
                    played_container_open_sfx = true;
                } else if !played && !cooked_eye_rip_auth {
                    // Respect `has_cooked_eye_rip_audio_authority`: never layer synthetic
                    // `BullymongIceSmash`/`GrabTear`/`Sparks` over `CookedEyeRipMatinee`'s mix!
                    let _ = audio.trigger_eye_rip_token(sfx.event_name);
                }
            }
            let per_actor_surfaces = self
                .action_bridge
                .as_ref()
                .and_then(super::read_actor_footstep_surfaces);
            let default_surface = snapshot.footstep_surface;
            audio.sync_snapshot_with_options_and_surfaces(
                snapshot,
                audio_dt,
                played_container_open_sfx,
                |actor| {
                    per_actor_surfaces
                        .as_ref()
                        .and_then(|map| map.get(&actor.id).copied())
                        .unwrap_or(default_surface)
                },
            );
            let now_s = snapshot.sim_time.as_secs_f64();
            let listener_pos = self.view.map(|v| v.eye);
            let world_has_chest_open = snapshot.world_audio_cues.contains(&WorldAudioCue::ChestOpen);
            let hud_tracks_level_up = snapshot.hud.as_ref().and_then(|h| h.exp_level).is_some();
            let mut spatial_dispatched_cues: Vec<PlayAudioCue> = Vec::new();
            for sp in &w14_spatial_audio_cues {
                if audio.trigger_cue_3d_with_sound_volumes(sp.cue, sp.world_pos, sp.max_dist_uu) {
                    spatial_dispatched_count += 1;
                    spatial_dispatched_cues.push(sp.cue);
                }
            }
            for &cue in &snapshot.extra_audio_cues {
                if self.soundscape_active && cue == PlayAudioCue::GlacialAmbience {
                    continue;
                }
                if matches!(
                    cue,
                    PlayAudioCue::ChestOpen
                        | PlayAudioCue::LootCrateOpen
                        | PlayAudioCue::LootLockerOpen
                        | PlayAudioCue::LootIcePileBreak
                ) && played_container_open_sfx
                {
                    continue;
                }
                if cue == PlayAudioCue::ChestOpen && world_has_chest_open {
                    continue;
                }
                if cue == PlayAudioCue::LevelUp && hud_tracks_level_up {
                    continue;
                }
                if spatial_dispatched_cues.contains(&cue) {
                    continue;
                }
                if cue.is_npc_voice() {
                    let _ = audio.try_play_npc_voice(cue, now_s, listener_pos);
                } else if cue == PlayAudioCue::WeaponDryFire {
                    let family = snapshot
                        .loadout_hud
                        .as_ref()
                        .map(|h| h.weapon_family)
                        .or_else(|| self.weapons.as_ref().map(LoadoutVisuals::active_family))
                        .unwrap_or(WeaponFamily::Pistol);
                    let _ = audio.trigger_weapon_dry_fire(family);
                } else if PlayAudioCue::WAVE14_SYNTH_CUES.contains(&cue)
                    || PlayAudioCue::WAVE20_SYNTH_CUES.contains(&cue)
                    || PlayAudioCue::WAVE24_SYNTH_CUES.contains(&cue)
                {
                    let _ = audio.trigger_with_synth_fallback(cue);
                } else {
                    let _ = audio.trigger_cue(cue);
                }
            }
            if snapshot.world_audio_cues.iter().any(|c| {
                matches!(c, WorldAudioCue::VendorOpen | WorldAudioCue::VendorBuy)
            }) {
                let _ = audio.try_play_npc_voice(PlayAudioCue::NpcVoiceMarcus, now_s, listener_pos);
            }
            // Mark story VO ownership as soon as any story dialog is queued or active so
            // `resolve_live_echo_and_subtitle` uses `VoiceOverBus` as the sole authority.
            let story_vo_busy = !snapshot.story_dialog_requests.is_empty()
                || audio.engine().active_dialog().is_some()
                || audio.engine().has_pending_dialog_audio();
            if story_vo_busy {
                self.audio_saw_story_dialog = true;
            }
            // Sync live 3D listener pose before ticking/enqueuing story dialogue so in-person
            // (`!is_echo`) VO attenuates and pans via `compute_spatial_3d` while `is_echo` stays 2D.
            if let Some(view) = self.view {
                let [fwd, right, _] = rotator_axes(view.rotation);
                audio.engine_mut().set_listener(crate::audio::SpatialAudioListener {
                    eye: [
                        f64::from(view.eye[0]),
                        f64::from(view.eye[1]),
                        f64::from(view.eye[2]),
                    ],
                    forward: fwd,
                    right,
                });
            }
            // Drive Wwise ECHO / story VO dialog queue & VoiceOverBus cleanly without stalling
            // or injecting random NPC banter fallbacks (lane STORY-C3 / Phase 1A; UNVERIFIED).
            let _ = audio.engine_mut().tick_dialog(audio_dt);
            for req in &snapshot.story_dialog_requests {
                let _ = audio.engine_mut().enqueue_dialog(req.clone());
            }
            for matinee_ak in &bridged_matinee_ak_events {
                let trimmed = matinee_ak.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if crate::audio::is_vo_event_name(trimmed)
                    && audio
                        .engine()
                        .dialog_queue()
                        .is_event_active_queued_or_recent(Some(trimmed), None)
                {
                    continue;
                }
                let eye_rip_cin_key = if cooked_eye_rip_auth
                    && trimmed.to_ascii_lowercase().contains("claptrap_eye_stolen")
                {
                    let key = trimmed.to_ascii_lowercase();
                    if self.played_eye_rip_cinematic_events.contains(&key) {
                        continue;
                    }
                    Some(key)
                } else {
                    None
                };
                if audio.engine_mut().play_event(trimmed, 0.92)
                    && let Some(key) = eye_rip_cin_key
                {
                    self.played_eye_rip_cinematic_events.insert(key);
                }
            }
            // Wave 20 (#1420): always advance dynamic music state machine when any signal is
            // active OR while decaying out of Combat / BossFight / VictoryStinger / AmbientTension
            // so post-combat cooldown & victory stinger timers always decay cleanly back to
            // `Explore` (`UNVERIFIED`).
            if audio.music_intensity_state() != crate::audio::cues::MusicIntensityState::Explore
                || w17_music_sig.boss_active
                || w17_music_sig.boss_defeated
                || w17_music_sig.combat_active
                || w17_music_sig.tension_active
            {
                let _ = audio
                    .music_intensity_machine_mut()
                    .update(w17_music_sig, audio_dt);
            }
            let live_music_state = audio.music_intensity_state();
            let dialogue_active = audio.engine().active_dialog().is_some()
                || audio.engine().has_pending_dialog_audio()
                || w17_duck_hint;
            w17_audio_music_update = Some((live_music_state, dialogue_active));
            self.report.borrow_mut().audio = Some(audio.stats());
        }
        if let Some((live_music_state, dialogue_active)) = w17_audio_music_update {
            self.with_wave17_drawer_mut(|entry| {
                entry.last_music_state = live_music_state;
                entry.last_dialogue_duck_gain = entry.dialogue_duck.step(dialogue_active, audio_dt);
            });
        } else {
            // Headless / no-audio-device fallback: step persistent `DynamicMusicStateMachine` &
            // `DialogueDuckEnvelope` across frames so Combat/BossFight/VictoryStinger cooldowns
            // decay cleanly back to `Explore` (`#1420`).
            let step_dt = if audio_dt.is_finite() && audio_dt > 0.0 {
                audio_dt
            } else {
                1.0 / 60.0
            };
            self.with_wave17_drawer_mut(|entry| {
                let _ = entry
                    .headless_music_machine
                    .update(entry.music_signals, step_dt);
                entry.last_music_state = entry.headless_music_machine.state();
                entry.last_dialogue_duck_gain = entry
                    .dialogue_duck
                    .step(entry.dialogue_duck_hint, step_dt);
            });
        }
        if spatial_dispatched_count > 0 {
            self.with_wave14_drawer_mut(|entry| {
                entry.total_spatial_cues_dispatched = entry
                    .total_spatial_cues_dispatched
                    .saturating_add(spatial_dispatched_count);
            });
        }
        // Wire indoor shelter weather attenuation (`AmbientVfxState::update_shelter`) from indoor
        // `WwiseSoundVolume` state (`interior_blend` / `active_interior_zone`), falling back to
        // `1.0 - snapshot.weather_exposure` when no soundscape is active (Wave 15 #2 / 15C; UNVERIFIED).
        if let Some(ambient) = self.ambient_vfx.as_mut() {
            let shelter_target = sound_volume_shelter_target
                .unwrap_or_else(|| (1.0 - snapshot.weather_exposure).clamp(0.0, 1.0));
            ambient.update_shelter(clamped_vfx_dt, shelter_target);
            let synced_shelter = ambient.shelter_01();
            self.with_wave14_drawer_mut(|entry| {
                entry.last_synced_shelter_01 = synced_shelter;
            });
        }
        // Synchronize screen-space Angel / Lilith `Part_VoG_Echo` hologram state from live Wwise
        // dialog / ECHO caller / subtitle and drive dynamic flipbook animation via real-time
        // `VoiceOverBus` RMS (Wave 5 P5-01 / Wave G2-2 P1-A6).
        {
            let paused_or_menu =
                snapshot.pause_menu.is_some() || snapshot.front_end_menu.is_some();
            let boss_card_active = snapshot.boss_intro_card.is_some();
            let (live_echo, live_sub, _) = if boss_card_active || snapshot.front_end_menu.is_some()
            {
                (None, None, None)
            } else {
                resolve_live_echo_and_subtitle(
                    self.audio.is_some(),
                    self.audio_saw_story_dialog,
                    self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                    self.audio.as_ref().is_some_and(|a| {
                        a.engine().has_pending_dialog_audio()
                            || a.engine().dialog_queue().pending_count() > 0
                    }),
                    snapshot.echo_caller.as_ref(),
                    snapshot
                        .dialog_subtitle
                        .as_ref()
                        .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                )
            };
            let vog_speaker = live_echo
                .as_ref()
                .filter(|e| e.active)
                .map(|e| e.caller_name.as_str())
                .or_else(|| live_sub.as_ref().map(|(sp, _)| sp.as_str()));
            let active_dialog = self.audio.as_ref().and_then(|a| a.engine().active_dialog());
            match vog_speaker.and_then(crate::angel_vog::VogCaller::from_speaker_name) {
                Some(caller) => {
                    let live_vog_movie = crate::angel_vog::select_live_vog_movie_stem(
                        caller,
                        active_dialog.map(|line| line.speaker.as_str()),
                        active_dialog.and_then(|line| line.event_name.as_deref()),
                        snapshot.echo_vog_movie.as_deref(),
                    );
                    let movie_changed = live_vog_movie.is_some()
                        && self.angel_vog_state.requested_movie() != live_vog_movie.as_deref();
                    if self.angel_vog_state.active_caller() != Some(caller)
                        || !self.angel_vog_state.desired_visible()
                        || movie_changed
                    {
                        if let Some(movie_stem) = live_vog_movie {
                            self.angel_vog_state
                                .begin_call_with_movie(caller, None, movie_stem);
                        } else {
                            self.angel_vog_state.begin_call(caller, None);
                        }
                    }
                }
                None => {
                    if self.angel_vog_state.desired_visible() {
                        self.angel_vog_state.end_call();
                    }
                }
            }
            if !paused_or_menu {
                let vo_rms = self
                    .audio
                    .as_ref()
                    .map_or(0.0, PlayAudioBridge::voice_over_rms);
                self.angel_vog_state
                    .advance_with_voice_rms(clamped_vfx_dt, vo_rms);
            }
        }
        let phaselock_hand_world = self.view.map(|view| {
            let [fwd, right, up] = rotator_axes(view.rotation);
            [
                view.eye[0] + (fwd[0] * 28.0 - right[0] * 10.0 - up[0] * 8.0) as f32,
                view.eye[1] + (fwd[1] * 28.0 - right[1] * 10.0 - up[1] * 8.0) as f32,
                view.eye[2] + (fwd[2] * 28.0 - right[2] * 10.0 - up[2] * 8.0) as f32,
            ]
        });
        if let Some(orb) = snapshot.phaselock_orb {
            if self.vfx_state.phaselock_timeline_eval().is_some() {
                let _ = self
                    .vfx_state
                    .update_phaselock_timeline_target(orb.position, phaselock_hand_world);
            } else {
                self.vfx_state.set_phaselock_orb(Some(orb));
            }
            self.last_phaselock_orb_remaining = orb.remaining;
        } else {
            if self.last_phaselock_orb_remaining > 0.35
                && self.vfx_state.phaselock_timeline_eval().is_some()
            {
                let next_target = snapshot.enemy_health_bars.first().map(|bar| {
                    [
                        bar.world_head_pos[0],
                        bar.world_head_pos[1],
                        bar.world_head_pos[2] - 72.0,
                    ]
                });
                let _ = self
                    .vfx_state
                    .interrupt_phaselock_timeline_for_kill(next_target);
            } else if self.vfx_state.phaselock_timeline_eval().is_none() {
                self.vfx_state.set_phaselock_orb(None);
            }
            self.last_phaselock_orb_remaining = 0.0;
        }
        // Filter out ground/container pickup beams already drawn by `WorldPickupMeshLayer`'s lifted
        // cooked `Part_ItemLocatorStick` `LootBeamFxRenderer` so opened crate weapons never
        // double-draw a duplicate legacy spire through the weapon receiver (Wave 5A P5-08 / P5-19).
        let mut unmatched_legacy_beams =
            filter_unmatched_legacy_loot_beams(&snapshot.loot_beams, &snapshot.loot_pickups_3d);
        // Ensure the dropped 3D `ClaptrapEye` quest pickup always shows a cyan mission loot beam!
        if let Some((eye_pos, _)) = snapshot.claptrap_eye_pickup_pose {
            let already_has_beam = unmatched_legacy_beams.iter().any(|b| {
                let dx = b.position[0] - eye_pos[0];
                let dy = b.position[1] - eye_pos[1];
                let dz = b.position[2] - eye_pos[2];
                dx * dx + dy * dy + dz * dz < 48.0 * 48.0
            });
            if !already_has_beam {
                unmatched_legacy_beams.push(crate::loot::LootBeamVisual {
                    position: eye_pos,
                    color_rgb: [0.20, 0.88, 1.0],
                    height: 180.0,
                    radius: 4.0,
                    rarity_label: "Mission".to_string(),
                });
            }
        }
        self.vfx_state.set_loot_beams(&unmatched_legacy_beams);
        let active_muzzle = self.view.map(|view| {
            self.weapons.as_ref().map_or_else(
                || {
                    let [fwd, right, up] = rotator_axes(view.rotation);
                    [
                        view.eye[0] + (fwd[0] * 48.0 + right[0] * 11.0 - up[0] * 10.0) as f32,
                        view.eye[1] + (fwd[1] * 48.0 + right[1] * 11.0 - up[1] * 10.0) as f32,
                        view.eye[2] + (fwd[2] * 48.0 + right[2] * 11.0 - up[2] * 10.0) as f32,
                    ]
                },
                |w| w.active_muzzle_world(&view),
            )
        });
        // Wave 9C (#1340): alternating L/R snow footprints on live Snow footsteps + weapon
        // shell casing ejection & sustained-burst barrel heat smoke (`UNVERIFIED` host pacing).
        let _ = self.step_live_player_snow_footprints(snapshot, clamped_vfx_dt);
        let _ = self.step_live_weapon_casing_and_heat_vfx(snapshot, active_muzzle, clamped_vfx_dt);
        if clamped_vfx_dt > 0.0 {
            self.transient_lights.step(clamped_vfx_dt);
        }
        if let Some((pos, rgb)) = snapshot.muzzle_light_flash {
            let _ = self.transient_lights.spawn_muzzle_flash(pos, rgb, 320.0, 0.075);
        } else if snapshot.shot.is_some_and(|s| s.this_frame)
            && let Some(muzzle) = active_muzzle
        {
            let rgb = vfx_element_light_rgb(snapshot.vfx_element_hint.unwrap_or(VfxElement::Kinetic));
            let _ = self.transient_lights.spawn_muzzle_flash(muzzle, rgb, 320.0, 0.075);
        }
        for &(center, elem, radius) in &snapshot.elemental_bursts {
            if !radius.is_finite() || radius <= 0.0 {
                continue;
            }
            let _ = self.transient_lights.spawn_elemental_burst(
                center,
                vfx_element_light_rgb(elem),
                radius.max(260.0),
                5.0,
                0.35,
            );
        }
        self.transient_lights
            .set_phaselock_orb_light(snapshot.phaselock_orb.map(|o| o.position));
        if !snapshot.shot_vfx.is_empty()
            && let Some(muzzle) = active_muzzle
        {
            let vfx_elem = snapshot.vfx_element_hint.unwrap_or(VfxElement::Kinetic);
            for ev in &snapshot.shot_vfx {
                if ev.primary_pellet {
                    let shot_dir = [
                        ev.end_point[0] - muzzle[0],
                        ev.end_point[1] - muzzle[1],
                        ev.end_point[2] - muzzle[2],
                    ];
                    let _ = super::wave21_25_drawer_glue::with_wave21_25_drawer_mut(
                        &self.report,
                        |w21| {
                            w21.dispatch_elemental_muzzle_flash(
                                &mut self.vfx_state,
                                muzzle,
                                shot_dir,
                                vfx_elem,
                            )
                        },
                    );
                }
                if let Some(normal) = ev.hit_normal {
                    let (surface, _) = classify_impact_surface_and_decal(
                        None,
                        snapshot.footstep_surface,
                        &self.map_name,
                    );
                    let _ = super::wave21_25_drawer_glue::with_wave21_25_drawer_mut(
                        &self.report,
                        |w21| {
                            w21.dispatch_surface_bullet_impact(
                                &mut self.vfx_state,
                                ev.end_point,
                                normal,
                                surface,
                            )
                        },
                    );
                }
                if !self.vfx_state.spawn_elemental_shot_fx(
                    muzzle,
                    ev.end_point,
                    vfx_elem,
                    ev.primary_pellet,
                ) {
                    if ev.primary_pellet {
                        let flash_scale = match ev.weapon_family {
                            WeaponFamily::Shotgun | WeaponFamily::Launcher => 14.0,
                            WeaponFamily::AssaultRifle | WeaponFamily::SniperRifle => 11.0,
                            WeaponFamily::Pistol | WeaponFamily::Smg => 9.0,
                        };
                        self.vfx_state.spawn_muzzle_flash(muzzle, flash_scale);
                    }
                    self.vfx_state.spawn_tracer_default(muzzle, ev.end_point);
                    if let Some(normal) = ev.hit_normal {
                        let (surface, decal_kind) = classify_impact_surface_and_decal(
                            None,
                            snapshot.footstep_surface,
                            &self.map_name,
                        );
                        if vfx_elem != VfxElement::Kinetic {
                            let _ = self
                                .vfx_state
                                .spawn_elemental_impact(ev.end_point, normal, vfx_elem);
                        }
                        let _ = self
                            .vfx_state
                            .spawn_surface_impact(ev.end_point, normal, surface, None);
                        let _ = self
                            .vfx_state
                            .spawn_impact_decal(ev.end_point, normal, 8.5, decal_kind);
                    }
                } else if let Some(normal) = ev.hit_normal
                    && vfx_elem != VfxElement::Kinetic
                {
                    let _ = self
                        .vfx_state
                        .spawn_elemental_impact(ev.end_point, normal, vfx_elem);
                }
            }
        }
        let mut hammerlock_eye_fix_in_frame = false;
        let mut boom_cannon_fire_in_frame = false;
        for sfx in &snapshot.story_world_sfx_events {
            if sfx
                .event_name
                .eq_ignore_ascii_case(crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX)
            {
                hammerlock_eye_fix_in_frame = true;
                self.hammerlock_eye_fix_dispatched = true;
                if !self
                    .last_dispatched_boss_sfx_events
                    .contains(&crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX)
                {
                    self.last_dispatched_boss_sfx_events
                        .push(crate::audio::cues::HAMMERLOCK_EYE_FIX_SFX);
                }
                if sfx.position_uu.iter().all(|c| c.is_finite()) {
                    let _ = self.vfx_state.spawn_crit_spark(
                        sfx.position_uu,
                        [0.0, 0.0, 1.0],
                        VfxElement::Shock,
                    );
                }
            } else if sfx
                .event_name
                .eq_ignore_ascii_case(crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX)
            {
                boom_cannon_fire_in_frame = true;
                if !self
                    .last_dispatched_boss_sfx_events
                    .contains(&crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX)
                {
                    self.last_dispatched_boss_sfx_events
                        .push(crate::audio::cues::BOOM_BEWM_CANNON_FIRE_SFX);
                }
                if sfx.position_uu.iter().all(|c| c.is_finite()) {
                    let _ = self.vfx_state.spawn_muzzle_flash(sfx.position_uu, 28.0);
                    let _ = self.vfx_state.spawn_rocket_smoke_puff(
                        sfx.position_uu,
                        [0.0, 0.0, 1.0],
                        [0.24, 0.20, 0.16],
                    );
                }
            }
        }
        if prev_eye_sparks_active
            && !snapshot.eye_sparks_active
            && !self.hammerlock_eye_fix_dispatched
            && !hammerlock_eye_fix_in_frame
            && let Some(hl) = snapshot.story_actors.iter().find(|a| {
                a.visible
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::SirHammerlock
            })
        {
            let repair_pos = snapshot
                .story_actors
                .iter()
                .find(|a| {
                    a.visible && a.archetype == ow_assets::story_cast::StoryActorArchetype::Claptrap
                })
                .map_or(
                    [hl.feet_pos_uu[0], hl.feet_pos_uu[1], hl.feet_pos_uu[2] + 64.0],
                    |ct| [ct.feet_pos_uu[0], ct.feet_pos_uu[1], ct.feet_pos_uu[2] + 54.0],
                );
            let _ = self.dispatch_hammerlock_eye_fix(repair_pos);
        }
        let active_flynt_pose = snapshot
            .story_actors
            .iter()
            .find(|a| {
                a.visible
                    && a.archetype == ow_assets::story_cast::StoryActorArchetype::BossCaptainFlynt
                    && a.feet_pos_uu.iter().all(|c| c.is_finite())
                    && a.yaw_rad.is_finite()
            })
            .map(|a| {
                let fwd = [
                    ow_core::num::cos_f64(f64::from(a.yaw_rad)) as f32,
                    ow_core::num::sin_f64(f64::from(a.yaw_rad)) as f32,
                    0.0,
                ];
                (a.feet_pos_uu, fwd, a.anim_role)
            });
        let mut flynt_fire_wave_dispatched_this_frame = false;
        for &(center, elem, radius) in &snapshot.elemental_bursts {
            let near_flynt = elem == VfxElement::Fire
                && active_flynt_pose.is_some_and(|(flynt_pos, _, _)| {
                    let dx = f64::from(center[0]) - f64::from(flynt_pos[0]);
                    let dy = f64::from(center[1]) - f64::from(flynt_pos[1]);
                    let dz = f64::from(center[2]) - f64::from(flynt_pos[2]);
                    let d2 = dx * dx + dy * dy + dz * dz;
                    d2.is_finite() && d2 <= 900.0 * 900.0
                });
            if near_flynt && let Some((_, flynt_fwd, _)) = active_flynt_pose {
                let _ = self.dispatch_flynt_fire_wave_burst(
                    center,
                    flynt_fwd,
                    if radius.is_finite() && radius > 0.0 {
                        radius
                    } else {
                        240.0
                    },
                );
                flynt_fire_wave_dispatched_this_frame = true;
            } else {
                let _ = self.vfx_state.spawn_elemental_burst(center, elem, radius);
                let scorch_r = if radius.is_finite() && radius > 0.0 {
                    (radius * 0.14).clamp(18.0, 64.0)
                } else {
                    28.0
                };
                let _ = self.vfx_state.spawn_impact_decal(
                    center,
                    [0.0, 0.0, 1.0],
                    scorch_r,
                    crate::vfx::ImpactDecalKind::ScorchRing,
                );
            }
        }
        self.flynt_fire_wave_cooldown_sec =
            (self.flynt_fire_wave_cooldown_sec - clamped_vfx_dt).max(0.0);
        if !flynt_fire_wave_dispatched_this_frame
            && self.flynt_fire_wave_cooldown_sec <= 0.0
            && let Some((flynt_pos, flynt_fwd, role)) = active_flynt_pose
            && role == StoryAnimRole::Attack
        {
            let origin_uu = [flynt_pos[0], flynt_pos[1], flynt_pos[2] + 72.0];
            if self.dispatch_flynt_fire_wave_burst(origin_uu, flynt_fwd, 240.0) {
                self.flynt_fire_wave_cooldown_sec = 0.85;
            }
        }
        let pl_modifiers = phaselock_modifiers_from_ui(self.ui.as_ref());
        for maya_ev in &snapshot.maya_vfx_events {
            match maya_ev {
                crate::sim::MayaVfxEvent::PhaselockCast { center, radius_uu } => {
                    let hand = phaselock_hand_world.unwrap_or([
                        center[0],
                        center[1],
                        center[2] - 24.0,
                    ]);
                    let started = self.vfx_state.begin_phaselock_timeline(
                        hand,
                        *center,
                        *radius_uu,
                        pl_modifiers,
                    );
                    if !started {
                        let _ = self.vfx_state.spawn_phaselock_cast_fx(*center, *radius_uu);
                    }
                }
                crate::sim::MayaVfxEvent::PhaselockMiss { position, forward } => {
                    let _ = self.vfx_state.spawn_phaselock_miss_fizzle(*position, *forward);
                }
                crate::sim::MayaVfxEvent::ConvergePull {
                    center,
                    pull_radius_uu,
                    pulled_positions,
                } => {
                    let _ = self
                        .vfx_state
                        .spawn_converge_pull(*center, *pull_radius_uu, pulled_positions);
                }
                crate::sim::MayaVfxEvent::HeliosFlare { center, radius_uu } => {
                    let _ = self.vfx_state.spawn_helios_flare(*center, *radius_uu);
                }
                crate::sim::MayaVfxEvent::CloudKill {
                    center,
                    radius_uu,
                    duration_sec,
                } => {
                    let _ = self
                        .vfx_state
                        .spawn_cloud_kill(*center, *radius_uu, *duration_sec);
                }
                crate::sim::MayaVfxEvent::RuinBurst { center, radius_uu } => {
                    let _ = self.vfx_state.spawn_ruin_burst(*center, *radius_uu);
                }
                crate::sim::MayaVfxEvent::SweetReleaseOrbs {
                    origin,
                    target,
                    orb_count,
                } => {
                    if self.vfx_state.phaselock_timeline_eval().is_some() {
                        let next_target = snapshot.enemy_health_bars.first().map(|bar| {
                            [
                                bar.world_head_pos[0],
                                bar.world_head_pos[1],
                                bar.world_head_pos[2] - 72.0,
                            ]
                        });
                        let _ = self
                            .vfx_state
                            .interrupt_phaselock_timeline_for_kill(next_target);
                    }
                    let _ = self
                        .vfx_state
                        .spawn_sweet_release_orbs(*origin, *target, *orb_count);
                }
            }
        }
        for &(pos, elem, _is_child) in &snapshot.active_grenades {
            let _ = self.vfx_state.spawn_status_tick_fx(pos, elem);
        }
        if let Some((archetype, ref actor)) = snapshot.deployed_actor {
            render_deployed_actor_proxy(&mut self.vfx_state, archetype, actor);
        }
        for proxy in &snapshot.vehicle_proxies {
            render_vehicle_proxy(&mut self.vfx_state, proxy);
        }
        if !snapshot.enemy_health_bars.is_empty() {
            self.status_vfx_accum += clamped_vfx_dt;
            if self.status_vfx_accum >= 0.25 {
                self.status_vfx_accum = 0.0;
                for bar in &snapshot.enemy_health_bars {
                    let center = [
                        bar.world_head_pos[0],
                        bar.world_head_pos[1],
                        bar.world_head_pos[2] - 78.0,
                    ];
                    if bar.burning {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Fire);
                    }
                    if bar.electrocuted {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Shock);
                    }
                    if bar.corroding {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Corrosive);
                    }
                    if bar.slagged {
                        let _ = self.vfx_state.spawn_status_tick_fx(center, VfxElement::Slag);
                    }
                }
            }
        } else {
            self.status_vfx_accum = 0.0;
        }
        if let Some(pvf) = self.action_bridge.as_ref().and_then(ActionBridge::take_projectile_visuals) {
            self.pending_thrown_rocks = pvf.thrown_rocks.clone();
            let (surface, decal_kind) = classify_impact_surface_and_decal(
                None,
                snapshot.footstep_surface,
                &self.map_name,
            );
            render_projectile_visual_frame_with_muzzle_and_surface(
                &mut self.vfx_state,
                &pvf,
                active_muzzle,
                surface,
                decal_kind,
            );
        } else {
            self.pending_thrown_rocks.clear();
        }
        let mut had_bridged_loot_open = false;
        if let Some(w5_vfx) = self.action_bridge.as_ref().and_then(take_wave5_vfx_queues) {
            had_bridged_loot_open = !w5_vfx.loot_opens.is_empty();
            for (pos, normal, elem) in w5_vfx.shield_hits {
                let _ = self
                    .vfx_state
                    .spawn_shield_hit_ripple(pos, normal, damage_element_to_vfx(elem));
            }
            for (center, radius, elem) in w5_vfx.shield_breaks {
                let _ = self.vfx_state.spawn_shield_break_burst(
                    center,
                    radius,
                    elem.map(damage_element_to_vfx),
                );
            }
            for (pos, normal, elem) in w5_vfx.crit_sparks {
                let _ = self
                    .vfx_state
                    .spawn_crit_spark(pos, normal, damage_element_to_vfx(elem));
            }
            for (pos, rarity_rgb) in w5_vfx.loot_opens {
                let _ = self.vfx_state.spawn_loot_open_fx(pos, rarity_rgb);
            }
            for next_target in w5_vfx.phaselock_kills {
                let _ = self
                    .vfx_state
                    .interrupt_phaselock_timeline_for_kill(next_target);
            }
        }
        if let Some(w13_frame) = self
            .action_bridge
            .as_ref()
            .and_then(super::super::world_impl_b::take_wave13_bridge_frame)
        {
            self.ingest_wave13_bridge_frame(w13_frame);
        }
        self.tick_wave13_drawer_vfx(clamped_vfx_dt, snapshot.hitmarker.is_none());
        // Sync manufacturer-calibrated `FiringGlowImpulse::for_manufacturer` on weapon switch / shot / tick
        // (`UNVERIFIED` host gun-feel presentation).
        if snapshot.active_weapon_manufacturer != self.last_glow_manufacturer {
            self.last_glow_manufacturer = snapshot.active_weapon_manufacturer.clone();
            let base_glow = self
                .weapons
                .as_ref()
                .map_or(1.0, |w| w.glow_impulse().base_glow_scale);
            let next_glow = crate::viewmodel::FiringGlowImpulse::for_manufacturer(
                snapshot.active_weapon_manufacturer.as_deref(),
                base_glow,
            );
            self.firing_glow_impulse = next_glow;
            if let Some(weapons) = self.weapons.as_mut() {
                *weapons.glow_impulse_mut() = next_glow;
            }
        }
        if snapshot.shot.is_some_and(|s| s.this_frame) {
            self.firing_glow_impulse.on_shot();
            if let Some(weapons) = self.weapons.as_mut() {
                weapons.on_weapon_fired();
            }
        }
        if clamped_vfx_dt > 0.0 {
            let _ = self.firing_glow_impulse.tick(clamped_vfx_dt);
            if let Some(weapons) = self.weapons.as_mut() {
                let _ = weapons.tick_glow_impulse(clamped_vfx_dt);
            }
        }
        // Drain Wave 2 live bridge state (Big Bertha cannon shells, Bewm MIRV grenade warnings,
        // rich VehicleHudState, ActionSkillHudCue, MissionTurnInBanner, VendorAmmoRefillCue,
        // unspent skill points badge, and clean map-audio switches; **UNVERIFIED**).
        if let Some(w2) = self.action_bridge.as_ref().and_then(take_wave2_bridge_state) {
            self.pending_cannon_shells = w2.cannon_shells;
            self.pending_grenade_warnings = w2.grenade_warnings;
            self.bridged_vehicle_hud = w2.vehicle_hud;
            self.last_action_skill_hud_cue = w2.action_skill_cue;
            self.last_mission_turn_in_banner = w2.mission_turn_in_banner;
            self.last_vendor_ammo_refill_cue = w2.vendor_ammo_refill_cue;
            self.last_unspent_points_badge = w2.unspent_points_badge;
            if let Some(next_map) = w2.switch_map_audio {
                let _ = self.switch_map_audio(&next_map);
            } else if w2.stop_map_audio {
                self.active_cannon_shells.clear();
                self.seen_cannon_shell_ids.clear();
                self.stop_map_audio();
            } else {
                // Wire live Big Bertha cannon launches (`BOOM_BEWM_CANNON_FIRE_SFX`) & cannonball
                // detonations (`spawn_boom_bewm_cannonball_burst`; `w4-sound-foley` / `w5-arms-vfx`,
                // Wave 6 live wire-up; **UNVERIFIED**).
                let shells_snapshot = self.pending_cannon_shells.clone();
                let mut next_active = BTreeMap::new();
                for shell in &shells_snapshot {
                    let pos_f32 = [shell.pos[0] as f32, shell.pos[1] as f32, shell.pos[2] as f32];
                    if !pos_f32.iter().all(|c| c.is_finite()) {
                        continue;
                    }
                    let blast_r = if shell.blast_radius_uu.is_finite() && shell.blast_radius_uu > 0.0 {
                        shell.blast_radius_uu
                    } else {
                        crate::projectiles::BIG_BERTHA_BLAST_RADIUS_UU as f32
                    };
                    if !self.seen_cannon_shell_ids.contains(&shell.id) {
                        if self.seen_cannon_shell_ids.len() >= MAX_SEEN_CANNON_SHELL_IDS
                            && let Some(&oldest) = self.seen_cannon_shell_ids.iter().next()
                        {
                            self.seen_cannon_shell_ids.remove(&oldest);
                        }
                        self.seen_cannon_shell_ids.insert(shell.id);
                        if !boom_cannon_fire_in_frame {
                            let launch_pos = [
                                shell.prev_pos[0] as f32,
                                shell.prev_pos[1] as f32,
                                shell.prev_pos[2] as f32,
                            ];
                            let origin = if launch_pos.iter().all(|c| c.is_finite()) {
                                launch_pos
                            } else {
                                pos_f32
                            };
                            let _ = self.dispatch_boom_bewm_cannon_fire(origin);
                        }
                    }
                    let vel_f32 = [shell.vel[0] as f32, shell.vel[1] as f32, shell.vel[2] as f32];
                    if vel_f32.iter().all(|c| c.is_finite()) {
                        let _ = self.vfx_state.spawn_rocket_smoke_puff(
                            pos_f32,
                            vel_f32,
                            [0.24, 0.20, 0.16],
                        );
                    }
                    next_active.insert(shell.id, (pos_f32, blast_r));
                }
                let prev_active = std::mem::replace(&mut self.active_cannon_shells, next_active);
                for (old_id, (last_pos, blast_r)) in prev_active {
                    if !self.active_cannon_shells.contains_key(&old_id) {
                        let _ = self.dispatch_boom_bewm_cannonball_burst(
                            last_pos,
                            [0.0, 0.0, 1.0],
                            blast_r,
                        );
                    }
                }
            }
        } else {
            self.pending_cannon_shells.clear();
            self.pending_grenade_warnings.clear();
            self.bridged_vehicle_hud = None;
            let class_icon = snapshot
                .hud_skill_class
                .as_ref()
                .map_or(crate::hud_movie::HudVaultHunterIcon::Siren, |o| o.class_icon);
            let level = snapshot
                .hud
                .as_ref()
                .and_then(|h| h.exp_level)
                .filter(|&l| l > 0)
                .map_or(1, |l| l as u32);
            let active_rem = snapshot
                .hud_skill_class
                .as_ref()
                .and_then(|o| o.action_skill_active_frac);
            let cd_rem = snapshot
                .hud
                .as_ref()
                .and_then(|h| h.phaselock.as_ref())
                .map_or(0.0, |p| match (p.cooldown_remaining, p.cooldown_max) {
                    (Some(rem), Some(max)) if rem.is_finite() && max.is_finite() && max > 0.0 => {
                        (rem / max).clamp(0.0, 1.0)
                    }
                    _ => 0.0,
                });
            self.last_action_skill_hud_cue = Some(crate::hud_movie::action_skill_hud_cue(
                class_icon,
                level,
                cd_rem,
                active_rem,
            ));
        }
        if self.last_unspent_points_badge.is_none()
            && let Some(ui) = self.ui.as_ref()
        {
            let pts = ui.skill_tree().available_points();
            self.last_unspent_points_badge = crate::skills_movie::format_unspent_points_badge(pts);
        }
        for u in &snapshot.loot_container_updates {
            if u.lid_open_fraction > 0.01 && self.opened_container_vfx_ids.insert(u.id) && !had_bridged_loot_open {
                let rarity_rgb = match u.kind {
                    crate::interact::LootContainerKind::GoldenChest => {
                        crate::loot::LOOT_BEAM_COLOR_VERY_RARE
                    }
                    crate::interact::LootContainerKind::RedWeaponChest => {
                        crate::loot::LOOT_BEAM_COLOR_RARE
                    }
                    crate::interact::LootContainerKind::WhiteWeaponChest => {
                        crate::loot::LOOT_BEAM_COLOR_UNCOMMON
                    }
                    crate::interact::LootContainerKind::AmmoCrate => {
                        crate::loot::LOOT_BEAM_COLOR_AMMO
                    }
                    crate::interact::LootContainerKind::MoneyBox => {
                        crate::loot::LOOT_BEAM_COLOR_CASH
                    }
                    crate::interact::LootContainerKind::Locker
                    | crate::interact::LootContainerKind::CardboardBox
                    | crate::interact::LootContainerKind::TrashPile => {
                        crate::loot::LOOT_BEAM_COLOR_COMMON
                    }
                };
                let _ = self
                    .vfx_state
                    .spawn_loot_open_fx([u.pos[0], u.pos[1], u.pos[2] + 14.0], rarity_rgb);
            }
        }
        self.loadout_hud = snapshot.loadout_hud.clone();
        if let Some(snaps) = &snapshot.pawn_snapshots {
            if self.pawns.is_none()
                && snaps.iter().any(|s| s.role == PawnRole::LootMarker)
                && self.format.is_none()
            {
                self.pawns = Some(PawnLayer::new(Vec::new()));
            }
            if let Some(pawns) = &mut self.pawns {
                pawns.snapshot(snapshot.sim_time);
                let spawner = &mut self.pawn_spawner;
                let sync_report = pawns.sync_snapshots(snaps, |snap, placement| {
                    if snap.role == PawnRole::LootMarker {
                        return loot_marker_pawn(&snap.actor.path, placement);
                    }
                    if let Some(cb) = spawner.as_mut() {
                        cb(snap, placement)
                    } else {
                        Err("no dynamic pawn spawner or --world-pawns folder configured".into())
                    }
                });
                self.report.borrow_mut().pawn_sync = Some(sync_report);
            }
        } else if let Some(pawns) = &mut self.pawns {
            pawns.snapshot(snapshot.sim_time);
            if let Some(actors) = &snapshot.pawns {
                pawns.place_world(actors);
            }
        }
        for u in &snapshot.door_updates {
            if let Some(slot) = self.pending_door_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_door_updates.push(*u);
            }
        }
        for u in &snapshot.loot_transform_updates {
            if let Some(slot) = self.pending_loot_updates.iter_mut().find(|prev| prev.key == u.key) {
                *slot = *u;
            } else {
                self.pending_loot_updates.push(*u);
            }
        }
        if snapshot.loadout_revision != self.last_loadout_revision {
            self.last_loadout_revision = snapshot.loadout_revision;
            if let Some(slots) = &snapshot.loadout_slots_sync {
                self.pending_loadout_sync = Some(slots.clone());
                self.prewarm_loadout_slots = slots.clone();
            }
        }
        self.vendor_ui = snapshot.vendor_ui.clone();
        self.inventory_ui = snapshot.inventory_ui.clone();
        self.interact_prompt = snapshot.interact_prompt.clone();
        self.mission_tracker = snapshot.mission_tracker.clone();
        self.down_phase = snapshot.down_phase;
        self.ffyl_remaining_ratio = snapshot.ffyl_remaining_ratio;
        self.second_wind_active = snapshot.second_wind_active;
        self.status_toast = snapshot.status_toast.clone().or_else(|| {
            snapshot
                .driving_vehicle_hud
                .as_ref()
                .map(format_driving_vehicle_hud)
        });
        self.biome_atmosphere = snapshot.biome_atmosphere;
        self.driving_vehicle_hud = snapshot.driving_vehicle_hud.clone();
        self.injured_tip = snapshot.injured_tip.clone();
        self.down_post_process = snapshot.down_post_process;
        if snapshot.fast_travel_warp_alpha.is_finite() && snapshot.fast_travel_warp_alpha > 0.0 {
            self.down_post_process.new_u_tunnel_alpha = self
                .down_post_process
                .new_u_tunnel_alpha
                .max(snapshot.fast_travel_warp_alpha.clamp(0.0, 1.0));
        }
        self.down_camera = snapshot.down_camera;
        self.pause_menu = snapshot.pause_menu.clone();
        self.floating_damage = snapshot.floating_damage.clone();
        self.enemy_health_bars = snapshot.enemy_health_bars.clone();
        self.dialog_subtitle = snapshot.dialog_subtitle.clone();
        self.front_end_menu = snapshot.front_end_menu.clone();
        self.minimap = snapshot.minimap.clone();
        self.hitmarker = snapshot.hitmarker;
        self.directional_damage = snapshot.directional_damage.clone();
        self.xp_popups = snapshot.xp_popups.clone();
        self.level_up_banner = snapshot.level_up_banner;
        self.combat_viewmodel_pose = snapshot.combat_viewmodel_pose;
        self.hud_skill_class = snapshot.hud_skill_class.clone();
        self.effective_fov_deg = snapshot.effective_fov_deg;
        self.grenade_counts = snapshot.grenade_counts;
        self.scope_overlay = snapshot.scope_overlay;
        self.hide_viewmodel_for_scope = snapshot.hide_viewmodel_for_scope;
        self.hide_hip_crosshair = snapshot.hide_hip_crosshair;
        self.menu_podium_avatar = snapshot.menu_podium_avatar;
        self.active_podium_class = snapshot.active_podium_class;
        self.podium_maya
            .set_active_vault_hunter(snapshot.active_podium_class);
        self.pending_story_actors = snapshot.story_actors.clone();
        // Wave 21C–25C Mega Live Drawer Glue: drive locomotion/recoil/viewmodel tactile inertia,
        // directional death-launch impulses, living atmosphere (Sanctuary signs, Southern Shelf
        // coastal plumes, arctic wind-drift snow), 10 named story NPC idle schedules, Wave 24
        // boss mortar telegraph rings & midair boulder shatters, spatial distance air-absorption
        // LPF, and live Outrunner/BanditTechnical engine audio params (`UNVERIFIED`).
        {
            let active_family = snapshot
                .loadout_hud
                .as_ref()
                .map(|h| h.weapon_family)
                .or_else(|| self.weapons.as_ref().map(LoadoutVisuals::active_family))
                .unwrap_or(WeaponFamily::Pistol);
            let melee_active = snapshot.combat_viewmodel_pose.melee_t.is_finite()
                && snapshot.combat_viewmodel_pose.melee_t > 0.05;
            let player_eye_uu = self
                .view
                .map(|v| v.eye)
                .filter(|eye| eye.iter().all(|c| c.is_finite()));
            let player_fired_or_hit = snapshot.shot.is_some_and(|s| s.this_frame)
                || !snapshot.shot_vfx.is_empty()
                || snapshot.hitmarker.is_some();
            super::wave21_25_drawer_glue::with_wave21_25_drawer_mut(&self.report, |w21| {
                w21.step_anim_and_viewmodel(snapshot, self.view, active_family, clamped_vfx_dt);
                w21.step_death_impulses(
                    &self.pending_story_actors,
                    self.view,
                    active_family,
                    snapshot.vfx_element_hint,
                    melee_active,
                    clamped_vfx_dt,
                );
                w21.step_atmosphere(
                    &self.map_name,
                    self.ambient_vfx.as_ref(),
                    snapshot.weather_exposure,
                    clamped_vfx_dt,
                );
                w21.step_npc_idle_liveliness(
                    &mut self.pending_story_actors,
                    player_eye_uu,
                    clamped_vfx_dt,
                );
                w21.step_boss_mortar_telegraphs(
                    &mut self.vfx_state,
                    &self.pending_cannon_shells,
                    player_eye_uu.map(|e| e[2]),
                    clamped_vfx_dt,
                );
                w21.track_thrown_rocks_for_midair_shatter(
                    &mut self.vfx_state,
                    &self.pending_thrown_rocks,
                    player_fired_or_hit,
                );
                if let Some(eye) = player_eye_uu {
                    for sfx in &snapshot.story_world_sfx_events {
                        if sfx.position_uu.iter().all(|c| c.is_finite()) {
                            let _ = w21.evaluate_distance_air_absorption_lpf_hz(eye, sfx.position_uu);
                        }
                    }
                    for &(center, _, _) in &snapshot.elemental_bursts {
                        if center.iter().all(|c| c.is_finite()) {
                            let _ = w21.evaluate_distance_air_absorption_lpf_hz(eye, center);
                        }
                    }
                    for ev in &snapshot.shot_vfx {
                        if ev.end_point.iter().all(|c| c.is_finite()) {
                            let _ = w21.evaluate_distance_air_absorption_lpf_hz(eye, ev.end_point);
                        }
                    }
                }
                let _ = w21.update_vehicle_engine_audio(
                    snapshot.driving_vehicle_hud.as_ref(),
                    self.view,
                    clamped_vfx_dt,
                );
            });
        }
        self.story_actors.set_claptrap_blinded(snapshot.claptrap_blinded);
        // Apply per-actor `StoryActorPoseOverride`s (`anim_time_override`, `pitch_deg`, `roll_deg`,
        // `combat_role`, `held_prop`) every frame and clear stale overrides for departed actors so
        // ALL projected `WorldEncounterDirector` enemies, collapsing corpses, KD TitleCard, and
        // KD's held `ClaptrapEye` animate cleanly (Wave G2-2 P0-A2 / P1-A4).
        {
            let mut active_ids = std::collections::BTreeSet::new();
            for (actor_id, pose_override) in &snapshot.story_actor_pose_overrides {
                self.story_actors
                    .set_actor_pose_override(actor_id.clone(), *pose_override);
                active_ids.insert(actor_id.clone());
            }
            for stale_id in self.applied_story_actor_override_ids.difference(&active_ids) {
                self.story_actors.clear_actor_pose_override(stale_id);
            }
            self.applied_story_actor_override_ids = active_ids;
        }
        // Feed live `player_eye_pos_uu` into `StoryActorLayer`'s look-at targets so Claptrap's ±18°
        // body/lens pitch and Bullymong/NPC cooked `WillowSkelControl_LookAtActor` track the player
        // smoothly while preserving authored prop/Matinee beats (Wave A2-1; **UNVERIFIED**).
        {
            let player_eye_uu = self
                .view
                .map(|v| v.eye)
                .filter(|eye| eye.iter().all(|c| c.is_finite()));
            let mut active_look_ids = std::collections::BTreeSet::new();
            if let Some(eye) = player_eye_uu {
                for actor in &snapshot.story_actors {
                    if !actor.visible
                        || actor.matinee_driven
                        || !actor.feet_pos_uu.iter().all(|c| c.is_finite())
                    {
                        continue;
                    }
                    let dx = f64::from(eye[0]) - f64::from(actor.feet_pos_uu[0]);
                    let dy = f64::from(eye[1]) - f64::from(actor.feet_pos_uu[1]);
                    let dz = f64::from(eye[2]) - f64::from(actor.feet_pos_uu[2]);
                    let dist_sq = dx * dx + dy * dy + dz * dz;
                    if !dist_sq.is_finite() {
                        continue;
                    }
                    let allow_look_at = match actor.archetype {
                        ow_assets::story_cast::StoryActorArchetype::Claptrap => {
                            let digging_locked = actor.anim_role == StoryAnimRole::IntroDig
                                && actor.anim_time_sec
                                    < crate::early_campaign::OPENING_ACT1_SHOVEL_DETACH_SEC;
                            !snapshot.claptrap_blinded
                                && !digging_locked
                                && !matches!(
                                    actor.anim_role,
                                    StoryAnimRole::EyeRip
                                        | StoryAnimRole::DoorEnter
                                        | StoryAnimRole::Typing
                                        | StoryAnimRole::Death
                                        | StoryAnimRole::BlindIdle
                                        | StoryAnimRole::BlindMove
                                )
                                && dist_sq <= CLAPTRAP_LOOK_AT_MAX_DIST_UU * CLAPTRAP_LOOK_AT_MAX_DIST_UU
                        }
                        ow_assets::story_cast::StoryActorArchetype::TargetDummy => false,
                        _ => {
                            !matches!(
                                actor.anim_role,
                                StoryAnimRole::Death
                                    | StoryAnimRole::EyeRip
                                    | StoryAnimRole::TitleCard
                            ) && dist_sq
                                <= NPC_ENEMY_LOOK_AT_MAX_DIST_UU * NPC_ENEMY_LOOK_AT_MAX_DIST_UU
                        }
                    };
                    if allow_look_at {
                        self.story_actors
                            .set_actor_look_at_target(actor.id.clone(), Some(eye));
                        active_look_ids.insert(actor.id.clone());
                    }
                }
            }
            for stale_id in self.applied_story_actor_look_at_ids.difference(&active_look_ids) {
                self.story_actors
                    .set_actor_look_at_target(stale_id.clone(), None);
            }
            self.applied_story_actor_look_at_ids = active_look_ids;
        }
        self.render_interp.record_snapshot(
            snapshot.sim_time,
            self.feel_offset,
            self.active_ads_blend,
            self.effective_fov_deg,
            &self.pending_story_actors,
        );
        self.pending_loot_container_updates = snapshot.loot_container_updates.clone();
        self.pending_loot_pickups_3d = snapshot.loot_pickups_3d.clone();
        self.opening_fade_from_white_alpha = snapshot.opening_fade_from_white_alpha;
        self.boss_intro_card = snapshot.boss_intro_card.clone();
        self.world_discovery = snapshot.world_discovery.clone();
        self.echo_caller = snapshot.echo_caller.clone();
        self.mission_fanfare = snapshot.mission_fanfare.clone();
        self.hud_bootup = snapshot.hud_bootup;
        self.hud_booted = snapshot.hud_booted;
        self.world_waypoint = super::ui_layer::project_snapshot_waypoint_to_hud(snapshot, None);
        let (resolved_scope_for_hud, _) = self.resolve_scoped_ads_handoff();
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_skill_class_overlay(self.hud_skill_class.clone());
            ui.set_hud_ground_loot_card(snapshot.ground_loot_card.clone());
            ui.set_front_end_open(self.front_end_menu.is_some());
            ui.set_hide_hip_crosshair(self.hide_hip_crosshair);
            ui.set_ads_crosshair_state(
                self.active_ads_blend,
                resolved_scope_for_hud.is_some(),
                self.player_sprinting,
            );
            ui.set_boss_intro_active(self.boss_intro_card.is_some());
            ui.set_world_waypoint(self.world_waypoint);
            ui.set_mission_tracker_unlocked(mission_tracker_unlocked_for_hud(
                self.hud_booted,
                self.hud_bootup,
            ));
        }
        if let Some(bridge) = self.action_bridge.as_ref() {
            let fe_opts = super::read_front_end_options_menu(bridge);
            if fe_opts != self.front_end_options_menu {
                self.front_end_options_menu = fe_opts.clone();
                if let Some(ui) = self.ui.as_mut() {
                    ui.set_front_end_options_menu(fe_opts);
                }
            }
            if let Some(hunter) = bridge.take_selected_vault_hunter()
                && let Some(ui) = self.ui.as_mut()
            {
                let _ = ui.switch_vault_hunter_skill_tree(hunter);
            }
            if let Some((saved_level, saved_allocs)) = bridge.take_skill_allocations_to_ui()
                && let Some(ui) = self.ui.as_mut()
            {
                let tree = ui.skill_tree_mut();
                let _ = tree.refund_all();
                tree.set_player_level(saved_level.max(1));
                let action_id = tree.action_skill().id.clone();
                if let Some(act_alloc) = saved_allocs
                    .iter()
                    .find(|a| a.skill_path.eq_ignore_ascii_case(&action_id) && a.grade > 0)
                {
                    for _ in 0..act_alloc.grade {
                        let _ = tree.allocate_action_skill();
                    }
                }
                let mut node_coords: Vec<(usize, usize, usize, u8)> = Vec::new();
                for (bi, branch) in tree.branches().iter().enumerate() {
                    for (ni, node) in branch.nodes.iter().enumerate() {
                        if let Some(a) = saved_allocs
                            .iter()
                            .find(|a| a.skill_path.eq_ignore_ascii_case(&node.id) && a.grade > 0)
                        {
                            node_coords.push((bi, node.tier, ni, a.grade));
                        }
                    }
                }
                node_coords.sort_by_key(|&(bi, tier, ni, _)| (bi, tier, ni));
                for (bi, _tier, ni, grade) in node_coords {
                    for _ in 0..grade {
                        if tree.allocate_node(bi, ni).is_err() {
                            break;
                        }
                    }
                }
                self.seeded_skill_level = Some(saved_level.max(1));
            }
            self.fast_travel_menu = bridge.get_fast_travel_menu();
            self.vendor_details = bridge.get_vendor_details();
            self.vendor_thumb_payload = bridge.get_vendor_thumbs();
            self.rerez_visual = bridge.get_rerez_visual();
            if let Some(notice) = bridge.take_respawn_cost_notice() {
                let dur = if notice.duration_sec.is_finite() && notice.duration_sec > 0.0 {
                    notice.duration_sec
                } else {
                    7.0
                };
                if let Some(ui) = self.ui.as_mut() {
                    let _ = ui.show_hud_training_text(&notice.title, &notice.body, dur);
                    let fee = notice.fee.min(i32::MAX as u32) as i32;
                    if fee > 0 {
                        let _ = ui.show_hud_cash_delta(notice.remaining_cash, -fee);
                    }
                }
                self.active_respawn_notice = Some((notice, dur));
            }
        }
        if let Some(view) = snapshot.badass_rank_view.clone() {
            self.extracted_badass_rank_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_badass_rank_view(view);
            }
        }
        if let Some(view) = snapshot.mission_log_view.clone() {
            self.sanctuary_mission_log_view = Some(view.clone());
            if let Some(ui) = self.ui.as_mut() {
                let _ = ui.set_mission_log_view(view);
            }
        }
        self.hud = snapshot.hud.clone();
        let (hp_p, sh_p, layout) = Self::compute_hud_warning_pulses_and_layout(
            self.hud.as_ref(),
            self.down_phase,
            self.vfx_sim_time.as_secs_f32(),
            self.size
                .or(self.window)
                .unwrap_or(crate::ui::DEFAULT_VIEWPORT_SIZE),
        );
        self.live_hud_warning_state = LiveHudWarningState {
            low_health_pulse: hp_p,
            shield_depleted_pulse: sh_p,
            viewport_layout: layout,
        };
        self.finished = snapshot.finished;
        self.shot = snapshot.shot;

        let prev_tab = self.active_status_tab;
        let status_actions = self
            .action_bridge
            .as_ref()
            .map(ActionBridge::take_status_menu_actions)
            .unwrap_or_default();
        if let Some(ui) = self.ui.as_mut() {
            if !status_actions.is_empty() {
                apply_status_menu_actions(ui, &status_actions);
            }
            self.active_status_tab = ui.active_status_tab();
            if self.inventory_ui.is_some()
                && self.active_status_tab == StatusMenuTab::Map
                && let Some(minimap) = snapshot.minimap.as_ref()
            {
                let is_turn_in = snapshot.mission_tracker.as_ref().is_some_and(|t| t.turn_in);
                let quantize = |v: f32| if v.is_finite() { (v * 10.0).round() * 0.1 } else { 0.0 };
                let dynamic_landmarks: Vec<crate::inventory_movie::status_tabs::MapLandmarkView> =
                    minimap
                        .blips
                        .iter()
                        .filter(|b| b.kind == crate::overlay::MinimapBlipKind::MissionObjective)
                        .map(|b| crate::inventory_movie::status_tabs::MapLandmarkView {
                            label: b
                                .host_label
                                .clone()
                                .unwrap_or_else(|| "Objective".to_string()),
                            kind: if is_turn_in {
                                "turnin".to_string()
                            } else {
                                "objective".to_string()
                            },
                            position: [
                                quantize(b.world_pos[0]),
                                quantize(b.world_pos[1]),
                                quantize(b.world_pos[2]),
                            ],
                        })
                        .collect();
                let _ = ui.status_tabs_mut().set_map_landmarks(dynamic_landmarks);
            }
            if let Some(inv_view) = self.inventory_ui.as_deref() {
                sync_status_menu_views_with_mission(
                    ui,
                    &mut self.seeded_skill_level,
                    &self.map_name,
                    self.view,
                    self.hud.as_ref(),
                    inv_view,
                    self.sanctuary_mission_log_view.as_ref(),
                );
            }
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
                if !self.active_status_tab.is_inventory() {
                    let _ = ui.set_inventory_hover(None, None);
                }
                let _ = ui.clear_non_inventory_hover();
                if self.active_status_tab == StatusMenuTab::Map {
                    sync_map_live_pose(ui, &self.map_name, self.view);
                }
            }
            self.publish_skill_modifiers_if_changed();
        } else {
            for action in &status_actions {
                if let StatusMenuAction::SetTab(tab) = *action {
                    self.active_status_tab = tab;
                }
            }
            if self.active_status_tab != prev_tab {
                self.inventory_pointer.reset_interaction();
            }
        }
    }

    fn mouse_motion(&mut self, _dx: f64, _dy: f64) {}

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.size = Some(size);
        if let Some(ambient) = self.ambient_vfx.as_mut() {
            ambient.set_screen_splat_viewport_aspect(size.0 as f32 / size.1.max(1) as f32);
        }
        let perf_log = perf_log_enabled();
        let perf_total_start = perf_log.then(Instant::now);
        let view = self.view.ok_or("the simulation gave no view")?;
        let interp_paused = self.pause_menu.is_some()
            || self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.fast_travel_menu.is_some()
            || self.boss_intro_card.is_some();
        let render_alpha = self
            .render_interp
            .advance_render_dt(dt.as_secs_f32(), interp_paused);
        let (interp_feel_offset, interp_ads_blend, interp_effective_fov) = self
            .render_interp
            .sample_camera_and_viewmodel(render_alpha, self.fov_deg);
        let active_fov_deg = self
            .title_card_fov_deg
            .filter(|f| f.is_finite())
            .map(|f| f.clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG))
            .unwrap_or_else(|| {
                let base = interp_effective_fov
                    .or(self.effective_fov_deg)
                    .filter(|f| f.is_finite())
                    .map_or(self.fov_deg, |f| f64::from(f).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG));
                let feel_delta = f64::from(self.active_camera_feel_fov_offset_deg());
                if feel_delta.is_finite() && feel_delta.abs() > 1e-4 {
                    (base + feel_delta).clamp(MIN_RENDER_FOV_DEG, MAX_FOV_DEG)
                } else {
                    base
                }
            });
        let vp = view_projection_fov_render(&view, size.0, size.1, NEAR, active_fov_deg)
            .ok_or("the view's matrices are not finite")?;
        // Poll `--live-tune` hot-reload watcher (internally >= 100 ms stat()-throttled — zero
        // overhead when idle) before advancing Day/Night and drawing the frame (Wave 7 W7-6).
        self.poll_live_tune(device);
        // Advance presentation-only Pandora Day/Night Matinee lighting (zero heap allocation,
        // outside PlayWorld simulation so --walk and --slice-gate stay bit-identical; PERF-WIRE).
        self.advance_day_night(dt.as_secs_f32());
        if is_front_end_menu_map(&self.map_name) {
            let dt_s = dt.as_secs_f32();
            if dt_s.is_finite() && dt_s > 0.0 {
                self.menumap_elapsed_sec += dt_s.min(0.25);
                if let Some(ambient) = self.ambient_vfx.as_mut() {
                    ambient.step(dt_s.min(0.25));
                }
            }
            let claptrap = Self::menumap_background_claptrap_instance(self.menumap_elapsed_sec);
            if let Some(existing) = self
                .pending_story_actors
                .iter_mut()
                .find(|a| a.id == "menumap_claptrap")
            {
                *existing = claptrap;
            } else {
                self.pending_story_actors.push(claptrap);
            }
        }
        let scene_fmt = self
            .renderer
            .as_ref()
            .ok_or("the scene is not attached")?
            .scene_color_format();
        {
            let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
            if !self.pending_door_updates.is_empty() {
                for u in self.pending_door_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if !self.pending_loot_updates.is_empty() {
                for u in self.pending_loot_updates.drain(..) {
                    renderer.update_placement_transform(queue, &u.key, u.world_matrix);
                }
            }
            if self.pending_visibility_reset {
                renderer.reset_actor_visibility();
                self.story_actors.reset_actor_visibility_overrides();
                if let Some(vfx) = self.vfx_renderer.as_mut() {
                    super::draw_world::sync_vfx_renderer_atmosphere_and_decal_lighting(
                        vfx,
                        crate::vfx::VfxAtmosphereFog::default(),
                        crate::vfx::VfxDecalLighting::default(),
                        0.0,
                        0.0,
                    );
                }
                self.pending_visibility_reset = false;
            }
            if !self.pending_visibility_overrides.is_empty() {
                for (path, visible) in self.pending_visibility_overrides.drain(..) {
                    let _ = resolve_and_apply_actor_visibility(
                        renderer,
                        self.dynamic_actors_scene.as_ref(),
                        &path,
                        visible,
                    );
                    self.story_actors
                        .set_actor_visibility_override(&path, visible);
                }
            }
        }
        self.poll_and_sync_loadout_visuals(device, queue, scene_fmt);
        let lighting = apply_biome_atmosphere_to_lighting(self.lighting, self.biome_atmosphere);
        let arms_has_native_clips = self
            .arms
            .as_ref()
            .is_some_and(crate::anim::arms::ArmsLayer::has_native_clips);
        let feel_offset = super::wave21_25_drawer_glue::with_wave21_25_drawer_ref(
            &self.report,
            |w| {
                w.map_or(interp_feel_offset, |st| {
                    super::wave21_25_drawer_glue::compose_viewmodel_feel_for_arms_mode(
                        interp_feel_offset,
                        st.last_tactile_offset,
                        st.last_recoil_sample,
                        arms_has_native_clips,
                    )
                })
            },
        );
        let mut combat_viewmodel_pose = self.combat_viewmodel_pose;
        combat_viewmodel_pose.ads_blend = interp_ads_blend;
        let has_3d_viewmodel =
            self.arms.is_some() || self.weapons.as_ref().is_some_and(|w| w.slot_count() > 0);

        let wants_inv_3d = self.wants_inventory_3d_overlay();
        // Advance smooth 200 ms open / 140 ms close holographic tween + mouse-parallax sway.
        self.inv_presentation.step_with_tab(
            dt.as_secs_f32(),
            self.inventory_ui.as_deref(),
            wants_inv_3d,
            self.inventory_pointer.last_pos_stage(),
        );
        let is_first_open_frame = self.inventory_ui.is_some() && !self.recorded_first_open;
        if is_first_open_frame {
            self.measuring_first_open = true;
            self.first_open_encode_start = Some(Instant::now());
        } else {
            self.measuring_first_open = false;
        }

        // If the player opened Inventory before idle pre-warm finished, claim any ready off-thread results now.
        let perf_prewarm_start = perf_log.then(Instant::now);
        if self.inventory_ui.is_some()
            && let Some(format) = self.format
        {
            self.poll_ready_prewarm_receivers(device, queue, format);
        }

        // Zero-stall background pre-warm: run AT MOST ONE lightweight slice per closed idle frame once settled.
        if self.inventory_ui.is_none()
            && self.presented >= INVENTORY_PREWARM_START_FRAME
            && self.inventory_prewarm_enabled
            && !self.inventory_prewarm_done
            && !self.inv_presentation.is_closing_fade(false)
            && let Some(format) = self.format
        {
            self.step_inventory_prewarm_slice(device, queue, format, size);
        }
        let prewarm_encode_ms = perf_prewarm_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);

        if let Some((_, rem)) = self.active_respawn_notice.as_mut() {
            let dt_s = dt.as_secs_f32();
            if dt_s.is_finite() && dt_s > 0.0 {
                *rem -= dt_s;
            }
            if !rem.is_finite() || *rem <= 0.0 {
                self.active_respawn_notice = None;
            }
        }
        let in_respawn_cinematic = self.down_phase == DownPhase::Respawning
            || self.rerez_visual.is_some()
            || self.down_post_process.new_u_tunnel_alpha > 0.05;
        let mission_turn_in_open = self.mission_turn_in_is_open();
        let backdrop = if self.inventory_ui.is_some() {
            self.inv_presentation
                .backdrop_for_tab(self.inventory_ui.as_deref(), wants_inv_3d)
        } else if self.front_end_menu.is_some() {
            if is_front_end_menu_map(&self.map_name) {
                InventoryBackdropParams::disabled()
            } else {
                front_end_menu_backdrop()
            }
        } else if self.pause_menu.is_some() {
            pause_menu_backdrop()
        } else if self.vendor_ui.is_some()
            || self.fast_travel_menu.is_some()
            || mission_turn_in_open
        {
            InventoryBackdropParams::inventory()
        } else {
            self.inv_presentation.backdrop_for_tab(None, wants_inv_3d)
        };
        let (effective_scope_overlay, scoped_hide_viewmodel) = self.resolve_scoped_ads_handoff();
        let hide_viewmodel = scoped_hide_viewmodel
            || self.boss_intro_card.is_some()
            || self.matinee_director_camera.is_some()
            || self.front_end_menu.is_some()
            || self.inventory_ui.is_some()
            || self.vendor_ui.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || mission_turn_in_open
            || in_respawn_cinematic
            || matches!(self.down_phase, DownPhase::BleedingOut | DownPhase::Respawning);
        let perf_scene_start = perf_log.then(Instant::now);
        let light_uploaded = self.sync_frame_dynamic_lights(queue, view.eye);
        let _ = self.sync_camera_post_process_with_dt(view.eye, dt.as_secs_f32());
        let mut newly_ingested_extras_soundscape = None;
        let mut newly_ingested_look_at_controls = Vec::new();
        let renderer = self.renderer.as_mut().ok_or("the scene is not attached")?;
        if let Some(ink_prof) = super::wave21_25_drawer_glue::with_wave21_25_drawer_ref(
            &self.report,
            |w| w.filter(|st| st.ink_profile_dirty).map(|st| st.ink_distance_profile),
        ) {
            super::draw_world::sync_ink_distance_profile_to_renderer(renderer, ink_prof);
            super::wave21_25_drawer_glue::with_wave21_25_drawer_mut(&self.report, |w| {
                w.ink_profile_dirty = false;
            });
        }
        renderer
            .post_process_mut()
            .set_down_post_process(self.down_post_process);
        let mut story_cast_just_loaded = false;
        if let Some(handle) = self.story_cast_handle.as_mut() {
            if let Some(cast) = handle.try_take() {
                self.story_actors.ingest_loaded_cast(cast);
                self.story_cast_handle = None;
                story_cast_just_loaded = true;
            } else if !handle.is_pending() {
                self.story_cast_handle = None;
            }
        }
        if let Some(handle) = self.loot_container_meshes_handle.as_mut() {
            if let Some(loaded) = handle.try_take() {
                self.loot_container_meshes.ingest_loaded(loaded);
                self.loot_container_meshes_handle = None;
            } else if !handle.is_pending() {
                self.loot_container_meshes_handle = None;
            }
        }
        if let Some(handle) = self.static_pickup_catalog_handle.as_mut() {
            if let Some(catalog) = handle.try_take() {
                let _ = self.world_pickups.ingest_prewarmed_catalog(catalog);
                self.static_pickup_catalog_handle = None;
            } else if !handle.is_pending() {
                self.static_pickup_catalog_handle = None;
            }
        }
        if let Some(handle) = self.world_map_extras_handle.as_mut() {
            if let Some(mut extras) = handle.try_take() {
                if !extras.ambient_sounds.is_empty() {
                    let sounds = std::mem::take(&mut extras.ambient_sounds);
                    if let Some(audio) = self.audio.as_mut() {
                        audio.set_ambient_sound_placements(sounds);
                    } else {
                        self.pending_ambient_sounds = Some(sounds);
                    }
                }
                if !extras.soundscape.replicated_ambient_sounds.is_empty()
                    || !extras.soundscape.sound_volumes.is_empty()
                {
                    newly_ingested_extras_soundscape = Some(std::mem::take(&mut extras.soundscape));
                }
                if let Some(weather_tex) = extras.cooked_weather_textures.take() {
                    if let Some(vfx) = self.vfx_renderer.as_mut() {
                        let _ = vfx.upload_cooked_weather_textures(device, queue, &weather_tex);
                    } else {
                        self.pending_weather_textures = Some(weather_tex);
                    }
                }
                if !extras.archetype_look_at_controls.is_empty() {
                    newly_ingested_look_at_controls =
                        std::mem::take(&mut extras.archetype_look_at_controls);
                }
                if let Some(dyn_scene) = extras.dynamic_actors_scene.take() {
                    let _ = renderer.register_dynamic_actors_from_scene(&dyn_scene);
                    renderer.reset_actor_visibility();
                    for (path, visible) in &self.replay_visibility_overrides {
                        let _ = resolve_and_apply_actor_visibility(
                            renderer,
                            Some(&dyn_scene),
                            path,
                            *visible,
                        );
                    }
                    self.dynamic_actors_scene = Some(dyn_scene);
                }
                if let Some((verts, norms, indices)) = extras.claptrap_eye_mesh.take()
                    && let Some(dyn_props) = self.dynamic_3d_props.as_mut()
                {
                    dyn_props.set_cooked_claptrap_eye_mesh(device, &verts, &norms, &indices);
                }
                // Re-filter against live container & story-actor positions now that gameplay
                // snapshots have populated them (avoiding overlap with dynamic containers/NPCs).
                let mut live_exclude_positions: Vec<[f32; 3]> = self
                    .pending_loot_container_updates
                    .iter()
                    .map(|u| u.pos)
                    .collect();
                live_exclude_positions.extend(
                    self.pending_story_actors
                        .iter()
                        .filter(|a| a.visible)
                        .map(|a| a.feet_pos_uu),
                );
                filter_decoded_world_skeletal_props_against_positions(
                    &mut extras.skeletal_props,
                    &live_exclude_positions,
                    24.0,
                );
                let story_sm3 = std::mem::take(&mut extras.story_actor_sm3_materials);
                if !story_sm3.is_empty() {
                    self.story_actors.ingest_sm3_materials(story_sm3);
                }
                let scene_fmt = renderer.scene_color_format();
                self.world_skeletal_props
                    .ingest_loaded(device, queue, scene_fmt, renderer, extras);
                self.world_map_extras_handle = None;
            } else if !handle.is_pending() {
                self.world_map_extras_handle = None;
            }
        }
        let prewarmed_startup = self
            .inventory_thumbs
            .as_ref()
            .and_then(|t| t.prewarmed_startup_package().cloned());
        self.render_interp.sample_story_actors(
            &self.pending_story_actors,
            render_alpha,
            &mut self.interp_story_actors_scratch,
        );
        super::wave21_25_drawer_glue::with_wave21_25_drawer_ref(&self.report, |w| {
            if let Some(st) = w {
                st.apply_death_impulses_to_draw_instances(&mut self.interp_story_actors_scratch);
            }
        });
        // Wave 40 (#1531 live wire-up): push finite-guarded HeightFog, persistent surface decal
        // sun/sky/shadow lighting, and weather soft-particle feathering into `VfxRenderer` right
        // before `draw_world` encodes world VFX, decals, blizzard weather, and Maya's Phaselock.
        if let Some(vfx) = self.vfx_renderer.as_mut() {
            let active_lights = self
                .bounded_pp_lights
                .as_deref()
                .or_else(|| self.day_night.as_ref().map(|dn| dn.base_lights.as_ref()));
            let weather_exposure = self
                .ambient_vfx
                .as_ref()
                .map_or(1.0, AmbientVfxState::effective_outdoor_exposure);
            let fog = super::draw_world::build_live_vfx_atmosphere_fog(
                &self.map_name,
                &lighting,
                active_lights,
                view.eye,
            );
            let decal = super::draw_world::build_live_vfx_decal_lighting(
                &self.map_name,
                &lighting,
                active_lights,
                weather_exposure,
            );
            let (soft_range_uu, near_fade_start_uu) =
                super::draw_world::build_live_vfx_soft_particle_params(
                    &self.map_name,
                    self.ambient_vfx.as_ref(),
                );
            super::draw_world::sync_vfx_renderer_atmosphere_and_decal_lighting(
                vfx,
                fog,
                decal,
                soft_range_uu,
                near_fade_start_uu,
            );
        }
        draw_world(
            device,
            queue,
            encoder,
            target,
            size,
            &vp,
            &view,
            &lighting,
            feel_offset,
            combat_viewmodel_pose,
            backdrop,
            hide_viewmodel,
            self.live_viewmodel_hfov_deg,
            self.active_wake_elapsed,
            renderer,
            &mut self.bsp_renderer,
            &mut self.arms,
            &mut self.weapons,
            &mut self.vfx_renderer,
            &self.vfx_state,
            self.ambient_vfx.as_ref(),
            &mut self.pawns,
            &mut self.rerez_maya,
            &mut self.podium_maya,
            &mut self.story_actors,
            &self.interp_story_actors_scratch,
            &mut self.loot_container_meshes,
            &self.pending_loot_container_updates,
            &mut self.world_pickups,
            &self.pending_loot_pickups_3d,
            &mut self.world_skeletal_props,
            &mut self.dynamic_3d_props,
            &self.pending_thrown_rocks,
            self.claptrap_eye_pickup_pose,
            self.vfx_sim_time.as_secs_f32(),
            self.gear_builder.as_mut(),
            self.weapon_builder.as_mut(),
            prewarmed_startup.as_deref(),
            self.rerez_visual,
            self.menu_podium_avatar,
            self.active_podium_class,
            self.cooked.as_deref(),
        )?;
        // Real BL2 `Part_VoG_Echo` screen-space Angel/Lilith hologram pass right after
        // postprocess/3D scene and right before HUD/UI overlays so Angel floats top-center cleanly
        // behind subtitles, suppressed cleanly while Pause/Status/Vendor/FastTravel menus are open
        // (`ref_angel_live.png`, `03_real_pause_menu.png`; Wave 5 P5-01 / P5-19).
        if self.front_end_menu.is_none()
            && self.pause_menu.is_none()
            && self.inventory_ui.is_none()
            && self.vendor_ui.is_none()
            && self.fast_travel_menu.is_none()
            && !mission_turn_in_open
            && !in_respawn_cinematic
            && self.boss_intro_card.is_none()
            && let Some(vog_pass) = self.angel_vog_pass.as_mut()
        {
            let _ = vog_pass.encode(
                device,
                queue,
                encoder,
                target,
                size,
                &self.angel_vog_state,
            );
        }
        let scene_encode_ms = perf_scene_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        let (vis_draws, culled_draws) = if perf_log {
            (renderer.last_visible_draws(), renderer.last_culled_draws())
        } else {
            (0, 0)
        };
        if let Some(soundscape) = newly_ingested_extras_soundscape {
            self.set_soundscape(soundscape);
        }
        for (arch, controls) in newly_ingested_look_at_controls {
            let _ = self.register_archetype_look_at_controls(arch, controls);
        }
        if story_cast_just_loaded
            || self.story_actors.loaded_archetype_count() != self.last_story_cast_archetype_count
        {
            self.apply_pending_archetype_look_at_controls();
        }
        // Drain edge-triggered cooked `AnimNotify_AkEvent` foley events emitted while advancing
        // `StoryActorLayer` and dispatch them spatially onto `AudioBus::Sfx` (Wave A2-1).
        let _ = self.drain_and_dispatch_story_anim_notifies();
        if wants_inv_3d
            && let Some(inv_view) = self.inventory_ui.as_deref()
            && let Some(format) = self.format
        {
            if inv_view.inspect_open {
                render_inspect_weapon_layer(
                    device,
                    queue,
                    encoder,
                    target,
                    format,
                    size,
                    inv_view,
                    &self.cooked,
                    &mut self.inventory_thumbs,
                    self.weapons.as_ref(),
                    self.weapon_builder.as_deref_mut(),
                    self.gear_builder.as_deref_mut(),
                );
            } else if !inv_view.compare_active && inv_view.pending_swap_label.is_none() {
                // Share ONE compiled `SkinnedSharedPipelines` with `InventoryThumbLayer` whenever available
                // (or create `InventoryThumbLayer` right before lazy Maya load when native StatusMenu is active)
                // so the skinned WGSL shader is never compiled twice on cold open.
                let shared_pipelines = if let Some(thumbs) = self.inventory_thumbs.as_ref() {
                    Some(thumbs.shared_skinned_pipelines())
                } else if self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_inventory) {
                    let thumbs = self.inventory_thumbs.get_or_insert_with(|| {
                        InventoryThumbLayer::new(device, format, self.cooked.clone())
                    });
                    Some(thumbs.shared_skinned_pipelines())
                } else {
                    None
                };
                let maya = self.inventory_maya.get_or_insert_with(|| {
                    InventoryMayaStage::new(self.cooked.clone(), format)
                        .with_config(self.maya_stage_config)
                });
                *maya.config_mut() = self.maya_stage_config;
                if !maya.is_initialized() {
                    maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
                }
                maya.encode_into_with_lighting(
                    device,
                    queue,
                    encoder,
                    target,
                    size.0,
                    size.1,
                    self.vfx_sim_time.as_secs_f32(),
                    true,
                    Some(&lighting),
                );
            }
        } else if (self.vendor_ui.is_some() || self.fast_travel_menu.is_some())
            && self.pause_menu.is_none()
            && let Some(format) = self.format
        {
            let shared_pipelines = self
                .inventory_thumbs
                .as_ref()
                .map(InventoryThumbLayer::shared_skinned_pipelines);
            let profile_cfg = profile_maya_stage_config();
            let maya = self.inventory_maya.get_or_insert_with(|| {
                InventoryMayaStage::new(self.cooked.clone(), format).with_config(profile_cfg)
            });
            *maya.config_mut() = profile_cfg;
            if !maya.is_initialized() {
                maya.ensure_loaded_with_pipelines(device, queue, shared_pipelines);
            }
            maya.encode_into_with_lighting(
                device,
                queue,
                encoder,
                target,
                size.0,
                size.1,
                self.vfx_sim_time.as_secs_f32(),
                true,
                Some(&lighting),
            );
        }
        let mut hud_ui_rendered = false;
        let mut bl2_hud_ready = false;
        let mut bl2_inv_ready = false;
        let mut bl2_vendor_ready = false;
        let mut bl2_front_end_ready = false;
        let mut bl2_pause_ready = false;
        let mut bl2_fast_travel_ready = false;
        let mut bl2_scope_ready = false;
        let active_world_discovery = if self.boss_intro_card.is_some()
            || self.front_end_menu.is_some()
            || self.pause_menu.is_some()
            || self.fast_travel_menu.is_some()
            || self.vendor_ui.is_some()
            || self.inventory_ui.is_some()
            || in_respawn_cinematic
        {
            self.active_world_discovery()
        } else {
            self.advance_world_discovery_timer(dt.as_secs_f32())
        };
        let perf_ui_start = perf_log.then(Instant::now);
        // Poll completed W6-3 background secondary menus non-blockingly and prepare any menu the
        // player just opened on demand (zero Frame 1 block; immediate open even before warming finishes).
        let scope_active_for_bg =
            effective_scope_overlay.as_ref().is_some_and(|s| s.alpha > 0.01);
        let active_bg_menu = self.active_background_menu_kind(scope_active_for_bg);
        if let Some(ui) = self.ui.as_mut() {
            ui.set_hud_3d_wrap(self.user_options.hud_3d_wrap);
            let _ = ui.poll_background_menu_loads();
            if let Some(kind) = active_bg_menu {
                let _ = ui.prepare_menu_for_open(kind);
            }
        }
        let mut bl2_mission_turn_in_ready = false;
        if mission_turn_in_open
            && self.front_end_menu.is_none()
            && self.pause_menu.is_none()
        {
            bl2_mission_turn_in_ready =
                self.encode_mission_turn_in_modal(device, encoder, target, size, dt.as_secs_f32())?;
        }
        if let Some(ui) = &mut self.ui {
            if let Some(ref fe_state) = self.front_end_menu {
                bl2_front_end_ready =
                    ui.encode_front_end(device, queue, encoder, target, size, fe_state)?;
                if let Some(bridge) = self.action_bridge.as_ref() {
                    super::set_load_character_active(bridge, ui.is_load_character_open());
                }
            } else if let Some(ref pause_state) = self.pause_menu {
                if let Some(bridge) = self.action_bridge.as_ref() {
                    super::set_load_character_active(bridge, false);
                }
                bl2_pause_ready = ui.encode_pause_or_options(
                    device,
                    queue,
                    encoder,
                    target,
                    size,
                    pause_state,
                    self.pause_options_open,
                    self.pause_options_menu.as_ref(),
                )?;
            } else if mission_turn_in_open {
                // Real BL2 `UI_Mission.MissionInterface` modal already encoded above.
            } else if let Some(ref ft_state) = self.fast_travel_menu {
                bl2_fast_travel_ready =
                    ui.encode_fast_travel(device, queue, encoder, target, size, ft_state)?;
            } else if let Some(ref vendor_view) = self.vendor_ui {
                let tab_override = self.vendor_thumb_payload.as_ref().and_then(|p| p.tab_override);
                ui.set_vendor_details(self.vendor_details.clone());
                if tab_override.is_some() && ui.bl2_vendor_driver().is_none() {
                    let _ = ui.render_vendor(device, queue, size, vendor_view);
                }
                ui.set_vendor_tab_override(tab_override);
                bl2_vendor_ready =
                    ui.encode_vendor(device, queue, encoder, target, size, vendor_view)?;
            } else if !in_respawn_cinematic {
                if self.inventory_ui.is_none()
                    && let Some(ref scope) = effective_scope_overlay
                    && scope.alpha > 0.01
                {
                    let scope_family = self
                        .loadout_hud
                        .as_ref()
                        .map(|h| h.weapon_family)
                        .or_else(|| self.weapons.as_ref().map(LoadoutVisuals::active_family))
                        .unwrap_or(WeaponFamily::Pistol);
                    let scope_mfr = self
                        .loadout_hud
                        .as_ref()
                        .map(|h| h.manufacturer.as_str());
                    bl2_scope_ready = ui.encode_scope(
                        device,
                        encoder,
                        target,
                        size,
                        scope,
                        scope_family,
                        scope_mfr,
                    )?;
                }
                if self.inventory_ui.is_some() || self.inv_presentation.is_closing_fade(false) {
                    ui.set_inventory_presentation(
                        self.inv_presentation.sway_yaw_deg(),
                        self.inv_presentation.sway_pitch_deg(),
                        self.inv_presentation.transition_t(),
                    );
                }
                let bl2_state = (self.inventory_ui.is_none() && ui.has_bl2_hud()).then(|| {
                    let mut st = build_bl2_hud_state_from_snapshot(
                        self.hud.as_ref(),
                        self.loadout_hud.as_ref(),
                        self.mission_tracker.as_ref(),
                        self.down_phase,
                        self.ffyl_remaining_ratio,
                        self.second_wind_active,
                        self.status_toast.as_deref(),
                        self.injured_tip.as_deref(),
                        self.interact_prompt.as_deref(),
                    )
                    .with_vehicle(resolve_live_vehicle_hud_state(
                    self.bridged_vehicle_hud.as_ref(),
                    self.driving_vehicle_hud.as_ref(),
                ));
                    if let Some((cur, max)) = self.grenade_counts {
                        st.grenades = cur.min(max);
                        st.grenades_max = max;
                    }
                    st.level_up_count = self.level_up_count;
                    // Decouple crosshair/ammo HUD from 3D weapon mesh readiness: authoritative
                    // equipped state comes from `loadout_hud` / `pending_active_slot`, not GPU meshes.
                    if self.loadout_hud.is_none() && self.pending_active_slot.is_none() {
                        st.weapon_out = false;
                    }
                    let boss_card_active = self.boss_intro_card.is_some();
                    let (live_echo, live_subtitle, live_subtitle_dur) = if boss_card_active {
                        (None, None, None)
                    } else {
                        resolve_live_echo_and_subtitle(
                            self.audio.is_some(),
                            self.audio_saw_story_dialog,
                            self.audio.as_ref().and_then(|a| a.engine().active_dialog()),
                            self.audio.as_ref().is_some_and(|a| {
                                a.engine().has_pending_dialog_audio()
                                    || a.engine().dialog_queue().pending_count() > 0
                            }),
                            self.echo_caller.as_ref(),
                            self.dialog_subtitle
                                .as_ref()
                                .map(|sub| (sub.speaker.clone(), sub.line.clone())),
                        )
                    };
                    st.hud_booted = self.hud_booted;
                    st.boss_intro_card = self.boss_intro_card.clone();
                    st.world_discovery = (!boss_card_active)
                        .then(|| active_world_discovery.clone())
                        .flatten();
                    st.echo_caller = live_echo;
                    st.mission_fanfare = (!boss_card_active).then(|| self.mission_fanfare.clone()).flatten();
                    st.hud_bootup = (!boss_card_active).then_some(self.hud_bootup).flatten();
                    st.world_waypoint = (!boss_card_active).then_some(self.world_waypoint).flatten();
                    st.dialog_subtitle = live_subtitle;
                    st.dialog_subtitle_duration_sec = live_subtitle_dur;
                    if !boss_card_active && !self.xp_popups.is_empty() {
                        st.xp_popups = self
                            .xp_popups
                            .iter()
                            .take(crate::hud_movie::HUD_MAX_XP_POPUPS)
                            .map(|p| {
                                let max_age = if p.max_age_s.is_finite() && p.max_age_s > 1e-4 {
                                    p.max_age_s
                                } else {
                                    1.6
                                };
                                let age = if p.age_s.is_finite() { p.age_s } else { 0.0 };
                                (p.xp_amount, (age / max_age).clamp(0.0, 1.0))
                            })
                            .collect();
                    }
                    if ui.is_bl2_minimap_ready()
                        && !boss_card_active
                        && self.hud_booted
                        && let Some(ref mm) = self.minimap
                        && mm.visible
                    {
                        st.show_minimap = true;
                        st.minimap = Some(hud_minimap_state_from_overlay(mm));
                    }
                    st
                });
                if let Some(ui_snap) = ui.encode_with_bl2_ui(
                    device,
                    encoder,
                    target,
                    size,
                    dt.as_secs_f32(),
                    self.hud.as_ref(),
                    bl2_state.as_ref(),
                    self.inventory_ui.as_deref(),
                )? {
                    let ui_rendered = !ui_snap.movies.is_empty() && ui_snap.backend_wgpu;
                    hud_ui_rendered = ui_snap.backend_wgpu && ui.has_active_hud_movies();
                    bl2_hud_ready = hud_ui_rendered && ui.is_bl2_hud_ready();
                    bl2_inv_ready = ui_rendered
                        && (ui.is_bl2_inventory_ready() || ui.is_active_native_non_inventory_ready());
                    self.report.borrow_mut().ui = Some(ui_snap);
                }
                let w14_hud_markers = {
                    let key = Rc::as_ptr(&self.report) as usize;
                    super::impl_play_drawer::read_wave14_drawer_markers(&self.report, key)
                };
                if self.hud_booted
                    && self.boss_intro_card.is_none()
                    && self.front_end_menu.is_none()
                    && self.pause_menu.is_none()
                    && self.inventory_ui.is_none()
                    && self.vendor_ui.is_none()
                    && !mission_turn_in_open
                    && !w14_hud_markers.is_empty()
                {
                    let _ = ui.sync_world_mission_markers(&vp, size, &w14_hud_markers);
                } else {
                    let _ = ui.clear_world_mission_markers();
                }
                let (w17_boss_bars, w17_player_level) = {
                    let key = Rc::as_ptr(&self.report) as usize;
                    super::impl_play_drawer::read_wave17_drawer_boss_bars(&self.report, key)
                };
                if self.hud_booted
                    && self.boss_intro_card.is_none()
                    && self.front_end_menu.is_none()
                    && self.pause_menu.is_none()
                    && self.inventory_ui.is_none()
                    && self.vendor_ui.is_none()
                    && !mission_turn_in_open
                    && !w17_boss_bars.is_empty()
                {
                    let _ = ui.sync_boss_bars(w17_player_level, &w17_boss_bars);
                } else {
                    let _ = ui.clear_boss_bars();
                }
                if self.inv_presentation.is_closing_fade(self.inventory_ui.is_some()) {
                    ui.encode_inventory_closing_fade(
                        encoder,
                        target,
                        size.0,
                        size.1,
                        self.inv_presentation.transition_t(),
                    );
                }
            }
        }
        if let Some(ui) = self.ui.as_mut() {
            let special_sounds = ui.drain_special_ui_sounds();
            if let Some(audio) = self.audio.as_mut() {
                for sound_name in special_sounds {
                    if let Some(wwise_event) = wwise_event_for_special_ui_sound(&sound_name) {
                        let _ = audio.engine_mut().play_event(wwise_event, 0.85);
                    }
                }
            }
        }
        let hud_ui_encode_ms = perf_ui_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
        if bl2_vendor_ready
            && self.vendor_ui.is_some()
            && let Some(format) = self.format
            && let Some(payload) = self.vendor_thumb_payload.as_ref()
            && let Some(v_layout) = self.ui.as_ref().and_then(WindowedUiLayer::vendor_visual_layout)
        {
            encode_vendor_3d_thumbs(
                device,
                queue,
                encoder,
                target,
                format,
                size,
                v_layout,
                payload,
                &self.cooked,
                &mut self.inventory_thumbs,
                self.thumb_weapon_builder
                    .as_deref_mut()
                    .or_else(|| self.weapon_builder.as_deref_mut()),
                self.gear_builder.as_deref_mut(),
            );
        }
        if let Some(inv_view) = self.inventory_ui.as_deref() {
            if wants_inv_3d
                && bl2_inv_ready
                && !inv_view.inspect_open
                && let Some(format) = self.format
                && let Some(layout) = self.ui.as_ref().and_then(WindowedUiLayer::inventory_visual_layout)
            {
                let active_tilt = self.ui.as_ref().and_then(WindowedUiLayer::active_inventory_tilt);
                let thumbs = self
                    .inventory_thumbs
                    .get_or_insert_with(|| InventoryThumbLayer::new(device, format, self.cooked.clone()));
                prime_equipped_weapon_thumbs(device, queue, thumbs, inv_view, self.weapons.as_ref());
                let thumb_budget = if is_first_open_frame {
                    0
                } else {
                    DEFAULT_MAX_THUMBS_PER_FRAME
                };
                thumbs.encode_with_tilt(
                    device,
                    queue,
                    encoder,
                    target,
                    format,
                    size,
                    inv_view,
                    layout,
                    active_tilt,
                    thumb_budget,
                    self.thumb_weapon_builder
                        .as_deref_mut()
                        .or_else(|| self.weapon_builder.as_deref_mut()),
                    self.gear_builder.as_deref_mut(),
                );
            }
            self.last_inventory_open = true;
        } else if self.last_inventory_open {
            if let Some(thumbs) = &mut self.inventory_thumbs {
                thumbs.clear_base_mesh_cache();
            }
            if let Some(ui) = self.ui.as_mut() {
                ui.set_inventory_hover(None, None);
                let _ = ui.clear_non_inventory_hover();
            }
            self.inventory_pointer.reset();
            self.last_cursor_physical_pos = None;
            self.last_inventory_open = false;
        }
        if let Some(overlay) = &self.overlay {
            let mut rects = if let Some(fe_state) = self.front_end_menu.as_ref() {
                if bl2_front_end_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_interact_prompt(
                        size.0,
                        size.1,
                        fe_state.header_title(),
                    )
                }
            } else if let Some(pause_state) = self.pause_menu.as_ref() {
                if bl2_pause_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_pause_menu_overlay(size.0, size.1, pause_state)
                }
            } else if mission_turn_in_open {
                if bl2_mission_turn_in_ready {
                    Vec::new()
                } else if let Some(fb) = self
                    .mission_turn_in
                    .as_ref()
                    .and_then(|h| h.borrow().fallback_overlay())
                {
                    let mut r = crate::overlay::rects_status_toast(
                        size.0,
                        size.1,
                        &format!("{}: {}", fb.header, fb.title),
                    );
                    let mut detail = fb.tooltips.clone();
                    if let Some(ref gear) = fb.gear_summary {
                        detail = format!("{gear}  |  {detail}");
                    } else if let Some(ref xp) = fb.xp_text {
                        detail = format!("{xp}  |  {detail}");
                    }
                    r.extend(crate::overlay::rects_interact_prompt(
                        size.0,
                        size.1,
                        &detail,
                    ));
                    r
                } else {
                    Vec::new()
                }
            } else if self.fast_travel_menu.is_some() {
                if bl2_fast_travel_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_interact_prompt(size.0, size.1, "FAST TRAVEL")
                }
            } else if let Some(inv_view) = self.inventory_ui.as_deref() {
                crate::overlay::rects_inventory_overlay(size.0, size.1, inv_view, bl2_inv_ready)
            } else if let Some(vendor_view) = self.vendor_ui.as_ref() {
                if bl2_vendor_ready {
                    Vec::new()
                } else {
                    crate::overlay::rects_vendor_overlay(size.0, size.1, vendor_view)
                }
            } else if in_respawn_cinematic {
                Vec::new()
            } else {
                let mut r = crate::overlay::rects_first_person_gated(
                    size.0,
                    size.1,
                    self.shot.as_ref(),
                    self.hud.as_ref(),
                    self.loadout_hud.as_ref(),
                    has_3d_viewmodel,
                    !hud_ui_rendered && self.hud_booted,
                    !bl2_hud_ready,
                    &vp,
                );
                if self.hide_hip_crosshair {
                    strip_center_hip_crosshair_rects(&mut r, size.0, size.1);
                }
                if !bl2_hud_ready && !self.has_native_hud_movie() && !self.enemy_health_bars.is_empty() {
                    r.extend(crate::overlay::rects_enemy_health_bars(
                        size.0,
                        size.1,
                        &vp,
                        &self.enemy_health_bars,
                    ));
                }
                if self.user_options.damage_numbers_enabled && !self.floating_damage.is_empty() {
                    r.extend(crate::overlay::rects_floating_damage_numbers(
                        size.0,
                        size.1,
                        &vp,
                        &self.floating_damage,
                    ));
                }
                let boss_card_active = self.boss_intro_card.is_some();
                let mut subtitle_top_y: Option<f32> = None;
                let live_audio_sub_active = self
                    .audio
                    .as_ref()
                    .and_then(|a| a.engine().active_dialog())
                    .is_some_and(|line| !line.subtitle_text.trim().is_empty());
                let live_audio_pending = self.audio.as_ref().is_some_and(|a| {
                    a.engine().has_pending_dialog_audio()
                        || a.engine().dialog_queue().pending_count() > 0
                });
                let subtitle_active = if self.audio.is_some() {
                    if live_audio_sub_active {
                        true
                    } else if live_audio_pending || self.audio_saw_story_dialog {
                        false
                    } else {
                        self.dialog_subtitle
                            .as_ref()
                            .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                    }
                } else {
                    self.dialog_subtitle
                        .as_ref()
                        .is_some_and(|s| !s.line.trim().is_empty() && s.remaining_sec > 0.0)
                };
                if !boss_card_active && subtitle_active && bl2_hud_ready {
                    subtitle_top_y = Some(
                        size.1 as f32
                            * (crate::hud_movie::SUBTITLE_MIN_TOP_Y as f32
                                / crate::hud_movie::HUD_STAGE_HEIGHT as f32),
                    );
                }
                let bl2_minimap_ready = self
                    .ui
                    .as_ref()
                    .is_some_and(WindowedUiLayer::is_bl2_minimap_ready);
                let has_wd3_scope = !bl2_scope_ready && effective_scope_overlay.is_some();
                let elemental_fx_state = if !boss_card_active && self.down_phase == DownPhase::Alive {
                    self.build_elemental_screen_fx_state()
                } else {
                    crate::down::ElementalScreenFxState::inactive()
                };
                let w14_markers = self.active_world_mission_markers();
                let (w17_boss_bars, w17_skill_buffs, w17_xp_pulse, w17_player_level) =
                    self.with_wave17_drawer_ref(|e| {
                        e.map_or(
                            (
                                Vec::new(),
                                Vec::new(),
                                crate::overlay::XpBarGainPulse::new(),
                                1u32,
                            ),
                            |st| {
                                (
                                    st.boss_bars.clone(),
                                    st.skill_buffs.clone(),
                                    st.xp_gain_pulse.clone(),
                                    st.player_level.max(1),
                                )
                            },
                        )
                    });
                let has_w17_hud = !boss_card_active
                    && self.hud_booted
                    && (!w17_boss_bars.is_empty()
                        || !w17_skill_buffs.is_empty()
                        || w17_xp_pulse.is_active());
                if has_wd3_scope
                    || (!bl2_minimap_ready && !boss_card_active && self.hud_booted && self.minimap.is_some())
                    || self.hitmarker.is_some()
                    || !self.directional_damage.is_empty()
                    || !self.xp_popups.is_empty()
                    || self.level_up_banner.is_some()
                    || self.boss_intro_card.is_some()
                    || elemental_fx_state.is_active()
                    || (!bl2_hud_ready && !boss_card_active && self.hud_booted && !w14_markers.is_empty())
                    || has_w17_hud
                {
                    let mut wd3 = OverlayRenderer::new();
                    if !bl2_hud_ready && !boss_card_active && self.hud_booted && !w14_markers.is_empty() {
                        wd3.push_world_mission_markers(size, &vp, &w14_markers);
                    }
                    if !boss_card_active && self.hud_booted {
                        if !w17_boss_bars.is_empty() {
                            wd3.push_boss_health_bars(size, w17_player_level, &w17_boss_bars);
                        }
                        if !w17_skill_buffs.is_empty() {
                            wd3.push_skill_buff_strip(size, &w17_skill_buffs);
                        }
                        if w17_xp_pulse.is_active() {
                            wd3.push_xp_bar_gain_pulse(size, &w17_xp_pulse);
                        }
                    }
                    if elemental_fx_state.is_active() {
                        wd3.push_elemental_screen_fx(size, &elemental_fx_state);
                    }
                    if !bl2_scope_ready
                        && let Some(ref scope) = effective_scope_overlay
                    {
                        wd3.push_scope_overlay(size, scope);
                    }
                    if !bl2_minimap_ready
                        && !boss_card_active
                        && self.hud_booted
                        && let Some(ref mm) = self.minimap
                    {
                        wd3.push_minimap(size, mm);
                    }
                    if !bl2_hud_ready
                        && !boss_card_active
                        && let Some(ref hm) = self.hitmarker
                    {
                        let hm_kind = self
                            .active_hitmarker_kind()
                            .unwrap_or_else(|| hm.default_kind());
                        wd3.push_hitmarker_with_kind(size, hm, hm_kind);
                    }
                    if !bl2_hud_ready && !boss_card_active && !self.directional_damage.is_empty() {
                        wd3.push_directional_damage(size, &self.directional_damage);
                    }
                    let suppress_fallback_xp =
                        bl2_hud_ready || self.ui.as_ref().is_some_and(WindowedUiLayer::has_bl2_hud);
                    if !suppress_fallback_xp
                        && !boss_card_active
                        && (!self.xp_popups.is_empty() || self.level_up_banner.is_some())
                    {
                        let xp_above_y = xp_banner_clearance_top_y(
                            size.1,
                            subtitle_top_y,
                            self.hud_bootup.is_some_and(|b| b.active),
                        );
                        wd3.push_xp_and_level_up_above(
                            size,
                            &self.xp_popups,
                            self.level_up_banner.as_ref(),
                            xp_above_y,
                        );
                    }
                    if !bl2_hud_ready
                        && let Some(ref card) = self.boss_intro_card
                    {
                        wd3.push_boss_intro_card(size, card);
                    }
                    r.extend(wd3.into_rects());
                }
                if !bl2_hud_ready
                    && let Some(prompt) = self.interact_prompt.as_deref()
                {
                    r.extend(crate::overlay::rects_interact_prompt(size.0, size.1, prompt));
                }
                append_down_and_toast_overlay_rects(
                    &mut r,
                    size.0,
                    size.1,
                    self.down_phase,
                    self.ffyl_remaining_ratio,
                    self.second_wind_active,
                    self.status_toast.as_deref(),
                    bl2_hud_ready,
                );
                let (hp_p, sh_p, layout) = Self::compute_hud_warning_pulses_and_layout(
                    self.hud.as_ref(),
                    self.down_phase,
                    self.vfx_sim_time.as_secs_f32(),
                    size,
                );
                self.live_hud_warning_state = LiveHudWarningState {
                    low_health_pulse: hp_p,
                    shield_depleted_pulse: sh_p,
                    viewport_layout: layout,
                };
                if !boss_card_active && self.hud_booted {
                    Self::append_hud_warning_pulse_overlay_rects(
                        &mut r,
                        hp_p,
                        sh_p,
                        layout,
                        bl2_hud_ready,
                    );
                }
                if !bl2_hud_ready
                    && let Some((notice, _)) = self.active_respawn_notice.as_ref()
                {
                    r.extend(crate::overlay::rects_reconstruction_notice_overlay(
                        size.0,
                        size.1,
                        &notice.title,
                        &notice.body,
                        notice.fee,
                        notice.remaining_cash,
                        bl2_hud_ready,
                    ));
                }
                r
            };
            append_kismet_or_opening_fade_rect(
                &mut rects,
                size,
                self.kismet_camera_fade.as_ref(),
                self.opening_fade_from_white_alpha,
            );
            append_matinee_director_fade_rect(
                &mut rects,
                size,
                self.matinee_director_camera
                    .as_ref()
                    .and_then(|c| c.fade_alpha)
                    .or(self.live_matinee_fade_alpha),
            );
            if self.user_options.fps_overlay != crate::pause_movie::FpsOverlayPreset::Off {
                let sample_ms = dt.as_secs_f64() * 1000.0;
                let smooth_ms = self.with_wave17_drawer_mut(|st| {
                    if sample_ms.is_finite() && sample_ms > 0.1 && sample_ms < 500.0 {
                        st.smoothed_frame_ms = st.smoothed_frame_ms * 0.9 + sample_ms * 0.1;
                    }
                    st.smoothed_frame_ms.clamp(0.1, 999.9)
                });
                let fps = (1000.0 / smooth_ms).round().clamp(1.0, 9999.0) as u32;
                let frame_ms_tenths = (smooth_ms * 10.0).round().clamp(1.0, 9999.0) as u32;
                let detailed = if self.user_options.fps_overlay
                    == crate::pause_movie::FpsOverlayPreset::Detailed
                {
                    Some((
                        vis_draws,
                        self.last_light_upload_count,
                        self.user_options.render_scale_pct,
                    ))
                } else {
                    None
                };
                rects.extend(crate::overlay::rects_fps_perf_overlay(
                    size.0,
                    size.1,
                    fps,
                    frame_ms_tenths,
                    detailed,
                ));
            }
            if !rects.is_empty() {
                overlay.encode(queue, encoder, target, size, &rects);
            }
        }
        if perf_log {
            let total_encode_ms = perf_total_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1000.0);
            let (hud_hits, hud_misses) = self
                .ui
                .as_ref()
                .map_or((0, 0), WindowedUiLayer::hud_cache_stats);
            if let Some(line) = self.perf_log.record_frame(
                vis_draws,
                culled_draws,
                scene_encode_ms,
                hud_ui_encode_ms,
                prewarm_encode_ms,
                total_encode_ms,
                light_uploaded,
                self.last_light_upload_count,
                hud_hits,
                hud_misses,
            ) {
                eprintln!("{line}");
            }
        }
        Ok(())
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        let now = Instant::now();
        self.presented += 1;
        if self.presented == 1
            && !self.startup_profile_logged_frame1
            && let Some(t0) = self.startup_wall_t0
        {
            self.startup_profile_logged_frame1 = true;
            if std::env::var_os("OPENWILLOW_PROFILE_STARTUP")
                .is_some_and(|v| !v.is_empty() && v != "0")
            {
                eprintln!(
                    "[STARTUP_PROFILE] TOTAL_WALL_MS={}",
                    ow_core::fmt::fmt_f(
                        now.saturating_duration_since(t0).as_secs_f64() * 1000.0,
                        2,
                    )
                );
            }
        }
        {
            let mut report = self.report.borrow_mut();
            let interval = self.last_present.map(|last| now.duration_since(last));
            if let Some(iv) = interval {
                report.draw.intervals.push(iv);
            }
            if self.measuring_first_open && !self.recorded_first_open {
                let open_dur = interval.unwrap_or_else(|| {
                    self.first_open_encode_start
                        .map_or(Duration::ZERO, |s| now.saturating_duration_since(s))
                });
                report.first_inventory_open_ms = Some(open_dur.as_secs_f64() * 1000.0);
                self.recorded_first_open = true;
                self.measuring_first_open = false;
            } else if self.inventory_ui.is_some()
                && let Some(iv) = interval
            {
                report.inventory_open_intervals.push(iv);
            }
            report.draw.size = self.size;
        }
        self.last_present = Some(now);
        match self.start_shot.take() {
            Some((frame, path)) if start_shot_due(frame, self.presented, self.finished) => {
                let shot = self.shoot(device, queue, &path);
                self.report.borrow_mut().start_shot = Some(shot);
            }
            other => self.start_shot = other,
        }
        if self.finished
            && let Some(path) = self.end_shot.take()
        {
            let shot = self.shoot(device, queue, &path);
            self.report.borrow_mut().end_shot = Some(shot);
        }
        if let Some(snap_path) = self.pending_live_tune_snapshot.take() {
            let png_res = self.shoot(device, queue, &snap_path);
            let cam_path = companion_camera_telemetry_path(&snap_path);
            let cam_res = if let Some(view) = self.view {
                let rot_u16 = [
                    (view.rotation.pitch.rem_euclid(65536)) as u16,
                    (view.rotation.yaw.rem_euclid(65536)) as u16,
                    (view.rotation.roll.rem_euclid(65536)) as u16,
                ];
                let active_fov = self
                    .effective_fov_deg
                    .filter(|f| f.is_finite())
                    .unwrap_or(self.fov_deg as f32);
                let active_tod = self
                    .renderer
                    .as_ref()
                    .and_then(|r| r.sky_time_of_day())
                    .or(self.live_time_of_day);
                let map_label = if self.map_name.is_empty() {
                    "unknown"
                } else {
                    self.map_name.as_str()
                };
                crate::live_tune::write_camera_telemetry_json(
                    &cam_path,
                    map_label,
                    view.eye,
                    rot_u16,
                    active_fov,
                    active_tod,
                )
            } else {
                Err("no active camera view yet".to_string())
            };
            match (&png_res, &cam_res) {
                (Ok(saved_png), Ok(())) => eprintln!(
                    "[live-tune] saved snapshot -> {} | camera telemetry -> {}",
                    saved_png.display(),
                    cam_path.display()
                ),
                (Ok(saved_png), Err(err)) => eprintln!(
                    "[live-tune] saved snapshot -> {} | camera telemetry failed: {err}",
                    saved_png.display()
                ),
                (Err(err), Ok(())) => eprintln!(
                    "[live-tune] snapshot failed ({}): {err} | camera telemetry -> {}",
                    snap_path.display(),
                    cam_path.display()
                ),
                (Err(png_err), Err(cam_err)) => eprintln!(
                    "[live-tune] snapshot failed ({}): {png_err} | camera telemetry failed: {cam_err}",
                    snap_path.display()
                ),
            }
        }
        Ok(())
    }
}

