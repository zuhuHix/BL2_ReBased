//! Clean-room 32-bit local Bink 2 (`KB2*`) runtime bridge helper (`ow-bink2-bridge`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon).
//!
//! **Clean-room & Policy (`AGENTS.md` rules 1, 2, 10, 11; maintainer approval 2026-12-21):**
//! - Zero RAD Game Tools or Gearbox binaries, headers, libraries, or game data are linked,
//!   vendored, or distributed.
//! - Dynamically loads the player's own installed `<BL2>/Binaries/Win32/bink2w32.dll` at runtime
//!   via `kernel32.dll` (`LoadLibraryW` / `GetProcAddress` / `FreeLibrary`).
//! - Streams a compact 28-byte little-endian `OWB2` header followed by raw RGBA8 frames directly
//!   to binary stdout (`GetStdHandle(STD_OUTPUT_HANDLE)` + `WriteFile`) so stdout pipe backpressure
//!   and broken-pipe teardown work cleanly without CRT newline mangling.

use std::path::PathBuf;
use std::process::ExitCode;

/// Hard upper bound on decoded frame dimensions (`4096x4096`).
#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
const MAX_BINK_DIM: u32 = 4096;

/// 4-byte wire protocol magic written at byte 0..4 of stdout.
#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
const OWB2_MAGIC: [u8; 4] = *b"OWB2";

/// Wire protocol version (`u32`, little-endian) written at byte 4..8 of stdout.
#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
const OWB2_VERSION: u32 = 1;

#[cfg_attr(not(all(windows, target_arch = "x86")), allow(dead_code))]
struct CliArgs {
    dll_path: PathBuf,
    movie_path: PathBuf,
    looping: bool,
    max_frames: Option<u64>,
    start_frame: Option<u32>,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut args = std::env::args_os().skip(1);
    let mut dll_path: Option<PathBuf> = None;
    let mut movie_path: Option<PathBuf> = None;
    let mut looping = false;
    let mut max_frames: Option<u64> = None;
    let mut start_frame: Option<u32> = None;

    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str() else {
            return Err("unexpected non-UTF-8 flag argument".to_string());
        };
        match flag {
            "--dll" => {
                let val = args.next().ok_or_else(|| "--dll requires a path".to_string())?;
                dll_path = Some(PathBuf::from(val));
            }
            "--movie" => {
                let val = args.next().ok_or_else(|| "--movie requires a path".to_string())?;
                movie_path = Some(PathBuf::from(val));
            }
            "--loop" => {
                looping = true;
            }
            "--max-frames" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--max-frames requires an integer".to_string())?;
                let s = val
                    .to_str()
                    .ok_or_else(|| "--max-frames must be an ASCII integer".to_string())?;
                let n: u64 = s
                    .parse()
                    .map_err(|_| format!("invalid --max-frames value: {s}"))?;
                max_frames = Some(n);
            }
            "--start-frame" => {
                let val = args
                    .next()
                    .ok_or_else(|| "--start-frame requires a 1-based integer".to_string())?;
                let s = val
                    .to_str()
                    .ok_or_else(|| "--start-frame must be an ASCII integer".to_string())?;
                let n: u32 = s
                    .parse()
                    .map_err(|_| format!("invalid --start-frame value: {s}"))?;
                if n == 0 {
                    return Err("--start-frame must be >= 1".to_string());
                }
                start_frame = Some(n);
            }
            "--help" | "-h" => {
                return Err(
                    "usage: ow-bink2-bridge --dll <bink2w32.dll> --movie <movie.bik> [--loop] [--max-frames <N>] [--start-frame <N>]"
                        .to_string(),
                );
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    let dll_path = dll_path.ok_or_else(|| "missing required --dll <bink2w32.dll>".to_string())?;
    let movie_path = movie_path.ok_or_else(|| "missing required --movie <movie.bik>".to_string())?;

    if !dll_path.is_file() {
        return Err(format!("bink2 DLL does not exist or is not a file: {}", dll_path.display()));
    }
    if !movie_path.is_file() {
        return Err(format!("movie file does not exist or is not a file: {}", movie_path.display()));
    }

    Ok(CliArgs {
        dll_path,
        movie_path,
        looping,
        max_frames,
        start_frame,
    })
}

fn main() -> ExitCode {
    let cli = match parse_args() {
        Ok(args) => args,
        Err(msg) => {
            eprintln!("ow-bink2-bridge: {msg}");
            return ExitCode::from(2);
        }
    };

    #[cfg(all(windows, target_arch = "x86"))]
    {
        match win32_x86::run(&cli) {
            Ok(()) => ExitCode::SUCCESS,
            Err(msg) => {
                eprintln!("ow-bink2-bridge: {msg}");
                ExitCode::from(1)
            }
        }
    }

    #[cfg(not(all(windows, target_arch = "x86")))]
    {
        let _ = cli;
        eprintln!(
            "ow-bink2-bridge: must be compiled for 32-bit Windows (target i686-pc-windows-msvc) to load bink2w32.dll"
        );
        ExitCode::from(3)
    }
}

#[cfg(all(windows, target_arch = "x86"))]
mod win32_x86 {
    use std::ffi::{CStr, c_char, c_void};
    use std::os::windows::ffi::OsStrExt as _;
    use std::path::Path;
    use std::ptr;

    use super::{CliArgs, MAX_BINK_DIM, OWB2_MAGIC, OWB2_VERSION};

    const STD_OUTPUT_HANDLE: u32 = 0xFFFF_FFF5;
    const INVALID_HANDLE_VALUE: *mut c_void = usize::MAX as *mut c_void;
    const CP_ACP: u32 = 0;
    const ERROR_BROKEN_PIPE: u32 = 109;
    const ERROR_NO_DATA: u32 = 232;

    // Bink open & copy flags (empirically verified against installed bink2w32.dll and KB2j movies).
    const BINKSNDTRACK: u32 = 0x0000_4000;
    const BINKALPHA: u32 = 0x0010_0000;
    const BINKCOPYALL: u32 = 0x8000_0000;
    const BINKSURFACE32R: u32 = 4;
    const BINKSURFACE32RA: u32 = 6;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryW(lp_lib_file_name: *const u16) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn GetStdHandle(n_std_handle: u32) -> *mut c_void;
        fn WriteFile(
            h_file: *mut c_void,
            lp_buffer: *const u8,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut c_void,
        ) -> i32;
        fn GetLastError() -> u32;
        fn GetShortPathNameW(
            lpsz_long_path: *const u16,
            lpsz_short_path: *mut u16,
            cch_buffer: u32,
        ) -> u32;
        fn WideCharToMultiByte(
            code_page: u32,
            dw_flags: u32,
            lp_wide_char_str: *const u16,
            cch_wide_char: i32,
            lp_multi_byte_str: *mut u8,
            cb_multi_byte: i32,
            lp_default_char: *const u8,
            lp_used_default_char: *mut i32,
        ) -> i32;
    }

    /// Leading fields of the 32-bit Bink handle struct returned by `_BinkOpen@8`.
    #[repr(C)]
    struct BinkHandle {
        width: u32,
        height: u32,
        frames: u32,
        frame_num: u32,
        last_frame_num: u32,
        frame_rate: u32,
        frame_rate_div: u32,
        read_error: u32,
        open_flags: u32,
    }

    type FnBinkOpen = unsafe extern "system" fn(name: *const u8, flags: u32) -> *mut BinkHandle;
    type FnBinkClose = unsafe extern "system" fn(bink: *mut BinkHandle);
    type FnBinkDoFrame = unsafe extern "system" fn(bink: *mut BinkHandle) -> i32;
    type FnBinkCopyToBuffer = unsafe extern "system" fn(
        bink: *mut BinkHandle,
        dest: *mut u8,
        dest_pitch: i32,
        dest_height: u32,
        dest_x: u32,
        dest_y: u32,
        flags: u32,
    ) -> i32;
    type FnBinkNextFrame = unsafe extern "system" fn(bink: *mut BinkHandle);
    type FnBinkGetError = unsafe extern "system" fn() -> *const c_char;
    type FnBinkGoto = unsafe extern "system" fn(bink: *mut BinkHandle, frame: u32, flags: u32);
    type FnBinkSetSoundTrack = unsafe extern "system" fn(total_tracks: u32, tracks: *const u32);
    type FnBinkSetWillLoop = unsafe extern "system" fn(bink: *mut BinkHandle, onoff: i32);

    struct LoadedDll {
        handle: *mut c_void,
    }

    impl LoadedDll {
        fn load(path: &Path) -> Result<Self, String> {
            let canonical = std::fs::canonicalize(path).map_err(|e| {
                format!(
                    "failed to canonicalize bink2 DLL path {}: {e}",
                    path.display()
                )
            })?;
            if !canonical.is_file() {
                return Err(format!(
                    "canonicalized bink2 DLL path is not a file: {}",
                    canonical.display()
                ));
            }
            let wide = to_wide_nul(&canonical)?;
            let handle = unsafe { LoadLibraryW(wide.as_ptr()) };
            if handle.is_null() {
                let err = unsafe { GetLastError() };
                return Err(format!(
                    "LoadLibraryW failed for {} (win32 error {err})",
                    canonical.display()
                ));
            }
            Ok(Self { handle })
        }

        fn sym(&self, name: &'static [u8]) -> Result<*const c_void, String> {
            debug_assert!(name.ends_with(b"\0"));
            let ptr = unsafe { GetProcAddress(self.handle, name.as_ptr()) };
            if ptr.is_null() {
                let label = String::from_utf8_lossy(&name[..name.len().saturating_sub(1)]);
                return Err(format!("missing required export {label} in bink2w32.dll"));
            }
            Ok(ptr)
        }

        fn sym_opt(&self, name: &'static [u8]) -> Option<*const c_void> {
            debug_assert!(name.ends_with(b"\0"));
            let ptr = unsafe { GetProcAddress(self.handle, name.as_ptr()) };
            if ptr.is_null() { None } else { Some(ptr) }
        }
    }

    impl Drop for LoadedDll {
        fn drop(&mut self) {
            if !self.handle.is_null() {
                unsafe {
                    FreeLibrary(self.handle);
                }
                self.handle = ptr::null_mut();
            }
        }
    }

    struct BinkApi {
        _dll: LoadedDll,
        bink_open: FnBinkOpen,
        bink_close: FnBinkClose,
        bink_do_frame: FnBinkDoFrame,
        bink_copy_to_buffer: FnBinkCopyToBuffer,
        bink_next_frame: FnBinkNextFrame,
        bink_get_error: FnBinkGetError,
        bink_goto: FnBinkGoto,
        bink_set_sound_track: Option<FnBinkSetSoundTrack>,
        bink_set_will_loop: Option<FnBinkSetWillLoop>,
    }

    impl BinkApi {
        fn load(dll_path: &Path) -> Result<Self, String> {
            let dll = LoadedDll::load(dll_path)?;
            unsafe {
                let bink_open: FnBinkOpen = std::mem::transmute(dll.sym(b"_BinkOpen@8\0")?);
                let bink_close: FnBinkClose = std::mem::transmute(dll.sym(b"_BinkClose@4\0")?);
                let bink_do_frame: FnBinkDoFrame =
                    std::mem::transmute(dll.sym(b"_BinkDoFrame@4\0")?);
                let bink_copy_to_buffer: FnBinkCopyToBuffer =
                    std::mem::transmute(dll.sym(b"_BinkCopyToBuffer@28\0")?);
                let bink_next_frame: FnBinkNextFrame =
                    std::mem::transmute(dll.sym(b"_BinkNextFrame@4\0")?);
                let bink_get_error: FnBinkGetError =
                    std::mem::transmute(dll.sym(b"_BinkGetError@0\0")?);
                let bink_goto: FnBinkGoto = std::mem::transmute(dll.sym(b"_BinkGoto@12\0")?);
                let bink_set_sound_track: Option<FnBinkSetSoundTrack> = dll
                    .sym_opt(b"_BinkSetSoundTrack@8\0")
                    .map(|p| std::mem::transmute(p));
                let bink_set_will_loop: Option<FnBinkSetWillLoop> = dll
                    .sym_opt(b"_BinkSetWillLoop@8\0")
                    .map(|p| std::mem::transmute(p));

                Ok(Self {
                    _dll: dll,
                    bink_open,
                    bink_close,
                    bink_do_frame,
                    bink_copy_to_buffer,
                    bink_next_frame,
                    bink_get_error,
                    bink_goto,
                    bink_set_sound_track,
                    bink_set_will_loop,
                })
            }
        }

        fn last_error(&self) -> String {
            unsafe {
                let ptr = (self.bink_get_error)();
                if ptr.is_null() {
                    "unknown bink error".to_string()
                } else {
                    CStr::from_ptr(ptr).to_string_lossy().into_owned()
                }
            }
        }
    }

    struct OpenBink<'a> {
        api: &'a BinkApi,
        ptr: *mut BinkHandle,
    }

    impl<'a> OpenBink<'a> {
        fn open(api: &'a BinkApi, movie_path: &Path) -> Result<Self, String> {
            let ansi_path = path_to_ansi_nul(movie_path)?;
            let mut open_flags = BINKALPHA;
            if let Some(set_sound_track) = api.bink_set_sound_track {
                // Disable all audio tracks before opening so no OS audio device is touched.
                unsafe {
                    set_sound_track(0, ptr::null());
                }
                open_flags |= BINKSNDTRACK;
            }
            let ptr = unsafe { (api.bink_open)(ansi_path.as_ptr(), open_flags) };
            if ptr.is_null() {
                return Err(format!(
                    "BinkOpen failed for {}: {}",
                    movie_path.display(),
                    api.last_error()
                ));
            }
            Ok(Self { api, ptr })
        }

        fn header(&self) -> &BinkHandle {
            unsafe { &*self.ptr }
        }
    }

    impl Drop for OpenBink<'_> {
        fn drop(&mut self) {
            if !self.ptr.is_null() {
                unsafe {
                    (self.api.bink_close)(self.ptr);
                }
                self.ptr = ptr::null_mut();
            }
        }
    }

    enum WriteOutcome {
        Ok,
        BrokenPipe,
        Error(u32),
    }

    fn write_all_raw(handle: *mut c_void, mut data: &[u8]) -> WriteOutcome {
        while !data.is_empty() {
            let chunk_len = data.len().min(u32::MAX as usize) as u32;
            let mut written: u32 = 0;
            let ok = unsafe {
                WriteFile(
                    handle,
                    data.as_ptr(),
                    chunk_len,
                    &mut written,
                    ptr::null_mut(),
                )
            };
            if ok == 0 {
                let err = unsafe { GetLastError() };
                if err == ERROR_BROKEN_PIPE || err == ERROR_NO_DATA {
                    return WriteOutcome::BrokenPipe;
                }
                return WriteOutcome::Error(err);
            }
            if written == 0 {
                return WriteOutcome::BrokenPipe;
            }
            data = &data[written as usize..];
        }
        WriteOutcome::Ok
    }

    fn to_wide_nul(path: &Path) -> Result<Vec<u16>, String> {
        let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
        if wide.contains(&0) {
            return Err("path contains interior NUL".to_string());
        }
        wide.push(0);
        Ok(wide)
    }

    fn path_to_ansi_nul(path: &Path) -> Result<Vec<u8>, String> {
        let wide = to_wide_nul(path)?;
        let wide_len_no_nul = wide.len().saturating_sub(1);
        if wide_len_no_nul == 0 {
            return Err("empty movie path".to_string());
        }
        // Try short 8.3 path first if non-ASCII characters exist, else convert directly via CP_ACP.
        let active_wide = if wide.iter().any(|&c| c > 0x7F) {
            let needed = unsafe { GetShortPathNameW(wide.as_ptr(), ptr::null_mut(), 0) };
            if needed > 1 {
                let mut short = vec![0u16; needed as usize];
                let got = unsafe { GetShortPathNameW(wide.as_ptr(), short.as_mut_ptr(), needed) };
                if got > 0 && (got as usize) < short.len() {
                    short.truncate((got as usize) + 1);
                    short
                } else {
                    wide
                }
            } else {
                wide
            }
        } else {
            wide
        };

        let mut used_default: i32 = 0;
        let needed = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                0,
                active_wide.as_ptr(),
                -1,
                ptr::null_mut(),
                0,
                ptr::null(),
                &mut used_default,
            )
        };
        if needed <= 1 {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "WideCharToMultiByte failed for {} (win32 error {err})",
                path.display()
            ));
        }
        if used_default != 0 {
            return Err(format!(
                "movie path contains characters unrepresentable in ANSI code page: {}",
                path.display()
            ));
        }
        let mut out = vec![0u8; needed as usize];
        used_default = 0;
        let written = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                0,
                active_wide.as_ptr(),
                -1,
                out.as_mut_ptr(),
                needed,
                ptr::null(),
                &mut used_default,
            )
        };
        if written <= 1 {
            let err = unsafe { GetLastError() };
            return Err(format!(
                "WideCharToMultiByte conversion failed for {} (win32 error {err})",
                path.display()
            ));
        }
        if used_default != 0 {
            return Err(format!(
                "movie path lost characters during ANSI conversion: {}",
                path.display()
            ));
        }
        if out.last() != Some(&0) {
            out.push(0);
        }
        Ok(out)
    }

    pub fn run(cli: &CliArgs) -> Result<(), String> {
        let stdout_handle = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) };
        if stdout_handle.is_null() || stdout_handle == INVALID_HANDLE_VALUE {
            return Err("GetStdHandle(STD_OUTPUT_HANDLE) returned invalid handle".to_string());
        }

        let api = BinkApi::load(&cli.dll_path)?;
        let bink = OpenBink::open(&api, &cli.movie_path)?;

        if let Some(set_loop) = api.bink_set_will_loop {
            unsafe {
                set_loop(bink.ptr, if cli.looping { 1 } else { 0 });
            }
        }

        let hdr = bink.header();
        let width = hdr.width;
        let height = hdr.height;
        let frame_count = hdr.frames;
        let fps_num = hdr.frame_rate;
        let fps_den = hdr.frame_rate_div;
        let has_alpha = (hdr.open_flags & BINKALPHA) != 0;

        if width == 0 || height == 0 || width > MAX_BINK_DIM || height > MAX_BINK_DIM {
            return Err(format!(
                "decoded movie dimensions {width}x{height} out of bounds (1..={MAX_BINK_DIM})"
            ));
        }
        if frame_count == 0 {
            return Err("decoded movie reports 0 frames".to_string());
        }
        if fps_num == 0 || fps_den == 0 {
            return Err(format!("decoded movie reports invalid fps {fps_num}/{fps_den}"));
        }

        let pitch_u32 = width
            .checked_mul(4)
            .ok_or_else(|| "frame pitch overflow".to_string())?;
        let pitch_i32 =
            i32::try_from(pitch_u32).map_err(|_| "frame pitch exceeds i32::MAX".to_string())?;
        let frame_bytes = (width as usize)
            .checked_mul(height as usize)
            .and_then(|px| px.checked_mul(4))
            .ok_or_else(|| "frame buffer byte size overflow".to_string())?;

        // Seek to optional 1-based start frame before emitting frames.
        if let Some(target_frame) = cli.start_frame {
            let clamped = target_frame.clamp(1, frame_count);
            if clamped > 1 {
                unsafe {
                    (api.bink_goto)(bink.ptr, clamped, 0);
                }
            }
        }

        // Emit the 28-byte little-endian OWB2 stream header.
        let mut wire_header = [0u8; 28];
        wire_header[0..4].copy_from_slice(&OWB2_MAGIC);
        wire_header[4..8].copy_from_slice(&OWB2_VERSION.to_le_bytes());
        wire_header[8..12].copy_from_slice(&width.to_le_bytes());
        wire_header[12..16].copy_from_slice(&height.to_le_bytes());
        wire_header[16..20].copy_from_slice(&frame_count.to_le_bytes());
        wire_header[20..24].copy_from_slice(&fps_num.to_le_bytes());
        wire_header[24..28].copy_from_slice(&fps_den.to_le_bytes());

        match write_all_raw(stdout_handle, &wire_header) {
            WriteOutcome::Ok => {}
            WriteOutcome::BrokenPipe => return Ok(()),
            WriteOutcome::Error(err) => {
                return Err(format!("WriteFile header failed (win32 error {err})"));
            }
        }

        if cli.max_frames == Some(0) {
            return Ok(());
        }

        let surface_flag = if has_alpha {
            BINKSURFACE32RA
        } else {
            BINKSURFACE32R
        };
        let copy_flags = surface_flag | BINKCOPYALL;

        let mut rgba = vec![0u8; frame_bytes];
        let mut emitted: u64 = 0;

        loop {
            if let Some(limit) = cli.max_frames
                && emitted >= limit
            {
                break;
            }

            unsafe {
                (api.bink_do_frame)(bink.ptr);
            }
            if bink.header().read_error != 0 {
                return Err(format!(
                    "bink read error on frame {} (code {})",
                    bink.header().frame_num,
                    bink.header().read_error
                ));
            }
            unsafe {
                (api.bink_copy_to_buffer)(
                    bink.ptr,
                    rgba.as_mut_ptr(),
                    pitch_i32,
                    height,
                    0,
                    0,
                    copy_flags,
                );
            }

            // For opaque movies without an alpha plane, ensure alpha is 255 for clean RGBA8 upload.
            if !has_alpha {
                for px in rgba.chunks_exact_mut(4) {
                    px[3] = 255;
                }
            }

            match write_all_raw(stdout_handle, &rgba) {
                WriteOutcome::Ok => {}
                WriteOutcome::BrokenPipe => break,
                WriteOutcome::Error(err) => {
                    return Err(format!(
                        "WriteFile frame {emitted} failed (win32 error {err})"
                    ));
                }
            }

            emitted = emitted.saturating_add(1);
            if let Some(limit) = cli.max_frames
                && emitted >= limit
            {
                break;
            }

            let cur_frame = bink.header().frame_num;
            if cur_frame >= frame_count {
                if cli.looping {
                    unsafe {
                        (api.bink_next_frame)(bink.ptr);
                    }
                    // Guard against decoders that do not wrap automatically on BinkNextFrame.
                    if bink.header().frame_num >= frame_count && frame_count > 1 {
                        unsafe {
                            (api.bink_goto)(bink.ptr, 1, 0);
                        }
                    }
                } else {
                    break;
                }
            } else {
                unsafe {
                    (api.bink_next_frame)(bink.ptr);
                }
            }
        }

        Ok(())
    }
}
