//! Synthetic unit tests for [`super`] (`RuffleMoviePlayer`, `normalize_swf_bytes`, AVM1 bridge
//! variables/invoke/callbacks, `CFX`/`GFX` normalization, malformed-header refusal, concurrent movies,
//! and `ow_ui::movie::MovieBridge` / `ParityMode::Reference` integration).
//!
//! All SWF byte fixtures below are tiny synthetic binaries assembled in memory from Adobe's public SWF
//! specification (AGENTS.md rule 9; zero game bytes).

use std::rc::Rc;

use ow_attr::registry::AttributeSystem;
use ow_core::{Missing, OrderedMap, ParityMode};
use ow_defs::store::DefStore;
use ow_object::heap::ObjectSpace;
use ow_ui::movie::{
    AsObjectHandle, AsScriptValue, AsValue, GFX_BRIDGE_RECORD, MovieBridge, MovieCallback,
    MovieDescriptor, MovieError, MoviePlayer, MovieService, Pack, install_movie_service,
};
use ow_vm::api::{NativePack, Vm};
use ruffle_core::swf::{
    self, Compression, FileAttributes, Fixed8, Header, Rectangle, Tag, Twips,
};

use super::*;

const OP_ADD2: u8 = 0x47;
const OP_GET_URL: u8 = 0x83;
const OP_SET_VAR: u8 = 0x1D;

/// Builds a valid minimal synthetic SWF in memory (uncompressed `FWS` or zlib-compressed `CWS`).
fn build_synthetic_swf(
    compression: Compression,
    version: u8,
    frame_rate: f32,
    do_action: Option<&[u8]>,
) -> Vec<u8> {
    let header = Header {
        compression,
        version,
        stage_size: Rectangle {
            x_min: Twips::ZERO,
            x_max: Twips::from_pixels(320.0),
            y_min: Twips::ZERO,
            y_max: Twips::from_pixels(240.0),
        },
        frame_rate: Fixed8::from_f32(frame_rate),
        num_frames: 1,
    };
    let mut tags: Vec<Tag<'_>> = vec![Tag::FileAttributes(FileAttributes::empty())];
    if let Some(actions) = do_action {
        tags.push(Tag::DoAction(actions));
    }
    tags.push(Tag::ShowFrame);

    let mut out = Vec::new();
    swf::write_swf(&header, &tags, &mut out).expect("synthetic SWF serialization must succeed");
    out
}

/// Builds a synthetic AVM1 script defining methods on `_root`:
/// - `addNumbers(a, b)` -> `a + b`
/// - `notifyHost(tag)` -> calls `ExternalInterface.call("extNotify", tag, 7)` and returns `"sent:" + tag`
/// - `emitFs()` -> calls `getURL("fscommand:menu_ready", "hud")` and returns `true`
/// - `initWidget()` -> calls `_global.CLIK_loadCallback("missionList", "missions.list")` and
///   `_global.gfxProcessSound("MenuOpen")`
/// - sets initial variable `bootMarker = "ready"`
fn build_synthetic_methods_script() -> Vec<u8> {
    // addNumbers(a, b) { return a + b; }
    let add_body = {
        let mut f = Avm1Asm::new();
        f.push_str("a");
        f.op(OP_GET_VAR);
        f.push_str("b");
        f.op(OP_GET_VAR);
        f.op(OP_ADD2);
        f.op(OP_RETURN);
        f.finish()
    };

    // notifyHost(tag) {
    //   flash.external.ExternalInterface.call("extNotify", tag, 7);
    //   return "sent:" + tag;
    // }
    let notify_body = {
        let mut f = Avm1Asm::new();
        f.push_i32(7);
        f.push_str("tag");
        f.op(OP_GET_VAR);
        f.push_str("extNotify");
        f.push_i32(3);
        f.push_external_interface();
        f.push_str("call");
        f.op(OP_CALL_METHOD);
        f.op(OP_POP);
        f.push_str("sent:");
        f.push_str("tag");
        f.op(OP_GET_VAR);
        f.op(OP_ADD2);
        f.op(OP_RETURN);
        f.finish()
    };

    // emitFs() { getURL("fscommand:menu_ready", "hud"); return true; }
    let fs_body = {
        let mut f = Avm1Asm::new();
        let mut payload = Vec::new();
        payload.extend_from_slice(b"fscommand:menu_ready\0");
        payload.extend_from_slice(b"hud\0");
        f.op_payload(OP_GET_URL, &payload);
        f.push_bool(true);
        f.op(OP_RETURN);
        f.finish()
    };

    // initWidget() {
    //   _global.CLIK_loadCallback("missionList", "missions.list");
    //   _global.gfxProcessSound("MenuOpen");
    // }
    let widget_body = {
        let mut f = Avm1Asm::new();
        f.push_str("missions.list");
        f.push_str("missionList");
        f.push_i32(2);
        f.push_str("_global");
        f.op(OP_GET_VAR);
        f.push_str("CLIK_loadCallback");
        f.op(OP_CALL_METHOD);
        f.op(OP_POP);

        f.push_str("MenuOpen");
        f.push_i32(1);
        f.push_str("_global");
        f.op(OP_GET_VAR);
        f.push_str("gfxProcessSound");
        f.op(OP_CALL_METHOD);
        f.op(OP_POP);
        f.finish()
    };

    let mut a = Avm1Asm::new();

    // bootMarker = "ready"
    a.push_str("bootMarker");
    a.push_str("ready");
    a.op(OP_SET_VAR);

    // _root.addNumbers = function(a, b) { ... }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("addNumbers");
    a.define_anon_fn(&["a", "b"], &add_body);
    a.op(OP_SET_MEMBER);

    // _root.notifyHost = function(tag) { ... }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("notifyHost");
    a.define_anon_fn(&["tag"], &notify_body);
    a.op(OP_SET_MEMBER);

    // _root.emitFs = function() { ... }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("emitFs");
    a.define_anon_fn(&[], &fs_body);
    a.op(OP_SET_MEMBER);

    // _root.initWidget = function() { ... }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("initWidget");
    a.define_anon_fn(&[], &widget_body);
    a.op(OP_SET_MEMBER);

    // _root.math = { factor: 2, scale: function(x) { return this.factor * x; } }
    let scale_body = {
        let mut f = Avm1Asm::new();
        f.push_str("this");
        f.op(OP_GET_VAR);
        f.push_str("factor");
        f.op(OP_GET_MEMBER);
        f.push_str("x");
        f.op(OP_GET_VAR);
        f.op(0x0C); // OP_MULTIPLY
        f.op(OP_RETURN);
        f.finish()
    };
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("math");
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("math");
    a.op(OP_GET_MEMBER);
    a.push_str("factor");
    a.push_i32(2);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("math");
    a.op(OP_GET_MEMBER);
    a.push_str("scale");
    a.define_anon_fn(&["x"], &scale_body);
    a.op(OP_SET_MEMBER);

    a.op(OP_END);
    a.finish()
}

#[test]
fn minimal_swf_load_advance_pause_and_close_lifecycle() {
    let mut player = RuffleMoviePlayer::new_headless();
    assert!(!player.is_wgpu());
    assert_eq!(player.movie_count(), 0);

    let swf = build_synthetic_swf(Compression::None, 9, 24.0, None);
    let desc = MovieDescriptor::new("SynthPkg.MinimalHud", swf);
    let handle = player.load(&desc).unwrap();

    assert!(player.is_loaded(handle));
    assert_eq!(player.movie_count(), 1);
    assert_eq!(player.active_handles(), vec![handle]);
    assert_eq!(player.movie_path(handle), Some("SynthPkg.MinimalHud"));
    assert_eq!(player.is_paused(handle), Some(false));
    assert_eq!(player.frames_stepped(handle), Some(1));

    // Deterministic advance: two 1/24 s ticks step two frames; zero delta steps none.
    let report = player.advance(handle, 1.0 / 24.0).unwrap();
    assert!(report.callbacks.is_empty());
    assert!(!report.post_widget_init_due);
    assert_eq!(player.frames_stepped(handle), Some(2));
    player.advance(handle, 0.0).unwrap();
    assert_eq!(player.frames_stepped(handle), Some(2));

    // Pausing freezes timeline stepping.
    player.set_paused(handle, true).unwrap();
    assert_eq!(player.is_paused(handle), Some(true));
    player.advance(handle, 0.25).unwrap();
    assert_eq!(player.frames_stepped(handle), Some(2));

    // Headless render_to_texture reports a clean Backend error without unloading the movie.
    assert!(matches!(
        player.render_to_texture(handle),
        Err(MovieError::Backend(_))
    ));
    assert!(player.is_loaded(handle));

    // Non-unloading close pauses and keeps the handle loaded.
    player.set_paused(handle, false).unwrap();
    player.close(handle, false).unwrap();
    assert!(player.is_loaded(handle));
    assert_eq!(player.is_paused(handle), Some(true));

    // Unloading close drops the movie; subsequent operations report InvalidMovie.
    player.close(handle, true).unwrap();
    assert!(!player.is_loaded(handle));
    assert_eq!(player.movie_count(), 0);
    assert_eq!(
        player.get_variable(handle, "x"),
        Err(MovieError::InvalidMovie(handle))
    );
    assert_eq!(
        player.render_to_texture(handle).unwrap_err(),
        MovieError::InvalidMovie(handle)
    );
}

#[test]
fn set_variable_and_get_variable_round_trip_and_strict_preflight() {
    let mut player = RuffleMoviePlayer::new_headless();
    let swf = build_synthetic_swf(Compression::None, 8, 24.0, None);
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.VarsMovie", swf))
        .unwrap();

    // Missing paths return Undefined without error (NATIVE_GFX_BRIDGE.md).
    assert_eq!(
        player.get_variable(handle, "missingVar").unwrap(),
        AsValue::Undefined
    );
    assert_eq!(
        player.get_variable(handle, "deep.missing.path").unwrap(),
        AsValue::Undefined
    );

    // Primitives (including empty string on an SWF v8 movie normalized to v9).
    player
        .set_variable(handle, "flagTrue", AsValue::Bool(true))
        .unwrap();
    player
        .set_variable(handle, "flagFalse", AsValue::Bool(false))
        .unwrap();
    player
        .set_variable(handle, "score", AsValue::Number(125.5))
        .unwrap();
    player
        .set_variable(handle, "label", AsValue::String("Maya".to_string()))
        .unwrap();
    player
        .set_variable(handle, "emptyStr", AsValue::String(String::new()))
        .unwrap();
    player
        .set_variable(handle, "nothing", AsValue::Null)
        .unwrap();

    assert_eq!(
        player.get_variable(handle, "flagTrue").unwrap(),
        AsValue::Bool(true)
    );
    assert_eq!(
        player.get_variable(handle, "flagFalse").unwrap(),
        AsValue::Bool(false)
    );
    assert_eq!(
        player.get_variable(handle, "score").unwrap(),
        AsValue::Number(125.5)
    );
    assert_eq!(
        player.get_variable(handle, "label").unwrap(),
        AsValue::String("Maya".to_string())
    );
    assert_eq!(
        player.get_variable(handle, "emptyStr").unwrap(),
        AsValue::String(String::new())
    );
    assert_eq!(
        player.get_variable(handle, "nothing").unwrap(),
        AsValue::Null
    );

    // Nested dotted path creation and readback.
    player
        .set_variable(handle, "missions.pcCloseButton._visible", AsValue::Bool(false))
        .unwrap();
    assert_eq!(
        player
            .get_variable(handle, "missions.pcCloseButton._visible")
            .unwrap(),
        AsValue::Bool(false)
    );

    // Compound Array and Record round-trip.
    let mut rec = OrderedMap::new();
    rec.insert("hp".to_string(), AsValue::Number(100.0));
    rec.insert("name".to_string(), AsValue::String("Siren".to_string()));
    player
        .set_variable(handle, "status", AsValue::Record(rec.clone()))
        .unwrap();
    assert_eq!(
        player.get_variable(handle, "status").unwrap(),
        AsValue::Record(rec)
    );

    let arr = AsValue::Array(vec![
        AsValue::Number(1.0),
        AsValue::String("two".to_string()),
        AsValue::Bool(true),
    ]);
    player
        .set_variable(handle, "items", arr.clone())
        .unwrap();
    assert_eq!(player.get_variable(handle, "items").unwrap(), arr);

    // Write-free preflight refuses empty/malformed dotted paths, non-finite floats, and negative dt.
    for bad_path in ["", "   ", ".leading", "trailing.", "a..b"] {
        assert!(matches!(
            player.get_variable(handle, bad_path),
            Err(MovieError::InvalidArgument { .. })
        ));
        assert!(matches!(
            player.set_variable(handle, bad_path, AsValue::Bool(true)),
            Err(MovieError::InvalidArgument { .. })
        ));
    }
    assert!(matches!(
        player.set_variable(handle, "score", AsValue::Number(f64::NAN)),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        player.set_variable(
            handle,
            "score",
            AsValue::Array(vec![AsValue::Number(f64::INFINITY)])
        ),
        Err(MovieError::InvalidArgument { .. })
    ));
    // Existing variable stays untouched after failed preflight.
    assert_eq!(
        player.get_variable(handle, "score").unwrap(),
        AsValue::Number(125.5)
    );

    // Object handle marshalling returns typed NotYet(NotPorted) rather than dropping silently.
    match player.set_variable(handle, "clip", AsValue::Object(AsObjectHandle::new(7))) {
        Err(MovieError::NotYet(ny)) => {
            assert_eq!(ny.missing, Missing::NotPorted);
            assert_eq!(ny.record, GFX_BRIDGE_RECORD);
        }
        other => panic!("expected NotYet(NotPorted), got {other:?}"),
    }

    assert!(matches!(
        player.advance(handle, -0.01),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        player.advance(handle, f32::NAN),
        Err(MovieError::InvalidArgument { .. })
    ));
}

#[test]
fn invoke_actionscript_methods_and_capture_external_interface_fscommand_and_clik() {
    let mut player = RuffleMoviePlayer::new_headless();
    let actions = build_synthetic_methods_script();
    let swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&actions));
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.MethodsMovie", swf))
        .unwrap();

    // Frame-1 DoAction ran on load.
    assert_eq!(
        player.get_variable(handle, "bootMarker").unwrap(),
        AsValue::String("ready".to_string())
    );

    // Invoke ActionScript methods with arguments and check return values.
    let sum = player
        .invoke(
            handle,
            "addNumbers",
            &[AsValue::Number(19.0), AsValue::Number(23.0)],
        )
        .unwrap();
    assert_eq!(sum, AsValue::Number(42.0));

    let msg = player
        .invoke(handle, "notifyHost", &[AsValue::String("fire".to_string())])
        .unwrap();
    assert_eq!(msg, AsValue::String("sent:fire".to_string()));

    let fs_ok = player.invoke(handle, "emitFs", &[]).unwrap();
    assert_eq!(fs_ok, AsValue::Bool(true));

    let widget_res = player.invoke(handle, "initWidget", &[]).unwrap();
    assert_eq!(widget_res, AsValue::Undefined);

    // Nested dotted-path method call preserves `this` binding (`this.factor * x`).
    let scaled = player
        .invoke(handle, "math.scale", &[AsValue::Number(21.0)])
        .unwrap();
    assert_eq!(scaled, AsValue::Number(42.0));

    // Missing method returns Undefined without error.
    assert_eq!(
        player.invoke(handle, "noSuchFunction", &[]).unwrap(),
        AsValue::Undefined
    );

    // Advance drains all captured callbacks in order and flags post_widget_init_due.
    let report = player.advance(handle, 0.0).unwrap();
    assert!(report.post_widget_init_due);
    assert_eq!(
        report.callbacks,
        vec![
            MovieCallback::ExternalInterface {
                method: "extNotify".to_string(),
                args: vec![AsValue::String("fire".to_string()), AsValue::Number(7.0)],
            },
            MovieCallback::FsCommand {
                command: "menu_ready".to_string(),
                arg: "hud".to_string(),
            },
            MovieCallback::ClikWidgetInitialized {
                widget_name: "missionList".to_string(),
                widget_path: "missions.list".to_string(),
                widget: None,
            },
            MovieCallback::ProcessSound {
                event_name: "MenuOpen".to_string(),
            },
        ]
    );

    // Draining a second time yields an empty report.
    let next = player.advance(handle, 0.0).unwrap();
    assert!(!next.post_widget_init_due);
    assert!(next.callbacks.is_empty());
}

#[test]
fn cfx_and_gfx_header_normalization_and_malformed_payload_refusal() {
    let fws = build_synthetic_swf(Compression::None, 9, 30.0, None);
    let cws = build_synthetic_swf(Compression::Zlib, 9, 30.0, None);

    let mut gfx = fws.clone();
    gfx[0..3].copy_from_slice(b"GFX");
    let mut cfx = cws.clone();
    cfx[0..3].copy_from_slice(b"CFX");

    assert_eq!(
        normalize_swf_bytes(&fws).unwrap().container,
        SwfContainerKind::Fws
    );
    assert_eq!(
        normalize_swf_bytes(&cws).unwrap().container,
        SwfContainerKind::Cws
    );
    assert_eq!(
        normalize_swf_bytes(&gfx).unwrap().container,
        SwfContainerKind::Gfx
    );
    assert_eq!(
        normalize_swf_bytes(&cfx).unwrap().container,
        SwfContainerKind::Cfx
    );

    // Both Scaleform GFX and CFX payloads load and execute cleanly through RuffleMoviePlayer.
    let mut player = RuffleMoviePlayer::new_headless();
    let h_gfx = player
        .load(&MovieDescriptor::new("SynthPkg.ScaleformGfx", gfx))
        .unwrap();
    let h_cfx = player
        .load(&MovieDescriptor::new("SynthPkg.ScaleformCfx", cfx))
        .unwrap();

    player
        .set_variable(h_gfx, "kind", AsValue::String("GFX".to_string()))
        .unwrap();
    player
        .set_variable(h_cfx, "kind", AsValue::String("CFX".to_string()))
        .unwrap();
    assert_eq!(
        player.get_variable(h_gfx, "kind").unwrap(),
        AsValue::String("GFX".to_string())
    );
    assert_eq!(
        player.get_variable(h_cfx, "kind").unwrap(),
        AsValue::String("CFX".to_string())
    );

    // Malformed / corrupt payloads are refused cleanly with zero state mutation.
    let count_before = player.movie_count();
    let mut truncated_fws = fws.clone();
    truncated_fws.truncate(fws.len() - 3);

    let mut bad_version = fws.clone();
    bad_version[3] = 0;

    let mut bad_magic = fws.clone();
    bad_magic[0..3].copy_from_slice(b"XYZ");

    let mut zws_magic = fws.clone();
    zws_magic[0..3].copy_from_slice(b"ZWS");

    let corrupt_cfx = b"CFX\x09\x40\x00\x00\x00\x78\x9C\xFF\xFF\xFF\xFF".to_vec();

    // Uncompressed SWF missing its terminating End tag (replace final 0x00, 0x00 with ShowFrame).
    let mut missing_end = fws.clone();
    let n = missing_end.len();
    missing_end[n - 2] = 0x40;
    missing_end[n - 1] = 0x00;

    for bad in [
        b"FWS".to_vec(),
        bad_magic,
        zws_magic,
        bad_version,
        truncated_fws,
        corrupt_cfx,
        missing_end,
    ] {
        assert!(
            matches!(
                player.load(&MovieDescriptor::new("SynthPkg.Bad", bad)),
                Err(MovieError::Backend(_))
            ),
            "corrupt payload must be refused cleanly"
        );
    }
    assert_eq!(player.movie_count(), count_before);
}

#[test]
fn concurrent_movies_are_isolated_and_frame_stepping_is_deterministic() {
    let mut player_a = RuffleMoviePlayer::new_headless();
    let mut player_b = RuffleMoviePlayer::new_headless();
    let swf = build_synthetic_swf(Compression::None, 9, 24.0, None);

    let h1 = player_a
        .load(&MovieDescriptor::new("SynthPkg.Hud", swf.clone()))
        .unwrap();
    let h2 = player_a
        .load(&MovieDescriptor::new("SynthPkg.Menu", swf.clone()).with_start_paused(true))
        .unwrap();
    assert_ne!(h1, h2);
    assert_eq!(player_a.movie_count(), 2);

    // Independent variable namespaces.
    player_a
        .set_variable(h1, "slot", AsValue::Number(1.0))
        .unwrap();
    player_a
        .set_variable(h2, "slot", AsValue::Number(2.0))
        .unwrap();
    assert_eq!(
        player_a.get_variable(h1, "slot").unwrap(),
        AsValue::Number(1.0)
    );
    assert_eq!(
        player_a.get_variable(h2, "slot").unwrap(),
        AsValue::Number(2.0)
    );

    // Deterministic stepping across uneven frame deltas (including a large stall clamped by MAX_FRAMES_PER_ADVANCE).
    let hb = player_b
        .load(&MovieDescriptor::new("SynthPkg.Hud", swf))
        .unwrap();
    let deltas = [0.016f32, 0.030, 0.005, 0.500, 0.020, 0.045];
    for dt in deltas {
        player_a.advance(h1, dt).unwrap();
        player_a.advance(h2, dt).unwrap();
        player_b.advance(hb, dt).unwrap();
    }
    assert_eq!(player_a.frames_stepped(h1), player_b.frames_stepped(hb));
    assert_eq!(player_a.frames_stepped(h2), Some(1));

    // Unloading h1 leaves h2 loaded and intact.
    player_a.close(h1, true).unwrap();
    assert!(!player_a.is_loaded(h1));
    assert!(player_a.is_loaded(h2));
    assert_eq!(
        player_a.get_variable(h2, "slot").unwrap(),
        AsValue::Number(2.0)
    );
}

#[test]
fn movie_bridge_and_vm_parity_mode_integration() {
    let actions = build_synthetic_methods_script();
    let swf = build_synthetic_swf(Compression::Zlib, 9, 24.0, Some(&actions));
    let mut cfx = swf;
    cfx[0..3].copy_from_slice(b"CFX");

    let mut bridge = MovieBridge::new(RuffleMoviePlayer::new_headless(), ParityMode::Off);
    let desc = MovieDescriptor::new("SynthPkg.BridgeHud", cfx.clone());
    let handle = bridge.start(&desc).unwrap();
    assert_eq!(bridge.active_movie(), Some(handle));

    bridge
        .set_variable_script("xp", &AsScriptValue::number(99.5))
        .unwrap();
    assert_eq!(
        bridge.get_variable_script("xp").unwrap(),
        AsScriptValue::number(99.5)
    );

    let sum = bridge
        .invoke_script(
            "addNumbers",
            &[AsScriptValue::number(10.0), AsScriptValue::number(5.0)],
        )
        .unwrap();
    assert_eq!(sum, AsScriptValue::number(15.0));

    bridge.invoke("initWidget", &[]).unwrap();
    let report = bridge.advance(1.0 / 24.0).unwrap();
    assert!(report.post_widget_init_due);
    assert!(bridge.post_widget_init_pending());

    bridge.close(true).unwrap();
    assert_eq!(bridge.active_movie(), None);

    // ParityMode::Reference installs no MovieService and leaves VM untouched.
    for mode in [ParityMode::Reference, ParityMode::Off] {
        let mut vm = Vm::new(
            ObjectSpace::new(),
            DefStore::new_empty(),
            Rc::new(AttributeSystem::new_empty()),
            mode,
        );
        Pack.register(&mut vm).unwrap();
        let installed =
            install_movie_service(&mut vm, Box::new(RuffleMoviePlayer::new_headless())).unwrap();
        match mode {
            ParityMode::Reference => {
                assert!(installed.is_none());
                assert!(vm.service::<MovieService>().is_none());
            }
            ParityMode::Off => {
                let svc = installed.expect("Off mode installs Ruffle MovieService");
                let h = svc
                    .borrow_mut()
                    .bridge_mut()
                    .start(&MovieDescriptor::new("SynthPkg.VmHud", cfx.clone()))
                    .unwrap();
                assert_eq!(svc.borrow().bridge().active_movie(), Some(h));
                assert_eq!(
                    svc.borrow_mut()
                        .bridge_mut()
                        .invoke("addNumbers", &[AsValue::Number(2.0), AsValue::Number(3.0)])
                        .unwrap(),
                    AsValue::Number(5.0)
                );
            }
        }
    }
}

/// Offscreen GPU test of `RuffleMoviePlayer::new_wgpu`, `render_to_texture_view`, `resize_all`, and
/// `UiCompositor` (both sRGB and linear targets) on a shared `wgpu::Device`. Ignored in the default
/// suite because headless CI runners may lack a GPU adapter; run with
/// `cargo test -p ow-host --locked -- --ignored ui::tests`.
#[test]
#[ignore]
fn wgpu_shared_device_renders_movie_and_compositor_blits_over_scene() {
    use crate::executor::block_on;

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
    })
    .expect("no GPU or fallback adapter available");

    let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
        label: Some("ow-host ui test"),
        required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
        ..Default::default()
    }))
    .expect("failed to request wgpu device");

    let errors = Arc::new(Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&errors);
    device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| {
        if let Ok(mut list) = sink.lock() {
            list.push(e.to_string());
        }
    }));

    // Zero size is refused in write-free preflight.
    assert!(matches!(
        RuffleMoviePlayer::new_wgpu(
            instance.clone(),
            adapter.clone(),
            device.clone(),
            queue.clone(),
            (0, 64),
        ),
        Err(MovieError::InvalidArgument { .. })
    ));

    let mut player = RuffleMoviePlayer::new_wgpu(
        instance,
        adapter,
        device.clone(),
        queue.clone(),
        (128, 128),
    )
    .expect("new_wgpu should succeed");
    assert!(player.is_wgpu());

    let swf = build_synthetic_swf(Compression::None, 9, 24.0, None);
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.GpuHud", swf))
        .unwrap();
    let tex = player.render_to_texture(handle).unwrap();
    assert_eq!(tex.width(), 128);
    assert_eq!(tex.height(), 128);
    assert_eq!(tex.format(), wgpu::TextureFormat::Rgba8Unorm);

    // Resize updates the backing texture target cleanly.
    player.resize_all(64, 64).unwrap();
    let movie_view = player.render_to_texture_view(handle).unwrap();
    let resized_tex = player.render_to_texture(handle).unwrap();
    assert_eq!((resized_tex.width(), resized_tex.height()), (64, 64));

    // Composite over both an sRGB scene target and a non-sRGB scene target.
    for target_format in [
        wgpu::TextureFormat::Rgba8UnormSrgb,
        wgpu::TextureFormat::Rgba8Unorm,
    ] {
        let compositor = UiCompositor::new(&device, target_format);
        assert_eq!(compositor.target_format(), target_format);
        let scene_target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ui compositor test target"),
            size: wgpu::Extent3d {
                width: 64,
                height: 64,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: target_format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let target_view = scene_target.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("ui composite test"),
        });
        compositor.encode(&device, &mut encoder, &target_view, &movie_view);
        compositor.encode_many(&device, &mut encoder, &target_view, &[&movie_view]);
        queue.submit([encoder.finish()]);
    }

    let _ = device.poll(wgpu::PollType::wait_indefinitely());
    assert!(
        errors.lock().unwrap().is_empty(),
        "unexpected wgpu validation errors: {:?}",
        errors.lock().unwrap()
    );
}

/// Builds a synthetic AVM1 script creating cyclic objects, cyclic arrays, a deep chain exceeding
/// `MAX_VALUE_DEPTH`, a shared non-cyclic DAG, and a child `MovieClip` for sanitizer regression tests.
fn build_synthetic_cycles_and_clip_script() -> Vec<u8> {
    let return_cyclic_body = {
        let mut f = Avm1Asm::new();
        f.push_str("_root");
        f.op(OP_GET_VAR);
        f.push_str("cyclicObj");
        f.op(OP_GET_MEMBER);
        f.op(OP_RETURN);
        f.finish()
    };

    let return_panel_body = {
        let mut f = Avm1Asm::new();
        f.push_str("_root");
        f.op(OP_GET_VAR);
        f.push_str("panel");
        f.op(OP_GET_MEMBER);
        f.op(OP_RETURN);
        f.finish()
    };

    let mut a = Avm1Asm::new();

    // cyclicObj = { label: "loop" }; cyclicObj.self = cyclicObj;
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicObj");
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicObj");
    a.op(OP_GET_MEMBER);
    a.push_str("label");
    a.push_str("loop");
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicObj");
    a.op(OP_GET_MEMBER);
    a.push_str("self");
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicObj");
    a.op(OP_GET_MEMBER);
    a.op(OP_SET_MEMBER);

    // nodeA = { name: "A" }; nodeB = { name: "B" }; nodeA.peer = nodeB; nodeB.peer = nodeA;
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeA");
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.op(OP_SET_MEMBER);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeB");
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeA");
    a.op(OP_GET_MEMBER);
    a.push_str("name");
    a.push_str("A");
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeB");
    a.op(OP_GET_MEMBER);
    a.push_str("name");
    a.push_str("B");
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeA");
    a.op(OP_GET_MEMBER);
    a.push_str("peer");
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeB");
    a.op(OP_GET_MEMBER);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeB");
    a.op(OP_GET_MEMBER);
    a.push_str("peer");
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("nodeA");
    a.op(OP_GET_MEMBER);
    a.op(OP_SET_MEMBER);

    // cyclicArr = [10]; cyclicArr.push(cyclicArr);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicArr");
    a.push_i32(10);
    a.push_i32(1);
    a.op(OP_INIT_ARRAY);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicArr");
    a.op(OP_GET_MEMBER);
    a.push_i32(1);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("cyclicArr");
    a.op(OP_GET_MEMBER);
    a.push_str("push");
    a.op(OP_CALL_METHOD);
    a.op(OP_POP);

    // deep = { next: { next: ... } } with 40 levels (> MAX_VALUE_DEPTH)
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(0);
    a.op(OP_POP);
    a.push_i32(0);
    a.store_reg(1);
    a.op(OP_POP);
    a.label("deep_loop");
    a.push_reg(1);
    a.push_i32(40);
    a.op(OP_LESS2);
    a.op(OP_NOT);
    a.branch(OP_IF, "deep_done");
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(2);
    a.op(OP_POP);
    a.push_reg(2);
    a.push_str("next");
    a.push_reg(0);
    a.op(OP_SET_MEMBER);
    a.push_reg(2);
    a.store_reg(0);
    a.op(OP_POP);
    a.push_reg(1);
    a.op(OP_INCREMENT);
    a.store_reg(1);
    a.op(OP_POP);
    a.branch(OP_JUMP, "deep_loop");
    a.label("deep_done");
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("deep");
    a.push_reg(0);
    a.op(OP_SET_MEMBER);

    // leaf = { v: 7 }; dag = { a: leaf, b: leaf };
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(0);
    a.op(OP_POP);
    a.push_reg(0);
    a.push_str("v");
    a.push_i32(7);
    a.op(OP_SET_MEMBER);

    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(1);
    a.op(OP_POP);
    a.push_reg(1);
    a.push_str("a");
    a.push_reg(0);
    a.op(OP_SET_MEMBER);
    a.push_reg(1);
    a.push_str("b");
    a.push_reg(0);
    a.op(OP_SET_MEMBER);

    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("dag");
    a.push_reg(1);
    a.op(OP_SET_MEMBER);

    // _root.createEmptyMovieClip("panel", 1); panel.score = 77; panel._visible = false;
    a.push_i32(1);
    a.push_str("panel");
    a.push_i32(2);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("createEmptyMovieClip");
    a.op(OP_CALL_METHOD);
    a.store_reg(0);
    a.op(OP_POP);

    a.push_reg(0);
    a.push_str("score");
    a.push_i32(77);
    a.op(OP_SET_MEMBER);

    a.push_reg(0);
    a.push_str("_visible");
    a.push_bool(false);
    a.op(OP_SET_MEMBER);

    // holder = { clip: _root.panel, ok: true }
    a.push_i32(0);
    a.op(OP_INIT_OBJECT);
    a.store_reg(1);
    a.op(OP_POP);
    a.push_reg(1);
    a.push_str("clip");
    a.push_reg(0);
    a.op(OP_SET_MEMBER);
    a.push_reg(1);
    a.push_str("ok");
    a.push_bool(true);
    a.op(OP_SET_MEMBER);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("holder");
    a.push_reg(1);
    a.op(OP_SET_MEMBER);

    // _root.getCyclicObj = function() { return _root.cyclicObj; }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("getCyclicObj");
    a.define_anon_fn(&[], &return_cyclic_body);
    a.op(OP_SET_MEMBER);

    // _root.getPanel = function() { return _root.panel; }
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("getPanel");
    a.define_anon_fn(&[], &return_panel_body);
    a.op(OP_SET_MEMBER);

    a.op(OP_END);
    a.finish()
}

#[test]
fn cyclic_objects_arrays_and_deep_nesting_return_cleanly_without_crashing() {
    let mut player = RuffleMoviePlayer::new_headless();
    let actions = build_synthetic_cycles_and_clip_script();
    let swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&actions));
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.CyclicMovie", swf))
        .unwrap();

    // Direct self-cycle via get_variable and invoke breaks the back-edge to Undefined.
    let mut expected_cyclic = OrderedMap::new();
    expected_cyclic.insert("label".to_string(), AsValue::String("loop".to_string()));
    expected_cyclic.insert("self".to_string(), AsValue::Undefined);
    assert_eq!(
        player.get_variable(handle, "cyclicObj").unwrap(),
        AsValue::Record(expected_cyclic.clone())
    );
    assert_eq!(
        player.invoke(handle, "getCyclicObj", &[]).unwrap(),
        AsValue::Record(expected_cyclic)
    );

    // Mutual 2-node cycle A -> B -> A breaks cleanly on return to A.
    let mut expected_b = OrderedMap::new();
    expected_b.insert("name".to_string(), AsValue::String("B".to_string()));
    expected_b.insert("peer".to_string(), AsValue::Undefined);
    let mut expected_a = OrderedMap::new();
    expected_a.insert("name".to_string(), AsValue::String("A".to_string()));
    expected_a.insert("peer".to_string(), AsValue::Record(expected_b));
    assert_eq!(
        player.get_variable(handle, "nodeA").unwrap(),
        AsValue::Record(expected_a)
    );

    // Self-referential Array breaks cleanly without crashing.
    assert_eq!(
        player.get_variable(handle, "cyclicArr").unwrap(),
        AsValue::Array(vec![AsValue::Number(10.0), AsValue::Undefined])
    );

    // Deep chain (> MAX_VALUE_DEPTH) terminates cleanly at the depth cap with Undefined.
    let deep = player.get_variable(handle, "deep").unwrap();
    let mut cur = &deep;
    let mut observed_depth = 0usize;
    while let AsValue::Record(fields) = cur {
        observed_depth += 1;
        cur = fields.get("next").expect("chain node has next field");
    }
    assert_eq!(*cur, AsValue::Undefined);
    assert_eq!(observed_depth, MAX_VALUE_DEPTH);

    // Shared non-cyclic DAG preserves both sibling references.
    let mut leaf = OrderedMap::new();
    leaf.insert("v".to_string(), AsValue::Number(7.0));
    let mut expected_dag = OrderedMap::new();
    expected_dag.insert("a".to_string(), AsValue::Record(leaf.clone()));
    expected_dag.insert("b".to_string(), AsValue::Record(leaf));
    assert_eq!(
        player.get_variable(handle, "dag").unwrap(),
        AsValue::Record(expected_dag)
    );

    // Reading a function variable returns Undefined (never traverses cyclic function prototypes).
    assert_eq!(
        player.get_variable(handle, "getCyclicObj").unwrap(),
        AsValue::Undefined
    );
}

#[test]
fn movie_clip_targets_return_undefined_while_clip_properties_remain_readable() {
    let mut player = RuffleMoviePlayer::new_headless();
    let actions = build_synthetic_cycles_and_clip_script();
    let swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&actions));
    let handle = player
        .load(&MovieDescriptor::new("SynthPkg.ClipMovie", swf))
        .unwrap();

    // Per NATIVE_GFX_BRIDGE.md:223,233, MovieClips map to Undefined (not Null) on get_variable/invoke.
    assert_eq!(
        player.get_variable(handle, "_root").unwrap(),
        AsValue::Undefined
    );
    assert_eq!(
        player.get_variable(handle, "panel").unwrap(),
        AsValue::Undefined
    );
    assert_eq!(
        player.invoke(handle, "getPanel", &[]).unwrap(),
        AsValue::Undefined
    );

    // Nested MovieClip inside a plain object also maps to Undefined rather than Null.
    let mut expected_holder = OrderedMap::new();
    expected_holder.insert("clip".to_string(), AsValue::Undefined);
    expected_holder.insert("ok".to_string(), AsValue::Bool(true));
    assert_eq!(
        player.get_variable(handle, "holder").unwrap(),
        AsValue::Record(expected_holder)
    );

    // Primitive properties on the MovieClip remain readable and writable via dotted paths.
    assert_eq!(
        player.get_variable(handle, "panel.score").unwrap(),
        AsValue::Number(77.0)
    );
    assert_eq!(
        player.get_variable(handle, "panel._visible").unwrap(),
        AsValue::Bool(false)
    );
    player
        .set_variable(handle, "panel._visible", AsValue::Bool(true))
        .unwrap();
    assert_eq!(
        player.get_variable(handle, "panel._visible").unwrap(),
        AsValue::Bool(true)
    );
}

#[test]
fn virtual_asset_table_normalizes_relative_and_scaleform_package_urls() {
    let mut raw = BTreeMap::new();
    let lib_swf = build_synthetic_swf(Compression::None, 9, 24.0, None);
    let mut gfx_icon = lib_swf.clone();
    gfx_icon[0..3].copy_from_slice(b"GFX");

    raw.insert(
        "SharedWillowComponents/SharedWillowComponents.swf".to_string(),
        lib_swf.clone(),
    );
    raw.insert(
        "SharedComponents\\ConsoleComponents.swf".to_string(),
        lib_swf.clone(),
    );
    raw.insert("gfxfontlib.swf".to_string(), lib_swf.clone());
    raw.insert("UI_HUD_AAIcons/AA-Siren.swf".to_string(), gfx_icon);

    let table = VirtualAssetTable::from_map(raw).unwrap();
    assert_eq!(table.len(), 4);

    // Relative imports from UI_HUD/HUD.swf (and dot-notation UI_HUD.HUD).
    for base in ["UI_HUD/HUD.swf", "UI_HUD.HUD"] {
        let (k1, _) = table
            .resolve_bytes(base, "../SharedWillowComponents/SharedWillowComponents.swf")
            .unwrap();
        assert_eq!(k1, "sharedwillowcomponents/sharedwillowcomponents.swf");

        let (k2, _) = table
            .resolve_bytes(base, "../SharedComponents/ConsoleComponents.swf")
            .unwrap();
        assert_eq!(k2, "sharedcomponents/consolecomponents.swf");

        // Bare and parent-relative gfxfontlib.swf both resolve cleanly.
        let (k3, _) = table.resolve_bytes(base, "gfxfontlib.swf").unwrap();
        assert_eq!(k3, "gfxfontlib.swf");
        let (k4, _) = table.resolve_bytes(base, "../gfxfontlib.swf").unwrap();
        assert_eq!(k4, "gfxfontlib.swf");

        // Scaleform `/ package/<Pkg>/<Movie>` convention (raw space and percent-encoded %20).
        let (k5, icon_bytes) = table
            .resolve_bytes(base, "/ package/UI_HUD_AAIcons/AA-Siren")
            .unwrap();
        assert_eq!(k5, "ui_hud_aaicons/aa-siren.swf");
        // Child GFX header was normalized in memory to standard FWS.
        assert_eq!(&icon_bytes[0..3], b"FWS");

        let (k6, _) = table
            .resolve_bytes(base, "/%20package/UI_HUD_AAIcons/AA-Siren")
            .unwrap();
        assert_eq!(k6, "ui_hud_aaicons/aa-siren.swf");

        let (k7, _) = table
            .resolve_bytes(base, "UI_HUD_AAIcons/AA-Siren.swf")
            .unwrap();
        assert_eq!(k7, "ui_hud_aaicons/aa-siren.swf");

        assert_eq!(
            VirtualAssetTable::relative_url_from(base, k5),
            "../ui_hud_aaicons/aa-siren.swf"
        );
    }

    // Missing assets return clean Backend errors; external schemes and root escapes are refused.
    assert!(matches!(
        table.resolve_bytes("UI_HUD/HUD.swf", "DoesNotExist.swf"),
        Err(MovieError::Backend(_))
    ));
    assert!(matches!(
        table.resolve_bytes("UI_HUD/HUD.swf", "../../../escape.swf"),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        table.resolve_bytes("UI_HUD/HUD.swf", "https://example.invalid/bad.swf"),
        Err(MovieError::InvalidArgument { .. })
    ));
    assert!(matches!(
        normalize_virtual_asset_key("C:\\Windows\\bad.swf"),
        Err(MovieError::InvalidArgument { .. })
    ));
}

#[test]
fn virtual_load_movie_list_keys_and_get_bounds_work_in_headless_player() {
    // Child SWF sets `_root.childLoaded = true`? No, inside loadMovie target clip it sets `this.loadedTag = "siren"`.
    let child_actions = {
        let mut a = Avm1Asm::new();
        a.push_str("loadedTag");
        a.push_str("siren");
        a.op(OP_SET_VAR);
        a.op(OP_END);
        a.finish()
    };
    let child_swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&child_actions));

    // Root SWF creates `p1` with child clip `holder` so we can test `list_keys`, `get_bounds`, and `loadMovie`.
    let root_actions = {
        let mut a = Avm1Asm::new();
        // _root.createEmptyMovieClip("p1", 1)
        a.push_i32(1);
        a.push_str("p1");
        a.push_i32(2);
        a.push_str("_root");
        a.op(OP_GET_VAR);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.store_reg(0);
        a.op(OP_POP);

        // p1.createEmptyMovieClip("holder", 1)
        a.push_i32(1);
        a.push_str("holder");
        a.push_i32(2);
        a.push_reg(0);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        // p1.createEmptyMovieClip("health", 2)
        a.push_i32(2);
        a.push_str("health");
        a.push_i32(2);
        a.push_reg(0);
        a.push_str("createEmptyMovieClip");
        a.op(OP_CALL_METHOD);
        a.op(OP_POP);

        a.op(OP_END);
        a.finish()
    };
    let root_swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&root_actions));

    let mut player = RuffleMoviePlayer::new_headless();
    let mut vfs = BTreeMap::new();
    vfs.insert("UI_HUD_AAIcons/AA-Siren.swf".to_string(), child_swf);
    player.register_virtual_assets(vfs).unwrap();

    let handle = player
        .load(&MovieDescriptor::new("UI_HUD/HUD.swf", root_swf))
        .unwrap();

    // `list_keys` discovers child clips on `p1`.
    let keys = player.list_keys(handle, "p1").unwrap();
    assert!(keys.iter().any(|k| k == "holder"), "keys={keys:?}");
    assert!(keys.iter().any(|k| k == "health"), "keys={keys:?}");

    // Empty clip reports `None` from `get_bounds` (Ruffle sentinel filtered out); setting scale mode succeeds.
    assert!(player.get_bounds(handle, "p1.health").unwrap().is_none());
    player.set_scale_mode(handle, UiScaleMode::ExactFit).unwrap();

    // `loadMovie` using Scaleform `/ package/...` syntax resolves through the virtual asset table in memory.
    player
        .invoke(
            handle,
            "p1.holder.loadMovie",
            &[AsValue::String("/ package/UI_HUD_AAIcons/AA-Siren".to_string())],
        )
        .unwrap();
    player.advance(handle, 1.0 / 24.0).unwrap();
    assert_eq!(
        player.get_variable(handle, "p1.holder.loadedTag").unwrap(),
        AsValue::String("siren".to_string())
    );
}

#[test]
fn scaleform_package_url_argument_rewrites_on_custom_method_when_virtual_asset_registered() {
    // Minimal synthetic SWF defining `p1.SetPortrait = function(u) { this.lastUrl = u; }`.
    let mut a = Avm1Asm::new();
    a.push_i32(1);
    a.push_str("p1");
    a.push_i32(2);
    a.push_str("_root");
    a.op(OP_GET_VAR);
    a.push_str("createEmptyMovieClip");
    a.op(OP_CALL_METHOD);
    a.store_reg(0);
    a.op(OP_POP);

    // Define `p1.SetPortrait(url)` storing `p1.lastUrl = url`.
    let mut body = Avm1Asm::new();
    body.push_str("p1");
    body.op(OP_GET_VAR);
    body.push_str("lastUrl");
    body.push_str("url");
    body.op(OP_GET_VAR);
    body.op(OP_SET_MEMBER);
    let body_bytes = body.finish();

    a.push_reg(0);
    a.push_str("SetPortrait");
    let mut fn_payload = Vec::new();
    fn_payload.push(0); // anonymous function
    fn_payload.extend_from_slice(&1u16.to_le_bytes()); // 1 param
    fn_payload.extend_from_slice(b"url\0");
    fn_payload.extend_from_slice(&(body_bytes.len() as u16).to_le_bytes());
    a.op_payload(OP_DEFINE_FUNCTION, &fn_payload);
    a.code.extend_from_slice(&body_bytes);
    a.op(OP_SET_MEMBER);
    a.op(OP_END);
    let root_swf = build_synthetic_swf(Compression::None, 9, 24.0, Some(&a.finish()));

    let child_swf = build_synthetic_swf(Compression::None, 9, 24.0, None);

    // 1. With virtual asset registered, Scaleform `/ package/...` arg is rewritten to canonical relative path.
    let mut player_vfs = RuffleMoviePlayer::new_headless();
    let mut vfs = BTreeMap::new();
    vfs.insert("UI_CharacterPortraits/Siren.swf".to_string(), child_swf);
    player_vfs.register_virtual_assets(vfs).unwrap();
    let h_vfs = player_vfs
        .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", root_swf.clone()))
        .unwrap();
    player_vfs
        .invoke(
            h_vfs,
            "p1.SetPortrait",
            &[AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())],
        )
        .unwrap();
    assert_eq!(
        player_vfs.get_variable(h_vfs, "p1.lastUrl").unwrap(),
        AsValue::String("../ui_characterportraits/siren.swf".to_string())
    );
    // Percent-encoded `/%20package/...` also resolves cleanly.
    player_vfs
        .invoke(
            h_vfs,
            "p1.SetPortrait",
            &[AsValue::String("/%20package/UI_CharacterPortraits/Siren".to_string())],
        )
        .unwrap();
    assert_eq!(
        player_vfs.get_variable(h_vfs, "p1.lastUrl").unwrap(),
        AsValue::String("../ui_characterportraits/siren.swf".to_string())
    );
    // Missing or path-traversal `/ package/...` URLs are redirected to the missing sentinel so
    // `NullNavigatorBackend` can never escape the virtual staging directory.
    for blocked in [
        "/ package/UI_CharacterPortraits/DoesNotExist",
        "/ package/../../Windows/secret.swf",
    ] {
        player_vfs
            .invoke(h_vfs, "p1.SetPortrait", &[AsValue::String(blocked.to_string())])
            .unwrap();
        assert_eq!(
            player_vfs.get_variable(h_vfs, "p1.lastUrl").unwrap(),
            AsValue::String(MISSING_VIRTUAL_ASSET_SENTINEL.to_string())
        );
    }

    // 2. Without virtual assets (synthetic mock), raw `/ package/...` string is preserved unchanged.
    let mut player_bare = RuffleMoviePlayer::new_headless();
    let h_bare = player_bare
        .load(&MovieDescriptor::new("UI_StatusMenu/StatusMenu.swf", root_swf))
        .unwrap();
    player_bare
        .invoke(
            h_bare,
            "p1.SetPortrait",
            &[AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())],
        )
        .unwrap();
    assert_eq!(
        player_bare.get_variable(h_bare, "p1.lastUrl").unwrap(),
        AsValue::String("/ package/UI_CharacterPortraits/Siren".to_string())
    );
}
