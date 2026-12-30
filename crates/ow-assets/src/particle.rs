//! Clean-room pure-Rust decoder for cooked UE3 832/46 `Engine.ParticleSystem` templates
//! (Cascade emitter hierarchy and baked `RawDistributionFloat` / `RawDistributionVector` lookup tables).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Direct Rust port of the structural layout verified by
//! `research/particle_system.py` (17,506 non-empty baked distribution tables across four packages;
//! `docs/verification/PHASELOCK_STOCK_DATA.md`). Zero game payloads, zero invented offsets, zero
//! third-party dependencies (`AGENTS.md` Rules 1, 4, 7, 9).
//!
//! **Verification status (`AGENTS.md` Rule 7):** Cooked `RawDistribution*` lookup-table arithmetic
//! matches `research/particle_system.py` structurally; runtime `Op` selection between low/high
//! channels and live host rendering remain **`UNVERIFIED`** against the running `Borderlands2.exe`.

use ow_package::package::Package;
use ow_package::props::{self, ArrayScope, ArrayTyper, ElementType, PropEntry, PropValue};

/// Standard 4-byte prefix preceding tagged properties on cooked `Particle*` exports
/// (`research/particle_system.py`).
pub const PARTICLE_PROPERTY_OFFSET: usize = 4;

/// Hard defensive caps guarding against malformed packages (`AGENTS.md` Rule 5).
pub const MAX_PARTICLE_EMITTERS: usize = 64;
pub const MAX_PARTICLE_MODULES: usize = 128;
pub const MAX_LOOKUP_TABLE_FLOATS: usize = 16_384;
pub const MAX_BURST_ENTRIES: usize = 64;

/// Baked Cascade distribution (`RawDistributionFloat` / `RawDistributionVector`).
///
/// Cooked layout (`research/particle_system.py`):
/// `LookupTable = [range_a, range_b, entry_0..., entry_1...]` where each entry has
/// `chunk_size = num_elements * width` floats (`width = 1` for float, `3` for vector),
/// `num_elements` is `1` (single curve/constant) or `2` (low/high random range),
/// and samples are spaced `1 / time_scale` apart starting at `start_time`.
#[derive(Debug, Clone, PartialEq)]
pub struct BakedDistribution {
    pub width: u8,
    pub op: u8,
    pub num_elements: u8,
    pub chunk_size: u8,
    pub time_scale: f32,
    pub start_time: f32,
    pub lookup_table: Vec<f32>,
}

impl BakedDistribution {
    /// Creates a constant 1-channel scalar distribution.
    pub fn constant_float(value: f32) -> Self {
        let v = if value.is_finite() { value } else { 0.0 };
        Self {
            width: 1,
            op: 0,
            num_elements: 1,
            chunk_size: 1,
            time_scale: 0.0,
            start_time: 0.0,
            lookup_table: vec![v, v, v],
        }
    }

    /// Creates a constant 3-channel vector distribution.
    pub fn constant_vec3(v: [f32; 3]) -> Self {
        let s = [
            if v[0].is_finite() { v[0] } else { 0.0 },
            if v[1].is_finite() { v[1] } else { 0.0 },
            if v[2].is_finite() { v[2] } else { 0.0 },
        ];
        Self {
            width: 3,
            op: 0,
            num_elements: 1,
            chunk_size: 3,
            time_scale: 0.0,
            start_time: 0.0,
            lookup_table: vec![s[0], s[0], s[0], s[1], s[2]],
        }
    }

    /// Number of time-sample entries stored after the 2-float `[range_a, range_b]` header.
    pub fn entry_count(&self) -> usize {
        let cs = usize::from(self.chunk_size);
        if cs == 0 || self.lookup_table.len() <= 2 {
            return 0;
        }
        (self.lookup_table.len() - 2) / cs
    }

    /// Evaluates a scalar distribution at time `t`, mixing between low and high channels by
    /// `rand_unit` (`0.0..=1.0`). Returns `default` if the table is empty or malformed.
    pub fn eval_float(&self, t: f32, rand_unit: f32, default: f32) -> f32 {
        let v = self.eval_vec(t, rand_unit, [default, 0.0, 0.0]);
        if v[0].is_finite() { v[0] } else { default }
    }

    /// Evaluates a 3-component vector distribution at time `t`, mixing low/high channels by
    /// `rand_unit` (`0.0..=1.0`). Returns `default` if the table is empty or malformed.
    pub fn eval_vec(&self, t: f32, rand_unit: f32, default: [f32; 3]) -> [f32; 3] {
        let width = usize::from(self.width);
        let elems = usize::from(self.num_elements);
        let cs = usize::from(self.chunk_size);
        if width == 0 || width > 3 || elems == 0 || cs < width || self.lookup_table.len() < 2 + cs {
            return default;
        }
        let n_entries = (self.lookup_table.len() - 2) / cs;
        if n_entries == 0 {
            return default;
        }
        let u = if rand_unit.is_finite() {
            rand_unit.clamp(0.0, 1.0)
        } else {
            0.5
        };

        let (i0, i1, frac) = if n_entries == 1 || !self.time_scale.is_finite() || self.time_scale <= 0.0 {
            (0usize, 0usize, 0.0f32)
        } else {
            let t_safe = if t.is_finite() { t } else { self.start_time };
            let st = if self.start_time.is_finite() { self.start_time } else { 0.0 };
            let pos = ((t_safe - st) * self.time_scale).clamp(0.0, (n_entries - 1) as f32);
            let idx0 = (pos as usize).min(n_entries - 1);
            let idx1 = (idx0 + 1).min(n_entries - 1);
            (idx0, idx1, (pos - idx0 as f32).clamp(0.0, 1.0))
        };

        let sample_entry = |idx: usize| -> [f32; 3] {
            let base = 2 + idx * cs;
            let mut out = default;
            for c in 0..width {
                let lo = self.lookup_table[base + c];
                let val = if elems >= 2 && base + width + c < self.lookup_table.len() {
                    let hi = self.lookup_table[base + width + c];
                    lo + (hi - lo) * u
                } else {
                    lo
                };
                out[c] = if val.is_finite() { val } else { default[c] };
            }
            out
        };

        let a = sample_entry(i0);
        if i0 == i1 || frac <= 0.0 {
            return a;
        }
        let b = sample_entry(i1);
        [
            a[0] + (b[0] - a[0]) * frac,
            a[1] + (b[1] - a[1]) * frac,
            a[2] + (b[2] - a[2]) * frac,
        ]
    }
}

/// One cooked `ParticleBurst` entry from `ParticleModuleSpawn.BurstList`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParticleBurst {
    pub count: u32,
    pub count_low: i32,
    pub time_sec: f32,
}

/// Decoded cooked data for one `ParticleSpriteEmitter` LOD0 inside a `ParticleSystem`.
#[derive(Debug, Clone, PartialEq)]
pub struct CookedEmitterTemplate {
    pub name: String,
    pub material_path: Option<String>,
    pub use_local_space: bool,
    pub emitter_duration: f32,
    pub emitter_loops: i32,
    pub sub_images_h: u32,
    pub sub_images_v: u32,
    pub spawn_rate: BakedDistribution,
    pub bursts: Vec<ParticleBurst>,
    pub lifetime: BakedDistribution,
    pub initial_size: BakedDistribution,
    pub initial_velocity: BakedDistribution,
    pub initial_color: BakedDistribution,
    pub initial_alpha: BakedDistribution,
    pub color_over_life: Option<BakedDistribution>,
    pub alpha_over_life: Option<BakedDistribution>,
    pub size_by_life: Option<BakedDistribution>,
    pub acceleration: Option<BakedDistribution>,
    pub module_classes: Vec<String>,
}

impl Default for CookedEmitterTemplate {
    fn default() -> Self {
        Self {
            name: String::new(),
            material_path: None,
            use_local_space: false,
            emitter_duration: 1.0,
            emitter_loops: 0,
            sub_images_h: 1,
            sub_images_v: 1,
            spawn_rate: BakedDistribution::constant_float(10.0),
            bursts: Vec::new(),
            lifetime: BakedDistribution::constant_float(1.0),
            initial_size: BakedDistribution::constant_vec3([16.0, 16.0, 16.0]),
            initial_velocity: BakedDistribution::constant_vec3([0.0, 0.0, 0.0]),
            initial_color: BakedDistribution::constant_vec3([1.0, 1.0, 1.0]),
            initial_alpha: BakedDistribution::constant_float(1.0),
            color_over_life: None,
            alpha_over_life: None,
            size_by_life: None,
            acceleration: None,
            module_classes: Vec::new(),
        }
    }
}

/// Decoded cooked `Engine.ParticleSystem` template.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemTemplate {
    pub path: String,
    pub emitters: Vec<CookedEmitterTemplate>,
}

struct ParticleArrayTyper;

impl ArrayTyper for ParticleArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, property: &str) -> Option<ElementType> {
        match property {
            "LookupTable" | "LODDistances" => Some(ElementType::Float),
            "Emitters"
            | "LODLevels"
            | "Modules"
            | "SpawnModules"
            | "UpdateModules"
            | "OrbitModules"
            | "EventReceiverModules"
            | "SpawningModules" => Some(ElementType::Object),
            "BurstList" => Some(ElementType::parse("struct:ParticleBurst")),
            _ => None,
        }
    }
}

fn export_class_name(pkg: &Package, export_idx: i32) -> Option<String> {
    let entry = pkg.object(export_idx).ok()?;
    if entry.class == 0 {
        return Some("Class".to_string());
    }
    let full = pkg.path_of(entry.class).ok()?;
    Some(full.rsplit('.').next().unwrap_or(&full).to_string())
}

fn find_prop<'a>(props: &'a [PropEntry], name: &str) -> Option<&'a PropValue> {
    props.iter().find(|p| p.name.eq_ignore_ascii_case(name)).map(|p| &p.value)
}

fn as_f32(v: &PropValue) -> Option<f32> {
    match *v {
        PropValue::Float(f) if f.is_finite() => Some(f),
        PropValue::Int(i) => Some(i as f32),
        _ => None,
    }
}

fn as_i32(v: &PropValue) -> Option<i32> {
    match *v {
        PropValue::Int(i) => Some(i),
        PropValue::Byte(b) => Some(i32::from(b)),
        _ => None,
    }
}

fn as_u8(v: &PropValue) -> Option<u8> {
    match *v {
        PropValue::Byte(b) => Some(b),
        PropValue::Int(i) if (0..=255).contains(&i) => Some(i as u8),
        _ => None,
    }
}

fn as_bool(v: &PropValue) -> Option<bool> {
    match *v {
        PropValue::Bool(b) => Some(b),
        _ => None,
    }
}

fn parse_raw_distribution(val: &PropValue, width: u8) -> Option<BakedDistribution> {
    let PropValue::Struct { fields, .. } = val else {
        return None;
    };
    let mut table = Vec::new();
    if let Some(PropValue::Array(items)) = find_prop(fields, "LookupTable") {
        for item in items.iter().take(MAX_LOOKUP_TABLE_FLOATS) {
            if let Some(f) = as_f32(item) {
                table.push(f);
            }
        }
    }
    if table.len() < 2 + usize::from(width) {
        return None;
    }
    let op = find_prop(fields, "Op").and_then(as_u8).unwrap_or(0);
    let num_elements = find_prop(fields, "LookupTableNumElements")
        .and_then(as_u8)
        .unwrap_or(1)
        .clamp(1, 2);
    let chunk_size = find_prop(fields, "LookupTableChunkSize")
        .and_then(as_u8)
        .unwrap_or(num_elements.saturating_mul(width));
    let time_scale = find_prop(fields, "LookupTableTimeScale")
        .and_then(as_f32)
        .unwrap_or(0.0);
    let start_time = find_prop(fields, "LookupTableStartTime")
        .and_then(as_f32)
        .unwrap_or(0.0);
    Some(BakedDistribution {
        width,
        op,
        num_elements,
        chunk_size,
        time_scale,
        start_time,
        lookup_table: table,
    })
}

fn read_export_props(pkg: &Package, export_idx: i32) -> Option<Vec<PropEntry>> {
    let parsed = props::read_tagged(
        pkg,
        export_idx,
        PARTICLE_PROPERTY_OFFSET,
        &ParticleArrayTyper,
    )
    .ok()?;
    Some(parsed.entries)
}

fn export_object_refs(val: Option<&PropValue>, cap: usize) -> Vec<i32> {
    let Some(PropValue::Array(items)) = val else {
        return Vec::new();
    };
    items
        .iter()
        .take(cap)
        .filter_map(|v| match *v {
            PropValue::Object(r) if r > 0 => Some(r),
            _ => None,
        })
        .collect()
}

fn apply_module_props(pkg: &Package, mod_idx: i32, emitter: &mut CookedEmitterTemplate) {
    let cls = export_class_name(pkg, mod_idx).unwrap_or_default();
    emitter.module_classes.push(cls.clone());
    let Some(props) = read_export_props(pkg, mod_idx) else {
        return;
    };
    match cls.as_str() {
        "ParticleModuleRequired" => {
            if let Some(PropValue::Object(mat_ref)) = find_prop(&props, "Material") {
                if *mat_ref != 0 {
                    if let Ok(path) = pkg.path_of(*mat_ref) {
                        emitter.material_path = Some(path);
                    }
                }
            }
            if let Some(b) = find_prop(&props, "bUseLocalSpace").and_then(as_bool) {
                emitter.use_local_space = b;
            }
            if let Some(d) = find_prop(&props, "EmitterDuration").and_then(as_f32) {
                if d > 0.0 {
                    emitter.emitter_duration = d;
                }
            }
            if let Some(loops) = find_prop(&props, "EmitterLoops").and_then(as_i32) {
                emitter.emitter_loops = loops;
            }
            if let Some(h) = find_prop(&props, "SubImages_Horizontal").and_then(as_i32) {
                if h > 0 {
                    emitter.sub_images_h = h as u32;
                }
            }
            if let Some(v) = find_prop(&props, "SubImages_Vertical").and_then(as_i32) {
                if v > 0 {
                    emitter.sub_images_v = v as u32;
                }
            }
        }
        "ParticleModuleSpawn" => {
            if let Some(dist) = find_prop(&props, "Rate").and_then(|v| parse_raw_distribution(v, 1)) {
                emitter.spawn_rate = dist;
            }
            if let Some(PropValue::Array(bursts)) = find_prop(&props, "BurstList") {
                for b in bursts.iter().take(MAX_BURST_ENTRIES) {
                    if let PropValue::Struct { fields, .. } = b {
                        let count = find_prop(fields, "Count").and_then(as_i32).unwrap_or(0).max(0) as u32;
                        let count_low = find_prop(fields, "CountLow").and_then(as_i32).unwrap_or(-1);
                        let time_sec = find_prop(fields, "Time").and_then(as_f32).unwrap_or(0.0).max(0.0);
                        emitter.bursts.push(ParticleBurst {
                            count,
                            count_low,
                            time_sec,
                        });
                    }
                }
            }
        }
        "ParticleModuleLifetime" => {
            if let Some(dist) = find_prop(&props, "Lifetime").and_then(|v| parse_raw_distribution(v, 1)) {
                emitter.lifetime = dist;
            }
        }
        "ParticleModuleSize" => {
            if let Some(dist) = find_prop(&props, "StartSize").and_then(|v| parse_raw_distribution(v, 3)) {
                emitter.initial_size = dist;
            }
        }
        "ParticleModuleSizeMultiplyLife" | "ParticleModuleSizeScale" => {
            if let Some(dist) = find_prop(&props, "LifeMultiplier")
                .or_else(|| find_prop(&props, "SizeScale"))
                .and_then(|v| parse_raw_distribution(v, 3))
            {
                emitter.size_by_life = Some(dist);
            }
        }
        "ParticleModuleVelocity" => {
            if let Some(dist) = find_prop(&props, "StartVelocity").and_then(|v| parse_raw_distribution(v, 3)) {
                emitter.initial_velocity = dist;
            }
        }
        "ParticleModuleAcceleration" => {
            if let Some(dist) = find_prop(&props, "Acceleration").and_then(|v| parse_raw_distribution(v, 3)) {
                emitter.acceleration = Some(dist);
            }
        }
        "ParticleModuleColor" => {
            if let Some(dist) = find_prop(&props, "StartColor").and_then(|v| parse_raw_distribution(v, 3)) {
                emitter.initial_color = dist;
            }
            if let Some(dist) = find_prop(&props, "StartAlpha").and_then(|v| parse_raw_distribution(v, 1)) {
                emitter.initial_alpha = dist;
            }
        }
        "ParticleModuleColorOverLife" | "ParticleModuleColorScaleOverLife" => {
            if let Some(dist) = find_prop(&props, "ColorOverLife")
                .or_else(|| find_prop(&props, "ColorScaleOverLife"))
                .and_then(|v| parse_raw_distribution(v, 3))
            {
                emitter.color_over_life = Some(dist);
            }
            if let Some(dist) = find_prop(&props, "AlphaOverLife")
                .or_else(|| find_prop(&props, "AlphaScaleOverLife"))
                .and_then(|v| parse_raw_distribution(v, 1))
            {
                emitter.alpha_over_life = Some(dist);
            }
        }
        _ => {}
    }
}

/// Decodes one `Engine.ParticleSystem` export (`1-based` export index) from `pkg`.
pub fn decode_particle_system(pkg: &Package, export_idx: i32) -> Option<ParticleSystemTemplate> {
    if export_class_name(pkg, export_idx).as_deref() != Some("ParticleSystem") {
        return None;
    }
    let sys_props = read_export_props(pkg, export_idx)?;
    let path = pkg.path_of(export_idx).ok()?;
    let emitter_refs = export_object_refs(find_prop(&sys_props, "Emitters"), MAX_PARTICLE_EMITTERS);

    let mut emitters = Vec::new();
    for em_ref in emitter_refs {
        let Some(em_props) = read_export_props(pkg, em_ref) else {
            continue;
        };
        let em_name = pkg
            .object(em_ref)
            .map(|o| o.name.clone())
            .unwrap_or_default();
        let mut tpl = CookedEmitterTemplate {
            name: em_name,
            ..CookedEmitterTemplate::default()
        };
        let lod_refs = export_object_refs(find_prop(&em_props, "LODLevels"), 8);
        if let Some(&lod0_ref) = lod_refs.first() {
            if let Some(lod_props) = read_export_props(pkg, lod0_ref) {
                for key in ["RequiredModule", "SpawnModule", "TypeDataModule"] {
                    if let Some(PropValue::Object(mref)) = find_prop(&lod_props, key) {
                        if *mref > 0 {
                            apply_module_props(pkg, *mref, &mut tpl);
                        }
                    }
                }
                for mref in export_object_refs(find_prop(&lod_props, "Modules"), MAX_PARTICLE_MODULES) {
                    apply_module_props(pkg, mref, &mut tpl);
                }
            }
        }
        emitters.push(tpl);
    }

    Some(ParticleSystemTemplate { path, emitters })
}

/// Extracts all `Engine.ParticleSystem` templates present in `pkg`.
pub fn extract_particle_systems(pkg: &Package) -> Vec<ParticleSystemTemplate> {
    let mut out = Vec::new();
    for idx in 1..=(pkg.exports.len() as i32) {
        if export_class_name(pkg, idx).as_deref() == Some("ParticleSystem") {
            if let Some(tpl) = decode_particle_system(pkg, idx) {
                out.push(tpl);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baked_distribution_float_curve_and_random_range() {
        // 2 time samples, 2 elements (low/high), width=1 -> chunk_size=2
        let dist = BakedDistribution {
            width: 1,
            op: 1,
            num_elements: 2,
            chunk_size: 2,
            time_scale: 1.0,
            start_time: 0.0,
            lookup_table: vec![
                0.0, 20.0, // range header
                2.0, 6.0,  // t=0: low=2, high=6
                10.0, 20.0, // t=1: low=10, high=20
            ],
        };
        assert_eq!(dist.entry_count(), 2);
        assert!((dist.eval_float(0.0, 0.0, -1.0) - 2.0).abs() < 1e-5);
        assert!((dist.eval_float(0.0, 1.0, -1.0) - 6.0).abs() < 1e-5);
        assert!((dist.eval_float(0.5, 0.5, -1.0) - 9.5).abs() < 1e-5);
        assert!((dist.eval_float(2.0, 1.0, -1.0) - 20.0).abs() < 1e-5);
    }

    #[test]
    fn baked_distribution_vec3_interpolates_cleanly_and_handles_nan() {
        let dist = BakedDistribution {
            width: 3,
            op: 0,
            num_elements: 1,
            chunk_size: 3,
            time_scale: 2.0, // entries at t=0.0 and t=0.5
            start_time: 0.0,
            lookup_table: vec![
                0.0, 1.0,
                1.0, 0.0, 0.0,
                0.0, 1.0, 0.5,
            ],
        };
        let mid = dist.eval_vec(0.25, 0.5, [0.0; 3]);
        assert!((mid[0] - 0.5).abs() < 1e-5);
        assert!((mid[1] - 0.5).abs() < 1e-5);
        assert!((mid[2] - 0.25).abs() < 1e-5);

        let nan_t = dist.eval_vec(f32::NAN, f32::NAN, [0.0; 3]);
        assert!((nan_t[0] - 1.0).abs() < 1e-5);
    }

    #[test]
    #[ignore = "requires local Borderlands 2 installation (OPENWILLOW_BL2)"]
    fn real_install_extracts_cooked_particle_systems() {
        let root = std::env::var("OPENWILLOW_BL2").expect("OPENWILLOW_BL2 must be set");
        let upk = std::path::PathBuf::from(root)
            .join("WillowGame")
            .join("CookedPCConsole")
            .join("GD_Siren_Streaming_SF.upk");
        let pkg = Package::load(&upk).expect("load package");
        let systems = extract_particle_systems(&pkg);
        assert!(
            !systems.is_empty(),
            "expected decoded ParticleSystem templates from installed package"
        );
        let total_emitters: usize = systems.iter().map(|s| s.emitters.len()).sum();
        assert!(total_emitters > 0, "expected non-zero decoded emitters");
    }
}
