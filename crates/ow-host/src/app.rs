//! Owner: lane H1. The window and the frame loop: a winit event loop on the main thread, one simulation step and one
//! frame per redraw.
//!
//! AI-assisted (Claude Code).
//!
//! Each redraw: the commands gathered since the last one (resizes, a close request) and the real time since the last
//! redraw go to [`Simulation::step`]; the [`Snapshot`] it returns is all the renderer reads. Redraws are asked for
//! continuously; with vsync, acquiring the next frame paces the loop. While no frame can be drawn (minimised or
//! occluded window) the loop waits [`SKIP_WAIT`] between tries instead of spinning.
//!
//! **Play input** (lane H4-PLAY, [`run_play`]): with an [`InputCollector`] the window's keys, clicks, focus and raw
//! mouse motion go to it, and each redraw sends its [`HostCommand::Play`] message before the step. The cursor is
//! grabbed while the collector wants it: locked if the platform allows, else confined to the window, else left free
//! and visible with the raw mouse motion still turning the view ([`Grab::Refused`], the typed fallback). Every change
//! is kept in [`RunReport::cursor`]. A snapshot that says `finished` ends the run as [`Outcome::Completed`] after its
//! frame is presented, or after [`FINISHED_SKIP_LIMIT`] frames in a row that could not be presented. A window that
//! gets no redraw at all (some minimised windows) never counts a skip, so such a run still waits; UNVERIFIED in a real
//! window.
//!
//! A `--frames` run has a deadline ([`frames_time_limit`], or `--time-limit`). It is checked on every wake-up of the
//! loop, not only on redraws, and the loop always asks to be woken by it: a minimised window may get no redraw at all,
//! and the run must still end.

use std::cell::Cell;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, KeyEvent, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::gpu::{AdapterSummary, FrameOutcome, Gpu};
use crate::loading_screen::{LoadingFadeState, LoadingProgress, LoadingScreenRenderer};
use crate::play::InputCollector;
use crate::render::Drawer;
use crate::sim::{HostCommand, Simulation};
use crate::stats::{FrameTimer, MAX_SAMPLES};

pub const WINDOW_TITLE: &str = "BL2_ReBased";
/// The window's first inner size, in logical pixels.
pub const WINDOW_SIZE: (u32, u32) = (1280, 720);
/// How long the loop waits after a frame it could not draw.
pub const SKIP_WAIT: Duration = Duration::from_millis(10);
/// Maximum single-frame delta time forwarded to simulation and rendering (`250 ms`; **UNVERIFIED**
/// host frame-pacing safety cap). Prevents tab-out, window drag, debugger pauses, or long shader
/// hitches from causing spiral-of-death or huge simulation jumps.
pub const MAX_FRAME_DT: Duration = Duration::from_millis(250);

/// Clamps a frame delta duration to [`MAX_FRAME_DT`] so hitches or backgrounding never inject
/// runaway elapsed time into simulation steps or animations (**UNVERIFIED** host safety clamp).
pub fn clamp_frame_dt(dt: Duration) -> Duration {
    dt.min(MAX_FRAME_DT)
}
/// How many frames in a row a finished simulation may fail to present (a minimised or hidden window) before the run
/// ends without a last presented frame: about a second at [`SKIP_WAIT`] (review r1 of PR #355).
pub const FINISHED_SKIP_LIMIT: u32 = 100;

/// Whether a run whose simulation says `finished` ends now: on a presented frame at once, else after
/// [`FINISHED_SKIP_LIMIT`] frames in a row that could not be presented.
pub fn finished_run_ends(finished: bool, presented: bool, skips_since_finished: u32) -> bool {
    finished && (presented || skips_since_finished >= FINISHED_SKIP_LIMIT)
}
/// The fixed part of a `--frames` run's default time limit.
pub const FRAMES_TIME_BASE: Duration = Duration::from_secs(60);
/// The part of the default limit per frame asked for: a whole second, about 4 times the slowest frame seen so far
/// (252 ms with vsync on a sleeping display, 2026-11-16).
pub const FRAMES_TIME_PER_FRAME: Duration = Duration::from_secs(1);

/// The default time limit of `--frames n`: [`FRAMES_TIME_BASE`] plus [`FRAMES_TIME_PER_FRAME`] for each frame (360 s
/// for 300). A run that has not presented its frames by then stops with an error (a window kept minimised, say).
pub fn frames_time_limit(n: u32) -> Duration {
    FRAMES_TIME_BASE.saturating_add(FRAMES_TIME_PER_FRAME.saturating_mul(n))
}

/// How to run the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunOptions {
    /// Stop after this many presented frames; `None` runs until the window is closed.
    pub frames: Option<u32>,
    pub vsync: bool,
    /// Replaces [`frames_time_limit`] for a `--frames` run; ignored without `frames`.
    pub time_limit: Option<Duration>,
}

impl RunOptions {
    /// The time limit of a `--frames` run; `None` for a run until closed.
    pub fn limit(&self) -> Option<Duration> {
        self.frames.map(|n| self.time_limit.unwrap_or_else(|| frames_time_limit(n)))
    }
}

/// How the run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Outcome {
    /// `--frames N` presented its N frames.
    Completed,
    /// The window was closed (by the user, or the system).
    Closed,
    /// A window, GPU or simulation error stopped the loop.
    Failed(String),
}

/// What the cursor grab got.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Grab {
    /// Not grabbed (never asked, or let go).
    Released,
    /// Locked in place and hidden.
    Locked,
    /// Kept inside the window and hidden (the platform refused a lock).
    Confined,
    /// The platform refused both; the cursor stays free and visible until a subsequent retry succeeds.
    /// The platform's reason.
    Refused(String),
}

impl Grab {
    /// True only when the platform actively holds a cursor grab (`Locked` or `Confined`).
    ///
    /// Returns `false` for both `Released` and `Refused` so transient OS cursor-grab refusals
    /// (e.g. immediately after a single-window `Menumap -> Glacial_P` transition) retry cleanly
    /// on the next frame instead of locking out mouse look.
    pub const fn is_grabbed(&self) -> bool {
        matches!(self, Self::Locked | Self::Confined)
    }
}

/// What a run did, for the binary to print.
#[derive(Debug, Clone)]
pub struct RunReport {
    pub outcome: Outcome,
    pub adapter: Option<AdapterSummary>,
    pub present_mode: Option<String>,
    pub presented: u64,
    pub skipped: u64,
    /// Wall-clock intervals between successive presents: all of them counted, at most [`MAX_SAMPLES`] kept for the
    /// median, and none kept by a run until closed.
    pub timer: FrameTimer,
    /// From the first present to the last.
    pub elapsed: Duration,
    /// Each cursor grab change of a play run, in order.
    pub cursor: Vec<Grab>,
}

/// Optional adapter-configuration extension for [`Drawer`] implementations (lane PERF-R2-WIRE-IGPU-AND-RAM;
/// AI-assisted (Antigravity / Gemini 4 Neon)). Defined here so callers can wire the active wgpu adapter's
/// [`wgpu::DeviceType`] into drawers without modifying `crate::render::Drawer`.
pub trait AdapterDrawer: Drawer {
    /// Notifies the drawer of the active wgpu adapter's [`wgpu::DeviceType`]. Defaults to a no-op.
    fn configure_adapter(&mut self, _device_type: wgpu::DeviceType) {}
    /// Shares the live [`wgpu::Instance`] and [`wgpu::Adapter`] with drawers that host secondary
    /// Scaleform stages (e.g. `UI_Lobby_LoadCharacter.LoadCharacter`) without creating a duplicate
    /// instance or calling `request_adapter`. Defaults to a no-op.
    fn configure_wgpu_context(&mut self, _instance: wgpu::Instance, _adapter: wgpu::Adapter) {}
    /// Optional live presentation settings `(vsync, fps_cap)` requested by the drawer (e.g. from
    /// `Options -> Video` in `PlayDrawer`), applied dynamically to the swapchain & frame pacer
    /// without restarting. Defaults to `None` (keep CLI defaults).
    fn desired_presentation_settings(&self) -> Option<(bool, Option<u32>)> {
        None
    }
    /// Optional live borderless fullscreen mode requested by the drawer (`Options -> Video ->
    /// Display Mode`), applied dynamically to the `winit` window without restarting.
    fn desired_borderless_fullscreen(&self) -> Option<bool> {
        None
    }
}

struct PlainDrawer(Box<dyn Drawer>);

impl Drawer for PlainDrawer {
    fn window_size(&self) -> Option<(u32, u32)> {
        self.0.window_size()
    }

    fn attach(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
    ) -> Result<(), String> {
        self.0.attach(device, queue, format)
    }

    fn window_event(&mut self, event: &WindowEvent) {
        self.0.window_event(event);
    }

    fn snapshot(&mut self, snapshot: &crate::sim::Snapshot) {
        self.0.snapshot(snapshot);
    }

    fn mouse_motion(&mut self, dx: f64, dy: f64) {
        self.0.mouse_motion(dx, dy);
    }

    fn encode(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
    ) -> Result<(), String> {
        self.0.encode(device, queue, encoder, target, size, dt)
    }

    fn presented(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Result<(), String> {
        self.0.presented(device, queue)
    }
}

impl AdapterDrawer for PlainDrawer {}

thread_local! {
    static ATTACHING_ADAPTER_DEVICE_TYPE: Cell<Option<wgpu::DeviceType>> = const { Cell::new(None) };
    static ATTACHING_GPU_SESSION_ID: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Returns the active wgpu adapter's [`wgpu::DeviceType`] while [`App::open`] is running [`Drawer::attach`],
/// allowing [`Drawer`] implementations passed via [`run_play`] / [`run_with`] to observe the real adapter tier.
pub fn attaching_adapter_device_type() -> Option<wgpu::DeviceType> {
    ATTACHING_ADAPTER_DEVICE_TYPE.with(Cell::get)
}

/// Returns the active [`Gpu::device_session_id`] while [`App`] is running [`Drawer::attach`],
/// allowing renderers to reuse compiled `ShaderModule`s and `RenderPipeline`s across persistent-window
/// map transitions without colliding across separate `wgpu::Instance`s.
pub fn attaching_gpu_session_id() -> Option<u64> {
    ATTACHING_GPU_SESSION_ID.with(Cell::get)
}

struct AttachAdapterScope {
    prev_device_type: Option<wgpu::DeviceType>,
    prev_session_id: Option<u64>,
}

impl AttachAdapterScope {
    fn enter(device_type: wgpu::DeviceType, session_id: Option<u64>) -> Self {
        let prev_device_type =
            ATTACHING_ADAPTER_DEVICE_TYPE.with(|cell| cell.replace(Some(device_type)));
        let prev_session_id =
            ATTACHING_GPU_SESSION_ID.with(|cell| cell.replace(session_id));
        Self {
            prev_device_type,
            prev_session_id,
        }
    }
}

impl Drop for AttachAdapterScope {
    fn drop(&mut self) {
        ATTACHING_ADAPTER_DEVICE_TYPE.with(|cell| cell.set(self.prev_device_type));
        ATTACHING_GPU_SESSION_ID.with(|cell| cell.set(self.prev_session_id));
    }
}

/// Runs the event loop on this (the main) thread until the run ends. Errors before the loop starts (no display, an
/// event loop already made) come back as `Err`; everything after is in the report's [`Outcome`].
pub fn run<S: Simulation>(options: RunOptions, sim: S) -> Result<RunReport, String> {
    run_with(options, sim, None)
}

/// [`run`] with a renderer plugged in (lane H2's seam): `drawer` is attached once the device exists, draws each
/// frame instead of the simulation's clear colour, and hears the window's input. With `None` this is [`run`].
pub fn run_with<S: Simulation>(
    options: RunOptions,
    sim: S,
    drawer: Option<Box<dyn Drawer>>,
) -> Result<RunReport, String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot start the event loop: {e}"))?;
    let mut app = App::new(options, sim);
    app.drawer = drawer.map(|d| Box::new(PlainDrawer(d)) as Box<dyn AdapterDrawer>);
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    Ok(app.report)
}

/// [`run_with`] for the play mode: the window's input goes to `input` (module documentation).
pub fn run_play<S: Simulation>(
    options: RunOptions,
    sim: S,
    drawer: Option<Box<dyn Drawer>>,
    input: InputCollector,
) -> Result<RunReport, String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot start the event loop: {e}"))?;
    let mut app = App::new(options, sim);
    app.drawer = drawer.map(|d| Box::new(PlainDrawer(d)) as Box<dyn AdapterDrawer>);
    app.input = Some(input);
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    Ok(app.report)
}

/// [`run_play`] with an [`AdapterDrawer`] so [`AdapterDrawer::configure_adapter`] receives the real wgpu adapter's
/// [`wgpu::DeviceType`] directly before and after [`Drawer::attach`].
pub fn run_play_with_adapter<S: Simulation, D: AdapterDrawer + 'static>(
    options: RunOptions,
    sim: S,
    drawer: D,
    input: InputCollector,
) -> Result<RunReport, String> {
    let event_loop = EventLoop::new().map_err(|e| format!("cannot start the event loop: {e}"))?;
    let mut app = App::new(options, sim);
    app.drawer = Some(Box::new(drawer));
    app.input = Some(input);
    event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"))?;
    Ok(app.report)
}

/// Result produced on the main thread when background map loading completes: the live [`Simulation`],
/// its [`AdapterDrawer`], and its [`InputCollector`].
pub type LoadedPlaySession<S, D> = (S, D, InputCollector);

/// Optional startup intro controller attached to a [`PendingLoadingSession`] (e.g. lane W6-9
/// `StartupIntroState`) so an animated splash/logo sequence presents seamlessly on frame 0 in the
/// same OS window while the background map loader runs, handles skip input, and hands off cleanly
/// to the loading screen or live gameplay the millisecond it completes (**UNVERIFIED** host seam).
pub trait StartupIntroHook {
    /// Returns `true` while the intro still owns presentation; returning `false` hands off
    /// immediately to the loading screen (if still loading) or live gameplay (if ready).
    fn is_active(&self) -> bool;
    /// Returns `true` if the user cancelled/backed out of the intro or character-select stage
    /// (e.g. `Esc` on `CharacterSelectRedux`) so [`App`] aborts entering the loading map cleanly
    /// without running `build_session` and routes through [`PendingLoadingSession::with_on_cancel`].
    fn was_cancelled(&self) -> bool {
        false
    }
    /// Forwards window input (e.g. Space/Enter/Escape/mouse click to skip) while active.
    fn window_event(&mut self, _event: &WindowEvent) {}
    /// Notifies the intro whether the background loader has signaled ready (`is_ready()`).
    fn set_loader_ready(&mut self, _ready: bool) {}
    /// Invoked once right before the intro hook is dropped and `build_session` runs on the main
    /// thread (allowing e.g. `CharacterSelectStage` to flush a confirmed character selection and
    /// stop menu audio deterministically before gameplay attaches).
    fn on_handoff(&mut self) {}
    /// Encodes one intro frame onto the swapchain `target`. Returning `Ok(false)` falls through to
    /// [`LoadingScreenRenderer`] for this frame.
    #[allow(clippy::too_many_arguments)]
    fn encode(
        &mut self,
        instance: &wgpu::Instance,
        adapter: &wgpu::Adapter,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        target: &wgpu::TextureView,
        size: (u32, u32),
        dt: Duration,
        progress: &LoadingProgress,
    ) -> Result<bool, String>;
}

/// Background map-loading job ready to attach to the single persistent OS [`Window`] and [`Gpu`]
/// owned by [`run_play_persistent`] (AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host presentation).
pub struct PendingLoadingSession<S> {
    phase: LoadingPhase<S>,
}

impl<S> PendingLoadingSession<S> {
    /// Attaches an optional [`StartupIntroHook`] (e.g. `StartupIntroState` from lane W6-9) that
    /// presents on frame 0 in the same OS window while the background loader runs and hands off
    /// cleanly once completed or skipped.
    pub fn with_startup_intro(mut self, intro: Box<dyn StartupIntroHook>) -> Self {
        self.phase.startup_intro = Some(intro);
        self
    }

    /// Registers a main-thread cancel callback invoked if [`StartupIntroHook::was_cancelled`]
    /// returns `true` (e.g. backing out of `CharacterSelectRedux` via `Esc`), aborting the
    /// loading map before `build_session` runs and optionally transitioning directly into a
    /// replacement session (such as returning cleanly to `Menumap`).
    pub fn with_on_cancel<F>(mut self, on_cancel: F) -> Self
    where
        F: FnOnce() -> Result<Option<PendingLoadingSession<S>>, String> + 'static,
    {
        self.phase.on_cancel = Some(Box::new(on_cancel));
        self
    }

    /// Enables a smooth loading screen fade-out of `fade_duration` after `shutoff_delay` once the
    /// background loader finishes (after at least one loading frame has been presented), instead
    /// of a single-frame hard cut (**UNVERIFIED** host presentation polish).
    pub fn with_smooth_fade_out(mut self, shutoff_delay: Duration, fade_duration: Duration) -> Self {
        if fade_duration > Duration::ZERO {
            self.phase.fade_out = Some(LoadingFadeState::new(
                shutoff_delay.as_secs_f32(),
                fade_duration.as_secs_f32(),
            ));
        }
        self
    }

    /// Returns `true` as soon as the background loader has delivered its result (non-blocking).
    pub fn is_ready(&self) -> bool {
        self.phase.is_ready()
    }
}

/// Callback invoked on the main thread when a session inside [`run_play_persistent`] finishes
/// cleanly: returns `Ok(Some(next))` to transition immediately into the next map's animated
/// loading screen inside the **exact same OS window and wgpu device** (preserving window size,
/// position, maximized state, and borderless fullscreen), or `Ok(None)` to exit the event loop.
pub type SessionTransitionFn<S> =
    Box<dyn FnMut(S) -> Result<Option<PendingLoadingSession<S>>, String>>;

/// Spawns a background map-loading thread for [`run_play_persistent`] and returns a
/// [`PendingLoadingSession`] carrying its [`LoadingProgress`] and main-thread session builder.
pub fn spawn_loading_session<T, S, D, L, B>(
    progress: LoadingProgress,
    loader: L,
    build_session: B,
) -> Result<PendingLoadingSession<S>, String>
where
    T: Send + 'static,
    S: Simulation + 'static,
    D: AdapterDrawer + 'static,
    L: FnOnce(LoadingProgress) -> Result<T, String> + Send + 'static,
    B: FnOnce(T) -> Result<LoadedPlaySession<S, D>, String> + 'static,
{
    let (tx, rx) = mpsc::channel::<Result<T, String>>();
    let ready_flag = Arc::new(AtomicBool::new(false));
    let worker_ready = Arc::clone(&ready_flag);
    let worker_progress = progress.clone();
    let worker = std::thread::Builder::new()
        .name("ow-host-map-loader".to_string())
        .spawn(move || {
            let result = loader(worker_progress);
            let _ = tx.send(result);
            worker_ready.store(true, Ordering::Release);
        })
        .map_err(|e| format!("cannot start the map loader thread: {e}"))?;
    let driver = ChannelLoadingDriver::<T, S, D, B> {
        rx: Some(rx),
        payload: None,
        builder: Some(build_session),
        _marker: PhantomData,
    };
    Ok(PendingLoadingSession {
        phase: LoadingPhase {
            progress,
            renderer: None,
            startup_intro: None,
            on_cancel: None,
            driver: Box::new(driver),
            ready_flag,
            frames_presented: 0,
            fade_out: None,
            worker: Some(worker),
            last_frame: None,
        },
    })
}

/// Runs one or more sequential map sessions (e.g. `Menumap` -> `Glacial_P` -> `SouthernShelf_P` ->
/// `Sanctuary_P` -> `Menumap`) inside a **single persistent OS window, winit `EventLoop`, and
/// live wgpu [`Gpu`]** with zero child processes and zero ghost windows (AI-assisted (Antigravity /
/// Gemini 4 Neon); **UNVERIFIED** host presentation).
///
/// Whenever the active simulation finishes, the cursor grab is released, the previous map's GPU
/// drawer and input collector are dropped cleanly, and `on_session_finished` is asked whether to
/// load a next map inside the same window or exit cleanly.
pub fn run_play_persistent<S, F>(
    options: RunOptions,
    window_size: Option<(u32, u32)>,
    initial: PendingLoadingSession<S>,
    on_session_finished: F,
) -> Result<RunReport, String>
where
    S: Simulation + 'static,
    F: FnMut(S) -> Result<Option<PendingLoadingSession<S>>, String> + 'static,
{
    let event_loop = EventLoop::new().map_err(|e| format!("cannot start the event loop: {e}"))?;
    let mut app = App::new_loading(options, window_size, initial.phase);
    app.on_session_finished = Some(Box::new(on_session_finished));
    let run_res = event_loop.run_app(&mut app).map_err(|e| format!("event loop: {e}"));
    // Drop the active session, GPU, and window before joining any background loader so closing the
    // window disappears immediately and no worker thread is ever detached.
    app.drawer = None;
    app.sim = None;
    app.input = None;
    app.gpu = None;
    app.window = None;
    if let Some(mut loading) = app.loading.take() {
        loading.join_worker();
    }
    run_res?;
    Ok(app.report)
}

/// Opens the window immediately and renders the live animated blue digistruct loading screen
/// ([`crate::loading_screen`]) at 60 FPS while `loader` prepares `T` on a background thread.
///
/// Once `loader` completes, `build_session` runs on the main thread (allowing `!Send` types such as
/// `PlayDrawer`'s `Rc` handles and audio streams), attaches the resulting drawer to the exact same
/// live [`Gpu`] and [`Window`], and enters gameplay with zero window close/reopen flicker
/// (lane UX-ANIMATED-LOADING-SCREEN; AI-assisted (Antigravity / Gemini 4 Neon); **UNVERIFIED**
/// host loading presentation).
pub fn run_play_with_loading<T, S, D, L, B>(
    options: RunOptions,
    window_size: Option<(u32, u32)>,
    progress: LoadingProgress,
    loader: L,
    build_session: B,
) -> Result<RunReport, String>
where
    T: Send + 'static,
    S: Simulation + 'static,
    D: AdapterDrawer + 'static,
    L: FnOnce(LoadingProgress) -> Result<T, String> + Send + 'static,
    B: FnOnce(T) -> Result<LoadedPlaySession<S, D>, String> + 'static,
{
    let initial = spawn_loading_session(progress, loader, build_session)?;
    run_play_persistent(options, window_size, initial, |_sim| Ok(None))
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum LoadingCheck {
    Pending,
    Ready,
    Failed(String),
}

/// Pure transition decision for one tick of [`App::frame_loading`]: zero artificial minimum-hold
/// delay once the background loader signals ready (`LoadingCheck::Ready`) and any optional
/// [`StartupIntroHook`] has finished or been skipped (**UNVERIFIED** host boot policy).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoadingFrameAction {
    /// Render one live loading-screen or startup-intro frame immediately.
    RenderLoading,
    /// Loader is ready and no startup intro is active: attach and present gameplay immediately on
    /// this frame with zero artificial hold.
    TransitionNow,
    /// Loader failed; stop cleanly with the reported error.
    Fail,
}

fn decide_loading_frame_action(check: &LoadingCheck, intro_active: bool) -> LoadingFrameAction {
    match check {
        LoadingCheck::Failed(_) => LoadingFrameAction::Fail,
        LoadingCheck::Ready if !intro_active => LoadingFrameAction::TransitionNow,
        LoadingCheck::Ready | LoadingCheck::Pending => LoadingFrameAction::RenderLoading,
    }
}

trait LoadingDriver<S> {
    fn try_take_ready(&mut self) -> LoadingCheck;
    fn build_session(&mut self) -> Result<(S, Box<dyn AdapterDrawer>, InputCollector), String>;
}

struct ChannelLoadingDriver<T, S, D, B> {
    rx: Option<mpsc::Receiver<Result<T, String>>>,
    payload: Option<T>,
    builder: Option<B>,
    _marker: PhantomData<(S, D)>,
}

impl<T, S, D, B> LoadingDriver<S> for ChannelLoadingDriver<T, S, D, B>
where
    S: Simulation,
    D: AdapterDrawer + 'static,
    B: FnOnce(T) -> Result<LoadedPlaySession<S, D>, String>,
{
    fn try_take_ready(&mut self) -> LoadingCheck {
        if self.payload.is_some() {
            return LoadingCheck::Ready;
        }
        let Some(rx) = self.rx.as_ref() else {
            return LoadingCheck::Failed("map loader channel already closed".into());
        };
        match rx.try_recv() {
            Ok(Ok(payload)) => {
                self.payload = Some(payload);
                self.rx = None;
                LoadingCheck::Ready
            }
            Ok(Err(msg)) => {
                self.rx = None;
                LoadingCheck::Failed(msg)
            }
            Err(TryRecvError::Empty) => LoadingCheck::Pending,
            Err(TryRecvError::Disconnected) => {
                self.rx = None;
                LoadingCheck::Failed("map loader thread exited unexpectedly".into())
            }
        }
    }

    fn build_session(&mut self) -> Result<(S, Box<dyn AdapterDrawer>, InputCollector), String> {
        let payload = self
            .payload
            .take()
            .ok_or_else(|| "map loader payload missing".to_string())?;
        let builder = self
            .builder
            .take()
            .ok_or_else(|| "map session builder already consumed".to_string())?;
        let (sim, drawer, input) = builder(payload)?;
        Ok((sim, Box::new(drawer), input))
    }
}

/// Optional main-thread cancel transition callback invoked when a [`StartupIntroHook`] exits via
/// [`StartupIntroHook::was_cancelled`].
type LoadingCancelFn<S> = Box<dyn FnOnce() -> Result<Option<PendingLoadingSession<S>>, String>>;

struct LoadingPhase<S> {
    progress: LoadingProgress,
    renderer: Option<LoadingScreenRenderer>,
    /// Optional startup intro hook (e.g. `StartupIntroState` from lane W6-9) rendered on frame 0
    /// inside the same OS window while the background loader runs.
    startup_intro: Option<Box<dyn StartupIntroHook>>,
    /// Optional cancel callback invoked if `startup_intro.was_cancelled()` becomes true.
    on_cancel: Option<LoadingCancelFn<S>>,
    driver: Box<dyn LoadingDriver<S>>,
    /// Set by the background loader thread immediately after sending its result so `about_to_wait`
    /// wakes without any `SKIP_WAIT` sleep the millisecond loading finishes.
    ready_flag: Arc<AtomicBool>,
    /// Count of loading/intro frames already presented on this window.
    frames_presented: u64,
    /// Optional smooth fade-out state when transitioning from `LoadingScreenRenderer` to live play.
    fade_out: Option<LoadingFadeState>,
    worker: Option<std::thread::JoinHandle<()>>,
    last_frame: Option<Instant>,
}

impl<S> LoadingPhase<S> {
    fn is_ready(&self) -> bool {
        self.ready_flag.load(Ordering::Acquire)
    }

    fn intro_active(&self) -> bool {
        self.startup_intro
            .as_ref()
            .is_some_and(|intro| intro.is_active())
    }

    fn intro_cancelled(&self) -> bool {
        self.startup_intro
            .as_ref()
            .is_some_and(|intro| intro.was_cancelled())
    }

    fn fade_out_in_progress(&self) -> bool {
        self.frames_presented > 0
            && self
                .fade_out
                .as_ref()
                .is_some_and(|f| !f.is_finished())
    }

    /// True when the background loader has delivered its result and no active startup intro or
    /// fade-out is holding the transition (or when the startup intro was cancelled and needs an
    /// immediate abort/redirect), so the event loop should wake immediately with zero hold.
    fn ready_for_immediate_transition(&self) -> bool {
        self.intro_cancelled()
            || (self.is_ready() && !self.intro_active() && !self.fade_out_in_progress())
    }

    fn join_worker(&mut self) {
        self.progress.request_cancel();
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

impl<S> Drop for LoadingPhase<S> {
    fn drop(&mut self) {
        self.join_worker();
    }
}

/// How long after a raw `DeviceEvent::MouseMotion` event absolute `CursorMoved` deltas stay suppressed so local
/// hardware mice using Raw Input never double-count.
const RAW_MOTION_SUPPRESS: Duration = Duration::from_millis(100);
/// Maximum pixel distance from the requested recenter target that counts as the synthetic warp-back event.
const RECENTER_TOLERANCE_PX: f64 = 2.0;
/// Maximum distance from the recenter target within which a post-warp `CursorMoved` can be classified as a
/// Windows-coalesced warp-back instead of a real cursor move (guards against ignored `SetCursorPos` on remote
/// desktops).
const MAX_COALESCED_WARP_RADIUS_PX: f64 = 128.0;
/// Maximum single-event cursor delta accepted by [`CursorFallback`], guarding against stale jumps.
const MAX_CURSOR_JUMP_PX: f64 = 500.0;
/// Minimum drawable width and height (physical pixels) required before edge-recentering activates.
const MIN_RECENTER_WINDOW_PX: u32 = 64;
/// How long a pending `set_cursor_position` recenter stays armed before expiring (in case a remote desktop ignores it).
const RECENTER_TIMEOUT: Duration = Duration::from_millis(150);
/// Maximum single-packet raw `DeviceEvent::MouseMotion` delta accepted as genuine relative mouse motion; larger
/// spikes are rejected without suppressing the `CursorMoved` fallback.
const MAX_RAW_MOUSE_DELTA_PX: f64 = 400.0;
/// Non-negative raw motion threshold indicating Win32 `MOUSE_MOVE_ABSOLUTE` (`0..=65535` normalized desktop
/// coordinates) misreported by `winit-0.30.13` as relative `DeviceEvent::MouseMotion`.
const ABSOLUTE_RAW_DETECT_PX: f64 = 1000.0;
/// Upper bound on distinct raw device IDs remembered as absolute-pointer devices so memory stays bounded.
const MAX_IGNORED_RAW_DEVICES: usize = 32;

/// Pure state machine converting absolute `WindowEvent::CursorMoved` positions into relative mouse-look deltas when
/// the platform emits no genuine relative `DeviceEvent::MouseMotion` (e.g. RDP, Virtual Desktop, Parsec,
/// Sunshine/Moonlight), and filtering out Win32 `MOUSE_MOVE_ABSOLUTE` raw packets misclassified by `winit-0.30.13`.
#[derive(Debug)]
struct CursorFallback<D = DeviceId> {
    last_raw_motion: Option<Instant>,
    last_cursor: Option<(f64, f64)>,
    pending_recenter: Option<((f64, f64), Instant)>,
    ignored_raw_devices: Vec<D>,
    absolute_raw_logged: bool,
}

impl<D> Default for CursorFallback<D> {
    fn default() -> Self {
        Self {
            last_raw_motion: None,
            last_cursor: None,
            pending_recenter: None,
            ignored_raw_devices: Vec::new(),
            absolute_raw_logged: false,
        }
    }
}

impl<D: PartialEq> CursorFallback<D> {
    /// Filters a raw `DeviceEvent::MouseMotion` packet, latching and ignoring devices that emit Win32
    /// `MOUSE_MOVE_ABSOLUTE` coordinates (`0..=65535`) misreported as relative motion by `winit-0.30.13`, and
    /// rejecting out-of-range spikes without suppressing the `CursorMoved` fallback.
    fn on_raw_motion(&mut self, device: D, now: Instant, delta: (f64, f64)) -> Option<(f64, f64)> {
        if !delta.0.is_finite() || !delta.1.is_finite() || (delta.0 == 0.0 && delta.1 == 0.0) {
            return None;
        }
        if self.ignored_raw_devices.iter().any(|d| d == &device) {
            return None;
        }
        if delta.0 >= 0.0
            && delta.1 >= 0.0
            && (delta.0 >= ABSOLUTE_RAW_DETECT_PX || delta.1 >= ABSOLUTE_RAW_DETECT_PX)
        {
            if self.ignored_raw_devices.len() < MAX_IGNORED_RAW_DEVICES {
                self.ignored_raw_devices.push(device);
            }
            self.last_raw_motion = None;
            return None;
        }
        if delta.0.abs() > MAX_RAW_MOUSE_DELTA_PX || delta.1.abs() > MAX_RAW_MOUSE_DELTA_PX {
            return None;
        }
        self.note_raw_motion(now);
        Some(delta)
    }

    /// Returns `true` once, the first time an absolute-raw device is latched, so callers can emit one diagnostic line.
    fn take_absolute_raw_log(&mut self) -> bool {
        if !self.ignored_raw_devices.is_empty() && !self.absolute_raw_logged {
            self.absolute_raw_logged = true;
            true
        } else {
            false
        }
    }
}

impl<D> CursorFallback<D> {
    /// Notes that a non-zero raw `DeviceEvent::MouseMotion` arrived at `now`, suppressing cursor fallback deltas so
    /// physical mice never double-count.
    fn note_raw_motion(&mut self, now: Instant) {
        self.last_raw_motion = Some(now);
        self.last_cursor = None;
        self.pending_recenter = None;
    }

    /// Clears cursor history and any pending recenter target (on ungrab, focus loss, resize, or grab transition) so
    /// re-grabbing never snaps the view.
    fn reset(&mut self) {
        self.last_cursor = None;
        self.pending_recenter = None;
    }

    /// Clears only a pending recenter target (e.g. if `window.set_cursor_position` returned `Err`).
    fn clear_recenter(&mut self) {
        self.pending_recenter = None;
    }

    /// Consumes a `WindowEvent::CursorMoved` position in physical pixels and returns `(delta_opt, recenter_pos_opt)`.
    ///
    /// `allow_recenter` is true when the cursor is grabbed/hidden and false during visible ungrabbed RMB drag-look.
    fn on_cursor_moved(
        &mut self,
        now: Instant,
        pos: (f64, f64),
        window_size: (u32, u32),
        look_active: bool,
        allow_recenter: bool,
    ) -> (Option<(f64, f64)>, Option<(f64, f64)>) {
        if !look_active || !pos.0.is_finite() || !pos.1.is_finite() {
            self.reset();
            return (None, None);
        }
        if self
            .last_raw_motion
            .is_some_and(|last| now.saturating_duration_since(last) <= RAW_MOTION_SUPPRESS)
        {
            self.last_cursor = None;
            self.pending_recenter = None;
            return (None, None);
        }
        // Expire stale pending recenter if the remote desktop ignored set_cursor_position.
        if let Some((_, issued)) = self.pending_recenter
            && now.saturating_duration_since(issued) > RECENTER_TIMEOUT
        {
            self.pending_recenter = None;
        }
        // Detect both exact synthetic warp-back (<= 2 px) and Windows-coalesced WM_MOUSEMOVE warps (closer to the
        // recenter target than to the pre-warp edge position), preventing a ~320-480 px reverse camera snap.
        if let Some((target, _)) = self.pending_recenter {
            let dt_x = pos.0 - target.0;
            let dt_y = pos.1 - target.1;
            let exact_hit = dt_x.abs() <= RECENTER_TOLERANCE_PX && dt_y.abs() <= RECENTER_TOLERANCE_PX;
            let coalesced_warp = self.last_cursor.is_some_and(|prev| {
                let d_target_sq = dt_x * dt_x + dt_y * dt_y;
                let dp_x = pos.0 - prev.0;
                let dp_y = pos.1 - prev.1;
                let d_prev_sq = dp_x * dp_x + dp_y * dp_y;
                d_target_sq <= MAX_COALESCED_WARP_RADIUS_PX * MAX_COALESCED_WARP_RADIUS_PX
                    && d_target_sq < d_prev_sq
            });
            if exact_hit || coalesced_warp {
                self.pending_recenter = None;
                self.last_cursor = Some(pos);
                let residual = if !exact_hit
                    && dt_x.is_finite()
                    && dt_y.is_finite()
                    && dt_x.abs() <= MAX_CURSOR_JUMP_PX
                    && dt_y.abs() <= MAX_CURSOR_JUMP_PX
                {
                    Some((dt_x, dt_y))
                } else {
                    None
                };
                return (residual, None);
            }
        }
        let delta = self.last_cursor.and_then(|prev| {
            let dx = pos.0 - prev.0;
            let dy = pos.1 - prev.1;
            if dx.is_finite()
                && dy.is_finite()
                && (dx != 0.0 || dy != 0.0)
                && dx.abs() <= MAX_CURSOR_JUMP_PX
                && dy.abs() <= MAX_CURSOR_JUMP_PX
            {
                Some((dx, dy))
            } else {
                None
            }
        });
        self.last_cursor = Some(pos);
        let recenter = if allow_recenter
            && window_size.0 >= MIN_RECENTER_WINDOW_PX
            && window_size.1 >= MIN_RECENTER_WINDOW_PX
            && (delta.is_some() || self.pending_recenter.is_none())
        {
            let w = f64::from(window_size.0);
            let h = f64::from(window_size.1);
            let cx = w * 0.5;
            let cy = h * 0.5;
            if (pos.0 - cx).abs() > w * 0.25 || (pos.1 - cy).abs() > h * 0.25 {
                let target = (cx, cy);
                self.pending_recenter = Some((target, now));
                Some(target)
            } else {
                None
            }
        } else {
            None
        };
        (delta, recenter)
    }
}

/// Selects the winit [`ControlFlow`] for [`App::about_to_wait`].
///
/// When a background loading session is already ready for immediate transition (`loading_ready`),
/// returns [`ControlFlow::Poll`] regardless of VSync or backoff so the transition executes on the
/// very next event-loop turn with zero delay. When uncapped (`!vsync`) and actively presenting
/// (`!backing_off`), returns [`ControlFlow::Poll`] so Windows does not stall between frames on
/// low-priority `WM_PAINT` wakeups. When VSync is enabled or after a skipped frame (`backing_off`),
/// sleeps until the earliest of the backoff retry (`now + SKIP_WAIT`) and any `--frames` `deadline`
/// (or [`ControlFlow::Wait`] when neither is set).
fn select_control_flow_with_loading(
    vsync: bool,
    backing_off: bool,
    loading_ready: bool,
    now: Instant,
    deadline: Option<Instant>,
) -> ControlFlow {
    if loading_ready || (!vsync && !backing_off) {
        return ControlFlow::Poll;
    }
    let retry = backing_off.then(|| now + SKIP_WAIT);
    let wake = match (retry, deadline) {
        (Some(retry), Some(deadline)) => Some(retry.min(deadline)),
        (retry, deadline) => retry.or(deadline),
    };
    wake.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
}

#[cfg(test)]
fn select_control_flow(
    vsync: bool,
    backing_off: bool,
    now: Instant,
    deadline: Option<Instant>,
) -> ControlFlow {
    select_control_flow_with_loading(vsync, backing_off, false, now, deadline)
}

/// Returns `true` when `(physical_key, modifiers)` matches the borderless fullscreen chord (`F11`
/// or `Alt+Enter` / `Alt+NumpadEnter`; **UNVERIFIED** host window convenience).
fn is_fullscreen_toggle_chord(physical_key: PhysicalKey, modifiers: ModifiersState) -> bool {
    match physical_key {
        PhysicalKey::Code(KeyCode::F11) => true,
        PhysicalKey::Code(KeyCode::Enter) | PhysicalKey::Code(KeyCode::NumpadEnter) => {
            modifiers.alt_key()
        }
        _ => false,
    }
}

/// Returns `true` when a key input should trigger toggling borderless fullscreen (pressed,
/// non-repeat `F11` or `Alt+Enter` / `Alt+NumpadEnter`; **UNVERIFIED** host window convenience).
fn is_fullscreen_toggle_input(
    physical_key: PhysicalKey,
    state: ElementState,
    repeat: bool,
    modifiers: ModifiersState,
) -> bool {
    state == ElementState::Pressed && !repeat && is_fullscreen_toggle_chord(physical_key, modifiers)
}

/// Returns `true` when `event` with `modifiers` requests toggling borderless fullscreen (`F11` or
/// `Alt+Enter`, ignoring key repeats and releases; **UNVERIFIED** host window convenience).
fn is_fullscreen_toggle_key(event: &KeyEvent, modifiers: ModifiersState) -> bool {
    is_fullscreen_toggle_input(event.physical_key, event.state, event.repeat, modifiers)
}

/// Returns `true` when a key input is the live-tune `F9` snapshot + camera telemetry hotkey
/// (`Pressed`, non-repeat `KeyCode::F9`; Wave 7 W7-6; **UNVERIFIED** host dev tooling).
fn is_live_tune_snapshot_input(
    physical_key: PhysicalKey,
    state: ElementState,
    repeat: bool,
) -> bool {
    state == ElementState::Pressed
        && !repeat
        && matches!(physical_key, PhysicalKey::Code(KeyCode::F9))
}

/// Returns `true` when `event` is a `KeyCode::F9` press/repeat reserved for live-tune snapshots
/// so it forwards directly to [`Drawer::window_event`] without leaking into gameplay/menu inputs
/// (Wave 7 W7-6; **UNVERIFIED** host dev tooling).
fn is_live_tune_snapshot_key_chord(event: &KeyEvent) -> bool {
    event.state == ElementState::Pressed
        && matches!(event.physical_key, PhysicalKey::Code(KeyCode::F9))
}

struct App<S> {
    options: RunOptions,
    sim: Option<S>,
    /// Active async loading phase (`run_play_with_loading` / `run_play_persistent`), if any;
    /// cleared once gameplay attaches.
    loading: Option<LoadingPhase<S>>,
    /// Optional single-window session-transition callback (`run_play_persistent`).
    on_session_finished: Option<SessionTransitionFn<S>>,
    /// Explicit physical initial window size requested before a drawer exists (`run_play_with_loading`).
    initial_window_size: Option<(u32, u32)>,
    /// Current keyboard modifier state (used for `Alt+Enter` borderless fullscreen toggle).
    modifiers: ModifiersState,
    window: Option<Arc<Window>>,
    gpu: Option<Gpu>,
    /// The renderer plugged in by [`run_with`], if any.
    drawer: Option<Box<dyn AdapterDrawer>>,
    /// The play mode's input ([`run_play`]), and the grab it has now.
    input: Option<InputCollector>,
    grab: Grab,
    /// Absolute `CursorMoved` fallback for remote desktop streams that emit no raw mouse motion.
    cursor_fallback: CursorFallback,
    pending: Vec<HostCommand>,
    /// When a `--frames` run fails, set when the window opens.
    deadline: Option<Instant>,
    last_step: Option<Instant>,
    first_present: Option<Instant>,
    last_present: Option<Instant>,
    /// The last frame could not be drawn: wait [`SKIP_WAIT`] before the next try.
    backing_off: bool,
    /// Optional live frame-rate cap (`None` = uncapped; updated dynamically from `Options -> Video`).
    fps_cap: Option<u32>,
    /// Set by the first [`App::stop`]; the outcome it recorded is final.
    stopped: bool,
    /// Frames in a row not presented since the simulation said finished.
    skips_since_finished: u32,
    report: RunReport,
}

impl<S: Simulation> App<S> {
    fn new(options: RunOptions, sim: S) -> Self {
        App {
            options,
            sim: Some(sim),
            loading: None,
            on_session_finished: None,
            initial_window_size: None,
            modifiers: ModifiersState::empty(),
            window: None,
            gpu: None,
            drawer: None,
            input: None,
            grab: Grab::Released,
            cursor_fallback: CursorFallback::default(),
            pending: Vec::new(),
            deadline: None,
            last_step: None,
            first_present: None,
            last_present: None,
            backing_off: false,
            fps_cap: None,
            stopped: false,
            skips_since_finished: 0,
            report: RunReport {
                outcome: Outcome::Closed,
                adapter: None,
                present_mode: None,
                presented: 0,
                skipped: 0,
                timer: FrameTimer::new(if options.frames.is_some() { MAX_SAMPLES } else { 0 }),
                elapsed: Duration::ZERO,
                cursor: Vec::new(),
            },
        }
    }

    fn new_loading(
        options: RunOptions,
        initial_window_size: Option<(u32, u32)>,
        loading: LoadingPhase<S>,
    ) -> Self {
        App {
            options,
            sim: None,
            loading: Some(loading),
            on_session_finished: None,
            initial_window_size,
            modifiers: ModifiersState::empty(),
            window: None,
            gpu: None,
            drawer: None,
            input: None,
            grab: Grab::Released,
            cursor_fallback: CursorFallback::default(),
            pending: Vec::new(),
            deadline: None,
            last_step: None,
            first_present: None,
            last_present: None,
            backing_off: false,
            fps_cap: None,
            stopped: false,
            skips_since_finished: 0,
            report: RunReport {
                outcome: Outcome::Closed,
                adapter: None,
                present_mode: None,
                presented: 0,
                skipped: 0,
                timer: FrameTimer::new(if options.frames.is_some() { MAX_SAMPLES } else { 0 }),
                elapsed: Duration::ZERO,
                cursor: Vec::new(),
            },
        }
    }

    fn stop(&mut self, event_loop: &ActiveEventLoop, outcome: Outcome) {
        self.record_stop(outcome);
        event_loop.exit();
    }

    /// Records the run's outcome the first time only: after a deadline failure, an event already queued (a redraw
    /// that presents frame N, a close) must not turn it into a success. True when this call recorded it.
    fn record_stop(&mut self, outcome: Outcome) -> bool {
        if self.stopped {
            return false;
        }
        self.stopped = true;
        self.report.outcome = outcome;
        true
    }

    fn open(&mut self, event_loop: &ActiveEventLoop) {
        let attributes = Window::default_attributes()
            .with_title(WINDOW_TITLE)
            .with_visible(true);
        let requested_size = self
            .drawer
            .as_ref()
            .and_then(|d| d.window_size())
            .or(self.initial_window_size)
            .filter(|&(w, h)| w > 0 && h > 0);
        let attributes = match requested_size {
            Some((w, h)) => attributes.with_inner_size(PhysicalSize::new(w, h)),
            None => attributes.with_inner_size(LogicalSize::new(WINDOW_SIZE.0, WINDOW_SIZE.1)),
        };
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(e) => return self.stop(event_loop, Outcome::Failed(format!("cannot open the window: {e}"))),
        };
        let size = window.inner_size();
        match Gpu::new(Arc::clone(&window), event_loop.owned_display_handle(), self.options.vsync) {
            Ok(gpu) => {
                self.report.adapter = Some(gpu.adapter.clone());
                self.report.present_mode = Some(format!("{:?}", gpu.present_mode()));
                if let Some(loading) = self.loading.as_mut() {
                    if loading.startup_intro.is_none() {
                        loading.renderer =
                            Some(LoadingScreenRenderer::new(gpu.device(), gpu.format()));
                    }
                } else if let Some(drawer) = self.drawer.as_mut() {
                    let device_type = gpu.adapter_device_type();
                    drawer.configure_adapter(device_type);
                    drawer.configure_wgpu_context(
                        gpu.instance().clone(),
                        gpu.wgpu_adapter().clone(),
                    );
                    let _adapter_scope =
                        AttachAdapterScope::enter(device_type, Some(gpu.device_session_id()));
                    if let Err(e) = drawer.attach(gpu.device(), gpu.queue(), gpu.format()) {
                        return self.stop(event_loop, Outcome::Failed(format!("attaching the renderer: {e}")));
                    }
                    drop(_adapter_scope);
                    drawer.configure_adapter(device_type);
                }
                self.pending.push(HostCommand::Resized { width: size.width, height: size.height });
                self.gpu = Some(gpu);
            }
            Err(e) => return self.stop(event_loop, Outcome::Failed(e.to_string())),
        }
        self.deadline = self.options.limit().map(|limit| Instant::now() + limit);
        self.window = Some(Arc::clone(&window));
        // Present frame 0 of the live LoadingScreen / StartupIntro immediately upon window+swapchain
        // bring-up instead of waiting for the first OS RedrawRequested round-trip (W6-5 instant-window boot).
        if self.loading.is_some() && size.width > 0 && size.height > 0 {
            self.frame_loading(event_loop);
        }
        if !event_loop.exiting() {
            window.request_redraw();
        }
    }

    /// Stops a `--frames` run past its deadline; true when it did.
    fn past_deadline(&mut self, event_loop: &ActiveEventLoop) -> bool {
        let (Some(deadline), Some(n), Some(limit)) = (self.deadline, self.options.frames, self.options.limit()) else {
            return false;
        };
        if Instant::now() < deadline || event_loop.exiting() {
            return false;
        }
        let message = format!("{} of {n} frames presented within the {} s limit", self.report.presented, limit.as_secs());
        self.stop(event_loop, Outcome::Failed(message));
        true
    }

    /// Grabs or lets go of the cursor to match what the play input wants, and tells the input whether the mouse
    /// turns the view.
    fn sync_grab(&mut self) {
        let (Some(input), Some(window)) = (self.input.as_mut(), self.window.as_ref()) else { return };
        let want = input.wants_grab();
        let have = self.grab.is_grabbed();
        if want != have {
            let got = if want {
                match window.set_cursor_grab(CursorGrabMode::Locked) {
                    Ok(()) => Grab::Locked,
                    Err(_) => match window.set_cursor_grab(CursorGrabMode::Confined) {
                        Ok(()) => Grab::Confined,
                        Err(e) => Grab::Refused(e.to_string()),
                    },
                }
            } else {
                // Letting go cannot be refused in a way that matters: the cursor is shown either way.
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                Grab::Released
            };
            window.set_cursor_visible(!got.is_grabbed());
            if got != self.grab {
                self.report.cursor.push(got.clone());
                self.grab = got;
                self.cursor_fallback.reset();
            }
        } else if !want && matches!(self.grab, Grab::Refused(_)) {
            self.grab = Grab::Released;
        }
        input.set_look(self.grab.is_grabbed());
    }

    /// Releases any active cursor grab and restores cursor visibility (used before transitioning
    /// into a new map's loading screen inside the same window).
    fn release_grab(&mut self) {
        if !matches!(self.grab, Grab::Released) {
            if let Some(window) = self.window.as_ref() {
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                window.set_cursor_visible(true);
            }
            self.report.cursor.push(Grab::Released);
            self.grab = Grab::Released;
        }
        self.cursor_fallback.reset();
    }

    /// Toggles borderless fullscreen (`F11` / `Alt+Enter`) on the active window.
    fn toggle_borderless_fullscreen(&self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        if window.fullscreen().is_some() {
            window.set_fullscreen(None);
        } else {
            window.set_fullscreen(Some(Fullscreen::Borderless(None)));
        }
    }

    /// Hands off a finished simulation to [`Self::on_session_finished`] so interactive map
    /// transitions stay inside the exact same OS window and live [`Gpu`] (preserving maximized /
    /// fullscreen geometry). Returns `true` if a new loading phase was installed; `false` if the
    /// caller should stop the event loop (`Outcome::Completed`).
    fn try_transition_session(&mut self, event_loop: &ActiveEventLoop) -> bool {
        if self.on_session_finished.is_none() || self.options.frames.is_some() {
            return false;
        }
        self.release_grab();
        // Free the previous map's GPU buffers/textures and audio streams before spawning the next
        // map's loader so peak RAM/VRAM never doubles across transitions.
        self.drawer = None;
        self.input = None;
        self.last_step = None;
        self.skips_since_finished = 0;
        self.pending.clear();
        let Some(sim) = self.sim.take() else {
            return false;
        };
        let Some(mut handler) = self.on_session_finished.take() else {
            return false;
        };
        let next = handler(sim);
        self.on_session_finished = Some(handler);
        match next {
            Ok(Some(mut pending)) => {
                if pending.phase.startup_intro.is_none()
                    && let Some(gpu) = self.gpu.as_ref()
                {
                    pending.phase.renderer =
                        Some(LoadingScreenRenderer::new(gpu.device(), gpu.format()));
                }
                self.loading = Some(pending.phase);
                self.backing_off = false;
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
                true
            }
            Ok(None) => false,
            Err(msg) => {
                self.stop(event_loop, Outcome::Failed(msg));
                true
            }
        }
    }

    fn abort_cancelled_loading(&mut self, event_loop: &ActiveEventLoop) {
        let Some(mut loading) = self.loading.take() else {
            return;
        };
        // Cancel & join the background loader cleanly and drop the aborted session WITHOUT
        // calling `driver.build_session()`, so the aborted map never attaches and no carryover
        // save is overwritten.
        loading.join_worker();
        if let Some(mut intro) = loading.startup_intro.take() {
            intro.on_handoff();
        }
        loading.renderer = None;
        let on_cancel = loading.on_cancel.take();
        drop(loading);

        if let Some(handler) = on_cancel {
            match handler() {
                Ok(Some(mut next)) => {
                    if next.phase.startup_intro.is_none()
                        && let Some(gpu) = self.gpu.as_ref()
                    {
                        next.phase.renderer =
                            Some(LoadingScreenRenderer::new(gpu.device(), gpu.format()));
                    }
                    self.loading = Some(next.phase);
                    self.backing_off = false;
                    if let Some(window) = self.window.as_ref() {
                        window.request_redraw();
                    }
                    return;
                }
                Ok(None) => {}
                Err(msg) => {
                    return self.stop(event_loop, Outcome::Failed(msg));
                }
            }
        }
        self.stop(event_loop, Outcome::Completed);
    }

    fn finish_loading_and_attach(&mut self, event_loop: &ActiveEventLoop) {
        if self.loading.as_ref().is_some_and(LoadingPhase::intro_cancelled) {
            self.abort_cancelled_loading(event_loop);
            return;
        }
        let Some(mut loading) = self.loading.take() else {
            return;
        };
        // Worker has already delivered its payload; join it cleanly and release the loading/intro
        // renderers before uploading the full scene to the live wgpu device.
        loading.join_worker();
        if let Some(mut intro) = loading.startup_intro.take() {
            intro.on_handoff();
        }
        loading.renderer = None;
        let (sim, mut drawer, input) = match loading.driver.build_session() {
            Ok(session) => session,
            Err(e) => return self.stop(event_loop, Outcome::Failed(e)),
        };
        let Some(gpu) = self.gpu.as_ref() else {
            return self.stop(event_loop, Outcome::Failed("GPU unavailable after loading".into()));
        };
        let device_type = gpu.adapter_device_type();
        drawer.configure_adapter(device_type);
        drawer.configure_wgpu_context(gpu.instance().clone(), gpu.wgpu_adapter().clone());
        let _adapter_scope = AttachAdapterScope::enter(device_type, Some(gpu.device_session_id()));
        if let Err(e) = drawer.attach(gpu.device(), gpu.queue(), gpu.format()) {
            return self.stop(event_loop, Outcome::Failed(format!("attaching the renderer: {e}")));
        }
        drop(_adapter_scope);
        drawer.configure_adapter(device_type);
        self.sim = Some(sim);
        self.drawer = Some(drawer);
        self.input = Some(input);
        self.last_step = None;
        self.pending.clear();
        if let Some(window) = self.window.as_ref() {
            let size = window.inner_size();
            self.pending.push(HostCommand::Resized { width: size.width, height: size.height });
        }
        // Immediately render and present the first live gameplay frame on the same window/device.
        self.frame(event_loop);
    }

    fn frame_loading(&mut self, event_loop: &ActiveEventLoop) {
        if self.loading.as_ref().is_some_and(LoadingPhase::intro_cancelled) {
            self.abort_cancelled_loading(event_loop);
            return;
        }
        let check = match self.loading.as_mut() {
            Some(loading) => loading.driver.try_take_ready(),
            None => return,
        };
        let loader_is_ready = matches!(check, LoadingCheck::Ready);
        if let Some(loading) = self.loading.as_mut() {
            if loader_is_ready {
                loading.ready_flag.store(true, Ordering::Release);
                if loading.frames_presented > 0
                    && !loading.intro_active()
                    && let Some(fade) = loading.fade_out.as_mut()
                    && !fade.is_active()
                {
                    fade.begin();
                }
            }
            if let Some(intro) = loading.startup_intro.as_mut() {
                intro.set_loader_ready(loader_is_ready);
            }
        }
        let intro_or_fade_active = self
            .loading
            .as_ref()
            .is_some_and(|l| l.intro_active() || l.fade_out_in_progress());
        match decide_loading_frame_action(&check, intro_or_fade_active) {
            LoadingFrameAction::Fail => {
                let msg = match check {
                    LoadingCheck::Failed(msg) => msg,
                    _ => "map loader failed".into(),
                };
                if let Some(mut loading) = self.loading.take() {
                    loading.join_worker();
                }
                return self.stop(event_loop, Outcome::Failed(msg));
            }
            LoadingFrameAction::TransitionNow => {
                // Zero artificial minimum-hold delay: attach and present live gameplay immediately.
                self.finish_loading_and_attach(event_loop);
                return;
            }
            LoadingFrameAction::RenderLoading => {}
        }
        let now = Instant::now();
        let (Some(loading), Some(gpu)) = (self.loading.as_mut(), self.gpu.as_mut()) else {
            return;
        };
        let dt = clamp_frame_dt(
            loading
                .last_frame
                .map_or(Duration::ZERO, |last| now.duration_since(last)),
        );
        loading.last_frame = Some(now);
        let progress = loading.progress.clone();
        let LoadingPhase {
            renderer,
            startup_intro,
            fade_out,
            ..
        } = loading;
        let fade_alpha = if let Some(fade) = fade_out.as_mut() {
            if fade.is_active() {
                fade.advance(dt.as_secs_f32())
            } else {
                1.0
            }
        } else {
            1.0
        };
        let gpu_instance = gpu.instance().clone();
        let gpu_adapter = gpu.wgpu_adapter().clone();
        let rendered = gpu.render_with(&mut |device, queue, encoder, view, size| {
            let mut intro_rendered = false;
            let has_intro_hook = startup_intro.is_some();
            if let Some(intro) = startup_intro.as_mut()
                && intro.is_active()
            {
                intro_rendered = intro.encode(
                    &gpu_instance,
                    &gpu_adapter,
                    device,
                    queue,
                    encoder,
                    view,
                    size,
                    dt,
                    &progress,
                )?;
            }
            if !intro_rendered {
                if !has_intro_hook
                    && let Some(loading_renderer) = renderer.as_mut()
                {
                    loading_renderer.set_fade_alpha(fade_alpha);
                    loading_renderer.encode_with_device(device, queue, encoder, view, size, dt, &progress);
                } else {
                    drop(encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("loading matte black clear"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view,
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    }));
                }
            }
            Ok(())
        });
        match rendered {
            Ok(FrameOutcome::Presented) => {
                loading.frames_presented = loading.frames_presented.saturating_add(1);
                // If an intro just completed during encode while the loader is already ready,
                // schedule the immediate gameplay handoff on the very next turn.
                let handoff_now = loading.ready_for_immediate_transition();
                self.backing_off = false;
                if handoff_now
                    && let Some(window) = self.window.as_ref()
                {
                    window.request_redraw();
                }
            }
            Ok(_) => {
                self.backing_off = true;
            }
            Err(e) => self.stop(event_loop, Outcome::Failed(e.to_string())),
        }
    }

    fn frame(&mut self, event_loop: &ActiveEventLoop) {
        // A redraw queued before the run was stopped draws nothing.
        if event_loop.exiting() || self.past_deadline(event_loop) {
            return;
        }
        if self.loading.is_some() {
            self.frame_loading(event_loop);
            return;
        }
        let now = Instant::now();
        let dt = clamp_frame_dt(
            self.last_step
                .map_or(Duration::ZERO, |last| now.duration_since(last)),
        );
        self.last_step = Some(now);
        self.sync_grab();
        if let Some(input) = self.input.as_mut() {
            self.pending.push(HostCommand::Play(input.take_with_dt(dt)));
        }
        let Some(sim) = self.sim.as_mut() else {
            return;
        };
        let snapshot = match sim.step(&self.pending, dt) {
            Ok(snapshot) => snapshot,
            Err(e) => return self.stop(event_loop, Outcome::Failed(e.to_string())),
        };
        self.pending.clear();
        if let Some(drawer) = self.drawer.as_mut() {
            drawer.snapshot(&snapshot);
        }
        // Apply live VSync, FPS cap, and borderless fullscreen updates requested by `Options -> Video` without restarting.
        if let Some((want_vsync, want_fps_cap)) = self
            .drawer
            .as_ref()
            .and_then(|d| d.desired_presentation_settings())
        {
            self.fps_cap = want_fps_cap.filter(|&fps| fps > 0);
            if want_vsync != self.options.vsync {
                self.options.vsync = want_vsync;
                if let Some(gpu) = self.gpu.as_mut()
                    && gpu.set_vsync(want_vsync)
                {
                    self.report.present_mode = Some(format!("{:?}", gpu.present_mode()));
                }
            }
        }
        if let Some(want_borderless) = self
            .drawer
            .as_ref()
            .and_then(|d| d.desired_borderless_fullscreen())
            && let Some(window) = self.window.as_ref()
        {
            let is_fs = window.fullscreen().is_some();
            if want_borderless != is_fs {
                if want_borderless {
                    window.set_fullscreen(Some(Fullscreen::Borderless(None)));
                } else {
                    window.set_fullscreen(None);
                }
            }
        }
        let Some(gpu) = self.gpu.as_mut() else { return };
        let rendered = match self.drawer.as_mut() {
            Some(drawer) => gpu.render_with(&mut |device, queue, encoder, view, size| {
                drawer.encode(device, queue, encoder, view, size, dt)
            }),
            None => gpu.render(snapshot.clear),
        };
        match rendered {
            Ok(FrameOutcome::Presented) => {
                if let Some(drawer) = self.drawer.as_mut()
                    && let Err(e) = drawer.presented(gpu.device(), gpu.queue())
                {
                    return self.stop(event_loop, Outcome::Failed(e));
                }
                let presented_at = Instant::now();
                if let Some(last) = self.last_present {
                    self.report.timer.push(presented_at.duration_since(last));
                }
                let first = *self.first_present.get_or_insert(presented_at);
                self.last_present = Some(presented_at);
                self.report.elapsed = presented_at.duration_since(first);
                self.report.presented += 1;
                self.backing_off = false;
                if self.options.frames.is_some_and(|n| self.report.presented >= u64::from(n)) {
                    self.stop(event_loop, Outcome::Completed);
                } else if finished_run_ends(snapshot.finished, true, 0)
                    && !self.try_transition_session(event_loop)
                {
                    self.stop(event_loop, Outcome::Completed);
                }
            }
            Ok(_) => {
                self.report.skipped += 1;
                self.backing_off = true;
                // A script that finishes while the window cannot present (minimised, hidden) ends without its last
                // frame after a bounded wait, instead of waiting for the window to come back.
                if snapshot.finished {
                    self.skips_since_finished = self.skips_since_finished.saturating_add(1);
                }
                if finished_run_ends(snapshot.finished, false, self.skips_since_finished)
                    && !self.try_transition_session(event_loop)
                {
                    self.stop(event_loop, Outcome::Completed);
                }
            }
            Err(e) => self.stop(event_loop, Outcome::Failed(e.to_string())),
        }
    }
}

impl<S: Simulation> ApplicationHandler for App<S> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_none() {
            self.open(event_loop);
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if self.past_deadline(event_loop) {
            return;
        }
        if let (StartCause::ResumeTimeReached { .. }, Some(window)) = (cause, &self.window) {
            window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        if let WindowEvent::ModifiersChanged(mods) = &event {
            self.modifiers = mods.state();
        }
        if self.options.frames.is_none()
            && let WindowEvent::KeyboardInput { event: ref key_ev, .. } = event
            && key_ev.state == ElementState::Pressed
            && is_fullscreen_toggle_chord(key_ev.physical_key, self.modifiers)
        {
            if is_fullscreen_toggle_key(key_ev, self.modifiers) {
                self.toggle_borderless_fullscreen();
            }
            // Swallow held key repeats of `F11` / `Alt+Enter` so `Enter` never leaks into menus.
            return;
        }
        if let Some(loading) = self.loading.as_mut()
            && !matches!(event, WindowEvent::RedrawRequested | WindowEvent::CloseRequested)
            && let Some(intro) = loading.startup_intro.as_mut()
            && intro.is_active()
        {
            intro.window_event(&event);
            let intro_done = !intro.is_active();
            let intro_cancelled = intro.was_cancelled();
            if intro_done && (intro_cancelled || loading.is_ready()) {
                self.backing_off = false;
                if let Some(window) = self.window.as_ref() {
                    window.request_redraw();
                }
            }
        }
        if let Some(drawer) = self.drawer.as_mut() {
            drawer.window_event(&event);
        }
        // `F9` snapshot + camera telemetry hotkey is handled directly by `PlayDrawer::window_event`
        // (and suppressed from gameplay/menu input so it never leaks into menus; Wave 7 W7-6).
        if let WindowEvent::KeyboardInput { event: ref key_ev, .. } = event
            && is_live_tune_snapshot_key_chord(key_ev)
        {
            if is_live_tune_snapshot_input(key_ev.physical_key, key_ev.state, key_ev.repeat)
                && let Some(window) = self.window.as_ref()
            {
                window.request_redraw();
            }
            return;
        }
        let was_drag = self.input.as_ref().is_some_and(InputCollector::is_drag_looking);
        if let Some(input) = self.input.as_mut() {
            input.window_event(&event);
        }
        let is_drag = self.input.as_ref().is_some_and(InputCollector::is_drag_looking);
        if was_drag != is_drag {
            self.cursor_fallback.reset();
        }
        match event {
            WindowEvent::CloseRequested => {
                if let Some(loading) = self.loading.as_mut() {
                    loading.progress.request_cancel();
                }
                if let Some(sim) = self.sim.as_mut() {
                    self.pending.push(HostCommand::CloseRequested);
                    // The simulation hears of the close in one last step; its snapshot is not drawn.
                    let dt = clamp_frame_dt(
                        self.last_step
                            .map_or(Duration::ZERO, |last| last.elapsed()),
                    );
                    if let Err(e) = sim.step(&self.pending, dt) {
                        return self.stop(event_loop, Outcome::Failed(e.to_string()));
                    }
                    self.pending.clear();
                }
                if self.loading.is_some() {
                    self.gpu = None;
                    self.window = None;
                }
                self.release_grab();
                self.stop(event_loop, Outcome::Closed);
            }
            WindowEvent::Focused(false) => {
                self.modifiers = ModifiersState::empty();
                self.cursor_fallback.reset();
            }
            WindowEvent::Resized(size) => {
                self.cursor_fallback.reset();
                if let Some(gpu) = self.gpu.as_mut() {
                    gpu.resize(size.width, size.height);
                }
                self.pending.push(HostCommand::Resized { width: size.width, height: size.height });
                self.backing_off = false;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let grabbed = !matches!(self.grab, Grab::Released);
                let look_active = grabbed || is_drag;
                let window_size = self.window.as_ref().map_or((0, 0), |w| {
                    let s = w.inner_size();
                    (s.width, s.height)
                });
                let (delta, recenter) = self.cursor_fallback.on_cursor_moved(
                    Instant::now(),
                    (position.x, position.y),
                    window_size,
                    look_active,
                    grabbed,
                );
                if let Some((dx, dy)) = delta {
                    if let Some(drawer) = self.drawer.as_mut() {
                        drawer.mouse_motion(dx, dy);
                    }
                    if let Some(input) = self.input.as_mut() {
                        input.mouse_motion(dx, dy);
                    }
                }
                if let (Some((cx, cy)), Some(window)) = (recenter, &self.window)
                    && window.set_cursor_position(PhysicalPosition::new(cx, cy)).is_err()
                {
                    self.cursor_fallback.clear_recenter();
                }
            }
            WindowEvent::RedrawRequested => self.frame(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            if let Some((dx, dy)) = self.cursor_fallback.on_raw_motion(id, Instant::now(), delta) {
                if let Some(drawer) = self.drawer.as_mut() {
                    drawer.mouse_motion(dx, dy);
                }
                if let Some(input) = self.input.as_mut() {
                    input.mouse_motion(dx, dy);
                }
            } else if self.cursor_fallback.take_absolute_raw_log() {
                eprintln!(
                    "input: ignoring absolute raw mouse device (winit MOUSE_MOVE_ABSOLUTE); using CursorMoved fallback"
                );
            }
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if event_loop.exiting() || self.past_deadline(event_loop) {
            return;
        }
        // Wake immediately with zero hold the millisecond a background loader signals ready
        // (and any optional startup intro is inactive), even while VSync or backoff is active.
        let loading_ready = self
            .loading
            .as_ref()
            .is_some_and(LoadingPhase::ready_for_immediate_transition);
        if loading_ready {
            self.backing_off = false;
        }
        // Poll immediately when uncapped (`--no-vsync`) and presenting so Windows never sleeps on
        // low-priority `WM_PAINT` wakeups; otherwise wake for backoff retries, FPS cap pacing, and
        // any `--frames` deadline.
        let now = Instant::now();
        let cap_wake = if !self.backing_off && !loading_ready && self.loading.is_none() {
            compute_fps_cap_wait_until(self.fps_cap, self.last_present, now)
        } else {
            None
        };
        let flow = if let Some(target_wake) = cap_wake {
            let clamped = self
                .deadline
                .map_or(target_wake, |dl| target_wake.min(dl));
            ControlFlow::WaitUntil(clamped)
        } else {
            select_control_flow_with_loading(
                self.options.vsync,
                self.backing_off,
                loading_ready,
                now,
                self.deadline,
            )
        };
        event_loop.set_control_flow(flow);
        if cap_wake.is_none() && (!self.backing_off || loading_ready) {
            if let Some(window) = &self.window {
                window.request_redraw();
            }
        }
    }
}

/// Computes the next frame wakeup `Instant` when a live FPS cap (`Some(fps)`) is active and the
/// minimum frame interval `1 / fps` has not yet elapsed since `last_present` (**UNVERIFIED**).
/// Returns `None` when uncapped (`None`), `fps == 0`, no frame has presented yet, or the target
/// time is already reached.
pub fn compute_fps_cap_wait_until(
    fps_cap: Option<u32>,
    last_present: Option<Instant>,
    now: Instant,
) -> Option<Instant> {
    let fps = fps_cap.filter(|&f| f > 0)?;
    let last = last_present?;
    let interval = Duration::from_secs_f64(1.0 / f64::from(fps));
    let target = last.checked_add(interval)?;
    (target > now).then_some(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_outcome_is_final() {
        let options = RunOptions { frames: Some(10), vsync: true, time_limit: None };
        let mut app = App::new(options, crate::sim::StubWorld::new());
        assert!(app.record_stop(Outcome::Failed("deadline".into())));
        assert!(!app.record_stop(Outcome::Completed));
        assert!(!app.record_stop(Outcome::Closed));
        assert_eq!(app.report.outcome, Outcome::Failed("deadline".into()));
    }

    #[test]
    fn a_finished_run_ends_on_a_present_or_after_bounded_skips() {
        assert!(finished_run_ends(true, true, 0));
        assert!(!finished_run_ends(true, false, FINISHED_SKIP_LIMIT - 1));
        assert!(finished_run_ends(true, false, FINISHED_SKIP_LIMIT));
        assert!(!finished_run_ends(false, true, 0));
        assert!(!finished_run_ends(false, false, u32::MAX));
    }

    #[test]
    fn the_default_limit_scales_with_the_frames() {
        assert_eq!(frames_time_limit(300), Duration::from_secs(360));
        assert_eq!(frames_time_limit(1), Duration::from_secs(61));
        assert_eq!(frames_time_limit(u32::MAX), Duration::from_secs(60 + u64::from(u32::MAX)));
    }

    #[test]
    fn the_limit_applies_to_frames_runs_only() {
        let window = RunOptions { frames: None, vsync: true, time_limit: Some(Duration::from_secs(5)) };
        assert_eq!(window.limit(), None);
        let frames = RunOptions { frames: Some(10), vsync: true, time_limit: None };
        assert_eq!(frames.limit(), Some(Duration::from_secs(70)));
        let capped = RunOptions { time_limit: Some(Duration::from_secs(15)), ..frames };
        assert_eq!(capped.limit(), Some(Duration::from_secs(15)));
    }

    #[test]
    fn cursor_fallback_emits_deltas_without_raw_motion() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        // Ungrabbed cursor moves are ignored.
        assert_eq!(fb.on_cursor_moved(t0, (640.0, 360.0), win, false, false), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (650.0, 365.0), win, false, false), (None, None));

        // First grabbed move establishes baseline with no delta.
        assert_eq!(fb.on_cursor_moved(t0, (640.0, 360.0), win, true, true), (None, None));
        // Subsequent moves inside the central 50% box emit exact deltas without recentering.
        assert_eq!(fb.on_cursor_moved(t0, (652.5, 355.0), win, true, true), (Some((12.5, -5.0)), None));
        // Duplicate position emits no delta.
        assert_eq!(fb.on_cursor_moved(t0, (652.5, 355.0), win, true, true), (None, None));
        // Bogus jump > 500 px in a single event is rejected as stale.
        assert_eq!(fb.on_cursor_moved(t0, (1200.0, 355.0), win, true, true), (None, Some((640.0, 360.0))));
        // Non-finite position resets cleanly.
        assert_eq!(fb.on_cursor_moved(t0, (f64::NAN, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (600.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (605.0, 362.0), win, true, true), (Some((5.0, 2.0)), None));
    }

    #[test]
    fn cursor_fallback_suppresses_deltas_during_raw_motion() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        fb.note_raw_motion(t0);
        // Raw input is active within 100 ms: CursorMoved must never double-count or recenter.
        assert_eq!(fb.on_cursor_moved(t0 + Duration::from_millis(10), (640.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0 + Duration::from_millis(50), (980.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0 + Duration::from_millis(100), (990.0, 360.0), win, true, true), (None, None));

        // Once raw motion has been silent for > 100 ms, first CursorMoved re-seeds cleanly (zero double-count),
        // then subsequent moves emit deltas.
        let t_after = t0 + Duration::from_millis(150);
        assert_eq!(fb.on_cursor_moved(t_after, (1000.0, 360.0), win, true, true), (None, Some((640.0, 360.0))));
        fb.clear_recenter();
        assert_eq!(fb.on_cursor_moved(t_after, (1010.0, 360.0), win, true, true), (Some((10.0, 0.0)), Some((640.0, 360.0))));
    }

    #[test]
    fn cursor_fallback_recenters_outside_central_box_and_handles_coalesced_warp() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720); // central 50% box: x in [320, 960], y in [180, 540], center (640, 360)

        assert_eq!(fb.on_cursor_moved(t0, (950.0, 360.0), win, true, true), (None, None));
        // Still on the boundary (|960 - 640| == 320 == w * 0.25): no recenter yet.
        assert_eq!(fb.on_cursor_moved(t0, (960.0, 360.0), win, true, true), (Some((10.0, 0.0)), None));
        // Crossing outside central 50% box emits delta and requests recenter to (640, 360).
        assert_eq!(fb.on_cursor_moved(t0, (975.0, 360.0), win, true, true), (Some((15.0, 0.0)), Some((640.0, 360.0))));
        // Synthetic warp-back event within 2 px of center is ignored with zero reverse snap.
        assert_eq!(fb.on_cursor_moved(t0, (641.0, 359.5), win, true, true), (None, None));
        // Next real move from center produces clean forward delta.
        assert_eq!(fb.on_cursor_moved(t0, (656.0, 359.5), win, true, true), (Some((15.0, 0.0)), None));

        // Coalesced WM_MOUSEMOVE landing +8 px past center after warp must emit +8 px (NOT -327 px snap!).
        assert_eq!(fb.on_cursor_moved(t0, (975.0, 360.0), win, true, true), (Some((319.0, 0.5)), Some((640.0, 360.0))));
        assert_eq!(fb.on_cursor_moved(t0, (648.0, 362.0), win, true, true), (Some((8.0, 2.0)), None));

        // Visible ungrabbed RMB drag-look emits deltas without warping the visible cursor.
        let mut drag = CursorFallback::<u32>::default();
        assert_eq!(drag.on_cursor_moved(t0, (1000.0, 360.0), win, true, false), (None, None));
        assert_eq!(drag.on_cursor_moved(t0, (1012.0, 356.0), win, true, false), (Some((12.0, -4.0)), None));

        // Tiny window (< 64 px) never requests recentering.
        let mut small = CursorFallback::<u32>::default();
        assert_eq!(small.on_cursor_moved(t0, (10.0, 10.0), (32, 32), true, true), (None, None));
        assert_eq!(small.on_cursor_moved(t0, (30.0, 10.0), (32, 32), true, true), (Some((20.0, 0.0)), None));
    }

    #[test]
    fn cursor_fallback_handles_ignored_recenter_and_timeout_without_eating_moves() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        assert_eq!(fb.on_cursor_moved(t0, (955.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (970.0, 360.0), win, true, true), (Some((15.0, 0.0)), Some((640.0, 360.0))));
        // Remote desktop ignored set_cursor_position; next real move continues from 970 -> 985.
        assert_eq!(fb.on_cursor_moved(t0, (985.0, 360.0), win, true, true), (Some((15.0, 0.0)), Some((640.0, 360.0))));
        // After timeout expires, moving back through center emits its real delta cleanly.
        let t_late = t0 + Duration::from_millis(200);
        assert_eq!(fb.on_cursor_moved(t_late, (640.0, 360.0), win, true, true), (Some((-345.0, 0.0)), None));
    }

    #[test]
    fn cursor_fallback_reset_prevents_snap_after_focus_loss_or_ungrab() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        assert_eq!(fb.on_cursor_moved(t0, (500.0, 300.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (520.0, 310.0), win, true, true), (Some((20.0, 10.0)), None));
        // Focus loss or ungrab resets cursor history.
        fb.reset();
        // Re-grabbing at a distant cursor position does not snap the camera.
        assert_eq!(fb.on_cursor_moved(t0, (800.0, 400.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (812.0, 396.0), win, true, true), (Some((12.0, -4.0)), None));
    }

    #[test]
    fn absolute_raw_mouse_motion_is_ignored_and_allows_cursor_fallback() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        // Win32 MOUSE_MOVE_ABSOLUTE (0..=65535) packet is rejected and latches device 1.
        assert_eq!(fb.on_raw_motion(1, t0, (32768.0, 32768.0)), None);
        assert!(fb.take_absolute_raw_log());
        assert!(!fb.take_absolute_raw_log());

        // Subsequent small packets from the latched device stay rejected without suppressing fallback.
        assert_eq!(fb.on_raw_motion(1, t0, (15.0, 20.0)), None);

        // CursorMoved fallback immediately emits accurate deltas with zero suppression.
        assert_eq!(fb.on_cursor_moved(t0, (640.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (658.0, 351.0), win, true, true), (Some((18.0, -9.0)), None));

        // Even if a prior small packet armed raw-motion suppression, latching clears last_raw_motion immediately.
        let mut fb2 = CursorFallback::<u32>::default();
        assert_eq!(fb2.on_raw_motion(1, t0, (5.0, 5.0)), Some((5.0, 5.0)));
        assert_eq!(fb2.on_raw_motion(1, t0, (32768.0, 32768.0)), None);
        assert_eq!(fb2.on_cursor_moved(t0, (640.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb2.on_cursor_moved(t0, (650.0, 364.0), win, true, true), (Some((10.0, 4.0)), None));
    }

    #[test]
    fn physical_mouse_device_still_works_alongside_ignored_absolute_device() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        // Latch device 1 as an absolute pointer.
        assert_eq!(fb.on_raw_motion(1, t0, (32768.0, 32768.0)), None);
        // Physical mouse (device 2) still passes through and suppresses CursorMoved for 100 ms.
        assert_eq!(fb.on_raw_motion(2, t0, (-8.0, 5.0)), Some((-8.0, 5.0)));
        // Further packets from ignored device 1 do not clear device 2's suppression.
        assert_eq!(fb.on_raw_motion(1, t0 + Duration::from_millis(5), (32770.0, 32770.0)), None);
        assert_eq!(fb.on_cursor_moved(t0 + Duration::from_millis(10), (640.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0 + Duration::from_millis(100), (660.0, 360.0), win, true, true), (None, None));
    }

    #[test]
    fn raw_mouse_spike_above_cap_is_rejected_without_suppressing_fallback() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720);

        // Non-finite and zero packets are rejected cleanly.
        assert_eq!(fb.on_raw_motion(1, t0, (f64::NAN, 1.0)), None);
        assert_eq!(fb.on_raw_motion(1, t0, (0.0, 0.0)), None);
        // Negative-signed large spike > 400 px is rejected without latching device 1 or suppressing fallback.
        assert_eq!(fb.on_raw_motion(1, t0, (-600.0, 600.0)), None);
        assert!(!fb.take_absolute_raw_log());
        assert_eq!(fb.on_cursor_moved(t0, (640.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (652.0, 354.0), win, true, true), (Some((12.0, -6.0)), None));
        // Device 1 was not latched, so subsequent normal relative motion still succeeds.
        assert_eq!(fb.on_raw_motion(1, t0, (10.0, -6.0)), Some((10.0, -6.0)));
    }

    #[test]
    fn coalesced_warp_ignores_far_real_move_when_recenter_ignored() {
        let mut fb = CursorFallback::<u32>::default();
        let t0 = Instant::now();
        let win = (1280, 720); // center (640, 360)

        assert_eq!(fb.on_cursor_moved(t0, (960.0, 360.0), win, true, true), (None, None));
        assert_eq!(fb.on_cursor_moved(t0, (975.0, 360.0), win, true, true), (Some((15.0, 0.0)), Some((640.0, 360.0))));
        // Remote desktop ignored SetCursorPos; moving left from (975, 360) to (780, 360) is 140 px from center
        // (> 128 px MAX_COALESCED_WARP_RADIUS_PX), so it must emit real delta (-195, 0), NOT inverted (+140, 0).
        let t1 = t0 + Duration::from_millis(16);
        assert_eq!(fb.on_cursor_moved(t1, (780.0, 360.0), win, true, true), (Some((-195.0, 0.0)), None));
    }

    #[test]
    fn control_flow_polls_when_uncapped_and_not_backing_off() {
        let now = Instant::now();
        let deadline = now + Duration::from_secs(10);
        assert_eq!(select_control_flow(false, false, now, None), ControlFlow::Poll);
        assert_eq!(select_control_flow(false, false, now, Some(deadline)), ControlFlow::Poll);
    }

    #[test]
    fn control_flow_waits_when_vsync_or_backing_off() {
        let now = Instant::now();
        let earlier = now + Duration::from_millis(2);
        let later = now + Duration::from_secs(10);

        // VSync on, presenting: preserve Wait / WaitUntil(deadline).
        assert_eq!(select_control_flow(true, false, now, None), ControlFlow::Wait);
        assert_eq!(select_control_flow(true, false, now, Some(later)), ControlFlow::WaitUntil(later));

        // Backing off (whether VSync is on or off): wait until earliest of retry and deadline.
        assert_eq!(
            select_control_flow(true, true, now, None),
            ControlFlow::WaitUntil(now + SKIP_WAIT)
        );
        assert_eq!(
            select_control_flow(false, true, now, None),
            ControlFlow::WaitUntil(now + SKIP_WAIT)
        );
        assert_eq!(
            select_control_flow(false, true, now, Some(earlier)),
            ControlFlow::WaitUntil(earlier)
        );
        assert_eq!(
            select_control_flow(false, true, now, Some(later)),
            ControlFlow::WaitUntil(now + SKIP_WAIT)
        );
    }

    #[test]
    fn attach_adapter_scope_sets_and_restores_device_type() {
        assert_eq!(attaching_adapter_device_type(), None);
        assert_eq!(attaching_gpu_session_id(), None);
        {
            let _outer = AttachAdapterScope::enter(wgpu::DeviceType::IntegratedGpu, Some(11));
            assert_eq!(attaching_adapter_device_type(), Some(wgpu::DeviceType::IntegratedGpu));
            assert_eq!(attaching_gpu_session_id(), Some(11));
            {
                let _inner = AttachAdapterScope::enter(wgpu::DeviceType::DiscreteGpu, Some(22));
                assert_eq!(attaching_adapter_device_type(), Some(wgpu::DeviceType::DiscreteGpu));
                assert_eq!(attaching_gpu_session_id(), Some(22));
            }
            assert_eq!(attaching_adapter_device_type(), Some(wgpu::DeviceType::IntegratedGpu));
            assert_eq!(attaching_gpu_session_id(), Some(11));
        }
        assert_eq!(attaching_adapter_device_type(), None);
        assert_eq!(attaching_gpu_session_id(), None);
    }

    #[derive(Default)]
    struct DummyDrawer;
    impl Drawer for DummyDrawer {
        fn attach(
            &mut self,
            _device: &wgpu::Device,
            _queue: &wgpu::Queue,
            _format: wgpu::TextureFormat,
        ) -> Result<(), String> {
            Ok(())
        }

        fn window_event(&mut self, _event: &WindowEvent) {}

        fn mouse_motion(&mut self, _dx: f64, _dy: f64) {}

        fn encode(
            &mut self,
            _device: &wgpu::Device,
            _queue: &wgpu::Queue,
            _encoder: &mut wgpu::CommandEncoder,
            _target: &wgpu::TextureView,
            _size: (u32, u32),
            _dt: Duration,
        ) -> Result<(), String> {
            Ok(())
        }

        fn presented(&mut self, _device: &wgpu::Device, _queue: &wgpu::Queue) -> Result<(), String> {
            Ok(())
        }
    }
    impl AdapterDrawer for DummyDrawer {}

    #[test]
    fn channel_loading_driver_handles_pending_ready_and_build() {
        let (tx, rx) = mpsc::channel::<Result<u32, String>>();
        let mut driver = ChannelLoadingDriver::<u32, crate::sim::StubWorld, DummyDrawer, _> {
            rx: Some(rx),
            payload: None,
            builder: Some(|val: u32| {
                assert_eq!(val, 42);
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            }),
            _marker: PhantomData,
        };
        assert_eq!(driver.try_take_ready(), LoadingCheck::Pending);
        tx.send(Ok(42)).unwrap();
        assert_eq!(driver.try_take_ready(), LoadingCheck::Ready);
        assert_eq!(driver.try_take_ready(), LoadingCheck::Ready);
        assert!(driver.build_session().is_ok());
        assert!(driver.build_session().is_err());
    }

    #[test]
    fn channel_loading_driver_propagates_loader_error_and_disconnect() {
        let (tx, rx) = mpsc::channel::<Result<u32, String>>();
        let mut err_driver = ChannelLoadingDriver::<u32, crate::sim::StubWorld, DummyDrawer, _> {
            rx: Some(rx),
            payload: None,
            builder: Some(|_: u32| {
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            }),
            _marker: PhantomData,
        };
        tx.send(Err("boom".into())).unwrap();
        assert_eq!(err_driver.try_take_ready(), LoadingCheck::Failed("boom".into()));

        let (tx2, rx2) = mpsc::channel::<Result<u32, String>>();
        drop(tx2);
        let mut disc_driver = ChannelLoadingDriver::<u32, crate::sim::StubWorld, DummyDrawer, _> {
            rx: Some(rx2),
            payload: None,
            builder: Some(|_: u32| {
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            }),
            _marker: PhantomData,
        };
        assert!(matches!(disc_driver.try_take_ready(), LoadingCheck::Failed(_)));
    }

    #[test]
    fn loading_phase_requests_cancel_and_joins_worker_cleanly_on_drop() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let progress = LoadingProgress::new("SANCTUARY", "TEST");
        let worker_progress = progress.clone();
        let observed_cancel = Arc::new(AtomicBool::new(false));
        let observed_clone = Arc::clone(&observed_cancel);
        let (_tx, rx) = mpsc::channel::<Result<(), String>>();
        let worker = std::thread::spawn(move || {
            while !worker_progress.is_cancelled() {
                std::thread::sleep(Duration::from_millis(2));
            }
            observed_clone.store(true, Ordering::SeqCst);
        });
        let phase = LoadingPhase {
            progress,
            renderer: None,
            startup_intro: None,
            on_cancel: None,
            driver: Box::new(ChannelLoadingDriver::<(), crate::sim::StubWorld, DummyDrawer, _> {
                rx: Some(rx),
                payload: None,
                builder: Some(|()| {
                    Ok((
                        crate::sim::StubWorld::new(),
                        DummyDrawer,
                        InputCollector::new(false),
                    ))
                }),
                _marker: PhantomData,
            }),
            ready_flag: Arc::new(AtomicBool::new(false)),
            frames_presented: 0,
            fade_out: None,
            worker: Some(worker),
            last_frame: None,
        };
        drop(phase);
        assert!(observed_cancel.load(Ordering::SeqCst));
    }

    #[test]
    fn fullscreen_toggle_recognizes_f11_and_alt_enter_only() {
        let none = ModifiersState::empty();
        let alt = ModifiersState::ALT;

        // F11 triggers on initial press with or without modifiers, ignores repeats and releases.
        assert!(is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::F11),
            ElementState::Pressed,
            false,
            none,
        ));
        assert!(!is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::F11),
            ElementState::Pressed,
            true,
            none,
        ));
        assert!(!is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::F11),
            ElementState::Released,
            false,
            none,
        ));

        // Alt+Enter / Alt+NumpadEnter trigger on initial press; plain Enter & repeats do not.
        assert!(is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            false,
            alt,
        ));
        assert!(is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::NumpadEnter),
            ElementState::Pressed,
            false,
            alt,
        ));
        assert!(!is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            false,
            none,
        ));
        assert!(!is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Pressed,
            true,
            alt,
        ));
        assert!(!is_fullscreen_toggle_input(
            PhysicalKey::Code(KeyCode::Enter),
            ElementState::Released,
            false,
            alt,
        ));
        // Chord detector stays true for Alt+Enter repeats so window_event swallows held repeats.
        assert!(is_fullscreen_toggle_chord(PhysicalKey::Code(KeyCode::Enter), alt));
        assert!(!is_fullscreen_toggle_chord(PhysicalKey::Code(KeyCode::Enter), none));
    }

    #[test]
    fn spawn_loading_session_delivers_ready_payload_and_builds_session() {
        let progress = LoadingProgress::new("WINDSHEAR WASTE", "TRAVELING");
        let mut pending = spawn_loading_session(
            progress,
            |prog| {
                prog.set_stage(0.5, "Halfway");
                Ok(42u32)
            },
            |val| {
                assert_eq!(val, 42);
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            },
        )
        .expect("spawn_loading_session must succeed");
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut ready = false;
        while Instant::now() < deadline {
            match pending.phase.driver.try_take_ready() {
                LoadingCheck::Ready => {
                    ready = true;
                    break;
                }
                LoadingCheck::Pending => std::thread::sleep(Duration::from_millis(2)),
                LoadingCheck::Failed(e) => panic!("unexpected loader failure: {e}"),
            }
        }
        assert!(ready, "background loader must deliver payload promptly");
        pending.phase.join_worker();
        let (_sim, _drawer, _input) = pending
            .phase
            .driver
            .build_session()
            .expect("build_session must succeed");
    }

    #[test]
    fn grab_refused_is_treated_as_not_grabbed_for_retry_and_look_gate() {
        assert!(Grab::Locked.is_grabbed());
        assert!(Grab::Confined.is_grabbed());
        assert!(!Grab::Released.is_grabbed());
        assert!(
            !Grab::Refused("transient transition refusal".to_string()).is_grabbed(),
            "Grab::Refused must be treated as not-grabbed so sync_grab retries and keeps look gated cleanly"
        );
    }

    #[test]
    fn loading_transition_is_immediate_with_zero_artificial_hold_when_ready() {
        // Pending renders loading screen immediately on frame 0.
        assert_eq!(
            decide_loading_frame_action(&LoadingCheck::Pending, false),
            LoadingFrameAction::RenderLoading
        );
        // The millisecond loader signals Ready with no active intro, transition IMMEDIATELY (no extra hold frame).
        assert_eq!(
            decide_loading_frame_action(&LoadingCheck::Ready, false),
            LoadingFrameAction::TransitionNow
        );
        // Errors propagate cleanly even while an intro is active.
        assert_eq!(
            decide_loading_frame_action(&LoadingCheck::Failed("bad map".into()), true),
            LoadingFrameAction::Fail
        );
        assert_eq!(
            decide_loading_frame_action(&LoadingCheck::Failed("bad map".into()), false),
            LoadingFrameAction::Fail
        );
    }

    #[test]
    fn startup_intro_holds_transition_until_completed_or_skipped_then_hands_off_immediately() {
        struct MockIntro {
            active: bool,
            observed_ready: bool,
        }
        impl StartupIntroHook for MockIntro {
            fn is_active(&self) -> bool {
                self.active
            }
            fn set_loader_ready(&mut self, ready: bool) {
                self.observed_ready = ready;
            }
            fn encode(
                &mut self,
                _instance: &wgpu::Instance,
                _adapter: &wgpu::Adapter,
                _device: &wgpu::Device,
                _queue: &wgpu::Queue,
                _encoder: &mut wgpu::CommandEncoder,
                _target: &wgpu::TextureView,
                _size: (u32, u32),
                _dt: Duration,
                _progress: &LoadingProgress,
            ) -> Result<bool, String> {
                Ok(true)
            }
        }

        // Active intro keeps rendering even after loader signals Ready, until intro finishes/skips.
        assert_eq!(
            decide_loading_frame_action(&LoadingCheck::Ready, true),
            LoadingFrameAction::RenderLoading
        );

        let progress = LoadingProgress::new("WINDSHEAR WASTE", "TRAVELING");
        let mut pending = spawn_loading_session(
            progress,
            |_prog| Ok(7u32),
            |val| {
                assert_eq!(val, 7);
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            },
        )
        .expect("spawn_loading_session")
        .with_startup_intro(Box::new(MockIntro {
            active: true,
            observed_ready: false,
        }));

        // Wait until background loader thread flips is_ready().
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pending.is_ready() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(pending.is_ready(), "PendingLoadingSession::is_ready() must flip true immediately");
        // While intro is active, ready_for_immediate_transition stays false.
        assert!(!pending.phase.ready_for_immediate_transition());
        // Once intro finishes or is skipped (cleared), handoff is immediate on the very next frame.
        pending.phase.startup_intro = None;
        assert!(pending.phase.ready_for_immediate_transition());
        assert_eq!(
            decide_loading_frame_action(&pending.phase.driver.try_take_ready(), pending.phase.intro_active()),
            LoadingFrameAction::TransitionNow
        );
        pending.phase.join_worker();
    }

    #[test]
    fn control_flow_polls_immediately_when_loading_ready_even_with_vsync_and_backoff() {
        let now = Instant::now();
        let later = now + Duration::from_secs(10);
        // Even with VSync enabled and backing_off = true, loading_ready overrides to ControlFlow::Poll
        // so the transition happens immediately with zero SKIP_WAIT delay.
        assert_eq!(
            select_control_flow_with_loading(true, true, true, now, Some(later)),
            ControlFlow::Poll
        );
        assert_eq!(
            select_control_flow_with_loading(true, false, true, now, None),
            ControlFlow::Poll
        );
    }

    #[test]
    fn live_tune_f9_snapshot_key_triggers_on_non_repeat_press_only() {
        assert!(is_live_tune_snapshot_input(
            PhysicalKey::Code(KeyCode::F9),
            ElementState::Pressed,
            false,
        ));
        assert!(!is_live_tune_snapshot_input(
            PhysicalKey::Code(KeyCode::F9),
            ElementState::Pressed,
            true,
        ));
        assert!(!is_live_tune_snapshot_input(
            PhysicalKey::Code(KeyCode::F9),
            ElementState::Released,
            false,
        ));
        assert!(!is_live_tune_snapshot_input(
            PhysicalKey::Code(KeyCode::F11),
            ElementState::Pressed,
            false,
        ));
    }

    #[test]
    fn cancelled_startup_intro_marks_ready_for_immediate_abort_and_invokes_on_cancel_to_menumap() {
        struct CancellableIntro {
            cancelled: bool,
            handoff_called: Arc<AtomicBool>,
        }
        impl StartupIntroHook for CancellableIntro {
            fn is_active(&self) -> bool {
                !self.cancelled
            }
            fn was_cancelled(&self) -> bool {
                self.cancelled
            }
            fn on_handoff(&mut self) {
                self.handoff_called.store(true, Ordering::SeqCst);
            }
            fn encode(
                &mut self,
                _instance: &wgpu::Instance,
                _adapter: &wgpu::Adapter,
                _device: &wgpu::Device,
                _queue: &wgpu::Queue,
                _encoder: &mut wgpu::CommandEncoder,
                _target: &wgpu::TextureView,
                _size: (u32, u32),
                _dt: Duration,
                _progress: &LoadingProgress,
            ) -> Result<bool, String> {
                Ok(true)
            }
        }

        let built_aborted_map = Arc::new(AtomicBool::new(false));
        let built_clone = Arc::clone(&built_aborted_map);
        let handoff_called = Arc::new(AtomicBool::new(false));
        let routed_to_menumap = Arc::new(AtomicBool::new(false));
        let routed_clone = Arc::clone(&routed_to_menumap);

        let progress = LoadingProgress::new("WINDSHEAR WASTE", "NEW GAME");
        let mut pending = spawn_loading_session(
            progress,
            |_prog| Ok(99u32),
            move |_val| {
                built_clone.store(true, Ordering::SeqCst);
                Ok((
                    crate::sim::StubWorld::new(),
                    DummyDrawer,
                    InputCollector::new(false),
                ))
            },
        )
        .expect("spawn_loading_session")
        .with_startup_intro(Box::new(CancellableIntro {
            cancelled: true,
            handoff_called: Arc::clone(&handoff_called),
        }))
        .with_on_cancel(move || {
            routed_clone.store(true, Ordering::SeqCst);
            let menu_progress = LoadingProgress::new("MENUMAP", "MAIN MENU");
            let next = spawn_loading_session(
                menu_progress,
                |_p| Ok(1u32),
                |_v| {
                    Ok((
                        crate::sim::StubWorld::new(),
                        DummyDrawer,
                        InputCollector::new(false),
                    ))
                },
            )?;
            Ok(Some(next))
        });

        assert!(pending.phase.intro_cancelled());
        assert!(!pending.phase.intro_active());
        assert!(pending.phase.ready_for_immediate_transition());

        // Simulate the exact abort_cancelled_loading teardown path: join worker, run on_handoff,
        // drop aborted loading without calling build_session, and invoke on_cancel -> Menumap.
        pending.phase.join_worker();
        if let Some(mut intro) = pending.phase.startup_intro.take() {
            intro.on_handoff();
        }
        let on_cancel = pending.phase.on_cancel.take().expect("on_cancel registered");
        drop(pending);

        assert!(handoff_called.load(Ordering::SeqCst));
        assert!(
            !built_aborted_map.load(Ordering::SeqCst),
            "cancelled Glacial_P loading must NEVER invoke build_session"
        );
        let replacement = on_cancel()
            .expect("on_cancel must succeed")
            .expect("on_cancel must return replacement Menumap session");
        assert!(routed_to_menumap.load(Ordering::SeqCst));
        drop(replacement);
    }
}
