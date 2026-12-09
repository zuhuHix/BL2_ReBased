//! Owner: lane H6-SKIN. GPU skinning against the CPU reference on invented meshes (AGENTS.md rule 9). The drawn
//! tests need a GPU adapter (or the platform's software one), so they are `#[ignore]`d in the ordinary run, as
//! `crate::render`'s are: `cargo test -p ow-host --locked -- --ignored anim::gpu`.

use ow_assets::animation::BoundClip;
use ow_assets::skeletal::{Bone, BoneTransform, Influence, SkeletalMesh, SkinSection, SkinVertex};
use ow_core::units::Rotator;

use super::*;
use crate::anim::pose::{Skeleton, Wrap};
use crate::anim::skin::{skin, skin_matrices};
use crate::executor::block_on;
use crate::frame::{Affine, Placement, ToEngine};

/// Largest difference allowed between a GPU-skinned position and the CPU reference, uu. The CPU path is `f64`
/// rounded once; the GPU's is `f32` throughout, so the two differ by a few `f32` steps at the mesh's size.
pub const GPU_TOLERANCE: f32 = 1e-4;

type Errors = std::sync::Arc<std::sync::Mutex<Vec<String>>>;

/// A device with no window: the preferred adapter, else the software fallback, with an error handler that records.
pub(crate) fn headless() -> Option<(wgpu::Device, wgpu::Queue, Errors)> {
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
    let (device, queue) =
        block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let errors = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = std::sync::Arc::clone(&errors);
    device.on_uncaptured_error(std::sync::Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));
    Some((device, queue, errors))
}

const ID: [f32; 4] = [0.0, 0.0, 0.0, 1.0];
const S: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// A 3-bone chain along X (Root at 0, B1 at 10, B2 at 20) under a strip of four quads from x 0 to 30, one point per
/// vertex. Weights: on Root below x 10, blended Root/B1 at 10, B1 at 15, blended B1/B2 (with a third and fourth
/// influence of weight 0.1 each on the Root) at 20, B2 beyond.
fn strip() -> SkeletalMesh {
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3])),
        Bone::new("B1", Some(0), BoneTransform::new(ID, [10.0, 0.0, 0.0])),
        Bone::new("B2", Some(1), BoneTransform::new(ID, [10.0, 0.0, 0.0])),
    ];
    let xs: [f32; 5] = [0.0, 10.0, 15.0, 20.0, 30.0];
    let weights = |x: f32| -> Vec<Influence> {
        match x {
            x if x < 10.0 => vec![Influence::new(0, 1.0)],
            x if x < 15.0 => vec![Influence::new(0, 0.5), Influence::new(1, 0.5)],
            x if x < 20.0 => vec![Influence::new(1, 1.0)],
            x if x < 30.0 => vec![
                Influence::new(1, 0.4),
                Influence::new(2, 0.4),
                Influence::new(0, 0.1),
                Influence::new(0, 0.1),
            ],
            _ => vec![Influence::new(2, 1.0)],
        }
    };
    let mut vertices = Vec::new();
    for (k, x) in xs.iter().enumerate() {
        for z in [-2.0f32, 2.0] {
            let point = vertices.len();
            vertices.push(SkinVertex::new(
                [*x, 1.0 + k as f32 * 0.25, z],
                [0.0, 0.0],
                point,
                weights(*x),
            ));
        }
    }
    let mut indices = Vec::new();
    for q in 0..4u32 {
        let (a, b, c, d) = (2 * q, 2 * q + 1, 2 * q + 2, 2 * q + 3);
        indices.extend_from_slice(&[a, b, c, b, d, c]);
    }
    SkeletalMesh::new(
        bones,
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 8)],
        vec!["M".into()],
    )
}

/// B1 turned 90 degrees about Z and B2 a further -45 degrees about Y, one frame.
fn bend() -> BoundClip {
    let root = Some(vec![BoneTransform::new(ID, [0.0; 3])]);
    let b1 = Some(vec![BoneTransform::new([0.0, 0.0, S, S], [10.0, 0.0, 0.0])]);
    let y45 = [0.0, -0.382_683_43, 0.0, 0.923_879_5];
    let b2 = Some(vec![BoneTransform::new(y45, [10.0, 0.0, 0.0])]);
    BoundClip::new("Bend", 10.0, 1, vec![root, b1, b2])
}

fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| (0..3).map(move |k| (p[k] - q[k]).abs()))
        .fold(0.0, f32::max)
}

#[test]
fn bind_normals_face_out_of_ue3_index_order() {
    // One triangle in the XY plane. Its index order (0, 1, 2) turns counter-clockwise seen from +Z, so its cross
    // product points along +Z; UE3's order runs against the outward normal, which is therefore -Z.
    let bones = vec![Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3]))];
    let v = |p: [f32; 3], i: usize| SkinVertex::new(p, [0.0, 0.0], i, vec![Influence::new(0, 1.0)]);
    let mut mesh = SkeletalMesh::new(
        bones,
        vec![
            v([0.0, 0.0, 0.0], 0),
            v([1.0, 0.0, 0.0], 1),
            v([0.0, 1.0, 0.0], 2),
        ],
        vec![0, 1, 2],
        vec![SkinSection::new(0, 0, 1)],
        vec!["M".into()],
    );
    for n in bind_normals(&mesh) {
        assert_eq!(n, [0.0, 0.0, -1.0]);
    }
    // A vertex no triangle uses gets a zero normal, not NaN.
    mesh.vertices.push(v([5.0, 5.0, 5.0], 3));
    assert_eq!(bind_normals(&mesh)[3], [0.0; 3]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn gpu_skinning_matches_the_cpu_reference() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let mesh = strip();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let gpu = SkinnedMesh::new(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &mesh,
        &bind_normals(&mesh),
    )
    .unwrap();
    // At the bind pose the skinned vertices are the mesh's.
    let bind = skeleton.bind_pose();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &bind)
        .iter()
        .map(Affine::to_engine)
        .collect();
    let got = gpu
        .read_back(&device, &queue, &palette, &Mat4::IDENTITY)
        .unwrap();
    let stored: Vec<[f32; 3]> = mesh.vertices.iter().map(|v| v.position).collect();
    assert!(
        worst(&got, &stored) <= GPU_TOLERANCE,
        "bind: {}",
        worst(&got, &stored)
    );
    // A bent pose: the GPU equals the CPU reference.
    let pose = skeleton.sample(&bend(), 0.0, Wrap::Clamp).unwrap();
    let matrices = skin_matrices(&skeleton, &pose);
    let cpu = skin(&mesh, &matrices).unwrap();
    let palette: Vec<Mat4> = matrices.iter().map(Affine::to_engine).collect();
    let got = gpu
        .read_back(&device, &queue, &palette, &Mat4::IDENTITY)
        .unwrap();
    let diff = worst(&got, &cpu);
    assert!(diff <= GPU_TOLERANCE, "bent: {diff}");
    // The pose moved the vertices (the comparison is not of two unmoved meshes).
    assert!(worst(&cpu, &stored) > 5.0);
    // Placed after the weighted sum (as the play window does): the CPU's model-space result, placed.
    let placed = Placement::new(
        [100.0, -50.0, 20.0],
        Rotator::new(0, 16384, 0),
        1.0,
        [1.0; 3],
    )
    .affine()
    .unwrap();
    let cpu_placed = place_all(&cpu, &placed);
    let got = gpu
        .read_back(&device, &queue, &palette, &placed.to_engine())
        .unwrap();
    assert!(
        worst(&got, &cpu_placed) <= GPU_TOLERANCE * 10.0,
        "placed: {}",
        worst(&got, &cpu_placed)
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

/// Each point through `placement`, rounded to `f32`.
fn place_all(points: &[[f32; 3]], placement: &Affine) -> Vec<[f32; 3]> {
    points
        .iter()
        // Positions of a few thousand uu: f64 to f32 rounds.
        .map(|p| placement.point(p.map(f64::from)).map(|c| c as f32))
        .collect()
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn a_weight_sum_off_one_is_not_scaled_by_the_placement() {
    // One vertex at (10, 0, 0) on the root with weight 0.999 (within the 1e-3 the reader allows), placed 3,600 uu
    // out. Skinned in model space and then placed, it lands 0.01 uu from where weight 1 puts it; skinned with the
    // placement inside the palette, the missing 0.001 would scale the whole world position: about 3.6 uu.
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let bones = vec![Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3]))];
    let mesh = SkeletalMesh::new(
        bones,
        vec![SkinVertex::new(
            [10.0, 0.0, 0.0],
            [0.0, 0.0],
            0,
            vec![Influence::new(0, 0.999)],
        )],
        Vec::new(),
        Vec::new(),
        Vec::new(),
    );
    let gpu = SkinnedMesh::new(
        &device,
        wgpu::TextureFormat::Rgba8UnormSrgb,
        &mesh,
        &[[0.0; 3]],
    )
    .unwrap();
    let placed = Placement::new([3600.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap();
    let got = gpu
        .read_back(&device, &queue, &[Mat4::IDENTITY], &placed.to_engine())
        .unwrap();
    assert!((got[0][0] - 3609.99).abs() < 1e-2, "{:?}", got[0]);
    // The old order, for contrast: the placement in the palette scales with the weight.
    let old = gpu
        .read_back(&device, &queue, &[placed.to_engine()], &Mat4::IDENTITY)
        .unwrap();
    assert!((old[0][0] - 3610.0).abs() > 3.0, "{:?}", old[0]);
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn bad_meshes_and_palettes_are_refused() {
    let Some((device, queue, _errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let mesh = strip();
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let gpu = SkinnedMesh::new(&device, format, &mesh, &bind_normals(&mesh)).unwrap();
    assert_eq!(gpu.bone_count(), 3);
    let id = Mat4::IDENTITY;
    assert!(gpu.read_back(&device, &queue, &[id; 2], &id).is_err());
    let mut nan = Mat4::IDENTITY;
    nan.cols[0][0] = f32::NAN;
    assert!(gpu.read_back(&device, &queue, &[nan, id, id], &id).is_err());
    assert!(gpu.read_back(&device, &queue, &[id; 3], &nan).is_err());
    assert!(SkinnedMesh::new(&device, format, &mesh, &[]).is_err());
    let mut stray = strip();
    stray.vertices[0].influences[0] = Influence::new(7, 1.0);
    assert!(SkinnedMesh::new(&device, format, &stray, &bind_normals(&stray)).is_err());
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn the_skinned_strip_is_drawn_where_the_cpu_puts_it() {
    // The strip, bent, placed 60 uu in front of a camera at the origin looking along +X: the centre pixel of a
    // 64 x 64 capture shows the flat skin colour over the clear colour, and a pixel far to the side does not.
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mesh = strip();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let mut gpu = SkinnedMesh::new(&device, format, &mesh, &bind_normals(&mesh)).unwrap();
    let bind = skeleton.bind_pose();
    // Turn the strip to face the camera: its X runs along the view's Y, centred on the view axis.
    let placed = Placement::new([60.0, -15.0, 0.0], Rotator::new(0, 16384, 0), 1.0, [1.0; 3])
        .affine()
        .unwrap();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &bind)
        .iter()
        .map(Affine::to_engine)
        .collect();
    let place = placed.to_engine();
    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let rgba =
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            // Clear to the scene's sky colour first, as the scene pass would.
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(crate::render::CLEAR),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &place)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap();
    let px = |x: usize, y: usize| &rgba[(y * 64 + x) * 4..][..3];
    let centre = px(32, 32);
    // The skin colour is redder than blue; the clear colour is bluer than red.
    assert!(centre[0] > centre[2], "centre {centre:?}");
    let corner = px(1, 1);
    assert!(corner[2] > corner[0], "corner {corner:?}");
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

/// Builds a synthetic `TextureAsset` (`PF_A8R8G8B8`, decoded to RGBA8) via `PackageBuilder` + `read_texture`.
fn solid_texture(rgba: [u8; 4], size: u32) -> ow_assets::texture::TextureAsset {
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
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
    payload.extend(words(&[1]));
    let bgra = [rgba[2], rgba[1], rgba[0], rgba[3]];
    let bytes = size * size * 4;
    payload.extend(words(&[0, bytes, bytes, 0]));
    for _ in 0..(size * size) {
        payload.extend_from_slice(&bgra);
    }
    payload.extend(words(&[size, size]));
    b.add_export(class, "SkinSynthTex", payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

/// Two side-by-side textured quads in the YZ plane at X = 0 (facing -X toward a camera at the origin looking along
/// +X): section 0 covers Y in [-24, 0], section 1 covers Y in [0, 24], Z in [-20, 20].
fn two_section_billboard() -> SkeletalMesh {
    let bones = vec![
        Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3])),
        Bone::new(
            "R_Weapon_Bone",
            Some(0),
            BoneTransform::new(ID, [5.0, 2.0, -3.0]),
        ),
    ];
    let w = vec![Influence::new(0, 1.0)];
    let vertices = vec![
        // Section 0 (left: Y in [-24, 0])
        SkinVertex::new([0.0, -24.0, -20.0], [0.0, 1.0], 0, w.clone()),
        SkinVertex::new([0.0, 0.0, -20.0], [1.0, 1.0], 1, w.clone()),
        SkinVertex::new([0.0, 0.0, 20.0], [1.0, 0.0], 2, w.clone()),
        SkinVertex::new([0.0, -24.0, 20.0], [0.0, 0.0], 3, w.clone()),
        // Section 1 (right: Y in [0, 24])
        SkinVertex::new([0.0, 0.0, -20.0], [0.0, 1.0], 4, w.clone()),
        SkinVertex::new([0.0, 24.0, -20.0], [1.0, 1.0], 5, w.clone()),
        SkinVertex::new([0.0, 24.0, 20.0], [1.0, 0.0], 6, w.clone()),
        SkinVertex::new([0.0, 0.0, 20.0], [0.0, 0.0], 7, w),
    ];
    // UE3 winding: cross(p1 - p0, p2 - p0) along +X so negated outward normal points along -X toward camera.
    let indices = vec![
        0, 1, 2, 0, 2, 3, // section 0
        4, 5, 6, 4, 6, 7, // section 1
    ];
    SkeletalMesh::new(
        bones,
        vertices,
        indices,
        vec![SkinSection::new(0, 0, 2), SkinSection::new(1, 6, 2)],
        vec!["LeftMat".into(), "RightMat".into()],
    )
}

#[test]
fn bone_world_affine_and_socket_world_affine_compose_rigidly() {
    let mesh = strip();
    let skeleton = Skeleton::new(&mesh).unwrap();
    // Bent pose: B1 sits at (10, 0, 0) rotated +90 deg about Z, so B2 (at local +10 X) sits at (10, 10, 0).
    let pose = skeleton.sample(&bend(), 0.0, Wrap::Clamp).unwrap();
    let placement = Placement::new([100.0, -20.0, 5.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap();

    // Exact and case-insensitive match agree.
    let b2_exact = bone_world_affine(&skeleton, &pose, &placement, "B2").unwrap();
    let b2_ci = bone_world_affine(&skeleton, &pose, &placement, "b2").unwrap();
    assert_eq!(b2_exact, b2_ci);
    assert!((b2_exact.translation[0] - 110.0).abs() < 1e-4);
    assert!((b2_exact.translation[1] - -10.0).abs() < 1e-4);
    assert!((b2_exact.translation[2] - 5.0).abs() < 1e-4);

    // Socket offset along B2's local +X moves along world +Y (rotated by B1 +90 Z) and -Z (rotated by B2 -45 Y).
    let muzzle_rel = Placement::new([10.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3]);
    let muzzle_world = socket_world_affine(&skeleton, &pose, &placement, "B2", &muzzle_rel).unwrap();
    let expected = b2_exact.point([10.0, 0.0, 0.0]);
    for k in 0..3 {
        assert!(
            (muzzle_world.translation[k] - expected[k]).abs() < 1e-4,
            "axis {k}: got {} expected {}",
            muzzle_world.translation[k],
            expected[k]
        );
    }

    // Missing bone, mismatched pose length, and non-finite placement return None.
    assert!(bone_world_affine(&skeleton, &pose, &placement, "NoSuchBone").is_none());
    let mut bad_placement = placement;
    bad_placement.translation[0] = f64::NAN;
    assert!(bone_world_affine(&skeleton, &pose, &bad_placement, "B2").is_none());
    let mut short_pose = pose.clone();
    short_pose.model.pop();
    assert!(bone_world_affine(&skeleton, &short_pose, &placement, "B2").is_none());
}

#[test]
fn skinned_material_input_defaults_and_builders() {
    let def = SkinnedMaterialInput::default();
    assert!(def.diffuse.is_none());
    assert!(def.normal.is_none());
    assert!(def.emissive.is_none());
    assert_eq!(def.diffuse_tint, [1.0, 1.0, 1.0]);
    assert_eq!(def.emissive_color, [0.0, 0.0, 0.0]);
    assert_eq!(def.color_fallback, SKIN_COLOR);
    assert_eq!(def.alpha_clip, None);

    let custom = SkinnedMaterialInput::flat([0.2, 0.4, 0.6])
        .with_diffuse_tint([0.8, 0.9, 1.0])
        .with_emissive_color([1.5, 0.2, 0.8])
        .with_alpha_clip(Some(0.5));
    assert_eq!(custom.color_fallback, [0.2, 0.4, 0.6]);
    assert_eq!(custom.diffuse_tint, [0.8, 0.9, 1.0]);
    assert_eq!(custom.emissive_color, [1.5, 0.2, 0.8]);
    assert_eq!(custom.alpha_clip, Some(0.5));
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn textured_normal_mapped_emissive_skinned_mesh_renders_and_preserves_readback() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mesh = two_section_billboard();
    let skeleton = Skeleton::new(&mesh).unwrap();

    // Section 0: green diffuse + perturbed normal map + subtle emissive; Section 1: blue diffuse + strong red emissive.
    let green_tex = solid_texture([20, 230, 30, 255], 4);
    let tilted_nrm = solid_texture([180, 140, 240, 255], 4);
    let blue_tex = solid_texture([20, 40, 235, 255], 4);
    let red_emis = solid_texture([255, 40, 20, 255], 4);

    let mats = vec![
        SkinnedMaterialInput::default()
            .with_diffuse(Some(green_tex))
            .with_normal(Some(tilted_nrm)),
        SkinnedMaterialInput::default()
            .with_diffuse(Some(blue_tex))
            .with_emissive(Some(red_emis))
            .with_emissive_color([1.6, 0.0, 0.0]),
    ];

    let mut gpu = SkinnedMesh::new_textured(&device, &queue, format, &mesh, None, &mats).unwrap();
    assert_eq!(gpu.section_count(), 2);

    // Invalid material input is refused without corrupting state.
    let bad_mat = SkinnedMaterialInput::flat([f32::NAN, 0.5, 0.5]);
    assert!(gpu.set_section_materials(&device, &queue, &[bad_mat]).is_err());

    // Readback still matches CPU skinning to GPU_TOLERANCE.
    let bind = skeleton.bind_pose();
    let matrices = skin_matrices(&skeleton, &bind);
    let cpu = skin(&mesh, &matrices).unwrap();
    let palette: Vec<Mat4> = matrices.iter().map(Affine::to_engine).collect();
    let got = gpu
        .read_back(&device, &queue, &palette, &Mat4::IDENTITY)
        .unwrap();
    assert!(
        worst(&got, &cpu) <= GPU_TOLERANCE,
        "textured readback diff {}",
        worst(&got, &cpu)
    );

    // Draw at X = 50 in front of camera at origin looking along +X.
    let placed = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();
    let rgba =
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear black"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &placed)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap();

    let px = |x: usize, y: usize| &rgba[(y * 64 + x) * 4..][..3];
    // Left section (Y < 0 -> screen left) is green-dominant; right section (Y > 0 -> screen right) has blue diffuse + red emissive.
    let left = px(20, 32);
    let right = px(44, 32);
    assert!(
        left[1] > left[0] && left[1] > left[2],
        "expected green-dominant left section, got {left:?}"
    );
    assert!(
        right[0] > 120 && right[2] > 100 && right[0] > right[1],
        "expected red-emissive + blue-diffuse right section, got {right:?}"
    );

    // Replace materials dynamically via set_section_materials: section 0 alpha-clipped out, section 1 opaque blue.
    let low_alpha = solid_texture([240, 240, 240, 40], 4);
    let opaque_blue = solid_texture([20, 40, 235, 255], 4);
    gpu.set_section_materials(
        &device,
        &queue,
        &[
            SkinnedMaterialInput::default()
                .with_diffuse(Some(low_alpha))
                .with_alpha_clip(Some(0.5)),
            SkinnedMaterialInput::default().with_diffuse(Some(opaque_blue)),
        ],
    )
    .unwrap();
    let rgba_clipped =
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear black 2"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &placed)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap();
    let left_clipped = &rgba_clipped[(32 * 64 + 20) * 4..][..3];
    let right_kept = &rgba_clipped[(32 * 64 + 44) * 4..][..3];
    assert_eq!(left_clipped, &[0, 0, 0], "section 0 should be alpha-clipped");
    assert!(
        right_kept[2] > right_kept[0] && right_kept[2] > 60,
        "section 1 should remain opaque blue, got {right_kept:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn two_skinned_meshes_sharing_first_person_depth_occlude_correctly() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mesh = two_section_billboard();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let bind = skeleton.bind_pose();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &bind)
        .iter()
        .map(Affine::to_engine)
        .collect();

    let mut mesh_a =
        SkinnedMesh::new_with_color(&device, format, &mesh, &bind_normals(&mesh), [0.9, 0.1, 0.1])
            .unwrap();
    let mesh_b =
        SkinnedMesh::new_with_color(&device, format, &mesh, &bind_normals(&mesh), [0.1, 0.15, 0.9])
            .unwrap();

    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    let place_at = |x: f32| {
        Placement::new([x, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine()
    };

    // Case 1: Red mesh_a at X = 40 (closer), Blue mesh_b at X = 75 (farther) drawn into mesh_a's depth -> red wins.
    let rgba_red_front =
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            mesh_a.skin(&queue, encoder, &palette, &place_at(40.0))?;
            mesh_b.skin(&queue, encoder, &palette, &place_at(75.0))?;
            mesh_a.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            let fp_depth = mesh_a.depth_texture_view().expect("depth created by draw");
            mesh_b.draw_into_depth(&queue, encoder, view, fp_depth, &vp, &lighting);
            Ok(())
        })
        .unwrap();
    let c1 = &rgba_red_front[(32 * 64 + 32) * 4..][..3];
    assert!(
        c1[0] > c1[2] + 60,
        "closer red mesh_a must occlude farther blue mesh_b: {c1:?}"
    );

    // Case 2: Red mesh_a at X = 75 (farther), Blue mesh_b at X = 40 (closer) drawn into mesh_a's depth -> blue wins.
    let rgba_blue_front =
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            mesh_a.skin(&queue, encoder, &palette, &place_at(75.0))?;
            mesh_b.skin(&queue, encoder, &palette, &place_at(40.0))?;
            mesh_a.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            let fp_depth = mesh_a.depth_texture_view().expect("depth created by draw");
            mesh_b.draw_into_depth(&queue, encoder, view, fp_depth, &vp, &lighting);
            Ok(())
        })
        .unwrap();
    let c2 = &rgba_blue_front[(32 * 64 + 32) * 4..][..3];
    assert!(
        c2[2] > c2[0] + 60,
        "closer blue mesh_b must occlude farther red mesh_a: {c2:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

/// Builds a custom `width x height` RGBA8 synthetic `TextureAsset` via `PackageBuilder` + `read_texture`.
fn custom_texture(width: u32, height: u32, rgba_pixels: &[[u8; 4]]) -> ow_assets::texture::TextureAsset {
    use ow_package::package::Package;
    use ow_package::props::NoArrayTypes;
    use ow_package::testkit::{PackageBuilder, words};

    assert_eq!(rgba_pixels.len(), (width * height) as usize);
    let mut b = PackageBuilder::new_empty();
    b.names(["None"]);
    let class = b.add_import("Core", "Class", 0, "Texture2D");
    let mut payload = words(&[0]);
    let detail = b.fname("EPixelFormat", 0);
    let value = b.fname("PF_A8R8G8B8", 0);
    payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
    payload.extend(b.none());
    payload.extend(vec![0u8; 16]);
    payload.extend(words(&[1]));
    let bytes = width * height * 4;
    payload.extend(words(&[0, bytes, bytes, 0]));
    for rgba in rgba_pixels {
        payload.extend_from_slice(&[rgba[2], rgba[1], rgba[0], rgba[3]]);
    }
    payload.extend(words(&[width, height]));
    b.add_export(class, "SkinCustomTex", payload);
    let package = Package::from_decoded(Default::default(), "synth".into(), b.build()).unwrap();
    ow_assets::texture::read_texture(&package, 1, 4, &NoArrayTypes, std::path::Path::new("."))
        .unwrap()
}

#[test]
fn bind_tangents_computes_uv_basis_and_handles_degenerate_uvs() {
    let mesh = two_section_billboard();
    let normals = bind_normals(&mesh);
    let tangents = bind_tangents(&mesh, &normals);
    assert_eq!(tangents.len(), mesh.vertices.len());
    for (t, n) in tangents.iter().zip(&normals) {
        assert!(t.iter().all(|c| c.is_finite()));
        let len = ow_core::num::sqrt_f64(
            f64::from(t[0]) * f64::from(t[0])
                + f64::from(t[1]) * f64::from(t[1])
                + f64::from(t[2]) * f64::from(t[2]),
        );
        assert!((len - 1.0).abs() < 1e-4, "unit tangent expected: {t:?}");
        let dot = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
        assert!(dot.abs() < 1e-4, "tangent must be orthogonal to normal: dot={dot}");
        assert!(t[3] == 1.0 || t[3] == -1.0, "handedness must be +-1: {t:?}");
        // Section quads increase U along +Y, so tangent should point along +Y.
        assert!(t[1] > 0.99, "expected +Y tangent on billboard: {t:?}");
    }

    // Degenerate UVs (`strip()` has [0, 0] UVs on every vertex) still produce safe unit orthonormal tangents.
    let degen = strip();
    let dn = bind_normals(&degen);
    let dt = bind_tangents(&degen, &dn);
    assert_eq!(dt.len(), degen.vertices.len());
    for (t, n) in dt.iter().zip(&dn) {
        assert!(t.iter().all(|c| c.is_finite()));
        let len = ow_core::num::sqrt_f64(
            f64::from(t[0]) * f64::from(t[0])
                + f64::from(t[1]) * f64::from(t[1])
                + f64::from(t[2]) * f64::from(t[2]),
        );
        assert!((len - 1.0).abs() < 1e-4, "fallback tangent must be unit: {t:?}");
        let dot = t[0] * n[0] + t[1] * n[1] + t[2] * n[2];
        assert!(dot.abs() < 1e-4, "fallback tangent must be orthogonal: dot={dot}");
    }
}

#[test]
fn camera_eye_from_view_proj_recovers_arbitrary_cameras() {
    for (eye, rot) in [
        ([0.0, 0.0, 0.0], Rotator::default()),
        ([125.0, -340.5, 88.25], Rotator::new(4096, 12000, 0)),
        ([-2500.0, 1800.0, 420.0], Rotator::new(-8192, -24576, 3000)),
    ] {
        let view = crate::frame::view_matrix(eye, rot).unwrap();
        let proj = crate::frame::perspective_reverse_z_infinite(70.0, 16.0 / 9.0, 10.0).unwrap();
        let vp = proj.mul(&view);
        let recovered = camera_eye_from_view_proj(&vp).expect("recovered eye");
        for k in 0..3 {
            assert!(
                (recovered[k] - eye[k]).abs() < 1e-2,
                "axis {k}: got {} expected {}",
                recovered[k],
                eye[k]
            );
        }
    }
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn master_gun_gpu_shader_renders_zones_pattern_normals_and_ink_cleanly() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mesh = two_section_billboard();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let bind = skeleton.bind_pose();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &bind)
        .iter()
        .map(Affine::to_engine)
        .collect();

    // Stacked 4x4 p_Masks:
    // - Upper half (y = 0, 1): neutral highlight/shadow [128, 0, 0, 255]
    // - Lower half (y = 2, 3): left columns (x = 0, 1) -> Zone A [255, 0, 0, 255]; right columns (x = 2, 3) -> Zone B [0, 255, 0, 255]
    let mut masks_px = vec![[0u8, 0, 0, 255]; 16];
    for y in 0..2 {
        for x in 0..4 {
            masks_px[y * 4 + x] = [128, 0, 0, 255];
        }
    }
    for y in 2..4 {
        for x in 0..2 {
            masks_px[y * 4 + x] = [255, 0, 0, 255];
        }
        for x in 2..4 {
            masks_px[y * 4 + x] = [0, 255, 0, 255];
        }
    }
    let masks_tex = custom_texture(4, 4, &masks_px);
    let detail_tex = solid_texture([220, 220, 220, 255], 4);
    let normal_tex = solid_texture([190, 128, 240, 255], 4);
    let pattern_tex = solid_texture([40, 40, 255, 255], 4);

    let mg_params = MasterGunGpuParams {
        enabled: true,
        d_color: [0.2, 0.2, 0.2],
        midtone_a: [1.6, 0.1, 0.1],
        hilight_a: [2.0, 0.2, 0.2],
        shadow_a: [0.5, 0.05, 0.05],
        midtone_b: [0.1, 1.6, 0.1],
        hilight_b: [0.2, 2.0, 0.2],
        shadow_b: [0.05, 0.5, 0.05],
        pattern_color: [0.2, 0.4, 2.0],
        pattern_channel_scale: [1.0, 1.0, 0.0],
        pattern_scale_offset: [2.0, 2.0, 0.0, 0.0],
        replace_pattern: 0.8,
        wear: 0.5,
        spec_power: 32.0,
        detail_channel: 0,
        diffuse_scale: 0.55,
        ..MasterGunGpuParams::default()
    };

    // Section 0: Master_Gun with p_Masks (Zone A red on left, Zone B green on right), no pattern.
    // Section 1: Same Master_Gun + blue p_Pattern replacement enabled.
    let spec_no_pat = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_normal(Some(normal_tex.clone()))
        .with_masks(Some(masks_tex.clone()))
        .with_master_gun(Some(mg_params));
    let spec_with_pat = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex))
        .with_normal(Some(normal_tex))
        .with_masks(Some(masks_tex))
        .with_pattern(Some(pattern_tex))
        .with_master_gun(Some(mg_params));

    let mut gpu = SkinnedMesh::new_with_specs(
        &device,
        &queue,
        format,
        &mesh,
        None,
        &[spec_no_pat, spec_with_pat],
    )
    .unwrap();

    let placed = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    let render = |gpu: &mut SkinnedMesh, place: &Mat4| -> Vec<u8> {
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear mg"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, place)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap()
    };

    let rgba = render(&mut gpu, &placed);
    let px = |buf: &[u8], x: usize, y: usize| [buf[(y * 64 + x) * 4], buf[(y * 64 + x) * 4 + 1], buf[(y * 64 + x) * 4 + 2]];

    // Section 0 covers left half of billboard (screen x ~ 10..31): left sub-half (x=14) is Zone A (red),
    // right sub-half (x=27) is Zone B (green).
    let zone_a = px(&rgba, 14, 32);
    let zone_b = px(&rgba, 27, 32);
    // Section 1 covers right half (screen x ~ 33..54) with blue pattern replacement.
    let pat_px = px(&rgba, 44, 32);
    assert!(zone_a[0] > zone_a[1] + 40 && zone_a[0] > zone_a[2] + 40, "Zone A should be red-dominant: {zone_a:?}");
    assert!(zone_b[1] > zone_b[0] + 40 && zone_b[1] > zone_b[2] + 40, "Zone B should be green-dominant: {zone_b:?}");
    assert!(pat_px[2] > pat_px[0] + 30, "Pattern section should be blue-tinted: {pat_px:?}");

    // Grazing-angle yaw (~81 deg, ndotv ~= 0.15) triggers skinned comic ink edge contour vs ink_strength = 0.0.
    let grazing_place = Placement::new([50.0, 0.0, 0.0], Rotator::new(0, 14_800, 0), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let bright_ink = SkinnedMaterialSpec::flat([0.9, 0.9, 0.9]).with_ink_strength(0.65);
    let bright_no_ink = SkinnedMaterialSpec::flat([0.9, 0.9, 0.9]).with_ink_strength(0.0);
    gpu.set_section_material_specs(&device, &queue, &[bright_ink.clone(), bright_ink]).unwrap();
    let grazing_with_ink = render(&mut gpu, &grazing_place);
    gpu.set_section_material_specs(&device, &queue, &[bright_no_ink.clone(), bright_no_ink]).unwrap();
    let grazing_without_ink = render(&mut gpu, &grazing_place);
    let c_ink = px(&grazing_with_ink, 32, 32);
    let c_no_ink = px(&grazing_without_ink, 32, 32);
    assert!(
        i32::from(c_ink[0]) + 15 < i32::from(c_no_ink[0]),
        "grazing skinned surface should be darkened by comic ink contour: with={c_ink:?} without={c_no_ink:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn master_gun_gpu_shader_samples_uv1_broadcasts_pattern_channel_and_applies_decal_and_reflection() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;

    // Single billboard facing -X at X=50, where UV0 covers [0..1]^2 and UV1 is pinned to the RIGHT half [0.75, 0.5]
    // so sampling UV1 vs UV0 hits completely different halves of the 2x2 pattern and decal textures!
    let bones = vec![Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3]))];
    let v = |y: f32, z: f32, uv0: [f32; 2], uv1: [f32; 2], idx: usize| {
        SkinVertex::new([0.0, y, z], uv0, idx, vec![Influence::new(0, 1.0)]).with_uv1(uv1)
    };
    let mesh = SkeletalMesh::new(
        bones,
        vec![
            v(-20.0, -20.0, [0.0, 1.0], [0.75, 0.5], 0),
            v(20.0, -20.0, [1.0, 1.0], [0.75, 0.5], 1),
            v(20.0, 20.0, [1.0, 0.0], [0.75, 0.5], 2),
            v(-20.0, 20.0, [0.0, 0.0], [0.75, 0.5], 3),
        ],
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["M0".into()],
    );
    let skeleton = Skeleton::new(&mesh).unwrap();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &skeleton.bind_pose())
        .iter()
        .map(Affine::to_engine)
        .collect();
    let placed = Placement::new([50.0, 0.0, 0.0], Rotator::default(), 1.0, [1.0; 3])
        .affine()
        .unwrap()
        .to_engine();
    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    // Stacked 2x2 p_Masks: upper row neutral [0,0,0], lower row Zone A [255,0,0].
    let masks_tex = custom_texture(
        2,
        2,
        &[
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [255, 0, 0, 255],
            [255, 0, 0, 255],
        ],
    );
    let detail_tex = solid_texture([255, 255, 255, 255], 2);

    // 2x1 pattern texture: left texel (u<0.5) has R=255,G=0,B=0; right texel (u>=0.5, where UV1=0.75 lands!) has R=0,G=0,B=255.
    // With p_PatternChannel = [0, 0, 1] (single channel B), B=1.0 broadcasts to (1, 1, 1) -> neutral white!
    // If UV0 were sampled instead on the left half of the quad, B=0 would render black; if RGB weren't broadcast,
    // B-only would render pure blue instead of grayscale white!
    let pat_tex = custom_texture(2, 1, &[[255, 0, 0, 255], [0, 0, 255, 255]]);
    let mg_pat = MasterGunGpuParams {
        enabled: true,
        d_color: [0.0, 0.0, 0.0],
        midtone_a: [0.0, 0.0, 0.0],
        hilight_a: [0.0, 0.0, 0.0],
        shadow_a: [0.0, 0.0, 0.0],
        pattern_color: [1.0, 1.0, 1.0],
        pattern_channels: [0.0, 0.0, 1.0],
        pattern_channel_scale: [1.0, 0.0, 0.0],
        pattern_scale_offset: [1.0, 1.0, 0.0, 0.0],
        replace_pattern: 1.0,
        detail_channel: 0,
        diffuse_scale: 1.0,
        ..MasterGunGpuParams::default()
    };
    let spec_pat = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_masks(Some(masks_tex.clone()))
        .with_pattern(Some(pat_tex))
        .with_master_gun(Some(mg_pat))
        .with_ink_strength(0.0);

    let mut gpu = SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec_pat]).unwrap();
    let render = |gpu: &mut SkinnedMesh| -> [u8; 3] {
        let rgba = crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear uv1"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &placed)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap();
        // Sample left side of quad (x=20, y=32) where UV0.x < 0.35 but UV1.x == 0.75!
        let off = (32 * 64 + 20) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2]]
    };
    let px_pat = render(&mut gpu);
    assert!(
        px_pat[0] > 150 && (i32::from(px_pat[0]) - i32::from(px_pat[2])).abs() <= 15,
        "UV1 single-channel B broadcast must render bright neutral grey/white even on UV0-left half: {px_pat:?}"
    );

    // Now test p_Decal on UV1 (single-channel B with p_UseFullColorDecal=0, p_ReplaceDecal=1, orange p_DecalColor)
    // and P_SimpleReflect brightening with add_reflection.
    let decal_tex = custom_texture(2, 1, &[[0, 0, 0, 255], [0, 0, 255, 255]]);
    let mg_decal = MasterGunGpuParams {
        enabled: true,
        d_color: [0.05, 0.05, 0.05],
        midtone_a: [0.05, 0.05, 0.05],
        hilight_a: [0.05, 0.05, 0.05],
        shadow_a: [0.05, 0.05, 0.05],
        decal_color: [1.5, 0.5, 0.05],
        decal_channels: [0.0, 0.0, 1.0],
        decal_channel_scale: [1.0, 0.0, 0.0],
        decal_scale_offset: [1.0, 1.0, 0.0, 0.0],
        decal_rotate: 0.0,
        use_full_color_decal: 0.0,
        replace_decal: 1.0,
        reflect_color: [1.0, 1.0, 1.0],
        reflect_channel_scale: [1.0, 0.0, 0.0],
        reflect_color_scale: 0.0,
        detail_channel: 0,
        diffuse_scale: 1.0,
        ..MasterGunGpuParams::default()
    };
    let spec_decal = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_masks(Some(masks_tex.clone()))
        .with_master_gun(Some(mg_decal))
        .with_decal(Some(decal_tex.clone()))
        .with_decal_address([TexAddressMode::Clamp; 2])
        .with_ink_strength(0.0);
    gpu.set_section_material_specs(&device, &queue, &[spec_decal]).unwrap();
    let px_decal = render(&mut gpu);
    assert!(
        px_decal[0] > px_decal[2] + 100 && px_decal[1] > px_decal[2] + 40,
        "UV1 single-channel decal must tint orange over dark base: {px_decal:?}"
    );

    // Adding bright P_SimpleReflect with reflect_color_scale=0.0 lifts blue channel visibly via add_reflection.
    let refl_tex = solid_texture([200, 200, 200, 255], 2);
    let spec_refl = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex))
        .with_masks(Some(masks_tex))
        .with_master_gun(Some(mg_decal))
        .with_decal(Some(decal_tex))
        .with_reflect(Some(refl_tex))
        .with_ink_strength(0.0);
    gpu.set_section_material_specs(&device, &queue, &[spec_refl]).unwrap();
    let px_refl = render(&mut gpu);
    assert!(
        px_refl[2] > px_decal[2] + 40,
        "P_SimpleReflect add_reflection must lift luminance: without={px_decal:?} with={px_refl:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn master_gun_gpu_emissive_mask_view_space_reflect_and_hdr_chrome_calibration() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;

    // Flat quad facing -X at X=50, UV0 spanning [0..1]^2.
    let bones = vec![Bone::new("Root", None, BoneTransform::new(ID, [0.0; 3]))];
    let v = |y: f32, z: f32, uv: [f32; 2], idx: usize| {
        SkinVertex::new([0.0, y, z], uv, idx, vec![Influence::new(0, 1.0)])
    };
    let mesh = SkeletalMesh::new(
        bones,
        vec![
            v(-20.0, -20.0, [0.0, 1.0], 0),
            v(20.0, -20.0, [1.0, 1.0], 1),
            v(20.0, 20.0, [1.0, 0.0], 2),
            v(-20.0, 20.0, [0.0, 0.0], 3),
        ],
        vec![0, 1, 2, 0, 2, 3],
        vec![SkinSection::new(0, 0, 2)],
        vec!["M0".into()],
    );
    let skeleton = Skeleton::new(&mesh).unwrap();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &skeleton.bind_pose())
        .iter()
        .map(Affine::to_engine)
        .collect();
    let lighting = crate::render::Lighting::viewer();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    let render_px = |gpu: &mut SkinnedMesh, yaw: i32, sx: usize, sy: usize| -> [u8; 3] {
        let place = Placement::new([50.0, 0.0, 0.0], Rotator::new(0, yaw, 0), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        let rgba = crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear emis refl"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &place)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &lighting);
            Ok(())
        })
        .unwrap();
        let off = (sy * 64 + sx) * 4;
        [rgba[off], rgba[off + 1], rgba[off + 2]]
    };

    // 1. Elemental emissive glow through p_NormalScopesEmissive.b:
    //    4x1 packed normal map: left two texels B=0 (no glow at u=0.25), right two texels B=255 (full fire glow at u=0.75).
    let nrm_masked = custom_texture(
        4,
        1,
        &[
            [128, 128, 0, 255],
            [128, 128, 0, 255],
            [128, 128, 255, 255],
            [128, 128, 255, 255],
        ],
    );
    let masks_tex = custom_texture(
        2,
        2,
        &[
            [0, 0, 0, 255],
            [0, 0, 0, 255],
            [255, 0, 0, 255],
            [255, 0, 0, 255],
        ],
    );
    let detail_tex = solid_texture([180, 180, 180, 255], 2);
    let mg_fire = MasterGunGpuParams {
        enabled: true,
        d_color: [0.15, 0.20, 0.30],
        midtone_a: [0.15, 0.20, 0.30],
        hilight_a: [0.20, 0.25, 0.35],
        shadow_a: [0.08, 0.10, 0.15],
        detail_channel: 2,
        diffuse_scale: 0.50,
        emissive_color: [4.02, 0.27, 0.0],
        ..MasterGunGpuParams::default()
    };
    let spec_fire = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_normal(Some(nrm_masked))
        .with_masks(Some(masks_tex.clone()))
        .with_master_gun(Some(mg_fire))
        .with_ink_strength(0.0);

    let mut gpu = SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec_fire]).unwrap();
    let px_steel = render_px(&mut gpu, 0, 22, 32);
    let px_glow = render_px(&mut gpu, 0, 42, 32);
    assert!(
        px_steel[2] >= px_steel[0],
        "unmasked B=0 half should stay cool steel without fire glow: {px_steel:?}"
    );
    assert!(
        px_glow[0] > 230 && px_glow[0] > px_glow[2] + 150,
        "masked B=1 half must glow bright fire red-orange from p_EmissiveColor: {px_glow:?}"
    );

    // Without a normal map, Master_Gun must NOT flood the whole surface with unmasked emissive.
    let spec_no_nrm = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_masks(Some(masks_tex.clone()))
        .with_master_gun(Some(mg_fire))
        .with_ink_strength(0.0);
    gpu.set_section_material_specs(&device, &queue, &[spec_no_nrm]).unwrap();
    let px_no_nrm = render_px(&mut gpu, 0, 44, 32);
    assert!(
        px_no_nrm[0] < 140 && px_no_nrm[2] >= px_no_nrm[0],
        "missing p_NormalScopesEmissive must not flood surface with fire glow: {px_no_nrm:?}"
    );

    // 2. View-space P_SimpleReflect lookup + diffuse_scale = 0.50 on HDR chrome (Mati_VladofEpic-like):
    //    4x4 GlossyC-like reflection map: bright white center (1..=2, 1..=2), black outer border.
    let mut glossy_px = vec![[0u8, 0, 0, 255]; 16];
    for y in 1..3 {
        for x in 1..3 {
            glossy_px[y * 4 + x] = [255, 255, 255, 255];
        }
    }
    let glossy_tex = custom_texture(4, 4, &glossy_px);
    let flat_nrm = solid_texture([128, 128, 0, 255], 2);
    let mg_chrome = MasterGunGpuParams {
        enabled: true,
        d_color: [1.14, 1.29, 1.68],
        midtone_a: [1.37, 1.42, 1.51],
        hilight_a: [1.75, 2.07, 3.23],
        shadow_a: [0.30, 0.35, 0.45],
        reflect_color: [1.896, 2.125, 2.351],
        reflect_channel_scale: [1.0, 1.0, 1.0],
        reflect_color_scale: 1.0,
        detail_channel: 2,
        diffuse_scale: 0.50,
        ..MasterGunGpuParams::default()
    };
    let spec_chrome = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex))
        .with_normal(Some(flat_nrm))
        .with_masks(Some(masks_tex))
        .with_reflect(Some(glossy_tex))
        .with_master_gun(Some(mg_chrome))
        .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH);
    gpu.set_section_material_specs(&device, &queue, &[spec_chrome]).unwrap();

    // Head-on (yaw=0): reflection reflects straight back into GlossyC center -> bright highlight.
    // Angled 45 deg (yaw=8192): view-space reflection shifts to dark border -> crisp metallic steel, no washout!
    let px_head_on = render_px(&mut gpu, 0, 32, 32);
    let px_angled = render_px(&mut gpu, 8192, 32, 32);
    assert!(
        i32::from(px_head_on[0]) > i32::from(px_angled[0]) + 40,
        "view-space P_SimpleReflect must hit dark border on angled receiver vs bright center head-on: head_on={px_head_on:?} angled={px_angled:?}"
    );
    assert!(
        px_angled[0] < 220 && px_angled[2] >= px_angled[0],
        "angled HDR chrome with diffuse_scale=0.50 must stay cool steel without washing out to white: {px_angled:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}

#[test]
fn pack_material_uniform_packs_and_sanitizes_specular_metallic_and_rim_channels() {
    let spec = SkinnedMaterialSpec::flat([0.4, 0.5, 0.6])
        .with_specular_intensity(0.75)
        .with_specular_power(42.0)
        .with_metallic(0.8)
        .with_rim_strength(0.30)
        .with_ink_strength(DEFAULT_WEAPON_INK_STRENGTH);
    assert_eq!(spec.specular_intensity, 0.75);
    assert_eq!(spec.specular_power, 42.0);
    assert_eq!(spec.metallic, 0.8);
    assert_eq!(spec.rim_strength, 0.30);
    assert_eq!(spec.ink_strength, DEFAULT_WEAPON_INK_STRENGTH);

    let mg = MasterGunGpuParams {
        enabled: true,
        spec_power: 36.0,
        ..MasterGunGpuParams::default()
    };
    // Calling `with_specular_power` on a spec carrying `master_gun` also updates `mg.spec_power`.
    let mg_spec = SkinnedMaterialSpec::flat([0.4, 0.5, 0.6])
        .with_master_gun(Some(mg))
        .with_specular_power(64.0);
    assert_eq!(mg_spec.specular_power, 64.0);
    assert_eq!(mg_spec.master_gun.unwrap().spec_power, 64.0);
    let bytes = pack_material_uniform(
        [1.0, 1.0, 1.0],
        [0.0, 0.0, 0.0],
        -1.0,
        [1.0, 1.0, 0.0, 0.0],
        Some(mg),
        true,
        false,
        false,
        false,
        DEFAULT_WEAPON_INK_STRENGTH,
        0.75,
        42.0,
        0.8,
        0.30,
    );
    assert_eq!(bytes.len(), MATERIAL_BYTES as usize);
    let f = |slot: usize| f32::from_le_bytes(bytes[slot * 4..(slot + 1) * 4].try_into().unwrap());
    // Row 4 (slots 16..20): mg_flags2 (z=specular_intensity, w=specular_power)
    assert!((f(18) - 0.75).abs() < 1e-6);
    assert!((f(19) - 42.0).abs() < 1e-6);
    // Row 14 (slot 59): mg_sh_c.w = mg.spec_power
    assert!((f(59) - 36.0).abs() < 1e-6);
    // Row 18 (slot 75): mg_pattern_mask.w = metallic
    assert!((f(75) - 0.8).abs() < 1e-6);
    // Row 23 (slot 95): mg_reflect_color.w = ink_strength
    assert!((f(95) - DEFAULT_WEAPON_INK_STRENGTH).abs() < 1e-6);
    // Row 24 (slot 99): mg_reflect_ch_scale.w = rim_strength
    assert!((f(99) - 0.30).abs() < 1e-6);

    // Non-finite inputs sanitize cleanly to calibrated defaults.
    let bad = pack_material_uniform(
        [1.0; 3],
        [0.0; 3],
        -1.0,
        [0.0; 4],
        None,
        false,
        false,
        false,
        false,
        f32::NAN,
        f32::INFINITY,
        f32::NAN,
        f32::NEG_INFINITY,
        f32::NAN,
    );
    let bf = |slot: usize| f32::from_le_bytes(bad[slot * 4..(slot + 1) * 4].try_into().unwrap());
    assert_eq!(bf(18), DEFAULT_SKINNED_SPECULAR_INTENSITY);
    assert_eq!(bf(19), DEFAULT_SKINNED_SPECULAR_POWER);
    assert_eq!(bf(75), 0.0);
    assert_eq!(bf(95), DEFAULT_SKINNED_INK_STRENGTH);
    assert_eq!(bf(99), DEFAULT_SKINNED_RIM_STRENGTH);
}

#[test]
#[ignore = "needs a GPU adapter or the software fallback"]
fn upgraded_skinned_shader_renders_blinn_phong_specular_rim_and_validates_inputs() {
    let Some((device, queue, errors)) = headless() else {
        panic!("no adapter, not even the software fallback");
    };
    let format = wgpu::TextureFormat::Rgba8UnormSrgb;
    let mesh = two_section_billboard();
    let skeleton = Skeleton::new(&mesh).unwrap();
    let palette: Vec<Mat4> = skin_matrices(&skeleton, &skeleton.bind_pose())
        .iter()
        .map(Affine::to_engine)
        .collect();
    let camera = crate::camera::FlyCamera::at([0.0; 3], Rotator::default());
    let vp = camera.view_projection(64, 64).unwrap();

    // Sun directly behind camera along -X so half-vector aligns with quad normal (-1, 0, 0) for peak Blinn-Phong!
    let mut sun_lit = crate::render::Lighting::viewer();
    sun_lit.sun_direction = [-1.0, 0.0, 0.0];
    sun_lit.sun = [1.0, 0.95, 0.90];
    sun_lit.sky_upper = [0.25, 0.45, 0.85];
    sun_lit.sky_lower = [0.10, 0.12, 0.16];
    sun_lit.exposure = 0.8;

    let masks_tex = custom_texture(
        2,
        2,
        &[
            [220, 0, 0, 255],
            [220, 0, 0, 255],
            [255, 0, 0, 255],
            [255, 0, 0, 255],
        ],
    );
    let detail_tex = solid_texture([180, 180, 180, 255], 2);
    let flat_nrm = solid_texture([128, 128, 255, 255], 2);
    let mg = MasterGunGpuParams {
        enabled: true,
        d_color: [0.20, 0.24, 0.30],
        midtone_a: [0.20, 0.24, 0.30],
        hilight_a: [0.24, 0.28, 0.36],
        shadow_a: [0.10, 0.12, 0.15],
        spec_power: 24.0,
        detail_channel: 0,
        diffuse_scale: 0.50,
        ..MasterGunGpuParams::default()
    };

    let spec_shiny = SkinnedMaterialInput::default()
        .with_diffuse(Some(detail_tex.clone()))
        .with_normal(Some(flat_nrm.clone()))
        .with_masks(Some(masks_tex.clone()))
        .with_master_gun(Some(mg))
        .with_specular_intensity(1.2)
        .with_metallic(0.85)
        .with_rim_strength(0.0)
        .with_ink_strength(0.0);
    let spec_matte = spec_shiny.clone().with_specular_intensity(0.0);

    let mut gpu =
        SkinnedMesh::new_with_specs(&device, &queue, format, &mesh, None, &[spec_shiny, spec_matte])
            .unwrap();

    // Validation rejects out-of-range / non-finite specular, metallic, and rim values.
    assert!(
        gpu.set_section_material_specs(
            &device,
            &queue,
            &[SkinnedMaterialSpec::default().with_specular_intensity(f32::NAN)],
        )
        .is_err()
    );
    assert!(
        gpu.set_section_material_specs(
            &device,
            &queue,
            &[SkinnedMaterialSpec::default().with_specular_power(0.5)],
        )
        .is_err()
    );
    assert!(
        gpu.set_section_material_specs(
            &device,
            &queue,
            &[SkinnedMaterialSpec::default().with_metallic(1.5)],
        )
        .is_err()
    );
    assert!(
        gpu.set_section_material_specs(
            &device,
            &queue,
            &[SkinnedMaterialSpec::default().with_rim_strength(-0.1)],
        )
        .is_err()
    );

    let render = |gpu: &mut SkinnedMesh, yaw: i32| -> Vec<u8> {
        let place = Placement::new([50.0, 0.0, 0.0], Rotator::new(0, yaw, 0), 1.0, [1.0; 3])
            .affine()
            .unwrap()
            .to_engine();
        crate::anim::arms::capture_with(&device, &queue, format, (64, 64), &mut |encoder, view| {
            {
                let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("clear spec"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
            }
            gpu.skin(&queue, encoder, &palette, &place)?;
            gpu.draw(&device, &queue, encoder, view, (64, 64), &vp, &sun_lit);
            Ok(())
        })
        .unwrap()
    };

    // Section 0 (left, x=20) has Blinn-Phong metallic specular; Section 1 (right, x=44) has specular=0.
    let rgba_spec = render(&mut gpu, 0);
    let px = |buf: &[u8], x: usize, y: usize| {
        let off = (y * 64 + x) * 4;
        [buf[off], buf[off + 1], buf[off + 2]]
    };
    let shiny_px = px(&rgba_spec, 20, 32);
    let matte_px = px(&rgba_spec, 44, 32);
    assert!(
        i32::from(shiny_px[0]) > i32::from(matte_px[0]) + 30
            && i32::from(shiny_px[2]) > i32::from(matte_px[2]) + 30,
        "Blinn-Phong metallic specular must noticeably brighten sun-aligned receiver: shiny={shiny_px:?} matte={matte_px:?}"
    );

    // Grazing yaw (~72 deg): rim_strength=0.90 visibly adds sky-tinted comic rim lighting vs rim_strength=0.0.
    let dark_tex = solid_texture([40, 40, 45, 255], 2);
    let rim_on = SkinnedMaterialInput::default()
        .with_diffuse(Some(dark_tex.clone()))
        .into_spec()
        .with_specular_intensity(0.0)
        .with_rim_strength(0.90)
        .with_ink_strength(0.0);
    let rim_off = SkinnedMaterialInput::default()
        .with_diffuse(Some(dark_tex))
        .into_spec()
        .with_specular_intensity(0.0)
        .with_rim_strength(0.0)
        .with_ink_strength(0.0);
    gpu.set_section_material_specs(&device, &queue, &[rim_on.clone(), rim_on]).unwrap();
    let rgba_rim_on = render(&mut gpu, 13_000);
    gpu.set_section_material_specs(&device, &queue, &[rim_off.clone(), rim_off]).unwrap();
    let rgba_rim_off = render(&mut gpu, 13_000);
    let p_rim_on = px(&rgba_rim_on, 32, 32);
    let p_rim_off = px(&rgba_rim_off, 32, 32);
    assert!(
        i32::from(p_rim_on[2]) > i32::from(p_rim_off[2]) + 25,
        "BL2 comic rim light must visibly lift grazing silhouette blue/sky channel: on={p_rim_on:?} off={p_rim_off:?}"
    );
    assert_eq!(errors.lock().unwrap().as_slice(), &[] as &[String]);
}
