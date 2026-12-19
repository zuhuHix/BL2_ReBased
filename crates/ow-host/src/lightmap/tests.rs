//! Owner: lane H9-LIGHTMAPS. Tests of the light map tail parser on invented bytes (AGENTS.md rule 9): every count,
//! reference, scale and sample is made up.

use super::*;

/// A tail under construction, with the absolute position it will sit at.
struct Tail {
    bytes: Vec<u8>,
    at: usize,
}

impl Tail {
    fn new(at: usize) -> Tail {
        Tail {
            bytes: Vec::new(),
            at,
        }
    }
    fn word(&mut self, v: i32) -> &mut Tail {
        self.bytes.extend(v.to_le_bytes());
        self
    }
    fn float(&mut self, v: f32) -> &mut Tail {
        self.bytes.extend(v.to_le_bytes());
        self
    }
    fn vector(&mut self, v: [f32; 3]) -> &mut Tail {
        v.iter().for_each(|f| {
            self.float(*f);
        });
        self
    }
    fn byte(&mut self, b: u8) -> &mut Tail {
        self.bytes.push(b);
        self
    }
    /// A bulk array of 8-byte samples whose offset word is `shift` away from the data's real position.
    fn bulk(&mut self, samples: &[[u8; 8]], shift: i32) -> &mut Tail {
        let n = i32::try_from(samples.len()).unwrap();
        self.word(0).word(n).word(n * 8);
        let data_at = i32::try_from(self.at + self.bytes.len() + 4).unwrap();
        self.word(data_at + shift);
        samples.iter().for_each(|s| self.bytes.extend(s));
        self
    }
}

/// One LOD with a texture light map: shadow map 5, two light GUIDs, textures 7 and 8.
fn texture_lod(t: &mut Tail) {
    t.word(1).word(5).word(0).word(2).word(2);
    t.bytes.extend([0xabu8; 32]);
    t.word(7).vector([1.0, 1.0, 1.0]);
    t.word(8).vector([4.5, 4.5, 4.5]);
    t.word(0).vector([0.0; 3]);
    t.float(0.25).float(0.5).float(0.125).float(0.0625).byte(0);
}

#[test]
fn a_texture_light_map_parses_to_its_fields() {
    let mut t = Tail::new(1000);
    t.word(1);
    texture_lod(&mut t);
    let lods = parse_lods(&t.bytes, t.at).unwrap();
    assert_eq!(lods.len(), 1);
    assert_eq!(
        (lods[0].shadow_maps.as_slice(), lods[0].override_colors_count()),
        (&[5][..], None)
    );
    assert_eq!(
        lods[0].light_map,
        RawLightMap::Texture {
            guids: 2,
            textures: [7, 8, 0],
            scales: [[1.0; 3], [4.5; 3], [0.0; 3]],
            uv_scale: [0.25, 0.5],
            uv_bias: [0.125, 0.0625],
        }
    );
    // A component with no LODs is the one word; the smallest LOD is 13 bytes.
    assert_eq!(parse_lods(&0i32.to_le_bytes(), 0).unwrap(), Vec::new());
    let mut bare = Tail::new(0);
    bare.word(1).word(0).word(0).word(0).byte(0);
    assert_eq!(
        parse_lods(&bare.bytes, 0).unwrap()[0].light_map,
        RawLightMap::None
    );
}

#[test]
fn a_vertex_light_map_checks_its_bulk_offsets_and_override_colours() {
    let samples = [[1, 2, 3, 0, 4, 5, 6, 0], [7, 8, 9, 0, 10, 11, 12, 0]];
    let build = |shift: i32, second: &[[u8; 8]], flag: u8| {
        let mut t = Tail::new(5000);
        t.word(1).word(0).word(1).word(9).word(1).word(0).word(3);
        t.bulk(&samples, shift);
        t.vector([1.0; 3]).vector([2.0; 3]).vector([3.0; 3]);
        t.bulk(second, 0);
        t.byte(flag);
        if flag == 1 {
            t.word(4).word(2).word(4).word(2).word(-1).word(-2);
        }
        t
    };
    let t = build(0, &[], 1);
    let lods = parse_lods(&t.bytes, t.at).unwrap();
    assert_eq!(lods[0].shadow_vertex_buffers, vec![9]);
    assert_eq!(lods[0].override_colors_count(), Some(2));
    match &lods[0].light_map {
        RawLightMap::Vertex {
            owner,
            samples: s,
            scales,
            ..
        } => {
            assert_eq!(
                (*owner, s.as_slice(), scales[1]),
                (3, &samples[..], [2.0; 3])
            );
        }
        other => panic!("{other:?}"),
    }
    // The offset word must be the data's own position.
    assert!(
        parse_lods(&build(4, &[], 0).bytes, 5000)
            .unwrap_err()
            .contains("is not its position")
    );
    // Read at another position, the same bytes do not check.
    assert!(parse_lods(&build(0, &[], 0).bytes, 5004).is_err());
    // A second sample array that is not empty is refused (Sanctuary has none to fit it to).
    assert!(
        parse_lods(&build(0, &samples, 0).bytes, 5000)
            .unwrap_err()
            .contains("second")
    );
    // A flag byte other than 0 or 1.
    assert!(
        parse_lods(&build(0, &[], 2).bytes, 5000)
            .unwrap_err()
            .contains("flag")
    );
}

#[test]
fn a_tail_must_be_consumed_exactly() {
    let mut t = Tail::new(0);
    t.word(1);
    texture_lod(&mut t);
    let mut longer = t.bytes.clone();
    longer.push(0);
    assert!(parse_lods(&longer, 0).unwrap_err().contains("left after"));
    let shorter = &t.bytes[..t.bytes.len() - 1];
    assert!(parse_lods(shorter, 0).unwrap_err().contains("ends before"));
    // A count past what is left, and an unknown light map type.
    assert!(
        parse_lods(&[2, 0, 0, 0], 0)
            .unwrap_err()
            .contains("past the tail")
    );
    let mut odd = Tail::new(0);
    odd.word(1).word(0).word(0).word(3).byte(0);
    assert!(parse_lods(&odd.bytes, 0).unwrap_err().contains("type 3"));
    // A non-finite scale.
    let mut nan = t.bytes.clone();
    let at = 4 * 7 + 32 + 4;
    nan[at..at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(parse_lods(&nan, 0).unwrap_err().contains("non-finite"));
}

#[test]
#[ignore = "reads the installed game (OW_BL2_ROOT); writes local/p2/h9-lightmaps/"]
fn sanctuary_lighting_on_the_installed_game() {
    use crate::lighting::SceneLights;
    use crate::scene::SceneAssets;
    use ow_defs::identity::IdentityPolicy;
    use ow_object::heap::ObjectSpace;
    use std::fmt::Write as _;
    let root = std::env::var_os("OW_BL2_ROOT").expect("set OW_BL2_ROOT to the install folder");
    let install = crate::find_install(std::path::Path::new(&root)).expect("an install");
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/p2/h9-lightmaps");
    std::fs::create_dir_all(&out).expect("the output folder");
    let mut defs = DefStore::open(
        install.cooked.clone(),
        IdentityPolicy::FirstInScanOrder,
        ow_core::ParityMode::Off,
    )
    .expect("the store");
    let mut space = ObjectSpace::new();
    let map = ow_core::PackageName::parse("Sanctuary_P").unwrap();
    let scene = Scene::load(
        &mut defs,
        &mut space,
        &SceneAssets::new(install.cooked.clone()),
        &map,
    )
    .expect("the scene");
    let lights = SceneLights::read(&mut defs, &mut space, &scene);
    let guid = lights.sun.as_ref().and_then(|s| s.light_guid);
    let started = std::time::Instant::now();
    let lighting = SceneLighting::read(&defs, &scene, guid);
    let read_ms = started.elapsed().as_millis();
    let mut r = String::new();
    let _ = writeln!(r, "# H9 lighting: Sanctuary_P (local, counts only)");
    let _ = writeln!(r, "read {read_ms} ms; sun guid known: {}", guid.is_some());
    let _ = writeln!(r, "{:?}", lighting.census);
    let mut sets: ow_core::DetMap<usize, usize> = ow_core::DetMap::new();
    for v in lighting.uv_sets.values() {
        *sets.entry(*v).or_default() += 1;
    }
    let _ = writeln!(r, "meshes by LightMapCoordinateIndex: {sets:?}");
    let mut classes: ow_core::DetMap<String, (usize, usize)> = ow_core::DetMap::new();
    let mut failures = Vec::new();
    for (key, (class, _)) in lighting.textures.iter() {
        let e = classes.entry(class.clone()).or_default();
        match lighting.decode(&defs, &scene, key) {
            Ok(_) => e.0 += 1,
            Err(err) => {
                e.1 += 1;
                failures.push(format!("{key}: {err}"));
            }
        }
    }
    let _ = writeln!(
        r,
        "lighting textures (decoded, failed) by class: {classes:?}"
    );
    for f in failures.iter().take(10) {
        let _ = writeln!(r, "  decode failure: {f}");
    }
    for e in &lighting.errors {
        let _ = writeln!(r, "  refused: {e}");
    }
    // How the census's components become the plan's lit placements: hidden placements are not drawn.
    let plan = crate::draw::DrawPlan::build_lit(&scene, None, Some(&lighting));
    let (mut hidden_texture, mut hidden_shadowed) = (0usize, 0usize);
    for (key, p) in scene.placements.iter() {
        let Some(light) = lighting.components.get(key) else {
            continue;
        };
        if p.is_hidden() {
            hidden_texture +=
                usize::from(matches!(light.light_map, Some(LightMap::Texture { .. })));
            hidden_shadowed += usize::from(light.shadow.is_some());
        }
    }
    let st = plan.stats;
    let _ = writeln!(
        r,
        "plan: {} lit by a texture light map, {} per vertex, {} shadowed; hidden placements with a texture light \
         map {hidden_texture}, with a sun shadow map {hidden_shadowed}; not applied: {} light maps and {} shadow maps \
         without UVs, {} vertex mismatches",
        st.lit_texture,
        st.lit_vertex,
        st.shadowed,
        st.lightmap_no_uvs,
        st.shadow_no_uvs,
        st.lightmap_vertex_mismatch
    );
    std::fs::write(out.join("report.md"), &r).expect("report.md");
    print!("{r}");
    // Review r1 of PR #365: the run checks what decision 65 claims of Sanctuary.
    assert_eq!(lighting.census.refused, 0, "{:?}", lighting.errors);
    assert_eq!(lighting.census.uv_set_unread, 0, "{:?}", lighting.errors);
    assert!(failures.is_empty(), "{failures:?}");
    assert_eq!(classes.get("LightMapTexture2D"), Some(&(136, 0)));
    assert_eq!(classes.get("ShadowMapTexture2D").map(|c| c.1), Some(0));
    assert_eq!(
        st.lit_texture + hidden_texture + st.lightmap_no_uvs,
        lighting.census.texture_light_maps
    );
    assert_eq!(
        st.shadowed + hidden_shadowed + st.shadow_no_uvs,
        lighting.census.shadowed
    );
}

// ----------------------------------------------------------------------- parallel read & deduplicated decode tests

mod parallel_tests {
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use ow_assets::texture::{LIGHTMAP_TRAILER, TEXTURE_TRAILER};
    use ow_core::units::Rotator;
    use ow_package::package::Package;
    use ow_package::store::PackageStore;
    use ow_package::testkit::{PackageBuilder, ints, words};

    use super::*;
    use crate::scene::{
        ActorPose, ComponentPose, HiddenFlags, MeshStatus, Placement, Pose, SceneAssets,
        SceneLevel, SceneMesh,
    };

    const SUN_GUID: [i32; 4] = [0x10203040, 0x50607080, -0x01020304, 0x0a0b0c0d];
    const OTHER_GUID: [i32; 4] = [1, 2, 3, 4];

    /// Builds a valid synthetic `LightMapTexture2D` or `ShadowMapTexture2D` export body (4-byte ordinary prefix,
    /// `Format` + `TextureFileCacheName` tags, `None`, 16-byte header, 1 inline mip, and exact class trailer).
    fn build_lighting_texture_body(
        b: &mut PackageBuilder,
        format: &str,
        block: &[u8],
        width: u32,
        height: u32,
        trailer: usize,
    ) -> Vec<u8> {
        let mut payload = words(&[0]);
        let detail = b.fname("EPixelFormat", 0);
        let value = b.fname(format, 0);
        payload.extend(b.tag_detail("Format", "ByteProperty", &detail, &value));
        let cache = b.fname("SynthCache", 0);
        payload.extend(b.tag("TextureFileCacheName", "NameProperty", &cache));
        payload.extend(b.none());
        payload.extend(vec![0u8; 16]);
        payload.extend(words(&[1]));
        payload.extend(words(&[0, block.len() as u32, block.len() as u32, 0]));
        payload.extend_from_slice(block);
        payload.extend(words(&[width, height]));
        payload.extend(vec![0x3cu8; trailer]);
        payload
    }

    fn build_guid_struct_bytes(guid: [i32; 4]) -> Vec<u8> {
        ints(&guid)
    }

    fn build_vector2_struct_bytes(x: f32, y: f32) -> Vec<u8> {
        [x, y].into_iter().flat_map(f32::to_le_bytes).collect()
    }

    fn build_shadow_map_2d_body(
        b: &mut PackageBuilder,
        guid: [i32; 4],
        tex_export: i32,
        scale: [f32; 2],
        bias: [f32; 2],
        shadow_factor: bool,
    ) -> Vec<u8> {
        let mut body = vec![0u8; PropertyPrefix::Ordinary.bytes()];
        let guid_bytes = build_guid_struct_bytes(guid);
        body.extend(b.struct_tag("LightGuid", "Guid", &guid_bytes));
        body.extend(b.object_tag("Texture", tex_export));
        let scale_bytes = build_vector2_struct_bytes(scale[0], scale[1]);
        body.extend(b.struct_tag("CoordinateScale", "Vector2D", &scale_bytes));
        let bias_bytes = build_vector2_struct_bytes(bias[0], bias[1]);
        body.extend(b.struct_tag("CoordinateBias", "Vector2D", &bias_bytes));
        body.extend(b.bool_tag("bIsShadowFactorTexture", shadow_factor));
        body.extend_from_slice(&b.none());
        body
    }

    /// Builds a `StaticMeshComponent` export (8-byte component prefix, optional `IrrelevantLights` tag, `None`,
    /// then the LOD 0 lightmap/shadowmap tail).
    fn build_smc_body(
        b: &mut PackageBuilder,
        irrelevant_sun: bool,
        shadow_maps: &[i32],
        textures: [i32; COEFFICIENTS],
        uv_scale: [f32; 2],
        uv_bias: [f32; 2],
        override_colors: Option<&[[u8; 4]]>,
    ) -> Vec<u8> {
        let mut body = vec![0u8; PropertyPrefix::Component.bytes()];
        if irrelevant_sun {
            let mut raw = Vec::new();
            for w in SUN_GUID {
                raw.extend_from_slice(&w.to_le_bytes());
            }
            body.extend(b.array_tag("IrrelevantLights", 1, &raw));
        }
        body.extend_from_slice(&b.none());
        // 1 LOD
        let mut tail = Tail::new(0);
        tail.word(1);
        tail.word(i32::try_from(shadow_maps.len()).unwrap());
        for &sm in shadow_maps {
            tail.word(sm);
        }
        // 0 shadow vertex buffers
        tail.word(0);
        if textures.iter().any(|&t| t != 0) {
            // Type 2: Texture lightmap with 1 GUID
            tail.word(2).word(1);
            tail.bytes.extend([0x11u8; 16]);
            tail.word(textures[0]).vector([1.0, 1.0, 1.0]);
            tail.word(textures[1]).vector([2.5, 2.5, 2.5]);
            tail.word(textures[2]).vector([0.0, 0.0, 0.0]);
            tail.float(uv_scale[0])
                .float(uv_scale[1])
                .float(uv_bias[0])
                .float(uv_bias[1]);
        } else {
            // Type 0: None
            tail.word(0);
        }
        match override_colors {
            None => {
                tail.byte(0);
            }
            Some(colors) => {
                let n = i32::try_from(colors.len()).unwrap();
                tail.byte(1).word(4).word(n).word(4).word(n);
                for px in colors {
                    tail.bytes.extend_from_slice(px);
                }
            }
        }
        body.extend_from_slice(&tail.bytes);
        body
    }

    fn dummy_placement(path: &str, mesh: &str) -> Placement {
        Placement {
            path: path.to_string(),
            owner_class: "Engine.StaticMeshActor".to_string(),
            mesh: mesh.to_string(),
            pose: Pose::Attached {
                actor: ActorPose {
                    location: [0.0; 3],
                    rotation: Rotator::new(0, 0, 0),
                    draw_scale: 1.0,
                    draw_scale3d: [1.0; 3],
                },
                component: ComponentPose {
                    translation: [0.0; 3],
                    rotation: Rotator::new(0, 0, 0),
                    scale: 1.0,
                    scale3d: [1.0; 3],
                },
            },
            hidden: HiddenFlags::default(),
            materials: Vec::new(),
        }
    }

    /// Builds a synthetic 4-sublevel `PackageStore` + `Scene` with:
    /// - 6 `StaticMesh` exports (including default index 0, index 1, index 2, and a negative invalid index),
    /// - 12 unique lighting textures across the 4 sublevels (DXT1, DXT5, and G8 `LightMapTexture2D` +
    ///   `ShadowMapTexture2D` exports),
    /// - 24 `StaticMeshComponent` placements heavily sharing those 12 unique texture refs (plus `ShadowMap2D`
    ///   matching `SUN_GUID`, non-sun shadow maps, second sun shadow map, override colors, sun-occluded
    ///   `IrrelevantLights`, one bad-tail refusal, and one malformed-trailer lighting texture when requested).
    fn build_multi_sublevel_lighting_scene(include_bad_texture: bool) -> (PackageStore, Scene) {
        let mut store = PackageStore::new_empty();
        let mut scene = Scene::empty("SynthMap_P", SceneAssets::new(PathBuf::from(".")));
        let level_names = ["SynthMap_P", "SynthMap_Art", "SynthMap_Lights", "SynthMap_Dyn"];

        // Invented DXT1 (8-byte 4x4 block), DXT5 (16-byte 4x4 block), and G8 (4x4 = 16-byte) payloads.
        let dxt1_blocks: [[u8; 8]; 4] = [
            [0x00, 0xf8, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
            [0xe0, 0x07, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
            [0x1f, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00],
            [0xff, 0xff, 0x00, 0x00, 0x55, 0x55, 0x55, 0x55],
        ];
        let dxt5_blocks: [[u8; 16]; 4] = [
            [0xff, 0x80, 0, 0, 0, 0, 0, 0, 0x00, 0xf8, 0x00, 0x00, 0, 0, 0, 0],
            [0xc0, 0x40, 0, 0, 0, 0, 0, 0, 0xe0, 0x07, 0x00, 0x00, 0, 0, 0, 0],
            [0xa0, 0x20, 0, 0, 0, 0, 0, 0, 0x1f, 0x00, 0x00, 0x00, 0, 0, 0, 0],
            [0x90, 0x10, 0, 0, 0, 0, 0, 0, 0xff, 0xff, 0x00, 0x00, 0, 0, 0, 0],
        ];

        for (lvl_idx, &lvl_name) in level_names.iter().enumerate() {
            let mut b = PackageBuilder::new_empty();
            b.names(["None"]);
            let engine = b.add_import("Core", "Package", 0, "Engine");
            let lm_cls = b.add_import("Core", "Class", engine, "LightMapTexture2D");
            let sm_tex_cls = b.add_import("Core", "Class", engine, "ShadowMapTexture2D");
            let sm2d_cls = b.add_import("Core", "Class", engine, "ShadowMap2D");
            let smc_cls = b.add_import("Core", "Class", engine, "StaticMeshComponent");
            let mesh_cls = b.add_import("Core", "Class", engine, "StaticMesh");

            // 2 unique LightMapTexture2D (DXT1 + DXT5) and 1 unique ShadowMapTexture2D (G8) per sublevel.
            let lm0_body = build_lighting_texture_body(
                &mut b,
                "PF_DXT1",
                &dxt1_blocks[lvl_idx],
                4,
                4,
                LIGHTMAP_TRAILER,
            );
            let lm0 = b.add_export(lm_cls, &format!("EnvLM_{lvl_idx}"), lm0_body);

            let lm1_trailer = if include_bad_texture && lvl_idx == 2 {
                // Intentionally wrong trailer length to verify deterministic per-key error reporting.
                TEXTURE_TRAILER
            } else {
                LIGHTMAP_TRAILER
            };
            let lm1_body = build_lighting_texture_body(
                &mut b,
                "PF_DXT5",
                &dxt5_blocks[lvl_idx],
                4,
                4,
                lm1_trailer,
            );
            let lm1 = b.add_export(lm_cls, &format!("DomLM_{lvl_idx}"), lm1_body);

            let gray_data: Vec<u8> = (0..16u8).map(|k| k.wrapping_mul(11).wrapping_add(lvl_idx as u8)).collect();
            let sm_tex_body = build_lighting_texture_body(
                &mut b,
                "PF_G8",
                &gray_data,
                4,
                4,
                TEXTURE_TRAILER,
            );
            let sm_tex = b.add_export(sm_tex_cls, &format!("SunSM_{lvl_idx}"), sm_tex_body);

            // ShadowMap2D exports: one for sun, one for another light, and a second sun shadow map.
            let sm2d_sun_body =
                build_shadow_map_2d_body(&mut b, SUN_GUID, sm_tex, [0.5, 0.25], [0.1, 0.2], false);
            let sm2d_sun = b.add_export(sm2d_cls, &format!("ShadowMap2D_Sun_{lvl_idx}"), sm2d_sun_body);

            let sm2d_other_body =
                build_shadow_map_2d_body(&mut b, OTHER_GUID, sm_tex, [0.5, 0.5], [0.0, 0.0], true);
            let sm2d_other =
                b.add_export(sm2d_cls, &format!("ShadowMap2D_Other_{lvl_idx}"), sm2d_other_body);

            // StaticMesh exports in this sublevel.
            let mut mesh_exports = Vec::new();
            for m in 0..2 {
                let mut mbody = vec![0u8; PropertyPrefix::Ordinary.bytes()];
                let coord = if lvl_idx == 3 && m == 1 {
                    Some(-1)
                } else if m == 1 {
                    Some(1 + (lvl_idx as i32 % 2))
                } else {
                    None
                };
                if let Some(ci) = coord {
                    mbody.extend(b.int_tag("LightMapCoordinateIndex", ci));
                }
                mbody.extend_from_slice(&b.none());
                let mesh_name = format!("Mesh_{lvl_idx}_{m}");
                let exp = b.add_export(mesh_cls, &mesh_name, mbody);
                mesh_exports.push((format!("{lvl_name}.{mesh_name}"), exp));
            }

            // 6 StaticMeshComponent placements per sublevel (24 total), all sharing lm0/lm1/sm_tex.
            let mut smc_exports = Vec::new();
            for p in 0..6 {
                let (irrel, sms, texs, colors): (bool, Vec<i32>, [i32; 3], Option<&[[u8; 4]]>) = match p {
                    0 => (false, vec![sm2d_sun], [lm0, lm1, 0], None),
                    1 => (
                        false,
                        vec![sm2d_other, sm2d_sun, sm2d_sun],
                        [lm0, 0, 0],
                        Some(&[[10, 20, 30, 255], [40, 50, 60, 255]]),
                    ),
                    2 => (true, vec![], [lm1, 0, 0], None),
                    3 => (true, vec![sm2d_sun], [lm0, lm1, 0], None),
                    4 => (false, vec![sm2d_other], [0, 0, 0], None),
                    _ => (false, vec![], [lm0, lm1, 0], None),
                };
                let body = if lvl_idx == 1 && p == 5 {
                    // One intentionally malformed tail to verify refused count & error ordering.
                    let mut bad = vec![0u8; PropertyPrefix::Component.bytes()];
                    bad.extend_from_slice(&b.none());
                    bad.extend(ints(&[1, 0, 0, 99])); // unknown light map type 99
                    bad.push(0);
                    bad
                } else {
                    build_smc_body(
                        &mut b,
                        irrel,
                        &sms,
                        texs,
                        [0.25, 0.5],
                        [0.0625 * p as f32, 0.125],
                        colors,
                    )
                };
                let comp_name = format!("SMC_{lvl_idx}_{p}");
                let exp = b.add_export(smc_cls, &comp_name, body);
                smc_exports.push((comp_name, exp));
            }

            let pkg = Package::from_decoded(
                PathBuf::from(format!("synthetic/{lvl_name}.upk")),
                lvl_name.to_string(),
                b.build(),
            )
            .unwrap();
            let pid = store.adopt(Arc::new(pkg)).unwrap();
            scene.levels.push(SceneLevel {
                name: lvl_name.to_string(),
                package: pid,
            });
            for (mesh_path, exp) in &mesh_exports {
                scene.meshes.insert(
                    mesh_path.clone(),
                    SceneMesh {
                        holder: Some(Holder {
                            package: pid,
                            file: lvl_name.to_string(),
                            export: *exp,
                        }),
                        status: MeshStatus::Refused(ow_assets::texture::AssetError::NotStaticMesh),
                        section_materials: Vec::new(),
                    },
                );
            }
            for (i, (comp_name, exp)) in smc_exports.into_iter().enumerate() {
                let mesh_path = &mesh_exports[i % mesh_exports.len()].0;
                scene.placements.insert(
                    ExportKey {
                        level: lvl_idx as u32,
                        export: exp,
                    },
                    dummy_placement(&comp_name, mesh_path),
                );
            }
        }
        // Also include one synthesized placement (`export <= 0`) to verify it is counted and skipped cleanly.
        scene.placements.insert(
            ExportKey {
                level: 0,
                export: -1,
            },
            dummy_placement("Synthesized_0", "SynthMap_P.Mesh_0_0"),
        );

        (store, scene)
    }

    #[test]
    fn parallel_scene_lighting_read_is_bit_identical_to_sequential() {
        let (store, scene) = build_multi_sublevel_lighting_scene(false);

        let sequential = SceneLighting::read_with_threshold(&store, &scene, Some(SUN_GUID), usize::MAX);
        let parallel_forced = SceneLighting::read_with_threshold(&store, &scene, Some(SUN_GUID), 1);
        let parallel_default = SceneLighting::read_from_packages(&store, &scene, Some(SUN_GUID));

        assert_eq!(parallel_forced, sequential);
        assert_eq!(parallel_default, sequential);

        // Verify exact insertion order of OrderedMaps (`uv_sets`, `textures`, `components`) and errors.
        assert_eq!(
            parallel_forced.uv_sets.iter().collect::<Vec<_>>(),
            sequential.uv_sets.iter().collect::<Vec<_>>()
        );
        assert_eq!(
            parallel_forced.textures.iter().collect::<Vec<_>>(),
            sequential.textures.iter().collect::<Vec<_>>()
        );
        assert_eq!(
            parallel_forced.components.iter().collect::<Vec<_>>(),
            sequential.components.iter().collect::<Vec<_>>()
        );
        assert_eq!(parallel_forced.errors, sequential.errors);

        // 24 real placements + 1 synthesized = 25 total; 1 refused tail; 23 parsed.
        assert_eq!(sequential.census.placements, 25);
        assert_eq!(sequential.census.parsed, 23);
        assert_eq!(sequential.census.refused, 1);
        assert_eq!(sequential.census.uv_set_unread, 1);
        assert_eq!(sequential.census.sun_occluded, 4);
        assert_eq!(sequential.census.second_sun_shadow_maps, 4);
        assert_eq!(sequential.census.other_shadow_maps, 8);
        assert_eq!(sequential.census.override_colors, 4);
        // 4 sublevels x (2 LightMapTexture2D + 1 ShadowMapTexture2D) = 12 unique textures, deduplicated across 24 placements.
        assert_eq!(sequential.textures.len(), 12);
        assert_eq!(sequential.unique_texture_work().len(), 12);
    }

    #[test]
    fn parallel_texture_decode_deduplicates_shared_refs_and_matches_sequential_bit_for_bit() {
        let (store, scene) = build_multi_sublevel_lighting_scene(false);
        let lighting = SceneLighting::read_from_packages(&store, &scene, Some(SUN_GUID));
        assert_eq!(lighting.textures.len(), 12);

        // Build a heavily duplicated key stream (each of the 12 keys repeated 5x in non-sorted order + 2 unknown keys).
        let base_keys: Vec<String> = lighting.textures.keys().cloned().collect();
        let mut duplicated_keys: Vec<&str> = Vec::new();
        for round in 0..5 {
            if round % 2 == 0 {
                duplicated_keys.extend(base_keys.iter().map(String::as_str));
            } else {
                duplicated_keys.extend(base_keys.iter().rev().map(String::as_str));
            }
        }
        duplicated_keys.push("lightmap:Missing.NoSuchTex");
        duplicated_keys.push("lightmap:Missing.NoSuchTex");

        // Count exact per-key decode invocations to prove each unique texture is decoded ONCE, not 5 times.
        let decode_calls = AtomicUsize::new(0);
        let par_counted = lighting.decode_keys_with(
            &store,
            duplicated_keys.iter().copied(),
            PARALLEL_DECODE_THRESHOLD,
            |_key, holder| {
                decode_calls.fetch_add(1, Ordering::Relaxed);
                ow_assets::texture::read_lighting_texture(
                    store.get(holder.package),
                    holder.export,
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                    &scene.assets.tfc_root,
                )
                .map_err(|e| e.to_string())
            },
        );
        assert_eq!(
            decode_calls.load(Ordering::Relaxed),
            12,
            "12 unique textures across 60 duplicate requests must decode exactly 12 times"
        );

        let seq_rgba = lighting.decode_keys_with(
            &store,
            duplicated_keys.iter().copied(),
            usize::MAX,
            |_key, holder| {
                ow_assets::texture::read_lighting_texture(
                    store.get(holder.package),
                    holder.export,
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                    &scene.assets.tfc_root,
                )
                .map_err(|e| e.to_string())
            },
        );
        assert_eq!(par_counted, seq_rgba);

        // Public batch RGBA & GPU-native APIs match single-key sequential decode bit-for-bit.
        let all_rgba = lighting.decode_all_from_packages(&store, &scene.assets.tfc_root);
        let all_gpu = lighting.decode_all_for_gpu_from_packages(&store, &scene.assets.tfc_root);
        assert_eq!(all_rgba.len(), 12);
        assert_eq!(all_gpu.len(), 12);
        for key in &base_keys {
            let single_rgba = lighting.decode_from_packages(&store, &scene.assets.tfc_root, key);
            let single_gpu = lighting.decode_for_gpu_from_packages(&store, &scene.assets.tfc_root, key);
            assert_eq!(all_rgba.get(key), Some(&single_rgba));
            assert_eq!(all_gpu.get(key), Some(&single_gpu));
            assert!(single_rgba.is_ok(), "{key}: {single_rgba:?}");
            assert!(single_gpu.is_ok(), "{key}: {single_gpu:?}");
        }

        // Unknown key is reported deterministically without panicking.
        assert_eq!(
            par_counted.get("lightmap:Missing.NoSuchTex"),
            Some(&Err(
                "lightmap:Missing.NoSuchTex is not a lighting texture of the scene".to_string()
            ))
        );

        // Below-threshold subset (< PARALLEL_DECODE_THRESHOLD) takes the sequential path and agrees bit-for-bit.
        let small_keys: Vec<&str> = base_keys.iter().take(2).map(String::as_str).collect();
        let small_decoded = lighting.decode_keys(&store, &scene.assets.tfc_root, small_keys.iter().copied());
        assert_eq!(small_decoded.len(), 2);
        for &key in &small_keys {
            assert_eq!(small_decoded.get(key), all_rgba.get(key));
        }
    }

    #[test]
    fn parallel_decode_is_deterministic_with_partial_texture_errors() {
        let (store, scene) = build_multi_sublevel_lighting_scene(true);
        let lighting = SceneLighting::read_from_packages(&store, &scene, Some(SUN_GUID));

        let seq = lighting.decode_keys_with(
            &store,
            lighting.textures.keys().map(String::as_str),
            usize::MAX,
            |_key, holder| {
                ow_assets::texture::read_lighting_texture(
                    store.get(holder.package),
                    holder.export,
                    PropertyPrefix::Ordinary.bytes(),
                    &NoArrayTypes,
                    &scene.assets.tfc_root,
                )
                .map_err(|e| e.to_string())
            },
        );
        for _ in 0..4 {
            let par = lighting.decode_all_from_packages(&store, &scene.assets.tfc_root);
            assert_eq!(par, seq);
        }
        let bad_key = "lightmap:SynthMap_Lights.DomLM_2";
        assert!(
            seq.get(bad_key)
                .is_some_and(|r| r.as_ref().is_err_and(|e| e.contains("trailer"))),
            "expected trailer mismatch for {bad_key}: {:?}",
            seq.get(bad_key)
        );
        let ok_count = seq.values().filter(|r| r.is_ok()).count();
        assert_eq!(ok_count, 11);
    }
}
