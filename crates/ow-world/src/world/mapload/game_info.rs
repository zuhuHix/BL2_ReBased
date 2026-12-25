//! Owner: lane IMPL-MAPLOAD-GAMEINFO (updated by lane IMPL-MAPLOAD-GAPS). The game info routine of the map load
//! (`NATIVE_MAP_LOAD.md` section 3; `NATIVE_MAPLOAD_GAPS.md` section 1), in `ParityMode::Off`, coded from the published
//! notes alone (clean room, `docs/LANE_BRIEF.md`). AI-assisted (Antigravity). Every rule here is **UNVERIFIED** in the
//! running game.
//!
//! [`spawn_game_info`] and [`spawn_game_info_with`] implement game info setup (`NATIVE_MAPLOAD_GAPS.md` §1.1–§1.4):
//!
//! 1. **Early no-op gate:** returns [`GameInfoBranch::AlreadySet`] when `WorldInfo.Game` is already non-None, and
//!    [`GameInfoBranch::ClientSkipped`] (with `game: None`) when `WorldInfo.NetMode == NM_Client` (`3`). Standalone (`0`),
//!    dedicated server (`1`), and listen server (`2`) all proceed. `WorldInfo.bBegunPlay` is not gated.
//! 2. **Step A (`GAME=` URL option):** extracts the first case-insensitive `GAME=` option, resolves short aliases against
//!    `Engine.GameInfo`'s class default object (`GameInfoClassAliases` `{ ShortName, GameClassName }`), strips optional
//!    `Class'...'` syntax, and tries to load as a `GameInfo` subclass. On failure logs the warning and falls through to
//!    Step B.
//! 3. **Step B (`WorldInfo.DefaultGameType`):** if Step A did not load a class and `WorldInfo.DefaultGameType` is set,
//!    selects that class.
//! 4. **Step C (Game INI fallback):** selects `DefaultServerGame` on servers (dedicated/listen, `?Listen`, or an
//!    installed `Engine` with `Client == None`) and `DefaultGame` otherwise. If absent or unloadable, falls back to
//!    `Engine.GameInfo` (when present in the store) and skips Step D (`SetGameType`).
//! 5. **Step D (`SetGameType`):** for Steps A, B, and a successful Step C (not the `Engine.GameInfo` fallback), invokes
//!    `SetGameType(MapName, Options, Portal)` on the selected class's CDO when the class declares `SetGameType`, replacing
//!    `GameClass` with the returned class.
//! 6. **Step E (Spawn & store):** spawns `GameClass` via [`crate::actors::spawn`] and stores it in `WorldInfo.Game`.
//!
//! **Game INI parsing (`NATIVE_MAPLOAD_GAPS.md` §1.3–§1.4):** supports continuation lines (`\\`), quoted values with
//! `\\`, `\"`, `\n`, and two-hex-digit `\XX` escapes, `Combine` overlay operators (`+`, `-`, `.`, `!`, plain overwrite),
//! `Read` literal keys, last-wins single-value lookup, and `BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini`
//! layering (so `WillowGame.ini` overrides `DefaultGame.ini`).
//!
//! `ParityMode::Reference` is unchanged: the C++ has no map load, so the routine is `NotYet { NotPorted }` there.

use std::path::Path;

use ow_core::{NotYet, ParityMode};
use ow_object::ids::{ClassId, ObjRef};
use ow_object::layout::PropKind;
use ow_object::value::Value;
use ow_vm::api::Vm;
use ow_vm::error::VmError;

use super::{GAPS_RECORD, RECORD};
use crate::actors::{self, NET_MODE_CLIENT, SpawnRequest, after_writes, call_with_zeros};
use crate::world::World;
use crate::world::online::EngineObject;

/// The base engine game INI relative to the install folder.
pub const BASE_GAME_INI: &str = "Engine/Config/BaseGame.ini";
/// The game INI the configured default game is read from, relative to the install folder.
pub const DEFAULT_GAME_INI: &str = "WillowGame/Config/DefaultGame.ini";
/// The user game INI overlaid on top of `DefaultGame.ini`, relative to the install folder.
pub const USER_GAME_INI: &str = "WillowGame/Config/WillowGame.ini";

/// The most bytes an installed INI read accepts; a larger file is refused (review r1 of #537).
pub const MAX_INI_BYTES: u64 = 1 << 20;

/// The `NetMode` values (`Engine.WorldInfo.ENetMode`).
pub const NET_MODE_STANDALONE: u8 = 0;
pub const NET_MODE_DEDICATED_SERVER: u8 = 1;
pub const NET_MODE_LISTEN_SERVER: u8 = 2;

/// The note's text for a game info class that is not there (NATIVE_MAP_LOAD.md section 3).
pub fn not_found_text(class: &str) -> String {
    format!("GameInfo class '{class}' not found (or could not be loaded)")
}

/// What the caller states for [`spawn_game_info`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GameInfoInput<'a> {
    /// The URL's options, joined with `?` before each (the slice's load has none: empty).
    pub options: &'a str,
    /// The configured default game's class path (`[Engine.GameInfo] DefaultGame`), `None` when the ini has no key.
    pub default_game: Option<&'a str>,
}

/// Full inputs for [`spawn_game_info_with`], adding map name, portal, and `DefaultServerGame`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct GameInfoOptions<'a> {
    pub map_name: &'a str,
    pub options: &'a str,
    pub portal: &'a str,
    pub default_game: Option<&'a str>,
    pub default_server_game: Option<&'a str>,
}

/// Which branch of the routine ran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameInfoBranch {
    /// `WorldInfo.Game` already held a game info: nothing done.
    AlreadySet,
    /// `WorldInfo.NetMode == NM_Client`: network clients do not spawn a `GameInfo`.
    ClientSkipped,
    /// Step A: loaded from the URL's `GAME=` option (after alias resolution) and passed through `SetGameType`.
    UrlOption,
    /// Step B: selected from `WorldInfo.DefaultGameType` and passed through `SetGameType`.
    DefaultGameType,
    /// Step C: loaded from the configured game INI (`DefaultGame` or `DefaultServerGame`) and passed through `SetGameType`.
    ConfiguredDefault,
    /// Step C fallback: INI key was absent or unloadable, so `Engine.GameInfo` was spawned and `SetGameType` skipped.
    FallbackEngineGameInfo,
}

/// What [`spawn_game_info`] did: the game info in `WorldInfo.Game` (`None` on [`GameInfoBranch::ClientSkipped`]),
/// its class path, and the branch taken.
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameInfoSpawned {
    pub game: Option<ObjRef>,
    pub class: String,
    pub branch: GameInfoBranch,
}

// ---------------------------------------------------------------------------------------------------------------
// UE3 config INI parsing (NATIVE_MAPLOAD_GAPS.md sections 1.3 and 1.4, UNVERIFIED in game)
// ---------------------------------------------------------------------------------------------------------------

/// Joins UE3 INI continuation lines ending with `\\` (`NATIVE_MAPLOAD_GAPS.md` section 1.4).
fn logical_ini_lines(text: &str) -> Vec<String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut lines = Vec::new();
    let mut current = String::new();
    let mut continuing = false;
    for raw in text.split('\n') {
        let raw = raw.strip_suffix('\r').unwrap_or(raw);
        let piece = if continuing { raw.trim_start_matches([' ', '\t']) } else { raw };
        if continuing {
            current.push(' ');
        }
        if let Some(before) = piece.strip_suffix("\\\\") {
            current.push_str(before);
            continuing = true;
        } else {
            current.push_str(piece);
            lines.push(std::mem::take(&mut current));
            continuing = false;
        }
    }
    if continuing || !current.is_empty() {
        lines.push(current);
    }
    lines
}

fn hex_nibble(c: char) -> u32 {
    match c {
        '0'..='9' => (c as u32) - ('0' as u32),
        'a'..='f' => 10 + (c as u32) - ('a' as u32),
        'A'..='F' => 10 + (c as u32) - ('A' as u32),
        _ => 0,
    }
}

/// Decodes a trimmed UE3 INI value (`NATIVE_MAPLOAD_GAPS.md` section 1.4): when starting with `"`, scans until the
/// closing unescaped `"` (or EOL), decoding `\\`, `\"`, `\n`, and two-hex-digit `\XX` escapes; values not starting
/// with `"` are returned verbatim.
fn unescape_ini_value(trimmed: &str) -> String {
    let Some(rest) = trimmed.strip_prefix('"') else {
        return trimmed.to_string();
    };
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(c) = chars.next() {
        if c == '"' {
            break;
        }
        if c == '\\' {
            let Some(next) = chars.next() else {
                break;
            };
            match next {
                '\\' => out.push('\\'),
                '"' => out.push('"'),
                'n' => out.push('\n'),
                first => {
                    let second = chars.next().unwrap_or('\0');
                    let code = (hex_nibble(first) << 4) | hex_nibble(second);
                    if let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                    }
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Applies one INI text layer (`combine = true` for `Combine` overlay files such as `DefaultGame.ini`,
/// `combine = false` for `Read` base/user files such as `BaseGame.ini` and `WillowGame.ini`) into `entries` for
/// section `section_name`.
fn apply_ini_layer(entries: &mut Vec<(String, String)>, text: &str, section_name: &str, combine: bool) {
    let mut in_section = false;
    for raw in logical_ini_lines(text) {
        let line = raw.trim_matches([' ', '\t']);
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            in_section = section.trim_matches([' ', '\t']).eq_ignore_ascii_case(section_name);
            continue;
        }
        if !in_section {
            continue;
        }
        let Some((raw_key, raw_val)) = line.split_once('=') else {
            continue;
        };
        let value = unescape_ini_value(raw_val.trim_matches([' ', '\t']));
        let key_leading = raw_key.trim_start_matches([' ', '\t']);
        if combine {
            let mut chars = key_leading.chars();
            let first = chars.next();
            match first {
                Some('+') => {
                    let k = chars.as_str().trim_end_matches([' ', '\t']);
                    if !entries.iter().any(|(ek, ev)| ek.eq_ignore_ascii_case(k) && ev == &value) {
                        entries.push((k.to_string(), value));
                    }
                }
                Some('-') => {
                    let k = chars.as_str().trim_end_matches([' ', '\t']);
                    if let Some(pos) = entries.iter().position(|(ek, ev)| ek.eq_ignore_ascii_case(k) && ev == &value) {
                        entries.remove(pos);
                    }
                }
                Some('.') => {
                    let k = chars.as_str().trim_end_matches([' ', '\t']);
                    entries.push((k.to_string(), value));
                }
                Some('!') => {
                    let k = chars.as_str().trim_end_matches([' ', '\t']);
                    entries.retain(|(ek, _)| !ek.eq_ignore_ascii_case(k));
                }
                _ => {
                    let k = key_leading.trim_end_matches([' ', '\t']);
                    if let Some(existing) = entries.iter_mut().rev().find(|(ek, _)| ek.eq_ignore_ascii_case(k)) {
                        existing.1 = value;
                    } else {
                        entries.push((k.to_string(), value));
                    }
                }
            }
        } else {
            let k = key_leading.trim_end_matches([' ', '\t']);
            entries.push((k.to_string(), value));
        }
    }
}

/// Reads a single-value key from section `[Engine.GameInfo]` across ordered `(text, combine)` INI layers using
/// UE3 config INI last-wins semantics (`NATIVE_MAPLOAD_GAPS.md` sections 1.3–1.4, UNVERIFIED in game).
pub fn merged_game_ini_key(layers: &[(&str, bool)], key: &str) -> Option<String> {
    let mut entries = Vec::new();
    for &(text, combine) in layers {
        apply_ini_layer(&mut entries, text, "Engine.GameInfo", combine);
    }
    entries
        .iter()
        .rev()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
        .filter(|v| !v.is_empty())
}

/// Reads `key` from section `[Engine.GameInfo]` in a single INI text (`combine = true` for overlay operators,
/// `combine = false` for base/user `Read` semantics).
pub fn game_ini_key(text: &str, key: &str, combine: bool) -> Option<String> {
    merged_game_ini_key(&[(text, combine)], key)
}

/// The configured default game in a game INI's text: the value of `DefaultGame` in section `[Engine.GameInfo]`
/// (`NATIVE_MAPLOAD_GAPS.md` section 1.4, UNVERIFIED in game: supports quoted values with escapes, overlay prefix
/// operators `+`/`-`/`.`/`!`, and last-wins duplicate resolution). Returns `Ok(None)` when absent or empty.
pub fn default_game_from_ini(text: &str) -> Result<Option<String>, NotYet> {
    Ok(game_ini_key(text, "DefaultGame", true))
}

fn read_capped_ini(path: &Path) -> Result<String, VmError> {
    use std::io::Read as _;
    let io = |e: std::io::Error| data_error(format!("reading {}: {e}", path.display()));
    let mut bytes = Vec::new();
    std::fs::File::open(path).map_err(io)?.take(MAX_INI_BYTES + 1).read_to_end(&mut bytes).map_err(io)?;
    if bytes.len() as u64 > MAX_INI_BYTES {
        return Err(data_error(format!("{} is larger than {MAX_INI_BYTES} bytes", path.display())));
    }
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

fn installed_game_ini_key(root: &Path, key: &str) -> Result<Option<String>, VmError> {
    let mut owned: Vec<(String, bool)> = Vec::new();
    // BaseGame.ini (optional Read base) -> DefaultGame.ini (required Combine overlay) -> WillowGame.ini (optional Read user override).
    let base_path = ow_core::install::resolve_or_join(root, BASE_GAME_INI).map_err(|e| data_error(e.to_string()))?;
    if base_path.exists() {
        owned.push((read_capped_ini(&base_path)?, false));
    }
    let default_path = ow_core::install::resolve_or_join(root, DEFAULT_GAME_INI).map_err(|e| data_error(e.to_string()))?;
    owned.push((read_capped_ini(&default_path)?, true));
    let user_path = ow_core::install::resolve_or_join(root, USER_GAME_INI).map_err(|e| data_error(e.to_string()))?;
    if user_path.exists() {
        owned.push((read_capped_ini(&user_path)?, false));
    }
    let refs: Vec<(&str, bool)> = owned.iter().map(|(t, c)| (t.as_str(), *c)).collect();
    Ok(merged_game_ini_key(&refs, key))
}

/// Reads `[Engine.GameInfo] DefaultGame` across the installed `BaseGame.ini` -> `DefaultGame.ini` -> `WillowGame.ini`
/// hierarchy under `root` (`NATIVE_MAPLOAD_GAPS.md` section 1.3; `WillowGame.ini` overrides `DefaultGame.ini`).
/// Each file is capped at [`MAX_INI_BYTES`].
pub fn installed_default_game(root: &Path) -> Result<Option<String>, VmError> {
    installed_game_ini_key(root, "DefaultGame")
}

/// Reads `[Engine.GameInfo] DefaultServerGame` across the installed game INI hierarchy under `root`.
pub fn installed_default_server_game(root: &Path) -> Result<Option<String>, VmError> {
    installed_game_ini_key(root, "DefaultServerGame")
}

/// Strips optional UE3 single-quoted class syntax (`Class'Pkg.Name'` -> `Pkg.Name`, `NATIVE_MAPLOAD_GAPS.md` §1.4).
pub(crate) fn strip_class_syntax(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 7
        && trimmed
            .as_bytes()
            .get(..6)
            .is_some_and(|b| b[..5].eq_ignore_ascii_case(b"class") && b[5] == b'\'')
        && trimmed.ends_with('\'')
    {
        &trimmed[6..trimmed.len() - 1]
    } else {
        trimmed
    }
}

/// The value of the first `GAME=` option in `options` (key compared without case), if any.
pub fn game_option(options: &str) -> Option<&str> {
    options.split('?').find_map(|o| {
        let (key, value) = o.split_once('=')?;
        key.trim().eq_ignore_ascii_case("GAME").then_some(value)
    })
}

/// Whether `options` contains a `?Listen` token (case-insensitive, with or without `=`).
fn has_listen_option(options: &str) -> bool {
    options.split('?').any(|o| {
        let key = o.split_once('=').map_or(o, |(k, _)| k).trim();
        key.eq_ignore_ascii_case("Listen")
    })
}

/// Returns `NotRead` when `o` is unloaded, failed to load, has an undefined class layout, or lacks its class's slot
/// buffer (a load is a write).
pub(crate) fn require_resident(vm: &Vm, o: ObjRef, what: &str) -> Result<(), VmError> {
    let entry = vm.space.heap.get(o)?;
    let not_ready = match vm.space.classes.get_layout(entry.class) {
        Some(l) => !l.is_defined() || entry.slots.len() < l.slot_count() as usize,
        None => true,
    };
    if vm.defs.is_unloaded(&vm.space, o) || vm.defs.is_failed(&vm.space, o) || not_ready {
        return Err(NotYet::not_read(format!("{what}: object is not loaded (a load is a write)"), GAPS_RECORD).into());
    }
    Ok(())
}

/// Returns `NotRead` in `ParityMode::Off` when `o` (or its archetype chain) skipped property `name` at load time.
pub(crate) fn require_not_skipped(vm: &Vm, o: ObjRef, name: &str, what: &str) -> Result<(), VmError> {
    if vm.parity != ParityMode::Off {
        return Ok(());
    }
    let class = vm.space.heap.get(o)?.class;
    if let Some(prop) = vm.space.prop(class, name)
        && vm.defs.is_skipped_or_inherited(&vm.space, o, prop)
    {
        return Err(NotYet::not_read(
            format!("{what}: {name} was skipped when loading this object or its archetype"),
            GAPS_RECORD,
        )
        .into());
    }
    Ok(())
}

/// Returns `true` when an [`EngineObject`] is registered, declares `Client`, and its `Client` is `None`.
fn engine_client_is_none(vm: &Vm) -> Result<bool, VmError> {
    let Some(svc) = vm.service::<EngineObject>() else {
        return Ok(false);
    };
    let engine = svc.try_borrow().map_err(|_| VmError::ServiceBorrowed("EngineObject"))?.0;
    require_resident(vm, engine, "game info setup (EngineObject)")?;
    let class = vm.space.heap.get(engine)?.class;
    if vm.space.prop(class, "Client").is_none() {
        return Ok(false);
    }
    require_not_skipped(vm, engine, "Client", "game info setup (EngineObject)")?;
    Ok(actors::object(&vm.space, engine, "Client")?.is_none())
}

/// The three counters a write moves (#518): the heap's committed writes, the store's load transitions and the game
/// RNG's draws (a draw is a write, review r1 of #537).
///
/// It also keeps the VM's code loads (lane COUNTERS-MISS-CLASS-CODE-LOADS) for [`WriteMark::still`], the tests'
/// "nothing moved" check; [`WriteMark::moved`], which marks a runtime refusal, still reads only #518's three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WriteMark {
    heap: u64,
    loads: u64,
    draws: u64,
    code_loads: u64,
}

impl WriteMark {
    /// The counters now.
    pub fn now(vm: &Vm) -> Self {
        WriteMark {
            heap: vm.space.heap.committed_writes(),
            loads: vm.defs.load_transitions(),
            draws: vm.rng.draws(),
            code_loads: vm.class_code_loads(),
        }
    }

    /// Whether one of #518's three counters moved since this mark (not the code loads: see the type).
    pub fn moved(&self, vm: &Vm) -> bool {
        let now = WriteMark::now(vm);
        (now.heap, now.loads, now.draws) != (self.heap, self.loads, self.draws)
    }

    /// Whether nothing moved since this mark, the code loads included: the tests' write-free check.
    pub fn still(&self, vm: &Vm) -> bool {
        *self == WriteMark::now(vm)
    }

    /// `e`, marked "stopped after partial writes" when something was written since this mark (a `NotYet` only).
    pub fn mark(&self, vm: &Vm, e: VmError) -> VmError {
        if self.moved(vm) { after_writes(e) } else { e }
    }

    /// Like [`Self::mark`], also counting lazy class/code loads (`!self.still(vm)`) so every post-mutation failure
    /// across map-load entry points is marked `after_partial_writes`.
    pub fn mark_all(&self, vm: &Vm, e: VmError) -> VmError {
        if !self.still(vm) { after_writes(e) } else { e }
    }
}

fn world_info(world: &World) -> Result<ObjRef, VmError> {
    let info = world.actors().try_borrow().map_err(|_| VmError::ServiceBorrowed("Actors"))?.world_info();
    info.ok_or_else(|| {
        NotYet::layer_absent(
            "the game info of a world without its WorldInfo",
            "the map load (mapload::load_map)",
            RECORD,
        )
        .into()
    })
}

fn data_error(message: String) -> VmError {
    VmError::Script { function: "the game info routine".into(), message: format!("{message} ({RECORD}, section 3)") }
}

/// What the write-free preflight decided.
enum Preflight {
    Already(ObjRef),
    ClientSkipped,
    Resolve {
        info: ObjRef,
        game_slot_class: ClassId,
        default_game_type: Option<ClassId>,
        is_server: bool,
    },
}

fn preflight(world: &World, opts: &GameInfoOptions<'_>) -> Result<Preflight, VmError> {
    let vm = &world.vm;
    if vm.parity != ParityMode::Off {
        return Err(NotYet::not_ported(
            "the map load's game info routine under ParityMode::Reference (the C++ has no map load)",
            RECORD,
        )
        .into());
    }
    let info = world_info(world)?;
    require_resident(vm, info, "game info setup (WorldInfo)")?;
    let space = &vm.space;
    let game_prop = actors::prop_of(space, info, "Game")?;
    let game_slot_class = match space.classes.decl(game_prop).map(|d| (&d.kind, d.array_dim)) {
        Some((PropKind::Object { class }, 1)) => *class,
        _ => return Err(data_error("WorldInfo.Game is not declared as an object reference".into())),
    };
    require_not_skipped(vm, info, "Game", "game info setup (WorldInfo)")?;
    match actors::field(space, info, "Game")? {
        Value::Object(Some(game)) => return Ok(Preflight::Already(game)),
        Value::Object(None) => {}
        other => return Err(data_error(format!("WorldInfo.Game holds {}, expected an object", other.kind_name()))),
    }
    require_not_skipped(vm, info, "NetMode", "game info setup (WorldInfo)")?;
    let net_mode = actors::byte(space, info, "NetMode")?;
    if net_mode == NET_MODE_CLIENT {
        return Ok(Preflight::ClientSkipped);
    }
    require_not_skipped(vm, info, "DefaultGameType", "game info setup (WorldInfo)")?;
    let default_game_type = match actors::field(space, info, "DefaultGameType")? {
        Value::Class(c) => c,
        other => {
            return Err(data_error(format!("WorldInfo.DefaultGameType holds {}, expected a class", other.kind_name())));
        }
    };
    let is_server = net_mode == NET_MODE_DEDICATED_SERVER
        || net_mode == NET_MODE_LISTEN_SERVER
        || has_listen_option(opts.options)
        || engine_client_is_none(vm)?;
    Ok(Preflight::Resolve { info, game_slot_class, default_game_type, is_server })
}

/// The game info routine (`NATIVE_MAPLOAD_GAPS.md` section 1, UNVERIFIED in game).
pub fn spawn_game_info(world: &mut World, input: &GameInfoInput<'_>) -> Result<GameInfoSpawned, VmError> {
    let opts = GameInfoOptions { options: input.options, default_game: input.default_game, ..Default::default() };
    spawn_game_info_with(world, &opts)
}

/// Full game info setup entry point accepting map name, options, portal, `DefaultGame`, and `DefaultServerGame`.
pub fn spawn_game_info_with(world: &mut World, opts: &GameInfoOptions<'_>) -> Result<GameInfoSpawned, VmError> {
    let (info, game_slot_class, default_game_type, is_server) = match preflight(world, opts)? {
        Preflight::Already(game) => {
            let class = ow_attr::eval::class_path(&world.vm.space, game);
            return Ok(GameInfoSpawned { game: Some(game), class, branch: GameInfoBranch::AlreadySet });
        }
        Preflight::ClientSkipped => {
            return Ok(GameInfoSpawned { game: None, class: String::new(), branch: GameInfoBranch::ClientSkipped });
        }
        Preflight::Resolve { info, game_slot_class, default_game_type, is_server } => {
            (info, game_slot_class, default_game_type, is_server)
        }
    };
    let vm = &mut world.vm;
    let mark = WriteMark::now(vm);
    resolve_and_spawn(vm, &mark, info, game_slot_class, default_game_type, is_server, opts)
        .map_err(|e| mark.mark_all(vm, e))
}

fn wrote(vm: &Vm, mark: &WriteMark) -> bool {
    !mark.still(vm)
}

fn not_found(vm: &Vm, mark: &WriteMark, path: &str) -> VmError {
    let text = not_found_text(path);
    data_error(if wrote(vm, mark) { ow_core::notyet::mark_partial_writes(&text) } else { text })
}

fn class_path_of_id(vm: &Vm, id: ClassId) -> String {
    vm.space.classes.get_layout(id).map(|l| l.path().as_str().to_string()).unwrap_or_default()
}

/// Resolves a short alias in `Engine.GameInfo`'s CDO `GameInfoClassAliases` (`ShortName` -> `GameClassName`,
/// case-insensitive, `NATIVE_MAPLOAD_GAPS.md` section 1.1 Step A).
fn resolve_alias(vm: &mut Vm, raw: &str) -> Result<String, VmError> {
    let candidate = strip_class_syntax(raw);
    let Some(gi_class) = try_load_class(vm, "Engine.GameInfo")? else {
        return Ok(candidate.to_string());
    };
    if vm.space.prop(gi_class, "GameInfoClassAliases").is_none() {
        return Ok(candidate.to_string());
    }
    let cdo = match vm.defs.class_default(&mut vm.space, "Engine.GameInfo") {
        Ok(cdo) => cdo,
        Err(
            ow_defs::store::DefError::Store(ow_package::store::StoreError::PackageNotFound(_))
            | ow_defs::store::DefError::Reflect(ow_object::reflect::ReflectError::ClassNotFound(_))
            | ow_defs::store::DefError::NotADefinition(_),
        ) => return Ok(candidate.to_string()),
        Err(e) => return Err(VmError::from(e)),
    };
    require_resident(vm, cdo, "game info setup (GameInfo CDO)")?;
    require_not_skipped(vm, cdo, "GameInfoClassAliases", "game info setup (GameInfo CDO)")?;
    let val = actors::field(&vm.space, cdo, "GameInfoClassAliases")?;
    let Some(entries) = val.elements() else {
        return Ok(candidate.to_string());
    };
    let Some(short_id) = vm.space.names.find("ShortName") else {
        return Ok(candidate.to_string());
    };
    let Some(class_id) = vm.space.names.find("GameClassName") else {
        return Ok(candidate.to_string());
    };
    for entry in entries {
        let Some(st) = entry.as_struct() else {
            continue;
        };
        let Some(layout) = vm.space.classes.struct_layout(st.ty) else {
            continue;
        };
        let (Some((si, _)), Some((ci, _))) = (layout.field(short_id), layout.field(class_id)) else {
            continue;
        };
        let short = match st.fields.get(si as usize) {
            Some(Value::Str(s)) => s.as_ref(),
            _ => continue,
        };
        if short.eq_ignore_ascii_case(candidate)
            && let Some(Value::Str(full)) = st.fields.get(ci as usize)
            && !full.trim().is_empty()
        {
            return Ok(strip_class_syntax(full).to_string());
        }
    }
    Ok(candidate.to_string())
}

/// Looks up `path` without erroring on missing packages or unqualified names (so `GAME=Missing.Class` and
/// unknown aliases log and fall through cleanly, `NATIVE_MAPLOAD_GAPS.md` section 1.1).
fn try_load_class(vm: &mut Vm, path: &str) -> Result<Option<ClassId>, VmError> {
    if let Some(id) = vm.space.classes.by_path(path)
        && vm.space.classes.get_layout(id).is_some_and(|l| l.is_defined())
    {
        return Ok(Some(id));
    }
    if !path.contains('.') {
        return Ok(None);
    }
    match vm.find_class_if_present(path) {
        Ok(found) => Ok(found.filter(|&id| vm.space.classes.get_layout(id).is_some_and(|l| l.is_defined()))),
        Err(VmError::Def(ow_defs::store::DefError::Store(ow_package::store::StoreError::PackageNotFound(_)))) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Steps A through E of game info setup (`NATIVE_MAPLOAD_GAPS.md` sections 1.1–1.2, UNVERIFIED in game).
fn resolve_and_spawn(
    vm: &mut Vm,
    mark: &WriteMark,
    info: ObjRef,
    game_slot_class: ClassId,
    default_game_type: Option<ClassId>,
    is_server: bool,
    opts: &GameInfoOptions<'_>,
) -> Result<GameInfoSpawned, VmError> {
    let engine_gi = try_load_class(vm, "Engine.GameInfo")?;
    let is_valid_game_class = |vm: &Vm, c: ClassId| {
        vm.space.classes.is_child_of(c, game_slot_class)
            && engine_gi.is_none_or(|gi| vm.space.classes.is_child_of(c, gi))
    };

    let mut chosen: Option<(ClassId, GameInfoBranch)> = None;

    // Step A: GAME= URL option (with GameInfoClassAliases lookup).
    if let Some(raw) = game_option(opts.options).filter(|s| !s.trim().is_empty()) {
        let resolved = resolve_alias(vm, raw)?;
        if let Some(cls) = try_load_class(vm, &resolved)?
            && is_valid_game_class(vm, cls)
        {
            chosen = Some((cls, GameInfoBranch::UrlOption));
        } else {
            vm.log.push(format!("WARNING: {}", not_found_text(&resolved)));
        }
    }

    // Step B: WorldInfo.DefaultGameType.
    if chosen.is_none()
        && let Some(cls) = default_game_type
    {
        if !vm.space.classes.is_child_of(cls, game_slot_class) {
            let p = class_path_of_id(vm, cls);
            return Err(data_error(format!("{p} is not a class WorldInfo.Game can hold")));
        }
        chosen = Some((cls, GameInfoBranch::DefaultGameType));
    }

    // Step C: Game INI fallback (`DefaultServerGame` on servers, `DefaultGame` otherwise).
    if chosen.is_none() {
        let ini_raw = if is_server { opts.default_server_game } else { opts.default_game };
        let ini_path = ini_raw.map(strip_class_syntax).filter(|s| !s.is_empty());
        if let Some(path) = ini_path {
            if let Some(cls) = try_load_class(vm, path)? {
                if !vm.space.classes.is_child_of(cls, game_slot_class) {
                    return Err(data_error(format!("{path} is not a class WorldInfo.Game can hold")));
                }
                if engine_gi.is_none_or(|gi| vm.space.classes.is_child_of(cls, gi)) {
                    chosen = Some((cls, GameInfoBranch::ConfiguredDefault));
                }
            }
            if chosen.is_none() {
                if let Some(gi) = engine_gi
                    && vm.space.classes.is_child_of(gi, game_slot_class)
                {
                    chosen = Some((gi, GameInfoBranch::FallbackEngineGameInfo));
                } else {
                    return Err(not_found(vm, mark, path));
                }
            }
        } else if let Some(gi) = engine_gi
            && vm.space.classes.is_child_of(gi, game_slot_class)
        {
            chosen = Some((gi, GameInfoBranch::FallbackEngineGameInfo));
        } else {
            return Err(not_found(vm, mark, "Engine.GameInfo"));
        }
    }

    let (mut cls, branch) = chosen.ok_or_else(|| not_found(vm, mark, "Engine.GameInfo"))?;

    // Step D: SetGameType(MapName, Options, Portal) on GameClass's CDO (skipped on Step C Engine.GameInfo fallback).
    if branch != GameInfoBranch::FallbackEngineGameInfo {
        let set_game_type = match vm.find_loaded_method(cls, "SetGameType", None) {
            Some(found) => found,
            None => vm.find_method(cls, "SetGameType", None)?,
        };
        if let Some(func) = set_game_type {
            let cls_path = class_path_of_id(vm, cls);
            let cdo = vm.defs.class_default(&mut vm.space, &cls_path)?;
            let res = call_with_zeros(
                vm,
                func,
                Some(cdo),
                vec![
                    Value::Str(opts.map_name.into()),
                    Value::Str(opts.options.into()),
                    Value::Str(opts.portal.into()),
                ],
            )?;
            match res.ret {
                Value::Class(Some(returned)) => {
                    if !vm.space.classes.is_child_of(returned, game_slot_class) {
                        let p = class_path_of_id(vm, returned);
                        return Err(data_error(format!("SetGameType returned {p}, which WorldInfo.Game cannot hold")));
                    }
                    cls = returned;
                }
                Value::Class(None) => return Err(not_found(vm, mark, &cls_path)),
                other => {
                    return Err(data_error(format!("SetGameType returned {}, expected a class", other.kind_name())));
                }
            }
        }
    }

    // Step E: Spawn and store in WorldInfo.Game.
    let final_path = class_path_of_id(vm, cls);
    let Some(game) = actors::spawn(vm, info, &SpawnRequest::new(Some(cls)))? else {
        vm.log.push(not_found_text(&final_path));
        return Err(not_found(vm, mark, &final_path));
    };
    actors::set_field(&mut vm.space, info, "Game", Value::Object(Some(game)))?;
    Ok(GameInfoSpawned { game: Some(game), class: final_path, branch })
}

#[cfg(test)]
mod tests;
