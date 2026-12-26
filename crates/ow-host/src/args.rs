//! Owner: lane H1. The host's command line.
//!
//! AI-assisted (Claude Code).
//!
//! - `ow-host --game <install>`: checks the install and stops (needs no GPU).
//! - `ow-host --game <install> --window`: checks the install, then opens the window until it is closed.
//! - `ow-host --game <install> --frames N`: the same, but exits after N presented frames and prints frame times.
//! - `--no-vsync` (with `--window` or `--frames`): asks for a present mode without vsync, for timing runs.
//! - `--time-limit S` (with `--frames`): fail the run if its frames are not presented within S seconds, instead of
//!   the default limit of `app::frames_time_limit` (60 s plus 1 s per frame).
//! - `ow-host --game <install> --walk`: checks the install, loads Sanctuary and its collision, and runs the scripted
//!   walk from its player start headless, printing positions and counts (lane H4; no window: H2 stage 2 draws).
//!   It loads the whole scene, so it is a heavy run: the caller takes the machine-wide lock first, as for window
//!   runs (`docs/verification/GATES.md`); the host takes none itself.
//! - `--map NAME` (with `--window` or `--frames`, lane H2): loads that map's scene from the install and draws it from
//!   its player start; `--size WxH` asks for a window of that many physical pixels, `--screenshot PATH` writes a PNG
//!   of an early frame.
//! - `ow-host --game <install> --play` (lane UNIFIED-BOOT; **UNVERIFIED**): unified real-BL2 default boot
//!   into `Menumap` with `--front-end` active and `--save-slot 1` (when `--map`, `--front-end`, `--save-slot`,
//!   `--play-script`, `--screenshot`, and `--import-bl2-save` are omitted), so `CONTINUE` lights up automatically
//!   whenever `local/saves/slot_1.owsv` exists and `NEW GAME` starts fresh in `Sanctuary_P`.
//! - `--import-bl2-save FILE` (with `--play` or `--play-script`, lane PHASE-BC-LIVE-WIRE, AI-assisted
//!   (Antigravity / Gemini 4 Neon); **UNVERIFIED**): imports a player's own PC Borderlands 2 `.sav` (`WSG`) file
//!   via `ow_save::bl2_sav::import_bl2_sav_file`, applies its class, level, XP, money, Eridium, skills, and
//!   missions live into `PlayWorld` (and persists to `--save-slot N` when given), launching into the save's
//!   installed map when `--map` is not explicitly provided.
//! - `ow-host --game <install> --map NAME --play` (lane H4-PLAY): walks the map as the pawn in the window, first
//!   person, from its player start: WASD, the mouse, space to jump, Escape to let go of the cursor (a click takes it
//!   again), F1 for the fly camera. Runs until the window is closed. `--play-script FILE` drives the pawn from a
//!   script instead (`movement::walk::parse_script`) and ends when it does; `--size` and `--no-vsync` work as for
//!   `--map`, and `--screenshot PATH` writes the start frame there (presented frame 30, or the last frame of a
//!   scripted run that ends sooner) and, for a scripted run only, its last frame beside it as `<stem>_end.png`; an
//!   interactive run never finishes, so it writes no end frame. `--arms DIR` (lane H6-SKIN) also draws Maya's
//!   first-person arms, skinned on the GPU and posed by her hands AnimTree's idle; `DIR` is a UModel export folder
//!   of `GD_Siren_Streaming_SF` under `local/` (`anim::arms`).
//!   `NAME` may leave off `_P` (`Sanctuary` is `Sanctuary_P`). A heavy run: the caller takes the machine lock.
//! - `--weapon FILE` (with `--play` or `--play-script`, lane H4-WEAPON): the weapon the left mouse button (or a script
//!   segment with the `f` action) fires, named by a file (`weapon::parse_spec`); without it the weapon is the
//!   player's equipped one, which is `NotYet`, and a shot still traces its ray but has no damage number.
//! - `--roll-gun QUERY` (with `--play` or `--play-script`, repeatable up to 4 slots, lane W2B): rolls one or more
//!   installed Base + DLC Borderlands 2 weapon balances matching `QUERY` (comma-separated entries supported, e.g.
//!   `--roll-gun UnkemptHarold --roll-gun SandHawk` or `--roll-gun Norfleet,ConferenceCall`) via
//!   `loadout::roll_weapon_balance` and places them into the front slots of Maya's loadout (after `--weapon FILE`
//!   if both are supplied, capped at 4 slots).
//! - `ow-host --game <install> --map NAME --play-script FILE` (no `--play`): the same script through the same
//!   simulation with no window, at uneven frame times (`play::HEADLESS_FRAMES`), printing the path digests.
//! - The play mode (window or headless) runs on the map loaded as a world (lane H-WORLD, `crate::world`): its placed
//!   actors in an `ow_world` world, ticked once per step. `--no-world` runs on the scene alone, as before H-WORLD.
//!   `--world-pawns DIR` (with `--play`, repeatable) draws the world's placed pawns from the UModel exports under
//!   `DIR`; a pawn whose mesh has no export there is reported and not drawn.
//! - `ow-host --headless-probe`: creates a wgpu instance and adapter with no window and prints the adapter. It reads
//!   nothing from any install, so it takes no `--game`.
//! - `--live-tune` and `--live-tune-file FILE` (with `--play`, Wave 7 Lane W7-5; **UNVERIFIED** host dev tooling):
//!   enables real-time hot-reload tuning from `local/live_tune.json` (or `FILE`), including optional WGSL shader
//!   overrides and `F9` / `capture_now` snapshot + camera telemetry dumps.
//! - `--camera X,Y,Z,PITCH_DEG,YAW_DEG,ROLL_DEG` and `--camera-u16 X,Y,Z,PITCH_U16,YAW_U16,ROLL_U16` (with `--play`
//!   or `--map NAME --window/--frames`, Wave 7 Lane W7-5; **UNVERIFIED** host dev tooling): launches directly at an
//!   exact Twin-Camera bookmark pose.
//!
//! Every window run needs `--game`: the host never runs without the player's installed game (AGENTS.md rule 11),
//! even while it draws nothing from it.

use std::ffi::OsString;
use std::path::PathBuf;

/// Default OWSV v1 save slot used by unified `ow-host --game <BL2> --play` boot when `--map`,
/// `--front-end`, `--save-slot`, `--play-script`, and `--screenshot` are omitted (lane UNIFIED-BOOT,
/// AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED** host stand-in).
pub const DEFAULT_UNIFIED_SAVE_SLOT: u32 = 1;

pub const USAGE: &str = "usage: ow-host --game <Borderlands 2 install folder> [--window | --frames N [--time-limit S]] [--no-vsync]\n       \
                         [--map NAME [--size WxH] [--screenshot PATH] [--camera X,Y,Z,PITCH,YAW,ROLL | --camera-u16 X,Y,Z,PITCH_U16,YAW_U16,ROLL_U16]]\n       \
                         ow-host --game <Borderlands 2 install folder> --walk\n       \
                         ow-host --game <Borderlands 2 install folder> [--map NAME] --play [--play-script FILE] [--weapon FILE] [--roll-gun QUERY]... [--arms DIR] [--pawn NAME DIR X Y Z YAW]... [--world-pawns DIR]... [--ui-swf FILE]... [--no-ui] [--no-world] [--fov DEG] [--save-slot N] [--import-bl2-save FILE] [--front-end] [--skip-intro] [--live-tune] [--live-tune-file FILE] [--camera X,Y,Z,PITCH,YAW,ROLL | --camera-u16 X,Y,Z,PITCH_U16,YAW_U16,ROLL_U16] [--size WxH] [--screenshot PATH] [--no-vsync]\n       \
                         ow-host --game <Borderlands 2 install folder> --map NAME --play-script FILE [--weapon FILE] [--roll-gun QUERY]... [--ui-swf FILE]... [--no-world] [--save-slot N] [--import-bl2-save FILE] [--front-end]\n       \
                         ow-host --slice-gate [--cooked DIR | --game DIR] [--windowed [--size WxH] [--no-vsync]] [--past-errors] [--ui-swf FILE]...\n       \
                         ow-host --headless-probe";

/// One `--pawn NAME DIR X Y Z YAW` (lane H-PAWNS): a pawn kind (`anim::pawns::KINDS`), the UModel export folder of
/// its package, its location (uu) and its yaw (degrees).
#[derive(Debug, Clone, PartialEq)]
pub struct PawnArg {
    pub kind: String,
    pub dir: PathBuf,
    pub location: [f32; 3],
    pub yaw_degrees: f64,
}

/// What to run.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Command {
    /// Check the install and stop.
    Check { game: PathBuf },
    /// Check the install, then run the window: until closed (`frames: None`) or for that many presented frames,
    /// within `time_limit` seconds when given.
    Window { game: PathBuf, frames: Option<u32>, vsync: bool, time_limit: Option<u32> },
    /// Check the install, then the scripted Sanctuary walk, headless.
    Walk { game: PathBuf },
    /// Instance and adapter only, no window.
    HeadlessProbe,
    /// [`Command::Window`] drawing map `map`'s scene, in a window of `size` physical pixels when given, writing a
    /// screenshot to `screenshot` when given.
    Scene {
        game: PathBuf,
        map: String,
        frames: Option<u32>,
        vsync: bool,
        time_limit: Option<u32>,
        size: Option<(u32, u32)>,
        screenshot: Option<PathBuf>,
    },
    /// Walk map `map` in the window (lane H4-PLAY), from the player or from `script`.
    Play {
        game: PathBuf,
        map: String,
        script: Option<PathBuf>,
        vsync: bool,
        size: Option<(u32, u32)>,
        screenshot: Option<PathBuf>,
        weapon: Option<PathBuf>,
        /// Repeatable Base + DLC weapon balance queries rolled into Maya's front loadout slots (lane W2B).
        roll_guns: Vec<String>,
        /// A UModel export folder to draw the first-person arms from (lane H6-SKIN).
        arms: Option<PathBuf>,
        /// Third-person pawns to draw (lane H-PAWNS), in the order given.
        pawns: Vec<PawnArg>,
        /// Run on the map loaded as a world (lane H-WORLD); `--no-world` clears it.
        world: bool,
        /// UModel export folders to draw the world's placed pawns from (lane H-WORLD).
        world_pawns: Vec<PathBuf>,
        /// Optional SWF/GFX UI movies to load into Ruffle and composite over the 3D scene (lane H-PLAY-SYNC).
        ui_swfs: Vec<PathBuf>,
        /// Explicitly disable Ruffle UI in windowed `--play`, falling back to `overlay.rs` (lane U4).
        no_ui: bool,
        /// Horizontal world field of view in degrees at 16:9 (`60.0..=120.0`, default `90.0`; lane F2).
        fov_deg: f64,
        /// Optional OWSV v1 host-session persistence slot under ignored `local/saves/slot_<N>.owsv`
        /// (default `None` = stateless; lane WAB-INT, UNVERIFIED).
        save_slot: Option<u32>,
        /// Optional PC Borderlands 2 `.sav` (`WSG`) file to import into `PlayWorld` on launch
        /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
        import_bl2_save: Option<PathBuf>,
        /// Start in the native BL2 Front-End Main Menu / Character Select (`TitleMenusClik.swf`;
        /// default `false`; lane WAB-INT, UNVERIFIED).
        front_end: bool,
        /// Skip the Borderlands 2 startup intro sequence (`2K_logo` -> `Gearbox_logo` -> `Attract`;
        /// default `false`; lane W6-9, **UNVERIFIED**).
        skip_intro: bool,
    },
    /// The script through the play simulation with no window.
    PlayHeadless {
        game: PathBuf,
        map: String,
        script: PathBuf,
        weapon: Option<PathBuf>,
        /// Repeatable Base + DLC weapon balance queries rolled into Maya's front loadout slots (lane W2B).
        roll_guns: Vec<String>,
        world: bool,
        ui_swfs: Vec<PathBuf>,
        /// Optional OWSV v1 host-session persistence slot under ignored `local/saves/slot_<N>.owsv`
        /// (default `None` = stateless; lane WAB-INT, UNVERIFIED).
        save_slot: Option<u32>,
        /// Optional PC Borderlands 2 `.sav` (`WSG`) file to import into `PlayWorld` on launch
        /// (lane PHASE-BC-LIVE-WIRE, AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**).
        import_bl2_save: Option<PathBuf>,
        /// Start in the native Front-End Main Menu state (default `false`; lane WAB-INT, UNVERIFIED).
        front_end: bool,
    },
    /// The 14-link vertical slice gate in `ParityMode::Off` through `ow-host`'s playable host stack
    /// (lane SLICE-GATE-HOST), headless or in a live `winit` + `wgpu` window (`--windowed`).
    SliceGate {
        game: Option<PathBuf>,
        cooked: Option<PathBuf>,
        windowed: bool,
        past_errors: bool,
        ui_swfs: Vec<PathBuf>,
        vsync: bool,
        size: Option<(u32, u32)>,
    },
}

/// Full parsed CLI result: the primary [`Command`] plus optional live-tuning and exact camera
/// launch overrides (Wave 7 Lane W7-5; **UNVERIFIED** host dev tooling).
#[derive(Debug, Clone, PartialEq)]
pub struct ParsedArgs {
    pub command: Command,
    /// Path to the hot-reloaded `live_tune.json` file when `--live-tune` or `--live-tune-file`
    /// was given (`None` when disabled; `--live-tune` defaults to
    /// [`crate::live_tune::DEFAULT_LIVE_TUNE_PATH`]).
    pub live_tune: Option<PathBuf>,
    /// Exact camera pose `[x, y, z, pitch_deg, yaw_deg, roll_deg]` from `--camera`.
    pub camera: Option<[f32; 6]>,
    /// Exact camera pose `(eye_xyz, [pitch_u16, yaw_u16, roll_u16])` from `--camera-u16`.
    pub camera_u16: Option<([f32; 3], [u16; 3])>,
}

impl ParsedArgs {
    /// Returns the requested camera pose as `[x, y, z, pitch_deg, yaw_deg, roll_deg]`,
    /// converting `--camera-u16` via [`crate::live_tune::u16_rotator_to_signed_deg`] when set.
    /// Returns `None` if a manually constructed camera pose contains any non-finite value.
    pub fn effective_camera_deg(&self) -> Option<[f32; 6]> {
        if let Some(cam) = self.camera {
            return cam.iter().all(|v| v.is_finite()).then_some(cam);
        }
        self.camera_u16.and_then(|(eye, rot)| {
            let out = [
                eye[0],
                eye[1],
                eye[2],
                crate::live_tune::u16_rotator_to_signed_deg(rot[0]) as f32,
                crate::live_tune::u16_rotator_to_signed_deg(rot[1]) as f32,
                crate::live_tune::u16_rotator_to_signed_deg(rot[2]) as f32,
            ];
            out.iter().all(|v| v.is_finite()).then_some(out)
        })
    }
}

/// Maximum physical window width or height accepted by `--size WxH` (**UNVERIFIED** host sanity cap).
pub const MAX_WINDOW_DIMENSION_PX: u32 = 16_384;

/// Maximum `--time-limit` duration in seconds (24 hours; **UNVERIFIED** host sanity cap).
pub const MAX_TIME_LIMIT_SECS: u32 = 86_400;

/// Maximum absolute camera/pawn coordinate in uu accepted from CLI flags (**UNVERIFIED** host sanity cap).
pub const MAX_CLI_COORD_UU: f64 = 1.0e7;

/// Validates an unsigned ASCII decimal integer string (rejects leading `+`, whitespace, or non-digits).
fn parse_strict_u32(text: &str) -> Option<u32> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok()
}

/// Validates a physical window resolution in pixels (`1..=MAX_WINDOW_DIMENSION_PX`; **UNVERIFIED** host cap).
pub fn validate_resolution_px(width: u32, height: u32) -> Result<(u32, u32), String> {
    if width == 0 || height == 0 {
        return Err(format!("resolution must be positive on both axes, got {width}x{height}"));
    }
    if width > MAX_WINDOW_DIMENSION_PX || height > MAX_WINDOW_DIMENSION_PX {
        return Err(format!(
            "resolution {width}x{height} exceeds {MAX_WINDOW_DIMENSION_PX}px limit"
        ));
    }
    Ok((width, height))
}

/// Validates a horizontal world FOV in degrees against `[MIN_FOV_DEG, MAX_FOV_DEG]`
/// (rejects `NaN`, `Inf`, negative, and out-of-range values; **UNVERIFIED** host CLI guard).
pub fn validate_fov_deg(raw: f64) -> Result<f64, String> {
    if raw.is_finite()
        && raw >= crate::play::MIN_FOV_DEG
        && raw <= crate::play::MAX_FOV_DEG
    {
        Ok(raw)
    } else {
        Err(format!(
            "--fov needs a finite number in {}..={}, not {raw}",
            crate::play::MIN_FOV_DEG,
            crate::play::MAX_FOV_DEG,
        ))
    }
}

/// `WxH` with both parts positive whole numbers within [`MAX_WINDOW_DIMENSION_PX`].
fn parse_size(text: &str) -> Option<(u32, u32)> {
    let (w, h) = text.split_once(['x', 'X'])?;
    let (w, h) = (parse_strict_u32(w)?, parse_strict_u32(h)?);
    validate_resolution_px(w, h).ok()
}

fn parse_camera_deg(text: &str) -> Result<[f32; 6], String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 6 {
        return Err(format!(
            "--camera needs 6 comma-separated numbers (x,y,z,pitch_deg,yaw_deg,roll_deg), got {}",
            parts.len()
        ));
    }
    let parse_bounded = |idx: usize, label: &str, min: f64, max: f64| -> Result<f32, String> {
        let raw = parts
            .get(idx)
            .copied()
            .ok_or_else(|| format!("--camera missing {label}"))?;
        let val = raw
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && *v >= min && *v <= max)
            .ok_or_else(|| {
                format!("--camera {label} must be a finite number in {min}..={max}, not {raw:?}")
            })?;
        Ok(val as f32)
    };
    Ok([
        parse_bounded(0, "x", -MAX_CLI_COORD_UU, MAX_CLI_COORD_UU)?,
        parse_bounded(1, "y", -MAX_CLI_COORD_UU, MAX_CLI_COORD_UU)?,
        parse_bounded(2, "z", -MAX_CLI_COORD_UU, MAX_CLI_COORD_UU)?,
        parse_bounded(3, "pitch_deg", -90.0, 90.0)?,
        parse_bounded(4, "yaw_deg", -360.0, 360.0)?,
        parse_bounded(5, "roll_deg", -360.0, 360.0)?,
    ])
}

fn parse_camera_u16(text: &str) -> Result<([f32; 3], [u16; 3]), String> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != 6 {
        return Err(format!(
            "--camera-u16 needs 6 comma-separated values (x,y,z,pitch_u16,yaw_u16,roll_u16), got {}",
            parts.len()
        ));
    }
    let parse_coord = |idx: usize, label: &str| -> Result<f32, String> {
        let raw = parts
            .get(idx)
            .copied()
            .ok_or_else(|| format!("--camera-u16 missing {label}"))?;
        let val = raw
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite() && v.abs() <= MAX_CLI_COORD_UU)
            .ok_or_else(|| {
                format!(
                    "--camera-u16 {label} must be a finite coordinate in -{MAX_CLI_COORD_UU}..={MAX_CLI_COORD_UU}, not {raw:?}"
                )
            })?;
        Ok(val as f32)
    };
    let parse_u16 = |idx: usize, label: &str| -> Result<u16, String> {
        let raw = parts
            .get(idx)
            .copied()
            .ok_or_else(|| format!("--camera-u16 missing {label}"))?;
        if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!(
                "--camera-u16 {label} must be an integer in 0..=65535, not {raw:?}"
            ));
        }
        raw.parse::<u16>().map_err(|_| {
            format!("--camera-u16 {label} must be an integer in 0..=65535, not {raw:?}")
        })
    };
    Ok((
        [
            parse_coord(0, "x")?,
            parse_coord(1, "y")?,
            parse_coord(2, "z")?,
        ],
        [
            parse_u16(3, "pitch_u16")?,
            parse_u16(4, "yaw_u16")?,
            parse_u16(5, "roll_u16")?,
        ],
    ))
}

/// Parses the arguments after the program name. The error is a one-line reason; print [`USAGE`] after it.
pub fn parse(args: &[OsString]) -> Result<Command, String> {
    parse_full(args).map(|parsed| parsed.command)
}

/// Parses the arguments after the program name and also returns live-tune and exact-camera launch
/// overrides (`--live-tune`, `--live-tune-file`, `--camera`, `--camera-u16`; Wave 7 Lane W7-5).
pub fn parse_full(args: &[OsString]) -> Result<ParsedArgs, String> {
    let mut game: Option<PathBuf> = None;
    let mut window = false;
    let mut frames: Option<u32> = None;
    let mut time_limit: Option<u32> = None;
    let mut no_vsync = false;
    let mut probe = false;
    let mut walk = false;
    let mut map: Option<String> = None;
    let mut size: Option<(u32, u32)> = None;
    let mut screenshot: Option<PathBuf> = None;
    let mut play = false;
    let mut play_script: Option<PathBuf> = None;
    let mut weapon: Option<PathBuf> = None;
    let mut roll_guns: Vec<String> = Vec::new();
    let mut arms: Option<PathBuf> = None;
    let mut pawns: Vec<PawnArg> = Vec::new();
    let mut no_world = false;
    let mut world_pawns: Vec<PathBuf> = Vec::new();
    let mut ui_swfs: Vec<PathBuf> = Vec::new();
    let mut no_ui = false;
    let mut fov_deg: Option<f64> = None;
    let mut save_slot: Option<u32> = None;
    let mut import_bl2_save: Option<PathBuf> = None;
    let mut front_end = false;
    let mut skip_intro = false;
    let mut live_tune_flag = false;
    let mut live_tune_file: Option<PathBuf> = None;
    let mut camera: Option<[f32; 6]> = None;
    let mut camera_u16: Option<([f32; 3], [u16; 3])> = None;
    let mut slice_gate = false;
    let mut cooked: Option<PathBuf> = None;
    let mut windowed = false;
    let mut past_errors = false;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        let Some(flag) = arg.to_str() else {
            return Err(format!("unknown argument {}", arg.to_string_lossy()));
        };
        match flag {
            "--game" => {
                let path = it.next().ok_or("--game needs a folder")?;
                if game.replace(PathBuf::from(path)).is_some() {
                    return Err("--game given twice".into());
                }
            }
            "--frames" | "--time-limit" => {
                let text = it.next().ok_or_else(|| format!("{flag} needs a number"))?;
                let count = text
                    .to_str()
                    .and_then(parse_strict_u32)
                    .filter(|&n| n > 0)
                    .ok_or_else(|| format!("{flag} needs a positive whole number, not {}", text.to_string_lossy()))?;
                if flag == "--time-limit" && count > MAX_TIME_LIMIT_SECS {
                    return Err(format!(
                        "--time-limit exceeds {MAX_TIME_LIMIT_SECS} seconds, not {count}"
                    ));
                }
                let slot = if flag == "--frames" { &mut frames } else { &mut time_limit };
                if slot.replace(count).is_some() {
                    return Err(format!("{flag} given twice"));
                }
            }
            "--map" => {
                let name = it.next().and_then(|n| n.to_str()).ok_or("--map needs a package name")?;
                if name.trim().is_empty() {
                    return Err("--map needs a non-empty package name".into());
                }
                if map.replace(name.to_string()).is_some() {
                    return Err("--map given twice".into());
                }
            }
            "--size" => {
                let text = it.next().ok_or("--size needs WxH")?;
                let parsed = text
                    .to_str()
                    .and_then(parse_size)
                    .ok_or_else(|| format!("--size needs WxH in pixels, not {}", text.to_string_lossy()))?;
                if size.replace(parsed).is_some() {
                    return Err("--size given twice".into());
                }
            }
            "--screenshot" => {
                let path = it.next().ok_or("--screenshot needs a file")?;
                if screenshot.replace(PathBuf::from(path)).is_some() {
                    return Err("--screenshot given twice".into());
                }
            }
            "--play-script" => {
                let path = it.next().ok_or("--play-script needs a file")?;
                if play_script.replace(PathBuf::from(path)).is_some() {
                    return Err("--play-script given twice".into());
                }
            }
            "--weapon" => {
                let path = it.next().ok_or("--weapon needs a file")?;
                if weapon.replace(PathBuf::from(path)).is_some() {
                    return Err("--weapon given twice".into());
                }
            }
            "--roll-gun" => {
                let raw = it.next().ok_or("--roll-gun needs a weapon balance query")?;
                let text = raw
                    .to_str()
                    .ok_or("--roll-gun query must be valid UTF-8")?;
                if text.trim().is_empty() {
                    return Err("--roll-gun query must not be empty".into());
                }
                for entry in text.split(',') {
                    let trimmed = entry.trim();
                    if trimmed.is_empty() {
                        return Err("--roll-gun contains an empty query".into());
                    }
                    roll_guns.push(trimmed.to_string());
                }
            }
            "--pawn" => {
                let mut next = |what: &str| {
                    it.next()
                        .and_then(|a| a.to_str())
                        .map(str::to_string)
                        .ok_or_else(|| format!("--pawn needs NAME DIR X Y Z YAW (missing {what})"))
                };
                let kind = next("NAME")?;
                let dir = PathBuf::from(next("DIR")?);
                let mut number = |what: &str| -> Result<f64, String> {
                    let text = next(what)?;
                    text.parse::<f64>()
                        .ok()
                        .filter(|v| v.is_finite() && v.abs() <= MAX_CLI_COORD_UU)
                        .ok_or_else(|| format!("--pawn {what} must be a finite number, not {text}"))
                };
                let (x, y, z, yaw) = (number("X")?, number("Y")?, number("Z")?, number("YAW")?);
                // Checked: each is finite and within 1e7 uu, so the f64-to-f32 `as` rounds and stays finite.
                let location = [x as f32, y as f32, z as f32];
                pawns.push(PawnArg { kind, dir, location, yaw_degrees: yaw });
            }
            "--arms" => {
                let path = it.next().ok_or("--arms needs a folder")?;
                if arms.replace(PathBuf::from(path)).is_some() {
                    return Err("--arms given twice".into());
                }
            }
            "--world-pawns" => world_pawns.push(PathBuf::from(it.next().ok_or("--world-pawns needs a folder")?)),
            "--ui-swf" => ui_swfs.push(PathBuf::from(it.next().ok_or("--ui-swf needs a file")?)),
            "--fov" => {
                let text = it.next().ok_or("--fov needs a horizontal FOV angle in degrees (60..=120)")?;
                let raw = text
                    .to_str()
                    .and_then(|t| t.parse::<f64>().ok())
                    .ok_or_else(|| {
                        format!(
                            "--fov needs a finite number in {}..={}, not {}",
                            crate::play::MIN_FOV_DEG,
                            crate::play::MAX_FOV_DEG,
                            text.to_string_lossy()
                        )
                    })?;
                let parsed = validate_fov_deg(raw)?;
                if fov_deg.replace(parsed).is_some() {
                    return Err("--fov given twice".into());
                }
            }
            "--cooked" => {
                let path = it.next().ok_or("--cooked needs a folder")?;
                if cooked.replace(PathBuf::from(path)).is_some() {
                    return Err("--cooked given twice".into());
                }
            }
            "--save-slot" => {
                let text = it.next().ok_or("--save-slot needs a non-negative slot number")?;
                let parsed = text
                    .to_str()
                    .and_then(parse_strict_u32)
                    .ok_or_else(|| {
                        format!(
                            "--save-slot needs a non-negative whole number, not {}",
                            text.to_string_lossy()
                        )
                    })?;
                if save_slot.replace(parsed).is_some() {
                    return Err("--save-slot given twice".into());
                }
            }
            "--import-bl2-save" => {
                let path = it.next().ok_or("--import-bl2-save needs a .sav file")?;
                if path.is_empty() {
                    return Err("--import-bl2-save needs a non-empty file path".into());
                }
                if import_bl2_save.replace(PathBuf::from(path)).is_some() {
                    return Err("--import-bl2-save given twice".into());
                }
            }
            "--front-end" => front_end = set_once(front_end, "--front-end")?,
            "--skip-intro" => skip_intro = set_once(skip_intro, "--skip-intro")?,
            "--live-tune" => live_tune_flag = set_once(live_tune_flag, "--live-tune")?,
            "--live-tune-file" => {
                let path = it.next().ok_or("--live-tune-file needs a file path")?;
                if path.is_empty()
                    || path.to_str().is_some_and(|s| s.trim().is_empty())
                {
                    return Err("--live-tune-file needs a non-empty file path".into());
                }
                if live_tune_file.replace(PathBuf::from(path)).is_some() {
                    return Err("--live-tune-file given twice".into());
                }
            }
            "--camera" => {
                let raw = it
                    .next()
                    .ok_or("--camera needs x,y,z,pitch_deg,yaw_deg,roll_deg")?;
                let text = raw
                    .to_str()
                    .ok_or("--camera value must be valid UTF-8")?;
                let parsed = parse_camera_deg(text)?;
                if camera.replace(parsed).is_some() {
                    return Err("--camera given twice".into());
                }
            }
            "--camera-u16" => {
                let raw = it
                    .next()
                    .ok_or("--camera-u16 needs x,y,z,pitch_u16,yaw_u16,roll_u16")?;
                let text = raw
                    .to_str()
                    .ok_or("--camera-u16 value must be valid UTF-8")?;
                let parsed = parse_camera_u16(text)?;
                if camera_u16.replace(parsed).is_some() {
                    return Err("--camera-u16 given twice".into());
                }
            }
            "--slice-gate" => slice_gate = set_once(slice_gate, "--slice-gate")?,
            "--windowed" => windowed = set_once(windowed, "--windowed")?,
            "--past-errors" => past_errors = set_once(past_errors, "--past-errors")?,
            "--no-world" => no_world = set_once(no_world, "--no-world")?,
            "--no-ui" => no_ui = set_once(no_ui, "--no-ui")?,
            "--play" => play = set_once(play, "--play")?,
            "--window" => window = set_once(window, "--window")?,
            "--no-vsync" => no_vsync = set_once(no_vsync, "--no-vsync")?,
            "--headless-probe" => probe = set_once(probe, "--headless-probe")?,
            "--walk" => walk = set_once(walk, "--walk")?,
            other => return Err(format!("unknown argument {other}")),
        }
    }
    if weapon.is_some() && !(play || play_script.is_some()) {
        return Err("--weapon needs --play or --play-script".into());
    }
    if !roll_guns.is_empty() && !(play || play_script.is_some()) {
        return Err("--roll-gun needs --play or --play-script".into());
    }
    if (arms.is_some() || !pawns.is_empty()) && !play {
        return Err("--arms and --pawn need --play".into());
    }
    if no_world && !(play || play_script.is_some()) {
        return Err("--no-world needs --play or --play-script".into());
    }
    if !world_pawns.is_empty() && (!play || no_world) {
        return Err("--world-pawns needs --play on the world (not with --no-world)".into());
    }
    if !ui_swfs.is_empty() && !(play || play_script.is_some() || slice_gate) {
        return Err("--ui-swf needs --play, --play-script or --slice-gate".into());
    }
    if no_ui && !play {
        return Err("--no-ui needs --play".into());
    }
    if no_ui && !ui_swfs.is_empty() {
        return Err("--no-ui and --ui-swf exclude each other".into());
    }
    if fov_deg.is_some() && !play {
        return Err("--fov needs --play".into());
    }
    if save_slot.is_some() && !play {
        return Err("--save-slot needs --play".into());
    }
    if import_bl2_save.is_some() && !(play || play_script.is_some()) {
        return Err("--import-bl2-save needs --play or --play-script".into());
    }
    if front_end && !play {
        return Err("--front-end needs --play".into());
    }
    let live_tune = live_tune_file.or_else(|| {
        live_tune_flag.then(|| PathBuf::from(crate::live_tune::DEFAULT_LIVE_TUNE_PATH))
    });
    let has_camera = camera.is_some() || camera_u16.is_some();
    if camera.is_some() && camera_u16.is_some() {
        return Err("--camera and --camera-u16 exclude each other".into());
    }
    if live_tune.is_some() && !play {
        return Err("--live-tune and --live-tune-file need --play".into());
    }
    if has_camera && !(play || (map.is_some() && (window || frames.is_some()))) {
        return Err("--camera and --camera-u16 need --play or --map with --window/--frames".into());
    }
    if skip_intro && !play {
        return Err("--skip-intro needs --play".into());
    }
    if !slice_gate && (cooked.is_some() || windowed || past_errors) {
        return Err("--cooked, --windowed and --past-errors need --slice-gate".into());
    }
    let implicit_front_end_map = play && map.is_none();
    if map.is_none()
        && !implicit_front_end_map
        && (screenshot.is_some() || (size.is_some() && !slice_gate))
    {
        return Err("--size and --screenshot need --map".into());
    }
    if probe {
        if game.is_some()
            || cooked.is_some()
            || window
            || frames.is_some()
            || time_limit.is_some()
            || no_vsync
            || walk
            || map.is_some()
            || play
            || play_script.is_some()
            || !roll_guns.is_empty()
            || slice_gate
            || windowed
            || past_errors
            || fov_deg.is_some()
            || save_slot.is_some()
            || import_bl2_save.is_some()
            || front_end
            || skip_intro
            || live_tune.is_some()
            || has_camera
        {
            return Err("--headless-probe takes no other argument".into());
        }
        return Ok(ParsedArgs {
            command: Command::HeadlessProbe,
            live_tune: None,
            camera: None,
            camera_u16: None,
        });
    }
    if slice_gate {
        if window
            || frames.is_some()
            || time_limit.is_some()
            || walk
            || map.is_some()
            || play
            || play_script.is_some()
            || weapon.is_some()
            || !roll_guns.is_empty()
            || arms.is_some()
            || !pawns.is_empty()
            || no_world
            || !world_pawns.is_empty()
            || screenshot.is_some()
            || fov_deg.is_some()
            || save_slot.is_some()
            || import_bl2_save.is_some()
            || front_end
            || skip_intro
            || live_tune.is_some()
            || has_camera
        {
            return Err("--slice-gate takes only --cooked/--game, --windowed, --past-errors, --ui-swf, --size and --no-vsync".into());
        }
        if game.is_some() && cooked.is_some() {
            return Err("--game and --cooked exclude each other".into());
        }
        if !windowed && (no_vsync || size.is_some()) {
            return Err("--no-vsync and --size with --slice-gate need --windowed".into());
        }
        return Ok(ParsedArgs {
            command: Command::SliceGate {
                game,
                cooked,
                windowed,
                past_errors,
                ui_swfs,
                vsync: !no_vsync,
                size,
            },
            live_tune: None,
            camera: None,
            camera_u16: None,
        });
    }
    let game = game.ok_or("--game is required")?;
    if walk {
        if window
            || frames.is_some()
            || time_limit.is_some()
            || no_vsync
            || map.is_some()
            || play
            || play_script.is_some()
            || live_tune.is_some()
            || has_camera
        {
            return Err("--walk takes only --game".into());
        }
        return Ok(ParsedArgs {
            command: Command::Walk { game },
            live_tune: None,
            camera: None,
            camera_u16: None,
        });
    }
    if play || play_script.is_some() {
        let unified_default_boot =
            play && map.is_none() && !front_end && import_bl2_save.is_none();
        let effective_front_end =
            front_end || (play && map.is_none() && import_bl2_save.is_none());
        let effective_save_slot = save_slot.or_else(|| {
            (unified_default_boot && play_script.is_none() && screenshot.is_none())
                .then_some(DEFAULT_UNIFIED_SAVE_SLOT)
        });
        let map = map
            .or_else(|| {
                if play {
                    Some(if effective_front_end {
                        crate::pause_movie::FRONT_END_MENU_MAP_NAME.to_string()
                    } else {
                        crate::pause_movie::DEFAULT_LIVE_PLAY_MAP_NAME.to_string()
                    })
                } else {
                    None
                }
            })
            .ok_or("--play-script without --play needs --map")?;
        if window || frames.is_some() || time_limit.is_some() {
            return Err("--play runs until it is closed or its script ends: no --window, --frames or --time-limit".into());
        }
        if play {
            return Ok(ParsedArgs {
                command: Command::Play {
                    game,
                    map,
                    script: play_script,
                    vsync: !no_vsync,
                    size,
                    screenshot,
                    weapon,
                    roll_guns,
                    arms,
                    pawns,
                    world: !no_world,
                    world_pawns,
                    ui_swfs,
                    no_ui,
                    fov_deg: fov_deg.unwrap_or(crate::play::PLAY_DEFAULT_FOV_DEG),
                    save_slot: effective_save_slot,
                    import_bl2_save,
                    front_end: effective_front_end,
                    skip_intro,
                },
                live_tune,
                camera,
                camera_u16,
            });
        }
        if no_vsync || size.is_some() || screenshot.is_some() {
            return Err("--play-script without --play opens no window: no --no-vsync, --size or --screenshot".into());
        }
        let script = play_script.ok_or("--play-script needs a file")?;
        return Ok(ParsedArgs {
            command: Command::PlayHeadless {
                game,
                map,
                script,
                weapon,
                roll_guns,
                world: !no_world,
                ui_swfs,
                save_slot,
                import_bl2_save,
                front_end,
            },
            live_tune: None,
            camera: None,
            camera_u16: None,
        });
    }
    if window && frames.is_some() {
        return Err("--window and --frames exclude each other".into());
    }
    if time_limit.is_some() && frames.is_none() {
        return Err("--time-limit needs --frames".into());
    }
    if let Some(map) = map {
        if !(window || frames.is_some()) {
            return Err("--map needs --window or --frames".into());
        }
        if screenshot.is_some() && frames.is_some_and(|n| n < SCREENSHOT_FRAME) {
            return Err(format!(
                "--screenshot is taken on frame {SCREENSHOT_FRAME}: --frames must be at least that"
            ));
        }
        return Ok(ParsedArgs {
            command: Command::Scene {
                game,
                map,
                frames,
                vsync: !no_vsync,
                time_limit,
                size,
                screenshot,
            },
            live_tune: None,
            camera,
            camera_u16,
        });
    }
    if window || frames.is_some() {
        return Ok(ParsedArgs {
            command: Command::Window { game, frames, vsync: !no_vsync, time_limit },
            live_tune: None,
            camera: None,
            camera_u16: None,
        });
    }
    if no_vsync {
        return Err("--no-vsync needs --window or --frames".into());
    }
    Ok(ParsedArgs {
        command: Command::Check { game },
        live_tune: None,
        camera: None,
        camera_u16: None,
    })
}

/// The presented frame a `--screenshot` is taken on (lane H2): a `--frames` run must present at least this many (the
/// shot is written as that frame is presented, before the run counts its frames and stops).
pub const SCREENSHOT_FRAME: u32 = 30;

fn set_once(already: bool, flag: &str) -> Result<bool, String> {
    if already { Err(format!("{flag} given twice")) } else { Ok(true) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(args: &[&str]) -> Result<Command, String> {
        parse(&args.iter().map(OsString::from).collect::<Vec<_>>())
    }

    #[test]
    fn the_install_check_is_unchanged() {
        assert_eq!(p(&["--game", "X"]), Ok(Command::Check { game: "X".into() }));
    }

    #[test]
    fn window_and_frames() {
        assert_eq!(
            p(&["--game", "X", "--window"]),
            Ok(Command::Window { game: "X".into(), frames: None, vsync: true, time_limit: None })
        );
        assert_eq!(
            p(&["--frames", "300", "--game", "X", "--no-vsync"]),
            Ok(Command::Window { game: "X".into(), frames: Some(300), vsync: false, time_limit: None })
        );
        assert_eq!(
            p(&["--game", "X", "--frames", "300", "--time-limit", "15"]),
            Ok(Command::Window { game: "X".into(), frames: Some(300), vsync: true, time_limit: Some(15) })
        );
    }

    #[test]
    fn the_walk_takes_only_the_game() {
        assert_eq!(p(&["--game", "X", "--walk"]), Ok(Command::Walk { game: "X".into() }));
        assert_eq!(p(&["--walk", "--game", "X"]), Ok(Command::Walk { game: "X".into() }));
        for bad in [
            &["--walk"][..],
            &["--game", "X", "--walk", "--window"],
            &["--game", "X", "--walk", "--frames", "5"],
            &["--game", "X", "--walk", "--no-vsync"],
            &["--game", "X", "--walk", "--walk"],
            &["--headless-probe", "--walk"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn the_probe_stands_alone() {
        assert_eq!(p(&["--headless-probe"]), Ok(Command::HeadlessProbe));
        assert!(p(&["--headless-probe", "--game", "X"]).is_err());
    }

    #[test]
    fn a_scene_run_names_its_map() {
        assert_eq!(
            p(&["--game", "X", "--frames", "60", "--map", "Test_P", "--size", "1920x1080", "--screenshot", "a.png"]),
            Ok(Command::Scene {
                game: "X".into(),
                map: "Test_P".into(),
                frames: Some(60),
                vsync: true,
                time_limit: None,
                size: Some((1920, 1080)),
                screenshot: Some("a.png".into()),
            })
        );
        for bad in [
            &["--game", "X", "--map", "Test_P"][..],
            &["--game", "X", "--window", "--size", "10x10"],
            &["--game", "X", "--window", "--map", "A", "--map", "B"],
            &["--game", "X", "--window", "--map", "A", "--size", "0x10"],
            &["--game", "X", "--window", "--map", "A", "--size", "wide"],
            &["--headless-probe", "--map", "A"],
            &["--game", "X", "--frames", "29", "--map", "A", "--screenshot", "a.png"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        // The shot is taken on frame 30, so 30 frames are enough (H2-DRAW review r2).
        assert!(p(&["--game", "X", "--frames", "30", "--map", "A", "--screenshot", "a.png"]).is_ok());
    }

    #[test]
    fn play_needs_a_map_and_runs_with_or_without_a_window() {
        assert_eq!(
            p(&["--game", "X", "--map", "Sanctuary", "--play"]),
            Ok(Command::Play {
                game: "X".into(),
                map: "Sanctuary".into(),
                script: None,
                vsync: true,
                size: None,
                screenshot: None,
                weapon: None,
                roll_guns: Vec::new(),
                arms: None,
                pawns: Vec::new(),
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
                skip_intro: false,
            })
        );
        assert_eq!(
            p(&["--game", "X", "--map", "S", "--play", "--play-script", "w.txt", "--size", "1280x720", "--screenshot", "a.png", "--no-vsync"]),
            Ok(Command::Play {
                game: "X".into(),
                map: "S".into(),
                script: Some("w.txt".into()),
                vsync: false,
                size: Some((1280, 720)),
                screenshot: Some("a.png".into()),
                weapon: None,
                roll_guns: Vec::new(),
                arms: None,
                pawns: Vec::new(),
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
                skip_intro: false,
            })
        );
        assert_eq!(
            p(&["--game", "X", "--map", "S", "--play", "--arms", "exports"]),
            Ok(Command::Play {
                game: "X".into(),
                map: "S".into(),
                script: None,
                vsync: true,
                size: None,
                screenshot: None,
                weapon: None,
                roll_guns: Vec::new(),
                arms: Some("exports".into()),
                pawns: Vec::new(),
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
                skip_intro: false,
            })
        );
        assert_eq!(
            p(&["--game", "X", "--map", "S", "--play-script", "w.txt"]),
            Ok(Command::PlayHeadless {
                game: "X".into(),
                map: "S".into(),
                script: "w.txt".into(),
                weapon: None,
                roll_guns: Vec::new(),
                world: true,
                ui_swfs: Vec::new(),
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
            })
        );
        assert_eq!(
            p(&["--game", "X", "--map", "S", "--play-script", "w.txt", "--weapon", "gun.txt", "--ui-swf", "hud.swf"]),
            Ok(Command::PlayHeadless {
                game: "X".into(),
                map: "S".into(),
                script: "w.txt".into(),
                weapon: Some("gun.txt".into()),
                roll_guns: Vec::new(),
                world: true,
                ui_swfs: vec!["hud.swf".into()],
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
            })
        );
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--weapon", "gun.txt", "--ui-swf", "a.swf", "--ui-swf", "b.gfx"]),
            Ok(Command::Play { weapon: Some(_), ref ui_swfs, .. }) if ui_swfs.len() == 2
        ));
        for bad in [
            &["--game", "X", "--weapon", "gun.txt"][..],
            &["--game", "X", "--map", "S", "--window", "--weapon", "gun.txt"],
            &["--game", "X", "--map", "S", "--play", "--weapon", "a", "--weapon", "b"],
            &["--game", "X", "--map", "S", "--play", "--weapon"],
            &["--game", "X", "--ui-swf", "hud.swf"],
            &["--game", "X", "--map", "S", "--play", "--ui-swf"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        assert_eq!(
            p(&["--game", "X", "--map", "S", "--play", "--pawn", "bullymong", "d", "1", "-2", "3.5", "225", "--pawn",
                "maya", "e", "0", "0", "0", "0"]),
            Ok(Command::Play {
                game: "X".into(),
                map: "S".into(),
                script: None,
                vsync: true,
                size: None,
                screenshot: None,
                weapon: None,
                roll_guns: Vec::new(),
                arms: None,
                pawns: vec![
                    PawnArg { kind: "bullymong".into(), dir: "d".into(), location: [1.0, -2.0, 3.5], yaw_degrees: 225.0 },
                    PawnArg { kind: "maya".into(), dir: "e".into(), location: [0.0; 3], yaw_degrees: 0.0 },
                ],
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: None,
                import_bl2_save: None,
                front_end: false,
                skip_intro: false,
            })
        );
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--no-ui"]),
            Ok(Command::Play { no_ui: true, fov_deg, .. }) if (fov_deg - 90.0).abs() < 1e-12
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--fov", "110"]),
            Ok(Command::Play { fov_deg, .. }) if (fov_deg - 110.0).abs() < 1e-12
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--fov", "60"]),
            Ok(Command::Play { fov_deg, .. }) if (fov_deg - 60.0).abs() < 1e-12
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--fov", "120"]),
            Ok(Command::Play { fov_deg, .. }) if (fov_deg - 120.0).abs() < 1e-12
        ));
        for bad in [
            &["--game", "X", "--fov", "90"][..],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--fov", "90"],
            &["--game", "X", "--map", "S", "--window", "--fov", "90"],
            &["--slice-gate", "--fov", "90"],
            &["--headless-probe", "--fov", "90"],
            &["--game", "X", "--map", "S", "--play", "--fov"],
            &["--game", "X", "--map", "S", "--play", "--fov", "wide"],
            &["--game", "X", "--map", "S", "--play", "--fov", "nan"],
            &["--game", "X", "--map", "S", "--play", "--fov", "inf"],
            &["--game", "X", "--map", "S", "--play", "--fov", "59.9"],
            &["--game", "X", "--map", "S", "--play", "--fov", "120.1"],
            &["--game", "X", "--map", "S", "--play", "--fov", "-90"],
            &["--game", "X", "--map", "S", "--play", "--fov", "90", "--fov", "100"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        for bad in [
            &["--game", "X", "--no-ui"][..],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--no-ui"],
            &["--game", "X", "--map", "S", "--play", "--no-ui", "--no-ui"],
            &["--game", "X", "--map", "S", "--play", "--no-ui", "--ui-swf", "a.swf"],
            &["--slice-gate", "--no-ui"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        // Lane H-WORLD: the world is on unless --no-world; --world-pawns needs --play on the world.
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play-script", "w.txt", "--no-world"]),
            Ok(Command::PlayHeadless { world: false, .. })
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--world-pawns", "a", "--world-pawns", "b"]),
            Ok(Command::Play { world: true, ref world_pawns, .. }) if world_pawns.len() == 2
        ));
        for bad in [
            &["--game", "X", "--map", "S", "--play", "--no-world", "--world-pawns", "a"][..],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--world-pawns", "a"],
            &["--game", "X", "--map", "S", "--play", "--world-pawns"],
            &["--game", "X", "--map", "S", "--play", "--no-world", "--no-world"],
            &["--game", "X", "--map", "S", "--window", "--no-world"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        assert!(matches!(
            p(&["--game", "X", "--map", "S", "--play", "--save-slot", "2", "--front-end"]),
            Ok(Command::Play { save_slot: Some(2), front_end: true, .. })
        ));
        for bad in [
            &["--game", "X", "--save-slot", "1"][..],
            &["--game", "X", "--map", "S", "--window", "--save-slot", "1"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--save-slot", "0"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--front-end"],
            &["--game", "X", "--map", "S", "--play", "--save-slot"],
            &["--game", "X", "--map", "S", "--play", "--save-slot", "-1"],
            &["--game", "X", "--map", "S", "--play", "--save-slot", "abc"],
            &["--game", "X", "--map", "S", "--play", "--save-slot", "1", "--save-slot", "2"],
            &["--slice-gate", "--save-slot", "1"],
            &["--headless-probe", "--save-slot", "1"],
            &["--game", "X", "--front-end"],
            &["--game", "X", "--map", "S", "--window", "--front-end"],
            &["--game", "X", "--map", "S", "--play", "--front-end", "--front-end"],
            &["--slice-gate", "--front-end"],
            &["--headless-probe", "--front-end"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
        for bad in [
            &["--game", "X", "--play-script", "w.txt"][..],
            &["--game", "X", "--map", "S", "--play", "--window"],
            &["--game", "X", "--map", "S", "--play", "--frames", "60"],
            &["--game", "X", "--map", "S", "--play", "--play"],
            &["--game", "X", "--map", "S", "--play-script", "a", "--play-script", "b"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--size", "10x10"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--no-vsync"],
            &["--game", "X", "--walk", "--play"],
            &["--headless-probe", "--play"],
            &["--game", "X", "--map", "S", "--play-script"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--arms", "e"],
            &["--game", "X", "--map", "S", "--play", "--arms", "a", "--arms", "b"],
            &["--game", "X", "--map", "S", "--play", "--arms"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--pawn", "maya", "e", "0", "0", "0", "0"],
            &["--game", "X", "--map", "S", "--play", "--pawn", "maya", "e", "0", "0", "0"],
            &["--game", "X", "--map", "S", "--play", "--pawn", "maya", "e", "0", "nan", "0", "0"],
            &["--game", "X", "--map", "S", "--play", "--pawn", "maya", "e", "0", "0", "1e9", "0"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn roll_gun_parses_single_repeatable_comma_separated_and_rejects_empty() {
        assert!(matches!(
            p(&["--game", "X", "--map", "Sanctuary", "--play", "--roll-gun", "SynthAlpha"]),
            Ok(Command::Play { ref roll_guns, .. }) if roll_guns == &["SynthAlpha"]
        ));
        assert!(matches!(
            p(&[
                "--game", "X", "--map", "Sanctuary", "--play",
                "--roll-gun", "SynthAlpha",
                "--roll-gun", "SynthBeta",
                "--roll-gun", "SynthGamma",
                "--roll-gun", "SynthDelta",
            ]),
            Ok(Command::Play { ref roll_guns, .. })
                if roll_guns == &["SynthAlpha", "SynthBeta", "SynthGamma", "SynthDelta"]
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "Sanctuary", "--play", "--roll-gun", " SynthAlpha , SynthBeta "]),
            Ok(Command::Play { ref roll_guns, .. }) if roll_guns == &["SynthAlpha", "SynthBeta"]
        ));
        assert!(matches!(
            p(&[
                "--game", "X", "--map", "S", "--play-script", "w.txt",
                "--weapon", "gun.txt",
                "--roll-gun", "SynthGamma,SynthDelta",
            ]),
            Ok(Command::PlayHeadless { weapon: Some(_), ref roll_guns, .. })
                if roll_guns == &["SynthGamma", "SynthDelta"]
        ));
        for bad in [
            &["--game", "X", "--map", "S", "--play", "--roll-gun"][..],
            &["--game", "X", "--map", "S", "--play", "--roll-gun", ""],
            &["--game", "X", "--map", "S", "--play", "--roll-gun", "   "],
            &["--game", "X", "--map", "S", "--play", "--roll-gun", "SynthAlpha,"],
            &["--game", "X", "--map", "S", "--play", "--roll-gun", ",SynthBeta"],
            &["--game", "X", "--map", "S", "--play", "--roll-gun", "SynthAlpha,,SynthBeta"],
            &["--game", "X", "--roll-gun", "SynthAlpha"],
            &["--game", "X", "--map", "S", "--window", "--roll-gun", "SynthAlpha"],
            &["--game", "X", "--walk", "--roll-gun", "SynthAlpha"],
            &["--slice-gate", "--roll-gun", "SynthAlpha"],
            &["--headless-probe", "--roll-gun", "SynthAlpha"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn front_end_play_defaults_map_to_menumap_and_honors_explicit_map() {
        assert_eq!(
            p(&["--game", "X", "--play", "--front-end"]),
            Ok(Command::Play {
                game: "X".into(),
                map: crate::pause_movie::FRONT_END_MENU_MAP_NAME.into(),
                script: None,
                vsync: true,
                size: None,
                screenshot: None,
                weapon: None,
                roll_guns: Vec::new(),
                arms: None,
                pawns: Vec::new(),
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: None,
                import_bl2_save: None,
                front_end: true,
                skip_intro: false,
            })
        );
        assert!(matches!(
            p(&[
                "--game", "X", "--play", "--front-end", "--size", "1280x720", "--screenshot",
                "menu.png",
            ]),
            Ok(Command::Play { ref map, front_end: true, size: Some((1280, 720)), screenshot: Some(_), .. })
                if map == crate::pause_movie::FRONT_END_MENU_MAP_NAME
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "Sanctuary_P", "--play", "--front-end"]),
            Ok(Command::Play { ref map, front_end: true, save_slot: None, .. }) if map == "Sanctuary_P"
        ));
    }

    #[test]
    fn unified_default_play_boots_menumap_front_end_with_slot_one_and_preserves_explicit_map() {
        // Unified default boot (`ow-host --game <BL2> --play`): Menumap + front_end + save_slot 1.
        assert_eq!(
            p(&["--game", "X", "--play"]),
            Ok(Command::Play {
                game: "X".into(),
                map: crate::pause_movie::FRONT_END_MENU_MAP_NAME.into(),
                script: None,
                vsync: true,
                size: None,
                screenshot: None,
                weapon: None,
                roll_guns: Vec::new(),
                arms: None,
                pawns: Vec::new(),
                world: true,
                world_pawns: Vec::new(),
                ui_swfs: Vec::new(),
                no_ui: false,
                fov_deg: crate::play::PLAY_DEFAULT_FOV_DEG,
                save_slot: Some(DEFAULT_UNIFIED_SAVE_SLOT),
                import_bl2_save: None,
                front_end: true,
                skip_intro: false,
            })
        );
        // Optional window/render flags work without `--map` on unified boot.
        assert!(matches!(
            p(&["--game", "X", "--play", "--size", "1280x720", "--no-vsync", "--fov", "105"]),
            Ok(Command::Play {
                ref map,
                vsync: false,
                size: Some((1280, 720)),
                fov_deg,
                save_slot: Some(1),
                front_end: true,
                ..
            }) if map == crate::pause_movie::FRONT_END_MENU_MAP_NAME && (fov_deg - 105.0).abs() < 1e-12
        ));
        // Explicit `--save-slot` overrides the default slot 1.
        assert!(matches!(
            p(&["--game", "X", "--play", "--save-slot", "4"]),
            Ok(Command::Play { ref map, save_slot: Some(4), front_end: true, .. })
                if map == crate::pause_movie::FRONT_END_MENU_MAP_NAME
        ));
        // Automated `--screenshot` / `--play-script` runs stay stateless (no default slot 1).
        assert!(matches!(
            p(&["--game", "X", "--play", "--size", "1280x720", "--screenshot", "menu.png"]),
            Ok(Command::Play { ref map, save_slot: None, front_end: true, screenshot: Some(_), .. })
                if map == crate::pause_movie::FRONT_END_MENU_MAP_NAME
        ));
        assert!(matches!(
            p(&["--game", "X", "--play", "--play-script", "w.txt"]),
            Ok(Command::Play { ref map, save_slot: None, front_end: true, script: Some(_), .. })
                if map == crate::pause_movie::FRONT_END_MENU_MAP_NAME
        ));
        // Explicit `--map` stays 100% backwards-compatible: `front_end = false`, `save_slot = None`.
        assert!(matches!(
            p(&["--game", "X", "--map", "Sanctuary_P", "--play"]),
            Ok(Command::Play { ref map, save_slot: None, front_end: false, .. })
                if map == "Sanctuary_P"
        ));
        // Headless `--play-script` without `--play` still requires `--map`.
        assert!(p(&["--game", "X", "--play-script", "w.txt"]).is_err());
    }

    #[test]
    fn import_bl2_save_flag_parses_and_rejects_invalid_combinations() {
        assert!(matches!(
            p(&["--game", "X", "--play", "--import-bl2-save", "Save0001.sav"]),
            Ok(Command::Play {
                ref map,
                import_bl2_save: Some(ref path),
                front_end: false,
                save_slot: None,
                ..
            }) if map == crate::pause_movie::DEFAULT_LIVE_PLAY_MAP_NAME
                && path == &PathBuf::from("Save0001.sav")
        ));
        assert!(matches!(
            p(&[
                "--game", "X", "--map", "SouthernShelf_P", "--play",
                "--save-slot", "3", "--import-bl2-save", "my_save.sav",
            ]),
            Ok(Command::Play {
                ref map,
                save_slot: Some(3),
                import_bl2_save: Some(ref path),
                front_end: false,
                ..
            }) if map == "SouthernShelf_P" && path == &PathBuf::from("my_save.sav")
        ));
        assert!(matches!(
            p(&[
                "--game", "X", "--map", "Glacial_P", "--play-script", "walk.txt",
                "--import-bl2-save", "synth.sav",
            ]),
            Ok(Command::PlayHeadless {
                ref map,
                import_bl2_save: Some(ref path),
                ..
            }) if map == "Glacial_P" && path == &PathBuf::from("synth.sav")
        ));
        for bad in [
            &["--game", "X", "--import-bl2-save", "a.sav"][..],
            &["--game", "X", "--window", "--import-bl2-save", "a.sav"],
            &["--game", "X", "--walk", "--import-bl2-save", "a.sav"],
            &["--slice-gate", "--import-bl2-save", "a.sav"],
            &["--headless-probe", "--import-bl2-save", "a.sav"],
            &["--game", "X", "--play", "--import-bl2-save"],
            &["--game", "X", "--play", "--import-bl2-save", ""],
            &["--game", "X", "--play", "--import-bl2-save", "a.sav", "--import-bl2-save", "b.sav"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn skip_intro_flag_defaults_false_and_validates_combinations() {
        assert!(matches!(
            p(&["--game", "X", "--play"]),
            Ok(Command::Play { skip_intro: false, .. })
        ));
        assert!(matches!(
            p(&["--game", "X", "--play", "--skip-intro"]),
            Ok(Command::Play { skip_intro: true, .. })
        ));
        assert!(matches!(
            p(&["--game", "X", "--map", "Glacial_P", "--play", "--skip-intro"]),
            Ok(Command::Play { ref map, skip_intro: true, .. }) if map == "Glacial_P"
        ));
        for bad in [
            &["--game", "X", "--skip-intro"][..],
            &["--game", "X", "--window", "--skip-intro"],
            &["--game", "X", "--walk", "--skip-intro"],
            &["--slice-gate", "--skip-intro"],
            &["--headless-probe", "--skip-intro"],
            &["--game", "X", "--map", "Glacial_P", "--play-script", "w.txt", "--skip-intro"],
            &["--game", "X", "--play", "--skip-intro", "--skip-intro"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn live_tune_and_camera_cli_flags_parse_defaults_and_reject_invalid() {
        let pf = |args: &[&str]| {
            parse_full(&args.iter().map(OsString::from).collect::<Vec<_>>())
        };

        // `--live-tune` defaults to `local/live_tune.json`.
        let default_lt = pf(&["--game", "X", "--play", "--live-tune"]).expect("default live-tune");
        assert_eq!(
            default_lt.live_tune,
            Some(PathBuf::from(crate::live_tune::DEFAULT_LIVE_TUNE_PATH))
        );
        assert_eq!(default_lt.camera, None);
        assert_eq!(default_lt.camera_u16, None);
        assert!(matches!(default_lt.command, Command::Play { .. }));

        // `--live-tune-file` works standalone and overrides `--live-tune`.
        let custom_lt = pf(&[
            "--game",
            "X",
            "--map",
            "SynthArena_P",
            "--play",
            "--live-tune-file",
            "local/custom_tune.json",
        ])
        .expect("custom live-tune-file");
        assert_eq!(
            custom_lt.live_tune,
            Some(PathBuf::from("local/custom_tune.json"))
        );

        let both_lt = pf(&[
            "--game",
            "X",
            "--map",
            "SynthArena_P",
            "--play",
            "--live-tune",
            "--live-tune-file",
            "local/override_tune.json",
        ])
        .expect("live-tune + live-tune-file");
        assert_eq!(
            both_lt.live_tune,
            Some(PathBuf::from("local/override_tune.json"))
        );

        // `--camera` with `--play` and with `--map ... --frames`.
        let cam_play = pf(&[
            "--game",
            "X",
            "--map",
            "SynthArena_P",
            "--play",
            "--camera",
            "100.5, -200.25, 300, -12.5, 90, 0",
        ])
        .expect("play --camera");
        assert_eq!(cam_play.camera, Some([100.5, -200.25, 300.0, -12.5, 90.0, 0.0]));
        assert_eq!(cam_play.effective_camera_deg(), cam_play.camera);
        assert!(matches!(cam_play.command, Command::Play { .. }));

        let cam_scene = pf(&[
            "--game",
            "X",
            "--map",
            "SynthArena_P",
            "--frames",
            "60",
            "--camera",
            "10,20,30,0,180,0",
        ])
        .expect("scene --camera");
        assert_eq!(cam_scene.camera, Some([10.0, 20.0, 30.0, 0.0, 180.0, 0.0]));
        assert!(matches!(cam_scene.command, Command::Scene { .. }));

        // `--camera-u16` parses exact UE3 rotator units and converts via effective_camera_deg().
        let cam_u16 = pf(&[
            "--game",
            "X",
            "--map",
            "SynthArena_P",
            "--play",
            "--camera-u16",
            "50.0, -75.0, 120.0, 63714, 16384, 0",
        ])
        .expect("play --camera-u16");
        assert_eq!(
            cam_u16.camera_u16,
            Some(([50.0, -75.0, 120.0], [63714, 16384, 0]))
        );
        let eff = cam_u16.effective_camera_deg().expect("effective deg");
        assert_eq!([eff[0], eff[1], eff[2]], [50.0, -75.0, 120.0]);
        assert!(eff[3] < 0.0, "63714 wraps to negative signed pitch");
        assert!((eff[4] - 90.0).abs() < 1e-4);
        assert_eq!(eff[5], 0.0);

        // `parse()` stays 100% backwards-compatible and accepts the new flags too.
        assert!(matches!(
            p(&[
                "--game",
                "X",
                "--map",
                "SynthArena_P",
                "--play",
                "--live-tune",
                "--camera",
                "0,0,100,0,0,0",
            ]),
            Ok(Command::Play { ref map, .. }) if map == "SynthArena_P"
        ));

        for bad in [
            &["--game", "X", "--live-tune"][..],
            &["--game", "X", "--window", "--live-tune"],
            &["--game", "X", "--walk", "--live-tune"],
            &["--slice-gate", "--live-tune"],
            &["--headless-probe", "--live-tune"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--live-tune"],
            &["--game", "X", "--play", "--live-tune", "--live-tune"],
            &["--game", "X", "--play", "--live-tune-file"],
            &["--game", "X", "--play", "--live-tune-file", ""],
            &["--game", "X", "--play", "--live-tune-file", "   "],
            &["--game", "X", "--play", "--live-tune-file", "a.json", "--live-tune-file", "b.json"],
            &["--game", "X", "--camera", "0,0,0,0,0,0"],
            &["--game", "X", "--window", "--camera", "0,0,0,0,0,0"],
            &["--game", "X", "--walk", "--camera", "0,0,0,0,0,0"],
            &["--slice-gate", "--camera", "0,0,0,0,0,0"],
            &["--headless-probe", "--camera", "0,0,0,0,0,0"],
            &["--game", "X", "--map", "S", "--play-script", "w.txt", "--camera", "0,0,0,0,0,0"],
            &["--game", "X", "--play", "--camera"],
            &["--game", "X", "--play", "--camera", "0,0,0,0,0"],
            &["--game", "X", "--play", "--camera", "0,0,0,0,0,0,0"],
            &["--game", "X", "--play", "--camera", "nan,0,0,0,0,0"],
            &["--game", "X", "--play", "--camera", "0,inf,0,0,0,0"],
            &["--game", "X", "--play", "--camera", "0,0,0,95,0,0"],
            &["--game", "X", "--play", "--camera", "1e9,0,0,0,0,0"],
            &["--game", "X", "--play", "--camera", "0,0,0,0,0,0", "--camera", "1,1,1,0,0,0"],
            &["--game", "X", "--play", "--camera-u16"],
            &["--game", "X", "--play", "--camera-u16", "0,0,0,0,0"],
            &["--game", "X", "--play", "--camera-u16", "0,0,0,-1,0,0"],
            &["--game", "X", "--play", "--camera-u16", "0,0,0,65536,0,0"],
            &["--game", "X", "--play", "--camera-u16", "0,0,0,12.5,0,0"],
            &["--game", "X", "--play", "--camera-u16", "0,0,0,0,0,0", "--camera-u16", "1,1,1,0,0,0"],
            &["--game", "X", "--play", "--camera", "0,0,0,0,0,0", "--camera-u16", "0,0,0,0,0,0"],
        ] {
            assert!(pf(bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn bad_command_lines_are_refused() {
        for bad in [
            &[][..],
            &["--frames", "10"],
            &["--game"],
            &["--game", "X", "--frames"],
            &["--game", "X", "--frames", "0"],
            &["--game", "X", "--frames", "-3"],
            &["--game", "X", "--frames", "ten"],
            &["--game", "X", "--window", "--frames", "5"],
            &["--game", "X", "--no-vsync"],
            &["--game", "X", "--game", "Y"],
            &["--game", "X", "--window", "--window"],
            &["--game", "X", "--fast"],
            &["--game", "X", "--window", "--time-limit", "5"],
            &["--game", "X", "--frames", "5", "--time-limit", "0"],
            &["--game", "X", "--frames", "5", "--time-limit", "5", "--time-limit", "6"],
            &["--headless-probe", "--time-limit", "5"],
        ] {
            assert!(p(bad).is_err(), "{bad:?} was accepted");
        }
    }
}
