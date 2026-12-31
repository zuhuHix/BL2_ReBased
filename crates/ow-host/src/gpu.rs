//! Owner: lane H1 (extended by W6-5 fast native-backend bring-up and pipeline cache plumbing). The wgpu side of the
//! host: instance, adapter, device, surface, and one frame that clears and presents.
//!
//! AI-assisted (Claude Code; extended by Antigravity / Gemini 4 Neon). Written from the wgpu 30.0.1 API, not from
//! any listing.
//!
//! No device or surface error panics. wgpu reports most errors through the device's uncaptured-error handler (whose
//! default panics) and the device-lost callback; both are replaced here by handlers that record the first fault, and
//! every frame checks it and returns it as a [`GpuError`]. The one panic left in reach is `wgpu::Instance::new` with
//! no backend compiled in, which the default features rule out on Windows, Linux and macOS.
//!
//! **Fast bring-up (W6-5; UNVERIFIED host tuning):** When `WGPU_BACKEND` is unset, `Gpu::new` and [`headless_probe`]
//! probe the platform's primary native backend alone first (`Vulkan` on Linux, `DX12` on Windows, `Metal` on macOS)
//! so secondary backend drivers (OpenGL/EGL, Vulkan-on-Windows) are never loaded when the primary adapter succeeds
//! immediately, falling back through secondary backends only if the primary probe fails.
//!
//! **Pipeline cache (`Features::PIPELINE_CACHE`; UNVERIFIED host plumbing):** `Gpu::new` enables
//! `wgpu::Features::PIPELINE_CACHE` whenever the adapter offers it and exposes versioned checksum-validated disk
//! storage under `OPENWILLOW_CACHE_DIR` or `<repo_root>/local/cache/pipeline_v1/`. Because `wgpu 30.0.1`'s
//! `Device::create_pipeline_cache` is `unsafe fn` while workspace `Cargo.toml` enforces `unsafe_code = "forbid"`,
//! [`Gpu::pipeline_cache`] falls back gracefully to `None` until a maintainer decision relaxes that lint; driver
//! shader caches and [`crate::render::SceneRenderer`]'s in-process device pipeline cache remain active.

use std::ffi::OsStr;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use winit::event_loop::OwnedDisplayHandle;
use winit::window::Window;

use crate::executor::block_on;

/// Environment variable overriding the root disk cache directory (`<dir>/tex_v1`, `<dir>/pipeline_v1`).
pub const CACHE_DIR_ENV: &str = "OPENWILLOW_CACHE_DIR";
/// Subdirectory under the cache root holding versioned GPU pipeline cache blobs.
pub const PIPELINE_CACHE_SUBDIR: &str = "pipeline_v1";

const PIPELINE_CACHE_MAGIC: &[u8; 4] = b"OWPC";
const PIPELINE_CACHE_VERSION: u32 = 1;
/// Hard safety cap on a persisted pipeline cache blob (64 MiB; **UNVERIFIED** host cap).
const MAX_PIPELINE_CACHE_BYTES: usize = 64 * 1024 * 1024;
const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);
static NEXT_GPU_SESSION_ID: AtomicU64 = AtomicU64::new(1);

fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// Resolves the host disk cache root deterministically across launch working directories:
/// 1. `OPENWILLOW_CACHE_DIR` when set and non-empty;
/// 2. `<repo_root>/local/cache` when `exe_path` sits inside `<repo_root>/target/...` and `<repo_root>/Cargo.toml`
///    exists;
/// 3. relative `local/cache` fallback (**UNVERIFIED** host path policy).
pub fn resolve_cache_root(env_override: Option<&OsStr>, exe_path: Option<&Path>) -> PathBuf {
    if let Some(dir) = env_override
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    if let Some(exe) = exe_path {
        let mut cursor = exe.parent();
        while let Some(dir) = cursor {
            if dir.file_name().is_some_and(|n| n == "target")
                && let Some(repo_root) = dir.parent()
                && repo_root.join("Cargo.toml").is_file()
            {
                return repo_root.join("local").join("cache");
            }
            cursor = dir.parent();
        }
    }
    PathBuf::from("local").join("cache")
}

/// Returns the active GPU pipeline cache directory (`OPENWILLOW_CACHE_DIR/pipeline_v1` or
/// `<repo_root>/local/cache/pipeline_v1`). Returns `None` if `OPENWILLOW_CACHE_DIR` is explicitly
/// set to `"0"`, `"off"`, or `"disable"`.
pub fn pipeline_cache_dir() -> Option<PathBuf> {
    let env_override = std::env::var_os(CACHE_DIR_ENV);
    if let Some(raw) = env_override.as_deref()
        && let Some(text) = raw.to_str()
    {
        let trimmed = text.trim();
        if trimmed.eq_ignore_ascii_case("0")
            || trimmed.eq_ignore_ascii_case("off")
            || trimmed.eq_ignore_ascii_case("disable")
        {
            return None;
        }
    }
    let exe = std::env::current_exe().ok();
    Some(resolve_cache_root(env_override.as_deref(), exe.as_deref()).join(PIPELINE_CACHE_SUBDIR))
}

/// Builds a driver-specific pipeline cache key and file path under `dir`, or `None` when the
/// adapter's backend does not support `wgpu::PipelineCache` (graceful fallback).
pub fn pipeline_cache_file_path(dir: &Path, info: &wgpu::AdapterInfo) -> Option<(String, PathBuf)> {
    let base_key = wgpu::util::pipeline_cache_key(info)?;
    let mut h = FNV1A_OFFSET_BASIS;
    h = fnv1a_64_update(h, info.name.as_bytes());
    h = fnv1a_64_update(h, &[0]);
    h = fnv1a_64_update(h, info.driver.as_bytes());
    h = fnv1a_64_update(h, &[0]);
    h = fnv1a_64_update(h, info.driver_info.as_bytes());
    let full_key = format!("{base_key}_{h:016x}");
    let path = dir.join(format!("{full_key}.owpc"));
    Some((full_key, path))
}

/// Loads and validates a checksum-verified pipeline cache blob from `path`, returning `None` on
/// missing file, corrupt header, version mismatch, key mismatch, truncation, or checksum error.
pub fn load_pipeline_cache_blob(path: &Path, expected_key: &str) -> Option<Vec<u8>> {
    let raw = std::fs::read(path).ok()?;
    if raw.len() < 24 || raw.len() > MAX_PIPELINE_CACHE_BYTES.saturating_add(4096) {
        return None;
    }
    if raw.get(0..4)? != PIPELINE_CACHE_MAGIC {
        return None;
    }
    let version = u32::from_le_bytes(raw.get(4..8)?.try_into().ok()?);
    if version != PIPELINE_CACHE_VERSION {
        return None;
    }
    let key_len = u32::from_le_bytes(raw.get(8..12)?.try_into().ok()?) as usize;
    let payload_len = u32::from_le_bytes(raw.get(12..16)?.try_into().ok()?) as usize;
    let stored_checksum = u64::from_le_bytes(raw.get(16..24)?.try_into().ok()?);
    if key_len == 0 || key_len > 1024 || payload_len > MAX_PIPELINE_CACHE_BYTES {
        return None;
    }
    let expected_total = 24usize.checked_add(key_len)?.checked_add(payload_len)?;
    if raw.len() != expected_total {
        return None;
    }
    let header_meta = raw.get(4..16)?;
    let body = raw.get(24..)?;
    let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, header_meta);
    calc = fnv1a_64_update(calc, body);
    if calc != stored_checksum {
        return None;
    }
    let key_bytes = body.get(..key_len)?;
    if key_bytes != expected_key.as_bytes() {
        return None;
    }
    Some(body.get(key_len..)?.to_vec())
}

/// Persists `payload` under `path` in a versioned, FNV-1a-64 checksummed envelope using an atomic
/// temporary-file write + rename so interrupted runs never leave a corrupt cache file.
pub fn save_pipeline_cache_blob(path: &Path, key: &str, payload: &[u8]) -> Result<(), String> {
    if key.is_empty() || key.len() > 1024 {
        return Err("pipeline cache key length must be in 1..=1024 bytes".into());
    }
    if payload.len() > MAX_PIPELINE_CACHE_BYTES {
        return Err(format!(
            "pipeline cache payload of {} bytes exceeds {MAX_PIPELINE_CACHE_BYTES}-byte limit",
            payload.len()
        ));
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("create pipeline cache dir: {e}"))?;
    }
    let key_len = u32::try_from(key.len()).map_err(|_| "pipeline cache key length overflow")?;
    let payload_len =
        u32::try_from(payload.len()).map_err(|_| "pipeline cache payload length overflow")?;
    let total_cap = 24usize
        .checked_add(key.len())
        .and_then(|n| n.checked_add(payload.len()))
        .ok_or("pipeline cache envelope size overflow")?;
    let mut out = Vec::with_capacity(total_cap);
    out.extend_from_slice(PIPELINE_CACHE_MAGIC);
    out.extend_from_slice(&PIPELINE_CACHE_VERSION.to_le_bytes());
    out.extend_from_slice(&key_len.to_le_bytes());
    out.extend_from_slice(&payload_len.to_le_bytes());
    out.extend_from_slice(&0u64.to_le_bytes()); // checksum placeholder
    out.extend_from_slice(key.as_bytes());
    out.extend_from_slice(payload);
    let header_meta = out.get(4..16).ok_or("pipeline cache header slice out of bounds")?;
    let body = out.get(24..).ok_or("pipeline cache body slice out of bounds")?;
    let mut calc = fnv1a_64_update(FNV1A_OFFSET_BASIS, header_meta);
    calc = fnv1a_64_update(calc, body);
    let checksum_slot = out
        .get_mut(16..24)
        .ok_or("pipeline cache checksum slice out of bounds")?;
    checksum_slot.copy_from_slice(&calc.to_le_bytes());

    let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let file_name = path
        .file_name()
        .and_then(OsStr::to_str)
        .unwrap_or("pipeline_cache.owpc");
    let tmp_path = path.with_file_name(format!("{file_name}.tmp.{pid}.{seq}"));
    std::fs::write(&tmp_path, &out).map_err(|e| format!("write pipeline cache temp file: {e}"))?;
    if let Err(e) = std::fs::rename(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(format!("commit pipeline cache file: {e}"));
    }
    Ok(())
}

/// Ordered single-backend fast-path candidates to probe when `WGPU_BACKEND` is unset, avoiding
/// redundant multi-backend initialization (e.g. EGL/GL on Linux when Vulkan succeeds immediately,
/// or Vulkan/GL on Windows when DX12 succeeds immediately; **UNVERIFIED** host optimization).
///
/// Returns `None` when `env_backend` is explicitly set and non-empty so `wgpu`'s `WGPU_BACKEND`
/// environment override is honored verbatim.
fn preferred_backend_sequence(
    env_backend: Option<&str>,
    enabled: wgpu::Backends,
) -> Option<Vec<wgpu::Backends>> {
    if env_backend.is_some_and(|v| !v.trim().is_empty()) {
        return None;
    }
    #[cfg(target_os = "windows")]
    let raw_order: &[wgpu::Backends] = &[
        wgpu::Backends::DX12,
        wgpu::Backends::VULKAN,
        wgpu::Backends::GL,
    ];
    #[cfg(target_os = "macos")]
    let raw_order: &[wgpu::Backends] = &[
        wgpu::Backends::METAL,
        wgpu::Backends::VULKAN,
        wgpu::Backends::GL,
    ];
    #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
    let raw_order: &[wgpu::Backends] = &[wgpu::Backends::VULKAN, wgpu::Backends::GL];

    let mut out = Vec::with_capacity(raw_order.len() + 1);
    let mut covered = wgpu::Backends::empty();
    for &candidate in raw_order {
        let masked = candidate & enabled;
        if !masked.is_empty() && !out.contains(&masked) {
            out.push(masked);
            covered |= masked;
        }
    }
    let remaining = enabled.difference(covered);
    if !remaining.is_empty() {
        out.push(remaining);
    }
    if out.is_empty() {
        out.push(wgpu::Backends::all());
    }
    Some(out)
}

fn instance_descriptor_for_backend(
    backend: wgpu::Backends,
    display: Option<OwnedDisplayHandle>,
) -> wgpu::InstanceDescriptor {
    let mut desc = match display {
        Some(handle) => wgpu::InstanceDescriptor::new_with_display_handle(Box::new(handle)).with_env(),
        None => wgpu::InstanceDescriptor::new_without_display_handle().with_env(),
    };
    desc.backends = backend;
    desc
}

/// Measured startup timings for [`Gpu::new`] (**UNVERIFIED** host diagnostics).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct GpuStartupTimings {
    pub instance_and_adapter: Duration,
    pub device: Duration,
    pub surface_config: Duration,
    pub total: Duration,
}

/// What the probe and the window run print about the adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct AdapterSummary {
    pub name: String,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
}

impl AdapterSummary {
    pub fn from_info(info: &wgpu::AdapterInfo) -> Self {
        let driver = match (info.driver.is_empty(), info.driver_info.is_empty()) {
            (false, false) => format!("{} {}", info.driver, info.driver_info),
            (false, true) => info.driver.clone(),
            (true, _) => info.driver_info.clone(),
        };
        AdapterSummary {
            name: info.name.clone(),
            backend: format!("{:?}", info.backend),
            device_type: format!("{:?}", info.device_type),
            driver,
        }
    }
}

/// Why the GPU side stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum GpuError {
    /// No adapter matched (no GPU, no driver, or none that can present to the window).
    NoAdapter(String),
    /// The surface could not be created or configured for this window.
    Surface(String),
    /// The adapter refused the device.
    Device(String),
    /// The device was lost after it was created.
    DeviceLost(String),
    /// wgpu reported a validation or out-of-memory error.
    Validation(String),
    /// The renderer plugged in through [`Gpu::render_with`] could not encode its frame.
    Draw(String),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter(m) => write!(f, "no GPU adapter: {m}"),
            GpuError::Surface(m) => write!(f, "window surface: {m}"),
            GpuError::Device(m) => write!(f, "device request refused: {m}"),
            GpuError::DeviceLost(m) => write!(f, "device lost: {m}"),
            GpuError::Validation(m) => write!(f, "wgpu error: {m}"),
            GpuError::Draw(m) => write!(f, "drawing the frame: {m}"),
        }
    }
}

impl std::error::Error for GpuError {}

/// Creates an instance and an adapter with no window, for CI and other machines.
pub fn headless_probe() -> Result<AdapterSummary, GpuError> {
    let env_backend = std::env::var("WGPU_BACKEND").ok();
    if let Some(sequence) =
        preferred_backend_sequence(env_backend.as_deref(), wgpu::Instance::enabled_backend_features())
    {
        let mut last_err: Option<GpuError> = None;
        for backend in sequence {
            let instance = wgpu::Instance::new(instance_descriptor_for_backend(backend, None));
            match block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                ..Default::default()
            })) {
                Ok(adapter) => return Ok(AdapterSummary::from_info(&adapter.get_info())),
                Err(e) => last_err = Some(GpuError::NoAdapter(e.to_string())),
            }
        }
        return Err(last_err.unwrap_or_else(|| GpuError::NoAdapter("no compatible adapter".into())));
    }
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
    let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
        power_preference: wgpu::PowerPreference::HighPerformance,
        ..Default::default()
    }))
    .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
    Ok(AdapterSummary::from_info(&adapter.get_info()))
}

/// What one call to [`Gpu::render`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameOutcome {
    Presented,
    /// No frame this time (minimised or occluded window, a timeout, or a surface that had to be reconfigured).
    Skipped,
}

/// The first fault wgpu reported through a callback.
#[derive(Default)]
struct Faults(Mutex<Option<GpuError>>);

impl Faults {
    fn record(&self, error: GpuError) {
        let mut slot = self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if slot.is_none() {
            *slot = Some(error);
        }
    }

    fn take(&self) -> Option<GpuError> {
        self.0.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).take()
    }
}

/// What [`Gpu::render_with`] calls to encode a frame: the device, the queue, the encoder, the frame's view and its
/// size in pixels.
pub type DrawFrame<'a> = dyn FnMut(
        &wgpu::Device,
        &wgpu::Queue,
        &mut wgpu::CommandEncoder,
        &wgpu::TextureView,
        (u32, u32),
    ) -> Result<(), String>
    + 'a;

/// The device and the window's surface.
pub struct Gpu {
    instance: wgpu::Instance,
    wgpu_adapter: wgpu::Adapter,
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    /// False while the window has a zero-sized drawable area (minimised); nothing is acquired then.
    drawable: bool,
    faults: Arc<Faults>,
    adapter_device_type: wgpu::DeviceType,
    adapter_info: wgpu::AdapterInfo,
    device_session_id: u64,
    pipeline_cache: Option<wgpu::PipelineCache>,
    pipeline_cache_key_and_path: Option<(String, PathBuf)>,
    startup_timings: GpuStartupTimings,
    pub adapter: AdapterSummary,
}

/// Selects the swapchain [`wgpu::PresentMode`] for `vsync` against the surface's reported
/// `supported` modes. When VSync is enabled, prefers [`wgpu::PresentMode::Mailbox`] when supported
/// (tear-free without FIFO's 60->30 FPS quantization cliff and with lower input latency;
/// **UNVERIFIED**), falling back to [`wgpu::PresentMode::AutoVsync`]. When VSync is disabled,
/// selects [`wgpu::PresentMode::AutoNoVsync`].
pub(crate) fn select_present_mode(
    vsync: bool,
    supported: &[wgpu::PresentMode],
) -> wgpu::PresentMode {
    if vsync {
        if supported.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else {
            wgpu::PresentMode::AutoVsync
        }
    } else {
        wgpu::PresentMode::AutoNoVsync
    }
}

/// Returns the companion non-sRGB swapchain view format (`Bgra8Unorm` for `Bgra8UnormSrgb`,
/// `Rgba8Unorm` for `Rgba8UnormSrgb`) when `format` is sRGB and the adapter supports
/// [`wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS`].
///
/// Allows Scaleform UI compositing directly onto a non-sRGB swapchain view in sRGB space
/// (`D3DRS_SRGBWRITEENABLE = FALSE`, matching live-confirmed `ORACLE-LIVE-3`
/// `WillowHUDGFxMovie_4.bEnableGammaCorrection = False`).
pub fn surface_non_srgb_view_formats(
    format: wgpu::TextureFormat,
    downlevel_flags: wgpu::DownlevelFlags,
) -> Vec<wgpu::TextureFormat> {
    if !format.is_srgb()
        || !downlevel_flags.contains(wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS)
    {
        return Vec::new();
    }
    let companion = crate::ui::non_srgb_companion_format(format);
    if companion != format {
        vec![companion]
    } else {
        Vec::new()
    }
}

impl Gpu {
    pub fn new(window: Arc<Window>, display: OwnedDisplayHandle, vsync: bool) -> Result<Gpu, GpuError> {
        let total_started = Instant::now();
        let env_backend = std::env::var("WGPU_BACKEND").ok();
        let (instance, surface, adapter) = if let Some(sequence) = preferred_backend_sequence(
            env_backend.as_deref(),
            wgpu::Instance::enabled_backend_features(),
        ) {
            let mut found = None;
            let mut last_err: Option<GpuError> = None;
            for backend in sequence {
                let instance = wgpu::Instance::new(instance_descriptor_for_backend(
                    backend,
                    Some(display.clone()),
                ));
                let surface = match instance.create_surface(Arc::clone(&window)) {
                    Ok(surface) => surface,
                    Err(e) => {
                        last_err = Some(GpuError::Surface(e.to_string()));
                        continue;
                    }
                };
                match block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: wgpu::PowerPreference::HighPerformance,
                    compatible_surface: Some(&surface),
                    ..Default::default()
                })) {
                    Ok(adapter) => {
                        found = Some((instance, surface, adapter));
                        break;
                    }
                    Err(e) => {
                        last_err = Some(GpuError::NoAdapter(e.to_string()));
                    }
                }
            }
            match found {
                Some(triple) => triple,
                None => {
                    return Err(last_err
                        .unwrap_or_else(|| GpuError::NoAdapter("no compatible adapter".into())));
                }
            }
        } else {
            let instance = wgpu::Instance::new(
                wgpu::InstanceDescriptor::new_with_display_handle_from_env(Box::new(display)),
            );
            let surface = instance
                .create_surface(Arc::clone(&window))
                .map_err(|e| GpuError::Surface(e.to_string()))?;
            let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: Some(&surface),
                ..Default::default()
            }))
            .map_err(|e| GpuError::NoAdapter(e.to_string()))?;
            (instance, surface, adapter)
        };
        let instance_and_adapter = total_started.elapsed();

        let device_started = Instant::now();
        let info = adapter.get_info();
        let adapter_device_type = info.device_type;
        let summary = AdapterSummary::from_info(&info);
        let adapter_features = adapter.features();
        let mut required_features = wgpu::Features::empty();
        if adapter_features.contains(wgpu::Features::TEXTURE_COMPRESSION_BC) {
            required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        }
        if adapter_features.contains(wgpu::Features::PIPELINE_CACHE) {
            required_features |= wgpu::Features::PIPELINE_CACHE;
        }
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("ow-host"),
            required_features,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| GpuError::Device(e.to_string()))?;
        let device_elapsed = device_started.elapsed();

        let faults = Arc::new(Faults::default());
        let on_error = Arc::clone(&faults);
        device.on_uncaptured_error(Arc::new(move |e: wgpu::Error| on_error.record(GpuError::Validation(e.to_string()))));
        let on_lost = Arc::clone(&faults);
        device.set_device_lost_callback(move |reason, message| {
            on_lost.record(GpuError::DeviceLost(format!("{reason:?}: {message}")));
        });

        let pipeline_cache_key_and_path = if device.features().contains(wgpu::Features::PIPELINE_CACHE) {
            pipeline_cache_dir().and_then(|dir| pipeline_cache_file_path(&dir, &info))
        } else {
            None
        };
        // Graceful fallback: `wgpu 30.0.1` marks `Device::create_pipeline_cache` as `unsafe fn`,
        // while workspace `Cargo.toml` enforces `unsafe_code = "forbid"`. Keeping `None` avoids any
        // unsafe block while still exposing `Features::PIPELINE_CACHE`, cache path/envelope tooling,
        // driver-native shader caches, and `SceneRenderer`'s in-process device pipeline cache.
        let pipeline_cache: Option<wgpu::PipelineCache> = None;

        let surface_started = Instant::now();
        let size = window.inner_size();
        let mut config = surface
            .get_default_config(&adapter, size.width.max(1), size.height.max(1))
            .ok_or_else(|| GpuError::Surface("the adapter cannot present to this window".into()))?;
        let caps = surface.get_capabilities(&adapter);
        config.present_mode = select_present_mode(vsync, &caps.present_modes);
        // An sRGB format when the adapter offers one (lane H2's renderer writes linear colour).
        if let Some(&srgb) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = srgb;
        }
        // Request the companion non-sRGB swapchain view format (e.g. `Bgra8Unorm` for
        // `Bgra8UnormSrgb`) so `UiCompositor` can blend BL2 Scaleform HUD directly in sRGB space
        // (`D3DRS_SRGBWRITEENABLE = FALSE`; live-confirmed `ORACLE-LIVE-3`). Gracefully fall back
        // to empty `view_formats` if a backend/driver rejects companion surface views.
        config.view_formats = surface_non_srgb_view_formats(
            config.format,
            adapter.get_downlevel_capabilities().flags,
        );
        if !config.view_formats.is_empty() {
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            surface.configure(&device, &config);
            if block_on(scope.pop()).is_some() {
                config.view_formats.clear();
                surface.configure(&device, &config);
            }
        } else {
            surface.configure(&device, &config);
        }
        let surface_config = surface_started.elapsed();
        let startup_timings = GpuStartupTimings {
            instance_and_adapter,
            device: device_elapsed,
            surface_config,
            total: total_started.elapsed(),
        };
        let device_session_id = NEXT_GPU_SESSION_ID.fetch_add(1, Ordering::Relaxed);
        let gpu = Gpu {
            instance,
            wgpu_adapter: adapter,
            window,
            surface,
            device,
            queue,
            config,
            drawable: size.width > 0 && size.height > 0,
            faults,
            adapter_device_type,
            adapter_info: info,
            device_session_id,
            pipeline_cache,
            pipeline_cache_key_and_path,
            startup_timings,
            adapter: summary,
        };
        gpu.check()?;
        Ok(gpu)
    }

    /// The wgpu adapter's [`wgpu::DeviceType`] (integrated, discrete, virtual, CPU, or other), captured once when
    /// the adapter was selected (lane PERF-R2-WIRE-IGPU-AND-RAM; AI-assisted (Antigravity / Gemini 4 Neon)).
    pub fn adapter_device_type(&self) -> wgpu::DeviceType {
        self.adapter_device_type
    }

    /// Full [`wgpu::AdapterInfo`] captured when the adapter was selected.
    pub fn adapter_info(&self) -> &wgpu::AdapterInfo {
        &self.adapter_info
    }

    /// Unique monotonically increasing session ID for this [`Gpu`]'s `wgpu::Device`, used to scope
    /// in-process shared shader/pipeline caches cleanly without ever colliding across `wgpu::Instance`s.
    pub fn device_session_id(&self) -> u64 {
        self.device_session_id
    }

    /// Whether the active device enabled [`wgpu::Features::PIPELINE_CACHE`] and the backend provides a
    /// [`wgpu::util::pipeline_cache_key`].
    pub fn supports_pipeline_cache(&self) -> bool {
        self.device.features().contains(wgpu::Features::PIPELINE_CACHE)
            && wgpu::util::pipeline_cache_key(&self.adapter_info).is_some()
    }

    /// Active [`wgpu::PipelineCache`], or `None` when unsupported by the driver or unavailable under
    /// `unsafe_code = "forbid"`.
    pub fn pipeline_cache(&self) -> Option<&wgpu::PipelineCache> {
        self.pipeline_cache.as_ref()
    }

    /// Resolved on-disk cache path under `local/cache/pipeline_v1/` when pipeline caching is supported.
    pub fn pipeline_cache_path(&self) -> Option<&Path> {
        self.pipeline_cache_key_and_path.as_ref().map(|(_, p)| p.as_path())
    }

    /// Persists the active [`wgpu::PipelineCache`] data atomically to disk when present. Returns
    /// `Ok(true)` if a blob was written, `Ok(false)` when no cache handle or data was available.
    pub fn persist_pipeline_cache(&self) -> Result<bool, String> {
        let (Some(cache), Some((key, path))) =
            (self.pipeline_cache.as_ref(), self.pipeline_cache_key_and_path.as_ref())
        else {
            return Ok(false);
        };
        let Some(data) = cache.get_data() else {
            return Ok(false);
        };
        save_pipeline_cache_blob(path, key, &data)?;
        Ok(true)
    }

    /// Startup timings recorded during [`Gpu::new`].
    pub fn startup_timings(&self) -> GpuStartupTimings {
        self.startup_timings
    }

    /// The present mode selected for the swapchain (`Mailbox` when VSync is enabled and supported,
    /// otherwise `AutoVsync`, or `AutoNoVsync` when VSync is disabled).
    pub fn present_mode(&self) -> wgpu::PresentMode {
        self.config.present_mode
    }

    /// Updates the swapchain VSync presentation mode live (`Mailbox` when supported, else
    /// `AutoVsync`, vs `AutoNoVsync`) without restarting the host. Reconfigures the surface
    /// immediately when drawable and returns `true` if the present mode changed.
    pub fn set_vsync(&mut self, vsync: bool) -> bool {
        let caps = self.surface.get_capabilities(&self.wgpu_adapter);
        let desired = select_present_mode(vsync, &caps.present_modes);
        if self.config.present_mode == desired {
            return false;
        }
        self.config.present_mode = desired;
        if self.drawable {
            self.surface.configure(&self.device, &self.config);
        }
        true
    }

    /// Reconfigures the surface for a new drawable size; a zero size pauses drawing until the next non-zero one.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.drawable = width > 0 && height > 0;
        if self.drawable {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&self.device, &self.config);
        }
    }

    /// The wgpu instance owning this [`Gpu`]'s surface and adapter.
    pub fn instance(&self) -> &wgpu::Instance {
        &self.instance
    }

    /// The live [`wgpu::Adapter`] that created this [`Gpu`]'s device and swapchain.
    pub fn wgpu_adapter(&self) -> &wgpu::Adapter {
        &self.wgpu_adapter
    }

    /// The device, for a renderer to upload with (lane H2's seam).
    pub fn device(&self) -> &wgpu::Device {
        &self.device
    }

    /// The queue, for a renderer to upload with.
    pub fn queue(&self) -> &wgpu::Queue {
        &self.queue
    }

    /// The surface's texture format, which a renderer's pipelines target.
    pub fn format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    /// Returns `true` when the swapchain surface is configured with a non-sRGB companion view
    /// format (`Bgra8Unorm` / `Rgba8Unorm`) so UI compositing can blend directly in sRGB space.
    pub fn supports_non_srgb_surface_view(&self) -> bool {
        let companion = crate::ui::non_srgb_companion_format(self.config.format);
        self.config.format.is_srgb()
            && companion != self.config.format
            && self.config.view_formats.contains(&companion)
    }

    /// Preferred render-target format for Scaleform sRGB-space UI compositing on this surface
    /// (`Bgra8Unorm` / `Rgba8Unorm` when available, else [`Self::format`]).
    pub fn ui_target_format(&self) -> wgpu::TextureFormat {
        if self.supports_non_srgb_surface_view() {
            crate::ui::non_srgb_companion_format(self.config.format)
        } else {
            self.config.format
        }
    }

    /// Creates a non-sRGB [`wgpu::TextureView`] aliasing `texture` when `texture` is sRGB and its
    /// `view_formats` allows its non-sRGB companion (`Bgra8Unorm` / `Rgba8Unorm`).
    pub fn create_non_srgb_view(&self, texture: &wgpu::Texture) -> Option<wgpu::TextureView> {
        crate::ui::try_create_non_srgb_view_for_texture(&self.device, texture)
    }

    /// Clears the next frame to `clear` (linear RGBA) and presents it.
    pub fn render(&mut self, clear: [f64; 4]) -> Result<FrameOutcome, GpuError> {
        if !clear.iter().all(|c| c.is_finite()) {
            return Err(GpuError::Draw("clear color contains non-finite component".into()));
        }
        let [r, g, b, a] = clear;
        self.render_with(&mut |_, _, encoder, view, _| {
            drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            }));
            Ok(())
        })
    }

    /// Acquires the next frame, lets `draw` encode into it (the device, the queue, the encoder, the frame's view and
    /// its size in pixels) and presents it. An error of `draw` is [`GpuError::Draw`]; nothing is presented then.
    pub fn render_with(
        &mut self,
        draw: &mut DrawFrame<'_>,
    ) -> Result<FrameOutcome, GpuError> {
        self.check()?;
        if !self.drawable {
            return Ok(FrameOutcome::Skipped);
        }
        let (frame, suboptimal) = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame) => (frame, false),
            wgpu::CurrentSurfaceTexture::Suboptimal(frame) => (frame, true),
            wgpu::CurrentSurfaceTexture::Timeout | wgpu::CurrentSurfaceTexture::Occluded => {
                return Ok(FrameOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Outdated => {
                if self.config.width > 0 && self.config.height > 0 {
                    self.surface.configure(&self.device, &self.config);
                }
                return Ok(FrameOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Lost => {
                self.surface = self
                    .instance
                    .create_surface(Arc::clone(&self.window))
                    .map_err(|e| GpuError::Surface(e.to_string()))?;
                if self.config.width > 0 && self.config.height > 0 {
                    self.surface.configure(&self.device, &self.config);
                }
                return Ok(FrameOutcome::Skipped);
            }
            wgpu::CurrentSurfaceTexture::Validation => {
                return Err(self
                    .faults
                    .take()
                    .unwrap_or_else(|| GpuError::Validation("acquiring the next frame failed validation".into())));
            }
        };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder =
            self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("ow-host frame") });
        let size = (self.config.width, self.config.height);
        draw(&self.device, &self.queue, &mut encoder, &view, size).map_err(GpuError::Draw)?;
        self.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.queue.present(frame);
        if suboptimal && self.config.width > 0 && self.config.height > 0 {
            self.surface.configure(&self.device, &self.config);
        }
        self.check()?;
        Ok(FrameOutcome::Presented)
    }

    fn check(&self) -> Result<(), GpuError> {
        match self.faults.take() {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        crate::render::evict_device_resource_cache(self.device_session_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_adapter_info(backend: wgpu::Backend, device_type: wgpu::DeviceType) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: "Test GPU".into(),
            vendor: 0x10de,
            device: 0x2786,
            device_type,
            driver: "drv".into(),
            driver_info: "1.0".into(),
            backend,
            device_pci_bus_id: String::new(),
            subgroup_min_size: 0,
            subgroup_max_size: 0,
            transient_saves_memory: Some(false),
            limit_bucket: None,
        }
    }

    #[test]
    fn the_first_fault_is_kept() {
        let faults = Faults::default();
        faults.record(GpuError::Validation("first".into()));
        faults.record(GpuError::DeviceLost("second".into()));
        assert_eq!(faults.take(), Some(GpuError::Validation("first".into())));
        assert_eq!(faults.take(), None);
    }

    #[test]
    fn errors_read_as_one_line() {
        assert_eq!(GpuError::NoAdapter("none found".into()).to_string(), "no GPU adapter: none found");
        assert_eq!(GpuError::DeviceLost("Unknown: reset".into()).to_string(), "device lost: Unknown: reset");
    }

    #[test]
    fn adapter_summary_formats_integrated_and_discrete_device_types() {
        let mut info = synthetic_adapter_info(wgpu::Backend::Vulkan, wgpu::DeviceType::IntegratedGpu);
        let igpu = AdapterSummary::from_info(&info);
        assert_eq!(igpu.device_type, "IntegratedGpu");
        assert_eq!(igpu.driver, "drv 1.0");
        info.device_type = wgpu::DeviceType::DiscreteGpu;
        let dgpu = AdapterSummary::from_info(&info);
        assert_eq!(dgpu.device_type, "DiscreteGpu");
    }

    #[test]
    fn preferred_backend_sequence_tries_primary_native_first_and_honors_env_override() {
        // Explicit WGPU_BACKEND env var disables override so wgpu reads it verbatim.
        assert_eq!(
            preferred_backend_sequence(Some("vulkan"), wgpu::Backends::VULKAN | wgpu::Backends::GL),
            None
        );
        assert_eq!(
            preferred_backend_sequence(Some("gl"), wgpu::Backends::VULKAN | wgpu::Backends::GL),
            None
        );

        // Blank or unset env var builds single-backend native-first order without probing GL up front.
        let both = wgpu::Backends::VULKAN | wgpu::Backends::GL | wgpu::Backends::DX12 | wgpu::Backends::METAL;
        let seq = preferred_backend_sequence(None, both).expect("native sequence");
        assert!(!seq.is_empty());
        let blank_seq = preferred_backend_sequence(Some("   "), both).expect("blank env sequence");
        assert_eq!(seq, blank_seq);
        #[cfg(target_os = "windows")]
        assert_eq!(seq[0], wgpu::Backends::DX12);
        #[cfg(target_os = "macos")]
        assert_eq!(seq[0], wgpu::Backends::METAL);
        #[cfg(all(not(target_os = "windows"), not(target_os = "macos")))]
        assert_eq!(seq[0], wgpu::Backends::VULKAN);
        // Primary probe must be a single backend (not GL bundled with Vulkan/DX12).
        assert!(!seq[0].contains(wgpu::Backends::GL));
    }

    #[test]
    fn resolve_cache_root_prefers_env_then_repo_target_then_relative() {
        let env_dir = std::ffi::OsStr::new("/tmp/ow_custom_cache_test");
        assert_eq!(
            resolve_cache_root(Some(env_dir), None),
            PathBuf::from("/tmp/ow_custom_cache_test")
        );

        let stamp = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!("ow_gpu_cache_root_{}_{}", std::process::id(), stamp));
        let fake_exe = root.join("target").join("release").join("ow-host");
        std::fs::create_dir_all(fake_exe.parent().unwrap()).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[workspace]\n").unwrap();
        assert_eq!(
            resolve_cache_root(None, Some(&fake_exe)),
            root.join("local").join("cache")
        );
        let _ = std::fs::remove_dir_all(&root);

        assert_eq!(
            resolve_cache_root(None, Some(Path::new("/nonexistent/bin/ow-host"))),
            PathBuf::from("local").join("cache")
        );
    }

    #[test]
    fn pipeline_cache_file_path_keys_vulkan_and_skips_unsupported_backends() {
        let dir = Path::new("/tmp/ow_pipeline_v1");
        let vk = synthetic_adapter_info(wgpu::Backend::Vulkan, wgpu::DeviceType::DiscreteGpu);
        let (key1, path1) = pipeline_cache_file_path(dir, &vk).expect("Vulkan supports pipeline cache key");
        assert!(key1.contains("wgpu_pipeline_cache_vulkan"));
        assert!(path1.starts_with(dir));

        // Changing driver version produces a distinct key so stale driver blobs never collide.
        let mut vk_new = vk.clone();
        vk_new.driver_info = "2.0".into();
        let (key2, path2) = pipeline_cache_file_path(dir, &vk_new).expect("updated Vulkan key");
        assert_ne!(key1, key2);
        assert_ne!(path1, path2);

        // Backends without wgpu::PipelineCache support (e.g. GL, DX12) fall back gracefully to None.
        let gl = synthetic_adapter_info(wgpu::Backend::Gl, wgpu::DeviceType::DiscreteGpu);
        assert!(pipeline_cache_file_path(dir, &gl).is_none());
    }

    #[test]
    fn pipeline_cache_blob_roundtrip_key_mismatch_and_corruption_recovery() {
        let stamp = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("ow_pcache_test_{}_{}", std::process::id(), stamp));
        let path = dir.join("vk_test.owpc");
        let payload = vec![0x42u8, 0x10, 0x99, 0x00, 0xfe, 0xca];

        save_pipeline_cache_blob(&path, "vk_key_1", &payload).expect("save blob");
        assert_eq!(load_pipeline_cache_blob(&path, "vk_key_1"), Some(payload.clone()));
        // Mismatched adapter key is rejected cleanly.
        assert_eq!(load_pipeline_cache_blob(&path, "vk_key_other"), None);

        // Flipping one payload byte fails checksum validation cleanly.
        let mut corrupted = std::fs::read(&path).unwrap();
        let last = corrupted.len() - 1;
        corrupted[last] ^= 0x01;
        std::fs::write(&path, &corrupted).unwrap();
        assert_eq!(load_pipeline_cache_blob(&path, "vk_key_1"), None);

        // Truncated file recovers cleanly as None.
        std::fs::write(&path, &corrupted[..12]).unwrap();
        assert_eq!(load_pipeline_cache_blob(&path, "vk_key_1"), None);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn surface_non_srgb_view_formats_selects_companion_only_when_supported() {
        let supported = wgpu::DownlevelFlags::SURFACE_VIEW_FORMATS;
        assert_eq!(
            surface_non_srgb_view_formats(wgpu::TextureFormat::Bgra8UnormSrgb, supported),
            vec![wgpu::TextureFormat::Bgra8Unorm]
        );
        assert_eq!(
            surface_non_srgb_view_formats(wgpu::TextureFormat::Rgba8UnormSrgb, supported),
            vec![wgpu::TextureFormat::Rgba8Unorm]
        );
        // Without SURFACE_VIEW_FORMATS support, gracefully returns empty so surface.configure never fails.
        assert!(
            surface_non_srgb_view_formats(
                wgpu::TextureFormat::Bgra8UnormSrgb,
                wgpu::DownlevelFlags::empty()
            )
            .is_empty()
        );
        // Non-sRGB surface formats need no companion view format.
        assert!(
            surface_non_srgb_view_formats(wgpu::TextureFormat::Bgra8Unorm, supported).is_empty()
        );
        assert!(
            surface_non_srgb_view_formats(wgpu::TextureFormat::Rgba8Unorm, supported).is_empty()
        );
    }

    #[test]
    fn select_present_mode_prefers_mailbox_when_vsync_enabled_and_supported() {
        let with_mailbox = [
            wgpu::PresentMode::Fifo,
            wgpu::PresentMode::Mailbox,
            wgpu::PresentMode::Immediate,
        ];
        assert_eq!(
            select_present_mode(true, &with_mailbox),
            wgpu::PresentMode::Mailbox
        );
        assert_eq!(
            select_present_mode(false, &with_mailbox),
            wgpu::PresentMode::AutoNoVsync
        );

        let fifo_only = [wgpu::PresentMode::Fifo, wgpu::PresentMode::FifoRelaxed];
        assert_eq!(
            select_present_mode(true, &fifo_only),
            wgpu::PresentMode::AutoVsync
        );
        assert_eq!(
            select_present_mode(false, &fifo_only),
            wgpu::PresentMode::AutoNoVsync
        );

        assert_eq!(select_present_mode(true, &[]), wgpu::PresentMode::AutoVsync);
        assert_eq!(
            select_present_mode(false, &[]),
            wgpu::PresentMode::AutoNoVsync
        );
    }
}
