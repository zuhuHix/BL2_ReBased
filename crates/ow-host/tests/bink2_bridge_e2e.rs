//! Owner: lane G2-3 (`lane/g2-3-bink2-runtime-bridge`).
//! Synthetic wire-protocol / header / discovery / graceful-fallback tests plus an `#[ignore]`d
//! real-install E2E proof decoding live-action Bink 2 (`KB2j`) Angel VoG and 4K movies through
//! `ow-bink2-bridge.exe` + the player's installed `<BL2>/Binaries/Win32/bink2w32.dll`.
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use ow_host::angel_vog::AngelVogState;
use ow_host::bink_video::{
    BinkOpenError, BinkStream, BinkVideoOptions, MAX_BINK_DIM, MAX_BINK_FPS, MIN_BINK_FPS,
    OWB2_HEADER_BYTES, OWB2_HEADER_MAGIC, OWB2_PROTOCOL_VERSION, parse_bink2_header,
    parse_owb2_stream_header, resolve_bink_movie, resolve_bink1_movie, resolve_bink2_bridge_exe,
    resolve_bink2_bridge_exe_with_override, resolve_installed_bink2_dll,
};

fn synthetic_kb2_header(
    magic: [u8; 4],
    frames: u32,
    width: u32,
    height: u32,
    fps_num: u32,
    fps_den: u32,
    audio_tracks: u32,
) -> [u8; 44] {
    let mut buf = [0u8; 44];
    buf[0..4].copy_from_slice(&magic);
    buf[8..12].copy_from_slice(&frames.to_le_bytes());
    buf[20..24].copy_from_slice(&width.to_le_bytes());
    buf[24..28].copy_from_slice(&height.to_le_bytes());
    buf[28..32].copy_from_slice(&fps_num.to_le_bytes());
    buf[32..36].copy_from_slice(&fps_den.to_le_bytes());
    buf[40..44].copy_from_slice(&audio_tracks.to_le_bytes());
    buf
}

fn synthetic_owb2_header(
    magic: [u8; 4],
    version: u32,
    width: u32,
    height: u32,
    frame_count: u32,
    fps_num: u32,
    fps_den: u32,
) -> [u8; OWB2_HEADER_BYTES] {
    let mut buf = [0u8; OWB2_HEADER_BYTES];
    buf[0..4].copy_from_slice(&magic);
    buf[4..8].copy_from_slice(&version.to_le_bytes());
    buf[8..12].copy_from_slice(&width.to_le_bytes());
    buf[12..16].copy_from_slice(&height.to_le_bytes());
    buf[16..20].copy_from_slice(&frame_count.to_le_bytes());
    buf[20..24].copy_from_slice(&fps_num.to_le_bytes());
    buf[24..28].copy_from_slice(&fps_den.to_le_bytes());
    buf
}

fn temp_test_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ow-bink2-e2e-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("create temp test dir");
    dir
}

fn find_python_exe() -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    #[cfg(windows)]
    let names = ["python.exe", "python3.exe"];
    #[cfg(not(windows))]
    let names = ["python3", "python"];

    for name in names {
        for dir in std::env::split_paths(&path_var) {
            let candidate = dir.join(name);
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Source for a tiny dependency-free native mock OWB2 bridge binary.
/// Compiling this once with `rustc` eliminates Python interpreter cold-start latency
/// (which can exceed 10 s on heavily loaded Windows CI runners).
const MOCK_OWB2_RS: &str = r#"
use std::io::Write;
use std::time::Duration;

fn write_header(out: &mut impl Write, magic: &[u8; 4], ver: u32, w: u32, h: u32, n: u32, num: u32, den: u32) {
    let mut buf = [0u8; 28];
    buf[0..4].copy_from_slice(magic);
    buf[4..8].copy_from_slice(&ver.to_le_bytes());
    buf[8..12].copy_from_slice(&w.to_le_bytes());
    buf[12..16].copy_from_slice(&h.to_le_bytes());
    buf[16..20].copy_from_slice(&n.to_le_bytes());
    buf[20..24].copy_from_slice(&num.to_le_bytes());
    buf[24..28].copy_from_slice(&den.to_le_bytes());
    let _ = out.write_all(&buf);
    let _ = out.flush();
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let stdout = std::io::stdout();
    let mut out = stdout.lock();

    match mode.as_str() {
        "good4" => {
            let (w, h, n) = (16usize, 12usize, 4u32);
            write_header(&mut out, b"OWB2", 1, w as u32, h as u32, n, 30, 1);
            let mut frame = vec![0u8; w * h * 4];
            for i in 0..n {
                let px = [(10 + i * 50) as u8, (20 + i * 40) as u8, (200 - i * 30) as u8, 255];
                for chunk in frame.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&px);
                }
                let _ = out.write_all(&frame);
                let _ = out.flush();
            }
        }
        "infinite" => {
            let (w, h) = (16usize, 12usize);
            write_header(&mut out, b"OWB2", 1, w as u32, h as u32, 1000, 30, 1);
            let mut frame = vec![0u8; w * h * 4];
            let mut i = 0u32;
            loop {
                let px = [(i.wrapping_mul(17) & 0xFF) as u8, 80, 190, 255];
                for chunk in frame.chunks_exact_mut(4) {
                    chunk.copy_from_slice(&px);
                }
                if out.write_all(&frame).is_err() || out.flush().is_err() {
                    break;
                }
                i = i.wrapping_add(1);
            }
        }
        "bad_magic" => write_header(&mut out, b"NOPE", 1, 16, 12, 4, 30, 1),
        "bad_version" => write_header(&mut out, b"OWB2", 99, 16, 12, 4, 30, 1),
        "bad_dims" => write_header(&mut out, b"OWB2", 1, 4097, 12, 4, 30, 1),
        "truncated" => {
            let _ = out.write_all(b"OWB2\x01\x00");
            let _ = out.flush();
        }
        "stall" => {
            std::thread::sleep(Duration::from_secs(30));
        }
        _ => std::process::exit(2),
    }
}
"#;

const MOCK_OWB2_PY: &str = r#"import struct, sys, time

mode = sys.argv[1]
out = sys.stdout.buffer

if mode == "good4":
    w, h, n = 16, 12, 4
    out.write(struct.pack("<4s6I", b"OWB2", 1, w, h, n, 30, 1))
    out.flush()
    for i in range(n):
        px = bytes([10 + i * 50, 20 + i * 40, 200 - i * 30, 255])
        out.write(px * (w * h))
        out.flush()
elif mode == "infinite":
    w, h = 16, 12
    out.write(struct.pack("<4s6I", b"OWB2", 1, w, h, 1000, 30, 1))
    out.flush()
    i = 0
    while True:
        px = bytes([(i * 17) & 0xFF, 80, 190, 255])
        try:
            out.write(px * (w * h))
            out.flush()
        except BrokenPipeError:
            break
        i += 1
elif mode == "bad_magic":
    out.write(struct.pack("<4s6I", b"NOPE", 1, 16, 12, 4, 30, 1))
    out.flush()
elif mode == "bad_version":
    out.write(struct.pack("<4s6I", b"OWB2", 99, 16, 12, 4, 30, 1))
    out.flush()
elif mode == "bad_dims":
    out.write(struct.pack("<4s6I", b"OWB2", 1, 4097, 12, 4, 30, 1))
    out.flush()
elif mode == "truncated":
    out.write(b"OWB2\x01\x00")
    out.flush()
elif mode == "stall":
    time.sleep(30)
"#;

/// Builds a native mock OWB2 subprocess binary using `rustc` (falling back to Python if `rustc`
/// is unavailable). Returns `(program, prefix_args)`.
fn build_mock_owb2_cmd(dir: &Path) -> Option<(PathBuf, Vec<OsString>)> {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| OsString::from("rustc"));
    let src_path = dir.join("mock_owb2.rs");
    let exe_name = if cfg!(windows) {
        "mock_owb2.exe"
    } else {
        "mock_owb2"
    };
    let bin_path = dir.join(exe_name);
    if fs::write(&src_path, MOCK_OWB2_RS).is_ok() {
        let compiled = std::process::Command::new(&rustc)
            .arg("--edition=2021")
            .arg("-O")
            .arg(&src_path)
            .arg("-o")
            .arg(&bin_path)
            .status()
            .is_ok_and(|s| s.success());
        if compiled && bin_path.is_file() {
            return Some((bin_path, Vec::new()));
        }
    }

    let python = find_python_exe()?;
    let py_path = dir.join("mock_owb2.py");
    fs::write(&py_path, MOCK_OWB2_PY).ok()?;
    Some((python, vec![OsString::from(py_path)]))
}

#[test]
fn parse_bink2_header_enforces_strict_bounds() {
    let valid_angel = synthetic_kb2_header(*b"KB2j", 187, 960, 540, 30000, 1001, 0);
    let hdr = parse_bink2_header(&valid_angel).expect("valid KB2j header");
    assert_eq!(hdr.fourcc, *b"KB2j");
    assert_eq!(hdr.width, 960);
    assert_eq!(hdr.height, 540);
    assert_eq!(hdr.frame_count, 187);
    assert!((hdr.fps - 29.97002997).abs() < 1e-4);
    assert_eq!(hdr.audio_tracks, Some(0));
    assert_eq!(hdr.frame_byte_len(), Some(960 * 540 * 4));

    let valid_4k = synthetic_kb2_header(*b"KB2i", 71, 3840, 2160, 30, 1, 1);
    let hdr4k = parse_bink2_header(&valid_4k).expect("valid 4K KB2i header");
    assert_eq!(hdr4k.width, 3840);
    assert_eq!(hdr4k.height, 2160);
    assert_eq!(hdr4k.audio_tracks, Some(1));

    // FPS clamping into [1.0, 120.0].
    let fast = synthetic_kb2_header(*b"KB2j", 10, 64, 64, 900, 1, 0);
    assert_eq!(parse_bink2_header(&fast).unwrap().fps, MAX_BINK_FPS);
    let slow = synthetic_kb2_header(*b"KB2j", 10, 64, 64, 1, 10, 0);
    assert_eq!(parse_bink2_header(&slow).unwrap().fps, MIN_BINK_FPS);

    // Non-KB2 magic rejected.
    let bik1 = synthetic_kb2_header(*b"BIKi", 10, 320, 180, 30, 1, 0);
    assert!(matches!(
        parse_bink2_header(&bik1),
        Err(BinkOpenError::InvalidHeader(_))
    ));

    // Oversized dims (> 4096), zero dims, zero frames, zero fps, and truncated header rejected.
    let huge_w = synthetic_kb2_header(*b"KB2j", 10, MAX_BINK_DIM + 1, 64, 30, 1, 0);
    let huge_h = synthetic_kb2_header(*b"KB2j", 10, 64, MAX_BINK_DIM + 1, 30, 1, 0);
    let zero_w = synthetic_kb2_header(*b"KB2j", 10, 0, 64, 30, 1, 0);
    let zero_h = synthetic_kb2_header(*b"KB2j", 10, 64, 0, 30, 1, 0);
    let zero_f = synthetic_kb2_header(*b"KB2j", 0, 64, 64, 30, 1, 0);
    let zero_num = synthetic_kb2_header(*b"KB2j", 10, 64, 64, 0, 1, 0);
    let zero_den = synthetic_kb2_header(*b"KB2j", 10, 64, 64, 30, 0, 0);
    for bad in [
        &huge_w[..],
        &huge_h[..],
        &zero_w[..],
        &zero_h[..],
        &zero_f[..],
        &zero_num[..],
        &zero_den[..],
        &valid_angel[..20],
    ] {
        assert!(matches!(
            parse_bink2_header(bad),
            Err(BinkOpenError::InvalidHeader(_))
        ));
    }
}

#[test]
fn parse_owb2_stream_header_validates_wire_protocol() {
    let valid = synthetic_owb2_header(
        OWB2_HEADER_MAGIC,
        OWB2_PROTOCOL_VERSION,
        960,
        540,
        187,
        30000,
        1001,
    );
    let parsed = parse_owb2_stream_header(&valid).expect("valid 28-byte OWB2 header");
    assert_eq!(parsed.width, 960);
    assert_eq!(parsed.height, 540);
    assert_eq!(parsed.frame_count, 187);
    assert_eq!(parsed.fps_num, 30000);
    assert_eq!(parsed.fps_den, 1001);
    assert!((parsed.fps - 29.97002997).abs() < 1e-4);

    // Wrong length.
    assert!(parse_owb2_stream_header(&valid[..27]).is_err());
    let mut too_long = valid.to_vec();
    too_long.push(0);
    assert!(parse_owb2_stream_header(&too_long).is_err());

    // Wrong magic, wrong version, bad dims, bad frames, bad fps.
    let bad_magic = synthetic_owb2_header(*b"OWB1", 1, 64, 64, 10, 30, 1);
    let bad_ver0 = synthetic_owb2_header(OWB2_HEADER_MAGIC, 0, 64, 64, 10, 30, 1);
    let bad_ver2 = synthetic_owb2_header(OWB2_HEADER_MAGIC, 2, 64, 64, 10, 30, 1);
    let bad_w = synthetic_owb2_header(OWB2_HEADER_MAGIC, 1, MAX_BINK_DIM + 1, 64, 10, 30, 1);
    let bad_h = synthetic_owb2_header(OWB2_HEADER_MAGIC, 1, 64, 0, 10, 30, 1);
    let bad_f = synthetic_owb2_header(OWB2_HEADER_MAGIC, 1, 64, 64, 0, 30, 1);
    let bad_fps = synthetic_owb2_header(OWB2_HEADER_MAGIC, 1, 64, 64, 10, 30, 0);
    for bad in [
        bad_magic, bad_ver0, bad_ver2, bad_w, bad_h, bad_f, bad_fps,
    ] {
        assert!(matches!(
            parse_owb2_stream_header(&bad),
            Err(BinkOpenError::InvalidHeader(_))
        ));
    }
}

#[test]
fn resolve_bink2_bridge_and_dll_discovery_and_disable_overrides() {
    let dir = temp_test_dir("resolve");

    // Disable values cleanly return None.
    for disabled in ["none", "NONE", "0", "off", "OFF", "", "   "] {
        assert_eq!(
            resolve_bink2_bridge_exe_with_override(Some(OsStr::new(disabled))),
            None,
            "override {disabled:?} must disable bink2 bridge"
        );
    }

    // Nonexistent explicit override returns None (does not fall through).
    let missing_exe = dir.join("missing-bridge.exe");
    assert_eq!(
        resolve_bink2_bridge_exe_with_override(Some(missing_exe.as_os_str())),
        None
    );

    // Existing explicit file override returns Some(path).
    let fake_exe = dir.join("fake-bridge.exe");
    fs::write(&fake_exe, b"synthetic").unwrap();
    assert_eq!(
        resolve_bink2_bridge_exe_with_override(Some(fake_exe.as_os_str())),
        Some(fake_exe.clone())
    );

    // Windows layout DLL resolution from WillowGame/Movies and DLC/.../Movies.
    let win_root = dir.join("win_bl2");
    let win_dll = win_root.join("Binaries").join("Win32").join("bink2w32.dll");
    let win_movie = win_root
        .join("WillowGame")
        .join("Movies")
        .join("VO_Ep12_Pt1_02_echo_Angel.bik");
    let dlc_movie = win_root
        .join("DLC")
        .join("Mancana")
        .join("Compat")
        .join("Movies")
        .join("Loading_4K.bik");
    fs::create_dir_all(win_dll.parent().unwrap()).unwrap();
    fs::create_dir_all(win_movie.parent().unwrap()).unwrap();
    fs::create_dir_all(dlc_movie.parent().unwrap()).unwrap();
    fs::write(&win_dll, b"synthetic-dll").unwrap();
    let kb2 = synthetic_kb2_header(*b"KB2j", 187, 960, 540, 30000, 1001, 0);
    fs::write(&win_movie, kb2).unwrap();
    fs::write(&dlc_movie, kb2).unwrap();

    assert_eq!(resolve_installed_bink2_dll(&win_movie), Some(win_dll.clone()));
    assert_eq!(resolve_installed_bink2_dll(&dlc_movie), Some(win_dll));
    assert_eq!(
        resolve_bink_movie(&win_root, "VO_Ep12_Pt1_02_echo_Angel"),
        Some(win_movie)
    );

    // Lowercase layout under steamassets.
    let linux_root = dir.join("linux_bl2");
    let linux_dll = linux_root
        .join("steamassets")
        .join("binaries")
        .join("win32")
        .join("bink2w32.dll");
    let linux_movie = linux_root
        .join("steamassets")
        .join("willowgame")
        .join("movies")
        .join("vo_test.bik");
    fs::create_dir_all(linux_dll.parent().unwrap()).unwrap();
    fs::create_dir_all(linux_movie.parent().unwrap()).unwrap();
    fs::write(&linux_dll, b"synthetic-dll").unwrap();
    fs::write(&linux_movie, kb2).unwrap();
    let got_linux_dll =
        resolve_installed_bink2_dll(&linux_movie).expect("must find lowercase steamassets DLL");
    assert!(got_linux_dll.is_file());
    assert!(ow_core::install::ends_with(
        &got_linux_dll,
        "steamassets/binaries/win32/bink2w32.dll"
    ));

    // Tree without bink2w32.dll cleanly returns None.
    let no_dll_movie = dir
        .join("no_dll_install")
        .join("WillowGame")
        .join("Movies")
        .join("VO_NoDll.bik");
    fs::create_dir_all(no_dll_movie.parent().unwrap()).unwrap();
    fs::write(&no_dll_movie, kb2).unwrap();
    assert_eq!(resolve_installed_bink2_dll(&no_dll_movie), None);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bink2_graceful_fallback_returns_unsupported_bink2_without_spawning() {
    let dir = temp_test_dir("fallback");
    let movies = dir.join("WillowGame").join("Movies");
    fs::create_dir_all(&movies).unwrap();

    let kb2_path = movies.join("VO_Fallback_echo_Angel.bik");
    let kb2 = synthetic_kb2_header(*b"KB2j", 120, 960, 540, 30000, 1001, 0);
    fs::write(&kb2_path, kb2).unwrap();

    // No bink2w32.dll in ancestor -> returns UnsupportedBink2 cleanly.
    assert!(matches!(
        BinkStream::open_with_options(&kb2_path, BinkVideoOptions::looping_silent()),
        Err(BinkOpenError::UnsupportedBink2 { fourcc, .. }) if fourcc == *b"KB2j"
    ));

    // Explicit bridge helper with missing exe/dll also returns UnsupportedBink2 cleanly.
    assert!(matches!(
        BinkStream::open_with_bink2_bridge(
            &kb2_path,
            &dir.join("missing_bridge.exe"),
            &dir.join("missing_bink2w32.dll"),
            BinkVideoOptions::oneshot_silent(),
        ),
        Err(BinkOpenError::UnsupportedBink2 { .. })
    ));

    // AngelVogState degrades cleanly to RMS-animated Tex_StaticAngelMonitor fallback.
    let mut vog = AngelVogState::new();
    vog.set_movies_root(&dir);
    assert!(matches!(
        vog.start_bink_movie(&kb2_path, true),
        Err(BinkOpenError::UnsupportedBink2 { .. })
    ));
    assert!(!vog.has_live_bink_player());
    assert!(vog.live_video_frame().is_none());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn synthetic_owb2_subprocess_streams_frames_rejects_bad_headers_and_stops_cleanly() {
    let dir = temp_test_dir("wire");
    let Some((mock_prog, prefix_args)) = build_mock_owb2_cmd(&dir) else {
        eprintln!("[bink2_bridge_e2e] skipping subprocess wire test: neither rustc nor python available");
        let _ = fs::remove_dir_all(&dir);
        return;
    };

    let run_mode = |mode: &str, opts: BinkVideoOptions| {
        let mut args = prefix_args.clone();
        args.push(OsString::from(mode));
        BinkStream::open_owb2_subprocess(&mock_prog, &args, Path::new("synthetic.bik"), opts)
    };

    // 1. Valid 4-frame OWB2 stream: verify exact dimensions, RGBA bytes, pacing, and EOF.
    let mut player = run_mode("good4", BinkVideoOptions::oneshot_silent())
        .expect("valid OWB2 subprocess must open");
    assert!(player.is_bink2_bridge());
    assert_eq!(player.header().width, 16);
    assert_eq!(player.header().height, 12);
    assert_eq!(player.header().frame_count, 4);

    let f0 = player
        .wait_for_frame(Duration::from_secs(5))
        .expect("frame 0 must arrive")
        .clone();
    assert_eq!(f0.width, 16);
    assert_eq!(f0.height, 12);
    assert_eq!(f0.frame_index, 0);
    assert_eq!(f0.rgba.len(), 16 * 12 * 4);
    assert_eq!(&f0.rgba[0..4], &[10, 20, 200, 255]);

    // Step through remaining 3 frames at 30 FPS and confirm EOF transitions cleanly.
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut seen_indices = vec![0u64];
    while !player.is_finished() && Instant::now() < deadline {
        if let Some(frame) = player.poll_frame_dt(1.0 / 30.0) {
            if seen_indices.last().copied() != Some(frame.frame_index) {
                seen_indices.push(frame.frame_index);
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(player.is_finished(), "one-shot OWB2 stream must reach EOF");
    assert!(
        seen_indices.len() >= 2,
        "expected multiple decoded frames, got {seen_indices:?}"
    );
    player.stop();

    // 2. Infinite OWB2 stream: stop() and Drop must terminate & reap exact Child promptly.
    let mut inf_player = run_mode("infinite", BinkVideoOptions::looping_silent())
        .expect("infinite OWB2 stream must open");
    let first = inf_player
        .wait_for_frame(Duration::from_secs(5))
        .expect("infinite stream must emit frame 0");
    assert_eq!(first.rgba.len(), 16 * 12 * 4);
    let stop_start = Instant::now();
    inf_player.stop();
    assert!(
        stop_start.elapsed() < Duration::from_secs(5),
        "stop() must kill and reap tracked child promptly"
    );
    assert!(inf_player.is_finished());

    // 3. Malformed / truncated OWB2 headers are rejected cleanly and reap child.
    for bad_mode in ["bad_magic", "bad_version", "bad_dims", "truncated"] {
        let res = run_mode(bad_mode, BinkVideoOptions::oneshot_silent());
        assert!(
            matches!(res, Err(BinkOpenError::InvalidHeader(_))),
            "mode {bad_mode} must fail with InvalidHeader"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolve_movie_handles_non_ascii_stems_without_panicking() {
    let dir = temp_test_dir("non_ascii");
    let movies = dir.join("WillowGame").join("Movies");
    fs::create_dir_all(&movies).unwrap();

    // Non-ASCII stems whose byte length exceeds 3 or 4 and whose `len - 3` / `len - 4` falls
    // inside a multi-byte UTF-8 sequence must never panic in either resolver.
    for stem in ["aé€", "aébc", "€", "é", "aé.bik", "aé_4K.bik", "café_4k"] {
        assert_eq!(resolve_bink_movie(&dir, stem), None);
        assert_eq!(resolve_bink1_movie(&dir, stem), None);
    }

    // Also verify a valid non-ASCII stem with `.bik` / `_4K.bik` resolves cleanly when present.
    let kb2 = synthetic_kb2_header(*b"KB2j", 30, 320, 180, 30, 1, 0);
    let unicode_movie = movies.join("aé_4K.bik");
    fs::write(&unicode_movie, kb2).unwrap();
    assert_eq!(resolve_bink_movie(&dir, "aé_4K.bik"), Some(unicode_movie.clone()));
    assert_eq!(resolve_bink_movie(&dir, "aé"), Some(unicode_movie));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn owb2_header_read_timeout_kills_and_reaps_stalled_subprocess() {
    let dir = temp_test_dir("timeout");
    let Some((mock_prog, mut args)) = build_mock_owb2_cmd(&dir) else {
        eprintln!("[bink2_bridge_e2e] skipping timeout test: neither rustc nor python available");
        let _ = fs::remove_dir_all(&dir);
        return;
    };
    args.push(OsString::from("stall"));

    let start = Instant::now();
    let res = BinkStream::open_owb2_subprocess_with_timeout(
        &mock_prog,
        &args,
        Path::new("stalled.bik"),
        BinkVideoOptions::oneshot_silent(),
        Duration::from_millis(250),
    );
    let elapsed = start.elapsed();

    assert!(
        matches!(res, Err(BinkOpenError::SpawnFailed(ref msg)) if msg.contains("timed out")),
        "stalled OWB2 subprocess must fail with SpawnFailed timeout"
    );
    assert!(
        elapsed < Duration::from_secs(5),
        "timeout + child kill/reap must complete promptly (took {:?})",
        elapsed
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
#[ignore = "requires local BL2 install and ow-bink2-bridge.exe"]
fn real_install_bink2_angel_and_4k_decode_with_png_proof() {
    use ow_assets::png;

    let root = std::env::var_os("OW_BL2_ROOT")
        .or_else(|| std::env::var_os("OPENWILLOW_BL2"))
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(r"C:\Program Files (x86)\Steam\steamapps\common\Borderlands 2")
        });
    assert!(root.is_dir(), "BL2 install folder not found at {:?}", root);

    let bridge = resolve_bink2_bridge_exe()
        .expect("ow-bink2-bridge.exe must be built and placed in local/bin/ow-bink2-bridge.exe");
    eprintln!("[bink2_e2e] bridge={}", bridge.display());

    let angel_path = resolve_bink_movie(&root, "VO_Ep12_Pt1_02_echo_Angel")
        .or_else(|| resolve_bink_movie(&root, "VO_Ep1_Pt1_01_echo_Angel"))
        .expect("expected installed Angel KB2 .bik movie under WillowGame/Movies");
    let dll = resolve_installed_bink2_dll(&angel_path)
        .expect("expected installed <BL2>/Binaries/Win32/bink2w32.dll");
    eprintln!(
        "[bink2_e2e] angel={} dll={}",
        angel_path.display(),
        dll.display()
    );

    // 1. Open real Angel KB2j movie through BinkStream::open_with_options (~1.3 s into clip so
    //    Angel's face is fully faded in and animated).
    let mut stream = BinkStream::open_with_options(
        &angel_path,
        BinkVideoOptions {
            looping: true,
            enable_audio: false,
            volume: 0.0,
            start_sec: 1.3,
        },
    )
    .expect("real Angel KB2j movie must open via Bink 2 bridge");
    assert!(stream.is_bink2_bridge());
    let hdr = stream.header();
    assert_eq!(&hdr.fourcc[0..3], b"KB2");
    assert!(hdr.width >= 320 && hdr.width <= MAX_BINK_DIM);
    assert!(hdr.height >= 180 && hdr.height <= MAX_BINK_DIM);
    assert!(hdr.frame_count >= 30);

    let first = stream
        .wait_for_frame(Duration::from_secs(10))
        .expect("Angel KB2j must decode initial frame")
        .clone();
    assert_eq!(first.width, hdr.width);
    assert_eq!(first.height, hdr.height);
    assert_eq!(
        first.rgba.len(),
        (hdr.width as usize) * (hdr.height as usize) * 4
    );

    // Advance across multiple frames to confirm live motion (non-identical frames).
    let mut frames = vec![first];
    let deadline = Instant::now() + Duration::from_secs(10);
    while frames.len() < 6 && Instant::now() < deadline {
        if let Some(next) = stream.poll_frame_dt(1.0 / 30.0) {
            if next.frame_index != frames.last().unwrap().frame_index {
                frames.push(next.clone());
            }
        }
        std::thread::sleep(Duration::from_millis(8));
    }
    stream.stop();
    assert!(
        frames.len() >= 4,
        "expected >= 4 decoded Angel frames, got {}",
        frames.len()
    );

    let sample = &frames[frames.len() - 1];
    let pixel_count = (sample.width as u64) * (sample.height as u64);
    let (mut sum_r, mut sum_g, mut sum_b, mut sum_a) = (0u64, 0u64, 0u64, 0u64);
    let mut non_black = 0u64;
    for px in sample.rgba.chunks_exact(4) {
        sum_r += u64::from(px[0]);
        sum_g += u64::from(px[1]);
        sum_b += u64::from(px[2]);
        sum_a += u64::from(px[3]);
        if px[0] > 8 || px[1] > 8 || px[2] > 8 {
            non_black += 1;
        }
    }
    let mean_r = sum_r / pixel_count;
    let mean_g = sum_g / pixel_count;
    let mean_b = sum_b / pixel_count;
    let mean_a = sum_a / pixel_count;
    eprintln!(
        "[bink2_e2e] angel {}x{} frames_decoded={} non_black={} mean_rgba=({mean_r},{mean_g},{mean_b},{mean_a})",
        sample.width,
        sample.height,
        frames.len(),
        non_black
    );
    assert!(non_black > pixel_count / 20, "Angel frame must not be black");
    // Angel's live-action VoG hologram is distinctly blue-cyan: mean_b must exceed mean_r (proves
    // RGBA8 channel order is right-way-round and NOT swapped BGRA!).
    assert!(
        mean_b > mean_r,
        "expected blue-tinted Angel hologram (mean_b={mean_b} > mean_r={mean_r}); R/B swapped?"
    );
    assert_ne!(
        frames[0].rgba,
        frames[frames.len() - 1].rgba,
        "live-action Angel frames must animate across time"
    );

    // Write proof PNG to gitignored local/scratch/bink2_angel_proof.png for visual verification.
    let out_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("local")
        .join("scratch")
        .join("bink2_angel_proof.png");
    fs::create_dir_all(out_path.parent().unwrap()).expect("create local/scratch");
    let png_bytes = png::encode(sample.width, sample.height, &sample.rgba).expect("encode proof PNG");
    fs::write(&out_path, png_bytes).expect("write proof PNG");
    eprintln!("[bink2_e2e] wrote proof PNG: {}", out_path.display());

    // 2. Prove live AngelVogState call-site receives real KB2 frames seamlessly.
    let mut vog = AngelVogState::new();
    vog.start_bink_movie(&angel_path, true)
        .expect("AngelVogState::start_bink_movie must accept KB2j via bridge");
    assert!(vog.has_live_bink_player());
    assert!(
        vog.wait_for_bink_frame(Duration::from_secs(10)),
        "AngelVogState must receive decoded KB2j frame"
    );
    let live = vog.live_video_frame().expect("live video frame attached");
    assert_eq!(live.width, hdr.width);
    assert_eq!(live.height, hdr.height);
    vog.stop_bink_movie();
    assert!(!vog.has_live_bink_player());

    // 3. Also verify 4K opaque Bink 2 (`Loading_4K.bik`) decodes cleanly if installed.
    if let Some(load4k) = resolve_bink_movie(&root, "Loading_4K") {
        let mut p4k = BinkStream::open_with_options(&load4k, BinkVideoOptions::oneshot_silent())
            .expect("Loading_4K.bik must open via Bink 2 bridge");
        let frame = p4k
            .wait_for_frame(Duration::from_secs(10))
            .expect("Loading_4K.bik must decode frame 0");
        assert_eq!(frame.width, 3840);
        assert_eq!(frame.height, 2160);
        assert_eq!(frame.rgba.len(), 3840 * 2160 * 4);
        eprintln!(
            "[bink2_e2e] Loading_4K.bik decoded {}x{} cleanly",
            frame.width, frame.height
        );
        p4k.stop();
    }
}
