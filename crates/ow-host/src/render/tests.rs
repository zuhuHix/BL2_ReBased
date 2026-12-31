//! Owner: lane H2-DRAW. Drawn tests of the renderer on an invented triangle, offscreen: no window, but a GPU adapter
//! (or the platform's software adapter) is needed, so they are `#[ignore]`d in the ordinary run and started with
//! `cargo test -p ow-host --locked -- --ignored render::tests`.

use super::*;
use crate::draw::{
    Batch, DiffuseCandidate, Instance, MaterialSlot, MeshData, SectionRange, Vertex,
    instances_world_bounds,
};
use crate::executor::block_on;
use crate::frame::{self, Affine, ToEngine};
use crate::material::{Blend, SkyInputs};
use ow_core::units::Rotator;

/// Validation errors the device reported, in order.
type Errors = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

/// A device with no window: the preferred adapter, else the software fallback, with BCn compression enabled when
/// the adapter offers it (matching `crate::gpu::Gpu::new`).
fn headless() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
    headless_with_bc(true)
}

fn headless_with_bc(enable_bc: bool) -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
    let instance =
        wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .ok()
    .or_else(|| {
        block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            force_fallback_adapter: true,
            ..Default::default()
        }))
        .ok()
    })?;
    let mut required_features = wgpu::Features::empty();
    if enable_bc
        && adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
    }
    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        required_features,
        ..Default::default()
    }))
    .ok()?;
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

/// An invented right triangle in the local YZ plane, its stored normal along -X. `against` gives the index order
/// whose cross product points along +X, against the normal (the order the retired UE5 host's OBJ adapter read in
/// UE3 meshes); otherwise the reverse.
fn triangle(against: bool) -> MeshData {
    let normal = [-1.0, 0.0, 0.0];
    let vertices = [
        [0.0, -50.0, -50.0],
        [0.0, 150.0, -50.0],
        [0.0, -50.0, 150.0],
    ]
    .map(|position| Vertex {
        position,
        normal,
        uv: [0.0, 0.0],
        lightmap_uv: [position[1] / 200.0 + 0.25, position[2] / 200.0 + 0.25],
    })
    .to_vec();
    let indices = if against {
        vec![0, 1, 2]
    } else {
        vec![0, 2, 1]
    };
    MeshData {
        path: "Meshes.Probe".into(),
        vertices,
        indices,
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 3,
        }],
        lightmap_uvs: true,
    }
}

/// One placement of `mesh` 200 uu in front of a camera at the origin facing +X, with `scale3d`.
fn plan(mesh: MeshData, scale3d: [f32; 3], two_sided: bool) -> (DrawPlan, Affine) {
    let affine = frame::Placement::new([200.0, 0.0, 0.0], Rotator::default(), 1.0, scale3d)
        .affine()
        .unwrap();
    let key = BatchKey {
        mesh: 0,
        section: 0,
        material: None,
        lighting: None,
        two_sided,
        mirrored: affine.mirrors(),
    };
    let instances = vec![Instance::new(&affine)];
    let bounds = instances_world_bounds(mesh.local_bounds(), &instances);
    let plan = DrawPlan {
        meshes: vec![mesh],
        slots: Vec::new(),
        lightings: Vec::new(),
        batches: vec![Batch {
            key,
            instances,
            bounds,
        }],
        dynamic_placements: DetMap::new(),
        stats: Default::default(),
    };
    (plan, affine)
}

/// An opaque, lit material slot with `diffuse` candidates.
fn slot(diffuse: Vec<DiffuseCandidate>) -> MaterialSlot {
    MaterialSlot {
        path: "Mats.Probe".into(),
        diffuse,
        constant: None,
        blend: Blend::Opaque,
        unlit: false,
        clip: crate::material::DEFAULT_CLIP,
        sky: None,
        normal_candidates: Vec::new(),
        emissive_candidates: Vec::new(),
        specular_candidates: Vec::new(),
        diffuse_tint: [1.0, 1.0, 1.0],
        emissive_color: [0.0, 0.0, 0.0],
        specular_color: crate::material::DEFAULT_DIELECTRIC_SPECULAR_COLOR,
        specular_power: crate::material::DEFAULT_SPECULAR_POWER,
        snow_overlay: [0.0; 4],
        extra: None,
    }
}

/// Whether the centre pixel shows the (grey, lit) triangle rather than the sky clear colour, which is bluer.
fn drawn_at_centre(device: &wgpu::Device, queue: &wgpu::Queue, plan: &DrawPlan) -> bool {
    let mut none = |_: &str| -> Result<TextureAsset, String> { Err("no texture".into()) };
    let mut r = SceneRenderer::new(
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        plan,
        Lighting::viewer(),
        &mut none,
    )
    .unwrap();
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();
    let rgba = r.capture(device, queue, (32, 32), &vp, [0.0; 3]).unwrap();
    let px = &rgba[(16 * 32 + 16) * 4..][..4];
    (i32::from(px[2]) - i32::from(px[0])).abs() < 8
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn a_known_triangle_renders_with_each_winding() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    // Unmirrored, one-sided: the order against the stored normal is the front face with FRONT_FACE (Ccw).
    let (p, affine) = plan(triangle(true), [1.0; 3], false);
    assert!(!affine.mirrors());
    assert!(
        drawn_at_centre(&device, &queue, &p),
        "the UE3-ordered triangle is culled"
    );
    let (p, _) = plan(triangle(false), [1.0; 3], false);
    assert!(
        !drawn_at_centre(&device, &queue, &p),
        "the reversed triangle is drawn"
    );
    // Mirrored (Scale3D Y = -1; the triangle still faces the camera): drawn with MIRRORED_FRONT_FACE (Cw).
    let (p, affine) = plan(triangle(true), [1.0, -1.0, 1.0], false);
    assert!(affine.mirrors());
    assert!(
        drawn_at_centre(&device, &queue, &p),
        "the mirrored triangle is culled"
    );
    let (p, _) = plan(triangle(false), [1.0, -1.0, 1.0], false);
    assert!(
        !drawn_at_centre(&device, &queue, &p),
        "the reversed mirrored triangle is drawn"
    );
    // Two-sided: both orders are drawn.
    let (p, _) = plan(triangle(false), [1.0; 3], true);
    assert!(
        drawn_at_centre(&device, &queue, &p),
        "the two-sided triangle is culled"
    );
    // And the other front face would have shown the opposite: the test tells the two apart.
    assert_ne!(FRONT_FACE, MIRRORED_FRONT_FACE);
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn world_callback_runs_once_with_or_without_static_instances() {
    let (device, queue, errors) = headless().expect("no adapter, not even the software fallback");
    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("world callback regression"),
        size: wgpu::Extent3d {
            width: 4,
            height: 4,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    let view = target.create_view(&Default::default());
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(4, 4).unwrap();
    for has_static_instances in [false, true] {
        let (mut p, _) = plan(triangle(true), [1.0; 3], true);
        if !has_static_instances {
            p.batches.clear();
        }
        let mut renderer = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            Lighting::viewer(),
            &mut |_| Err("no texture requested by this fixture".into()),
        )
        .unwrap();
        assert_eq!(renderer.instances.is_some(), has_static_instances);
        let mut encoder = device.create_command_encoder(&Default::default());
        let mut calls = 0;
        renderer.encode_with(
            &device,
            &queue,
            &mut encoder,
            &view,
            (4, 4),
            &vp,
            [0.0; 3],
            &mut |_| calls += 1,
        );
        assert_eq!(calls, 1, "static instances: {has_static_instances}");
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
    }
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn the_upload_counts_what_it_sends() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let (mut p, _) = plan(triangle(true), [1.0; 3], false);
    let candidate = |path: &str, priority| DiffuseCandidate {
        path: path.into(),
        priority,
        stub: false,
    };
    // The first material's best candidate does not decode: it falls back to the next. The second has only that one:
    // it is drawn grey, and the failure is not decoded twice.
    p.slots = vec![
        slot(vec![
            candidate("Tex.Broken", 100),
            candidate("Tex.Fine", 90),
        ]),
        slot(vec![candidate("Tex.Broken", 100)]),
    ];
    p.batches[0].key.material = Some(0);
    let mut source = |path: &str| -> Result<TextureAsset, String> {
        if path != "Tex.Fine" {
            return Err("invented failure".into());
        }
        fine_texture()
    };
    let r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        Lighting::viewer(),
        &mut source,
    )
    .unwrap();
    let u = r.upload;
    assert_eq!(
        (u.meshes, u.vertex_bytes, u.index_bytes, u.instance_bytes),
        (1, 120, 12, 176)
    );
    assert_eq!((u.textures, u.textures_failed, u.texture_bytes), (1, 1, 84));
    assert_eq!((u.fallbacks, u.grey_materials), (1, 1));
    // A target format the renderer does not draw into is refused, not drawn wrong.
    let refused = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::R8Unorm,
        &p,
        Lighting::viewer(),
        &mut source,
    );
    assert!(refused.is_err());
    assert_eq!(r.draw_calls(), 1);
    // The same undecodable slot made translucent and drawn: grey would cover what is behind, so it is left out.
    p.slots[1].blend = Blend::Translucent;
    p.batches[0].key.material = Some(1);
    let r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        Lighting::viewer(),
        &mut source,
    )
    .unwrap();
    let u = r.upload;
    assert_eq!(
        (u.grey_materials, u.blended_undecoded, u.skipped_instances),
        (1, 1, 1)
    );
    assert_eq!((r.draw_calls(), r.blended_instances()), (0, 0));
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

/// A 4 x 4 PF_G8 texture with mips 4, 2 and 1, through the `ow-assets` reader (an invented package).
fn fine_texture() -> Result<TextureAsset, String> {
    use ow_package::package::Package;
    use ow_package::testkit::{PackageBuilder, words};
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_G8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[3]));
    for size in [4u32, 2, 1] {
        let bytes = size * size;
        payload.extend(words(&[0, bytes, bytes, 0]));
        payload.extend(vec![100u8; bytes as usize]);
        payload.extend(words(&[size, size]));
    }
    b.add_export(class, "Probe", payload);
    let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
        .map_err(|e| e.to_string())?;
    ow_assets::texture::read_texture(
        &package,
        1,
        4,
        &ow_package::props::NoArrayTypes,
        std::path::Path::new("."),
    )
    .map_err(|e| e.to_string())
}

#[test]
fn the_scenes_lights_set_the_exposure() {
    use crate::lighting::{SceneLights, SkyLight, Sun};
    let mut lights = SceneLights::default();
    assert_eq!(Lighting::from_scene(&lights), Lighting::viewer());
    lights.sun = Some(Sun {
        path: "S".into(),
        level: "L".into(),
        rotation: Rotator::default(),
        color: [1.0, 0.5, 0.5],
        brightness: 4.0,
        tags_at: 0,
        light_guid: None,
    });
    lights.sky = Some(SkyLight {
        path: "K".into(),
        level: "L".into(),
        color: [0.25, 0.5, 1.0],
        brightness: 1.0,
        lower_color: [1.0, 1.0, 1.0],
        lower_brightness: 0.5,
    });
    let l = Lighting::from_scene(&lights);
    assert_eq!(l.sun, [4.0, 2.0, 2.0]);
    // Exposure normalizes raw direct `sun + raw_upper * 0.55` (red: 4 + 0.25 * 0.55 = 4.1375)
    // with the hemisphere SkyLight irradiance calibration so lightmapped meshes stay calibrated.
    assert!((l.exposure - 1.0 / (4.0 + 0.25 * 0.55)).abs() < 1e-6);
    assert_eq!(l.sun_direction, [-1.0, 0.0, 0.0]);
    // Unlightmapped sky/ground GI hemisphere is lifted to at least MIN_SKY_UPPER/LOWER_SUN_RATIO of sun luminance.
    let sun_luma = linear_luma(l.sun);
    assert!(
        linear_luma(l.sky_upper) >= sun_luma * MIN_SKY_UPPER_SUN_RATIO - 1e-4,
        "sky_upper {:?} below GI floor",
        l.sky_upper
    );
    assert!(
        linear_luma(l.sky_lower) >= sun_luma * MIN_SKY_LOWER_SUN_RATIO - 1e-4,
        "sky_lower {:?} below GI floor",
        l.sky_lower
    );
}

#[test]
fn outdoor_gi_hemisphere_lifts_weak_sky_preserves_bright_sky_and_zero_sun() {
    use crate::lighting::{SceneLights, SkyLight, Sun};

    // 1. Sanctuary-like strong sun (brightness 7) + weak direct sky (upper 1.0, lower 0.1):
    //    raw sky*exp was ~0.02 (pitch black on InterpActor garage doors & BSP upper fascia);
    //    calibrated sky*exp lifts shadowed vertical faces cleanly (~0.35-0.44) while keeping exposure exact.
    let mut sanc = SceneLights::default();
    sanc.sun = Some(Sun {
        path: "Sun".into(),
        level: "Sanctuary_Light".into(),
        rotation: Rotator::new(-9342, 24073, 15386),
        color: [1.0, 0.9658, 0.8277],
        brightness: 7.0,
        tags_at: 0,
        light_guid: None,
    });
    sanc.sky = Some(SkyLight {
        path: "Sky".into(),
        level: "Sanctuary_Light".into(),
        color: [0.0987, 0.2428, 0.5542],
        brightness: 1.0,
        lower_color: [0.6320, 0.5234, 0.4479],
        lower_brightness: 0.1,
    });
    let l = Lighting::from_scene(&sanc);
    let expected_exp = 1.0 / (7.0 + 0.0987 * 0.55);
    assert!((l.exposure - expected_exp).abs() < 1e-5, "exp={}", l.exposure);
    let vert_indirect = [0, 1, 2].map(|k| 0.5 * (l.sky_upper[k] + l.sky_lower[k]) * l.exposure);
    let vert_luma = linear_luma(vert_indirect);
    assert!(
        (0.32..=0.45).contains(&vert_luma),
        "expected shadowed vertical indirect luma in 0.32..=0.45, got {vert_luma} ({vert_indirect:?})"
    );
    // Preserves cool sky tint on upper hemisphere (B > R) and warm ground bounce on lower hemisphere (R > B).
    assert!(l.sky_upper[2] > l.sky_upper[0], "upper should stay cool: {:?}", l.sky_upper);
    assert!(l.sky_lower[0] > l.sky_lower[2], "lower should stay warm: {:?}", l.sky_lower);

    // 2. Zero-sun (night/indoor) scene must not inject artificial ambient light.
    let (u_zero, l_zero) = calibrate_outdoor_gi_hemisphere([0.0; 3], [0.02, 0.03, 0.05], [0.01; 3]);
    assert_eq!(u_zero, [0.02, 0.03, 0.05]);
    assert_eq!(l_zero, [0.01; 3]);

    // 3. Already-bright sky above the GI floor stays bit-for-bit untouched.
    let (u_hi, l_hi) = calibrate_outdoor_gi_hemisphere([1.0, 1.0, 1.0], [0.6, 0.7, 0.8], [0.5, 0.45, 0.4]);
    assert_eq!(u_hi, [0.6, 0.7, 0.8]);
    assert_eq!(l_hi, [0.5, 0.45, 0.4]);

    // 4. Non-finite sun returns raw values safely without NaN.
    let (u_nan, l_nan) = calibrate_outdoor_gi_hemisphere([f32::NAN, 1.0, 1.0], [0.1; 3], [0.1; 3]);
    assert_eq!(u_nan, [0.1; 3]);
    assert_eq!(l_nan, [0.1; 3]);
}

/// A 4 x 4 PF_A8R8G8B8 texture of one colour (`bgra` as stored) with its one mip, through the `ow-assets` reader.
fn solid_texture(bgra: [u8; 4]) -> Result<TextureAsset, String> {
    use ow_package::package::Package;
    use ow_package::testkit::{PackageBuilder, words};
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1, 0, 64, 64, 0]));
    for _ in 0..16 {
        payload.extend(bgra);
    }
    payload.extend(words(&[4, 4]));
    b.add_export(class, "Probe", payload);
    let package = Package::from_decoded(Default::default(), "probe".into(), b.build())
        .map_err(|e| e.to_string())?;
    ow_assets::texture::read_texture(
        &package,
        1,
        4,
        &ow_package::props::NoArrayTypes,
        std::path::Path::new("."),
    )
    .map_err(|e| e.to_string())
}

/// The centre pixel of `slots` drawn on two triangles: batch 0 on the first slot at `near` uu, batch 1 (when there is
/// a second slot) at 200 uu, unlit unless the slot says otherwise. Every slot's diffuse is `Tex.<index>` from
/// `colours` (BGRA).
fn centre_of(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slots: Vec<MaterialSlot>,
    near: f32,
    colours: &[[u8; 4]],
) -> [u8; 4] {
    centre_sorted_from(device, queue, slots, near, colours, [0.0; 3])
}

/// [`centre_of`] with the blended instances sorted as seen from `sort_eye` (the camera stays at the origin).
fn centre_sorted_from(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    slots: Vec<MaterialSlot>,
    near: f32,
    colours: &[[u8; 4]],
    sort_eye: [f32; 3],
) -> [u8; 4] {
    let mesh = triangle(true);
    let local_bounds = mesh.local_bounds();
    let mut batches = Vec::new();
    for (i, distance) in [near, 200.0].into_iter().enumerate().take(slots.len()) {
        let affine = frame::Placement::new([distance, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let instances = vec![Instance::new(&affine)];
        let is_sky = slots.get(i).is_some_and(|s| s.sky.is_some());
        let bounds = if is_sky {
            None
        } else {
            instances_world_bounds(local_bounds, &instances)
        };
        batches.push(Batch {
            key: BatchKey {
                mesh: 0,
                section: 0,
                material: Some(u32::try_from(i).unwrap()),
                lighting: None,
                two_sided: true,
                mirrored: false,
            },
            instances,
            bounds,
        });
    }
    let plan = DrawPlan {
        meshes: vec![mesh],
        slots,
        lightings: Vec::new(),
        batches,
        dynamic_placements: DetMap::new(),
        stats: Default::default(),
    };
    let colours = colours.to_vec();
    let mut source = |path: &str| -> Result<TextureAsset, String> {
        let index: usize = path
            .trim_start_matches("Tex.")
            .parse()
            .map_err(|_| "a path")?;
        solid_texture(colours[index])
    };
    let mut r = SceneRenderer::new(
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        Lighting::viewer(),
        &mut source,
    )
    .unwrap();
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();
    let rgba = r.capture(device, queue, (32, 32), &vp, sort_eye).unwrap();
    let px = &rgba[(16 * 32 + 16) * 4..][..4];
    [px[0], px[1], px[2], px[3]]
}

fn unlit(texture: usize, blend: Blend) -> MaterialSlot {
    let mut s = slot(vec![DiffuseCandidate {
        path: format!("Tex.{texture}"),
        priority: 100,
        stub: false,
    }]);
    s.unlit = true;
    s.blend = blend;
    s
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn blend_modes_draw_as_their_material_says() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    // BGRA as stored: red with alpha 0, red opaque, white at half alpha, mid grey opaque, red at half alpha.
    let colours = [
        [0, 0, 255, 0],
        [0, 0, 255, 255],
        [255, 255, 255, 128],
        [128, 128, 128, 255],
        [0, 0, 255, 128],
    ];
    let clear = centre_of(&device, &queue, vec![], 200.0, &colours);
    // Masked: alpha 0 under the clip value is discarded, alpha 255 is drawn.
    assert_eq!(
        centre_of(
            &device,
            &queue,
            vec![unlit(0, Blend::Masked)],
            200.0,
            &colours
        ),
        clear
    );
    assert_eq!(
        centre_of(
            &device,
            &queue,
            vec![unlit(1, Blend::Masked)],
            200.0,
            &colours
        ),
        [255, 0, 0, 255]
    );
    // Translucent: white at half alpha over the sky lands between the two.
    let half = centre_of(
        &device,
        &queue,
        vec![unlit(2, Blend::Translucent)],
        200.0,
        &colours,
    );
    assert!(
        half[0] > clear[0] && half[0] < 255,
        "{half:?} over {clear:?}"
    );
    // Translucent over a diffuse with alpha 255 everywhere: its opacity is the graph's, unknown, so it is not drawn.
    assert_eq!(
        centre_of(
            &device,
            &queue,
            vec![unlit(1, Blend::Translucent)],
            200.0,
            &colours
        ),
        clear
    );
    // Additive: the red adds to what is behind (red channel full, blue kept from the sky).
    let added = centre_of(
        &device,
        &queue,
        vec![unlit(1, Blend::Additive)],
        200.0,
        &colours,
    );
    assert_eq!((added[0], added[2]), (255, clear[2]));
    // Modulate: grey at 100 uu multiplies the opaque red at 200 behind it: red dimmed, green and blue stay 0.
    let modulated = centre_of(
        &device,
        &queue,
        vec![unlit(3, Blend::Modulate), unlit(1, Blend::Opaque)],
        100.0,
        &colours,
    );
    assert!(
        modulated[0] > 0 && modulated[0] < 255 && modulated[1] == 0 && modulated[2] == 0,
        "{modulated:?}"
    );
    // Translucent surfaces write no depth. Sorted from an eye at x 1000, the white one at 100 uu (nearer the camera)
    // is drawn before the red one at 200 uu; the red one still shows through it.
    let near_only = centre_of(
        &device,
        &queue,
        vec![unlit(2, Blend::Translucent)],
        100.0,
        &colours,
    );
    let both = centre_sorted_from(
        &device,
        &queue,
        vec![unlit(2, Blend::Translucent), unlit(4, Blend::Translucent)],
        100.0,
        &colours,
        [1000.0, 0.0, 0.0],
    );
    assert!(
        both[0] > near_only[0] && both[1] < near_only[1],
        "{both:?} against the near one alone {near_only:?}"
    );
    // The sky: drawn first with no depth test, so a farther opaque triangle covers it.
    let mut sky = unlit(1, Blend::Opaque);
    sky.sky = Some(SkyInputs {
        strip: "Tex.1".into(),
        clouds: "Tex.1".into(),
        time_of_day: 0.0,
        sky_brightness: 1.0,
        cloud_brightness: 1.0,
        cloud_cap_opacity: 0.0,
    });
    assert_eq!(
        centre_of(&device, &queue, vec![sky.clone()], 200.0, &colours),
        [255, 0, 0, 255]
    );
    let covered = centre_of(
        &device,
        &queue,
        vec![sky, unlit(2, Blend::Opaque)],
        100.0,
        &colours,
    );
    assert_eq!(covered, [255, 255, 255, 255]);
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn captures_convert_rgba_and_bgra_only() {
    assert_eq!(
        capture_order(wgpu::TextureFormat::Rgba8UnormSrgb),
        Some(false)
    );
    assert_eq!(capture_order(wgpu::TextureFormat::Bgra8Unorm), Some(true));
    assert_eq!(capture_order(wgpu::TextureFormat::Rgba16Float), None);
}

#[test]
fn a_mip_chain_stops_where_the_sizes_stop_halving() {
    let mut t = fine_texture().unwrap();
    assert_eq!(mip_chain(&t, 8192), [0, 1, 2]);
    assert_eq!(mip_chain(&t, 2), [1, 2]);
    t.mips.remove(1);
    assert_eq!(mip_chain(&t, 8192), [0]);
}

#[test]
fn the_report_quantiles_use_the_nearest_rank() {
    let mut r = DrawReport::default();
    assert_eq!(r.quantile(0.5), None);
    r.intervals = (1..=20).rev().map(Duration::from_millis).collect();
    assert_eq!(r.quantile(0.5), Some(Duration::from_millis(10)));
    assert_eq!(r.quantile(0.95), Some(Duration::from_millis(19)));
    assert_eq!(r.quantile(1.0), Some(Duration::from_millis(20)));
}

/// The centre pixel of the triangle 200 uu ahead, two-sided, its material lit and white, with `light` and the
/// lighting slot `slot`; every `Tex.<n>` (diffuse or lighting) is the solid BGRA colour `colours[n]`.
fn lit_centre(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    light: crate::draw::InstanceLight,
    slot: crate::draw::LightingSlot,
    lighting: Lighting,
    colours: &[[u8; 4]],
) -> [u8; 4] {
    lit_centre_with_upload(device, queue, light, slot, lighting, colours).0
}

/// [`lit_centre`], with what the upload counted. A `Tex.<n>` past `colours` does not decode.
fn lit_centre_with_upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    light: crate::draw::InstanceLight,
    slot: crate::draw::LightingSlot,
    lighting: Lighting,
    colours: &[[u8; 4]],
) -> ([u8; 4], UploadStats) {
    let (mut p, _) = plan(triangle(true), [1.0; 3], true);
    p.slots = vec![slot_of("Tex.0")];
    p.lightings = vec![slot];
    p.batches[0].key.material = Some(0);
    p.batches[0].key.lighting = Some(0);
    p.batches[0].instances[0].light = light;
    let colours = colours.to_vec();
    let mut source = |path: &str| -> Result<TextureAsset, String> {
        let index: usize = path
            .trim_start_matches("Tex.")
            .parse()
            .map_err(|_| "a path")?;
        let colour = colours.get(index).ok_or("an invented decode failure")?;
        solid_texture(*colour)
    };
    let mut r = SceneRenderer::new(
        device,
        queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        lighting,
        &mut source,
    )
    .unwrap();
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();
    let rgba = r.capture(device, queue, (32, 32), &vp, [0.0; 3]).unwrap();
    let px = &rgba[(16 * 32 + 16) * 4..][..4];
    ([px[0], px[1], px[2], px[3]], r.upload)
}

/// A lit opaque slot whose diffuse is `path`.
fn slot_of(path: &str) -> MaterialSlot {
    slot(vec![DiffuseCandidate {
        path: path.into(),
        priority: 100,
        stub: false,
    }])
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn light_maps_and_shadow_maps_light_the_surface_as_the_fit_says() {
    use crate::draw::{InstanceLight, LightMode, LightingSlot, ShadowMode};
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    // BGRA: white, mid grey, black, the shadow atlas's lit texel, its shadowed texel.
    let colours = [
        [255, 255, 255, 255],
        [128, 128, 128, 255],
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [0, 0, 0, 255],
    ];
    // No sky, no sun: only what the light map gives, times exposure 1. Linear 128/255 is sRGB 188 on the target.
    let dark = Lighting {
        sun_direction: [-1.0, 0.0, 0.0],
        sun: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };
    let near =
        |px: [u8; 4], want: [u8; 3]| px[..3].iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 3);
    let rect = [1.0, 1.0, 0.0, 0.0];
    let atlas = |c0: usize, c1: usize| LightingSlot {
        textures: [Some(format!("Tex.{c0}")), Some(format!("Tex.{c1}"))],
        ..Default::default()
    };
    let mut light = InstanceLight {
        mode: LightMode::Texture,
        lightmap_rect: rect,
        scales: [[1.0; 3], [0.0; 3]],
        ..Default::default()
    };
    // Coefficient 0 at scale 1.
    let px = lit_centre(&device, &queue, light, atlas(1, 2), dark, &colours);
    assert!(near(px, [188, 188, 188]), "{px:?}");
    // Coefficient 1 at scale 0.5: linear 0.251, sRGB 137.
    light.scales = [[1.0; 3], [0.5; 3]];
    let px = lit_centre(&device, &queue, light, atlas(2, 1), dark, &colours);
    assert!(near(px, [137, 137, 137]), "{px:?}");
    // Without the light map (mode none), the same zero sky leaves the surface black.
    light.mode = LightMode::None;
    let px = lit_centre(&device, &queue, light, atlas(1, 1), dark, &colours);
    assert!(near(px, [0, 0, 0]), "{px:?}");
    // Per-vertex samples: B G R A, coefficient 0 red 128.
    let vertex = LightingSlot {
        samples: Some(vec![[0, 0, 128, 0, 0, 0, 0, 0]; 3]),
        ..Default::default()
    };
    light.mode = LightMode::Vertex;
    light.scales = [[1.0; 3], [1.0; 3]];
    let px = lit_centre(&device, &queue, light, vertex, dark, &colours);
    assert!(near(px, [188, 0, 0]), "{px:?}");
    // The sun at full incidence (the triangle faces -X), half strength: a distance-field texel of 255 lets it
    // through, one of 0 shadows it.
    let sunny = Lighting {
        sun: [0.502; 3],
        ..dark
    };
    let shadowed = |texel: usize| LightingSlot {
        textures: [Some("Tex.2".into()), Some("Tex.2".into())],
        shadow: Some(format!("Tex.{texel}")),
        samples: None,
        override_colors: None,
        shadow_1d: None,
    };
    let light = InstanceLight {
        mode: LightMode::Texture,
        lightmap_rect: rect,
        shadow: ShadowMode::DistanceField,
        shadow_rect: rect,
        ..Default::default()
    };
    let px = lit_centre(&device, &queue, light, shadowed(3), sunny, &colours);
    assert!(near(px, [188, 188, 188]), "{px:?}");
    let px = lit_centre(&device, &queue, light, shadowed(4), sunny, &colours);
    assert!(near(px, [0, 0, 0]), "{px:?}");
    // Review r1 of PR #365: a lighting texture that does not decode (Tex.9) is counted, and the instance is drawn
    // without its light map: the sky term (0.502 here, no sun) gives 188, where the black stand-in drawn as a light
    // map would give 0.
    let broken = LightingSlot {
        textures: [Some("Tex.9".into()), Some("Tex.2".into())],
        shadow: Some("Tex.3".into()),
        samples: None,
        override_colors: None,
        shadow_1d: None,
    };
    let sky = Lighting {
        sky_upper: [0.502; 3],
        sky_lower: [0.502; 3],
        ..dark
    };
    let (px, upload) = lit_centre_with_upload(&device, &queue, light, broken, sky, &colours);
    assert_eq!((upload.lightings, upload.lighting_failed), (1, 1));
    assert!(near(px, [188, 188, 188]), "{px:?}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn pack_dynamic_lights_validates_bounds_and_packs_header() {
    use crate::lighting::DynamicLight;
    let lights = vec![
        DynamicLight::point("P.1", [10.0, 20.0, 30.0], [1.0, 0.5, 0.25], 2.0, 200.0),
        DynamicLight::spot(
            "S.1",
            [1.0, 2.0, 3.0],
            [0.0, 3.0, 0.0],
            [0.2, 0.8, 1.0],
            3.0,
            500.0,
            15.0,
            45.0,
        ),
        // Invalid lights skipped cleanly.
        DynamicLight::point("P.Bad", [f32::NAN, 0.0, 0.0], [1.0; 3], 1.0, 200.0),
        DynamicLight::spot("S.BadCone", [0.0; 3], [1.0, 0.0, 0.0], [1.0; 3], 1.0, 200.0, 50.0, 30.0),
    ];
    let (bytes, active) = pack_dynamic_lights(&lights);
    assert_eq!(bytes.len(), LIGHTS_BUFFER_BYTES as usize);
    assert_eq!(active, 2);
    let count = u32::from_le_bytes(bytes[0..4].try_into().unwrap());
    assert_eq!(count, 2);
    // Highest score first: S.1 (3.0 * 500 = 1500) before P.1 (2.0 * 200 = 400).
    let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
    // Light 0 (S.1): kind == 1.0, normalized direction == (0, 1, 0), cos(45 deg) ~= 0.7071
    assert_eq!(read_f32(16 + 28), 1.0);
    assert!((read_f32(16 + 36) - 1.0).abs() < 1e-5);
    assert!((read_f32(16 + 44) - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-4);
    // Light 1 (P.1): pos == (10, 20, 30), inv_radius == 1/200, kind == 0.0
    let l1 = 16 + GPU_LIGHT_BYTES;
    assert_eq!(read_f32(l1), 10.0);
    assert!((read_f32(l1 + 12) - 0.005).abs() < 1e-6);
    assert_eq!(read_f32(l1 + 28), 0.0);
}

#[test]
fn fog_params_sanitize_and_convert_to_terrain_and_bsp() {
    let bad = FogParams::linear([f32::NAN, -1.0, 0.5], -100.0, -200.0, 3.0).sanitized();
    assert!(bad.color.iter().all(|c| c.is_finite() && *c >= 0.0));
    assert!(bad.start >= 0.0 && bad.end >= bad.start);
    assert!((0.0..=1.0).contains(&bad.max_opacity));

    let fog = FogParams::linear([0.3, 0.5, 0.7], 2_000.0, 18_000.0, 0.55);
    let lighting = Lighting::viewer().with_fog(fog);
    let t = lighting.to_terrain_uniform();
    assert_eq!(t.fog_color, fog.color);
    assert_eq!((t.fog_start, t.fog_end, t.fog_max_opacity), (fog.start, fog.end, fog.max_opacity));
    let b = lighting.to_bsp_uniform();
    assert_eq!(b.fog.color, fog.color);
    assert_eq!((b.fog.start, b.fog.end, b.fog.density), (fog.start, fog.end, fog.max_opacity));
}

#[test]
fn material_bytes_applies_diffuse_tint_without_double_tinting_constant() {
    let read_f32 = |bytes: &[u8], idx: usize| {
        f32::from_le_bytes(bytes[idx * 4..idx * 4 + 4].try_into().unwrap())
    };
    let mut textured = slot_of("Tex.0");
    textured.diffuse_tint = [0.25, 0.5, 0.75];
    let tb = material_bytes(Some(&textured), Pass::Opaque, 1.0, [0.1, 0.2, 0.3], false);
    assert_eq!(tb.len(), MATERIAL_BYTES as usize);
    assert_eq!([read_f32(&tb, 0), read_f32(&tb, 1), read_f32(&tb, 2)], [0.25, 0.5, 0.75]);
    assert_eq!(read_f32(&tb, 14), 1.0);
    assert_eq!(read_f32(&tb, 15), DEFAULT_RIM_STRENGTH);
    assert_eq!([read_f32(&tb, 16), read_f32(&tb, 17), read_f32(&tb, 18)], [0.1, 0.2, 0.3]);
    assert_eq!(read_f32(&tb, 19), 0.0);
    assert_eq!(
        [read_f32(&tb, 20), read_f32(&tb, 21), read_f32(&tb, 22), read_f32(&tb, 23)],
        [0.12, 0.12, 0.12, 24.0]
    );

    // Constant slot uses constant colour directly without multiplying diffuse_tint twice.
    let mut constant = slot(Vec::new());
    constant.constant = Some([0.4, 0.6, 0.8]);
    constant.diffuse_tint = [0.4, 0.6, 0.8];
    let cb = material_bytes(Some(&constant), Pass::Opaque, 0.0, [0.0; 3], true);
    assert_eq!([read_f32(&cb, 0), read_f32(&cb, 1), read_f32(&cb, 2)], [0.4, 0.6, 0.8]);
    assert_eq!(read_f32(&cb, 19), 1.0);

    // Sky pass forces normal strength, rim strength, emissive, and specular to zero.
    let sb = material_bytes(Some(&textured), Pass::Sky, 1.0, [2.0, 2.0, 2.0], true);
    assert_eq!(read_f32(&sb, 14), 0.0);
    assert_eq!(read_f32(&sb, 15), 0.0);
    assert_eq!([read_f32(&sb, 16), read_f32(&sb, 17), read_f32(&sb, 18)], [0.0, 0.0, 0.0]);
    assert_eq!(read_f32(&sb, 19), 0.0);
    assert_eq!([read_f32(&sb, 20), read_f32(&sb, 21), read_f32(&sb, 22)], [0.0, 0.0, 0.0]);
    assert_eq!([read_f32(&sb, 24), read_f32(&sb, 25), read_f32(&sb, 26), read_f32(&sb, 27)], [0.0; 4]);

    // Snow overlay packs cleanly into floats 24..28, clamps coverage into [0, 2], sanitizes NaN, and zeroes on Sky/unlit.
    let mut snowy = slot_of("Tex.Snow");
    snowy.snow_overlay = [0.64, 0.68, 0.72, 3.5];
    let snow_b = material_bytes(Some(&snowy), Pass::Opaque, 0.0, [0.0; 3], false);
    assert_eq!(
        [read_f32(&snow_b, 24), read_f32(&snow_b, 25), read_f32(&snow_b, 26), read_f32(&snow_b, 27)],
        [0.64, 0.68, 0.72, 2.0]
    );
    let snow_sky = material_bytes(Some(&snowy), Pass::Sky, 0.0, [0.0; 3], false);
    assert_eq!(
        [read_f32(&snow_sky, 24), read_f32(&snow_sky, 25), read_f32(&snow_sky, 26), read_f32(&snow_sky, 27)],
        [0.0; 4]
    );
    snowy.snow_overlay = [f32::NAN, 0.5, 0.5, -1.0];
    let snow_bad = material_bytes(Some(&snowy), Pass::Opaque, 0.0, [0.0; 3], false);
    assert_eq!(
        [read_f32(&snow_bad, 24), read_f32(&snow_bad, 25), read_f32(&snow_bad, 26), read_f32(&snow_bad, 27)],
        [0.0; 4]
    );
}

#[test]
fn height_fog_math_handles_horizontal_upward_downward_and_non_finite_rays() {
    let fog = FogParams::height_fog([0.3, 0.5, 0.7], 1_000.0, 0.000_2, 2_000.0, 0.000_4, 0.75, 0.45);
    // Closer than StartDistance -> zero fog.
    assert_eq!(fog.eval_height_fog_factor(2_000.0, 2_000.0, 500.0), 0.0);
    assert_eq!(fog.eval_height_fog_factor(2_000.0, 2_000.0, 1_000.0), 0.0);

    // Horizontal ray (dz == 0) must stay finite and match 1 - exp(-density * d_eff) at reference height.
    let horiz = fog.eval_height_fog_factor(2_000.0, 2_000.0, 6_000.0);
    let expected_horiz = (1.0 - ow_core::num::exp_f64(-0.000_2 * 5_000.0)) as f32;
    assert!(horiz.is_finite() && (horiz - expected_horiz).abs() < 1e-4, "horiz={horiz} expected={expected_horiz}");

    // Upward ray (higher Z, thinner air) has strictly less fog than horizontal; downward ray has strictly more.
    let upward = fog.eval_height_fog_factor(2_000.0, 6_000.0, 6_000.0);
    let downward = fog.eval_height_fog_factor(2_000.0, -1_000.0, 6_000.0);
    assert!(upward > 0.0 && upward < horiz, "upward={upward} horiz={horiz}");
    assert!(downward > horiz && downward <= fog.max_opacity, "downward={downward} horiz={horiz}");

    // Extreme distance clamps cleanly to max_opacity.
    let far = fog.eval_height_fog_factor(2_000.0, 2_000.0, 500_000.0);
    assert!((far - fog.max_opacity).abs() < 1e-5, "far={far}");

    // Non-finite inputs must never produce NaN or Inf.
    assert_eq!(fog.eval_height_fog_factor(f32::NAN, 0.0, 5_000.0), 0.0);
    assert_eq!(fog.eval_height_fog_factor(0.0, f32::INFINITY, 5_000.0), 0.0);
    assert_eq!(fog.eval_height_fog_factor(0.0, 0.0, f32::NEG_INFINITY), 0.0);

    // FogParams::from_scene propagates height fog fields to Terrain and BSP uniforms.
    let mut lights = crate::lighting::SceneLights::default();
    lights.sun = Some(crate::lighting::Sun {
        path: "Sun".into(),
        level: "L".into(),
        rotation: Rotator::new(-8192, 0, 0),
        color: [1.0, 0.95, 0.85],
        brightness: 4.0,
        tags_at: 0,
        light_guid: None,
    });
    let scene_lighting = Lighting::from_scene(&lights);
    assert!(scene_lighting.fog.density > 0.0);
    assert!(scene_lighting.fog.inscatter_strength > 0.0);
    let t = scene_lighting.to_terrain_uniform();
    assert_eq!(t.fog_density, scene_lighting.fog.density);
    assert_eq!(t.fog_height, scene_lighting.fog.height);
    assert_eq!(t.fog_height_falloff, scene_lighting.fog.height_falloff);
    assert_eq!(t.fog_inscatter_strength, scene_lighting.fog.inscatter_strength);
    let b = scene_lighting.to_bsp_uniform();
    assert_eq!(b.fog.exp_density, scene_lighting.fog.density);
    assert_eq!(b.fog.height, scene_lighting.fog.height);
    assert_eq!(b.fog.height_falloff, scene_lighting.fog.height_falloff);
    assert_eq!(b.fog.inscatter_strength, scene_lighting.fog.inscatter_strength);

    // Finite HeightFog.height from the level takes precedence over DEFAULT_FOG_HEIGHT; non-finite falls back.
    lights.height_fog = Some(crate::lighting::HeightFog {
        path: "HeightFog_0".into(),
        level: "L".into(),
        height: 4_321.25,
        color: [0.4, 0.6, 0.9],
        brightness: 0.5,
        density: 7e-6,
        start_distance: 5_000.0,
        extinction_distance: 10_000_000.0,
        ..Default::default()
    });
    let from_hf = FogParams::from_scene(&lights, 1.0);
    assert_eq!(from_hf.height, 4_321.25);

    lights.height_fog.as_mut().unwrap().height = f32::NAN;
    let from_nan_hf = FogParams::from_scene(&lights, 1.0);
    assert_eq!(from_nan_hf.height, DEFAULT_FOG_HEIGHT);
}

/// A 2-triangle quad in the local YZ plane facing -X with non-degenerate UVs so screen-space cotangent frames
/// have clean dpdx/dpdy and duv/dx, duv/dy derivatives.
fn uv_quad(y0: f32, y1: f32, z0: f32, z1: f32, degenerate_uv: bool) -> MeshData {
    let normal = [-1.0, 0.0, 0.0];
    let uv = |u: f32, v: f32| if degenerate_uv { [0.0, 0.0] } else { [u, v] };
    let vertices = vec![
        Vertex { position: [0.0, y0, z0], normal, uv: uv(0.0, 0.0), lightmap_uv: [0.0, 0.0] },
        Vertex { position: [0.0, y1, z0], normal, uv: uv(1.0, 0.0), lightmap_uv: [1.0, 0.0] },
        Vertex { position: [0.0, y1, z1], normal, uv: uv(1.0, 1.0), lightmap_uv: [1.0, 1.0] },
        Vertex { position: [0.0, y0, z1], normal, uv: uv(0.0, 1.0), lightmap_uv: [0.0, 1.0] },
    ];
    MeshData {
        path: "Meshes.UvQuad".into(),
        vertices,
        indices: vec![0, 1, 2, 0, 2, 3],
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 6,
        }],
        lightmap_uvs: true,
    }
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn pbr_normals_tint_emissive_fog_dynamic_lights_and_terrain_bsp_co_render() {
    use crate::bsp_draw::BspRenderer;
    use crate::lighting::DynamicLight;
    use crate::terrain_draw::TerrainRenderer;

    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(48, 48).unwrap();
    let sample_px = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
        let off = (y * 48 + x) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };

    // BGRA texels: 0 = white, 1 = black, 2 = blue, 3 = tilted normal (+X tangent = (255, 128, 128) RGBA -> BGRA (128, 128, 255, 255)), 4 = red
    let colours: [[u8; 4]; 5] = [
        [255, 255, 255, 255],
        [0, 0, 0, 255],
        [255, 0, 0, 255],
        [128, 128, 255, 255],
        [0, 0, 255, 255],
    ];
    let make_source = || {
        move |path: &str| -> Result<TextureAsset, String> {
            let idx: usize = path
                .trim_start_matches("Tex.")
                .parse()
                .map_err(|_| "unknown tex".to_string())?;
            solid_texture(colours[idx])
        }
    };

    // 1. Diffuse tint: unlit white diffuse multiplied by [1.0, 0.25, 0.0] -> bright red, low-mid green, zero blue.
    {
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        let mut s = unlit(0, Blend::Opaque);
        s.diffuse_tint = [1.0, 0.25, 0.0];
        p.slots = vec![s];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            Lighting::viewer(),
            &mut src,
        )
        .unwrap();
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let px = sample_px(&rgba, 24, 24);
        assert!(px[0] > 240 && px[1] > 100 && px[1] < 160 && px[2] == 0, "diffuse tint: {px:?}");
    }

    // 2. Tangent-space normal map perturbation + degenerate-UV NaN guard:
    //    Quad faces -X, sun comes strictly from +Y (dot(geom_n, sun) == 0).
    let grazing_sun = Lighting {
        sun_direction: [0.0, 1.0, 0.0],
        sun: [1.0, 1.0, 1.0],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };
    let render_normal_case = |with_normal: bool, degenerate_uv: bool| -> ([u8; 4], usize) {
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, degenerate_uv), [1.0; 3], true);
        let mut s = slot_of("Tex.0");
        if with_normal {
            s.normal_candidates = vec![DiffuseCandidate {
                path: "Tex.3".into(),
                priority: 100,
                stub: false,
            }];
        }
        p.slots = vec![s];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            grazing_sun,
            &mut src,
        )
        .unwrap();
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        (sample_px(&rgba, 24, 24), r.upload.normal_maps)
    };
    let (flat_px, flat_nrms) = render_normal_case(false, false);
    let (bumped_px, bumped_nrms) = render_normal_case(true, false);
    let (degen_px, _) = render_normal_case(true, true);
    assert_eq!(flat_nrms, 0);
    assert_eq!(bumped_nrms, 1);
    assert!(flat_px[0] <= 2, "unbumped grazing quad should be dark: {flat_px:?}");
    assert!(
        bumped_px[0] > 100,
        "tangent-space normal map should tilt normal toward +Y sun: {bumped_px:?}"
    );
    assert!(degen_px[0] <= 2, "degenerate UV guard falls back cleanly to geometric normal: {degen_px:?}");

    // 3. Emissive glow (constant white fallback AND textured emissive) in a dark scene:
    let dark = Lighting {
        sun_direction: [-1.0, 0.0, 0.0],
        sun: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };
    {
        // Emissive colour with no emissive texture -> 1x1 white fallback glows bright green.
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        let mut s = slot_of("Tex.0");
        s.emissive_color = [0.0, 1.5, 0.0];
        p.slots = vec![s];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            dark,
            &mut src,
        )
        .unwrap();
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let px = sample_px(&rgba, 24, 24);
        assert!(px[0] == 0 && px[1] > 200 && px[2] == 0, "emissive colour fallback: {px:?}");

        // Textured emissive (Tex.2 = blue) with emissive_color = [1, 1, 1].
        let mut s2 = slot_of("Tex.1");
        s2.emissive_candidates = vec![DiffuseCandidate {
            path: "Tex.2".into(),
            priority: 100,
            stub: false,
        }];
        s2.emissive_color = [1.0, 1.0, 1.0];
        p.slots = vec![s2];
        let mut src2 = make_source();
        let mut r2 = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            dark,
            &mut src2,
        )
        .unwrap();
        assert_eq!(r2.upload.emissive_maps, 1);
        let rgba2 = r2.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let px2 = sample_px(&rgba2, 24, 24);
        assert!(px2[0] == 0 && px2[1] == 0 && px2[2] > 200, "textured emissive: {px2:?}");
    }

    // 4. Distance fog applied to opaque world geometry AND bypassed on sky dome:
    {
        let foggy = dark.with_fog(FogParams::linear([0.2, 0.5, 0.8], 50.0, 200.0, 1.0));
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        p.slots = vec![slot_of("Tex.1")];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            foggy,
            &mut src,
        )
        .unwrap();
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let px = sample_px(&rgba, 24, 24);
        assert!(
            px[2] > px[1] && px[1] > px[0] && px[2] > 200,
            "opaque world surface at fog_end should blend to blue-ish fog: {px:?}"
        );

        // Sky dome (red strip Tex.4) under identical fog must bypass distance fog completely.
        let mut sky_slot = unlit(4, Blend::Opaque);
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.4".into(),
            clouds: "Tex.1".into(),
            time_of_day: 0.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 0.0,
        });
        p.slots = vec![sky_slot];
        let mut src_sky = make_source();
        let mut r_sky = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            foggy,
            &mut src_sky,
        )
        .unwrap();
        let rgba_sky = r_sky.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let px_sky = sample_px(&rgba_sky, 24, 24);
        assert_eq!(px_sky, [255, 0, 0, 255], "sky dome must bypass distance fog");
    }

    // 5. Dynamic point & spot lights in a dark scene:
    {
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        p.slots = vec![slot_of("Tex.0")];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            dark,
            &mut src,
        )
        .unwrap();
        let px_none = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
        assert_eq!(px_none[..3], [0, 0, 0]);

        // Red point light in front of the -X facing quad.
        r.set_dynamic_lights(
            &queue,
            &[DynamicLight::point("Pt.Red", [120.0, 0.0, 0.0], [1.0, 0.0, 0.0], 2.0, 400.0)],
        );
        assert_eq!(r.dynamic_light_count(), 1);
        let px_pt = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
        assert!(px_pt[0] > 140 && px_pt[1] == 0 && px_pt[2] == 0, "point light: {px_pt:?}");

        // Green spot light aimed +X (onto the quad) vs -X (away from the quad).
        r.set_dynamic_lights(
            &queue,
            &[DynamicLight::spot(
                "Spot.On",
                [120.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                2.0,
                400.0,
                15.0,
                40.0,
            )],
        );
        let px_spot_on = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
        assert!(px_spot_on[1] > 140 && px_spot_on[0] == 0 && px_spot_on[2] == 0, "spot on: {px_spot_on:?}");

        r.set_dynamic_lights(
            &queue,
            &[DynamicLight::spot(
                "Spot.Away",
                [120.0, 0.0, 0.0],
                [-1.0, 0.0, 0.0],
                [0.0, 1.0, 0.0],
                2.0,
                400.0,
                15.0,
                40.0,
            )],
        );
        let px_spot_off = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
        assert_eq!(px_spot_off[..3], [0, 0, 0], "spot aimed away must not light surface");
    }

    // 6. Static mesh (left) + TerrainRenderer (center) + BspRenderer (right) co-rendering in one pass:
    {
        use ow_assets::bsp::{BspBatchOptions, ModelPrefixPolicy, build_surface_batches, decode_model_native};
        use ow_assets::terrain::{TERRAIN_PREFIX, decode_terrain_mesh};
        use ow_package::package::Package;
        use ow_package::testkit::PackageBuilder;

        // Left: red static mesh at x = 200, y in [-140, -50], z in [-60, 60].
        let (mut p, _) = plan(uv_quad(-140.0, -50.0, -60.0, 60.0, false), [1.0; 3], true);
        p.slots = vec![unlit(4, Blend::Opaque)];
        p.batches[0].key.material = Some(0);
        let mut src = make_source();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            Lighting::viewer(),
            &mut src,
        )
        .unwrap();

        // Center: green terrain mesh decoded end-to-end via ow_assets::terrain::decode_terrain_mesh,
        // pitched vertically at x = 200, y in [-40, 40], z in [-60, 60] (or flat ground viewed from above).
        // Keep the camera looking along +X from (0,0,0) and place a 1x1 patch rotated so it faces -X at x=200.
        let terrain_mesh = {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let cls_terrain = b.add_import("Engine", "Class", 0, "Terrain");
            let tref = b.add_export(cls_terrain, "Terrain_CoRender", Vec::new());
            let mut payload = vec![0u8; TERRAIN_PREFIX];
            payload.extend(b.int_tag("NumPatchesX", 1));
            payload.extend(b.int_tag("NumPatchesY", 1));
            // Pitch +90 deg (+16384): local +X -> world +Z, local +Y -> world +Y, local +Z -> world -X.
            // Origin at [200, -40, -60], scale [120, 80, 1] => X=200, Y in [-40, 40], Z in [-60, 60], front normal -X.
            let loc: Vec<u8> = [200.0f32, -40.0, -60.0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let rot: Vec<u8> = [16384i32, 0, 0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            let scale: Vec<u8> = [120.0f32, 80.0, 1.0]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            payload.extend(b.struct_tag("Location", "Vector", &loc));
            payload.extend(b.struct_tag("Rotation", "Rotator", &rot));
            payload.extend(b.struct_tag("DrawScale3D", "Vector", &scale));
            payload.extend(b.none());
            // Height grid: 2x2 samples at midpoint 32768.
            payload.extend(4u32.to_le_bytes());
            for _ in 0..4 {
                payload.extend(32768u16.to_le_bytes());
            }
            // InfoData: 2x2 zeros (no holes).
            payload.extend(4u32.to_le_bytes());
            payload.extend([0u8; 4]);
            b.set_payload(tref, payload);
            let pkg = Package::from_decoded(Default::default(), "co_terrain".into(), b.build()).unwrap();
            let mut mesh = decode_terrain_mesh(&pkg, tref).unwrap();
            if let Some(layer) = mesh.layers.first_mut() {
                layer.diffuse_texture_path = Some("Tex.Green".into());
            }
            mesh
        };
        let mut green_tex = |_: &str| solid_texture([0, 255, 0, 255]);
        let terrain = TerrainRenderer::from_meshes(
            &device,
            &queue,
            r.scene_color_format(),
            &[terrain_mesh],
            &mut green_tex,
        )
        .unwrap();
        r.set_terrain(Some(terrain));

        // Right: blue BSP quad decoded end-to-end via ow_assets::bsp::decode_model_native + build_surface_batches
        // at x = 200, y in [50, 140], z in [-60, 60] facing -X.
        let bsp_batches = {
            let f32s = |vs: &[f32]| -> Vec<u8> { vs.iter().flat_map(|v| v.to_le_bytes()).collect() };
            let i32s = |vs: &[i32]| -> Vec<u8> { vs.iter().flat_map(|v| v.to_le_bytes()).collect() };
            let u32s = |vs: &[u32]| -> Vec<u8> { vs.iter().flat_map(|v| v.to_le_bytes()).collect() };
            let bulk = |stride: u32, rows: &[Vec<u8>]| -> Vec<u8> {
                let mut out = u32s(&[stride, rows.len() as u32]);
                for row in rows {
                    out.extend_from_slice(row);
                }
                out
            };
            let plane = [-1.0f32, 0.0, 0.0, -200.0];
            let pts = [
                [200.0f32, 50.0, -60.0],
                [200.0, 50.0, 60.0],
                [200.0, 140.0, 60.0],
                [200.0, 140.0, -60.0],
            ];
            let mut raw = vec![0u8; 28];
            raw.extend_from_slice(&bulk(
                12,
                &[f32s(&[-1.0, 0.0, 0.0]), f32s(&[0.0, 1.0, 0.0]), f32s(&[0.0, 0.0, -1.0])],
            ));
            let pt_rows: Vec<Vec<u8>> = pts.iter().map(|pt| f32s(pt)).collect();
            raw.extend_from_slice(&bulk(12, &pt_rows));
            let mut node = f32s(&plane);
            node.extend_from_slice(&i32s(&[0, 0, 0, 0, 0, -1, -1, -1, -1, (4u32 << 16) as i32, -1, -1]));
            raw.extend_from_slice(&bulk(64, &[node]));
            raw.extend_from_slice(&i32s(&[2]));
            let mut surf = i32s(&[1, 0, 0, 0, 1, 2, 0, 0]);
            surf.extend_from_slice(&f32s(&plane));
            surf.extend_from_slice(&i32s(&[0, 0, 0]));
            raw.extend_from_slice(&u32s(&[1]));
            raw.extend_from_slice(&surf);
            let verts: Vec<Vec<u8>> = (0..4)
                .map(|i| {
                    let mut v = i32s(&[i, -1]);
                    v.extend_from_slice(&f32s(&[0.0, 0.0, 0.0, 0.0]));
                    v
                })
                .collect();
            raw.extend_from_slice(&bulk(24, &verts));
            let model = decode_model_native(
                &raw,
                2,
                "Model_CoRender".into(),
                ModelPrefixPolicy::RequireZero,
                &mut |_| Ok(Some("Mat.Blue".into())),
            )
            .unwrap();
            build_surface_batches(&model, &BspBatchOptions::default()).unwrap()
        };
        let bsp = BspRenderer::from_batches(
            &device,
            &queue,
            r.scene_color_format(),
            &bsp_batches,
            |_| BspMaterialInput::new(solid_texture([255, 0, 0, 255]).ok(), None, [1.0, 1.0, 1.0]),
        )
        .unwrap();
        r.set_bsp(Some(bsp));

        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        let left_px = sample_px(&rgba, 10, 24);
        let center_px = sample_px(&rgba, 24, 24);
        let right_px = sample_px(&rgba, 38, 24);
        assert!(left_px[0] > 200 && left_px[1] == 0 && left_px[2] == 0, "static mesh left: {left_px:?}");
        assert!(center_px[1] > 120 && center_px[0] == 0 && center_px[2] == 0, "terrain center: {center_px:?}");
        assert!(right_px[2] > 120 && right_px[0] == 0 && right_px[1] == 0, "bsp right: {right_px:?}");
    }

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn comic_ink_outline_pass_outlines_geometry_without_sky_artifacts() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    // Bright white unlit quad at X = 200 covering the middle of the 64x64 frame surrounded by clear sky.
    let (mut p, _) = plan(uv_quad(-50.0, 50.0, -50.0, 50.0, false), [1.0; 3], true);
    p.slots = vec![unlit(0, Blend::Opaque)];
    p.batches[0].key.material = Some(0);
    let mut src = |_: &str| solid_texture([255, 255, 255, 255]);
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        Lighting::viewer(),
        &mut src,
    )
    .unwrap();
    assert!(r.ink_outlines(), "comic ink outlines should be enabled by default");
    let with_ink = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();

    r.set_ink_outlines(false);
    assert!(!r.ink_outlines());
    let without_ink = r.capture(&device, &queue, (64, 64), &vp, [0.0; 3]).unwrap();

    let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
        let off = (y * 64 + x) * 4;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    };

    // Sky corners must be bit-for-bit identical (zero sky outline artifacts).
    assert_eq!(px(&with_ink, 2, 2), px(&without_ink, 2, 2), "sky must have zero ink artifacts");
    assert_eq!(px(&with_ink, 61, 61), px(&without_ink, 61, 61), "sky must have zero ink artifacts");

    // Flat interior center pixel of the quad must remain bright white (zero false ink on flat planes).
    assert_eq!(px(&with_ink, 32, 32), [255, 255, 255, 255]);
    assert_eq!(px(&without_ink, 32, 32), [255, 255, 255, 255]);

    // Along the middle row (y = 32), find silhouette boundary pixels where ink darkened the white quad edge.
    let mut darkened_edges = 0usize;
    for x in 0..64 {
        let a = px(&with_ink, x, 32);
        let b = px(&without_ink, x, 32);
        if b[0] == 255 && i32::from(a[0]) + 25 < i32::from(b[0]) {
            darkened_edges += 1;
        }
    }
    assert!(
        darkened_edges >= 2,
        "expected crisp charcoal ink outlines along both left and right quad silhouettes, found {darkened_edges}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "uses a GPU adapter (or the platform's software fallback)"]
fn update_placement_transform_moves_dynamic_instance_without_reallocating() {
    let Some((device, queue, errors)) = headless() else {
        return;
    };
    let vp = frame::perspective_reverse_z_infinite(60.0, 1.0, 10.0)
        .unwrap()
        .mul(&frame::view_matrix([0.0; 3], Rotator::default()).unwrap());
    let (mut p, _) = plan(triangle(true), [1.0, 1.0, 1.0], true);
    let key = ExportKey { level: 0, export: 77 };
    p.dynamic_placements.insert(
        key,
        vec![crate::draw::DynamicInstanceRef {
            batch: 0,
            instance: 0,
        }],
    );
    let mut src = |_: &str| Err("no texture".to_string());
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        Lighting::viewer(),
        &mut src,
    )
    .unwrap();
    r.set_ink_outlines(false);
    assert_eq!(r.dynamic_placement_count(), 1);
    let before = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();

    // Move the triangle far to the side (+Y = 5000) so the center pixel turns back to sky clear.
    let moved = frame::Placement::new([200.0, 5000.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    assert_eq!(r.update_placement_transform(&queue, &key, moved.cols), 1);
    assert_eq!(
        r.update_placement_transform(&queue, &ExportKey { level: 0, export: 999 }, moved.cols),
        0
    );
    let after = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();

    let center = (16 * 32 + 16) * 4;
    assert_ne!(
        &before[center..center + 4],
        &after[center..center + 4],
        "moving dynamic instance must change rendered center pixel"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

/// Builds a synthetic `PF_DXT1` or `PF_DXT5` package and reads it via `read_texture_for_gpu`.
fn synthetic_bc_gpu_texture(
    format: &str,
    mips: &[(&[u8], u32, u32)],
) -> Result<ow_assets::texture::GpuTexture, String> {
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let cls = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname(format, 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[mips.len() as u32]));
    for &(data, w, h) in mips {
        let len = data.len() as u32;
        payload.extend(words(&[0, len, len, 0]));
        payload.extend_from_slice(data);
        payload.extend(words(&[w, h]));
    }
    b.add_export(cls, "Probe", payload);
    let pkg = Package::from_decoded(Default::default(), "probe".into(), b.build()).unwrap();
    ow_assets::texture::read_texture_for_gpu(&pkg, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .map_err(|e| e.to_string())
}

#[test]
fn bc_mip_chain_validates_alignment_halving_and_byte_counts() {
    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let m8 = red_bc1.repeat(4);
    let GpuTexture::Compressed(full) = synthetic_bc_gpu_texture(
        "PF_DXT1",
        &[(&m8, 8, 8), (&red_bc1, 4, 4), (&red_bc1, 2, 2), (&red_bc1, 1, 1)],
    )
    .unwrap() else {
        panic!("expected Compressed");
    };
    assert_eq!(bc_mip_chain(&full, 8192), vec![0, 1, 2, 3]);
    assert_eq!(bc_mip_chain(&full, 4), vec![1, 2, 3]);
    // When max_dimension skips down to 2x2 (non-4-aligned base), bc_mip_chain returns empty for RGBA fallback.
    assert!(bc_mip_chain(&full, 2).is_empty());

    // Non-4-aligned mip 0 (6x6 -> 3x3 -> 1x1) returns empty so upload falls back cleanly to RGBA8.
    let m6 = red_bc1.repeat(4);
    let GpuTexture::Compressed(unaligned) = synthetic_bc_gpu_texture(
        "PF_DXT1",
        &[(&m6, 6, 6), (&red_bc1, 3, 3), (&red_bc1, 1, 1)],
    )
    .unwrap() else {
        panic!("expected Compressed");
    };
    assert!(bc_mip_chain(&unaligned, 8192).is_empty());

    // 4-aligned non-power-of-two mip 0 (12x12 -> 6x6 -> 3x3 -> 1x1) is accepted across the full halving chain.
    let m12 = red_bc1.repeat(9);
    let GpuTexture::Compressed(npot) = synthetic_bc_gpu_texture(
        "PF_DXT1",
        &[(&m12, 12, 12), (&m6, 6, 6), (&red_bc1, 3, 3), (&red_bc1, 1, 1)],
    )
    .unwrap() else {
        panic!("expected Compressed");
    };
    assert_eq!(bc_mip_chain(&npot, 8192), vec![0, 1, 2, 3]);

    // Broken halving (8x8 followed by 8x8) stops cleanly at mip 0.
    let GpuTexture::Compressed(broken) =
        synthetic_bc_gpu_texture("PF_DXT1", &[(&m8, 8, 8), (&m8, 8, 8)]).unwrap()
    else {
        panic!("expected Compressed");
    };
    assert_eq!(bc_mip_chain(&broken, 8192), vec![0]);

    // Corrupted tail mip byte count stops cleanly before the truncated mip.
    let mut truncated = full.clone();
    truncated.mips[2].data.pop();
    assert_eq!(bc_mip_chain(&truncated, 8192), vec![0, 1]);
}

#[test]
fn frustum_reverse_z_infinite_culls_outside_and_keeps_visible_aabbs() {
    let view = frame::view_matrix([0.0, 0.0, 0.0], Rotator::default()).unwrap();
    let proj = frame::perspective_reverse_z_infinite(60.0, 16.0 / 9.0, 10.0).unwrap();
    let vp = proj.mul(&view);
    let frustum = Frustum::from_view_proj(&vp);

    // Box straight ahead at d = 200 uu -> visible.
    assert!(frustum.intersects_aabb([190.0, -10.0, -10.0], [210.0, 10.0, 10.0]));
    // Box straight ahead at d = 50_000 uu (infinite far plane) -> visible.
    assert!(frustum.intersects_aabb([49_950.0, -50.0, -50.0], [50_050.0, 50.0, 50.0]));
    // Box behind camera at d = -200 uu -> culled.
    assert!(!frustum.intersects_aabb([-210.0, -10.0, -10.0], [-190.0, 10.0, 10.0]));
    // Box strictly in front of origin but closer than near = 10 uu -> culled.
    assert!(!frustum.intersects_aabb([2.0, -5.0, -5.0], [8.0, 5.0, 5.0]));
    // Box far left (-Y), far right (+Y), far below (-Z), far above (+Z) at d = 200 -> culled.
    assert!(!frustum.intersects_aabb([190.0, -600.0, -10.0], [210.0, -500.0, 10.0]));
    assert!(!frustum.intersects_aabb([190.0, 500.0, -10.0], [210.0, 600.0, 10.0]));
    assert!(!frustum.intersects_aabb([190.0, -10.0, -400.0], [210.0, 10.0, -300.0]));
    assert!(!frustum.intersects_aabb([190.0, -10.0, 300.0], [210.0, 10.0, 400.0]));
    // Large box straddling the near plane -> visible.
    assert!(frustum.intersects_aabb([-50.0, -10.0, -10.0], [50.0, 10.0, 10.0]));
    // Large box straddling the right frustum plane -> visible.
    assert!(frustum.intersects_aabb([190.0, 50.0, -10.0], [210.0, 500.0, 10.0]));
    // Huge box enclosing camera -> visible.
    assert!(frustum.intersects_aabb([-10_000.0; 3], [10_000.0; 3]));
    // Non-finite AABB -> never culled.
    assert!(frustum.intersects_aabb([f32::NAN, 0.0, 0.0], [1.0, 1.0, 1.0]));
    assert!(frustum.intersects_aabb([0.0, 0.0, 0.0], [f32::INFINITY, 1.0, 1.0]));
    assert!(frustum.intersects_aabb([f32::NEG_INFINITY, 0.0, 0.0], [-500.0, 1.0, 1.0]));

    // Non-finite view_proj -> never culls anything.
    let mut bad_vp = vp;
    bad_vp.cols[0][0] = f32::NAN;
    let bad_frustum = Frustum::from_view_proj(&bad_vp);
    assert!(bad_frustum.intersects_aabb([-210.0, -10.0, -10.0], [-190.0, 10.0, 10.0]));
}

#[test]
fn frustum_respects_camera_translation_and_rotation() {
    // Camera at (1000, 2000, 300) rotated +90 deg yaw (facing +Y, right = -X, up = +Z).
    let eye = [1000.0, 2000.0, 300.0];
    let view = frame::view_matrix(eye, Rotator::new(0, 16384, 0)).unwrap();
    let proj = frame::perspective_reverse_z_infinite(70.0, 1.5, 10.0).unwrap();
    let frustum = Frustum::from_view_proj(&proj.mul(&view));

    // Straight ahead along +Y: (1000, 2500, 300) -> visible.
    assert!(frustum.intersects_aabb([980.0, 2480.0, 280.0], [1020.0, 2520.0, 320.0]));
    // Behind along -Y: (1000, 1500, 300) -> culled.
    assert!(!frustum.intersects_aabb([980.0, 1480.0, 280.0], [1020.0, 1520.0, 320.0]));
    // Far to the left (+X): (2500, 2500, 300) -> culled.
    assert!(!frustum.intersects_aabb([2480.0, 2480.0, 280.0], [2520.0, 2520.0, 320.0]));
    // Also check finite reverse-Z far plane culling.
    let finite_proj = frame::perspective_reverse_z(70.0, 1.5, 10.0, 1000.0).unwrap();
    let finite_frustum = Frustum::from_view_proj(&finite_proj.mul(&view));
    assert!(finite_frustum.intersects_aabb([980.0, 2480.0, 280.0], [1020.0, 2520.0, 320.0]));
    assert!(!finite_frustum.intersects_aabb([980.0, 3500.0, 280.0], [1020.0, 3600.0, 320.0]));
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn bc1_and_bc3_compressed_textures_render_and_respect_alpha_and_fallback() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();

    // Solid red BC1 (8x8 -> 4x4 -> 2x2 -> 1x1 = 32 + 8 + 8 + 8 = 56 bytes compressed vs 340 bytes RGBA8).
    let red_bc1: [u8; 8] = [0x00, 0xf8, 0, 0, 0, 0, 0, 0];
    let red_bc1_8x8 = red_bc1.repeat(4);
    let bc1_gpu = synthetic_bc_gpu_texture(
        "PF_DXT1",
        &[
            (&red_bc1_8x8, 8, 8),
            (&red_bc1, 4, 4),
            (&red_bc1, 2, 2),
            (&red_bc1, 1, 1),
        ],
    )
    .unwrap();
    let bc1_rgba = bc1_gpu.clone().to_rgba().unwrap();

    // Semi-transparent green BC3 (alpha = 128 everywhere).
    let mut green_bc3 = [0u8; 16];
    green_bc3[0] = 128;
    green_bc3[1] = 128;
    green_bc3[8] = 0xe0;
    green_bc3[9] = 0x07;
    let green_bc3_8x8 = green_bc3.repeat(4);
    let bc3_gpu = synthetic_bc_gpu_texture(
        "PF_DXT5",
        &[
            (&green_bc3_8x8, 8, 8),
            (&green_bc3, 4, 4),
            (&green_bc3, 2, 2),
            (&green_bc3, 1, 1),
        ],
    )
    .unwrap();

    // 1) Opaque BC1 diffuse render must match CPU-decoded RGBA8 output and upload compressed bytes.
    let (mut p_opaque, _) = plan(uv_quad(-50.0, 50.0, -50.0, 50.0, false), [1.0; 3], true);
    p_opaque.slots = vec![unlit(0, Blend::Opaque)];
    p_opaque.batches[0].key.material = Some(0);

    let mut gpu_src = |_: &str| Ok(bc1_gpu.clone());
    let mut r_bc = SceneRenderer::new_with_gpu_textures(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p_opaque,
        Lighting::viewer(),
        &mut gpu_src,
    )
    .unwrap();
    r_bc.set_ink_outlines(false);

    let mut rgba_src = |_: &str| Ok(bc1_rgba.clone());
    let mut r_rgba = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p_opaque,
        Lighting::viewer(),
        &mut rgba_src,
    )
    .unwrap();
    r_rgba.set_ink_outlines(false);

    if device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        assert_eq!(r_bc.upload.texture_bytes, 56, "BC1 8x8..1x1 must upload 56 compressed bytes");
    } else {
        assert_eq!(r_bc.upload.texture_bytes, 340);
    }
    assert_eq!(r_rgba.upload.texture_bytes, 340, "RGBA8 8x8..1x1 must upload 340 bytes");

    let img_bc = r_bc.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
    let img_rgba = r_rgba.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
    let center = (16 * 32 + 16) * 4;
    assert_eq!(&img_bc[center..center + 4], &img_rgba[center..center + 4]);
    assert_eq!(&img_bc[center..center + 4], &[255, 0, 0, 255]);

    // 2) Translucent alpha check on compressed blocks: opaque BC1 is skipped, semi-transparent BC3 is kept.
    let (mut p_trans, _) = plan(uv_quad(-50.0, 50.0, -50.0, 50.0, false), [1.0; 3], true);
    p_trans.slots = vec![unlit(0, Blend::Translucent), unlit(1, Blend::Translucent)];
    p_trans.batches[0].key.material = Some(0);
    let mut trans_src = |path: &str| {
        if path == "Tex.0" {
            Ok(bc1_gpu.clone())
        } else {
            Ok(bc3_gpu.clone())
        }
    };
    let r_trans = SceneRenderer::new_with_gpu_textures(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p_trans,
        Lighting::viewer(),
        &mut trans_src,
    )
    .unwrap();
    assert_eq!(r_trans.upload.translucent_without_alpha, 1);
    assert_eq!(r_trans.upload.textures, 2);
    if device
        .features()
        .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    {
        // BC1 (56 bytes) + BC3 (64 + 16 + 16 + 16 = 112 bytes) = 168 bytes.
        assert_eq!(r_trans.upload.texture_bytes, 168);
    }

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);

    // 3) Fallback device without TEXTURE_COMPRESSION_BC decodes BC1 to RGBA8 cleanly with 0 validation errors.
    let Some((fallback_dev, fallback_q, fallback_errors)) = headless_with_bc(false) else {
        panic!("no fallback adapter");
    };
    assert!(
        !fallback_dev
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC)
    );
    let mut fb_src = |_: &str| Ok(bc1_gpu.clone());
    let mut r_fb = SceneRenderer::new_with_gpu_textures(
        &fallback_dev,
        &fallback_q,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p_opaque,
        Lighting::viewer(),
        &mut fb_src,
    )
    .unwrap();
    r_fb.set_ink_outlines(false);
    assert_eq!(r_fb.upload.texture_bytes, 340);
    let img_fb = r_fb
        .capture(&fallback_dev, &fallback_q, (32, 32), &vp, [0.0; 3])
        .unwrap();
    assert_eq!(&img_fb[center..center + 4], &[255, 0, 0, 255]);
    assert_eq!(fallback_errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn frustum_culling_skips_offscreen_batches_keeps_dynamic_and_deduplicates_state() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let mesh = triangle(true);
    let local = mesh.local_bounds();
    let make_batch = |pos: [f32; 3], mat: Option<u32>, two_sided: bool, mesh_id: u32| {
        let affine = frame::Placement::new(pos, Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap();
        let instances = vec![Instance::new(&affine)];
        let bounds = instances_world_bounds(local, &instances);
        Batch {
            key: BatchKey {
                mesh: mesh_id,
                section: 0,
                material: mat,
                lighting: None,
                two_sided,
                mirrored: false,
            },
            instances,
            bounds,
        }
    };
    // Four batches:
    //   0: visible ahead at +200 (mat 0, two_sided=true, mesh 0)
    //   1: visible ahead at +300 (mat 0, two_sided=true, mesh 1) -> shares pipeline, material, lighting with batch 0!
    //   2: behind camera at -400 (mat 1, two_sided=true, mesh 0) -> must be culled!
    //   3: dynamic batch starting behind camera at -500 (mat 0, two_sided=true, mesh 0) -> moved ahead via
    //      update_placement_transform and never culled!
    let mut plan = DrawPlan {
        meshes: vec![mesh.clone(), mesh],
        slots: vec![unlit(0, Blend::Opaque), unlit(0, Blend::Opaque)],
        lightings: Vec::new(),
        batches: vec![
            make_batch([200.0, 0.0, 0.0], Some(0), true, 0),
            make_batch([300.0, 0.0, 0.0], Some(0), true, 1),
            make_batch([-400.0, 0.0, 0.0], Some(1), true, 0),
            make_batch([-500.0, 0.0, 0.0], Some(0), true, 0),
        ],
        dynamic_placements: DetMap::new(),
        stats: Default::default(),
    };
    // Give batch 3 a distinct key (mirrored or different material) so it stays its own batch.
    plan.batches[3].key.two_sided = false;
    let dyn_key = ExportKey { level: 0, export: 42 };
    plan.dynamic_placements.insert(
        dyn_key,
        vec![crate::draw::DynamicInstanceRef {
            batch: 3,
            instance: 0,
        }],
    );

    let mut src = |_: &str| solid_texture([0, 0, 255, 255]);
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        Lighting::viewer(),
        &mut src,
    )
    .unwrap();
    r.set_ink_outlines(false);
    assert_eq!(r.draw_calls(), 4);

    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(32, 32).unwrap();
    let _ = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();

    // Batch 2 (behind camera, static) is culled; batches 0, 1, and 3 (dynamic) are visible.
    assert_eq!(r.last_visible_draws(), 3);
    assert_eq!(r.last_culled_draws(), 1);
    // Batches 0 and 1 share pipeline (Opaque, true, false), material 0, lighting None, vertex_light None:
    // Batch 3 uses pipeline (Opaque, false, false) and material 0:
    // => 2 pipeline binds, 1 material bind, 1 lighting bind, 1 vertex_light bind!
    let binds = r.last_state_binds();
    assert_eq!(binds.pipeline_binds, 2, "{binds:?}");
    assert_eq!(binds.material_binds, 1, "{binds:?}");
    assert_eq!(binds.lighting_binds, 1, "{binds:?}");
    assert_eq!(binds.vertex_light_binds, 1, "{binds:?}");

    // Moving the dynamic batch into view in front of the camera must render it cleanly.
    let moved = frame::Placement::new([150.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    assert_eq!(r.update_placement_transform(&queue, &dyn_key, moved.cols), 1);
    let _ = r.capture(&device, &queue, (32, 32), &vp, [0.0; 3]).unwrap();
    assert_eq!(r.last_visible_draws(), 3);
    assert_eq!(r.last_culled_draws(), 1);
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT) and needs a GPU adapter"]
fn sanctuary_spawn_frustum_culling_and_state_dedup_report() {
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;

    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(&root).expect("BL2 install");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore");
    let mut space = ObjectSpace::new();
    let assets = crate::scene::SceneAssets::new(install.cooked.clone());
    let name = PackageName::parse("Sanctuary_P").unwrap();
    let scene = crate::scene::Scene::load(&mut defs, &mut space, &assets, &name).expect("scene");
    let excluded = crate::movement::sanctuary::landed_excluded_levels("Sanctuary_P");
    let library = crate::material::MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = crate::lighting::SceneLights::read(&mut defs, &mut space, &scene);
    let baked = crate::lightmap::SceneLighting::read(
        &defs,
        &scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let mut plan =
        DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded);
    let pillar_textures = match crate::sanctuary_pillar::load_if_sanctuary(&scene, &mut defs, &mut space) {
        Ok(Some(pillar)) => {
            pillar.append_to_draw_plan(&mut plan);
            pillar.textures
        }
        _ => DetMap::new(),
    };
    let lighting = Lighting::from_scene(&lights);
    let start = scene.player_starts.values().next().expect("player start");
    let [x, y, z] = start.pose.location;
    let camera = FlyCamera::at([x, y, z + 100.0], start.pose.rotation);
    let vp = camera.view_projection(1280, 720).unwrap();

    let mut source = |path: &str| {
        if let Some(tex) = pillar_textures.get(path) {
            Ok(tex.clone())
        } else if path.starts_with(crate::lightmap::KEY_PREFIX) {
            baked.decode(&defs, &scene, path)
        } else {
            crate::material::decode_texture(&defs, &scene, &library, path)
        }
    };
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut source,
    )
    .expect("SceneRenderer");
    let _ = r.capture(&device, &queue, (1280, 720), &vp, camera.position).unwrap();
    let total_batches = r.draw_calls();
    let visible_batches = r.last_visible_draws();
    let culled_batches = r.last_culled_draws();
    let total_blended = r.blended_instances();
    let visible_blended = r.last_visible_blended();
    let culled_blended = r.last_culled_blended();
    let binds = r.last_state_binds();
    let uncullable_batches = r
        .batches
        .iter()
        .filter(|b| !b.pass.blended() && b.bounds.is_none())
        .count();
    let single_inst_batches = r
        .batches
        .iter()
        .filter(|b| !b.pass.blended() && b.instances == 1)
        .count();
    let pct = if total_batches > 0 {
        100.0 * culled_batches as f64 / total_batches as f64
    } else {
        0.0
    };
    println!(
        "Sanctuary_P spawn ({:?}, rot {:?}) culling: opaque/sky {visible_batches}/{total_batches} visible ({culled_batches} culled, {}% culled; uncullable={uncullable_batches}, single_inst={single_inst_batches}); blended {visible_blended}/{total_blended} visible ({culled_blended} culled); binds={binds:?}",
        camera.position,
        start.pose.rotation,
        ow_core::fmt::fmt_f(pct, 1),
    );
    // Also check facing 180 deg away from town and from Sanctuary plaza center (8424, 632, 700).
    let back_cam = FlyCamera::at(
        camera.position,
        Rotator::new(
            start.pose.rotation.pitch,
            start.pose.rotation.yaw.wrapping_add(32768),
            start.pose.rotation.roll,
        ),
    );
    let back_vp = back_cam.view_projection(1280, 720).unwrap();
    let _ = r.capture(&device, &queue, (1280, 720), &back_vp, back_cam.position).unwrap();
    let back_pct = 100.0 * r.last_culled_draws() as f64 / total_batches.max(1) as f64;
    println!(
        "Sanctuary_P spawn-180deg culling: opaque/sky {}/{total_batches} visible ({} culled, {}% culled); blended {}/{total_blended} visible ({} culled); binds={:?}",
        r.last_visible_draws(),
        r.last_culled_draws(),
        ow_core::fmt::fmt_f(back_pct, 1),
        r.last_visible_blended(),
        r.last_culled_blended(),
        r.last_state_binds(),
    );
    let plaza_cam = FlyCamera::at([8424.0, 632.0, 700.0], Rotator::default());
    let plaza_vp = plaza_cam.view_projection(1280, 720).unwrap();
    let _ = r.capture(&device, &queue, (1280, 720), &plaza_vp, plaza_cam.position).unwrap();
    let plaza_pct = 100.0 * r.last_culled_draws() as f64 / total_batches.max(1) as f64;
    println!(
        "Sanctuary_P plaza-center culling: opaque/sky {}/{total_batches} visible ({} culled, {}% culled); blended {}/{total_blended} visible ({} culled); binds={:?}",
        r.last_visible_draws(),
        r.last_culled_draws(),
        ow_core::fmt::fmt_f(plaza_pct, 1),
        r.last_visible_blended(),
        r.last_culled_blended(),
        r.last_state_binds(),
    );
    assert_eq!(visible_batches + culled_batches, total_batches);
    assert_eq!(visible_blended + culled_blended, total_blended);
    assert!(culled_batches > 0, "expected frustum culling to cull off-screen Sanctuary batches");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn specular_rim_and_height_fog_render_without_validation_errors() {
    use crate::draw::{InstanceLight, LightMode, LightingSlot, ShadowMode};
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(48, 48).unwrap();
    let sample_px = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
        let off = (y * 48 + x) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };

    // BGRA: 0 = dark grey diffuse, 1 = white specular map, 2 = black shadow, 3 = white lit shadow, 4 = red sky strip.
    let colours: [[u8; 4]; 5] = [
        [30, 30, 30, 255],
        [255, 255, 255, 255],
        [0, 0, 0, 255],
        [255, 255, 255, 255],
        [0, 0, 255, 255],
    ];
    let make_src = || {
        move |path: &str| -> Result<TextureAsset, String> {
            let idx: usize = path
                .trim_start_matches("Tex.")
                .parse()
                .map_err(|_| "unknown tex".to_string())?;
            solid_texture(colours[idx])
        }
    };

    // 1. Blinn-Phong specular highlight on a dark specular-mapped quad lit straight-on by sun (N = V = L = -X):
    //    lit specular-mapped pixel must be noticeably brighter than the same quad in shadow (visible = 0) and
    //    brighter than a matte quad with specular_color = [0, 0, 0].
    let sunny = Lighting {
        sun_direction: [-1.0, 0.0, 0.0],
        sun: [1.0, 1.0, 1.0],
        sky_upper: [0.05, 0.05, 0.05],
        sky_lower: [0.05, 0.05, 0.05],
        exposure: 1.0,
        fog: FogParams::disabled(),
    };
    let render_spec = |with_spec: bool, shadow_tex: usize| -> ([u8; 4], usize) {
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        let mut s = slot_of("Tex.0");
        if with_spec {
            s.specular_candidates = vec![DiffuseCandidate {
                path: "Tex.1".into(),
                priority: 100,
                stub: false,
            }];
            s.specular_color = [1.0, 1.0, 1.0];
            s.specular_power = 32.0;
        } else {
            s.specular_color = [0.0, 0.0, 0.0];
        }
        p.slots = vec![s];
        p.lightings = vec![LightingSlot {
            textures: [None, None],
            shadow: Some(format!("Tex.{shadow_tex}")),
            samples: None,
            override_colors: None,
            shadow_1d: None,
        }];
        p.batches[0].key.material = Some(0);
        p.batches[0].key.lighting = Some(0);
        p.batches[0].instances[0].light = InstanceLight {
            mode: LightMode::None,
            shadow: ShadowMode::Factor,
            shadow_rect: [1.0, 1.0, 0.0, 0.0],
            ..Default::default()
        };
        let mut src = make_src();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            sunny,
            &mut src,
        )
        .unwrap();
        r.set_ink_outlines(false);
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        (sample_px(&rgba, 24, 24), r.upload.specular_maps)
    };
    let (lit_spec_px, spec_count) = render_spec(true, 3);
    let (lit_matte_px, matte_count) = render_spec(false, 3);
    let (shadow_spec_px, _) = render_spec(true, 2);
    assert_eq!(spec_count, 1);
    assert_eq!(matte_count, 0);
    assert!(
        lit_spec_px[0] > lit_matte_px[0].saturating_add(40),
        "specular highlight should brighten lit surface: spec={lit_spec_px:?}, matte={lit_matte_px:?}"
    );
    assert!(
        shadow_spec_px[0] + 40 < lit_spec_px[0],
        "shadowed surface must not receive fake sun specular: shadow={shadow_spec_px:?}, lit={lit_spec_px:?}"
    );

    // 2. UE3 Exponential Height Fog: low-Z fragment receives stronger blue height fog than high-Z fragment at the
    //    same distance, while Pass::Sky bypasses height fog completely.
    let height_fog = FogParams::height_fog([0.1, 0.4, 0.9], 50.0, 0.008, 0.0, 0.015, 0.95, 0.35);
    let foggy = Lighting {
        sun_direction: [0.0, 0.0, 1.0],
        sun: [0.0; 3],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 1.0,
        fog: height_fog,
    };
    let render_at_z = |z: f32| -> [u8; 4] {
        let mut mesh = uv_quad(-80.0, 80.0, -80.0, 80.0, false);
        for v in &mut mesh.vertices {
            v.position[2] += z;
        }
        let (mut p, _) = plan(mesh, [1.0; 3], true);
        p.slots = vec![slot_of("Tex.2")];
        p.batches[0].key.material = Some(0);
        let mut src = make_src();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            foggy,
            &mut src,
        )
        .unwrap();
        r.set_ink_outlines(false);
        let cam = FlyCamera::at([0.0, 0.0, z], Rotator::default());
        let cam_vp = cam.view_projection(48, 48).unwrap();
        let rgba = r.capture(&device, &queue, (48, 48), &cam_vp, [0.0, 0.0, z]).unwrap();
        sample_px(&rgba, 24, 24)
    };
    let low_px = render_at_z(-100.0);
    let high_px = render_at_z(400.0);
    assert!(
        low_px[2] > high_px[2].saturating_add(40),
        "low-altitude fragment must have denser height fog than high-altitude fragment: low={low_px:?}, high={high_px:?}"
    );

    // Sky pass still bypasses exponential height fog completely.
    {
        let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
        let mut sky_slot = unlit(4, Blend::Opaque);
        sky_slot.sky = Some(SkyInputs {
            strip: "Tex.4".into(),
            clouds: "Tex.2".into(),
            time_of_day: 0.0,
            sky_brightness: 1.0,
            cloud_brightness: 1.0,
            cloud_cap_opacity: 1.0,
        });
        p.slots = vec![sky_slot];
        p.batches[0].key.material = Some(0);
        let mut src = make_src();
        let mut r = SceneRenderer::new(
            &device,
            &queue,
            wgpu::TextureFormat::Rgba8UnormSrgb,
            &p,
            foggy,
            &mut src,
        )
        .unwrap();
        r.set_ink_outlines(false);
        let rgba = r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap();
        assert_eq!(sample_px(&rgba, 24, 24), [255, 0, 0, 255]);
    }

    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn bl2_normal_depth_ink_outlines_90_deg_corner_without_floor_banding_or_sky_halos() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(96, 96).unwrap();

    // Two unlit white walls meeting at a continuous-depth 90-degree vertical corner along Y = 0 (at X = 180):
    // - Left wall runs from (X=240, Y=-60) to (X=180, Y=0)
    // - Right wall runs from (X=180, Y=0) to (X=240, Y=60)
    // Plus a flat horizontal floor at Z = -36 viewed at a grazing angle (X in [80..240], Y in [-120..120]).
    // Because every surface is identical unlit white [255,255,255], luminance Sobel is strictly 0 everywhere:
    // the 90-degree corner crease MUST be detected purely by reconstructed view-space normals!
    let v = |pos: [f32; 3], normal: [f32; 3]| Vertex {
        position: pos,
        normal,
        uv: [0.5, 0.5],
        lightmap_uv: [0.0, 0.0],
    };
    let n_left = [-0.7071, -0.7071, 0.0];
    let n_right = [-0.7071, 0.7071, 0.0];
    let n_floor = [0.0, 0.0, 1.0];
    let corner_mesh = MeshData {
        path: "Meshes.CornerAndFloor".into(),
        vertices: vec![
            // Left wall
            v([40.0, -60.0, -36.0], n_left),
            v([-20.0, 0.0, -36.0], n_left),
            v([-20.0, 0.0, 36.0], n_left),
            v([40.0, -60.0, 36.0], n_left),
            // Right wall
            v([-20.0, 0.0, -36.0], n_right),
            v([40.0, 60.0, -36.0], n_right),
            v([40.0, 60.0, 36.0], n_right),
            v([-20.0, 0.0, 36.0], n_right),
            // Grazing flat floor at Z = -36 extending from world X = 15 (past bottom of screen) to X = 240
            v([-185.0, -160.0, -36.0], n_floor),
            v([-185.0, 160.0, -36.0], n_floor),
            v([40.0, 160.0, -36.0], n_floor),
            v([40.0, -160.0, -36.0], n_floor),
        ],
        indices: vec![
            0, 1, 2, 0, 2, 3, // left wall
            4, 5, 6, 4, 6, 7, // right wall
            8, 9, 10, 8, 10, 11, // flat floor
        ],
        sections: vec![SectionRange {
            first_index: 0,
            index_count: 18,
        }],
        lightmap_uvs: true,
    };
    let (mut p, _) = plan(corner_mesh, [1.0; 3], true);
    p.slots = vec![unlit(0, Blend::Opaque)];
    p.batches[0].key.material = Some(0);
    let mut src = |_: &str| solid_texture([255, 255, 255, 255]);
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        Lighting::viewer(),
        &mut src,
    )
    .unwrap();

    let with_ink = r.capture(&device, &queue, (96, 96), &vp, [0.0; 3]).unwrap();
    r.set_ink_outlines(false);
    let without_ink = r.capture(&device, &queue, (96, 96), &vp, [0.0; 3]).unwrap();

    let px = |buf: &[u8], x: usize, y: usize| -> [u8; 4] {
        let off = (y * 96 + x) * 4;
        [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]]
    };

    // 1. Sky above the corner must have strictly zero ink halos (bit-for-bit identical).
    assert_eq!(px(&with_ink, 48, 2), px(&without_ink, 48, 2), "sky top center must be untouched");
    assert_eq!(px(&with_ink, 4, 4), px(&without_ink, 4, 4), "sky top left must be untouched");

    // 2. Along the middle row (y = 48), the 90-degree vertical corner near center (x in 45..51) must be crisply inked!
    let mut corner_inked = 0usize;
    for x in 45..=51 {
        let a = px(&with_ink, x, 48);
        let b = px(&without_ink, x, 48);
        if b[0] == 255 && i32::from(a[0]) + 40 < i32::from(b[0]) {
            corner_inked += 1;
        }
    }
    assert!(
        corner_inked >= 1,
        "expected crisp normal-angle comic ink line along the 90-degree corner seam, found {corner_inked}"
    );

    // 3. Flat wall interiors away from the corner (x = 34 and x = 62, y = 48) must stay pure un-inked white.
    assert_eq!(px(&with_ink, 34, 48), [255, 255, 255, 255], "left flat wall interior must have zero false ink");
    assert_eq!(px(&with_ink, 62, 48), [255, 255, 255, 255], "right flat wall interior must have zero false ink");

    // 4. Flat grazing floor interior (y in 78..90, x in 32..64) must have zero false moire or banding lines.
    for y in 78..90 {
        for x in 32..64 {
            let b = px(&without_ink, x, y);
            if b == [255, 255, 255, 255] {
                assert_eq!(
                    px(&with_ink, x, y),
                    [255, 255, 255, 255],
                    "flat grazing floor at ({x}, {y}) must have zero false banding"
                );
            }
        }
    }
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn dynamic_lights_illuminate_lightmapped_surfaces_at_scene_exposure() {
    use crate::draw::{InstanceLight, LightMode, LightingSlot};
    use crate::lighting::DynamicLight;
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let camera = FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(48, 48).unwrap();
    let sample_px = |rgba: &[u8], x: usize, y: usize| -> [u8; 4] {
        let off = (y * 48 + x) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2], rgba[off + 3]]
    };
    // Sanctuary-like low exposure (0.14) with a dark baked lightmap on a white quad facing -X:
    // an indoor teal practical point light (b = 8, r = 512) must clearly illuminate the lightmapped
    // surface instead of being crushed to near-black by pre-exposure compression + 0.15 weight.
    let low_exp = Lighting {
        sun_direction: [1.0, 0.0, 0.0], // behind quad -> in shadow
        sun: [7.0, 6.7, 5.8],
        sky_upper: [0.0; 3],
        sky_lower: [0.0; 3],
        exposure: 0.14,
        fog: FogParams::disabled(),
    };
    let (mut p, _) = plan(uv_quad(-80.0, 80.0, -80.0, 80.0, false), [1.0; 3], true);
    p.slots = vec![slot_of("Tex.White")];
    p.lightings = vec![LightingSlot {
        textures: [Some("Tex.Black".into()), Some("Tex.Black".into())],
        shadow: None,
        samples: None,
        override_colors: None,
        shadow_1d: None,
    }];
    p.batches[0].key.material = Some(0);
    p.batches[0].key.lighting = Some(0);
    p.batches[0].instances[0].light = InstanceLight {
        mode: LightMode::Texture,
        lightmap_rect: [1.0, 1.0, 0.0, 0.0],
        scales: [[1.0; 3], [1.0; 3]],
        ..Default::default()
    };
    let mut src = |path: &str| {
        if path == "Tex.White" {
            solid_texture([255, 255, 255, 255])
        } else {
            solid_texture([0, 0, 0, 255])
        }
    };
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &p,
        low_exp,
        &mut src,
    )
    .unwrap();
    r.set_ink_outlines(false);
    let before = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
    assert!(before[1] <= 2 && before[2] <= 2, "unlit dark lightmap should start dark: {before:?}");

    r.set_dynamic_lights(
        &queue,
        &[DynamicLight::point(
            "HQ.TealPractical",
            [120.0, 0.0, 0.0],
            [0.2, 0.85, 1.0],
            8.0,
            512.0,
        )],
    );
    let after = sample_px(&r.capture(&device, &queue, (48, 48), &vp, [0.0; 3]).unwrap(), 24, 24);
    assert!(
        after[2] > 120 && after[1] > 100 && after[2] > after[0] + 40,
        "teal practical point light must visibly illuminate lightmapped interior wall at exposure 0.14: {after:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT) and verifies Scooter's garage lighting & Sanctuary emissives"]
fn sanctuary_scooter_garage_lighting_and_emissives_verified() {
    use crate::lighting::SceneLights;
    use crate::scene::{Scene, SceneAssets};
    use ow_core::fmt::fmt_f;
    use ow_core::{PackageName, ParityMode};
    use ow_defs::DefStore;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;

    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let root = std::env::var_os("OW_BL2_ROOT")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    let install = crate::find_install(&root).expect("BL2 install");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ParityMode::Off,
    )
    .expect("DefStore");
    let mut space = ObjectSpace::new();
    let assets = SceneAssets::new(install.cooked.clone());
    let name = PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(&mut defs, &mut space, &assets, &name).expect("scene");
    let excluded = crate::movement::sanctuary::landed_excluded_levels("Sanctuary_P");
    let mut library = crate::material::MaterialLibrary::read(&mut defs, &mut space, &scene);
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let baked = crate::lightmap::SceneLighting::read(
        &defs,
        &scene,
        lights.sun.as_ref().and_then(|s| s.light_guid),
    );
    let bsp_batches = scene.decode_bsp_batches_excluding(
        &defs,
        &ow_assets::bsp::BspBatchOptions::default(),
        &excluded,
    );
    let bsp_materials =
        library.prepare_bsp_materials(&mut defs, &mut space, &scene, &bsp_batches.batches);
    let lighting = Lighting::from_scene(&lights);

    // Exposure remains calibrated on raw `sun + raw_upper` while sky/ground GI hemisphere is lifted out of pitch black.
    assert!(
        (lighting.exposure - 0.14087108).abs() < 1e-4,
        "unexpected Sanctuary exposure: {}",
        lighting.exposure
    );
    let vert_indirect = [0, 1, 2].map(|k| 0.5 * (lighting.sky_upper[k] + lighting.sky_lower[k]) * lighting.exposure);
    assert!(
        linear_luma(vert_indirect) >= 0.32,
        "vertical GI bounce too low: {vert_indirect:?}"
    );

    let mut plan = DrawPlan::build_lit_excluding(&scene, Some(&library), Some(&baked), &excluded);
    let pillar_textures = match crate::sanctuary_pillar::load_if_sanctuary(&scene, &mut defs, &mut space) {
        Ok(Some(pillar)) => {
            pillar.append_to_draw_plan(&mut plan);
            pillar.textures
        }
        _ => DetMap::new(),
    };
    let mut source = |path: &str| {
        if let Some(tex) = pillar_textures.get(path) {
            Ok(tex.clone())
        } else if path.starts_with(crate::lightmap::KEY_PREFIX) {
            baked.decode(&defs, &scene, path)
        } else {
            crate::material::decode_texture(&defs, &scene, &library, path)
        }
    };
    let mut r = SceneRenderer::new(
        &device,
        &queue,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &plan,
        lighting,
        &mut source,
    )
    .expect("SceneRenderer");
    let mut bsp_tex = |path: &str| crate::material::decode_texture(&defs, &scene, &library, path);
    let bsp_renderer = crate::bsp_draw::BspRenderer::from_batches(
        &device,
        &queue,
        r.scene_color_format(),
        &bsp_batches.batches,
        |mat| {
            let paths = mat.and_then(|m| bsp_materials.get(m));
            resolve_bsp_material_input(paths, &mut bsp_tex)
        },
    )
    .expect("BspRenderer");
    r.set_bsp(Some(bsp_renderer));
    r.set_dynamic_lights(&queue, &lights.dynamic_lights);
    if let Some(pp) = &lights.post_process {
        let lut = crate::lighting::decode_color_grading_lut(&defs, &scene, pp)
            .ok()
            .flatten();
        r.set_post_process(&device, &queue, pp.clone(), lut.as_ref());
    }

    let start = scene.player_starts.values().next().expect("player start");
    let [sx, sy, sz] = start.pose.location;
    let eye = [sx, sy, sz + 70.0];
    let view = crate::sim::ViewPose {
        eye,
        rotation: start.pose.rotation,
        fly: false,
    };
    let vp = crate::play::view_projection_fov(&view, 1280, 720, crate::play::NEAR, 90.0).unwrap();
    let rgba = r.capture(&device, &queue, (1280, 720), &vp, eye).unwrap();

    let box_avg = |x0: usize, y0: usize, x1: usize, y1: usize| -> [f64; 3] {
        let mut sum = [0u64; 3];
        let mut cnt = 0u64;
        for y in y0..y1 {
            for x in x0..x1 {
                let off = (y * 1280 + x) * 4;
                sum[0] += u64::from(rgba[off]);
                sum[1] += u64::from(rgba[off + 1]);
                sum[2] += u64::from(rgba[off + 2]);
                cnt += 1;
            }
        }
        let n = cnt.max(1) as f64;
        [sum[0] as f64 / n, sum[1] as f64 / n, sum[2] as f64 / n]
    };
    let fmt_rgb = |c: [f64; 3]| format!("[{}, {}, {}]", fmt_f(c[0], 1), fmt_f(c[1], 1), fmt_f(c[2], 1));

    let left_door = box_avg(95, 280, 225, 365);
    let right_door = box_avg(315, 290, 410, 365);
    let bsp_upper = box_avg(65, 145, 95, 175);
    let right_bldg = box_avg(1005, 205, 1035, 235);
    println!(
        "VP4 Sanctuary spawn: left_door={} right_door={} bsp_upper={} right_bldg={}",
        fmt_rgb(left_door),
        fmt_rgb(right_door),
        fmt_rgb(bsp_upper),
        fmt_rgb(right_bldg),
    );

    // Before VP4: left_door=[1.9,1.6,2.0], right_door=[7.4,5.7,5.7], bsp_upper=[1.1,1.1,1.8].
    assert!(
        left_door[0] >= 32.0 && left_door[1] >= 30.0 && left_door[2] >= 30.0,
        "left_door too dark: {left_door:?}"
    );
    assert!(
        right_door[0] >= 35.0 && right_door[1] >= 32.0 && right_door[2] >= 32.0,
        "right_door too dark: {right_door:?}"
    );
    assert!(
        bsp_upper[0] >= 20.0 && bsp_upper[1] >= 18.0 && bsp_upper[2] >= 18.0,
        "bsp upper fascia too dark: {bsp_upper:?}"
    );
    assert!(
        right_bldg[0] < 240.0 && right_bldg[0] > 170.0,
        "sunlit right facade washed out or dark: {right_bldg:?}"
    );

    // Verify all Sanctuary landmark emissive materials resolve HDR drives >= 3.0 and non-empty emissive textures.
    for mat_suffix in [
        "Prop_Signs_02.Materials.Mat_SanctuaryMoxxis",
        "Prop_Carnival.Materials.Mati_LightStrips_01",
        "Prop_Wiretech.MAT_WireXMasWhite",
        "Prop_Electronics.Materials.Mat_WorldMap",
        "Prop_CustomizationMachine.Materials.Master_CharacterCustomization",
        "Prop_CustomizationMachine.Materials.CM_Mat",
    ] {
        let found = library
            .materials
            .iter()
            .find(|(p, _)| p.to_ascii_lowercase().ends_with(&mat_suffix.to_ascii_lowercase()))
            .map(|(_, info)| info)
            .unwrap_or_else(|| panic!("missing landmark material {mat_suffix}"));
        let peak = found.emissive_color[0]
            .max(found.emissive_color[1])
            .max(found.emissive_color[2]);
        assert!(
            peak >= 3.0 && !found.emissive_candidates.is_empty(),
            "landmark {mat_suffix} must have HDR emissive peak >= 3.0 and emissive texture: color={:?} cands={:?}",
            found.emissive_color,
            found.emissive_candidates
        );
    }
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn fog_params_from_scene_calibrates_glacial_sanctuary_and_exponential_fog() {
    use crate::lighting::{HeightFog, SceneLights, linear_color};

    // 1. Sanctuary-like HeightFogComponent: low brightness (0.5), moderate density (7e-6), start 5000.
    //    Must remain crystal-clear inside town (0% below 5000 uu) with unaltered muted blue horizon.
    let mut sanctuary = SceneLights::default();
    sanctuary.height_fog = Some(HeightFog {
        path: "HeightFog_0".into(),
        level: "Sanctuary_Light".into(),
        height: 8_014.52,
        color: [0.38, 0.58, 0.96],
        brightness: 0.5,
        density: 7e-6,
        start_distance: 5_000.0,
        extinction_distance: 100_000.0,
        is_exponential: false,
        height_falloff: None,
        max_opacity: None,
        kismet_activated: false,
        ..Default::default()
    });
    let sanc_fog = FogParams::from_scene(&sanctuary, 1.0);
    assert!((sanc_fog.color[0] - 0.19).abs() < 1e-4, "{:?}", sanc_fog.color);
    assert!((sanc_fog.color[1] - 0.29).abs() < 1e-4, "{:?}", sanc_fog.color);
    assert!((sanc_fog.color[2] - 0.48).abs() < 1e-4, "{:?}", sanc_fog.color);
    assert_eq!(sanc_fog.start, 5_000.0);
    assert!((sanc_fog.density - 7e-6).abs() < 1e-8);
    assert!((sanc_fog.max_opacity - 0.56).abs() < 1e-4);
    assert_eq!(sanc_fog.eval_height_fog_factor(2_000.0, 2_000.0, 4_500.0), 0.0);

    // 2. Glacial-like HeightFogComponent: dense (2e-5) + bright luminous mist (brightness 2.0).
    //    Must lift into bright white-blue mist, pull start inward (900..1500 uu), boost density
    //    (1.1e-4..1.6e-4), and produce unmistakable midground & distant haze without crushing foreground.
    let mut glacial = SceneLights::default();
    glacial.height_fog = Some(HeightFog {
        path: "HeightFog_0".into(),
        level: "Glacial_Light".into(),
        height: 9_835.98,
        color: linear_color([166, 200, 251]),
        brightness: 2.0,
        density: 2e-5,
        start_distance: 4_000.0,
        extinction_distance: 100_000.0,
        is_exponential: false,
        height_falloff: None,
        max_opacity: None,
        kismet_activated: false,
        ..Default::default()
    });
    let glac_fog = FogParams::from_scene(&glacial, 1.0);
    assert!(
        glac_fog.color[0] > 0.55 && glac_fog.color[1] > 0.74 && glac_fog.color[2] > 0.94,
        "Glacial fog color must lift into luminous misty ice-white-blue: {:?}",
        glac_fog.color
    );
    assert!(
        glac_fog.color.iter().all(|c| c.is_finite() && *c <= 1.08),
        "{:?}",
        glac_fog.color
    );
    assert!(
        (900.0..=1_500.0).contains(&glac_fog.start),
        "Glacial start should pull inward smoothly: {}",
        glac_fog.start
    );
    assert!(
        (1.1e-4..=1.6e-4).contains(&glac_fog.density),
        "Glacial effective density should boost cleanly: {}",
        glac_fog.density
    );
    assert!(
        (glac_fog.max_opacity - 0.86).abs() < 1e-4,
        "Glacial max_opacity: {}",
        glac_fog.max_opacity
    );
    let glac_near = glac_fog.eval_height_fog_factor(7_820.0, 7_820.0, 800.0);
    let glac_mid = glac_fog.eval_height_fog_factor(7_820.0, 7_820.0, 5_000.0);
    let glac_far = glac_fog.eval_height_fog_factor(7_820.0, 7_820.0, 10_000.0);
    assert_eq!(glac_near, 0.0);
    assert!(glac_mid >= 0.40 && glac_mid <= 0.75, "midground haze: {glac_mid}");
    assert!(glac_far >= 0.70 && glac_far <= 0.86, "distant glacier haze: {glac_far}");

    // 3. ExponentialHeightFogComponent: scales UE3 FogDensity [0.0001..0.05] cleanly into 1/uu,
    //    preserves FogHeight, StartDistance (including 0.0), FogMaxOpacity, and scales FogHeightFalloff.
    let mut exp_scene = SceneLights::default();
    exp_scene.height_fog = Some(HeightFog {
        path: "ExponentialHeightFogComponent_0".into(),
        level: "Caverns_Light".into(),
        height: 1_200.0,
        color: [0.18, 0.28, 0.42],
        brightness: 1.0,
        density: 0.005,
        start_distance: 0.0,
        extinction_distance: 100_000.0,
        is_exponential: true,
        height_falloff: Some(0.2),
        max_opacity: Some(0.75),
        kismet_activated: false,
        ..Default::default()
    });
    let exp_fog = FogParams::from_scene(&exp_scene, 1.0);
    assert!((exp_fog.density - 7.5e-5).abs() < 1e-7, "{}", exp_fog.density);
    assert_eq!(exp_fog.height, 1_200.0);
    assert_eq!(exp_fog.start, 0.0);
    assert!((exp_fog.height_falloff - 0.000_2).abs() < 1e-7, "{}", exp_fog.height_falloff);
    assert!((exp_fog.max_opacity - 0.75).abs() < 1e-6);

    // Extreme ExponentialHeightFog density clamps safely at 4e-4 / uu.
    exp_scene.height_fog.as_mut().unwrap().density = 0.05;
    let dense_exp = FogParams::from_scene(&exp_scene, 1.0);
    assert!((dense_exp.density - 4e-4).abs() < 1e-7, "{}", dense_exp.density);
}

#[test]
fn rim_shader_color_propagates_to_globals_terrain_and_bsp_uniforms() {
    use crate::lighting::{PostProcessSettings, SceneLights, Sun};

    let read_f32 = |bytes: &[u8], word_idx: usize| -> f32 {
        f32::from_le_bytes(bytes[word_idx * 4..word_idx * 4 + 4].try_into().unwrap())
    };

    let mut lights = SceneLights::default();
    lights.sun = Some(Sun {
        path: "Sun".into(),
        level: "Glacial_Light".into(),
        rotation: Rotator::new(-8192, 0, 0),
        color: [1.0, 0.96, 0.92],
        brightness: 3.0,
        tags_at: 0,
        light_guid: None,
    });
    let mut pp = PostProcessSettings::default();
    pp.rim_shader_color = Some([0.47, 0.586, 0.828]);
    lights.post_process = Some(pp);

    let lighting = Lighting::from_scene(&lights);
    assert_eq!(lighting.rim_color(), Some([0.47, 0.586, 0.828]));

    // Globals packs RimShader_Color into row 7 (words 44..48 of the 192-byte buffer).
    let gb = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &lighting);
    assert_eq!(gb.len(), GLOBALS_BYTES as usize);
    assert!((read_f32(&gb, 44) - 0.47).abs() < 1e-6);
    assert!((read_f32(&gb, 45) - 0.586).abs() < 1e-6);
    assert!((read_f32(&gb, 46) - 0.828).abs() < 1e-6);
    assert!((read_f32(&gb, 47) - DEFAULT_RIM_COLOR_BLEND).abs() < 1e-6);

    // Terrain and BSP uniforms receive exact same FogParams and RimShader_Color.
    let terrain_u = lighting.to_terrain_uniform();
    assert_eq!(terrain_u.rim_color, Some([0.47, 0.586, 0.828]));
    assert_eq!(terrain_u.fog_color, lighting.fog.color);
    let bsp_u = lighting.to_bsp_uniform();
    assert_eq!(bsp_u.rim_color, Some([0.47, 0.586, 0.828]));
    assert_eq!(bsp_u.fog.color, lighting.fog.color);

    // Absent or non-finite RimShader_Color packs [0.0; 4] (override disabled).
    let neutral = Lighting::viewer().with_rim_color(Some([f32::NAN, 0.5, 1.0]));
    assert_eq!(neutral.rim_color(), None);
    let gb_neutral = globals_bytes(&Mat4::IDENTITY, [0.0; 3], &neutral);
    for w in 44..48 {
        assert_eq!(read_f32(&gb_neutral, w), 0.0);
    }
}

#[test]
fn fog_from_scene_sanitizes_non_finite_and_extreme_height_fog_inputs() {
    use crate::lighting::{HeightFog, SceneLights};

    for is_exp in [false, true] {
        let mut lights = SceneLights::default();
        lights.height_fog = Some(HeightFog {
            path: "BadFog".into(),
            level: "Syn_Light".into(),
            height: f32::NAN,
            color: [f32::MAX, f32::NAN, f32::INFINITY],
            brightness: 2.0,
            density: f32::NAN,
            start_distance: f32::INFINITY,
            extinction_distance: f32::NAN,
            is_exponential: is_exp,
            height_falloff: Some(f32::NAN),
            max_opacity: None,
            kismet_activated: false,
            ..Default::default()
        });
        let fog = FogParams::from_scene(&lights, f32::NAN);
        assert!(fog.color.iter().all(|c| c.is_finite() && *c >= 0.0 && *c <= 1.08), "{fog:?}");
        assert!(fog.start.is_finite() && fog.start >= 0.0, "{fog:?}");
        assert!(fog.end.is_finite() && fog.end >= fog.start, "{fog:?}");
        assert!(fog.density.is_finite() && fog.density > 0.0, "{fog:?}");
        assert!(fog.height.is_finite(), "{fog:?}");
        assert!(fog.height_falloff.is_finite() && fog.height_falloff >= 0.0, "{fog:?}");
        assert!(fog.max_opacity.is_finite() && fog.max_opacity >= 0.0 && fog.max_opacity <= 1.0, "{fog:?}");
    }
}

#[test]
fn lighting_with_daynight_sample_matches_apply_and_preserves_kismet_fog_and_rim() {
    use crate::daynight::{DayNightSample, apply_daynight_sample};
    use crate::lighting::{HeightFog, PostProcessSettings, SceneLights, SkyLight, Sun};

    let mut lights = SceneLights::default();
    lights.sun = Some(Sun {
        path: "TheWorld.PersistentLevel.DominantDirectionalLight_0".into(),
        level: "SynthSnow_Light".into(),
        rotation: Rotator::new(-8192, 4096, 0),
        color: [1.0, 0.95, 0.90],
        brightness: 3.0,
        tags_at: 0,
        light_guid: None,
    });
    lights.sky = Some(SkyLight {
        path: "TheWorld.PersistentLevel.SkyLight_0.SkyLightComponent_0".into(),
        level: "SynthSnow_Light".into(),
        color: [0.25, 0.45, 0.75],
        brightness: 1.2,
        lower_color: [0.15, 0.25, 0.40],
        lower_brightness: 0.2,
    });
    let persistent_fog = HeightFog {
        path: "TheWorld.PersistentLevel.HeightFog_0.HeightFogComponent_0".into(),
        level: "SynthSnow_P".into(),
        height: 1_500.0,
        color: [0.08, 0.26, 0.85],
        brightness: 1.0,
        density: 0.000_3,
        start_distance: 0.0,
        extinction_distance: 100_000.0,
        is_exponential: false,
        height_falloff: None,
        max_opacity: None,
        kismet_activated: true,
        ..Default::default()
    };
    let light_fog = HeightFog {
        path: "TheWorld.PersistentLevel.HeightFog_0.HeightFogComponent_0".into(),
        level: "SynthSnow_Light".into(),
        height: 9_000.0,
        color: [0.55, 0.70, 0.95],
        brightness: 2.0,
        density: 2.0e-5,
        start_distance: 4_000.0,
        extinction_distance: 100_000.0,
        is_exponential: false,
        height_falloff: None,
        max_opacity: None,
        kismet_activated: false,
        ..Default::default()
    };
    lights.height_fogs = vec![persistent_fog.clone(), light_fog];
    lights.height_fog = Some(persistent_fog);
    let mut pp = PostProcessSettings::default();
    pp.rim_shader_color = Some([0.45, 0.60, 0.88]);
    lights.post_process = Some(pp);

    let base = Lighting::from_scene(&lights);
    let sample = DayNightSample {
        time_sec: 72.0,
        normalized_time: 0.36,
        sun_color: Some([0.075, 0.28, 0.88]),
        sun_brightness: Some(2.3),
        sky_upper_color: Some([0.005, 0.09, 0.48]),
        sky_upper_brightness: Some(1.5),
        sky_lower_color: Some([0.06, 0.20, 0.48]),
        sky_lower_brightness: Some(0.2),
        fog_color: Some([0.04, 0.29, 0.80]),
        fog_density: Some(2.4e-5),
        fog_brightness: Some(0.4),
        fog_start: Some(6_750.0),
        fog_height: Some(18_000.0),
        sky_time_of_day: Some(128.0),
    };

    // Zero-allocation stack path must match apply_daynight_sample + Lighting::from_scene bit-for-bit.
    let stepped = base.with_daynight_sample(&lights, &sample);
    let mut mutated = lights.clone();
    apply_daynight_sample(&mut mutated, &sample);
    let reference = Lighting::from_scene(&mutated);
    assert_eq!(stepped, reference);

    // Primary Kismet fog stays unchanged; secondary *_Light fog updates cleanly; rim_color persists.
    assert_eq!(stepped.fog.start, base.fog.start);
    assert_eq!(stepped.fog.density, base.fog.density);
    let sec = stepped.fog.secondary.expect("secondary streaming fog");
    assert_eq!(sec.start, 6_750.0);
    assert_eq!(sec.height, 18_000.0);
    assert_eq!(stepped.rim_color(), Some([0.45, 0.60, 0.88]));

    // Non-finite sample fields fall back safely without poisoning Lighting.
    let bad_sample = DayNightSample {
        sun_color: Some([f32::NAN, 0.5, 0.5]),
        sun_brightness: Some(f32::INFINITY),
        fog_density: Some(-1.0),
        fog_start: Some(f32::NAN),
        ..Default::default()
    };
    let safe = base.with_daynight_sample(&lights, &bad_sample);
    assert_eq!(safe, base);
}

#[test]
fn wave33_globals_layout_and_hdr_fog_sky_shader_invariants() {
    // 1. Critical uniform layout invariants remain strictly unchanged.
    assert_eq!(GLOBALS_BYTES, 480);
    assert_eq!(globals_uniform_bytes(), 480);
    assert_eq!(HEIGHT_FOG_UNIFORM_BYTES, 208);
    assert_eq!(height_fog_uniform_bytes_len(), 208);

    // 2. HDR ceiling constants: BasePass stays 4.0; additive / sky / fog safety ceiling is 16.0 (>= 14.0).
    assert_eq!(BASEPASS_HDR_CEILING, 4.0);
    assert_eq!(SCENE_HDR_SAFETY_CEILING, 16.0);
    assert!(SCENE_HDR_SAFETY_CEILING >= 14.0);

    // 3. WGSL structural contracts in SHADER and HEIGHT_FOG_SHADER.
    let scene_src = scene_wgsl_source();
    let fog_src = height_fog_wgsl_source();
    assert!(scene_src.contains("const BASEPASS_HDR_CEILING: f32 = 4.0;"));
    assert!(scene_src.contains("const SCENE_HDR_SAFETY_CEILING: f32 = 16.0;"));
    assert!(scene_src.contains("fn sanitize_hdr_rgb("));
    assert!(scene_src.contains("let cooked_spot_gate = 1.0 - smoothstep(0.05, 0.45, max(s_spot, 0.0));"));
    assert!(scene_src.contains("let indoor_sky_atten = select("));
    assert!(scene_src.contains("let sky_keep = select(1.0 - indoor_sky_atten, 0.0, sun_occluded);"));
    assert!(fog_src.contains("const HEIGHT_FOG_HDR_SAFETY_CEILING: f32 = 16.0;"));
    assert!(fog_src.contains("fn apply_fog_sun_inscatter("));
    assert!(fog_src.contains("fog_u.sun_info"));

    // 4. Zero bare normalize() or unguarded pow() in either shader.
    for (name, src) in [("SHADER", scene_src), ("HEIGHT_FOG_SHADER", fog_src)] {
        for (idx, line) in src.lines().enumerate() {
            let code = line.split("//").next().unwrap_or("");
            let mut cur = code;
            while let Some(pos) = cur.find("pow(") {
                let after = &cur[pos + 4..];
                assert!(
                    after.starts_with("max(") || after.starts_with("cos_safe"),
                    "unguarded pow() in {name} line {}: {}",
                    idx + 1,
                    line.trim()
                );
                cur = after;
            }
            let mut ncur = code;
            while let Some(pos) = ncur.find("normalize(") {
                let prev = if pos > 0 { ncur.as_bytes()[pos - 1] } else { b' ' };
                assert!(
                    prev.is_ascii_alphanumeric() || prev == b'_',
                    "bare normalize() in {name} line {}: {}",
                    idx + 1,
                    line.trim()
                );
                ncur = &ncur[pos + 10..];
            }
        }
    }
}



