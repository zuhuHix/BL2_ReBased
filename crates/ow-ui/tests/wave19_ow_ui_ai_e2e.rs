//! Synthetic end-to-end tests for Wave 19 `ow-ui` & `ow-ai` hardening and `ParityMode::Off`
//! wrapper/factory bridge helpers (zero real game data, zero panics).
//! AI-assisted (Antigravity / Gemini Helium).

use std::rc::Rc;

use ow_ai::awareness::iterators::{
    calc_can_fire, calc_distances, calc_exposure, calc_threat, prioritize,
};
use ow_ai::awareness::movement::yaw_of;
use ow_ai::awareness::targets::{find_targets, valid_current_target};
use ow_ai::awareness::tick::tick;
use ow_ai::awareness::{
    ActorFacts, ActorKind, Component, Opinion, Senses, Settings, dot_unit,
};
use ow_attr::registry::AttributeSystem;
use ow_core::units::Rotator;
use ow_core::{DetMap, OrderedMap, ParityMode};
use ow_defs::store::DefStore;
use ow_object::heap::{ObjectSpace, Origin};
use ow_object::ids::ObjRef;
use ow_ui::movie::{
    AdvanceReport, AsObjectHandle, AsObjectKind, AsScriptValue, AsValue, MovieBridge,
    MovieDescriptor, MovieError, MovieHandle, MoviePlayer, MovieService, Pack,
    install_movie_service,
};
use ow_vm::api::{NativePack, Vm};
use ow_vm::error::VmError;

struct SynthObject {
    kind: AsObjectKind,
    members: DetMap<String, AsValue>,
}

struct SynthMovie {
    paused: bool,
    vars: DetMap<String, AsValue>,
    objects: DetMap<AsObjectHandle, SynthObject>,
}

struct SynthMoviePlayer {
    next_movie: u64,
    next_obj: u64,
    movies: DetMap<MovieHandle, SynthMovie>,
    calls: usize,
}

impl SynthMoviePlayer {
    fn new() -> Self {
        Self {
            next_movie: 1,
            next_obj: 100,
            movies: DetMap::new(),
            calls: 0,
        }
    }
}

impl MoviePlayer for SynthMoviePlayer {
    fn load(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        self.calls += 1;
        let h = MovieHandle::new(self.next_movie);
        self.next_movie += 1;
        self.movies.insert(
            h,
            SynthMovie {
                paused: descriptor.start_paused,
                vars: DetMap::new(),
                objects: DetMap::new(),
            },
        );
        Ok(h)
    }

    fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError> {
        self.calls += 1;
        if unload {
            self.movies.remove(&movie);
        } else if let Some(m) = self.movies.get_mut(&movie) {
            m.paused = true;
        }
        Ok(())
    }

    fn set_paused(&mut self, movie: MovieHandle, paused: bool) -> Result<(), MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        m.paused = paused;
        Ok(())
    }

    fn is_loaded(&self, movie: MovieHandle) -> bool {
        self.movies.contains_key(&movie)
    }

    fn get_variable(&mut self, movie: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        Ok(m.vars.get(path).cloned().unwrap_or(AsValue::Undefined))
    }

    fn set_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        m.vars.insert(path.to_string(), value);
        Ok(())
    }

    fn invoke(
        &mut self,
        movie: MovieHandle,
        _method: &str,
        _args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.calls += 1;
        if !self.movies.contains_key(&movie) {
            return Err(MovieError::InvalidMovie(movie));
        }
        Ok(AsValue::Undefined)
    }

    fn advance(
        &mut self,
        movie: MovieHandle,
        _delta_seconds: f32,
    ) -> Result<AdvanceReport, MovieError> {
        self.calls += 1;
        if !self.movies.contains_key(&movie) {
            return Err(MovieError::InvalidMovie(movie));
        }
        Ok(AdvanceReport::default())
    }

    fn get_member(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        member: &str,
    ) -> Result<AsValue, MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        Ok(m.objects
            .get(&object)
            .and_then(|o| o.members.get(member))
            .cloned()
            .unwrap_or(AsValue::Undefined))
    }

    fn set_member(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        member: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        if let Some(o) = m.objects.get_mut(&object) {
            o.members.insert(member.to_string(), value);
        }
        Ok(())
    }

    fn invoke_on(
        &mut self,
        movie: MovieHandle,
        object: AsObjectHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        if method == "setLabel"
            && let Some(o) = m.objects.get_mut(&object)
            && let Some(first) = args.first()
        {
            o.members.insert("label".to_string(), first.clone());
            return Ok(AsValue::Bool(true));
        }
        Ok(AsValue::Undefined)
    }

    fn create_object(
        &mut self,
        movie: MovieHandle,
        as_class: &str,
    ) -> Result<Option<AsObjectHandle>, MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let handle = AsObjectHandle::new(self.next_obj);
        self.next_obj += 1;
        let kind = if as_class.eq_ignore_ascii_case("TextField") {
            AsObjectKind::DisplayObject
        } else {
            AsObjectKind::Object
        };
        m.objects.insert(
            handle,
            SynthObject {
                kind,
                members: DetMap::new(),
            },
        );
        Ok(Some(handle))
    }

    fn create_array(&mut self, movie: MovieHandle) -> Result<Option<AsObjectHandle>, MovieError> {
        self.calls += 1;
        let Some(m) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        let handle = AsObjectHandle::new(self.next_obj);
        self.next_obj += 1;
        m.objects.insert(
            handle,
            SynthObject {
                kind: AsObjectKind::Array,
                members: DetMap::new(),
            },
        );
        Ok(Some(handle))
    }

    fn object_kind(
        &self,
        movie: MovieHandle,
        object: AsObjectHandle,
    ) -> Result<Option<AsObjectKind>, MovieError> {
        let Some(m) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        Ok(m.objects.get(&object).map(|o| o.kind))
    }
}

struct SynthSenses {
    facts: DetMap<ObjRef, ActorFacts>,
    order: Vec<ObjRef>,
}

impl Senses for SynthSenses {
    fn facts(&mut self, actor: ObjRef) -> Result<ActorFacts, VmError> {
        self.facts.get(&actor).copied().ok_or_else(|| VmError::Script {
            function: "synth senses".to_string(),
            message: "unknown actor".to_string(),
        })
    }

    fn opinion(&mut self, pawn: ObjRef, other: ObjRef) -> Result<Opinion, VmError> {
        if pawn == other {
            Ok(Opinion::Friendly)
        } else {
            Ok(Opinion::Enemy)
        }
    }

    fn exposure(&mut self, _viewer: ObjRef, _target: ObjRef) -> Result<f32, VmError> {
        Ok(1.0)
    }

    fn targetables(&mut self) -> Result<Vec<ObjRef>, VmError> {
        Ok(self.order.clone())
    }

    fn targeted_by(&mut self, _actor: ObjRef) -> Result<i32, VmError> {
        Ok(0)
    }

    fn tested_actor(&mut self, actor: ObjRef) -> Result<ObjRef, VmError> {
        Ok(actor)
    }

    fn is_registered(&mut self, actor: ObjRef) -> Result<bool, VmError> {
        Ok(self.order.contains(&actor))
    }
}

#[test]
fn ow_ui_float_narrowing_blocks_non_finite_and_f32_overflow() {
    assert_eq!(AsValue::Number(1e300).to_as_float(), None);
    assert_eq!(AsValue::Number(-1e300).to_as_float(), None);
    assert_eq!(AsValue::Number(f64::NAN).to_as_float(), None);
    assert_eq!(AsValue::Number(f64::INFINITY).to_as_float(), None);
    assert_eq!(AsValue::Number(12.25).to_as_float(), Some(12.25));

    assert_eq!(AsValue::Number(1e300).to_script_value(), AsScriptValue::undefined());
    assert_eq!(AsValue::Number(f64::NAN).to_script_value(), AsScriptValue::undefined());
    assert_eq!(AsValue::Number(f64::NEG_INFINITY).to_script_value(), AsScriptValue::undefined());
    assert_eq!(AsValue::Number(7.5).to_script_value(), AsScriptValue::number(7.5));
}

#[test]
fn ow_ui_bridge_wrapper_and_factory_methods_enforce_preflight_and_lifecycle() {
    let mut bridge = MovieBridge::new(SynthMoviePlayer::new(), ParityMode::Off);
    let dead = AsObjectHandle::new(999);

    // No movie loaded: factory and wrapper calls are safe no-ops / Undefined / None.
    assert_eq!(bridge.create_object("TextField").unwrap(), None);
    assert_eq!(bridge.create_array().unwrap(), None);
    assert_eq!(bridge.get_member(dead, "label").unwrap(), AsValue::Undefined);
    assert_eq!(bridge.object_kind(dead).unwrap(), None);
    bridge.set_member(dead, "label", AsValue::String("ignored".to_string())).unwrap();
    assert_eq!(bridge.invoke_on(dead, "setLabel", &[]).unwrap(), AsValue::Undefined);
    assert_eq!(bridge.player().calls, 0);

    // Load a movie and create an object and array; both are auto-registered.
    let desc = MovieDescriptor::new("SynthPkg.Wave19Hud", b"SYNTH_GFX".to_vec());
    bridge.start(&desc).unwrap();
    let tf = bridge.create_object("TextField").unwrap().unwrap();
    let arr = bridge.create_array().unwrap().unwrap();
    assert!(bridge.is_wrapper_live(tf));
    assert!(bridge.is_wrapper_live(arr));
    assert_eq!(bridge.object_kind(tf).unwrap(), Some(AsObjectKind::DisplayObject));
    assert_eq!(bridge.object_kind(arr).unwrap(), Some(AsObjectKind::Array));

    // Unregistered wrapper is inert and never hits the player.
    let calls_before = bridge.player().calls;
    assert_eq!(bridge.get_member(dead, "label").unwrap(), AsValue::Undefined);
    assert_eq!(bridge.object_kind(dead).unwrap(), None);
    bridge.set_member(dead, "x", AsValue::Number(1.0)).unwrap();
    assert_eq!(bridge.invoke_on(dead, "setLabel", &[]).unwrap(), AsValue::Undefined);
    assert_eq!(bridge.player().calls, calls_before);

    // Write-free preflight rejects empty names and non-finite numbers before hitting the player.
    assert!(matches!(
        bridge.create_object("   "),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.get_member(tf, ""),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.set_member(tf, "alpha", AsValue::Number(f64::NAN)),
        Err(MovieError::InvalidArgument { .. })
    ));
    let mut nested = OrderedMap::new();
    nested.insert("v".to_string(), AsValue::Number(f64::INFINITY));
    assert!(matches!(
        bridge.invoke_on(tf, "setLabel", &[AsValue::Record(nested)]),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.set_member_script(tf, "alpha", &AsScriptValue::number(f32::NAN)),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert_eq!(bridge.player().calls, calls_before);

    // Live member get/set and invoke_on round-trip cleanly.
    bridge.set_member_script(tf, "alpha", &AsScriptValue::number(0.75)).unwrap();
    assert_eq!(bridge.get_member_script(tf, "alpha").unwrap(), AsScriptValue::number(0.75));
    let ok = bridge
        .invoke_on_script(tf, "setLabel", &[AsScriptValue::string("READY")])
        .unwrap();
    assert_eq!(ok, AsScriptValue::boolean(true));
    assert_eq!(
        bridge.get_member(tf, "label").unwrap(),
        AsValue::String("READY".to_string())
    );

    // Non-unloading close keeps wrappers live; unloading close makes them inert.
    bridge.close(false).unwrap();
    assert!(bridge.is_wrapper_live(tf));
    bridge.close(true).unwrap();
    assert!(!bridge.is_wrapper_live(tf));
    assert!(!bridge.is_wrapper_live(arr));
    assert_eq!(bridge.get_member(tf, "label").unwrap(), AsValue::Undefined);
    assert_eq!(bridge.object_kind(tf).unwrap(), None);
}

#[test]
fn ow_ui_reference_mode_remains_strictly_untouched() {
    let mut vm = Vm::new(
        ObjectSpace::new(),
        DefStore::new_empty(),
        Rc::new(AttributeSystem::new_empty()),
        ParityMode::Reference,
    );
    Pack.register(&mut vm).unwrap();
    let installed = install_movie_service(&mut vm, Box::new(SynthMoviePlayer::new())).unwrap();
    assert!(installed.is_none());
    assert!(vm.service::<MovieService>().is_none());
}

#[test]
fn ow_ai_math_and_oob_guards_never_panic_or_produce_nan() {
    // dot_unit guards zero, non-finite, and huge magnitudes.
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [0.0, 0.0, 0.0]), 0.0);
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [f32::NAN, 0.0, 0.0]), 0.0);
    assert_eq!(dot_unit([1.0, 0.0, 0.0], [f32::INFINITY, 0.0, 0.0]), 0.0);
    let huge_dot = dot_unit([1.0, 0.0, 0.0], [1e30, 0.0, 0.0]);
    assert!((huge_dot - 1.0).abs() < 1e-5);

    // yaw_of handles non-finite inputs safely.
    assert_eq!(yaw_of(f32::NAN, 1.0), 0);
    assert_eq!(yaw_of(1.0, f32::INFINITY), 0);
    assert_eq!(yaw_of(f32::NEG_INFINITY, 0.0), 0);
    assert_eq!(yaw_of(1.0, 0.0), 0);

    // find_targets refuses NaN / negative search_radius without accepting targets.
    let mut space = ObjectSpace::new();
    let cls = space.classes.define("Synth.Actor", None, vec![]).unwrap();
    let ai = space.alloc(cls, "SynthAI", None, Origin::Runtime).unwrap();
    let target = space.alloc(cls, "SynthTarget", None, Origin::Runtime).unwrap();
    let mut senses = SynthSenses {
        facts: DetMap::new(),
        order: vec![ai, target],
    };
    senses.facts.insert(
        ai,
        ActorFacts::new(
            [0.0, 0.0, 0.0],
            Rotator::new(0, 0, 0),
            ActorKind::Pawn {
                controlled: true,
                driving: false,
                weapon_seat: false,
            },
        ),
    );
    senses.facts.insert(
        target,
        ActorFacts::new(
            [100.0, 0.0, 0.0],
            Rotator::new(0, 32768, 0),
            ActorKind::Pawn {
                controlled: true,
                driving: false,
                weapon_seat: false,
            },
        ),
    );

    for bad_radius in [f32::NAN, f32::NEG_INFINITY, -10.0] {
        let mut settings = Settings::live_bullymong(60.0);
        settings.search_radius = bad_radius;
        let mut c = Component::new(ai, settings);
        assert!(find_targets(&mut c, &mut senses, 1.0).unwrap().is_empty());
    }

    // OOB record indices return Script errors instead of panicking.
    let mut c = Component::new(ai, Settings::live_bullymong(60.0));
    assert!(matches!(valid_current_target(&c, &mut senses, 0), Err(VmError::Script { .. })));
    assert!(matches!(calc_distances(&mut c, &mut senses, 0), Err(VmError::Script { .. })));
    assert!(matches!(calc_exposure(&mut c, &mut senses, 1.0, 0), Err(VmError::Script { .. })));
    assert!(matches!(calc_threat(&mut c, &mut senses, 1.0, 0), Err(VmError::Script { .. })));
    assert!(matches!(prioritize(&mut c, &mut senses, 0), Err(VmError::Script { .. })));
    calc_can_fire(&mut c, 99);
}

#[test]
fn ow_ai_awareness_tick_drives_ow_ui_hud_marker_in_off_mode() {
    let mut space = ObjectSpace::new();
    let cls = space.classes.define("Synth.Actor", None, vec![]).unwrap();
    let ai = space.alloc(cls, "SynthAI", None, Origin::Runtime).unwrap();
    let player = space.alloc(cls, "SynthPlayer", None, Origin::Runtime).unwrap();
    let mut senses = SynthSenses {
        facts: DetMap::new(),
        order: vec![ai, player],
    };
    senses.facts.insert(
        ai,
        ActorFacts::new(
            [0.0, 0.0, 0.0],
            Rotator::new(0, 0, 0),
            ActorKind::Pawn {
                controlled: true,
                driving: false,
                weapon_seat: false,
            },
        ),
    );
    senses.facts.insert(
        player,
        ActorFacts::new(
            [200.0, 0.0, 0.0],
            Rotator::new(0, 32768, 0),
            ActorKind::Pawn {
                controlled: true,
                driving: false,
                weapon_seat: false,
            },
        ),
    );

    let mut comp = Component::new(ai, Settings::live_bullymong(60.0));
    let report = tick(&mut comp, &mut senses, 0.5).unwrap();
    assert!(report.target_update);
    assert_eq!(report.added, vec![player]);

    // Mirror target discovery count into an ow-ui HUD widget object in ParityMode::Off.
    let mut bridge = MovieBridge::new(SynthMoviePlayer::new(), ParityMode::Off);
    bridge
        .start(&MovieDescriptor::new("SynthPkg.ThreatHud", b"SYNTH_HUD".to_vec()))
        .unwrap();
    let badge = bridge.create_object("TextField").unwrap().unwrap();
    bridge
        .set_member(badge, "targetCount", AsValue::Number(comp.records.len() as f64))
        .unwrap();
    assert_eq!(
        bridge.get_member(badge, "targetCount").unwrap(),
        AsValue::Number(1.0)
    );
}
