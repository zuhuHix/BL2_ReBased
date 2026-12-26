//! Owner: lane IMPL-PARTICLE-ACTIVATION, completed by lane IMPL-PARTICLE-ACTIVATION-GAPS (decision 2026-12-05-69).
//! `ParticleSystemComponent.SetTemplate` and `ParticleSystemComponent.ActivateSystem` in `ParityMode::Off`.
//! AI-assisted (Claude Code, Antigravity).
//!
//! **Clean room.** Implemented strictly from `docs/verification/NATIVE_PARTICLE_ACTIVATION.md`,
//! `docs/verification/NATIVE_PARTICLE_ACTIVATION_GAPS.md` (decision `2026-12-05-68`),
//! `docs/verification/NATIVE_SPAWN_PICKUP_PARTICLES.md`, `docs/verification/NATIVE_ATTACH_MESH_TO_PICKUP.md`, and
//! `docs/verification/NATIVE_GETPHYSXLEVEL_AND_AFTER.md`; this lane did not read the executable.
//! **Every behavioral rule here is UNVERIFIED in the running game.** `ParityMode::Reference` remains unbound.
//!
//! All 14 rule-gap `NotRead` stops in this module are closed (keeping `LayerAbsent(HARNESS_LAYER / DEFS_LAYER /
//! SCENE_RENDER_LAYER)` from PR #995 for unported layer stops, plus `NATIVE_PARTICLE_ACTIVATION_GAPS.md`'s native
//! behavioral refinements); skipped-on-decode tainted tags (`DefStore::is_skipped_or_inherited`) still refuse write-free
//! with `NotYet { NotRead }` rather than falling back to defaults:
//! - **Planned, never applied inside [`Setup`]:** [`Setup`] runs a write-free, load-free, draw-free preflight over an
//!   overlay; each planned write is validated against scalar (`array_dim == 1`) declarations and heap write rules.
//!   Callers apply planned writes atomically after preflight passes, marking any late `NotYet` after the first write
//!   with `after_writes`.
//! - **Engine flags (`ParticleEngineFlags`):** missing service is `NotYet { LayerAbsent }` ([`HARNESS_LAYER`]);
//!   non-game or editor sessions are `NotYet { NotPorted }` ([`OUTSIDE_SESSION`]).
//! - **`StopAudio`:** looping-sound active test requires both `SourceComponent != None` and `AkPlayingId != 0`;
//!   `StopLoopingAudioEvent` posts only when looping is active; `StopAudioEvent` posts only when `!destroyed` and (in
//!   a game session) `Owner != None`; destroyed components skip reading `Template` while still clearing
//!   `bStartEventPlayed` and zeroing `LoopingAkPlayingInfo`.
//! - **`PhysxParticleSystemRef` swap:** single-hop `EffectiveParticleSystemAfterPhysXMutator()` against
//!   `EngineObject.PhysXLevel` (`0..=2`; `LayerAbsent(ENGINE_LAYER)` on absent `EngineObject`; skipped with zero
//!   `EngineObject` lookup when `PhysxParticleSystemRef` is `None` or all three `bLoadIfPhysXLevel{0,1,2}` flags are
//!   false).
//! - **Reattach & transform:** `ConditionalUpdateComponent` with `bAttached && bNeedsReattach` refuses
//!   `LayerAbsent(SCENE_RENDER_LAYER)`; owned `BeginDeferredReattach`/`BeginDeferredUpdateTransform` exclude
//!   `destroyed` and template/CDO owners; ownerless `BeginDeferredReattach` is a no-op when `!bAttached && !destroyed`;
//!   ownerless attached `UpdateTransform` is a no-op when `!bIsActive` and `LayerAbsent(SCENE_RENDER_LAYER)` when
//!   `bIsActive`.
//! - **`SetTemplate(None)` and `ActivateSystem` with `Template == None`:** `SetTemplate` clears `bIsActive := false`
//!   before clearing `SMComponents`/`SMMaterialInterfaces`; `ActivateSystem(None)` follows `#941` §8 (`SetLODLevel(0)`
//!   is a no-op when `Template == None`, leaving `LODLevel` untouched).

use ow_core::{DetMap, NotYet};
use ow_object::heap::Origin;
use ow_object::ids::{ObjRef, PropAddr};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::{Vm, WorldTimeQuery};
use ow_vm::error::VmError;

use super::{
    ATTACH, RECORD, REATTACH_OWNER, REATTACH_OWNER_NOT_LOADED, REATTACH_SCENE, SCENE_LAYER, SceneLayer, is_zero,
};
use crate::equip::{bad, field, object_of, required};
use ow_world::world::component_setters::{DEFS_LAYER, SCENE_RENDER_LAYER, check_not_skipped};

/// The original activation analyst note.
pub const RECORD_ACTIVATION: &str = "docs/verification/NATIVE_PARTICLE_ACTIVATION.md";
/// The follow-up gaps record closing all 14 `NotRead` stops in this module (decision `2026-12-05-68`).
pub const RECORD_GAPS: &str = "docs/verification/NATIVE_PARTICLE_ACTIVATION_GAPS.md";
/// The engine flags not supplied by the world's set-up (hub ruling 1 on #597).
pub const FLAGS: &str =
    "ParticleSystemComponent.SetTemplate: the engine flags (a harness input the world's set-up did not supply)";
/// The implementer's guard: engine flags this port does not take, the editor or a session that is not a game.
pub const OUTSIDE_SESSION: &str =
    "ParticleSystemComponent.SetTemplate: engine flags outside a game session (the editor or a non-game session; not ported)";
pub const PHYSX: &str = "ParticleSystemComponent.SetTemplate: the PhysX-level template swap (the machine's PhysX level)";
pub const INSTANCES_RESET: &str = "ParticleSystemComponent.SetTemplate: the emitter instances' reset";
pub const OLD_AUDIO: &str = "ParticleSystemComponent.SetTemplate: the old template's stop audio events";
pub const LOD_LOCATION: &str =
    "ParticleSystemComponent.ActivateSystem: the LOD for location (the local players' view locations)";
pub const DELAY_RANGE: &str = "ParticleSystemComponent.ActivateSystem: the delay range draw (the C runtime's rand)";
pub const TEMPLATE_AUDIO: &str = "ParticleSystemComponent.ActivateSystem: the template's stop audio events";
pub const WARM_UP: &str = "ParticleSystemComponent.ActivateSystem: the warm-up ticks";
pub const WORLD_TIME: &str = "ParticleSystemComponent.ActivateSystem: the world's time for LastRenderTime";
/// The implementer's guard: an LOD level that would change (step 16's reattach and the instances' LOD).
pub const LOD_CHANGE: &str =
    "ParticleSystemComponent.ActivateSystem: a change of LOD level (the instances' LOD and its reattach)";
/// The reset's stop-audio step met an old template that is not resident (`LayerAbsent(DEFS_LAYER)`).
pub const OLD_NOT_LOADED: &str =
    "ParticleSystemComponent.SetTemplate: the old template's stop audio events read a template that is not loaded (a load is a write)";
/// The same residency guard for `Template` in activation's stop-audio step (`LayerAbsent(DEFS_LAYER)`).
pub const T_NOT_LOADED: &str =
    "ParticleSystemComponent.ActivateSystem: the template's stop audio events read a template that is not loaded (a load is a write)";
pub const PARTICLE_LAYER: &str = "a particle simulation layer (the port has none)";
pub const AUDIO_LAYER: &str = "an audio layer (the port has none)";
pub const CAMERA_LAYER: &str = "a camera layer (the port has none)";
pub const CLOCK_LAYER: &str = "a world clock (the port's world has none)";
pub const HARNESS_LAYER: &str = "harness / world setup";
/// #581's refusal C2 (static/tick-disabled owner immediate component update).
pub const C2: &str = "the deferred transform update: the owner's component update";
/// #581's refusal D (active ownerless component transform update, not ported).
pub const D: &str = "the deferred transform update: the component's own transform update";
/// The record of #581's refusals C2 and D.
pub const RECORD_PARTICLES: &str = "docs/verification/NATIVE_SPAWN_PICKUP_PARTICLES.md";
const WHAT: &str = "ParticleSystemComponent.SetTemplate";
/// `Engine.ParticleSystem.ParticleSystemLODMethod`: `PARTICLESYSTEMLODMETHOD_DirectSet` (verified in `Engine.upk`).
const LOD_METHOD_DIRECT_SET: u8 = 1;

/// The engine flags the two natives test (the note's section 1), a harness input (hub ruling 1 on #597).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParticleEngineFlags {
    pub is_game: bool,
    pub is_editor: bool,
    pub particles_allowed: bool,
    pub game_thread_lod: bool,
    pub force_lowest: bool,
    pub lod_bias: i32,
    pub system_detail_mode: u8,
}

impl ParticleEngineFlags {
    /// The values the hub ruled for the slice (UNVERIFIED): a game session, particles allowed, the game-thread LOD
    /// flag set, no forced lowest LOD, LOD bias 0, system detail mode 0 (`DM_Low`).
    pub const SLICE: Self = ParticleEngineFlags {
        is_game: true,
        is_editor: false,
        particles_allowed: true,
        game_thread_lod: true,
        force_lowest: false,
        lod_bias: 0,
        system_detail_mode: 0,
    };
}

/// Records the engine flags in `vm`'s world (world set-up).
pub fn add_particle_engine_flags(vm: &mut Vm, flags: ParticleEngineFlags) -> Result<(), VmError> {
    vm.add_service(flags)?;
    Ok(())
}

/// The kinds the preflight checks a declaration against (the note's section 7.1).
#[derive(Clone, Copy)]
pub(super) enum K {
    Bool,
    Float,
    Int,
    Byte,
    Name,
    /// An object reference whose declared class has this name.
    Obj(&'static str),
    /// A struct with these scalar fields (more allowed).
    StructOf(&'static [(&'static str, K)]),
    /// An array of this kind.
    ArrayOf(&'static K),
    /// An array of anything.
    Array,
}

const POINTER: K = K::StructOf(&[]);
const VECTOR: K = K::StructOf(&[("X", K::Float), ("Y", K::Float), ("Z", K::Float)]);
const ROTATOR: K = K::StructOf(&[("Pitch", K::Int), ("Yaw", K::Int), ("Roll", K::Int)]);

/// The component's declarations (section 7.1, both lists, and #581's steps 6 to 10).
pub(super) const COMPONENT_FIELDS: [(&str, K); 41] = [
    ("bAutoActivate", K::Bool),
    ("bIsActive", K::Bool),
    ("bWasDeactivated", K::Bool),
    ("bJustAttached", K::Bool),
    ("bWasCompleted", K::Bool),
    ("bSuppressSpawning", K::Bool),
    ("bHasBeenActivated", K::Bool),
    ("bLODUpdatePending", K::Bool),
    ("bOverrideLODMethod", K::Bool),
    ("bWarmingUp", K::Bool),
    ("bSkipUpdateDynamicDataDuringTick", K::Bool),
    ("bRecacheViewRelevance", K::Bool),
    ("bSkipSpawnCountCheck", K::Bool),
    ("bIsViewRelevanceDirty", K::Bool),
    ("AudioEnabled", K::Bool),
    ("bStartEventPlayed", K::Bool),
    ("EmitterDelay", K::Float),
    ("AudioEventDelay", K::Float),
    ("AccumTickTime", K::Float),
    ("WarmupTime", K::Float),
    ("LODLevel", K::Int),
    ("LODMethod", K::Byte),
    (
        "LoopingAkPlayingInfo",
        K::StructOf(&[("SourceComponent", K::Obj("AkComponent")), ("AkPlayingId", K::Int)]),
    ),
    ("EmitterInstances", K::ArrayOf(&POINTER)),
    ("SMComponents", K::Array),
    ("SMMaterialInterfaces", K::Array),
    ("Template", K::Obj("ParticleSystem")),
    ("DetailMode", K::Byte),
    ("HiddenGame", K::Bool),
    ("bIgnoreOwnerHidden", K::Bool),
    ("LastRenderTime", K::Float),
    ("Owner", K::Obj("Actor")),
    ("bAttached", K::Bool),
    ("bNeedsReattach", K::Bool),
    ("bNeedsUpdateTransform", K::Bool),
    ("Scene", POINTER),
    ("bAcceptsLights", K::Bool),
    ("AbsoluteTranslation", K::Bool),
    ("AbsoluteRotation", K::Bool),
    ("AbsoluteScale", K::Bool),
    ("Rotation", ROTATOR),
];

/// The template's declarations (section 7.1).
pub(super) const TEMPLATE_FIELDS: [(&str, K); 18] = [
    ("PhysxParticleSystemRef", K::Obj("ParticleSystem")),
    ("bLoadIfPhysXLevel0", K::Bool),
    ("bLoadIfPhysXLevel1", K::Bool),
    ("bLoadIfPhysXLevel2", K::Bool),
    ("bUseDelayRange", K::Bool),
    ("bSkipSpawnCountCheck", K::Bool),
    ("Delay", K::Float),
    ("DelayLow", K::Float),
    ("fAudioDelaySeconds", K::Float),
    ("WarmupTime", K::Float),
    ("LODMethod", K::Byte),
    ("LODDistances", K::ArrayOf(&K::Float)),
    ("LODSettings", K::ArrayOf(&K::StructOf(&[("bLit", K::Bool)]))),
    ("Emitters", K::Array),
    ("StartAudioEvent", K::Obj("AkEvent")),
    ("StopAudioEvent", K::Obj("AkEvent")),
    ("StartLoopingAudioEvent", K::Obj("AkEvent")),
    ("StopLoopingAudioEvent", K::Obj("AkEvent")),
];

/// The owner's declarations the owner tests read.
pub(super) const OWNER_FIELDS: [(&str, K); 4] = [
    ("bStatic", K::Bool),
    ("bTickIsDisabled", K::Bool),
    ("bDeleteMe", K::Bool),
    ("Components", K::Array),
];

pub(super) const VECTOR_KIND: K = VECTOR;

/// Scalar (`array_dim == 1`) declared [`PropKind`] for `name` on `o`, else `VmError::Script`.
fn scalar_declared(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<PropKind, VmError> {
    let class = vm.space.heap.get(o)?.class;
    let p = vm.space.prop(class, name).ok_or_else(|| {
        bad(
            what,
            format!("{} declares no {name}", ow_attr::eval::class_path(&vm.space, o)),
        )
    })?;
    let decl = vm
        .space
        .classes
        .decl(p)
        .ok_or_else(|| bad(what, format!("{name} has no declaration")))?;
    if decl.array_dim != 1 {
        return Err(bad(
            what,
            format!("{name} is not scalar (array_dim {})", decl.array_dim),
        ));
    }
    Ok(decl.kind.clone())
}

fn kind_fits(vm: &Vm, kind: &PropKind, want: K) -> bool {
    let named = |c: ow_object::ids::ClassId, n: &str| {
        vm.space.classes.get_layout(c).is_some_and(|l| l.path().name() == n)
    };
    match (want, kind) {
        (K::Bool, PropKind::Bool) | (K::Float, PropKind::Float) | (K::Int, PropKind::Int) => true,
        (K::Byte, PropKind::Byte { .. }) | (K::Name, PropKind::Name) | (K::Array, PropKind::Array(_)) => true,
        (K::Obj(n), PropKind::Object { class }) => named(*class, n),
        (K::ArrayOf(inner), PropKind::Array(k)) => kind_fits(vm, k, *inner),
        (K::StructOf(fields), PropKind::Struct(s)) => {
            let Some(layout) = vm.space.classes.struct_layout(*s) else {
                return false;
            };
            fields.iter().all(|(n, k)| {
                vm.space
                    .names
                    .find(n)
                    .and_then(|id| layout.field(id))
                    .is_some_and(|(_, d)| d.array_dim == 1 && kind_fits(vm, &d.kind, *k))
            })
        }
        _ => false,
    }
}

/// Each `(name, kind)` declared as scalar (`array_dim == 1`) on `o` with that kind, else a data error naming it.
pub(super) fn check(vm: &Vm, o: ObjRef, fields: &[(&str, K)], what: &str) -> Result<(), VmError> {
    for &(name, want) in fields {
        let kind = scalar_declared(vm, o, name, what)?;
        if !kind_fits(vm, &kind, want) {
            return Err(bad(
                what,
                format!("{name} is declared as {kind:?}, not the kind the note reads"),
            ));
        }
    }
    Ok(())
}

/// Whether `o` itself is a class-default / template object (self-only test matching native `BeginDeferred*` owner
/// check; `NATIVE_PARTICLE_ACTIVATION_GAPS.md` §4.2).
fn is_template_self(vm: &Vm, o: ObjRef) -> Result<bool, VmError> {
    let x = vm.space.heap.get(o)?;
    Ok(matches!(x.origin, Origin::Default { .. })
        || vm.space.names.text(x.name).starts_with("Default__"))
}

/// The plan: the overlay of planned values and the writes in the native's order.
pub(super) struct Setup<'a> {
    pub vm: &'a Vm,
    /// The component as the plan reads it: a held component, or the default object a new one is made from.
    pub c: ObjRef,
    /// Whether `c` stands for a new component (never a template object).
    pub new: bool,
    pub flags: ParticleEngineFlags,
    /// Opt-in `ParityMode::Off` First-Hour fallback enabled (`AttachMeshFallbackPolicy`; UNVERIFIED).
    fallback: bool,
    overlay: DetMap<(ObjRef, &'static str), Value>,
    pub writes: Vec<(ObjRef, &'static str, Value)>,
}

impl<'a> Setup<'a> {
    pub fn new(vm: &'a Vm, c: ObjRef, new: bool, flags: ParticleEngineFlags) -> Self {
        Setup {
            vm,
            c,
            new,
            flags,
            fallback: super::fallback_enabled(vm),
            overlay: DetMap::new(),
            writes: Vec::new(),
        }
    }

    /// `name` on `o` as the plan has it so far (refusing decode-skipped heap slots as typed `NotRead`).
    pub fn get(&self, o: ObjRef, name: &'static str) -> Result<Value, VmError> {
        match self.overlay.get(&(o, name)) {
            Some(v) => Ok(v.clone()),
            None => {
                check_not_skipped(self.vm, o, name, WHAT, RECORD_ACTIVATION)?;
                required(self.vm, o, name, WHAT)
            }
        }
    }

    pub fn flag(&self, o: ObjRef, name: &'static str) -> Result<bool, VmError> {
        match self.get(o, name)? {
            Value::Bool(b) => Ok(b),
            other => Err(bad(WHAT, format!("{name} holds {}, not a bool", other.kind_name()))),
        }
    }

    fn float(&self, o: ObjRef, name: &'static str) -> Result<f32, VmError> {
        match self.get(o, name)? {
            Value::Float(f) => Ok(f),
            other => Err(bad(WHAT, format!("{name} holds {}, not a float", other.kind_name()))),
        }
    }

    fn int(&self, o: ObjRef, name: &'static str) -> Result<i32, VmError> {
        match self.get(o, name)? {
            Value::Int(i) => Ok(i),
            other => Err(bad(WHAT, format!("{name} holds {}, not an int", other.kind_name()))),
        }
    }

    fn byte(&self, o: ObjRef, name: &'static str) -> Result<u8, VmError> {
        match self.get(o, name)? {
            Value::Byte(b) => Ok(b),
            other => Err(bad(WHAT, format!("{name} holds {}, not a byte", other.kind_name()))),
        }
    }

    pub fn object(&self, o: ObjRef, name: &'static str) -> Result<Option<ObjRef>, VmError> {
        object_of(&self.get(o, name)?, WHAT)
    }

    pub fn array(&self, o: ObjRef, name: &'static str) -> Result<Vec<Value>, VmError> {
        match self.get(o, name)? {
            Value::Array(a) => Ok(a.as_ref().clone()),
            other => Err(bad(WHAT, format!("{name} holds {}, not an array", other.kind_name()))),
        }
    }

    /// Plans `o.name := v`: checked against the scalar declaration by the heap's own write rules, and the destination's
    /// slot read, so no write is refused after an earlier one.
    pub fn set(&mut self, o: ObjRef, name: &'static str, v: Value) -> Result<(), VmError> {
        let kind = scalar_declared(self.vm, o, name, WHAT)?;
        self.vm
            .space
            .heap
            .check_value(&self.vm.space.classes, &kind, &v)
            .map_err(|e| bad(WHAT, format!("{name} cannot take the planned value: {e}")))?;
        if !self.overlay.contains_key(&(o, name)) {
            required(self.vm, o, name, WHAT)?;
        }
        self.overlay.insert((o, name), v.clone());
        self.writes.push((o, name, v));
        Ok(())
    }

    /// Records `o.name := v` as already planned elsewhere (part 1's attach plan, which checked it).
    pub fn planned(&mut self, o: ObjRef, name: &'static str, v: Value) {
        self.overlay.insert((o, name), v.clone());
        self.writes.push((o, name, v));
    }

    /// A class default (or one of its subobjects) on the component's outer chain.
    fn is_template_object(&self) -> Result<bool, VmError> {
        if self.new {
            return Ok(false);
        }
        let mut at = Some(self.c);
        while let Some(o) = at {
            if is_template_self(self.vm, o)? {
                return Ok(true);
            }
            at = self.vm.space.heap.get(o)?.outer;
        }
        Ok(false)
    }

    /// Refined owned-branch guard of `BeginDeferredReattach` and `BeginDeferredUpdateTransform`
    /// (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §4.2, UNVERIFIED): requires resident `owner`, then returns true iff
    /// `(bStatic || bTickIsDisabled) && !bDeleteMe && !destroyed && !is_template_owner`.
    fn static_owner(&self, owner: ObjRef) -> Result<bool, VmError> {
        require_resident_particle(self.vm, owner, REATTACH_OWNER_NOT_LOADED)?;
        check(self.vm, owner, &OWNER_FIELDS, WHAT)?;
        let destroyed = self.vm.space.heap.get(owner)?.destroyed;
        Ok((self.flag(owner, "bStatic")? || self.flag(owner, "bTickIsDisabled")?)
            && !self.flag(owner, "bDeleteMe")?
            && !destroyed
            && !is_template_self(self.vm, owner)?)
    }

    /// "Attached" (hub ruling 3): `bAttached`, or in its `Owner`'s `Components`, where part 1's attach put it.
    fn attached(&self) -> Result<bool, VmError> {
        if self.flag(self.c, "bAttached")? {
            return Ok(true);
        }
        let Some(owner) = self.object(self.c, "Owner")? else {
            return Ok(false);
        };
        require_resident_particle(self.vm, owner, REATTACH_OWNER_NOT_LOADED)?;
        check(self.vm, owner, &OWNER_FIELDS[3..], WHAT)?;
        Ok(self.array(owner, "Components")?.contains(&Value::Object(Some(self.c))))
    }

    /// Part 1's immediate conditional component update (section 2, step 4; section 7.3, step 3;
    /// `NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md` §2.1): reached whenever `bAttached` and `bNeedsReattach` are
    /// set regardless of whether `Owner` is static or has ticking disabled (distinct from deferred `deferred_reattach`).
    fn conditional_update(&mut self, owner: ObjRef) -> Result<(), VmError> {
        let c = self.c;
        if self.attached()? {
            if self.flag(c, "bNeedsReattach")? {
                if self.fallback {
                    // UNVERIFIED Off-mode First-Hour fallback: bypass missing render proxy reattach.
                    self.set(c, "bNeedsReattach", Value::Bool(false))?;
                    self.set(c, "bNeedsUpdateTransform", Value::Bool(false))?;
                    return Ok(());
                }
                if self.object(c, "Owner")?.is_some() {
                    return Err(NotYet::layer_absent(REATTACH_OWNER, SCENE_RENDER_LAYER, RECORD).into());
                }
                if !is_zero(&self.get(c, "Scene")?, WHAT)? {
                    return Err(NotYet::layer_absent(REATTACH_SCENE, SCENE_RENDER_LAYER, RECORD).into());
                }
                return Ok(());
            }
            if self.flag(c, "bNeedsUpdateTransform")? {
                self.set(c, "bNeedsUpdateTransform", Value::Bool(false))?;
            }
            return Ok(());
        }
        if self.vm.service::<SceneLayer>().is_none() && !self.fallback {
            return Err(NotYet::layer_absent(ATTACH, SCENE_LAYER, RECORD).into());
        }
        self.set(c, "bNeedsReattach", Value::Bool(false))?;
        self.set(c, "bNeedsUpdateTransform", Value::Bool(false))?;
        self.set(c, "Owner", Value::Object(Some(owner)))
    }

    /// `StopAudio` (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §2.2, UNVERIFIED) on `template` as it is at that moment.
    fn stop_audio(
        &mut self,
        template: Option<ObjRef>,
        text: &'static str,
        unloaded: &'static str,
        record: &'static str,
    ) -> Result<(), VmError> {
        let c = self.c;
        let owner = self.object(c, "Owner")?;
        if !self.flag(c, "AudioEnabled")? || !(self.flags.is_game || owner.is_none()) {
            return Ok(());
        }
        let destroyed = self.vm.space.heap.get(c)?.destroyed;
        // Template residency and declaration check ONLY when !destroyed (§2.2 step 1).
        let mut usable_template = template;
        if !destroyed
            && let Some(t) = template
        {
            if let Err(e) = require_resident_particle(self.vm, t, unloaded) {
                if self.fallback && matches!(e, VmError::NotYet(_)) {
                    usable_template = None;
                } else {
                    return Err(e);
                }
            } else {
                check(self.vm, t, &TEMPLATE_FIELDS[15..], WHAT)?;
            }
        }
        // Looping sound playing test (§2.2 step 2): requires BOTH SourceComponent != None AND AkPlayingId != 0.
        let info = self.get(c, "LoopingAkPlayingInfo")?;
        let id = match field(self.vm, &info, "AkPlayingId")? {
            Value::Int(id) => id,
            other => {
                return Err(bad(
                    WHAT,
                    format!("LoopingAkPlayingInfo.AkPlayingId holds {}, not an int", other.kind_name()),
                ));
            }
        };
        let source = match field(self.vm, &info, "SourceComponent")? {
            Value::Object(o) => o,
            other => {
                return Err(bad(
                    WHAT,
                    format!(
                        "LoopingAkPlayingInfo.SourceComponent holds {}, not an object",
                        other.kind_name()
                    ),
                ));
            }
        };
        let looping_active = source.is_some() && id != 0;
        // StopAudioEvent posts only when !destroyed, template & StopAudioEvent are non-null, and (in a game session)
        // Owner is non-null (§2.2 step 3).
        let needs_stop_event = if !destroyed && (owner.is_some() || !self.flags.is_game) {
            match usable_template {
                Some(t) => self.object(t, "StopAudioEvent")?.is_some(),
                None => false,
            }
        } else {
            false
        };
        if (needs_stop_event || looping_active) && !self.fallback {
            return Err(NotYet::layer_absent(text, AUDIO_LAYER, record).into());
        }
        // Always inside the entry gate (even when destroyed): clear bStartEventPlayed and zero LoopingAkPlayingInfo.
        let kind = scalar_declared(self.vm, c, "LoopingAkPlayingInfo", WHAT)?;
        self.set(c, "bStartEventPlayed", Value::Bool(false))?;
        self.set(c, "LoopingAkPlayingInfo", self.vm.space.classes.zero_value(&kind))
    }

    /// Single-hop `EffectiveParticleSystemAfterPhysXMutator()` (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §3.2, UNVERIFIED).
    /// Returns `t` unchanged with zero `EngineObject` lookup when `PhysxParticleSystemRef` is `None` or all three
    /// `bLoadIfPhysXLevel{0,1,2}` bools are false.
    fn resolve_physx_template(&self, t: ObjRef) -> Result<ObjRef, VmError> {
        let Some(physx_t) = self.object(t, "PhysxParticleSystemRef")? else {
            return Ok(t);
        };
        let b0 = self.flag(t, "bLoadIfPhysXLevel0")?;
        let b1 = self.flag(t, "bLoadIfPhysXLevel1")?;
        let b2 = self.flag(t, "bLoadIfPhysXLevel2")?;
        if !(b0 || b1 || b2) {
            return Ok(t);
        }
        let engine = match self.vm.service::<ow_world::world::online::EngineObject>() {
            Some(e) => e
                .try_borrow()
                .map_err(|_| VmError::ServiceBorrowed("EngineObject"))?
                .0,
            None => {
                if self.fallback {
                    // UNVERIFIED Off-mode First-Hour fallback: keep base template without EngineObject.
                    return Ok(t);
                }
                return Err(NotYet::layer_absent(
                    PHYSX,
                    ow_world::world::physx_level::ENGINE_LAYER,
                    RECORD_GAPS,
                )
                .into());
            }
        };
        if let Err(e) = require_resident_particle(
            self.vm,
            engine,
            "ParticleSystemComponent.SetTemplate: EngineObject is not loaded (a load is a write)",
        ) {
            if self.fallback && matches!(e, VmError::NotYet(_)) {
                return Ok(t);
            }
            return Err(e);
        }
        let kind = scalar_declared(self.vm, engine, "PhysXLevel", WHAT)?;
        if !matches!(kind, PropKind::Int) {
            return Err(bad(
                WHAT,
                format!("Engine.PhysXLevel is declared as {kind:?}, not an int"),
            ));
        }
        let class = self.vm.space.heap.get(engine)?.class;
        let p = self
            .vm
            .space
            .prop(class, "PhysXLevel")
            .ok_or_else(|| bad(WHAT, "Engine declares no PhysXLevel"))?;
        if self.vm.defs.is_skipped_or_inherited(&self.vm.space, engine, p) {
            if self.fallback {
                return Ok(t);
            }
            return Err(NotYet::not_read(
                format!(
                    "{WHAT}: {}.PhysXLevel was skipped on decode (tainted default)",
                    ow_attr::eval::class_path(&self.vm.space, engine),
                ),
                RECORD_GAPS,
            )
            .into());
        }
        let level = match *self.vm.space.read(engine, PropAddr::scalar(p))? {
            Value::Int(i) => i,
            ref other => {
                return Err(bad(
                    WHAT,
                    format!("Engine.PhysXLevel holds {}, not an int", other.kind_name()),
                ));
            }
        };
        let matches_level = (level == 0 && b0) || (level == 1 && b1) || (level == 2 && b2);
        if !matches_level {
            return Ok(t);
        }
        if let Err(e) = require_resident_particle(
            self.vm,
            physx_t,
            "ParticleSystemComponent.SetTemplate: PhysxParticleSystemRef is not loaded (a load is a write)",
        ) {
            if self.fallback && matches!(e, VmError::NotYet(_)) {
                return Ok(t);
            }
            return Err(e);
        }
        check(self.vm, physx_t, &TEMPLATE_FIELDS, WHAT)?;
        Ok(physx_t)
    }

    /// `SetTemplate(NewTemplate)` for `None` or `Some(t)` (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §§3, 7; UNVERIFIED).
    pub fn set_template(&mut self, new_template: Option<ObjRef>) -> Result<(), VmError> {
        let (c, f) = (self.c, self.flags);
        check(self.vm, c, &COMPONENT_FIELDS, WHAT)?;
        if let Some(raw_t) = new_template {
            check(self.vm, raw_t, &TEMPLATE_FIELDS, WHAT)?;
        }
        // Step 1, particles not allowed: Template := None and nothing else.
        if !f.particles_allowed {
            return self.set(c, "Template", Value::Object(None));
        }
        // Step 2, single-hop PhysX swap (game session, present NewTemplate).
        let t = match new_template {
            Some(raw_t) => Some(self.resolve_physx_template(raw_t)?),
            None => None,
        };
        let template_object = self.is_template_object()?;
        self.set(c, "bIsViewRelevanceDirty", Value::Bool(true))?;
        // Step 3, ConditionalUpdateComponent (only when NewTemplate is present and !template_object and Owner != None).
        if t.is_some()
            && !template_object
            && let Some(owner) = self.object(c, "Owner")?
        {
            self.conditional_update(owner)?;
        }
        self.set(c, "bWasCompleted", Value::Bool(false))?;
        let old = self.object(c, "Template")?;
        let changed = old != t;
        let (was_active, was_deactivated) = (self.flag(c, "bIsActive")?, self.flag(c, "bWasDeactivated")?);
        // Step 4, ResetParticles(changed) (skipped for template objects; bIsActive := false before SM* clears).
        if !template_object {
            if !self.array(c, "EmitterInstances")?.is_empty() && !self.fallback {
                return Err(NotYet::layer_absent(INSTANCES_RESET, PARTICLE_LAYER, RECORD_ACTIVATION).into());
            }
            self.set(c, "bIsActive", Value::Bool(false))?;
            if changed {
                self.set(c, "SMComponents", Value::array(Vec::new()))?;
                self.set(c, "SMMaterialInterfaces", Value::array(Vec::new()))?;
            }
            self.stop_audio(old, OLD_AUDIO, OLD_NOT_LOADED, RECORD_ACTIVATION)?;
        }
        self.set(c, "Template", Value::Object(t))?;
        let Some(t) = t else {
            // SetTemplate(None) tail (§7.1 step 10): clear bAcceptsLights and WarmupTime; skip activate/init/reattach.
            self.set(c, "bAcceptsLights", Value::Bool(false))?;
            return self.set(c, "WarmupTime", Value::Float(0.0));
        };
        let warm_up = self.float(t, "WarmupTime")?;
        let warm_up = if self.fallback && !warm_up.is_finite() { 0.0 } else { warm_up };
        self.set(c, "WarmupTime", Value::Float(warm_up))?;
        // Step 6, the choice (values read before the reset cleared bIsActive).
        if !template_object {
            if self.flag(c, "bAutoActivate")? || (was_active && !was_deactivated) {
                self.activate(Some(t))?;
            } else {
                self.initialise(Some(t))?;
            }
        }
        // bAcceptsLights from LODSettings[LODLevel], false out of range.
        let lod = self.int(c, "LODLevel")?;
        let lods = self.array(t, "LODSettings")?;
        let mut lit = Vec::with_capacity(lods.len());
        for entry in &lods {
            match field(self.vm, entry, "bLit")? {
                Value::Bool(b) => lit.push(b),
                other => {
                    return Err(bad(
                        WHAT,
                        format!("an LODSettings entry's bLit holds {}, not a bool", other.kind_name()),
                    ));
                }
            }
        }
        let lit = usize::try_from(lod)
            .ok()
            .and_then(|i| lit.get(i).copied())
            .unwrap_or(false);
        self.set(c, "bAcceptsLights", Value::Bool(lit))?;
        // The deferred reattach (#581's step 5.3), when T changed; the port has no render proxy.
        if !template_object && changed {
            self.deferred_reattach()?;
        }
        Ok(())
    }

    /// `BeginDeferredReattach` (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §4.2, UNVERIFIED):
    /// static/tick-disabled live non-template owner -> `LayerAbsent(SCENE_RENDER_LAYER)`; ownerless with non-zero
    /// `Scene` AND (`bAttached || destroyed`) -> `LayerAbsent(SCENE_RENDER_LAYER)`; else plans `bNeedsReattach := true`.
    pub fn deferred_reattach(&mut self) -> Result<(), VmError> {
        let c = self.c;
        if !self.fallback {
            match self.object(c, "Owner")? {
                Some(o) if self.static_owner(o)? => {
                    return Err(NotYet::layer_absent(REATTACH_OWNER, SCENE_RENDER_LAYER, RECORD).into());
                }
                Some(_) => {}
                None => {
                    let attached = self.flag(c, "bAttached")?;
                    let destroyed = self.vm.space.heap.get(c)?.destroyed;
                    if (attached || destroyed) && !is_zero(&self.get(c, "Scene")?, WHAT)? {
                        return Err(NotYet::layer_absent(REATTACH_SCENE, SCENE_RENDER_LAYER, RECORD).into());
                    }
                }
            }
        }
        self.set(c, "bNeedsReattach", Value::Bool(true))
    }

    /// `BeginDeferredUpdateTransform` refusals (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §§4.2–4.3, UNVERIFIED):
    /// static/tick-disabled live non-template owner -> `LayerAbsent(SCENE_RENDER_LAYER)` ([`C2`]); ownerless
    /// `bAttached && bIsActive` -> `LayerAbsent(SCENE_RENDER_LAYER)` ([`D`]); ownerless inactive (`!bIsActive`) -> exact
    /// no-op.
    pub fn transform_refusals(&self) -> Result<(), VmError> {
        if self.fallback {
            return Ok(());
        }
        match self.object(self.c, "Owner")? {
            Some(o) if self.static_owner(o)? => {
                Err(NotYet::layer_absent(C2, SCENE_RENDER_LAYER, RECORD_PARTICLES).into())
            }
            Some(_) => Ok(()),
            None if self.flag(self.c, "bAttached")? && self.flag(self.c, "bIsActive")? => {
                Err(NotYet::layer_absent(D, SCENE_RENDER_LAYER, RECORD_PARTICLES).into())
            }
            None => Ok(()),
        }
    }

    /// The LOD for location and its application (section 3, steps 2 and 16): more than one LOD distance needs the
    /// local players' view; with at most one the level is 0, and a level that would change is [`LOD_CHANGE`].
    fn lod_for_location(&mut self, t: ObjRef) -> Result<(), VmError> {
        let distances = self.array(t, "LODDistances")?;
        for d in &distances {
            if !matches!(d, Value::Float(_)) {
                return Err(bad(
                    WHAT,
                    format!("an LODDistances entry holds {}, not a float", d.kind_name()),
                ));
            }
        }
        if distances.len() > 1 && !self.fallback {
            return Err(NotYet::layer_absent(LOD_LOCATION, CAMERA_LAYER, RECORD_ACTIVATION).into());
        }
        self.apply_lod_level(t, 0)
    }

    /// Step 16, applying an LOD level, only when T has LOD distances: the level plus the LOD bias, clamped to
    /// `0 .. T.LODDistances.len() - 1`. A level that differs from `LODLevel` is [`LOD_CHANGE`].
    fn apply_lod_level(&mut self, t: ObjRef, level: i32) -> Result<(), VmError> {
        let count = i32::try_from(self.array(t, "LODDistances")?.len()).unwrap_or(i32::MAX);
        if count == 0 {
            return Ok(());
        }
        let target = level.saturating_add(self.flags.lod_bias).clamp(0, count - 1);
        if target != self.int(self.c, "LODLevel")? {
            if self.fallback {
                // UNVERIFIED Off-mode First-Hour fallback: record target LODLevel without render-proxy reattach.
                return self.set(self.c, "LODLevel", Value::Int(target));
            }
            return Err(NotYet::not_ported(LOD_CHANGE, RECORD_ACTIVATION).into());
        }
        Ok(())
    }

    /// `LastRenderTime` := the world's time (section 3, step 15).
    fn last_render_time(&mut self) -> Result<(), VmError> {
        if self.vm.service::<WorldTimeQuery>().is_none() {
            if self.fallback {
                // UNVERIFIED Off-mode First-Hour fallback: leave LastRenderTime unchanged when no world clock exists.
                return Ok(());
            }
            return Err(NotYet::layer_absent(WORLD_TIME, CLOCK_LAYER, RECORD_ACTIVATION).into());
        }
        let time = self.vm.world_time_seconds()?;
        let time = if self.fallback && !time.is_finite() { 0.0 } else { time };
        self.set(self.c, "LastRenderTime", Value::Float(time))
    }

    /// The activation, `ActivateSystem(false)`.
    pub fn activate(&mut self, t: Option<ObjRef>) -> Result<(), VmError> {
        self.activate_with(t, false)
    }

    /// `ActivateSystem(bFlagAsJustAttached)` for `None` or `Some(t)` (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §8;
    /// UNVERIFIED).
    pub fn activate_with(&mut self, t: Option<ObjRef>, flag_as_just_attached: bool) -> Result<(), VmError> {
        let (c, f) = (self.c, self.flags);
        // Step 0: a template object does nothing at all.
        if self.is_template_object()? {
            return Ok(());
        }
        // Step 1: particles not allowed or DetailMode above system detail mode skips to step 15.
        if !f.particles_allowed || self.byte(c, "DetailMode")? > f.system_detail_mode {
            return self.last_render_time();
        }
        // Step 2: DetermineLODLevelForLocation (no-op when Template is None).
        if f.game_thread_lod
            && let Some(t) = t
        {
            self.lod_for_location(t)?;
        }
        // Step 3: bFlagAsJustAttached.
        if flag_as_just_attached {
            self.set(c, "bJustAttached", Value::Bool(true))?;
        }
        // Step 4: template timings and StopAudio (skipped completely when Template is None).
        if let Some(t) = t {
            if self.flag(t, "bUseDelayRange")? && !self.fallback {
                return Err(NotYet::not_ported(DELAY_RANGE, RECORD_ACTIVATION).into());
            }
            let (delay, audio_delay) = (self.float(t, "Delay")?, self.float(t, "fAudioDelaySeconds")?);
            let delay = if self.fallback && !delay.is_finite() { 0.0 } else { delay };
            let audio_delay = if self.fallback && !audio_delay.is_finite() { 0.0 } else { audio_delay };
            self.set(c, "EmitterDelay", Value::Float(delay))?;
            self.set(c, "AudioEventDelay", Value::Float(audio_delay))?;
            self.stop_audio(Some(t), TEMPLATE_AUDIO, T_NOT_LOADED, RECORD_ACTIVATION)?;
        }
        // Step 5: capture old bWasDeactivated, clear status flags, set bIsActive := true.
        let w = self.flag(c, "bWasDeactivated")?;
        for name in ["bWasCompleted", "bSuppressSpawning", "bWasDeactivated"] {
            self.set(c, name, Value::Bool(false))?;
        }
        self.set(c, "bIsActive", Value::Bool(true))?;
        // Step 6, no render proxy: BeginDeferredUpdateTransform.
        self.set(c, "bNeedsUpdateTransform", Value::Bool(true))?;
        self.transform_refusals()?;
        // Step 7: existing EmitterInstances need the particle layer; none runs InitParticles.
        if !self.array(c, "EmitterInstances")?.is_empty() && !self.fallback {
            return Err(NotYet::layer_absent(INSTANCES_RESET, PARTICLE_LAYER, RECORD_ACTIVATION).into());
        }
        self.initialise(t)?;
        // Step 8: mark activated.
        self.set(c, "bHasBeenActivated", Value::Bool(true))?;
        // Step 10: owner conditional update, or ownerless active UpdateTransform when w && bAttached.
        match self.object(c, "Owner")? {
            Some(owner) => {
                if w {
                    self.set(c, "bNeedsUpdateTransform", Value::Bool(true))?;
                }
                self.conditional_update(owner)?;
            }
            // Immediate activation ownerless transform update (`NATIVE_COMPONENT_ATTACH_SKELETAL_AND_TREE_GAPS.md`
            // §2.1): distinct from `BeginDeferredUpdateTransform` (`transform_refusals`), reached only when `Owner` is
            // absent, `bAttached` is set, and `bWasDeactivated` was previously set.
            None if w && self.flag(c, "bAttached")? => {
                if !self.fallback {
                    return Err(NotYet::layer_absent(D, SCENE_RENDER_LAYER, RECORD_PARTICLES).into());
                }
            }
            None => {}
        }
        // Step 11: LOD level (`NATIVE_PARTICLE_ACTIVATION_GAPS.md` §8): forced lowest always writes
        // `bOverrideLODMethod`/`LODMethod` even when `Template == None`, while `SetLODLevel(0)` is a native no-op when
        // `Template == None` (leaves `LODLevel`, `bRecacheViewRelevance`, and `bNeedsReattach` untouched).
        if f.force_lowest {
            self.set(c, "bOverrideLODMethod", Value::Bool(true))?;
            self.set(c, "LODMethod", Value::Byte(LOD_METHOD_DIRECT_SET))?;
            if let Some(t) = t {
                let count = i32::try_from(self.array(t, "LODDistances")?.len()).unwrap_or(i32::MAX);
                self.apply_lod_level(t, count.saturating_sub(1))?;
            }
        } else {
            let automatic = if self.flag(c, "bOverrideLODMethod")? {
                self.byte(c, "LODMethod")? != LOD_METHOD_DIRECT_SET
            } else {
                match t {
                    Some(t) => self.byte(t, "LODMethod")? != LOD_METHOD_DIRECT_SET,
                    None => false,
                }
            };
            if automatic
                && f.game_thread_lod
                && let Some(t) = t
            {
                self.lod_for_location(t)?;
            }
        }
        // Step 12: warm-up (checks component's own WarmupTime even when Template is None).
        if self.float(c, "WarmupTime")? != 0.0 && !self.fallback {
            return Err(NotYet::layer_absent(WARM_UP, PARTICLE_LAYER, RECORD_ACTIVATION).into());
        }
        // Step 13 & 15.
        self.set(c, "AccumTickTime", Value::Float(0.0))?;
        self.last_render_time()
    }

    /// `InitParticles` (section 4 & `NATIVE_PARTICLE_ACTIVATION_GAPS.md` §8.1 step 7): when `t` is `None`, inner
    /// `InitParticles` writes nothing, while the outer helper still sets `AccumTickTime := 0.0` if attached.
    pub fn initialise(&mut self, t: Option<ObjRef>) -> Result<(), VmError> {
        let c = self.c;
        if self.byte(c, "DetailMode")? > self.flags.system_detail_mode {
            return Ok(());
        }
        if let Some(t) = t {
            let (warm_up, skip) = (self.float(t, "WarmupTime")?, self.flag(t, "bSkipSpawnCountCheck")?);
            let warm_up = if self.fallback && !warm_up.is_finite() { 0.0 } else { warm_up };
            self.set(c, "WarmupTime", Value::Float(warm_up))?;
            self.set(c, "bSkipSpawnCountCheck", Value::Bool(skip))?;
            if self.array(c, "EmitterInstances")?.is_empty() {
                self.set(c, "SMComponents", Value::array(Vec::new()))?;
                self.set(c, "SMMaterialInterfaces", Value::array(Vec::new()))?;
            }
            self.set(c, "bWasCompleted", Value::Bool(false))?;
        }
        if self.attached()? {
            self.set(c, "AccumTickTime", Value::Float(0.0))?;
            if !self.flag(c, "bIsActive")? && self.flag(c, "bAutoActivate")? && !self.flag(c, "bWasDeactivated")? {
                self.activate(t)?;
            }
        }
        Ok(())
    }
}

/// The engine flags from the world (`LayerAbsent(HARNESS_LAYER)` if missing, `NotPorted` outside a game session).
pub fn engine_flags(vm: &Vm) -> Result<ParticleEngineFlags, VmError> {
    let fallback = super::fallback_enabled(vm);
    let flags = match vm.service::<ParticleEngineFlags>() {
        Some(f) => *f.try_borrow().map_err(|_| VmError::ServiceBorrowed("ParticleEngineFlags"))?,
        None if fallback => {
            // UNVERIFIED Off-mode First-Hour fallback: use slice engine flags when harness did not install them.
            return Ok(ParticleEngineFlags::SLICE);
        }
        None => return Err(NotYet::layer_absent(FLAGS, HARNESS_LAYER, RECORD_ACTIVATION).into()),
    };
    if !flags.is_game || flags.is_editor {
        if fallback {
            return Ok(ParticleEngineFlags { is_game: true, is_editor: false, ..flags });
        }
        return Err(NotYet::not_ported(OUTSIDE_SESSION, RECORD_ACTIVATION).into());
    }
    Ok(flags)
}

/// Residency guard without loading (`LayerAbsent(DEFS_LAYER)` for unloaded, failed, or short/slotless handles).
fn require_resident_particle(vm: &Vm, o: ObjRef, what: &'static str) -> Result<(), VmError> {
    let x = vm.space.heap.get(o)?;
    let short = vm
        .space
        .classes
        .get_layout(x.class)
        .is_some_and(|l| x.slots.len() < l.slot_count() as usize);
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || short {
        return Err(NotYet::layer_absent(what, DEFS_LAYER, RECORD_ACTIVATION).into());
    }
    Ok(())
}

/// Standalone `ParticleSystemComponent.SetTemplate(ParticleSystem NewTemplate)` in `ParityMode::Off`
/// (`NATIVE_PARTICLE_ACTIVATION.md` §2 + `NATIVE_PARTICLE_ACTIVATION_GAPS.md` §§2–7; UNVERIFIED).
/// Write-free preflight before applying any writes.
pub fn run_set_template(vm: &mut Vm, component: ObjRef, new_template: Option<ObjRef>) -> Result<(), VmError> {
    let fallback = super::fallback_enabled(vm);
    if let Err(e) = require_resident_particle(
        vm,
        component,
        "ParticleSystemComponent.SetTemplate: component not loaded (a load is a write)",
    ) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(());
        }
        return Err(e);
    }
    let mut new_template = new_template;
    if let Some(t) = new_template
        && let Err(e) = require_resident_particle(
            vm,
            t,
            "ParticleSystemComponent.SetTemplate: NewTemplate not loaded (a load is a write)",
        )
    {
        if fallback && matches!(e, VmError::NotYet(_)) {
            new_template = None;
        } else {
            return Err(e);
        }
    }
    let flags = engine_flags(vm)?;
    let writes = {
        let mut setup = Setup::new(vm, component, false, flags);
        match setup.set_template(new_template) {
            Ok(()) => setup.writes,
            Err(VmError::NotYet(_)) if fallback => return Ok(()),
            Err(e) => return Err(e),
        }
    };
    for (idx, (obj, field_name, val)) in writes.into_iter().enumerate() {
        let res = crate::equip::write(vm, obj, field_name, val, WHAT);
        if let Err(e) = res {
            return Err(if idx > 0 { super::after_writes(e) } else { e });
        }
    }
    Ok(())
}

/// Standalone `ParticleSystemComponent.ActivateSystem(optional bool bFlagAsJustAttached)` in `ParityMode::Off`
/// (`NATIVE_PARTICLE_ACTIVATION.md` §3 + `NATIVE_PARTICLE_ACTIVATION_GAPS.md` §8; UNVERIFIED).
/// Write-free preflight before applying any writes. Step 0 (template object) and step 1 (`!particles_allowed` or
/// `DetailMode > system_detail_mode`) run BEFORE reading or resolving `Template`.
pub fn run_activate_system(vm: &mut Vm, component: ObjRef, flag_as_just_attached: bool) -> Result<(), VmError> {
    const ACTIVATE_WHAT: &str = "ParticleSystemComponent.ActivateSystem";
    let fallback = super::fallback_enabled(vm);
    if let Err(e) = require_resident_particle(
        vm,
        component,
        "ParticleSystemComponent.ActivateSystem: component not loaded (a load is a write)",
    ) {
        if fallback && matches!(e, VmError::NotYet(_)) {
            return Ok(());
        }
        return Err(e);
    }
    let flags = engine_flags(vm)?;
    check(vm, component, &COMPONENT_FIELDS, ACTIVATE_WHAT)?;

    let writes = {
        let mut setup = Setup::new(vm, component, false, flags);
        // Step 0: a template object does nothing at all (no Template read or residency check).
        if setup.is_template_object()? {
            Vec::new()
        } else if !flags.particles_allowed || setup.byte(component, "DetailMode")? > flags.system_detail_mode {
            // Step 1: particles not allowed or DetailMode above system detail mode skips straight to step 15
            // (`LastRenderTime`), without reading or requiring a resident `Template`.
            setup.last_render_time()?;
            setup.writes
        } else {
            if let Err(e) = check_not_skipped(vm, component, "Template", ACTIVATE_WHAT, RECORD_ACTIVATION) {
                if fallback && matches!(e, VmError::NotYet(_)) {
                    return Ok(());
                }
                return Err(e);
            }
            let mut template = object_of(&required(vm, component, "Template", ACTIVATE_WHAT)?, ACTIVATE_WHAT)?;
            if let Some(t) = template {
                if let Err(e) = require_resident_particle(vm, t, T_NOT_LOADED) {
                    if fallback && matches!(e, VmError::NotYet(_)) {
                        template = None;
                    } else {
                        return Err(e);
                    }
                } else {
                    check(vm, t, &TEMPLATE_FIELDS, ACTIVATE_WHAT)?;
                }
            }
            match setup.activate_with(template, flag_as_just_attached) {
                Ok(()) => setup.writes,
                Err(VmError::NotYet(_)) if fallback => return Ok(()),
                Err(e) => return Err(e),
            }
        }
    };
    for (idx, (obj, field_name, val)) in writes.into_iter().enumerate() {
        let res = crate::equip::write(vm, obj, field_name, val, ACTIVATE_WHAT);
        if let Err(e) = res {
            return Err(if idx > 0 { super::after_writes(e) } else { e });
        }
    }
    Ok(())
}
