//! Synthetic unit tests for [`super`] (`MoviePlayer`, `MovieBridge`, `AsValue`/`AsScriptValue`,
//! write-free preflight, strict struct validation, and `ParityMode::Reference` invariance).

use std::rc::Rc;

use ow_attr::registry::AttributeSystem;
use ow_core::{DetMap, Missing, OrderedMap, ParityMode};
use ow_defs::store::DefStore;
use ow_object::heap::ObjectSpace;
use ow_object::layout::{PropKind, PropertyDecl};
use ow_object::value::Value;
use ow_vm::api::{NativePack, Vm};

use super::*;

#[derive(Debug, Clone, PartialEq)]
enum RecordedCall {
    Load(String, bool),
    Close(MovieHandle, bool),
    SetPaused(MovieHandle, bool),
    GetVariable(MovieHandle, String),
    SetVariable(MovieHandle, String, AsValue),
    Invoke(MovieHandle, String, Vec<AsValue>),
    Advance(MovieHandle, f32),
}

struct MockMovieState {
    paused: bool,
    elapsed: f32,
    vars: DetMap<String, AsValue>,
    pending_callbacks: Vec<MovieCallback>,
}

struct MockMoviePlayer {
    next_id: u64,
    movies: DetMap<MovieHandle, MockMovieState>,
    calls: Vec<RecordedCall>,
    fail_next_load: Option<String>,
    fail_next_close: Option<String>,
}

impl MockMoviePlayer {
    fn new() -> Self {
        Self {
            next_id: 1,
            movies: DetMap::new(),
            calls: Vec::new(),
            fail_next_load: None,
            fail_next_close: None,
        }
    }

    fn queue_callback(&mut self, handle: MovieHandle, cb: MovieCallback) {
        self.movies
            .get_mut(&handle)
            .expect("loaded handle")
            .pending_callbacks
            .push(cb);
    }
}

impl MoviePlayer for MockMoviePlayer {
    fn load(&mut self, descriptor: &MovieDescriptor) -> Result<MovieHandle, MovieError> {
        self.calls
            .push(RecordedCall::Load(descriptor.path.clone(), descriptor.start_paused));
        if let Some(msg) = self.fail_next_load.take() {
            return Err(MovieError::Backend(msg));
        }
        let handle = MovieHandle::new(self.next_id);
        self.next_id += 1;
        self.movies.insert(
            handle,
            MockMovieState {
                paused: descriptor.start_paused,
                elapsed: 0.0,
                vars: DetMap::new(),
                pending_callbacks: Vec::new(),
            },
        );
        Ok(handle)
    }

    fn close(&mut self, movie: MovieHandle, unload: bool) -> Result<(), MovieError> {
        self.calls.push(RecordedCall::Close(movie, unload));
        if let Some(msg) = self.fail_next_close.take() {
            return Err(MovieError::Backend(msg));
        }
        if !self.movies.contains_key(&movie) {
            return Err(MovieError::InvalidMovie(movie));
        }
        if unload {
            self.movies.remove(&movie);
        } else if let Some(state) = self.movies.get_mut(&movie) {
            state.paused = true;
        }
        Ok(())
    }

    fn set_paused(&mut self, movie: MovieHandle, paused: bool) -> Result<(), MovieError> {
        self.calls.push(RecordedCall::SetPaused(movie, paused));
        let Some(state) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        state.paused = paused;
        Ok(())
    }

    fn is_loaded(&self, movie: MovieHandle) -> bool {
        self.movies.contains_key(&movie)
    }

    fn get_variable(&mut self, movie: MovieHandle, path: &str) -> Result<AsValue, MovieError> {
        self.calls
            .push(RecordedCall::GetVariable(movie, path.to_string()));
        let Some(state) = self.movies.get(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        Ok(state.vars.get(path).cloned().unwrap_or(AsValue::Undefined))
    }

    fn set_variable(
        &mut self,
        movie: MovieHandle,
        path: &str,
        value: AsValue,
    ) -> Result<(), MovieError> {
        self.calls
            .push(RecordedCall::SetVariable(movie, path.to_string(), value.clone()));
        let Some(state) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        state.vars.insert(path.to_string(), value);
        Ok(())
    }

    fn invoke(
        &mut self,
        movie: MovieHandle,
        method: &str,
        args: &[AsValue],
    ) -> Result<AsValue, MovieError> {
        self.calls
            .push(RecordedCall::Invoke(movie, method.to_string(), args.to_vec()));
        let Some(state) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        match method {
            "SetPlayerXP" => {
                if let Some(first) = args.first() {
                    state.vars.insert("xpText".to_string(), first.clone());
                }
                Ok(AsValue::Bool(true))
            }
            "GetScore" => Ok(state
                .vars
                .get("score")
                .cloned()
                .unwrap_or(AsValue::Number(0.0))),
            "ReturnClip" => Ok(AsValue::Object(AsObjectHandle::new(77))),
            _ => Ok(AsValue::Undefined),
        }
    }

    fn advance(
        &mut self,
        movie: MovieHandle,
        delta_seconds: f32,
    ) -> Result<AdvanceReport, MovieError> {
        self.calls.push(RecordedCall::Advance(movie, delta_seconds));
        let Some(state) = self.movies.get_mut(&movie) else {
            return Err(MovieError::InvalidMovie(movie));
        };
        if !state.paused {
            state.elapsed += delta_seconds;
        }
        let callbacks = std::mem::take(&mut state.pending_callbacks);
        Ok(AdvanceReport::new(callbacks))
    }
}

fn synthetic_swf_descriptor(path: &str) -> MovieDescriptor {
    // Synthetic invented payload bytes (AGENTS.md rule 9).
    MovieDescriptor::new(path, b"SYNTH_SWF_PAYLOAD".to_vec())
}

fn register_as_value_struct(
    space: &mut ObjectSpace,
    type_kind: PropKind,
    type_dim: i32,
    n_kind: PropKind,
) -> StructId {
    let type_name = space.names.intern("Type");
    let b_name = space.names.intern("B");
    let n_name = space.names.intern("N");
    let s_name = space.names.intern("S");
    space
        .classes
        .define_struct(
            "GFxUI.GFxMoviePlayer.ASValue",
            None,
            vec![
                PropertyDecl::new(type_name, type_kind).with_array_dim(type_dim),
                PropertyDecl::new(b_name, PropKind::Bool),
                PropertyDecl::new(n_name, n_kind),
                PropertyDecl::new(s_name, PropKind::Str),
            ],
        )
        .unwrap()
}

#[test]
fn mock_player_drives_load_get_set_invoke_advance_and_close() {
    let mut bridge = MovieBridge::new(MockMoviePlayer::new(), ParityMode::Off);
    let desc = synthetic_swf_descriptor("SynthPkg.SynthHudMovie").with_start_paused(true);

    let handle = bridge.start(&desc).unwrap();
    assert_eq!(bridge.active_movie(), Some(handle));
    assert!(bridge.is_paused());

    // Calling start() on an already-loaded movie only updates pause state without reloading.
    let again = bridge
        .start(&synthetic_swf_descriptor("SynthPkg.IgnoredSecondMovie").with_start_paused(false))
        .unwrap();
    assert_eq!(again, handle);
    assert!(!bridge.is_paused());

    // Set and get variables (including missing-path Undefined rule).
    bridge
        .set_variable("hud.visible", AsValue::Bool(true))
        .unwrap();
    bridge
        .set_variable("score", AsValue::Number(125.5))
        .unwrap();
    assert_eq!(bridge.get_variable("hud.visible").unwrap(), AsValue::Bool(true));
    assert_eq!(bridge.get_variable("missing.path").unwrap(), AsValue::Undefined);

    // Invoke with arguments and check return conversion (object return becomes Undefined in ASValue).
    let res = bridge
        .invoke("SetPlayerXP", &[AsValue::String("XP 42".to_string())])
        .unwrap();
    assert_eq!(res, AsValue::Bool(true));
    assert_eq!(
        bridge.get_variable("xpText").unwrap(),
        AsValue::String("XP 42".to_string())
    );
    let clip_as_script = bridge.invoke_script("ReturnClip", &[]).unwrap();
    assert_eq!(clip_as_script, AsScriptValue::undefined());

    // Advance collects callbacks and sets post_widget_init_due when CLIK loads a widget.
    let obj_handle = AsObjectHandle::new(42);
    assert!(bridge.register_wrapper(obj_handle));
    assert!(bridge.is_wrapper_live(obj_handle));
    bridge.player_mut().queue_callback(
        handle,
        MovieCallback::ClikWidgetInitialized {
            widget_name: "missionList".to_string(),
            widget_path: "missions.list".to_string(),
            widget: Some(obj_handle),
        },
    );
    bridge.player_mut().queue_callback(
        handle,
        MovieCallback::ExternalInterface {
            method: "extAcceptConfirmed".to_string(),
            args: vec![AsValue::Number(1.0)],
        },
    );
    let report = bridge.advance(0.016).unwrap();
    assert!(report.post_widget_init_due);
    assert!(bridge.post_widget_init_pending());
    assert_eq!(report.callbacks.len(), 2);

    // Non-unloading close pauses the movie and preserves wrappers; unloading close makes wrappers inert.
    bridge.close(false).unwrap();
    assert!(bridge.is_paused());
    assert_eq!(bridge.active_movie(), Some(handle));
    assert!(bridge.is_wrapper_live(obj_handle));

    bridge.close(true).unwrap();
    assert_eq!(bridge.active_movie(), None);
    assert!(!bridge.is_wrapper_live(obj_handle));
    assert!(bridge.registered_wrappers().is_empty());
}

#[test]
fn missing_movie_gate_drops_writes_and_returns_zero_without_calling_player() {
    let mut bridge = MovieBridge::new(MockMoviePlayer::new(), ParityMode::Off);
    assert_eq!(bridge.active_movie(), None);

    bridge
        .set_variable("missions.pcCloseButton._visible", AsValue::Bool(false))
        .unwrap();
    assert_eq!(bridge.get_variable("missions.title").unwrap(), AsValue::Undefined);
    assert_eq!(
        bridge.get_variable_script("missions.title").unwrap(),
        AsScriptValue::undefined()
    );
    assert_eq!(bridge.invoke("SetQuestTitle", &[]).unwrap(), AsValue::Undefined);
    assert_eq!(
        bridge.invoke_script("SetQuestTitle", &[]).unwrap(),
        AsScriptValue::undefined()
    );
    assert_eq!(bridge.advance(0.016).unwrap(), AdvanceReport::default());
    bridge.set_paused(true).unwrap();
    bridge.close(true).unwrap();
    assert!(!bridge.register_wrapper(AsObjectHandle::new(1)));
    assert!(bridge.player().calls.is_empty());
}

#[test]
fn write_free_preflight_rejects_bad_inputs_before_any_state_or_player_mutation() {
    let mut bridge = MovieBridge::new(MockMoviePlayer::new(), ParityMode::Off);

    // Empty path and empty bytes refused before player.load is called.
    let err = bridge
        .start(&MovieDescriptor::new("   ", b"DATA".to_vec()))
        .unwrap_err();
    assert!(matches!(err, MovieError::InvalidArgument { .. }));
    let err = bridge
        .start(&MovieDescriptor::new("SynthPkg.Movie", Vec::new()))
        .unwrap_err();
    assert!(matches!(err, MovieError::InvalidArgument { .. }));
    assert!(bridge.player().calls.is_empty());
    assert_eq!(bridge.active_movie(), None);

    // Backend load failure leaves bridge completely clean.
    bridge.player_mut().fail_next_load = Some("corrupt header".to_string());
    let err = bridge
        .start(&synthetic_swf_descriptor("SynthPkg.BadMovie"))
        .unwrap_err();
    assert!(matches!(err, MovieError::Backend(_)));
    assert_eq!(bridge.active_movie(), None);
    assert!(!bridge.is_paused());

    // Now load a good movie and snapshot player call count before every invalid operation.
    let handle = bridge
        .start(&synthetic_swf_descriptor("SynthPkg.GoodMovie"))
        .unwrap();
    let wrapper = AsObjectHandle::new(9);
    assert!(bridge.register_wrapper(wrapper));
    let calls_before = bridge.player().calls.len();

    // Empty path / method rejected before touching player.
    assert!(matches!(
        bridge.get_variable(""),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.set_variable("  ", AsValue::Bool(true)),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.invoke("", &[]),
        Err(MovieError::InvalidArgument { .. })
    ));

    // Non-finite numbers (direct, inside Array, inside Record, and inside AsScriptValue) rejected write-free.
    assert!(matches!(
        bridge.set_variable("x", AsValue::Number(f64::NAN)),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.set_variable("x", AsValue::Array(vec![AsValue::Number(f64::INFINITY)])),
        Err(MovieError::InvalidArgument { .. })
    ));
    let mut rec = OrderedMap::new();
    rec.insert("r".to_string(), AsValue::Number(f64::NEG_INFINITY));
    assert!(matches!(
        bridge.invoke("SetColor", &[AsValue::Record(rec)]),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.set_variable_script("x", &AsScriptValue::number(f32::NAN)),
        Err(MovieError::InvalidArgument { .. })
    ));

    // Negative and non-finite advance deltas rejected write-free.
    assert!(matches!(
        bridge.advance(-0.001),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.advance(f32::NAN),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        bridge.advance(f32::INFINITY),
        Err(MovieError::InvalidArgument { .. })
    ));

    // None of the invalid calls reached the player or mutated bridge state.
    assert_eq!(bridge.player().calls.len(), calls_before);
    assert_eq!(bridge.active_movie(), Some(handle));
    assert!(bridge.is_wrapper_live(wrapper));

    // Backend failure on close(true) must not drop active handle or clear wrappers.
    bridge.player_mut().fail_next_close = Some("busy".to_string());
    assert!(matches!(bridge.close(true), Err(MovieError::Backend(_))));
    assert_eq!(bridge.active_movie(), Some(handle));
    assert!(bridge.is_wrapper_live(wrapper));
}

#[test]
fn strict_as_value_struct_validation_checks_array_dim_types_and_finiteness() {
    let mut space = ObjectSpace::new();
    let good_id = register_as_value_struct(&mut space, PropKind::Byte { enum_: None }, 1, PropKind::Float);
    let expected = AsScriptValue {
        kind: AsType::Number,
        b: false,
        n: 42.5,
        s: "lvl".to_string(),
    };
    let written = write_script_as_value(&space, good_id, &expected, "test").unwrap();
    let read_back = read_script_as_value(&space, &written, "test").unwrap();
    assert_eq!(read_back, expected);

    // Non-finite float rejected on write.
    assert!(matches!(
        write_script_as_value(&space, good_id, &AsScriptValue::number(f32::NAN), "test"),
        Err(MovieError::InvalidArgument { .. })
    ));

    // Out-of-range ASType byte rejected on read.
    let mut bad_enum = written.clone();
    if let Value::Struct(ref mut sv) = bad_enum {
        Rc::make_mut(sv).fields[0] = Value::Byte(99);
    }
    assert!(matches!(
        read_script_as_value(&space, &bad_enum, "test"),
        Err(MovieError::BadScriptStruct { .. })
    ));

    // array_dim != 1 rejected on both read and write.
    let mut bad_dim_space = ObjectSpace::new();
    let bad_dim_id =
        register_as_value_struct(&mut bad_dim_space, PropKind::Byte { enum_: None }, 2, PropKind::Float);
    assert!(matches!(
        write_script_as_value(&bad_dim_space, bad_dim_id, &expected, "test"),
        Err(MovieError::BadScriptStruct { .. })
    ));
    let bad_dim_val = bad_dim_space
        .classes
        .struct_layout(bad_dim_id)
        .unwrap()
        .zero()
        .clone();
    assert!(matches!(
        read_script_as_value(&bad_dim_space, &bad_dim_val, "test"),
        Err(MovieError::BadScriptStruct { .. })
    ));

    // Wrong property kind (Int instead of Float for N) rejected.
    let mut bad_kind_space = ObjectSpace::new();
    let bad_kind_id =
        register_as_value_struct(&mut bad_kind_space, PropKind::Byte { enum_: None }, 1, PropKind::Int);
    assert!(matches!(
        write_script_as_value(&bad_kind_space, bad_kind_id, &expected, "test"),
        Err(MovieError::BadScriptStruct { .. })
    ));
}

#[test]
fn number_conversions_and_default_trait_methods_follow_contract() {
    assert_eq!(AsValue::Number(12.9).to_as_int(), Some(12));
    assert_eq!(AsValue::Number(-12.9).to_as_int(), Some(-12));
    assert_eq!(AsValue::Number(258.7).to_as_byte(), Some(2));
    assert_eq!(AsValue::Number(3.5).to_as_float(), Some(3.5));
    assert_eq!(AsValue::Number(f64::NAN).to_as_int(), None);
    assert_eq!(AsValue::String("7".to_string()).to_as_int(), None);

    // Defaulted object-level methods report typed NotYet { NotPorted } (architecture rule R3).
    let mut mock = MockMoviePlayer::new();
    let h = MovieHandle::new(1);
    let obj = AsObjectHandle::new(1);
    for res in [
        mock.get_member(h, obj, "x").map(|_| ()),
        mock.set_member(h, obj, "x", AsValue::Null),
        mock.invoke_on(h, obj, "f", &[]).map(|_| ()),
        mock.create_object(h, "Object").map(|_| ()),
        mock.create_array(h).map(|_| ()),
        mock.object_kind(h, obj).map(|_| ()),
    ] {
        match res {
            Err(MovieError::NotYet(ny)) => {
                assert_eq!(ny.missing, Missing::NotPorted);
                assert_eq!(ny.record, GFX_BRIDGE_RECORD);
            }
            other => panic!("expected NotYet(NotPorted), got {other:?}"),
        }
    }
}

#[test]
fn parity_mode_reference_invariance_is_preserved() {
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        Pack.register(&mut vm).unwrap();
        let installed = install_movie_service(&mut vm, Box::new(MockMoviePlayer::new())).unwrap();

        match mode {
            ParityMode::Reference => {
                // Reference mode installs no MovieService and registers no GFx natives.
                assert!(installed.is_none());
                assert!(vm.service::<MovieService>().is_none());
                assert!(!vm.has_native("GFxMoviePlayer.GetVariable(string)"));
                assert!(!vm.has_native("GFxMoviePlayer.SetVariable(string,struct)"));
                assert!(!vm.has_native("GFxMoviePlayer.Invoke(string,array)"));
                assert!(!vm.has_native("GFxMoviePlayer.Advance(float)"));
            }
            ParityMode::Off => {
                let svc = installed.expect("Off mode installs MovieService");
                assert!(vm.service::<MovieService>().is_some());
                let handle = svc
                    .borrow_mut()
                    .bridge_mut()
                    .start(&synthetic_swf_descriptor("SynthPkg.OffHud"))
                    .unwrap();
                assert_eq!(svc.borrow().bridge().active_movie(), Some(handle));
                assert_eq!(svc.borrow().bridge().mode(), ParityMode::Off);
            }
        }
    }
}
