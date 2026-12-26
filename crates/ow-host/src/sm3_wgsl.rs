//! Clean-room runtime D3D9 Shader Model 3.0 (`vs_3_0` / `ps_3_0`) -> WGSL shader compiler,
//! UE3 `FShaderCache` / `FMaterialShaderMap` / `FShaderParameterMap` extractor, and versioned
//! binary disk cache (`OWSM3W01`).
//!
//! AI-assisted (Antigravity / Gemini 4 Neon). Written clean-room from Microsoft's public
//! Direct3D 9 Shader Model 3.0 bytecode specification (`d3d9types.h` token encodings and D3DX
//! `CTAB` constant table header) and structural inspection of installed UE3 version 832/46
//! cooked shader caches. Contains zero Gearbox shader bytes, zero shader disassemblies, zero
//! third-party code, and zero new Cargo dependencies (`AGENTS.md` Rules 1, 2, 3, 6, 9, 11).
//!
//! Status:
//! - D3D9 SM3 bytecode decoding, WGSL translation, and `wgpu`/Naga validation are verified on
//!   synthetic fixtures in unit tests and on the player's local Borderlands 2 shader caches in
//!   the `#[ignore]` corpus test (`crates/ow-host/tests/sm3_wgsl_real_install.rs`).
//! - UE3 832/46 `RefShaderCache-PC-D3D-SM3.upk`, `GlobalShaderCache-PC-D3D-SM3.bin`, and
//!   `Engine.Material` `BaseMaterialId` binary layouts are structural observations of installed
//!   packages and remain `UNVERIFIED` against the running game (`AGENTS.md` Rule 7).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use ow_core::fmt::fmt_g;
use ow_package::package::Package;
use ow_package::props::{ArrayScope, ArrayTyper, ElementType, read_tagged};

/// SM3 vertex shader version token (`vs_3_0`).
pub const SM3_VS_VERSION: u32 = 0xFFFE_0300;
/// SM3 pixel shader version token (`ps_3_0`).
pub const SM3_PS_VERSION: u32 = 0xFFFF_0300;
/// D3D9 shader stream end token.
pub const SM3_END_TOKEN: u32 = 0x0000_FFFF;

/// Binary disk cache magic header (`OWSM3W01`).
pub const SM3_DISK_CACHE_MAGIC: &[u8; 8] = b"OWSM3W01";
/// Subdirectory under the host cache root holding translated SM3->WGSL shader blobs.
pub const SM3_DISK_CACHE_SUBDIR: &str = "sm3_wgsl_v1";

/// Hard upper bound on float4 constant array size in generated WGSL (`2048 * 16 = 32 KiB`,
/// well inside `wgpu::Limits::default().max_uniform_buffer_binding_size` of 64 KiB).
pub const MAX_CONST_ARRAY_LEN: u32 = 2048;
/// Hard safety cap on a single cached WGSL artifact read from disk (4 MiB).
const MAX_DISK_CACHE_BLOB_BYTES: usize = 4 * 1024 * 1024;
/// Hard safety cap on SM3 bytecode length (1 MiB).
const MAX_SM3_BYTECODE_BYTES: usize = 1024 * 1024;
/// Hard safety cap on parsed `GlobalShaderCache` / `ShaderCache` entry counts.
const MAX_SHADER_CACHE_ENTRIES: usize = 500_000;
/// Hard safety cap on SM3 control-flow block nesting depth (`if`/`rep`/`loop`).
const MAX_CONTROL_FLOW_DEPTH: usize = 64;
/// Hard upper bounds on SM3 register indices emitted to WGSL (`UNVERIFIED` defensive caps).
const MAX_SM3_TEMP_REG: u16 = 64;
const MAX_SM3_IO_REG: u16 = 32;
const MAX_SM3_COLOR_OUT_REG: u16 = 8;
const MAX_SM3_SAMPLER_REG: u16 = 32;

const FNV1A_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV1A_PRIME: u64 = 0x0100_0000_01b3;

static DISK_CACHE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

// ============================================================================
// Errors
// ============================================================================

/// Error returned by the D3D9 SM3 bytecode decoder, WGSL emitter, or UE3 shader cache extractor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sm3Error {
    /// Bytecode length is empty, exceeds limits, or is not a multiple of 4 bytes.
    InvalidBytecodeLength(usize),
    /// Version token is not a supported D3D9 vertex or pixel shader (`vs_2_x`/`vs_3_0`/`ps_2_x`/`ps_3_0`).
    UnsupportedVersion(u32),
    /// Bytecode stream ended unexpectedly before the `0x0000FFFF` end token or mid-instruction.
    Truncated { token_index: usize, need: usize },
    /// Comment token payload overflows the remaining token stream.
    CommentOverflow { token_index: usize, length: usize },
    /// D3D9 opcode is not supported by the translator.
    UnsupportedOpcode { token_index: usize, opcode: u16 },
    /// Operand count for an instruction does not match the SM3 specification.
    InvalidOperandCount {
        token_index: usize,
        opcode: u16,
        got: usize,
        min_expected: usize,
    },
    /// Unknown or unsupported D3D9 register bank in a parameter token.
    UnsupportedRegisterType { token_index: usize, reg_type: u8 },
    /// Unbalanced `if`/`else`/`endif`/`rep`/`endrep`/`loop`/`endloop` nesting.
    UnbalancedControlFlow(String),
    /// Constant or register index exceeds safe WGSL limits.
    RegisterOutOfBounds { reg_kind: &'static str, index: u16 },
    /// UE3 shader cache file or export failed structural validation.
    CacheFormat(String),
}

impl fmt::Display for Sm3Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Sm3Error::InvalidBytecodeLength(n) => {
                write!(f, "invalid D3D9 SM3 bytecode length: {n} bytes")
            }
            Sm3Error::UnsupportedVersion(v) => {
                write!(f, "unsupported D3D9 shader version token: 0x{v:08x}")
            }
            Sm3Error::Truncated { token_index, need } => {
                write!(f, "truncated SM3 stream at token {token_index} (need {need})")
            }
            Sm3Error::CommentOverflow {
                token_index,
                length,
            } => {
                write!(
                    f,
                    "SM3 comment at token {token_index} overflows stream (length {length})"
                )
            }
            Sm3Error::UnsupportedOpcode {
                token_index,
                opcode,
            } => {
                write!(f, "unsupported SM3 opcode {opcode} at token {token_index}")
            }
            Sm3Error::InvalidOperandCount {
                token_index,
                opcode,
                got,
                min_expected,
            } => {
                write!(
                    f,
                    "invalid operand count for SM3 opcode {opcode} at token {token_index}: got {got}, expected >= {min_expected}"
                )
            }
            Sm3Error::UnsupportedRegisterType {
                token_index,
                reg_type,
            } => {
                write!(
                    f,
                    "unsupported SM3 register type {reg_type} at token {token_index}"
                )
            }
            Sm3Error::UnbalancedControlFlow(msg) => {
                write!(f, "unbalanced SM3 control flow: {msg}")
            }
            Sm3Error::RegisterOutOfBounds { reg_kind, index } => {
                write!(f, "SM3 register {reg_kind}{index} exceeds safe bounds")
            }
            Sm3Error::CacheFormat(msg) => write!(f, "UE3 shader cache format error: {msg}"),
        }
    }
}

impl std::error::Error for Sm3Error {}

// ============================================================================
// D3D9 SM3 IR Types
// ============================================================================

/// Shader pipeline stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3Stage {
    Vertex,
    Fragment,
}

/// D3D9 `D3DDECLUSAGE` semantic kinds plus SM3 PS `vPos` / `vFace` / `oDepth`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3Semantic {
    Position,
    BlendWeight,
    BlendIndices,
    Normal,
    PSize,
    TexCoord,
    Tangent,
    Binormal,
    TessFactor,
    PositionT,
    Color,
    Fog,
    Depth,
    Sample,
    VPos,
    VFace,
    Unknown(u8),
}

impl Sm3Semantic {
    fn from_d3d_usage(code: u8) -> Self {
        match code {
            0 => Sm3Semantic::Position,
            1 => Sm3Semantic::BlendWeight,
            2 => Sm3Semantic::BlendIndices,
            3 => Sm3Semantic::Normal,
            4 => Sm3Semantic::PSize,
            5 => Sm3Semantic::TexCoord,
            6 => Sm3Semantic::Tangent,
            7 => Sm3Semantic::Binormal,
            8 => Sm3Semantic::TessFactor,
            9 => Sm3Semantic::PositionT,
            10 => Sm3Semantic::Color,
            11 => Sm3Semantic::Fog,
            12 => Sm3Semantic::Depth,
            13 => Sm3Semantic::Sample,
            other => Sm3Semantic::Unknown(other),
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Sm3Semantic::Position => 0,
            Sm3Semantic::BlendWeight => 1,
            Sm3Semantic::BlendIndices => 2,
            Sm3Semantic::Normal => 3,
            Sm3Semantic::PSize => 4,
            Sm3Semantic::TexCoord => 5,
            Sm3Semantic::Tangent => 6,
            Sm3Semantic::Binormal => 7,
            Sm3Semantic::TessFactor => 8,
            Sm3Semantic::PositionT => 9,
            Sm3Semantic::Color => 10,
            Sm3Semantic::Fog => 11,
            Sm3Semantic::Depth => 12,
            Sm3Semantic::Sample => 13,
            Sm3Semantic::VPos => 240,
            Sm3Semantic::VFace => 241,
            Sm3Semantic::Unknown(c) => c,
        }
    }

    fn from_u8(v: u8) -> Self {
        match v {
            240 => Sm3Semantic::VPos,
            241 => Sm3Semantic::VFace,
            other => Self::from_d3d_usage(other),
        }
    }
}

/// D3D9 sampler dimensionality (`D3DSAMPLER_TEXTURE_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3SamplerDim {
    Tex2D,
    TexCube,
    Tex3D,
}

impl Sm3SamplerDim {
    fn from_d3d_sampler_type(code: u8) -> Self {
        match code {
            3 => Sm3SamplerDim::TexCube,
            4 => Sm3SamplerDim::Tex3D,
            _ => Sm3SamplerDim::Tex2D,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Sm3SamplerDim::Tex2D => 2,
            Sm3SamplerDim::TexCube => 3,
            Sm3SamplerDim::Tex3D => 4,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        match v {
            2 => Some(Sm3SamplerDim::Tex2D),
            3 => Some(Sm3SamplerDim::TexCube),
            4 => Some(Sm3SamplerDim::Tex3D),
            _ => None,
        }
    }

    fn wgsl_texture_type(self) -> &'static str {
        match self {
            Sm3SamplerDim::Tex2D => "texture_2d<f32>",
            Sm3SamplerDim::TexCube => "texture_cube<f32>",
            Sm3SamplerDim::Tex3D => "texture_3d<f32>",
        }
    }
}

/// Declared or inferred input semantic of a compiled SM3 shader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3InputSemantic {
    pub semantic: Sm3Semantic,
    pub usage_index: u8,
    pub reg: u16,
    pub write_mask: u8,
    /// Assigned WGSL `@location(N)`, or `None` for builtins (`vPos` / `vFace`).
    pub wgsl_location: Option<u32>,
}

/// Declared or inferred output semantic of a compiled SM3 shader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3OutputSemantic {
    pub semantic: Sm3Semantic,
    pub usage_index: u8,
    pub reg: u16,
    pub is_builtin_position: bool,
    pub is_builtin_depth: bool,
    /// Assigned WGSL `@location(N)`, or `None` for builtins (`@builtin(position)` / `@builtin(frag_depth)`).
    pub wgsl_location: Option<u32>,
}

/// Declared or inferred sampler slot (`s0..s15`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3SamplerDecl {
    pub slot: u16,
    pub dim: Sm3SamplerDim,
    pub texture_binding: u32,
    pub sampler_binding: u32,
}

/// D3D9 `CTAB` (`FShaderParameterMap`) register set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3ParamRegSet {
    Bool,
    Int4,
    Float4,
    Sampler,
}

impl Sm3ParamRegSet {
    fn from_u16(v: u16) -> Option<Self> {
        match v {
            0 => Some(Sm3ParamRegSet::Bool),
            1 => Some(Sm3ParamRegSet::Int4),
            2 => Some(Sm3ParamRegSet::Float4),
            3 => Some(Sm3ParamRegSet::Sampler),
            _ => None,
        }
    }

    fn to_u8(self) -> u8 {
        match self {
            Sm3ParamRegSet::Bool => 0,
            Sm3ParamRegSet::Int4 => 1,
            Sm3ParamRegSet::Float4 => 2,
            Sm3ParamRegSet::Sampler => 3,
        }
    }

    fn from_u8(v: u8) -> Option<Self> {
        Self::from_u16(u16::from(v))
    }
}

/// Single entry from a shader's D3D9 `CTAB` / UE3 `FShaderParameterMap`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3ParamBinding {
    pub name: String,
    pub reg_set: Sm3ParamRegSet,
    pub base_index: u16,
    pub num_registers: u16,
}

/// Register bank inside a D3D9 SM3 parameter token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Sm3RegType {
    Temp,
    Input,
    Const,
    AddrOrTex,
    RastOut,
    AttrOut,
    Output,
    ConstInt,
    ColorOut,
    DepthOut,
    Sampler,
    ConstBool,
    Loop,
    Misc,
    Label,
    Predicate,
}

/// Source operand modifier (`D3DSHADER_PARAM_SRCMOD_TYPE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sm3SrcMod {
    None,
    Neg,
    Bias,
    BiasNeg,
    Sign,
    SignNeg,
    Comp,
    X2,
    X2Neg,
    Dz,
    Dw,
    Abs,
    AbsNeg,
    Not,
}

impl Sm3SrcMod {
    fn from_bits(bits: u8) -> Self {
        match bits {
            0 => Sm3SrcMod::None,
            1 => Sm3SrcMod::Neg,
            2 => Sm3SrcMod::Bias,
            3 => Sm3SrcMod::BiasNeg,
            4 => Sm3SrcMod::Sign,
            5 => Sm3SrcMod::SignNeg,
            6 => Sm3SrcMod::Comp,
            7 => Sm3SrcMod::X2,
            8 => Sm3SrcMod::X2Neg,
            9 => Sm3SrcMod::Dz,
            10 => Sm3SrcMod::Dw,
            11 => Sm3SrcMod::Abs,
            12 => Sm3SrcMod::AbsNeg,
            13 => Sm3SrcMod::Not,
            _ => Sm3SrcMod::None,
        }
    }
}

/// Comparison operator encoded in the control bits of `ifc`, `breakc`, and `setp`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sm3CmpOp {
    Gt,
    Eq,
    Ge,
    Lt,
    Ne,
    Le,
}

impl Sm3CmpOp {
    fn from_control(ctrl: u8) -> Self {
        match ctrl & 0x7 {
            1 => Sm3CmpOp::Gt,
            2 => Sm3CmpOp::Eq,
            3 => Sm3CmpOp::Ge,
            4 => Sm3CmpOp::Lt,
            5 => Sm3CmpOp::Ne,
            6 => Sm3CmpOp::Le,
            _ => Sm3CmpOp::Eq,
        }
    }

    fn wgsl_op(self) -> &'static str {
        match self {
            Sm3CmpOp::Gt => ">",
            Sm3CmpOp::Eq => "==",
            Sm3CmpOp::Ge => ">=",
            Sm3CmpOp::Lt => "<",
            Sm3CmpOp::Ne => "!=",
            Sm3CmpOp::Le => "<=",
        }
    }
}

/// Relative address register reference (e.g. `a0.x` or `aL`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sm3RelAddr {
    pub reg_type: Sm3RegType,
    pub reg_num: u16,
    pub component: u8,
}

/// Destination operand of a decoded SM3 instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sm3Dst {
    pub reg_type: Sm3RegType,
    pub reg_num: u16,
    pub write_mask: u8,
    pub saturate: bool,
    pub rel: Option<Sm3RelAddr>,
}

/// Source operand of a decoded SM3 instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sm3Src {
    pub reg_type: Sm3RegType,
    pub reg_num: u16,
    pub swizzle: [u8; 4],
    pub modifier: Sm3SrcMod,
    pub rel: Option<Sm3RelAddr>,
}

/// `texld` instruction variant (`D3DSI_TEXLD_PROJECT`, `D3DSI_TEXLD_BIAS`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sm3TexldMode {
    Normal,
    Project,
    Bias,
}

/// Decoded D3D9 SM3 instruction.
#[derive(Debug, Clone, PartialEq)]
pub enum Sm3Inst {
    Nop,
    Mov(Sm3Dst, Sm3Src),
    Add(Sm3Dst, Sm3Src, Sm3Src),
    Sub(Sm3Dst, Sm3Src, Sm3Src),
    Mad(Sm3Dst, Sm3Src, Sm3Src, Sm3Src),
    Mul(Sm3Dst, Sm3Src, Sm3Src),
    Rcp(Sm3Dst, Sm3Src),
    Rsq(Sm3Dst, Sm3Src),
    Dp3(Sm3Dst, Sm3Src, Sm3Src),
    Dp4(Sm3Dst, Sm3Src, Sm3Src),
    Dp2Add(Sm3Dst, Sm3Src, Sm3Src, Sm3Src),
    Min(Sm3Dst, Sm3Src, Sm3Src),
    Max(Sm3Dst, Sm3Src, Sm3Src),
    Slt(Sm3Dst, Sm3Src, Sm3Src),
    Sge(Sm3Dst, Sm3Src, Sm3Src),
    Exp(Sm3Dst, Sm3Src),
    Log(Sm3Dst, Sm3Src),
    Lit(Sm3Dst, Sm3Src),
    Dst(Sm3Dst, Sm3Src, Sm3Src),
    Lrp(Sm3Dst, Sm3Src, Sm3Src, Sm3Src),
    Frc(Sm3Dst, Sm3Src),
    M4x4(Sm3Dst, Sm3Src, Sm3Src),
    M4x3(Sm3Dst, Sm3Src, Sm3Src),
    M3x4(Sm3Dst, Sm3Src, Sm3Src),
    M3x3(Sm3Dst, Sm3Src, Sm3Src),
    M3x2(Sm3Dst, Sm3Src, Sm3Src),
    Pow(Sm3Dst, Sm3Src, Sm3Src),
    Crs(Sm3Dst, Sm3Src, Sm3Src),
    Sgn(Sm3Dst, Sm3Src),
    Abs(Sm3Dst, Sm3Src),
    Nrm(Sm3Dst, Sm3Src),
    SinCos(Sm3Dst, Sm3Src),
    Cmp(Sm3Dst, Sm3Src, Sm3Src, Sm3Src),
    Cnd(Sm3Dst, Sm3Src, Sm3Src, Sm3Src),
    Mova(Sm3Dst, Sm3Src),
    Setp(Sm3CmpOp, Sm3Dst, Sm3Src, Sm3Src),
    Dsx(Sm3Dst, Sm3Src),
    Dsy(Sm3Dst, Sm3Src),
    Texld {
        mode: Sm3TexldMode,
        dst: Sm3Dst,
        coord: Sm3Src,
        sampler: Sm3Src,
    },
    Texldl {
        dst: Sm3Dst,
        coord: Sm3Src,
        sampler: Sm3Src,
    },
    Texldd {
        dst: Sm3Dst,
        coord: Sm3Src,
        sampler: Sm3Src,
        ddx: Sm3Src,
        ddy: Sm3Src,
    },
    Texkill(Sm3Dst),
    If(Sm3Src),
    Ifc(Sm3CmpOp, Sm3Src, Sm3Src),
    Else,
    Endif,
    Rep(Sm3Src),
    Endrep,
    Loop(Sm3Src, Sm3Src),
    Endloop,
    Break,
    Breakc(Sm3CmpOp, Sm3Src, Sm3Src),
    Breakp(Sm3Src),
}

/// Decoded `dcl` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sm3Decl {
    Input {
        semantic: Sm3Semantic,
        usage_index: u8,
        reg_type: Sm3RegType,
        reg_num: u16,
        write_mask: u8,
    },
    Output {
        semantic: Sm3Semantic,
        usage_index: u8,
        reg_num: u16,
        write_mask: u8,
    },
    Sampler {
        slot: u16,
        dim: Sm3SamplerDim,
    },
}

/// Decoded D3D9 SM3 shader IR prior to WGSL emission.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedSm3Shader {
    pub stage: Sm3Stage,
    pub major_version: u8,
    pub minor_version: u8,
    pub declarations: Vec<Sm3Decl>,
    pub inline_defs: Vec<(u16, [f32; 4])>,
    pub inline_defis: Vec<(u16, [i32; 4])>,
    pub inline_defbs: Vec<(u16, bool)>,
    pub param_map: Vec<Sm3ParamBinding>,
    pub instructions: Vec<Sm3Inst>,
}

/// Fully translated WGSL module and complete reflection metadata for an SM3 shader.
#[derive(Debug, Clone, PartialEq)]
pub struct CompiledSm3Shader {
    pub stage: Sm3Stage,
    pub wgsl: String,
    pub inputs: Vec<Sm3InputSemantic>,
    pub outputs: Vec<Sm3OutputSemantic>,
    pub const_slots_used: Vec<u16>,
    pub inline_defs: Vec<(u16, [f32; 4])>,
    pub samplers_used: Vec<Sm3SamplerDecl>,
    pub bool_regs_used: Vec<u16>,
    pub int_regs_used: Vec<u16>,
    pub param_map: Vec<Sm3ParamBinding>,
    pub const_buffer_len: u32,
    pub uses_relative_const: bool,
    pub instruction_count: u32,
}

// ============================================================================
// Part 1: D3D9 SM3 Bytecode Decoder
// ============================================================================

fn decode_reg_type_and_num(token: u32, token_index: usize) -> Result<(Sm3RegType, u16), Sm3Error> {
    let raw_type = (((token >> 28) & 0x7) | ((token >> 8) & 0x18)) as u8;
    let raw_num = (token & 0x07FF) as u16;
    match raw_type {
        0 => Ok((Sm3RegType::Temp, raw_num)),
        1 => Ok((Sm3RegType::Input, raw_num)),
        2 => Ok((Sm3RegType::Const, raw_num)),
        3 => Ok((Sm3RegType::AddrOrTex, raw_num)),
        4 => Ok((Sm3RegType::RastOut, raw_num)),
        5 => Ok((Sm3RegType::AttrOut, raw_num)),
        6 => Ok((Sm3RegType::Output, raw_num)),
        7 => Ok((Sm3RegType::ConstInt, raw_num)),
        8 => Ok((Sm3RegType::ColorOut, raw_num)),
        9 => Ok((Sm3RegType::DepthOut, raw_num)),
        10 => Ok((Sm3RegType::Sampler, raw_num)),
        11 => Ok((Sm3RegType::Const, raw_num.saturating_add(2048))),
        12 => Ok((Sm3RegType::Const, raw_num.saturating_add(4096))),
        13 => Ok((Sm3RegType::Const, raw_num.saturating_add(6144))),
        14 => Ok((Sm3RegType::ConstBool, raw_num)),
        15 => Ok((Sm3RegType::Loop, raw_num)),
        17 => Ok((Sm3RegType::Misc, raw_num)),
        18 => Ok((Sm3RegType::Label, raw_num)),
        19 => Ok((Sm3RegType::Predicate, raw_num)),
        other => Err(Sm3Error::UnsupportedRegisterType {
            token_index,
            reg_type: other,
        }),
    }
}

fn parse_rel_addr(token: u32, token_index: usize) -> Result<Sm3RelAddr, Sm3Error> {
    let (reg_type, reg_num) = decode_reg_type_and_num(token, token_index)?;
    let component = ((token >> 16) & 0x3) as u8;
    Ok(Sm3RelAddr {
        reg_type,
        reg_num,
        component,
    })
}

fn parse_dst_param(
    args: &[u32],
    cursor: &mut usize,
    token_index: usize,
) -> Result<Sm3Dst, Sm3Error> {
    let tok = *args.get(*cursor).ok_or(Sm3Error::Truncated {
        token_index,
        need: 1,
    })?;
    *cursor += 1;
    let (reg_type, reg_num) = decode_reg_type_and_num(tok, token_index)?;
    let write_mask = ((tok >> 16) & 0xF) as u8;
    let saturate = ((tok >> 20) & 0x1) != 0;
    let rel = if ((tok >> 13) & 1) != 0 {
        let rel_tok = *args.get(*cursor).ok_or(Sm3Error::Truncated {
            token_index,
            need: 1,
        })?;
        *cursor += 1;
        Some(parse_rel_addr(rel_tok, token_index)?)
    } else {
        None
    };
    Ok(Sm3Dst {
        reg_type,
        reg_num,
        write_mask,
        saturate,
        rel,
    })
}

fn parse_src_param(
    args: &[u32],
    cursor: &mut usize,
    token_index: usize,
) -> Result<Sm3Src, Sm3Error> {
    let tok = *args.get(*cursor).ok_or(Sm3Error::Truncated {
        token_index,
        need: 1,
    })?;
    *cursor += 1;
    let (reg_type, reg_num) = decode_reg_type_and_num(tok, token_index)?;
    let swz = ((tok >> 16) & 0xFF) as u8;
    let swizzle = [swz & 3, (swz >> 2) & 3, (swz >> 4) & 3, (swz >> 6) & 3];
    let modifier = Sm3SrcMod::from_bits(((tok >> 24) & 0xF) as u8);
    let rel = if ((tok >> 13) & 1) != 0 {
        let rel_tok = *args.get(*cursor).ok_or(Sm3Error::Truncated {
            token_index,
            need: 1,
        })?;
        *cursor += 1;
        Some(parse_rel_addr(rel_tok, token_index)?)
    } else {
        None
    };
    Ok(Sm3Src {
        reg_type,
        reg_num,
        swizzle,
        modifier,
        rel,
    })
}

/// Parses a D3DX `CTAB` (`D3DXSHADER_CONSTANTTABLE`) comment payload (bytes immediately following
/// the 4-byte `b"CTAB"` FourCC). Returns an empty vector on non-matching/truncated payloads rather
/// than failing decoding of an otherwise valid shader.
pub fn parse_ctab_comment(blob: &[u8]) -> Vec<Sm3ParamBinding> {
    if blob.len() < 28 {
        return Vec::new();
    }
    let read_u32 = |off: usize| -> Option<u32> {
        let end = off.checked_add(4)?;
        let slice = blob.get(off..end)?;
        Some(u32::from_le_bytes(slice.try_into().ok()?))
    };
    let read_u16 = |off: usize| -> Option<u16> {
        let end = off.checked_add(2)?;
        let slice = blob.get(off..end)?;
        Some(u16::from_le_bytes(slice.try_into().ok()?))
    };
    let Some(header_size) = read_u32(0) else {
        return Vec::new();
    };
    if header_size != 28 {
        return Vec::new();
    }
    let Some(count) = read_u32(12) else {
        return Vec::new();
    };
    let Some(info_offset) = read_u32(16) else {
        return Vec::new();
    };
    let count = count as usize;
    if count > 65_536 {
        return Vec::new();
    }
    let info_offset = info_offset as usize;
    let Some(table_bytes) = count.checked_mul(20) else {
        return Vec::new();
    };
    let Some(table_end) = info_offset.checked_add(table_bytes) else {
        return Vec::new();
    };
    if table_end > blob.len() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count.min(blob.len() / 20));
    for i in 0..count {
        let entry = info_offset + i * 20;
        let Some(name_off) = read_u32(entry) else {
            break;
        };
        let Some(reg_set_raw) = read_u16(entry + 4) else {
            break;
        };
        let Some(base_index) = read_u16(entry + 6) else {
            break;
        };
        let Some(num_registers) = read_u16(entry + 8) else {
            break;
        };
        let Some(reg_set) = Sm3ParamRegSet::from_u16(reg_set_raw) else {
            continue;
        };
        let name_start = name_off as usize;
        if name_start >= blob.len() {
            continue;
        }
        let rest = &blob[name_start..];
        let Some(nul) = rest.iter().position(|&b| b == 0) else {
            continue;
        };
        let name = String::from_utf8_lossy(&rest[..nul]).into_owned();
        out.push(Sm3ParamBinding {
            name,
            reg_set,
            base_index,
            num_registers,
        });
    }
    out
}

/// Extracts only the D3D9 `CTAB` (`FShaderParameterMap`) bindings from raw SM3 bytecode without
/// running full instruction decoding or WGSL emission.
pub fn extract_ctab_bindings(bytecode: &[u8]) -> Result<Vec<Sm3ParamBinding>, Sm3Error> {
    if bytecode.len() < 8 || bytecode.len() > MAX_SM3_BYTECODE_BYTES || bytecode.len() % 4 != 0 {
        return Err(Sm3Error::InvalidBytecodeLength(bytecode.len()));
    }
    let word_count = bytecode.len() / 4;
    let read_word = |idx: usize| -> u32 {
        let off = idx * 4;
        u32::from_le_bytes([
            bytecode[off],
            bytecode[off + 1],
            bytecode[off + 2],
            bytecode[off + 3],
        ])
    };
    let ver = read_word(0);
    let hi = ver >> 16;
    if hi != 0xFFFE && hi != 0xFFFF {
        return Err(Sm3Error::UnsupportedVersion(ver));
    }
    let mut pos = 1usize;
    let mut bindings = Vec::new();
    while pos < word_count {
        let tok = read_word(pos);
        let op = (tok & 0xFFFF) as u16;
        if op == 0xFFFF {
            return Ok(bindings);
        }
        if op == 0xFFFE {
            let len = ((tok >> 16) & 0x7FFF) as usize;
            let payload_end = pos.checked_add(1).and_then(|p| p.checked_add(len)).ok_or(
                Sm3Error::CommentOverflow {
                    token_index: pos,
                    length: len,
                },
            )?;
            if payload_end > word_count {
                return Err(Sm3Error::CommentOverflow {
                    token_index: pos,
                    length: len,
                });
            }
            let byte_start = (pos + 1) * 4;
            let byte_end = payload_end * 4;
            let comment = &bytecode[byte_start..byte_end];
            if comment.len() >= 4 && &comment[0..4] == b"CTAB" {
                bindings = parse_ctab_comment(&comment[4..]);
            }
            pos = payload_end;
            continue;
        }
        let arg_len = ((tok >> 24) & 0xF) as usize;
        let next = pos.checked_add(1).and_then(|p| p.checked_add(arg_len)).ok_or(
            Sm3Error::Truncated {
                token_index: pos,
                need: arg_len,
            },
        )?;
        if next > word_count {
            return Err(Sm3Error::Truncated {
                token_index: pos,
                need: arg_len,
            });
        }
        pos = next;
    }
    Err(Sm3Error::Truncated {
        token_index: pos,
        need: 1,
    })
}

/// Decodes a D3D9 Shader Model 3.0 (`vs_3_0` / `ps_3_0`, plus `2_x` fallback) token stream into
/// [`DecodedSm3Shader`]. Every token boundary and operand count is strictly checked.
pub fn decode_sm3(bytecode: &[u8]) -> Result<DecodedSm3Shader, Sm3Error> {
    if bytecode.len() < 8 || bytecode.len() > MAX_SM3_BYTECODE_BYTES || bytecode.len() % 4 != 0 {
        return Err(Sm3Error::InvalidBytecodeLength(bytecode.len()));
    }
    let word_count = bytecode.len() / 4;
    let mut tokens = Vec::with_capacity(word_count);
    for chunk in bytecode.chunks_exact(4) {
        tokens.push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
    }

    let version = tokens[0];
    let stage = match version >> 16 {
        0xFFFE => Sm3Stage::Vertex,
        0xFFFF => Sm3Stage::Fragment,
        _ => return Err(Sm3Error::UnsupportedVersion(version)),
    };
    let major_version = ((version >> 8) & 0xFF) as u8;
    let minor_version = (version & 0xFF) as u8;
    if major_version < 2 || major_version > 3 {
        return Err(Sm3Error::UnsupportedVersion(version));
    }

    let mut declarations = Vec::new();
    let mut inline_defs = Vec::new();
    let mut inline_defis = Vec::new();
    let mut inline_defbs = Vec::new();
    let mut param_map = Vec::new();
    let mut instructions = Vec::new();

    let mut pos = 1usize;
    let mut saw_end = false;

    while pos < tokens.len() {
        let tok = tokens[pos];
        let opcode = (tok & 0xFFFF) as u16;
        if opcode == 0xFFFF {
            saw_end = true;
            break;
        }
        if opcode == 0xFFFE {
            let len = ((tok >> 16) & 0x7FFF) as usize;
            let payload_end = pos.checked_add(1).and_then(|p| p.checked_add(len)).ok_or(
                Sm3Error::CommentOverflow {
                    token_index: pos,
                    length: len,
                },
            )?;
            if payload_end > tokens.len() {
                return Err(Sm3Error::CommentOverflow {
                    token_index: pos,
                    length: len,
                });
            }
            let comment = &bytecode[(pos + 1) * 4..payload_end * 4];
            if comment.len() >= 4 && &comment[0..4] == b"CTAB" {
                param_map = parse_ctab_comment(&comment[4..]);
            }
            pos = payload_end;
            continue;
        }

        let control = ((tok >> 16) & 0xFF) as u8;
        let arg_len = ((tok >> 24) & 0xF) as usize;
        let args_start = pos + 1;
        let args_end = args_start.checked_add(arg_len).ok_or(Sm3Error::Truncated {
            token_index: pos,
            need: arg_len,
        })?;
        if args_end > tokens.len() {
            return Err(Sm3Error::Truncated {
                token_index: pos,
                need: arg_len,
            });
        }
        let args = &tokens[args_start..args_end];
        let mut cursor = 0usize;

        match opcode {
            // nop
            0 => instructions.push(Sm3Inst::Nop),
            // dcl
            31 => {
                if args.len() < 2 {
                    return Err(Sm3Error::InvalidOperandCount {
                        token_index: pos,
                        opcode,
                        got: args.len(),
                        min_expected: 2,
                    });
                }
                let usage_tok = args[0];
                let mut dcur = 1usize;
                let dst = parse_dst_param(args, &mut dcur, pos)?;
                match dst.reg_type {
                    Sm3RegType::Sampler => {
                        let dim = Sm3SamplerDim::from_d3d_sampler_type(((usage_tok >> 27) & 0xF) as u8);
                        declarations.push(Sm3Decl::Sampler {
                            slot: dst.reg_num,
                            dim,
                        });
                    }
                    Sm3RegType::Output => {
                        let semantic = Sm3Semantic::from_d3d_usage((usage_tok & 0x1F) as u8);
                        let usage_index = ((usage_tok >> 16) & 0xF) as u8;
                        declarations.push(Sm3Decl::Output {
                            semantic,
                            usage_index,
                            reg_num: dst.reg_num,
                            write_mask: dst.write_mask,
                        });
                    }
                    Sm3RegType::Misc => {
                        let semantic = if dst.reg_num == 0 {
                            Sm3Semantic::VPos
                        } else {
                            Sm3Semantic::VFace
                        };
                        declarations.push(Sm3Decl::Input {
                            semantic,
                            usage_index: 0,
                            reg_type: Sm3RegType::Misc,
                            reg_num: dst.reg_num,
                            write_mask: dst.write_mask,
                        });
                    }
                    _ => {
                        let semantic = Sm3Semantic::from_d3d_usage((usage_tok & 0x1F) as u8);
                        let usage_index = ((usage_tok >> 16) & 0xF) as u8;
                        declarations.push(Sm3Decl::Input {
                            semantic,
                            usage_index,
                            reg_type: dst.reg_type,
                            reg_num: dst.reg_num,
                            write_mask: dst.write_mask,
                        });
                    }
                }
            }
            // def cN, f0, f1, f2, f3
            81 => {
                if args.len() < 5 {
                    return Err(Sm3Error::InvalidOperandCount {
                        token_index: pos,
                        opcode,
                        got: args.len(),
                        min_expected: 5,
                    });
                }
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                if dst.reg_type != Sm3RegType::Const || u32::from(dst.reg_num) >= MAX_CONST_ARRAY_LEN
                {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "c",
                        index: dst.reg_num,
                    });
                }
                if cursor + 4 > args.len() {
                    return Err(Sm3Error::Truncated {
                        token_index: pos,
                        need: 4,
                    });
                }
                let vals = [
                    f32::from_bits(args[cursor]),
                    f32::from_bits(args[cursor + 1]),
                    f32::from_bits(args[cursor + 2]),
                    f32::from_bits(args[cursor + 3]),
                ];
                inline_defs.push((dst.reg_num, vals));
            }
            // defi iN, i0, i1, i2, i3
            48 => {
                if args.len() < 5 {
                    return Err(Sm3Error::InvalidOperandCount {
                        token_index: pos,
                        opcode,
                        got: args.len(),
                        min_expected: 5,
                    });
                }
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                if dst.reg_type != Sm3RegType::ConstInt || dst.reg_num >= 16 {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "i",
                        index: dst.reg_num,
                    });
                }
                if cursor + 4 > args.len() {
                    return Err(Sm3Error::Truncated {
                        token_index: pos,
                        need: 4,
                    });
                }
                let vals = [
                    i32::from_ne_bytes(args[cursor].to_ne_bytes()),
                    i32::from_ne_bytes(args[cursor + 1].to_ne_bytes()),
                    i32::from_ne_bytes(args[cursor + 2].to_ne_bytes()),
                    i32::from_ne_bytes(args[cursor + 3].to_ne_bytes()),
                ];
                inline_defis.push((dst.reg_num, vals));
            }
            // defb bN, bool
            47 => {
                if args.len() < 2 {
                    return Err(Sm3Error::InvalidOperandCount {
                        token_index: pos,
                        opcode,
                        got: args.len(),
                        min_expected: 2,
                    });
                }
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                if dst.reg_type != Sm3RegType::ConstBool || dst.reg_num >= 16 {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "b",
                        index: dst.reg_num,
                    });
                }
                let val = *args.get(cursor).ok_or(Sm3Error::Truncated {
                    token_index: pos,
                    need: 1,
                })? != 0;
                inline_defbs.push((dst.reg_num, val));
            }
            // 1-src ALU instructions
            1 | 6 | 7 | 14 | 15 | 16 | 19 | 34 | 35 | 36 | 37 | 46 | 78 | 79 | 91 | 92 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let inst = match opcode {
                    1 => Sm3Inst::Mov(dst, s0),
                    6 => Sm3Inst::Rcp(dst, s0),
                    7 => Sm3Inst::Rsq(dst, s0),
                    14 | 78 => Sm3Inst::Exp(dst, s0),
                    15 | 79 => Sm3Inst::Log(dst, s0),
                    16 => Sm3Inst::Lit(dst, s0),
                    19 => Sm3Inst::Frc(dst, s0),
                    34 => Sm3Inst::Sgn(dst, s0),
                    35 => Sm3Inst::Abs(dst, s0),
                    36 => Sm3Inst::Nrm(dst, s0),
                    37 => Sm3Inst::SinCos(dst, s0),
                    46 => Sm3Inst::Mova(dst, s0),
                    91 => Sm3Inst::Dsx(dst, s0),
                    92 => Sm3Inst::Dsy(dst, s0),
                    _ => {
                        return Err(Sm3Error::UnsupportedOpcode {
                            token_index: pos,
                            opcode,
                        });
                    }
                };
                instructions.push(inst);
            }
            // 2-src ALU / matrix / setp instructions
            2 | 3 | 5 | 8 | 9 | 10 | 11 | 12 | 13 | 17 | 20 | 21 | 22 | 23 | 24 | 32 | 33 | 94 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let s1 = parse_src_param(args, &mut cursor, pos)?;
                let inst = match opcode {
                    2 => Sm3Inst::Add(dst, s0, s1),
                    3 => Sm3Inst::Sub(dst, s0, s1),
                    5 => Sm3Inst::Mul(dst, s0, s1),
                    8 => Sm3Inst::Dp3(dst, s0, s1),
                    9 => Sm3Inst::Dp4(dst, s0, s1),
                    10 => Sm3Inst::Min(dst, s0, s1),
                    11 => Sm3Inst::Max(dst, s0, s1),
                    12 => Sm3Inst::Slt(dst, s0, s1),
                    13 => Sm3Inst::Sge(dst, s0, s1),
                    17 => Sm3Inst::Dst(dst, s0, s1),
                    20 => Sm3Inst::M4x4(dst, s0, s1),
                    21 => Sm3Inst::M4x3(dst, s0, s1),
                    22 => Sm3Inst::M3x4(dst, s0, s1),
                    23 => Sm3Inst::M3x3(dst, s0, s1),
                    24 => Sm3Inst::M3x2(dst, s0, s1),
                    32 => Sm3Inst::Pow(dst, s0, s1),
                    33 => Sm3Inst::Crs(dst, s0, s1),
                    94 => Sm3Inst::Setp(Sm3CmpOp::from_control(control), dst, s0, s1),
                    _ => {
                        return Err(Sm3Error::UnsupportedOpcode {
                            token_index: pos,
                            opcode,
                        });
                    }
                };
                instructions.push(inst);
            }
            // 3-src ALU instructions
            4 | 18 | 80 | 88 | 90 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let s1 = parse_src_param(args, &mut cursor, pos)?;
                let s2 = parse_src_param(args, &mut cursor, pos)?;
                let inst = match opcode {
                    4 => Sm3Inst::Mad(dst, s0, s1, s2),
                    18 => Sm3Inst::Lrp(dst, s0, s1, s2),
                    80 => Sm3Inst::Cnd(dst, s0, s1, s2),
                    88 => Sm3Inst::Cmp(dst, s0, s1, s2),
                    90 => Sm3Inst::Dp2Add(dst, s0, s1, s2),
                    _ => {
                        return Err(Sm3Error::UnsupportedOpcode {
                            token_index: pos,
                            opcode,
                        });
                    }
                };
                instructions.push(inst);
            }
            // texkill dst
            65 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Texkill(dst));
            }
            // texld / texldp / texldb
            66 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let coord = parse_src_param(args, &mut cursor, pos)?;
                let sampler = parse_src_param(args, &mut cursor, pos)?;
                let mode = match control {
                    1 => Sm3TexldMode::Project,
                    2 => Sm3TexldMode::Bias,
                    _ => Sm3TexldMode::Normal,
                };
                instructions.push(Sm3Inst::Texld {
                    mode,
                    dst,
                    coord,
                    sampler,
                });
            }
            // texldd dst, coord, sampler, ddx, ddy
            93 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let coord = parse_src_param(args, &mut cursor, pos)?;
                let sampler = parse_src_param(args, &mut cursor, pos)?;
                let ddx = parse_src_param(args, &mut cursor, pos)?;
                let ddy = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Texldd {
                    dst,
                    coord,
                    sampler,
                    ddx,
                    ddy,
                });
            }
            // texldl dst, coord, sampler
            95 => {
                let dst = parse_dst_param(args, &mut cursor, pos)?;
                let coord = parse_src_param(args, &mut cursor, pos)?;
                let sampler = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Texldl {
                    dst,
                    coord,
                    sampler,
                });
            }
            // Flow control
            40 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::If(s0));
            }
            41 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let s1 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Ifc(Sm3CmpOp::from_control(control), s0, s1));
            }
            42 => instructions.push(Sm3Inst::Else),
            43 => instructions.push(Sm3Inst::Endif),
            38 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Rep(s0));
            }
            39 => instructions.push(Sm3Inst::Endrep),
            27 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let s1 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Loop(s0, s1));
            }
            29 => instructions.push(Sm3Inst::Endloop),
            44 => instructions.push(Sm3Inst::Break),
            45 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                let s1 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Breakc(Sm3CmpOp::from_control(control), s0, s1));
            }
            96 => {
                let s0 = parse_src_param(args, &mut cursor, pos)?;
                instructions.push(Sm3Inst::Breakp(s0));
            }
            other => {
                return Err(Sm3Error::UnsupportedOpcode {
                    token_index: pos,
                    opcode: other,
                });
            }
        }

        pos = args_end;
    }

    if !saw_end {
        return Err(Sm3Error::Truncated {
            token_index: pos,
            need: 1,
        });
    }

    Ok(DecodedSm3Shader {
        stage,
        major_version,
        minor_version,
        declarations,
        inline_defs,
        inline_defis,
        inline_defbs,
        param_map,
        instructions,
    })
}

// ============================================================================
// Part 2: Naga/wgpu-Valid WGSL Code Generator
// ============================================================================

/// Formats an `f32` as a deterministic WGSL float literal without using Rust's banned
/// `{:.N}` / `{:e}` float format specs (`tests/crate_edges_test.py` rule N6).
fn wgsl_f32(val: f32) -> String {
    if !val.is_finite() {
        return "0.0".to_string();
    }
    if val == 0.0 {
        return if val.is_sign_negative() {
            "-0.0".to_string()
        } else {
            "0.0".to_string()
        };
    }
    let s = fmt_g(f64::from(val), 9);
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

fn swizzle_char(c: u8) -> char {
    match c & 3 {
        0 => 'x',
        1 => 'y',
        2 => 'z',
        _ => 'w',
    }
}

fn is_src_uniform(src: &Sm3Src) -> bool {
    let base_ok = matches!(
        src.reg_type,
        Sm3RegType::Const | Sm3RegType::ConstInt | Sm3RegType::ConstBool
    );
    if !base_ok {
        return false;
    }
    match src.rel {
        None => true,
        Some(r) => r.reg_type == Sm3RegType::Loop,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoopKind {
    Rep,
    Loop,
}

#[derive(Debug, Clone, Copy)]
enum PreScanFrame {
    If {
        nonuniform: bool,
        has_else: bool,
    },
    Loop {
        kind: LoopKind,
        start_idx: usize,
        nonuniform: bool,
        had_nonuniform_break: bool,
    },
}

/// Computes per-instruction non-uniform control-flow flags and validates control-flow nesting.
/// Any `texld`/`texldb`/`dsx`/`dsy` at an index where `nonuniform[i] == true` emits a
/// uniformity-independent form (`textureSampleLevel`) so Naga always validates.
fn analyze_control_flow(insts: &[Sm3Inst]) -> Result<Vec<bool>, Sm3Error> {
    let mut nonuniform = vec![false; insts.len()];
    let mut stack: Vec<PreScanFrame> = Vec::new();

    let current_nonuniform = |st: &[PreScanFrame]| -> bool {
        st.iter().any(|f| match *f {
            PreScanFrame::If { nonuniform, .. } => nonuniform,
            PreScanFrame::Loop {
                nonuniform,
                had_nonuniform_break,
                ..
            } => nonuniform || had_nonuniform_break,
        })
    };

    for (idx, inst) in insts.iter().enumerate() {
        let cur_nu = current_nonuniform(&stack);
        nonuniform[idx] = cur_nu;

        match inst {
            Sm3Inst::If(cond) => {
                if stack.len() >= MAX_CONTROL_FLOW_DEPTH {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "control-flow nesting depth exceeds {MAX_CONTROL_FLOW_DEPTH} at instruction {idx}"
                    )));
                }
                let nu = cur_nu || !is_src_uniform(cond);
                stack.push(PreScanFrame::If {
                    nonuniform: nu,
                    has_else: false,
                });
            }
            Sm3Inst::Ifc(_, s0, s1) => {
                if stack.len() >= MAX_CONTROL_FLOW_DEPTH {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "control-flow nesting depth exceeds {MAX_CONTROL_FLOW_DEPTH} at instruction {idx}"
                    )));
                }
                let nu = cur_nu || !(is_src_uniform(s0) && is_src_uniform(s1));
                stack.push(PreScanFrame::If {
                    nonuniform: nu,
                    has_else: false,
                });
            }
            Sm3Inst::Else => match stack.last_mut() {
                Some(PreScanFrame::If { has_else, .. }) if !*has_else => {
                    *has_else = true;
                }
                _ => {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "unexpected else at instruction {idx}"
                    )));
                }
            },
            Sm3Inst::Endif => match stack.pop() {
                Some(PreScanFrame::If { .. }) => {}
                _ => {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "unexpected endif at instruction {idx}"
                    )));
                }
            },
            Sm3Inst::Rep(cnt) => {
                if stack.len() >= MAX_CONTROL_FLOW_DEPTH {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "control-flow nesting depth exceeds {MAX_CONTROL_FLOW_DEPTH} at instruction {idx}"
                    )));
                }
                let nu = cur_nu || !is_src_uniform(cnt);
                stack.push(PreScanFrame::Loop {
                    kind: LoopKind::Rep,
                    start_idx: idx,
                    nonuniform: nu,
                    had_nonuniform_break: false,
                });
            }
            Sm3Inst::Loop(_, cnt) => {
                if stack.len() >= MAX_CONTROL_FLOW_DEPTH {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "control-flow nesting depth exceeds {MAX_CONTROL_FLOW_DEPTH} at instruction {idx}"
                    )));
                }
                let nu = cur_nu || !is_src_uniform(cnt);
                stack.push(PreScanFrame::Loop {
                    kind: LoopKind::Loop,
                    start_idx: idx,
                    nonuniform: nu,
                    had_nonuniform_break: false,
                });
            }
            Sm3Inst::Endrep => match stack.pop() {
                Some(PreScanFrame::Loop {
                    kind: LoopKind::Rep,
                    start_idx,
                    had_nonuniform_break,
                    ..
                }) => {
                    if had_nonuniform_break {
                        for flag in &mut nonuniform[start_idx..=idx] {
                            *flag = true;
                        }
                    }
                }
                _ => {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "unexpected endrep at instruction {idx}"
                    )));
                }
            },
            Sm3Inst::Endloop => match stack.pop() {
                Some(PreScanFrame::Loop {
                    kind: LoopKind::Loop,
                    start_idx,
                    had_nonuniform_break,
                    ..
                }) => {
                    if had_nonuniform_break {
                        for flag in &mut nonuniform[start_idx..=idx] {
                            *flag = true;
                        }
                    }
                }
                _ => {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "unexpected endloop at instruction {idx}"
                    )));
                }
            },
            Sm3Inst::Break => {
                let mut found_loop = false;
                for frame in stack.iter_mut().rev() {
                    if let PreScanFrame::Loop {
                        had_nonuniform_break,
                        ..
                    } = frame
                    {
                        found_loop = true;
                        if cur_nu {
                            *had_nonuniform_break = true;
                        }
                        break;
                    }
                }
                if !found_loop {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "break outside loop at instruction {idx}"
                    )));
                }
            }
            Sm3Inst::Breakc(_, s0, s1) => {
                let br_nu = cur_nu || !(is_src_uniform(s0) && is_src_uniform(s1));
                let mut found_loop = false;
                for frame in stack.iter_mut().rev() {
                    if let PreScanFrame::Loop {
                        had_nonuniform_break,
                        ..
                    } = frame
                    {
                        found_loop = true;
                        if br_nu {
                            *had_nonuniform_break = true;
                        }
                        break;
                    }
                }
                if !found_loop {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "breakc outside loop at instruction {idx}"
                    )));
                }
            }
            Sm3Inst::Breakp(_) => {
                let mut found_loop = false;
                for frame in stack.iter_mut().rev() {
                    if let PreScanFrame::Loop {
                        had_nonuniform_break,
                        ..
                    } = frame
                    {
                        found_loop = true;
                        *had_nonuniform_break = true;
                        break;
                    }
                }
                if !found_loop {
                    return Err(Sm3Error::UnbalancedControlFlow(format!(
                        "breakp outside loop at instruction {idx}"
                    )));
                }
            }
            _ => {}
        }
    }

    if !stack.is_empty() {
        return Err(Sm3Error::UnbalancedControlFlow(format!(
            "{} unclosed control-flow block(s) at end of shader",
            stack.len()
        )));
    }
    Ok(nonuniform)
}

/// Scans a decoded SM3 shader for all referenced registers, samplers, inline constants, and
/// input/output slots.
struct UsageSummary {
    temps: BTreeSet<u16>,
    inputs: BTreeSet<u16>,
    outputs: BTreeSet<u16>,
    color_outs: BTreeSet<u16>,
    uses_depth_out: bool,
    uses_vpos: bool,
    uses_vface: bool,
    uses_addr_a0: bool,
    uses_loop_al: bool,
    uses_pred_p0: bool,
    uses_rast_pos: bool,
    uses_texkill: bool,
    uses_rel_const: bool,
    uniform_const_slots: BTreeSet<u16>,
    uniform_int_slots: BTreeSet<u16>,
    uniform_bool_slots: BTreeSet<u16>,
    inline_def_map: BTreeMap<u16, [f32; 4]>,
    inline_defi_map: BTreeMap<u16, [i32; 4]>,
    inline_defb_map: BTreeMap<u16, bool>,
    samplers: BTreeMap<u16, Sm3SamplerDim>,
}

impl UsageSummary {
    fn note_rel(&mut self, rel: Option<Sm3RelAddr>) {
        if let Some(r) = rel {
            match r.reg_type {
                Sm3RegType::Loop => self.uses_loop_al = true,
                _ => self.uses_addr_a0 = true,
            }
        }
    }

    fn note_reg(
        &mut self,
        stage: Sm3Stage,
        rt: Sm3RegType,
        num: u16,
        rel: Option<Sm3RelAddr>,
    ) -> Result<(), Sm3Error> {
        self.note_rel(rel);
        match rt {
            Sm3RegType::Temp => {
                if num >= MAX_SM3_TEMP_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "r",
                        index: num,
                    });
                }
                self.temps.insert(num);
            }
            Sm3RegType::Input => {
                if num >= MAX_SM3_IO_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "v",
                        index: num,
                    });
                }
                self.inputs.insert(num);
            }
            Sm3RegType::Const => {
                if rel.is_some() {
                    self.uses_rel_const = true;
                    if u32::from(num) >= MAX_CONST_ARRAY_LEN {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "c",
                            index: num,
                        });
                    }
                    self.uniform_const_slots.insert(num);
                } else if !self.inline_def_map.contains_key(&num) {
                    if u32::from(num) >= MAX_CONST_ARRAY_LEN {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "c",
                            index: num,
                        });
                    }
                    self.uniform_const_slots.insert(num);
                }
            }
            Sm3RegType::AddrOrTex => {
                if stage == Sm3Stage::Vertex {
                    self.uses_addr_a0 = true;
                } else {
                    if num >= MAX_SM3_IO_REG {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "t",
                            index: num,
                        });
                    }
                    self.inputs.insert(num);
                }
            }
            Sm3RegType::RastOut => {
                if num == 0 {
                    self.uses_rast_pos = true;
                }
            }
            Sm3RegType::AttrOut => {
                let mapped = num.saturating_add(12);
                if mapped >= MAX_SM3_IO_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "oD",
                        index: num,
                    });
                }
                self.outputs.insert(mapped);
            }
            Sm3RegType::Output => {
                if num >= MAX_SM3_IO_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "o",
                        index: num,
                    });
                }
                self.outputs.insert(num);
            }
            Sm3RegType::ConstInt => {
                if !self.inline_defi_map.contains_key(&num) {
                    if num >= 16 {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "i",
                            index: num,
                        });
                    }
                    self.uniform_int_slots.insert(num);
                }
            }
            Sm3RegType::ColorOut => {
                if num >= MAX_SM3_COLOR_OUT_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "oC",
                        index: num,
                    });
                }
                self.color_outs.insert(num);
            }
            Sm3RegType::DepthOut => {
                self.uses_depth_out = true;
            }
            Sm3RegType::Sampler => {
                if num >= MAX_SM3_SAMPLER_REG {
                    return Err(Sm3Error::RegisterOutOfBounds {
                        reg_kind: "s",
                        index: num,
                    });
                }
                self.samplers.entry(num).or_insert(Sm3SamplerDim::Tex2D);
            }
            Sm3RegType::ConstBool => {
                if !self.inline_defb_map.contains_key(&num) {
                    if num >= 16 {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "b",
                            index: num,
                        });
                    }
                    self.uniform_bool_slots.insert(num);
                }
            }
            Sm3RegType::Loop => {
                self.uses_loop_al = true;
            }
            Sm3RegType::Misc => {
                if stage != Sm3Stage::Fragment {
                    return Err(Sm3Error::UnsupportedRegisterType {
                        token_index: 0,
                        reg_type: 17,
                    });
                }
                if num == 0 {
                    self.uses_vpos = true;
                } else {
                    self.uses_vface = true;
                }
            }
            Sm3RegType::Predicate => {
                self.uses_pred_p0 = true;
            }
            Sm3RegType::Label => {}
        }
        Ok(())
    }

    fn note_matrix_src(&mut self, stage: Sm3Stage, src: Sm3Src, rows: u16) -> Result<(), Sm3Error> {
        for r in 0..rows {
            self.note_reg(stage, src.reg_type, src.reg_num.saturating_add(r), src.rel)?;
        }
        Ok(())
    }

    fn collect(shader: &DecodedSm3Shader) -> Result<Self, Sm3Error> {
        let mut s = UsageSummary {
            temps: BTreeSet::new(),
            inputs: BTreeSet::new(),
            outputs: BTreeSet::new(),
            color_outs: BTreeSet::new(),
            uses_depth_out: false,
            uses_vpos: false,
            uses_vface: false,
            uses_addr_a0: false,
            uses_loop_al: false,
            uses_pred_p0: false,
            uses_rast_pos: false,
            uses_texkill: false,
            uses_rel_const: false,
            uniform_const_slots: BTreeSet::new(),
            uniform_int_slots: BTreeSet::new(),
            uniform_bool_slots: BTreeSet::new(),
            inline_def_map: BTreeMap::new(),
            inline_defi_map: BTreeMap::new(),
            inline_defb_map: BTreeMap::new(),
            samplers: BTreeMap::new(),
        };

        for &(reg, vals) in &shader.inline_defs {
            s.inline_def_map.insert(reg, vals);
        }
        for &(reg, vals) in &shader.inline_defis {
            s.inline_defi_map.insert(reg, vals);
        }
        for &(reg, val) in &shader.inline_defbs {
            s.inline_defb_map.insert(reg, val);
        }

        let stage = shader.stage;
        for decl in &shader.declarations {
            match *decl {
                Sm3Decl::Input {
                    reg_type, reg_num, ..
                } => match reg_type {
                    Sm3RegType::Input | Sm3RegType::AddrOrTex => {
                        if reg_num >= MAX_SM3_IO_REG {
                            return Err(Sm3Error::RegisterOutOfBounds {
                                reg_kind: "v",
                                index: reg_num,
                            });
                        }
                        s.inputs.insert(reg_num);
                    }
                    Sm3RegType::Misc => {
                        if stage != Sm3Stage::Fragment {
                            return Err(Sm3Error::UnsupportedRegisterType {
                                token_index: 0,
                                reg_type: 17,
                            });
                        }
                        if reg_num == 0 {
                            s.uses_vpos = true;
                        } else {
                            s.uses_vface = true;
                        }
                    }
                    _ => {}
                },
                Sm3Decl::Output { reg_num, .. } => {
                    if reg_num >= MAX_SM3_IO_REG {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "o",
                            index: reg_num,
                        });
                    }
                    s.outputs.insert(reg_num);
                }
                Sm3Decl::Sampler { slot, dim } => {
                    if slot >= MAX_SM3_SAMPLER_REG {
                        return Err(Sm3Error::RegisterOutOfBounds {
                            reg_kind: "s",
                            index: slot,
                        });
                    }
                    s.samplers.insert(slot, dim);
                }
            }
        }

        for inst in &shader.instructions {
            match *inst {
                Sm3Inst::Nop
                | Sm3Inst::Else
                | Sm3Inst::Endif
                | Sm3Inst::Endrep
                | Sm3Inst::Endloop
                | Sm3Inst::Break => {}
                Sm3Inst::Mova(d, s0) => {
                    s.uses_addr_a0 = true;
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                }
                Sm3Inst::Mov(d, s0)
                | Sm3Inst::Rcp(d, s0)
                | Sm3Inst::Rsq(d, s0)
                | Sm3Inst::Exp(d, s0)
                | Sm3Inst::Log(d, s0)
                | Sm3Inst::Lit(d, s0)
                | Sm3Inst::Frc(d, s0)
                | Sm3Inst::Sgn(d, s0)
                | Sm3Inst::Abs(d, s0)
                | Sm3Inst::Nrm(d, s0)
                | Sm3Inst::SinCos(d, s0)
                | Sm3Inst::Dsx(d, s0)
                | Sm3Inst::Dsy(d, s0) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                }
                Sm3Inst::Setp(_, d, s0, s1) => {
                    s.uses_pred_p0 = true;
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_reg(stage, s1.reg_type, s1.reg_num, s1.rel)?;
                }
                Sm3Inst::Add(d, s0, s1)
                | Sm3Inst::Sub(d, s0, s1)
                | Sm3Inst::Mul(d, s0, s1)
                | Sm3Inst::Dp3(d, s0, s1)
                | Sm3Inst::Dp4(d, s0, s1)
                | Sm3Inst::Min(d, s0, s1)
                | Sm3Inst::Max(d, s0, s1)
                | Sm3Inst::Slt(d, s0, s1)
                | Sm3Inst::Sge(d, s0, s1)
                | Sm3Inst::Dst(d, s0, s1)
                | Sm3Inst::Pow(d, s0, s1)
                | Sm3Inst::Crs(d, s0, s1) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_reg(stage, s1.reg_type, s1.reg_num, s1.rel)?;
                }
                Sm3Inst::M4x4(d, s0, s1) | Sm3Inst::M3x4(d, s0, s1) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_matrix_src(stage, s1, 4)?;
                }
                Sm3Inst::M4x3(d, s0, s1) | Sm3Inst::M3x3(d, s0, s1) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_matrix_src(stage, s1, 3)?;
                }
                Sm3Inst::M3x2(d, s0, s1) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_matrix_src(stage, s1, 2)?;
                }
                Sm3Inst::Mad(d, s0, s1, s2)
                | Sm3Inst::Lrp(d, s0, s1, s2)
                | Sm3Inst::Cnd(d, s0, s1, s2)
                | Sm3Inst::Cmp(d, s0, s1, s2)
                | Sm3Inst::Dp2Add(d, s0, s1, s2) => {
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_reg(stage, s1.reg_type, s1.reg_num, s1.rel)?;
                    s.note_reg(stage, s2.reg_type, s2.reg_num, s2.rel)?;
                }
                Sm3Inst::Texld {
                    dst,
                    coord,
                    sampler,
                    ..
                }
                | Sm3Inst::Texldl {
                    dst,
                    coord,
                    sampler,
                } => {
                    if sampler.reg_type != Sm3RegType::Sampler {
                        return Err(Sm3Error::UnsupportedRegisterType {
                            token_index: 0,
                            reg_type: 10,
                        });
                    }
                    s.note_reg(stage, dst.reg_type, dst.reg_num, dst.rel)?;
                    s.note_reg(stage, coord.reg_type, coord.reg_num, coord.rel)?;
                    s.note_reg(stage, sampler.reg_type, sampler.reg_num, sampler.rel)?;
                }
                Sm3Inst::Texldd {
                    dst,
                    coord,
                    sampler,
                    ddx,
                    ddy,
                } => {
                    if sampler.reg_type != Sm3RegType::Sampler {
                        return Err(Sm3Error::UnsupportedRegisterType {
                            token_index: 0,
                            reg_type: 10,
                        });
                    }
                    s.note_reg(stage, dst.reg_type, dst.reg_num, dst.rel)?;
                    s.note_reg(stage, coord.reg_type, coord.reg_num, coord.rel)?;
                    s.note_reg(stage, sampler.reg_type, sampler.reg_num, sampler.rel)?;
                    s.note_reg(stage, ddx.reg_type, ddx.reg_num, ddx.rel)?;
                    s.note_reg(stage, ddy.reg_type, ddy.reg_num, ddy.rel)?;
                }
                Sm3Inst::Texkill(d) => {
                    s.uses_texkill = true;
                    s.note_reg(stage, d.reg_type, d.reg_num, d.rel)?;
                }
                Sm3Inst::If(s0) | Sm3Inst::Rep(s0) | Sm3Inst::Breakp(s0) => {
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                }
                Sm3Inst::Ifc(_, s0, s1) | Sm3Inst::Breakc(_, s0, s1) => {
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_reg(stage, s1.reg_type, s1.reg_num, s1.rel)?;
                }
                Sm3Inst::Loop(s0, s1) => {
                    s.uses_loop_al = true;
                    s.note_reg(stage, s0.reg_type, s0.reg_num, s0.rel)?;
                    s.note_reg(stage, s1.reg_type, s1.reg_num, s1.rel)?;
                }
            }
        }

        // Also include CTAB Float4 parameter register spans when relative addressing is used
        // so bone-palette arrays fit comfortably in the uniform buffer.
        if s.uses_rel_const {
            for p in &shader.param_map {
                if p.reg_set == Sm3ParamRegSet::Float4 && p.num_registers > 0 {
                    let hi = p
                        .base_index
                        .saturating_add(p.num_registers.saturating_sub(1));
                    if u32::from(hi) < MAX_CONST_ARRAY_LEN {
                        s.uniform_const_slots.insert(hi);
                    }
                }
            }
        }

        Ok(s)
    }
}

struct WgslEmitter<'a> {
    shader: &'a DecodedSm3Shader,
    usage: &'a UsageSummary,
    const_buffer_len: u32,
    out: String,
    indent: usize,
    loop_seq: usize,
}

impl<'a> WgslEmitter<'a> {
    fn push_indent(&mut self) {
        for _ in 0..self.indent {
            self.out.push_str("    ");
        }
    }

    fn line(&mut self, text: &str) {
        self.push_indent();
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn rel_expr(rel: Sm3RelAddr) -> String {
        let comp = swizzle_char(rel.component);
        match rel.reg_type {
            Sm3RegType::Loop => "aL".to_string(),
            _ => format!("a0.{comp}"),
        }
    }

    fn src_base(&self, src: Sm3Src) -> String {
        match src.reg_type {
            Sm3RegType::Temp => format!("r{}", src.reg_num),
            Sm3RegType::Input => format!("v{}", src.reg_num),
            Sm3RegType::AddrOrTex => {
                if self.shader.stage == Sm3Stage::Vertex {
                    "vec4<f32>(a0)".to_string()
                } else {
                    format!("v{}", src.reg_num)
                }
            }
            Sm3RegType::Output => format!("o{}", src.reg_num),
            Sm3RegType::AttrOut => format!("o{}", src.reg_num.saturating_add(12)),
            Sm3RegType::RastOut => "oPos".to_string(),
            Sm3RegType::ColorOut => format!("oC{}", src.reg_num),
            Sm3RegType::DepthOut => "oDepth".to_string(),
            Sm3RegType::Const => {
                if let Some(rel) = src.rel {
                    let r = Self::rel_expr(rel);
                    let max_idx = self.const_buffer_len.saturating_sub(1);
                    format!(
                        "sm3_c.c[min(u32(max({} + {r}, 0)), {max_idx}u)]",
                        src.reg_num
                    )
                } else if self.usage.inline_def_map.contains_key(&src.reg_num) {
                    format!("k_c{}", src.reg_num)
                } else {
                    format!("sm3_c.c[{}u]", src.reg_num)
                }
            }
            Sm3RegType::ConstInt => {
                if self.usage.inline_defi_map.contains_key(&src.reg_num) {
                    format!("vec4<f32>(k_i{})", src.reg_num)
                } else {
                    format!("vec4<f32>(sm3_c.i[{}u])", src.reg_num)
                }
            }
            Sm3RegType::ConstBool => {
                let b = self.bool_expr(src);
                format!("vec4<f32>(select(0.0, 1.0, {b}))")
            }
            Sm3RegType::Loop => "vec4<f32>(f32(aL))".to_string(),
            Sm3RegType::Misc => {
                if src.reg_num == 0 {
                    "vPos".to_string()
                } else {
                    "vFace".to_string()
                }
            }
            Sm3RegType::Predicate => "select(vec4<f32>(0.0), vec4<f32>(1.0), p0)".to_string(),
            Sm3RegType::Sampler | Sm3RegType::Label => "vec4<f32>(0.0)".to_string(),
        }
    }

    fn src_vec4(&self, src: Sm3Src) -> String {
        let base = self.src_base(src);
        let swz_is_identity = src.swizzle == [0, 1, 2, 3];
        let swizzled = if swz_is_identity {
            base
        } else {
            let s: String = src.swizzle.iter().map(|&c| swizzle_char(c)).collect();
            format!("({base}).{s}")
        };
        match src.modifier {
            Sm3SrcMod::None => swizzled,
            Sm3SrcMod::Neg => format!("(-({swizzled}))"),
            Sm3SrcMod::Bias => format!("(({swizzled}) - vec4<f32>(0.5))"),
            Sm3SrcMod::BiasNeg => format!("(-(({swizzled}) - vec4<f32>(0.5)))"),
            Sm3SrcMod::Sign => format!("(2.0 * ({swizzled}) - vec4<f32>(1.0))"),
            Sm3SrcMod::SignNeg => format!("(-(2.0 * ({swizzled}) - vec4<f32>(1.0)))"),
            Sm3SrcMod::Comp => format!("(vec4<f32>(1.0) - ({swizzled}))"),
            Sm3SrcMod::X2 => format!("(2.0 * ({swizzled}))"),
            Sm3SrcMod::X2Neg => format!("(-2.0 * ({swizzled}))"),
            Sm3SrcMod::Dz => format!("ow_div_z({swizzled})"),
            Sm3SrcMod::Dw => format!("ow_div_w({swizzled})"),
            Sm3SrcMod::Abs => format!("abs({swizzled})"),
            Sm3SrcMod::AbsNeg => format!("(-abs({swizzled}))"),
            Sm3SrcMod::Not => format!("(vec4<f32>(1.0) - ({swizzled}))"),
        }
    }

    fn src_scalar_x(&self, src: Sm3Src) -> String {
        format!("({}).x", self.src_vec4(src))
    }

    fn int4_expr(&self, src: Sm3Src) -> String {
        if src.reg_type == Sm3RegType::ConstInt {
            if self.usage.inline_defi_map.contains_key(&src.reg_num) {
                return format!("k_i{}", src.reg_num);
            }
            return format!("sm3_c.i[{}u]", src.reg_num);
        }
        format!("vec4<i32>({})", self.src_vec4(src))
    }

    fn bool_expr(&self, src: Sm3Src) -> String {
        let base = if src.reg_type == Sm3RegType::ConstBool {
            if self.usage.inline_defb_map.contains_key(&src.reg_num) {
                format!("k_b{}", src.reg_num)
            } else {
                let vec_idx = src.reg_num / 4;
                let lane = src.reg_num % 4;
                format!("(sm3_c.b[{vec_idx}u][{lane}u] != 0u)")
            }
        } else if src.reg_type == Sm3RegType::Predicate {
            let c = swizzle_char(src.swizzle[0]);
            format!("p0.{c}")
        } else {
            format!("(({}) != 0.0)", self.src_scalar_x(src))
        };
        if src.modifier == Sm3SrcMod::Not || src.modifier == Sm3SrcMod::Neg {
            format!("(!({base}))")
        } else {
            base
        }
    }

    fn dst_var_name(&self, dst: Sm3Dst) -> Option<String> {
        match dst.reg_type {
            Sm3RegType::Temp => Some(format!("r{}", dst.reg_num)),
            Sm3RegType::Output => Some(format!("o{}", dst.reg_num)),
            Sm3RegType::AttrOut => Some(format!("o{}", dst.reg_num.saturating_add(12))),
            Sm3RegType::RastOut if dst.reg_num == 0 => Some("oPos".to_string()),
            Sm3RegType::ColorOut => Some(format!("oC{}", dst.reg_num)),
            Sm3RegType::DepthOut => Some("oDepth".to_string()),
            Sm3RegType::AddrOrTex if self.shader.stage == Sm3Stage::Vertex => {
                Some("a0".to_string())
            }
            Sm3RegType::Predicate => Some("p0".to_string()),
            _ => None,
        }
    }

    fn emit_write_vec4(&mut self, dst: Sm3Dst, expr: &str) {
        let Some(var) = self.dst_var_name(dst) else {
            return;
        };
        let mask = dst.write_mask & 0xF;
        if mask == 0 {
            return;
        }
        let val = if dst.saturate {
            format!("clamp({expr}, vec4<f32>(0.0), vec4<f32>(1.0))")
        } else {
            expr.to_string()
        };
        if dst.reg_type == Sm3RegType::AddrOrTex && self.shader.stage == Sm3Stage::Vertex {
            self.emit_write_a0(mask, &val);
            return;
        }
        if mask == 0xF {
            self.line(&format!("{var} = {val};"));
            return;
        }
        let bits = mask.count_ones();
        if bits == 1 {
            let lane = match mask {
                1 => 'x',
                2 => 'y',
                4 => 'z',
                _ => 'w',
            };
            self.line(&format!("{var}.{lane} = ({val}).{lane};"));
            return;
        }
        self.line(&format!("_ow_t = {val};"));
        let cx = if (mask & 1) != 0 {
            "_ow_t.x".to_string()
        } else {
            format!("{var}.x")
        };
        let cy = if (mask & 2) != 0 {
            "_ow_t.y".to_string()
        } else {
            format!("{var}.y")
        };
        let cz = if (mask & 4) != 0 {
            "_ow_t.z".to_string()
        } else {
            format!("{var}.z")
        };
        let cw = if (mask & 8) != 0 {
            "_ow_t.w".to_string()
        } else {
            format!("{var}.w")
        };
        self.line(&format!("{var} = vec4<f32>({cx}, {cy}, {cz}, {cw});"));
    }

    fn emit_write_a0(&mut self, mask: u8, vec4_f32_expr: &str) {
        if mask == 0 {
            return;
        }
        let rounded = format!("vec4<i32>(round({vec4_f32_expr}))");
        if mask == 0xF {
            self.line(&format!("a0 = {rounded};"));
            return;
        }
        if mask.count_ones() == 1 {
            let lane = match mask {
                1 => 'x',
                2 => 'y',
                4 => 'z',
                _ => 'w',
            };
            self.line(&format!("a0.{lane} = ({rounded}).{lane};"));
            return;
        }
        self.line(&format!("_ow_ti = {rounded};"));
        let cx = if (mask & 1) != 0 { "_ow_ti.x" } else { "a0.x" };
        let cy = if (mask & 2) != 0 { "_ow_ti.y" } else { "a0.y" };
        let cz = if (mask & 4) != 0 { "_ow_ti.z" } else { "a0.z" };
        let cw = if (mask & 8) != 0 { "_ow_ti.w" } else { "a0.w" };
        self.line(&format!("a0 = vec4<i32>({cx}, {cy}, {cz}, {cw});"));
    }

    fn emit_write_pred(&mut self, dst: Sm3Dst, vec4_bool_expr: &str) {
        let mask = dst.write_mask & 0xF;
        if mask == 0 {
            return;
        }
        if mask == 0xF {
            self.line(&format!("p0 = {vec4_bool_expr};"));
            return;
        }
        if mask.count_ones() == 1 {
            let lane = match mask {
                1 => 'x',
                2 => 'y',
                4 => 'z',
                _ => 'w',
            };
            self.line(&format!("p0.{lane} = ({vec4_bool_expr}).{lane};"));
            return;
        }
        self.line(&format!("_ow_tb = {vec4_bool_expr};"));
        let cx = if (mask & 1) != 0 { "_ow_tb.x" } else { "p0.x" };
        let cy = if (mask & 2) != 0 { "_ow_tb.y" } else { "p0.y" };
        let cz = if (mask & 4) != 0 { "_ow_tb.z" } else { "p0.z" };
        let cw = if (mask & 8) != 0 { "_ow_tb.w" } else { "p0.w" };
        self.line(&format!("p0 = vec4<bool>({cx}, {cy}, {cz}, {cw});"));
    }

    fn emit_matrix_mul(&mut self, dst: Sm3Dst, s0: Sm3Src, s1: Sm3Src, cols: u8, rows: u8) {
        let v0 = self.src_vec4(s0);
        let mut dots = Vec::with_capacity(4);
        for r in 0..rows {
            let mut row_src = s1;
            row_src.reg_num = s1.reg_num.saturating_add(u16::from(r));
            let vr = self.src_vec4(row_src);
            if cols == 4 {
                dots.push(format!("dot({v0}, {vr})"));
            } else {
                dots.push(format!("dot(({v0}).xyz, ({vr}).xyz)"));
            }
        }
        while dots.len() < 4 {
            dots.push("0.0".to_string());
        }
        let expr = format!(
            "vec4<f32>({}, {}, {}, {})",
            dots[0], dots[1], dots[2], dots[3]
        );
        self.emit_write_vec4(dst, &expr);
    }

    fn emit_tex_sample(
        &mut self,
        dst: Sm3Dst,
        coord: Sm3Src,
        sampler: Sm3Src,
        kind: TexSampleKind,
        nonuniform: bool,
    ) {
        let slot = sampler.reg_num;
        let dim = self
            .usage
            .samplers
            .get(&slot)
            .copied()
            .unwrap_or(Sm3SamplerDim::Tex2D);
        let c = self.src_vec4(coord);
        let use_level_for_uniformity = nonuniform || self.shader.stage == Sm3Stage::Vertex;

        let uv = match (dim, kind) {
            (Sm3SamplerDim::Tex2D, TexSampleKind::Project) => {
                format!("(({c}).xy / vec2<f32>(ow_safe_nz(({c}).w)))")
            }
            (Sm3SamplerDim::Tex2D, _) => format!("({c}).xy"),
            (Sm3SamplerDim::Tex3D, TexSampleKind::Project) => {
                format!("(({c}).xyz / vec3<f32>(ow_safe_nz(({c}).w)))")
            }
            (Sm3SamplerDim::TexCube | Sm3SamplerDim::Tex3D, _) => format!("({c}).xyz"),
        };

        let sample_expr = match kind {
            TexSampleKind::Normal | TexSampleKind::Project => {
                if use_level_for_uniformity {
                    format!("textureSampleLevel(t_s{slot}, smp_s{slot}, {uv}, 0.0)")
                } else {
                    format!("textureSample(t_s{slot}, smp_s{slot}, {uv})")
                }
            }
            TexSampleKind::Bias => {
                if use_level_for_uniformity {
                    format!(
                        "textureSampleLevel(t_s{slot}, smp_s{slot}, {uv}, max(({c}).w, 0.0))"
                    )
                } else {
                    format!(
                        "textureSampleBias(t_s{slot}, smp_s{slot}, {uv}, clamp(({c}).w, -16.0, 15.99))"
                    )
                }
            }
            TexSampleKind::Level => {
                format!("textureSampleLevel(t_s{slot}, smp_s{slot}, {uv}, ({c}).w)")
            }
            TexSampleKind::Grad(ddx, ddy) => {
                let gx = self.src_vec4(ddx);
                let gy = self.src_vec4(ddy);
                let (gx_s, gy_s) = match dim {
                    Sm3SamplerDim::Tex2D => (format!("({gx}).xy"), format!("({gy}).xy")),
                    Sm3SamplerDim::TexCube | Sm3SamplerDim::Tex3D => {
                        (format!("({gx}).xyz"), format!("({gy}).xyz"))
                    }
                };
                format!("textureSampleGrad(t_s{slot}, smp_s{slot}, {uv}, {gx_s}, {gy_s})")
            }
        };

        self.emit_write_vec4(dst, &sample_expr);
    }
}

#[derive(Debug, Clone, Copy)]
enum TexSampleKind {
    Normal,
    Project,
    Bias,
    Level,
    Grad(Sm3Src, Sm3Src),
}

/// Translates a decoded [`DecodedSm3Shader`] into a Naga/wgpu-valid WGSL module and complete
/// reflection metadata ([`CompiledSm3Shader`]).
pub fn emit_wgsl(shader: &DecodedSm3Shader) -> Result<CompiledSm3Shader, Sm3Error> {
    let nonuniform = analyze_control_flow(&shader.instructions)?;
    let usage = UsageSummary::collect(shader)?;

    let max_const_slot = usage.uniform_const_slots.iter().copied().max();
    let const_buffer_len: u32 = if usage.uses_rel_const {
        max_const_slot
            .map_or(256, |m| u32::from(m) + 1)
            .max(256)
            .min(MAX_CONST_ARRAY_LEN)
    } else if let Some(m) = max_const_slot {
        (u32::from(m) + 1).min(MAX_CONST_ARRAY_LEN)
    } else {
        1
    };

    let has_uniform_c = !usage.uniform_const_slots.is_empty() || usage.uses_rel_const;
    let has_uniform_i = !usage.uniform_int_slots.is_empty();
    let has_uniform_b = !usage.uniform_bool_slots.is_empty();
    let emit_uniform_struct = has_uniform_c || has_uniform_i || has_uniform_b;

    // Assign sequential @location indices to unique input registers vN.
    let mut input_reg_to_loc: BTreeMap<u16, u32> = BTreeMap::new();
    let mut next_in_loc = 0u32;
    for &reg in &usage.inputs {
        input_reg_to_loc.insert(reg, next_in_loc);
        next_in_loc += 1;
    }

    // Build reflection list for inputs (preserving all declared semantics including packed masks).
    let mut inputs_meta = Vec::new();
    let mut declared_in_regs = BTreeSet::new();
    for decl in &shader.declarations {
        if let Sm3Decl::Input {
            semantic,
            usage_index,
            reg_type,
            reg_num,
            write_mask,
        } = *decl
        {
            match reg_type {
                Sm3RegType::Misc => {
                    inputs_meta.push(Sm3InputSemantic {
                        semantic,
                        usage_index: 0,
                        reg: reg_num,
                        write_mask,
                        wgsl_location: None,
                    });
                }
                Sm3RegType::Input | Sm3RegType::AddrOrTex => {
                    declared_in_regs.insert(reg_num);
                    inputs_meta.push(Sm3InputSemantic {
                        semantic,
                        usage_index,
                        reg: reg_num,
                        write_mask,
                        wgsl_location: input_reg_to_loc.get(&reg_num).copied(),
                    });
                }
                _ => {}
            }
        }
    }
    for &reg in &usage.inputs {
        if !declared_in_regs.contains(&reg) {
            inputs_meta.push(Sm3InputSemantic {
                semantic: Sm3Semantic::TexCoord,
                usage_index: (reg & 0xF) as u8,
                reg,
                write_mask: 0xF,
                wgsl_location: input_reg_to_loc.get(&reg).copied(),
            });
        }
    }
    if usage.uses_vpos && !inputs_meta.iter().any(|i| i.semantic == Sm3Semantic::VPos) {
        inputs_meta.push(Sm3InputSemantic {
            semantic: Sm3Semantic::VPos,
            usage_index: 0,
            reg: 0,
            write_mask: 0xF,
            wgsl_location: None,
        });
    }
    if usage.uses_vface && !inputs_meta.iter().any(|i| i.semantic == Sm3Semantic::VFace) {
        inputs_meta.push(Sm3InputSemantic {
            semantic: Sm3Semantic::VFace,
            usage_index: 0,
            reg: 1,
            write_mask: 0x1,
            wgsl_location: None,
        });
    }

    // Build output mapping and reflection.
    let mut outputs_meta = Vec::new();
    let mut vs_pos_reg: Option<u16> = None;
    let mut vs_out_reg_to_loc: BTreeMap<u16, u32> = BTreeMap::new();

    match shader.stage {
        Sm3Stage::Vertex => {
            for decl in &shader.declarations {
                if let Sm3Decl::Output {
                    semantic: Sm3Semantic::Position,
                    usage_index: 0,
                    reg_num,
                    ..
                } = *decl
                {
                    vs_pos_reg = Some(reg_num);
                    break;
                }
            }
            let mut next_out_loc = 0u32;
            for &reg in &usage.outputs {
                if Some(reg) == vs_pos_reg {
                    continue;
                }
                vs_out_reg_to_loc.insert(reg, next_out_loc);
                next_out_loc += 1;
            }
            let mut declared_out_regs = BTreeSet::new();
            for decl in &shader.declarations {
                if let Sm3Decl::Output {
                    semantic,
                    usage_index,
                    reg_num,
                    ..
                } = *decl
                {
                    declared_out_regs.insert(reg_num);
                    let is_pos = Some(reg_num) == vs_pos_reg;
                    outputs_meta.push(Sm3OutputSemantic {
                        semantic,
                        usage_index,
                        reg: reg_num,
                        is_builtin_position: is_pos,
                        is_builtin_depth: false,
                        wgsl_location: if is_pos {
                            None
                        } else {
                            vs_out_reg_to_loc.get(&reg_num).copied()
                        },
                    });
                }
            }
            for &reg in &usage.outputs {
                if !declared_out_regs.contains(&reg) {
                    let is_pos = Some(reg) == vs_pos_reg;
                    outputs_meta.push(Sm3OutputSemantic {
                        semantic: Sm3Semantic::TexCoord,
                        usage_index: (reg & 0xF) as u8,
                        reg,
                        is_builtin_position: is_pos,
                        is_builtin_depth: false,
                        wgsl_location: if is_pos {
                            None
                        } else {
                            vs_out_reg_to_loc.get(&reg).copied()
                        },
                    });
                }
            }
            if vs_pos_reg.is_none() && usage.uses_rast_pos {
                outputs_meta.push(Sm3OutputSemantic {
                    semantic: Sm3Semantic::Position,
                    usage_index: 0,
                    reg: 0,
                    is_builtin_position: true,
                    is_builtin_depth: false,
                    wgsl_location: None,
                });
            }
        }
        Sm3Stage::Fragment => {
            for &c in &usage.color_outs {
                outputs_meta.push(Sm3OutputSemantic {
                    semantic: Sm3Semantic::Color,
                    usage_index: (c & 0xF) as u8,
                    reg: c,
                    is_builtin_position: false,
                    is_builtin_depth: false,
                    wgsl_location: Some(u32::from(c)),
                });
            }
            if usage.uses_depth_out {
                outputs_meta.push(Sm3OutputSemantic {
                    semantic: Sm3Semantic::Depth,
                    usage_index: 0,
                    reg: 0,
                    is_builtin_position: false,
                    is_builtin_depth: true,
                    wgsl_location: None,
                });
            }
        }
    }

    let samplers_used: Vec<Sm3SamplerDecl> = usage
        .samplers
        .iter()
        .map(|(&slot, &dim)| Sm3SamplerDecl {
            slot,
            dim,
            texture_binding: u32::from(slot) * 2,
            sampler_binding: u32::from(slot) * 2 + 1,
        })
        .collect();

    let mut em = WgslEmitter {
        shader,
        usage: &usage,
        const_buffer_len,
        out: String::with_capacity(2048),
        indent: 0,
        loop_seq: 0,
    };

    // Header comment
    let stage_label = match shader.stage {
        Sm3Stage::Vertex => "vs",
        Sm3Stage::Fragment => "ps",
    };
    let _ = writeln!(
        em.out,
        "// OpenWillow SM3->WGSL ({stage_label}_{}_{})",
        shader.major_version, shader.minor_version
    );

    // Safe D3D9 SM3 math helpers (exact 0^0 / abs(base) / zero-length nrm / NaN+Inf guards; UNVERIFIED)
    em.out.push_str(
        "fn ow_safe_nz(x: f32) -> f32 {\n\
         \x20   return select(select(1e-12, -1e-12, x < 0.0), x, abs(x) >= 1e-12);\n\
         }\n\
         fn ow_rcp(x: f32) -> f32 {\n\
         \x20   return 1.0 / ow_safe_nz(x);\n\
         }\n\
         fn ow_rsq(x: f32) -> f32 {\n\
         \x20   let ax = abs(x);\n\
         \x20   return inverseSqrt(max(select(1e-20, ax, ax > 1e-20), 1e-20));\n\
         }\n\
         fn ow_exp(x: f32) -> f32 {\n\
         \x20   return exp2(select(0.0, clamp(x, -80.0, 80.0), x >= -80.0 || x <= 80.0));\n\
         }\n\
         fn ow_log(x: f32) -> f32 {\n\
         \x20   let ax = abs(x);\n\
         \x20   return log2(max(select(1e-20, ax, ax > 1e-20), 1e-20));\n\
         }\n\
         fn ow_nrm(v: vec4<f32>) -> vec4<f32> {\n\
         \x20   let len_sq = dot(v.xyz, v.xyz);\n\
         \x20   if (!(len_sq > 1e-20 && len_sq < 1e30)) {\n\
         \x20       return vec4<f32>(0.0);\n\
         \x20   }\n\
         \x20   return v * inverseSqrt(max(len_sq, 1e-20));\n\
         }\n\
         fn ow_pow(a: f32, b: f32) -> f32 {\n\
         \x20   let base = abs(a);\n\
         \x20   if (b == 0.0) {\n\
         \x20       return 1.0;\n\
         \x20   }\n\
         \x20   if (!(base > 1e-12)) {\n\
         \x20       return select(0.0, 1e6, b < 0.0);\n\
         \x20   }\n\
         \x20   let prod = log2(max(base, 1e-12)) * b;\n\
         \x20   return exp2(select(0.0, clamp(prod, -80.0, 80.0), prod >= -80.0 || prod <= 80.0));\n\
         }\n\
         fn ow_lit(v: vec4<f32>) -> vec4<f32> {\n\
         \x20   let p = clamp(v.w, -128.0, 128.0);\n\
         \x20   let spec = select(0.0, ow_pow(max(v.y, 0.0), p), v.x > 0.0 && (v.y > 0.0 || p == 0.0));\n\
         \x20   return vec4<f32>(1.0, max(v.x, 0.0), spec, 1.0);\n\
         }\n\
         fn ow_div_z(v: vec4<f32>) -> vec4<f32> {\n\
         \x20   let d = ow_safe_nz(v.z);\n\
         \x20   return vec4<f32>(v.x / d, v.y / d, v.z / d, v.w / d);\n\
         }\n\
         fn ow_div_w(v: vec4<f32>) -> vec4<f32> {\n\
         \x20   let d = ow_safe_nz(v.w);\n\
         \x20   return vec4<f32>(v.x / d, v.y / d, v.z / d, v.w / d);\n\
         }\n",
    );

    // Inline compile-time constants (`def` / `defi` / `defb`)
    for (&reg, vals) in &usage.inline_def_map {
        let _ = writeln!(
            em.out,
            "const k_c{reg}: vec4<f32> = vec4<f32>({}, {}, {}, {});",
            wgsl_f32(vals[0]),
            wgsl_f32(vals[1]),
            wgsl_f32(vals[2]),
            wgsl_f32(vals[3]),
        );
    }
    for (&reg, vals) in &usage.inline_defi_map {
        let _ = writeln!(
            em.out,
            "const k_i{reg}: vec4<i32> = vec4<i32>({}i, {}i, {}i, {}i);",
            vals[0], vals[1], vals[2], vals[3]
        );
    }
    for (&reg, &val) in &usage.inline_defb_map {
        let _ = writeln!(em.out, "const k_b{reg}: bool = {val};");
    }

    // Uniform constant buffer (Group 0, Binding 0)
    if emit_uniform_struct {
        em.out.push_str("struct Sm3Constants {\n");
        if has_uniform_c {
            let _ = writeln!(em.out, "    c: array<vec4<f32>, {const_buffer_len}>,");
        }
        if has_uniform_i {
            em.out.push_str("    i: array<vec4<i32>, 16>,\n");
        }
        if has_uniform_b {
            em.out.push_str("    b: array<vec4<u32>, 4>,\n");
        }
        em.out.push_str("}\n");
        em.out
            .push_str("@group(0) @binding(0) var<uniform> sm3_c: Sm3Constants;\n");
    }

    // Samplers & textures (Group 1, Bindings slot*2 and slot*2 + 1)
    for smp in &samplers_used {
        let _ = writeln!(
            em.out,
            "@group(1) @binding({}) var t_s{}: {};",
            smp.texture_binding,
            smp.slot,
            smp.dim.wgsl_texture_type()
        );
        let _ = writeln!(
            em.out,
            "@group(1) @binding({}) var smp_s{}: sampler;",
            smp.sampler_binding, smp.slot
        );
    }

    // Input struct
    let has_input_struct = !usage.inputs.is_empty() || usage.uses_vpos || usage.uses_vface;
    let in_struct_name = match shader.stage {
        Sm3Stage::Vertex => "VsIn",
        Sm3Stage::Fragment => "FsIn",
    };
    if has_input_struct {
        let _ = writeln!(em.out, "struct {in_struct_name} {{");
        for (&reg, &loc) in &input_reg_to_loc {
            let _ = writeln!(em.out, "    @location({loc}) v{reg}: vec4<f32>,");
        }
        if usage.uses_vpos {
            em.out
                .push_str("    @builtin(position) vpos: vec4<f32>,\n");
        }
        if usage.uses_vface {
            em.out
                .push_str("    @builtin(front_facing) vface: bool,\n");
        }
        em.out.push_str("}\n");
    }

    // Output struct
    let (out_struct_name, has_output_struct) = match shader.stage {
        Sm3Stage::Vertex => {
            em.out.push_str("struct VsOut {\n");
            em.out
                .push_str("    @builtin(position) pos: vec4<f32>,\n");
            for (&reg, &loc) in &vs_out_reg_to_loc {
                let _ = writeln!(em.out, "    @location({loc}) o{reg}: vec4<f32>,");
            }
            em.out.push_str("}\n");
            ("VsOut", true)
        }
        Sm3Stage::Fragment => {
            if usage.color_outs.is_empty() && !usage.uses_depth_out {
                ("", false)
            } else {
                em.out.push_str("struct FsOut {\n");
                for &c in &usage.color_outs {
                    let _ = writeln!(em.out, "    @location({c}) oC{c}: vec4<f32>,");
                }
                if usage.uses_depth_out {
                    em.out
                        .push_str("    @builtin(frag_depth) depth: f32,\n");
                }
                em.out.push_str("}\n");
                ("FsOut", true)
            }
        }
    };

    // Entry point signature
    let (entry_attr, entry_name) = match shader.stage {
        Sm3Stage::Vertex => ("@vertex", "vs_main"),
        Sm3Stage::Fragment => ("@fragment", "fs_main"),
    };
    let param_sig = if has_input_struct {
        format!("inp: {in_struct_name}")
    } else {
        String::new()
    };
    let ret_sig = if has_output_struct {
        format!(" -> {out_struct_name}")
    } else {
        String::new()
    };
    let _ = writeln!(em.out, "{entry_attr}\nfn {entry_name}({param_sig}){ret_sig} {{");
    em.indent = 1;

    // Local scratch temps for partial write masks
    em.line("var _ow_t: vec4<f32> = vec4<f32>(0.0);");
    if usage.uses_addr_a0 {
        em.line("var _ow_ti: vec4<i32> = vec4<i32>(0);");
        em.line("var a0: vec4<i32> = vec4<i32>(0);");
    }
    if usage.uses_loop_al {
        em.line("var aL: i32 = 0;");
    }
    if usage.uses_pred_p0 {
        em.line("var _ow_tb: vec4<bool> = vec4<bool>(false);");
        em.line("var p0: vec4<bool> = vec4<bool>(false);");
    }
    if usage.uses_texkill && shader.stage == Sm3Stage::Fragment {
        em.line("var _ow_discard: bool = false;");
    }

    // Bind input registers into local lets
    for &reg in &usage.inputs {
        em.line(&format!("let v{reg}: vec4<f32> = inp.v{reg};"));
    }
    if usage.uses_vpos {
        em.line("let vPos: vec4<f32> = inp.vpos;");
    }
    if usage.uses_vface {
        em.line("let vFace: vec4<f32> = vec4<f32>(select(-1.0, 1.0, inp.vface));");
    }

    // Zero-initialized temp and output registers
    for &r in &usage.temps {
        em.line(&format!("var r{r}: vec4<f32> = vec4<f32>(0.0);"));
    }
    for &o in &usage.outputs {
        em.line(&format!("var o{o}: vec4<f32> = vec4<f32>(0.0);"));
    }
    if usage.uses_rast_pos {
        em.line("var oPos: vec4<f32> = vec4<f32>(0.0, 0.0, 0.0, 1.0);");
    }
    for &c in &usage.color_outs {
        em.line(&format!("var oC{c}: vec4<f32> = vec4<f32>(0.0);"));
    }
    if usage.uses_depth_out {
        em.line("var oDepth: vec4<f32> = vec4<f32>(0.0);");
    }

    // Emit instructions
    for (idx, inst) in shader.instructions.iter().enumerate() {
        let is_nu = nonuniform[idx];
        match *inst {
            Sm3Inst::Nop => {}
            Sm3Inst::Mov(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &v0);
            }
            Sm3Inst::Add(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("({v0} + {v1})"));
            }
            Sm3Inst::Sub(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("({v0} - {v1})"));
            }
            Sm3Inst::Mul(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("({v0} * {v1})"));
            }
            Sm3Inst::Mad(dst, s0, s1, s2) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let v2 = em.src_vec4(s2);
                em.emit_write_vec4(dst, &format!("({v0} * {v1} + {v2})"));
            }
            Sm3Inst::Dp2Add(dst, s0, s1, s2) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let v2 = em.src_scalar_x(s2);
                em.emit_write_vec4(dst, &format!("vec4<f32>(dot(({v0}).xy, ({v1}).xy) + {v2})"));
            }
            Sm3Inst::Dp3(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("vec4<f32>(dot(({v0}).xyz, ({v1}).xyz))"));
            }
            Sm3Inst::Dp4(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("vec4<f32>(dot({v0}, {v1}))"));
            }
            Sm3Inst::Min(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("min({v0}, {v1})"));
            }
            Sm3Inst::Max(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("max({v0}, {v1})"));
            }
            Sm3Inst::Slt(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(
                    dst,
                    &format!("select(vec4<f32>(0.0), vec4<f32>(1.0), ({v0}) < ({v1}))"),
                );
            }
            Sm3Inst::Sge(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(
                    dst,
                    &format!("select(vec4<f32>(0.0), vec4<f32>(1.0), ({v0}) >= ({v1}))"),
                );
            }
            Sm3Inst::Cmp(dst, s0, s1, s2) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let v2 = em.src_vec4(s2);
                em.emit_write_vec4(dst, &format!("select({v2}, {v1}, ({v0}) >= vec4<f32>(0.0))"));
            }
            Sm3Inst::Cnd(dst, s0, s1, s2) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let v2 = em.src_vec4(s2);
                em.emit_write_vec4(dst, &format!("select({v2}, {v1}, ({v0}) > vec4<f32>(0.5))"));
            }
            Sm3Inst::Lrp(dst, s0, s1, s2) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let v2 = em.src_vec4(s2);
                em.emit_write_vec4(dst, &format!("mix({v2}, {v1}, {v0})"));
            }
            Sm3Inst::Frc(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &format!("fract({v0})"));
            }
            Sm3Inst::Rcp(dst, s0) => {
                let x = em.src_scalar_x(s0);
                em.emit_write_vec4(dst, &format!("vec4<f32>(ow_rcp({x}))"));
            }
            Sm3Inst::Rsq(dst, s0) => {
                let x = em.src_scalar_x(s0);
                em.emit_write_vec4(dst, &format!("vec4<f32>(ow_rsq({x}))"));
            }
            Sm3Inst::Exp(dst, s0) => {
                let x = em.src_scalar_x(s0);
                em.emit_write_vec4(dst, &format!("vec4<f32>(ow_exp({x}))"));
            }
            Sm3Inst::Log(dst, s0) => {
                let x = em.src_scalar_x(s0);
                em.emit_write_vec4(dst, &format!("vec4<f32>(ow_log({x}))"));
            }
            Sm3Inst::Pow(dst, s0, s1) => {
                let a = em.src_scalar_x(s0);
                let b = em.src_scalar_x(s1);
                em.emit_write_vec4(dst, &format!("vec4<f32>(ow_pow({a}, {b}))"));
            }
            Sm3Inst::Lit(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &format!("ow_lit({v0})"));
            }
            Sm3Inst::Dst(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(
                    dst,
                    &format!("vec4<f32>(1.0, ({v0}).y * ({v1}).y, ({v0}).z, ({v1}).w)"),
                );
            }
            Sm3Inst::Abs(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &format!("abs({v0})"));
            }
            Sm3Inst::Sgn(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &format!("sign({v0})"));
            }
            Sm3Inst::Nrm(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_vec4(dst, &format!("ow_nrm({v0})"));
            }
            Sm3Inst::SinCos(dst, s0) => {
                let x = em.src_scalar_x(s0);
                em.emit_write_vec4(dst, &format!("vec4<f32>(cos({x}), sin({x}), 0.0, 0.0)"));
            }
            Sm3Inst::Crs(dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                em.emit_write_vec4(dst, &format!("vec4<f32>(cross(({v0}).xyz, ({v1}).xyz), 0.0)"));
            }
            Sm3Inst::M4x4(dst, s0, s1) => em.emit_matrix_mul(dst, s0, s1, 4, 4),
            Sm3Inst::M4x3(dst, s0, s1) => em.emit_matrix_mul(dst, s0, s1, 4, 3),
            Sm3Inst::M3x4(dst, s0, s1) => em.emit_matrix_mul(dst, s0, s1, 3, 4),
            Sm3Inst::M3x3(dst, s0, s1) => em.emit_matrix_mul(dst, s0, s1, 3, 3),
            Sm3Inst::M3x2(dst, s0, s1) => em.emit_matrix_mul(dst, s0, s1, 3, 2),
            Sm3Inst::Mova(dst, s0) => {
                let v0 = em.src_vec4(s0);
                em.emit_write_a0(dst.write_mask & 0xF, &v0);
            }
            Sm3Inst::Setp(cmp, dst, s0, s1) => {
                let v0 = em.src_vec4(s0);
                let v1 = em.src_vec4(s1);
                let op = cmp.wgsl_op();
                em.emit_write_pred(dst, &format!("(({v0}) {op} ({v1}))"));
            }
            Sm3Inst::Dsx(dst, s0) => {
                if shader.stage == Sm3Stage::Fragment && !is_nu {
                    let v0 = em.src_vec4(s0);
                    em.emit_write_vec4(dst, &format!("dpdx({v0})"));
                } else {
                    em.emit_write_vec4(dst, "vec4<f32>(0.0)");
                }
            }
            Sm3Inst::Dsy(dst, s0) => {
                if shader.stage == Sm3Stage::Fragment && !is_nu {
                    let v0 = em.src_vec4(s0);
                    em.emit_write_vec4(dst, &format!("dpdy({v0})"));
                } else {
                    em.emit_write_vec4(dst, "vec4<f32>(0.0)");
                }
            }
            Sm3Inst::Texld {
                mode,
                dst,
                coord,
                sampler,
            } => {
                let kind = match mode {
                    Sm3TexldMode::Normal => TexSampleKind::Normal,
                    Sm3TexldMode::Project => TexSampleKind::Project,
                    Sm3TexldMode::Bias => TexSampleKind::Bias,
                };
                em.emit_tex_sample(dst, coord, sampler, kind, is_nu);
            }
            Sm3Inst::Texldl {
                dst,
                coord,
                sampler,
            } => {
                em.emit_tex_sample(dst, coord, sampler, TexSampleKind::Level, is_nu);
            }
            Sm3Inst::Texldd {
                dst,
                coord,
                sampler,
                ddx,
                ddy,
            } => {
                em.emit_tex_sample(dst, coord, sampler, TexSampleKind::Grad(ddx, ddy), is_nu);
            }
            Sm3Inst::Texkill(dst) => {
                if shader.stage == Sm3Stage::Fragment {
                    let var = match dst.reg_type {
                        Sm3RegType::Input | Sm3RegType::AddrOrTex => Some(format!("v{}", dst.reg_num)),
                        _ => em.dst_var_name(dst),
                    };
                    if let Some(var) = var {
                        em.line(&format!(
                            "if ({var}.x < 0.0 || {var}.y < 0.0 || {var}.z < 0.0) {{ _ow_discard = true; }}"
                        ));
                    }
                }
            }
            Sm3Inst::If(s0) => {
                let cond = em.bool_expr(s0);
                em.line(&format!("if ({cond}) {{"));
                em.indent += 1;
            }
            Sm3Inst::Ifc(cmp, s0, s1) => {
                let a = em.src_scalar_x(s0);
                let b = em.src_scalar_x(s1);
                let op = cmp.wgsl_op();
                em.line(&format!("if ({a} {op} {b}) {{"));
                em.indent += 1;
            }
            Sm3Inst::Else => {
                em.indent = em.indent.saturating_sub(1);
                em.line("} else {");
                em.indent += 1;
            }
            Sm3Inst::Endif => {
                em.indent = em.indent.saturating_sub(1);
                em.line("}");
            }
            Sm3Inst::Rep(s0) => {
                let id = em.loop_seq;
                em.loop_seq += 1;
                let iv = em.int4_expr(s0);
                em.line("{");
                em.indent += 1;
                em.line(&format!("let _ow_cnt_{id}: i32 = clamp(({iv}).x, 0, 256);"));
                em.line(&format!(
                    "for (var _ow_idx_{id}: i32 = 0; _ow_idx_{id} < _ow_cnt_{id}; _ow_idx_{id} = _ow_idx_{id} + 1) {{"
                ));
                em.indent += 1;
            }
            Sm3Inst::Endrep => {
                em.indent = em.indent.saturating_sub(1);
                em.line("}");
                em.indent = em.indent.saturating_sub(1);
                em.line("}");
            }
            Sm3Inst::Loop(_, s1) => {
                let id = em.loop_seq;
                em.loop_seq += 1;
                let iv = em.int4_expr(s1);
                em.line("{");
                em.indent += 1;
                em.line(&format!("let _ow_lv_{id}: vec4<i32> = {iv};"));
                em.line(&format!("let _ow_cnt_{id}: i32 = clamp(_ow_lv_{id}.x, 0, 256);"));
                em.line(&format!(
                    "for (var _ow_idx_{id}: i32 = 0; _ow_idx_{id} < _ow_cnt_{id}; _ow_idx_{id} = _ow_idx_{id} + 1) {{"
                ));
                em.indent += 1;
                em.line(&format!("aL = _ow_lv_{id}.y + _ow_idx_{id} * _ow_lv_{id}.z;"));
            }
            Sm3Inst::Endloop => {
                em.indent = em.indent.saturating_sub(1);
                em.line("}");
                em.indent = em.indent.saturating_sub(1);
                em.line("}");
            }
            Sm3Inst::Break => {
                em.line("break;");
            }
            Sm3Inst::Breakc(cmp, s0, s1) => {
                let a = em.src_scalar_x(s0);
                let b = em.src_scalar_x(s1);
                let op = cmp.wgsl_op();
                em.line(&format!("if ({a} {op} {b}) {{ break; }}"));
            }
            Sm3Inst::Breakp(s0) => {
                let cond = em.bool_expr(s0);
                em.line(&format!("if ({cond}) {{ break; }}"));
            }
        }
    }

    // Deferred discard for fragment shaders (`texkill`), preserving uniform control flow above.
    if usage.uses_texkill && shader.stage == Sm3Stage::Fragment {
        em.line("if (_ow_discard) { discard; }");
    }

    // Populate output struct and return
    match shader.stage {
        Sm3Stage::Vertex => {
            em.line("var res: VsOut;");
            if let Some(pos_reg) = vs_pos_reg {
                em.line(&format!("res.pos = o{pos_reg};"));
            } else if usage.uses_rast_pos {
                em.line("res.pos = oPos;");
            } else {
                em.line("res.pos = vec4<f32>(0.0, 0.0, 0.0, 1.0);");
            }
            for &reg in vs_out_reg_to_loc.keys() {
                em.line(&format!("res.o{reg} = o{reg};"));
            }
            em.line("return res;");
        }
        Sm3Stage::Fragment => {
            if has_output_struct {
                em.line("var res: FsOut;");
                for &c in &usage.color_outs {
                    em.line(&format!("res.oC{c} = oC{c};"));
                }
                if usage.uses_depth_out {
                    em.line("res.depth = oDepth.x;");
                }
                em.line("return res;");
            }
        }
    }

    em.indent = 0;
    em.line("}");

    Ok(CompiledSm3Shader {
        stage: shader.stage,
        wgsl: em.out,
        inputs: inputs_meta,
        outputs: outputs_meta,
        const_slots_used: usage.uniform_const_slots.into_iter().collect(),
        inline_defs: usage.inline_def_map.into_iter().collect(),
        samplers_used,
        bool_regs_used: usage.uniform_bool_slots.into_iter().collect(),
        int_regs_used: usage.uniform_int_slots.into_iter().collect(),
        param_map: shader.param_map.clone(),
        const_buffer_len,
        uses_relative_const: usage.uses_rel_const,
        instruction_count: shader.instructions.len() as u32,
    })
}

/// Decodes raw D3D9 SM3 bytecode (`vs_3_0` / `ps_3_0`) and translates it directly into a
/// Naga/wgpu-valid [`CompiledSm3Shader`].
pub fn compile_sm3_to_wgsl(bytecode: &[u8]) -> Result<CompiledSm3Shader, Sm3Error> {
    let decoded = decode_sm3(bytecode)?;
    emit_wgsl(&decoded)
}

// ============================================================================
// Part 3: UE3 Shader Cache & Material Linker Extractors
// ============================================================================

/// Zero-copy binary reader over a byte slice with strict bounds checks.
struct SliceReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> SliceReader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }

    fn require(&self, count: usize) -> Result<(), Sm3Error> {
        let end = self
            .pos
            .checked_add(count)
            .ok_or_else(|| Sm3Error::CacheFormat("offset overflow".into()))?;
        if end > self.bytes.len() {
            return Err(Sm3Error::CacheFormat(format!(
                "truncated at byte {} (need {count}, len {})",
                self.pos,
                self.bytes.len()
            )));
        }
        Ok(())
    }

    fn skip(&mut self, count: usize) -> Result<(), Sm3Error> {
        self.require(count)?;
        self.pos += count;
        Ok(())
    }

    fn u8(&mut self) -> Result<u8, Sm3Error> {
        self.require(1)?;
        let v = self.bytes[self.pos];
        self.pos += 1;
        Ok(v)
    }

    fn u32(&mut self) -> Result<u32, Sm3Error> {
        self.require(4)?;
        let v = u32::from_le_bytes([
            self.bytes[self.pos],
            self.bytes[self.pos + 1],
            self.bytes[self.pos + 2],
            self.bytes[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(v)
    }

    fn i32(&mut self) -> Result<i32, Sm3Error> {
        self.require(4)?;
        let v = i32::from_le_bytes([
            self.bytes[self.pos],
            self.bytes[self.pos + 1],
            self.bytes[self.pos + 2],
            self.bytes[self.pos + 3],
        ]);
        self.pos += 4;
        Ok(v)
    }

    fn f32(&mut self) -> Result<f32, Sm3Error> {
        Ok(f32::from_bits(self.u32()?))
    }

    fn guid(&mut self) -> Result<[u8; 16], Sm3Error> {
        self.require(16)?;
        let mut out = [0u8; 16];
        out.copy_from_slice(&self.bytes[self.pos..self.pos + 16]);
        self.pos += 16;
        Ok(out)
    }

    fn fstring(&mut self) -> Result<String, Sm3Error> {
        let len = self.i32()?;
        if len == 0 {
            return Ok(String::new());
        }
        if len > 0 {
            let n = len as usize;
            if n > 1_048_576 {
                return Err(Sm3Error::CacheFormat(format!("oversized FString: {n}")));
            }
            self.require(n)?;
            let slice = &self.bytes[self.pos..self.pos + n];
            self.pos += n;
            let trimmed = slice.strip_suffix(&[0]).unwrap_or(slice);
            Ok(String::from_utf8_lossy(trimmed).into_owned())
        } else {
            let n = len.unsigned_abs() as usize;
            if n > 524_288 {
                return Err(Sm3Error::CacheFormat(format!("oversized UTF-16 FString: {n}")));
            }
            let bytes_len = n
                .checked_mul(2)
                .ok_or_else(|| Sm3Error::CacheFormat("FString byte overflow".into()))?;
            self.require(bytes_len)?;
            let slice = &self.bytes[self.pos..self.pos + bytes_len];
            self.pos += bytes_len;
            let mut u16s = Vec::with_capacity(n);
            for c in slice.chunks_exact(2) {
                u16s.push(u16::from_le_bytes([c[0], c[1]]));
            }
            if u16s.last() == Some(&0) {
                u16s.pop();
            }
            Ok(String::from_utf16_lossy(&u16s))
        }
    }

    fn fname(&mut self, names: &[String]) -> Result<String, Sm3Error> {
        let idx = self.i32()?;
        let num = self.i32()?;
        if idx < 0 || (idx as usize) >= names.len() {
            return Err(Sm3Error::CacheFormat(format!(
                "FName index {idx} out of range (names={})",
                names.len()
            )));
        }
        let base = &names[idx as usize];
        if num > 0 {
            Ok(format!("{base}_{}", num - 1))
        } else {
            Ok(base.clone())
        }
    }
}

/// Locates the `(platform, frequency, bytecode_start_rel, bytecode_len)` tuple inside a single
/// serialized UE3 `FShader` body (`[0..body.len()]`).
///
/// Most `FShader` subclasses call `FShader::Serialize` immediately (`offset 0`: `platform: u8`,
/// `frequency: u8`, `code_len: u32`, `code[code_len]`). A few subclasses (e.g. `FBink*` pixel
/// shaders) serialize their `FShaderParameter` structs before `FShader::Serialize`, so when the
/// fast path at offset 0 does not start with a valid D3D9 SM3/SM2 version token, we perform a
/// strictly bounded scan for `(code_len, 0xFFFF0300 | 0xFFFE0300)` verified by the SM3 end token.
fn locate_sm3_bytecode_in_fshader_body(body: &[u8]) -> Option<(u8, u8, usize, usize)> {
    let check_at = |code_off: usize| -> Option<(u8, u8, usize, usize)> {
        if code_off < 6 || code_off + 8 > body.len() {
            return None;
        }
        let code_len = u32::from_le_bytes([
            body[code_off - 4],
            body[code_off - 3],
            body[code_off - 2],
            body[code_off - 1],
        ]) as usize;
        if code_len < 8 || code_len % 4 != 0 || code_len > MAX_SM3_BYTECODE_BYTES {
            return None;
        }
        let code_end = code_off.checked_add(code_len)?;
        if code_end > body.len() {
            return None;
        }
        let ver = u32::from_le_bytes([
            body[code_off],
            body[code_off + 1],
            body[code_off + 2],
            body[code_off + 3],
        ]);
        if !matches!(
            ver,
            0xFFFF_0300 | 0xFFFE_0300 | 0xFFFF_0200 | 0xFFFE_0200 | 0xFFFF_0201 | 0xFFFE_0201
        ) {
            return None;
        }
        let end_tok = u32::from_le_bytes([
            body[code_end - 4],
            body[code_end - 3],
            body[code_end - 2],
            body[code_end - 1],
        ]);
        if (end_tok & 0xFFFF) != 0xFFFF {
            return None;
        }
        Some((body[code_off - 6], body[code_off - 5], code_off, code_len))
    };

    // Fast path: standard FShader::Serialize at byte 0.
    if let Some(hit) = check_at(6) {
        return Some(hit);
    }
    // Bounded scan for subclasses that serialize FShaderParameter fields before FShader::Serialize.
    let limit = body.len().saturating_sub(8);
    for off in 6..=limit {
        if body[off] == 0x00
            && (body[off + 1] == 0x03 || body[off + 1] == 0x02)
            && (body[off + 2] == 0xFF || body[off + 2] == 0xFE)
            && body[off + 3] == 0xFF
            && let Some(hit) = check_at(off)
        {
            return Some(hit);
        }
    }
    None
}

/// Metadata and zero-copy byte range of one cooked `FShader` inside a UE3 `ShaderCache` export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CachedShaderEntry {
    pub shader_type: String,
    pub shader_id: [u8; 16],
    pub platform: u8,
    pub frequency: u8,
    /// Byte range `[start..end)` of the raw SM3 bytecode inside the backing package buffer.
    pub bytecode_start: usize,
    pub bytecode_len: usize,
}

/// Reference to a shader inside a cooked [`MaterialShaderMapEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MaterialShaderRef {
    pub shader_type: String,
    pub shader_id: [u8; 16],
}

/// Per-vertex-factory mesh shader table inside a [`MaterialShaderMapEntry`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeshMaterialShaderMapEntry {
    pub vertex_factory_type: String,
    pub shaders: Vec<MaterialShaderRef>,
}

/// One static switch parameter inside a cooked `FStaticParameterSet` (`UNVERIFIED` structural read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3StaticSwitchParam {
    pub name: String,
    pub value: bool,
    pub is_override: bool,
}

/// One static component mask parameter inside a cooked `FStaticParameterSet` (`UNVERIFIED` structural read).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sm3StaticMaskParam {
    pub name: String,
    pub r: bool,
    pub g: bool,
    pub b: bool,
    pub a: bool,
    pub is_override: bool,
}

/// Parsed `FStaticParameterSet` identifying a material permutation in `RefShaderCache` (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sm3StaticParameterSet {
    pub base_material_id: [u8; 16],
    pub switches: Vec<Sm3StaticSwitchParam>,
    pub component_masks: Vec<Sm3StaticMaskParam>,
}

/// Binary arithmetic operation inside `FMaterialUniformExpressionFoldedMath` (`UNVERIFIED`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sm3FoldedMathOp {
    Add,
    Sub,
    Mul,
    Div,
}

impl Sm3FoldedMathOp {
    fn from_u8(v: u8) -> Option<Self> {
        match v {
            0 => Some(Sm3FoldedMathOp::Add),
            1 => Some(Sm3FoldedMathOp::Sub),
            2 => Some(Sm3FoldedMathOp::Mul),
            3 => Some(Sm3FoldedMathOp::Div),
            _ => None,
        }
    }
}

/// Read-only material parameter source used when evaluating [`Sm3UniformExpr`] nodes.
pub trait Sm3UniformParamLookup {
    fn scalar_param(&self, name: &str) -> Option<f32>;
    fn vector_param(&self, name: &str) -> Option<[f32; 4]>;
}

/// One node of a cooked UE3 `FMaterialUniformExpression` tree serialized inside
/// `FMaterialShaderMap`'s `FUniformExpressionSet` (`UNVERIFIED` against live `Borderlands2.exe`).
#[derive(Debug, Clone, PartialEq)]
pub enum Sm3UniformExpr {
    Constant {
        value: [f32; 4],
        value_type: u8,
    },
    VectorParameter {
        name: String,
        default: [f32; 4],
    },
    ScalarParameter {
        name: String,
        default: f32,
    },
    Texture {
        texture_index: i32,
    },
    TextureParameter {
        name: String,
        texture_index: i32,
    },
    FlipBookTextureParameter {
        texture_index: i32,
    },
    Time,
    RealTime,
    Sine {
        input: Box<Sm3UniformExpr>,
        is_cosine: bool,
    },
    Periodic(Box<Sm3UniformExpr>),
    Frac(Box<Sm3UniformExpr>),
    Floor(Box<Sm3UniformExpr>),
    Ceil(Box<Sm3UniformExpr>),
    Abs(Box<Sm3UniformExpr>),
    Saturate(Box<Sm3UniformExpr>),
    Fmod(Box<Sm3UniformExpr>, Box<Sm3UniformExpr>),
    Max(Box<Sm3UniformExpr>, Box<Sm3UniformExpr>),
    Clamp {
        input: Box<Sm3UniformExpr>,
        min: Box<Sm3UniformExpr>,
        max: Box<Sm3UniformExpr>,
    },
    AppendVector {
        a: Box<Sm3UniformExpr>,
        b: Box<Sm3UniformExpr>,
        num_components_a: u32,
    },
    FoldedMath {
        a: Box<Sm3UniformExpr>,
        b: Box<Sm3UniformExpr>,
        op: Sm3FoldedMathOp,
    },
}

impl Sm3UniformExpr {
    /// Evaluates this uniform expression to a finite `vec4<f32>` using `params`, game `time`,
    /// and `real_time`, bounded to `MAX_UNIFORM_EXPR_DEPTH` so degenerate/adversarial expression
    /// graphs never overflow the call stack (`UNVERIFIED` against live `Borderlands2.exe`).
    pub fn eval_vec4(
        &self,
        params: &dyn Sm3UniformParamLookup,
        time: f32,
        real_time: f32,
    ) -> [f32; 4] {
        self.eval_vec4_bounded(params, time, real_time, 0)
    }

    fn eval_vec4_bounded(
        &self,
        params: &dyn Sm3UniformParamLookup,
        time: f32,
        real_time: f32,
        depth: usize,
    ) -> [f32; 4] {
        if depth >= MAX_UNIFORM_EXPR_DEPTH {
            return [0.0; 4];
        }
        let next_depth = depth + 1;
        let sanitize = |v: f32| if v.is_finite() { v } else { 0.0 };
        let map4 = |a: [f32; 4], f: fn(f32) -> f32| {
            [
                sanitize(f(a[0])),
                sanitize(f(a[1])),
                sanitize(f(a[2])),
                sanitize(f(a[3])),
            ]
        };
        match self {
            Sm3UniformExpr::Constant { value, .. } => [
                sanitize(value[0]),
                sanitize(value[1]),
                sanitize(value[2]),
                sanitize(value[3]),
            ],
            Sm3UniformExpr::VectorParameter { name, default } => {
                let v = params.vector_param(name).unwrap_or(*default);
                [
                    sanitize(v[0]),
                    sanitize(v[1]),
                    sanitize(v[2]),
                    sanitize(v[3]),
                ]
            }
            Sm3UniformExpr::ScalarParameter { name, default } => {
                let s = sanitize(params.scalar_param(name).unwrap_or(*default));
                [s, s, s, s]
            }
            Sm3UniformExpr::Texture { .. }
            | Sm3UniformExpr::TextureParameter { .. }
            | Sm3UniformExpr::FlipBookTextureParameter { .. } => [0.0; 4],
            Sm3UniformExpr::Time => {
                let t = sanitize(time);
                [t, t, t, t]
            }
            Sm3UniformExpr::RealTime => {
                let t = sanitize(real_time);
                [t, t, t, t]
            }
            Sm3UniformExpr::Sine { input, is_cosine } => {
                let v = input.eval_vec4_bounded(params, time, real_time, next_depth);
                // UE3 FMaterialUniformExpressionSine evaluates sin/cos(2 * pi * x) (`UNVERIFIED`).
                let tau = std::f64::consts::TAU;
                if *is_cosine {
                    [
                        sanitize(ow_core::num::cos_f64(f64::from(v[0]) * tau) as f32),
                        sanitize(ow_core::num::cos_f64(f64::from(v[1]) * tau) as f32),
                        sanitize(ow_core::num::cos_f64(f64::from(v[2]) * tau) as f32),
                        sanitize(ow_core::num::cos_f64(f64::from(v[3]) * tau) as f32),
                    ]
                } else {
                    [
                        sanitize(ow_core::num::sin_f64(f64::from(v[0]) * tau) as f32),
                        sanitize(ow_core::num::sin_f64(f64::from(v[1]) * tau) as f32),
                        sanitize(ow_core::num::sin_f64(f64::from(v[2]) * tau) as f32),
                        sanitize(ow_core::num::sin_f64(f64::from(v[3]) * tau) as f32),
                    ]
                }
            }
            Sm3UniformExpr::Periodic(x) | Sm3UniformExpr::Frac(x) => {
                let v = x.eval_vec4_bounded(params, time, real_time, next_depth);
                map4(v, |c| c - c.floor())
            }
            Sm3UniformExpr::Floor(x) => {
                map4(x.eval_vec4_bounded(params, time, real_time, next_depth), f32::floor)
            }
            Sm3UniformExpr::Ceil(x) => {
                map4(x.eval_vec4_bounded(params, time, real_time, next_depth), f32::ceil)
            }
            Sm3UniformExpr::Abs(x) => {
                map4(x.eval_vec4_bounded(params, time, real_time, next_depth), f32::abs)
            }
            Sm3UniformExpr::Saturate(x) => map4(
                x.eval_vec4_bounded(params, time, real_time, next_depth),
                |c| c.clamp(0.0, 1.0),
            ),
            Sm3UniformExpr::Fmod(a, b) => {
                let va = a.eval_vec4_bounded(params, time, real_time, next_depth);
                let vb = b.eval_vec4_bounded(params, time, real_time, next_depth);
                let mut out = [0.0; 4];
                for i in 0..4 {
                    out[i] = if vb[i].abs() > 1e-8 {
                        sanitize(va[i] % vb[i])
                    } else {
                        0.0
                    };
                }
                out
            }
            Sm3UniformExpr::Max(a, b) => {
                let va = a.eval_vec4_bounded(params, time, real_time, next_depth);
                let vb = b.eval_vec4_bounded(params, time, real_time, next_depth);
                [
                    sanitize(va[0].max(vb[0])),
                    sanitize(va[1].max(vb[1])),
                    sanitize(va[2].max(vb[2])),
                    sanitize(va[3].max(vb[3])),
                ]
            }
            Sm3UniformExpr::Clamp { input, min, max } => {
                let vi = input.eval_vec4_bounded(params, time, real_time, next_depth);
                let vmin = min.eval_vec4_bounded(params, time, real_time, next_depth);
                let vmax = max.eval_vec4_bounded(params, time, real_time, next_depth);
                let mut out = [0.0; 4];
                for i in 0..4 {
                    let lo = vmin[i].min(vmax[i]);
                    let hi = vmin[i].max(vmax[i]);
                    out[i] = sanitize(vi[i].clamp(lo, hi));
                }
                out
            }
            Sm3UniformExpr::AppendVector {
                a,
                b,
                num_components_a,
            } => {
                let va = a.eval_vec4_bounded(params, time, real_time, next_depth);
                let vb = b.eval_vec4_bounded(params, time, real_time, next_depth);
                let na = (*num_components_a as usize).min(4);
                let mut out = [0.0; 4];
                for i in 0..4 {
                    out[i] = if i < na { va[i] } else { vb[i - na] };
                }
                out
            }
            Sm3UniformExpr::FoldedMath { a, b, op } => {
                let va = a.eval_vec4_bounded(params, time, real_time, next_depth);
                let vb = b.eval_vec4_bounded(params, time, real_time, next_depth);
                let mut out = [0.0; 4];
                for i in 0..4 {
                    out[i] = sanitize(match op {
                        Sm3FoldedMathOp::Add => va[i] + vb[i],
                        Sm3FoldedMathOp::Sub => va[i] - vb[i],
                        Sm3FoldedMathOp::Mul => va[i] * vb[i],
                        Sm3FoldedMathOp::Div => {
                            if vb[i].abs() > 1e-8 {
                                va[i] / vb[i]
                            } else {
                                0.0
                            }
                        }
                    });
                }
                out
            }
        }
    }

    /// Evaluates this uniform expression to its `.x` scalar component.
    pub fn eval_scalar(
        &self,
        params: &dyn Sm3UniformParamLookup,
        time: f32,
        real_time: f32,
    ) -> f32 {
        self.eval_vec4(params, time, real_time)[0]
    }
}

/// Parsed `FUniformExpressionSet` serialized inside a cooked `FMaterialShaderMap` (`UNVERIFIED`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Sm3UniformExpressionSet {
    pub pixel_vectors: Vec<Sm3UniformExpr>,
    pub pixel_scalars: Vec<Sm3UniformExpr>,
    pub textures_2d: Vec<Sm3UniformExpr>,
    pub textures_cube: Vec<Sm3UniformExpr>,
    pub vertex_vectors: Vec<Sm3UniformExpr>,
    pub vertex_scalars: Vec<Sm3UniformExpr>,
}

/// Cooked `FMaterialShaderMap` record linking a material's `BaseMaterialId` GUID and friendly name
/// to its compiled vertex and pixel shader IDs, static permutation parameters, and uniform
/// expression bindings.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialShaderMapEntry {
    pub base_material_id: [u8; 16],
    pub material_id: [u8; 16],
    pub friendly_name: String,
    pub material_shaders: Vec<MaterialShaderRef>,
    pub mesh_shader_maps: Vec<MeshMaterialShaderMapEntry>,
    pub static_params: Sm3StaticParameterSet,
    pub uniform_expressions: Sm3UniformExpressionSet,
}

/// Parsed index of a UE3 `Engine.ShaderCache` export (e.g. `RefShaderCache-PC-D3D-SM3.upk` or a
/// per-map `LocalShaderCache` export). Keeps a zero-copy `Arc<Package>` handle so tens of
/// thousands of shaders can be indexed in milliseconds without duplicating their bytecode.
pub struct RefShaderCacheIndex {
    package: Arc<Package>,
    pub platform: u8,
    pub shader_type_crcs: Vec<(String, u32)>,
    pub vertex_factory_crcs: Vec<(String, u32)>,
    pub shaders: Vec<CachedShaderEntry>,
    pub material_maps: Vec<MaterialShaderMapEntry>,
    shader_by_id: BTreeMap<[u8; 16], usize>,
    mat_maps_by_guid: BTreeMap<[u8; 16], Vec<usize>>,
    mat_maps_by_material_id: BTreeMap<[u8; 16], usize>,
}

impl RefShaderCacheIndex {
    /// Loads `path` via [`Package::load`] and parses its first `Engine.ShaderCache` export.
    pub fn load_upk(path: &Path) -> Result<Self, Sm3Error> {
        let pkg = Package::load(path)
            .map_err(|e| Sm3Error::CacheFormat(format!("failed to load {}: {e}", path.display())))?;
        Self::from_package(pkg)
    }

    /// Parses the first `Engine.ShaderCache` export found in `pkg`.
    pub fn from_package(pkg: Arc<Package>) -> Result<Self, Sm3Error> {
        let (export_idx_1based, export_offset, export_size) = pkg
            .exports
            .iter()
            .enumerate()
            .find_map(|(i, exp)| {
                let cls = pkg.path_of(exp.class).ok()?;
                if cls == "Engine.ShaderCache" || cls.ends_with(".ShaderCache") {
                    let off = usize::try_from(exp.offset).ok()?;
                    let sz = usize::try_from(exp.size).ok()?;
                    Some((i as i32 + 1, off, sz))
                } else {
                    None
                }
            })
            .ok_or_else(|| {
                Sm3Error::CacheFormat(format!("no Engine.ShaderCache export in {}", pkg.name))
            })?;

        let export_end = export_offset
            .checked_add(export_size)
            .ok_or_else(|| Sm3Error::CacheFormat("ShaderCache export bounds overflow".into()))?;
        if export_end > pkg.data.len() {
            return Err(Sm3Error::CacheFormat(
                "ShaderCache export exceeds package data".into(),
            ));
        }

        // Skip NetIndex (4 bytes) and any tagged UObject properties cleanly.
        let tagged = read_tagged(&pkg, export_idx_1based, 4, &NoArrayTyper)
            .map_err(|e| Sm3Error::CacheFormat(format!("ShaderCache tagged props: {e}")))?;

        let payload = &pkg.data[export_offset..export_end];
        let mut r = SliceReader::new(payload);
        r.skip(tagged.end)?;

        let platform = r.u8()?;
        // UE3 832/46 carries an extra 4-byte field (0 in BL2 PC SM3) before ShaderTypeCRCMap.
        let _header_extra = r.u32()?;

        let num_shader_types = r.u32()? as usize;
        if num_shader_types > MAX_SHADER_CACHE_ENTRIES {
            return Err(Sm3Error::CacheFormat(format!(
                "unreasonable ShaderTypeCRCMap count: {num_shader_types}"
            )));
        }
        let mut shader_type_crcs = Vec::with_capacity(num_shader_types.min(4096));
        for _ in 0..num_shader_types {
            let name = r.fname(&pkg.names)?;
            let crc = r.u32()?;
            shader_type_crcs.push((name, crc));
        }

        let num_shaders = r.u32()? as usize;
        if num_shaders > MAX_SHADER_CACHE_ENTRIES {
            return Err(Sm3Error::CacheFormat(format!(
                "unreasonable Shaders count: {num_shaders}"
            )));
        }
        let mut shaders = Vec::with_capacity(num_shaders.min(4096));
        let mut shader_by_id = BTreeMap::new();
        for _ in 0..num_shaders {
            let shader_type = r.fname(&pkg.names)?;
            let shader_id = r.guid()?;
            let skip_abs = r.u32()? as usize;
            let skip_rel = skip_abs.checked_sub(export_offset).ok_or_else(|| {
                Sm3Error::CacheFormat(format!(
                    "shader SkipOffset {skip_abs} precedes export offset {export_offset}"
                ))
            })?;
            if skip_rel < r.pos || skip_rel > payload.len() {
                return Err(Sm3Error::CacheFormat(format!(
                    "shader SkipOffset {skip_rel} out of bounds [{}..{}]",
                    r.pos,
                    payload.len()
                )));
            }
            let body = &payload[r.pos..skip_rel];
            if let Some((sh_plat, sh_freq, code_rel, code_len)) =
                locate_sm3_bytecode_in_fshader_body(body)
            {
                let bytecode_start = export_offset
                    .checked_add(r.pos)
                    .and_then(|o| o.checked_add(code_rel))
                    .ok_or_else(|| Sm3Error::CacheFormat("shader bytecode offset overflow".into()))?;
                let bytecode_end = bytecode_start
                    .checked_add(code_len)
                    .ok_or_else(|| Sm3Error::CacheFormat("shader bytecode length overflow".into()))?;
                if bytecode_end > pkg.data.len() {
                    return Err(Sm3Error::CacheFormat(format!(
                        "shader bytecode span {bytecode_start}..{bytecode_end} exceeds package size {}",
                        pkg.data.len()
                    )));
                }
                let idx = shaders.len();
                shader_by_id.insert(shader_id, idx);
                shaders.push(CachedShaderEntry {
                    shader_type,
                    shader_id,
                    platform: sh_plat,
                    frequency: sh_freq,
                    bytecode_start,
                    bytecode_len: code_len,
                });
            }
            r.pos = skip_rel;
        }

        // VertexFactoryTypeCRCMap
        let mut vertex_factory_crcs = Vec::new();
        let mut material_maps = Vec::new();
        let mut mat_maps_by_guid: BTreeMap<[u8; 16], Vec<usize>> = BTreeMap::new();
        let mut mat_maps_by_material_id: BTreeMap<[u8; 16], usize> = BTreeMap::new();

        if r.pos < payload.len() {
            let num_vf = r.u32()? as usize;
            if num_vf > MAX_SHADER_CACHE_ENTRIES {
                return Err(Sm3Error::CacheFormat(format!(
                    "unreasonable VertexFactoryCRCMap count: {num_vf}"
                )));
            }
            vertex_factory_crcs.reserve(num_vf.min(r.remaining() / 12));
            for _ in 0..num_vf {
                let name = r.fname(&pkg.names)?;
                let crc = r.u32()?;
                vertex_factory_crcs.push((name, crc));
            }

            let num_mats = r.u32()? as usize;
            if num_mats > MAX_SHADER_CACHE_ENTRIES {
                return Err(Sm3Error::CacheFormat(format!(
                    "unreasonable MaterialShaderMaps count: {num_mats}"
                )));
            }
            material_maps.reserve(num_mats.min(r.remaining() / 48));
            for _ in 0..num_mats {
                let static_params = parse_static_parameter_set(&mut r, &pkg.names)?;
                let base_material_id = static_params.base_material_id;
                let _engine_ver = r.u32()?;
                let _licensee_ver = r.u32()?;
                let _unk_ver = r.u32()?;
                let skip_abs = r.u32()? as usize;
                let skip_rel = skip_abs.checked_sub(export_offset).ok_or_else(|| {
                    Sm3Error::CacheFormat(format!(
                        "MaterialShaderMap SkipOffset {skip_abs} precedes export offset {export_offset}"
                    ))
                })?;
                if skip_rel < r.pos || skip_rel > payload.len() {
                    return Err(Sm3Error::CacheFormat(format!(
                        "MaterialShaderMap SkipOffset {skip_rel} out of bounds [{}..{}]",
                        r.pos,
                        payload.len()
                    )));
                }

                // Parse material-level shaders, mesh shader maps, material_id, and friendly_name.
                let n_mat_sh = r.u32()? as usize;
                if n_mat_sh > 65_536 {
                    return Err(Sm3Error::CacheFormat(format!(
                        "unreasonable material shader count: {n_mat_sh}"
                    )));
                }
                let mut material_shaders = Vec::with_capacity(n_mat_sh.min(r.remaining() / 32));
                for _ in 0..n_mat_sh {
                    let st = r.fname(&pkg.names)?;
                    let sid = r.guid()?;
                    let _st2 = r.fname(&pkg.names)?;
                    material_shaders.push(MaterialShaderRef {
                        shader_type: st,
                        shader_id: sid,
                    });
                }

                let n_mesh = r.u32()? as usize;
                if n_mesh > 4096 {
                    return Err(Sm3Error::CacheFormat(format!(
                        "unreasonable mesh shader map count: {n_mesh}"
                    )));
                }
                let mut mesh_shader_maps = Vec::with_capacity(n_mesh.min(r.remaining() / 12));
                for _ in 0..n_mesh {
                    let nm_sh = r.u32()? as usize;
                    if nm_sh > 65_536 {
                        return Err(Sm3Error::CacheFormat(format!(
                            "unreasonable mesh shader count: {nm_sh}"
                        )));
                    }
                    let mut mshaders = Vec::with_capacity(nm_sh.min(r.remaining() / 32));
                    for _ in 0..nm_sh {
                        let st = r.fname(&pkg.names)?;
                        let sid = r.guid()?;
                        let _st2 = r.fname(&pkg.names)?;
                        mshaders.push(MaterialShaderRef {
                            shader_type: st,
                            shader_id: sid,
                        });
                    }
                    let vf_type = r.fname(&pkg.names)?;
                    mesh_shader_maps.push(MeshMaterialShaderMapEntry {
                        vertex_factory_type: vf_type,
                        shaders: mshaders,
                    });
                }

                let material_id = r.guid()?;
                let friendly_name = r.fstring()?;

                // Parse trailing FStaticParameterSet + FUniformExpressionSet when present within skip_rel.
                let uniform_expressions = if r.pos < skip_rel {
                    let mut tail_r = SliceReader::new(&payload[r.pos..skip_rel]);
                    parse_material_shader_map_uniforms(&mut tail_r, &pkg.names).unwrap_or_default()
                } else {
                    Sm3UniformExpressionSet::default()
                };

                let map_idx = material_maps.len();
                mat_maps_by_guid
                    .entry(base_material_id)
                    .or_default()
                    .push(map_idx);
                mat_maps_by_material_id
                    .entry(material_id)
                    .or_insert(map_idx);
                material_maps.push(MaterialShaderMapEntry {
                    base_material_id,
                    material_id,
                    friendly_name,
                    material_shaders,
                    mesh_shader_maps,
                    static_params,
                    uniform_expressions,
                });

                r.pos = skip_rel;
            }
        }

        Ok(Self {
            package: pkg,
            platform,
            shader_type_crcs,
            vertex_factory_crcs,
            shaders,
            material_maps,
            shader_by_id,
            mat_maps_by_guid,
            mat_maps_by_material_id,
        })
    }

    /// Returns the raw D3D9 SM3 bytecode slice for `entry` (bounds-checked).
    pub fn shader_bytecode(&self, entry: &CachedShaderEntry) -> &[u8] {
        entry
            .bytecode_start
            .checked_add(entry.bytecode_len)
            .and_then(|end| self.package.data.get(entry.bytecode_start..end))
            .unwrap_or(&[])
    }

    /// Looks up a shader entry by its 16-byte `FShaderId` GUID.
    pub fn find_shader_by_id(&self, id: &[u8; 16]) -> Option<&CachedShaderEntry> {
        let &idx = self.shader_by_id.get(id)?;
        self.shaders.get(idx)
    }

    /// Looks up the exact `FMaterialShaderMap` matching a material resource's `MaterialId` GUID.
    pub fn find_material_map_by_material_id(
        &self,
        material_id: &[u8; 16],
    ) -> Option<&MaterialShaderMapEntry> {
        let &idx = self.mat_maps_by_material_id.get(material_id)?;
        self.material_maps.get(idx)
    }

    /// Looks up all `FMaterialShaderMap` variants matching a material's `BaseMaterialId` GUID.
    pub fn find_material_maps_by_guid(&self, guid: &[u8; 16]) -> Vec<&MaterialShaderMapEntry> {
        self.mat_maps_by_guid
            .get(guid)
            .map(|indices| {
                indices
                    .iter()
                    .filter_map(|&i| self.material_maps.get(i))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Finds all `FMaterialShaderMap` entries whose `friendly_name` contains `needle`
    /// (case-insensitive ASCII).
    pub fn find_material_maps_by_name_contains(&self, needle: &str) -> Vec<&MaterialShaderMapEntry> {
        let lower = needle.to_ascii_lowercase();
        self.material_maps
            .iter()
            .filter(|m| m.friendly_name.to_ascii_lowercase().contains(&lower))
            .collect()
    }

    /// Finds the first `FMaterialShaderMap` whose `friendly_name` matches `name` exactly
    /// (case-insensitive ASCII), preferring entries with a requested `vertex_factory` when given.
    pub fn find_material_map_by_exact_name(
        &self,
        name: &str,
        preferred_vf: Option<&str>,
    ) -> Option<&MaterialShaderMapEntry> {
        let mut fallback = None;
        for m in &self.material_maps {
            if !m.friendly_name.eq_ignore_ascii_case(name) {
                continue;
            }
            if let Some(vf) = preferred_vf {
                if m.mesh_shader_maps
                    .iter()
                    .any(|mm| mm.vertex_factory_type == vf)
                {
                    return Some(m);
                }
                if fallback.is_none() {
                    fallback = Some(m);
                }
            } else {
                return Some(m);
            }
        }
        fallback
    }

    /// Finds the best single-layer `TMR:<Map>.<Terrain>:<tmat_short>` `FTerrainVertexFactory`
    /// shader map whose suffix after the final `:` equals `tmat_short` (or `mat_short`),
    /// preferring entries with baked `LightMapTexture` shaders and the fewest non-weightmap 2D
    /// textures (`UNVERIFIED` against live `Borderlands2.exe`).
    pub fn find_terrain_tmr_material_map(
        &self,
        mat_short: Option<&str>,
        tmat_short: Option<&str>,
    ) -> Option<&MaterialShaderMapEntry> {
        let target_suffix = tmat_short
            .filter(|s| !s.is_empty())
            .or_else(|| mat_short.filter(|s| !s.is_empty()))?;
        let mut best: Option<(bool, usize, &MaterialShaderMapEntry)> = None;
        for m in &self.material_maps {
            if !m.friendly_name.starts_with("TMR:") {
                continue;
            }
            let Some((_, suffix)) = m.friendly_name.rsplit_once(':') else {
                continue;
            };
            if !suffix.eq_ignore_ascii_case(target_suffix) {
                continue;
            }
            let Some(terrain_vf) = m
                .mesh_shader_maps
                .iter()
                .find(|mm| mm.vertex_factory_type == "FTerrainVertexFactory")
            else {
                continue;
            };
            let has_lm = terrain_vf.shaders.iter().any(|s| {
                s.shader_type
                    == "TBasePassPixelShaderFDirectionalLightMapTexturePolicySkyLight"
                    || s.shader_type
                        == "TBasePassPixelShaderFSimpleLightMapTexturePolicySkyLight"
            });
            let tex_cnt = m.uniform_expressions.textures_2d.len();
            let better = match best {
                None => true,
                Some((best_lm, best_cnt, _)) => {
                    (has_lm && !best_lm) || (has_lm == best_lm && tex_cnt < best_cnt)
                }
            };
            if better {
                best = Some((has_lm, tex_cnt, m));
            }
        }
        best.map(|(_, _, m)| m)
    }

    /// Finds the best matching `FMaterialShaderMap` for a terrain layer given its material short
    /// name (e.g. `"Mat_SolidSnow2"`) and optional `TerrainMaterial` short name (e.g.
    /// `"TMat_SolidSnow2"`).
    ///
    /// Lookup priority (`UNVERIFIED` against live `Borderlands2.exe`):
    /// 1. Direct exact non-`TMR:` material map matching `mat_short` (prefers
    ///    `FTerrainVertexFactory`, else `FLocalVertexFactory`) because its `FUniformExpressionSet`
    ///    binds the layer's exact cooked/named textures without composite weightmap indirection.
    /// 2. Single-layer `TMR:<Map>.<Terrain>:<tmat_short>` `FTerrainVertexFactory` map whose suffix
    ///    after the final `:` equals `tmat_short` (or `mat_short`), preferring `LightMapTexture`
    ///    maps with the smallest `textures_2d` count.
    pub fn find_terrain_material_map(
        &self,
        mat_short: Option<&str>,
        tmat_short: Option<&str>,
    ) -> Option<&MaterialShaderMapEntry> {
        if let Some(ms) = mat_short
            && !ms.is_empty()
            && let Some(direct) =
                self.find_material_map_by_exact_name(ms, Some("FTerrainVertexFactory"))
        {
            return Some(direct);
        }
        self.find_terrain_tmr_material_map(mat_short, tmat_short)
    }

    /// Returns all `FMaterialShaderMap` entries containing a mesh shader map for `vf_type`.
    pub fn find_material_maps_for_vertex_factory(
        &self,
        vf_type: &str,
    ) -> Vec<&MaterialShaderMapEntry> {
        self.material_maps
            .iter()
            .filter(|m| {
                m.mesh_shader_maps
                    .iter()
                    .any(|mm| mm.vertex_factory_type == vf_type)
            })
            .collect()
    }

    /// Compiles a cached shader entry directly to WGSL + reflection metadata.
    pub fn compile_entry(&self, entry: &CachedShaderEntry) -> Result<CompiledSm3Shader, Sm3Error> {
        compile_sm3_to_wgsl(self.shader_bytecode(entry))
    }

    /// Returns all unique `(shader_type, &CachedShaderEntry)` referenced by a material shader map.
    pub fn shaders_for_material<'a>(
        &'a self,
        map: &MaterialShaderMapEntry,
    ) -> Vec<&'a CachedShaderEntry> {
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        for s in &map.material_shaders {
            if seen.insert(s.shader_id)
                && let Some(e) = self.find_shader_by_id(&s.shader_id)
            {
                out.push(e);
            }
        }
        for mesh in &map.mesh_shader_maps {
            for s in &mesh.shaders {
                if seen.insert(s.shader_id)
                    && let Some(e) = self.find_shader_by_id(&s.shader_id)
                {
                    out.push(e);
                }
            }
        }
        out
    }
}

/// Parses an `FStaticParameterSet` (16-byte `BaseMaterialId` + 4 typed parameter arrays).
fn parse_static_parameter_set(
    r: &mut SliceReader<'_>,
    names: &[String],
) -> Result<Sm3StaticParameterSet, Sm3Error> {
    let base_material_id = r.guid()?;
    // 1. StaticSwitchParameters: FName(8) + bValue(4) + bOverride(4) + ExpressionGUID(16) = 32B
    let sw_count = r.u32()? as usize;
    if sw_count > 4096 {
        return Err(Sm3Error::CacheFormat(format!(
            "unreasonable StaticSwitchParameters count: {sw_count}"
        )));
    }
    let mut switches = Vec::with_capacity(sw_count.min(r.remaining() / 32));
    for _ in 0..sw_count {
        let name = r.fname(names)?;
        let value = r.u32()? != 0;
        let is_override = r.u32()? != 0;
        let _guid = r.guid()?;
        switches.push(Sm3StaticSwitchParam {
            name,
            value,
            is_override,
        });
    }
    // 2. StaticComponentMaskParameters: FName(8) + R/G/B/A(16) + bOverride(4) + GUID(16) = 44B
    let mask_count = r.u32()? as usize;
    if mask_count > 4096 {
        return Err(Sm3Error::CacheFormat(format!(
            "unreasonable StaticComponentMaskParameters count: {mask_count}"
        )));
    }
    let mut component_masks = Vec::with_capacity(mask_count.min(r.remaining() / 44));
    for _ in 0..mask_count {
        let name = r.fname(names)?;
        let mr = r.u32()? != 0;
        let mg = r.u32()? != 0;
        let mb = r.u32()? != 0;
        let ma = r.u32()? != 0;
        let is_override = r.u32()? != 0;
        let _guid = r.guid()?;
        component_masks.push(Sm3StaticMaskParam {
            name,
            r: mr,
            g: mg,
            b: mb,
            a: ma,
            is_override,
        });
    }
    // 3. NormalParameters (29B), 4. TerrainLayerWeightParameters (32B)
    for stride in [29usize, 32] {
        let count = r.u32()? as usize;
        if count > 4096 {
            return Err(Sm3Error::CacheFormat(format!(
                "unreasonable StaticParameterSet array count: {count}"
            )));
        }
        let skip = count
            .checked_mul(stride)
            .ok_or_else(|| Sm3Error::CacheFormat("StaticParameterSet byte overflow".into()))?;
        r.skip(skip)?;
    }
    Ok(Sm3StaticParameterSet {
        base_material_id,
        switches,
        component_masks,
    })
}

const MAX_UNIFORM_EXPR_DEPTH: usize = 64;

fn parse_uniform_expr(
    r: &mut SliceReader<'_>,
    names: &[String],
    depth: usize,
) -> Result<Sm3UniformExpr, Sm3Error> {
    if depth >= MAX_UNIFORM_EXPR_DEPTH {
        return Err(Sm3Error::CacheFormat(
            "FMaterialUniformExpression recursion limit exceeded".into(),
        ));
    }
    let ty = r.fname(names)?;
    match ty.as_str() {
        "FMaterialUniformExpressionConstant" => {
            let value = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            let value_type = r.u8()?;
            Ok(Sm3UniformExpr::Constant { value, value_type })
        }
        "FMaterialUniformExpressionVectorParameter" => {
            let name = r.fname(names)?;
            let default = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
            Ok(Sm3UniformExpr::VectorParameter { name, default })
        }
        "FMaterialUniformExpressionScalarParameter" => {
            let name = r.fname(names)?;
            let default = r.f32()?;
            Ok(Sm3UniformExpr::ScalarParameter { name, default })
        }
        "FMaterialUniformExpressionTexture" => {
            let texture_index = r.i32()?;
            Ok(Sm3UniformExpr::Texture { texture_index })
        }
        "FMaterialUniformExpressionTextureParameter" => {
            let name = r.fname(names)?;
            let texture_index = r.i32()?;
            Ok(Sm3UniformExpr::TextureParameter {
                name,
                texture_index,
            })
        }
        "FMaterialUniformExpressionFlipBookTextureParameter" => {
            let texture_index = r.i32()?;
            Ok(Sm3UniformExpr::FlipBookTextureParameter { texture_index })
        }
        "FMaterialUniformExpressionTime" => Ok(Sm3UniformExpr::Time),
        "FMaterialUniformExpressionRealTime" => Ok(Sm3UniformExpr::RealTime),
        "FMaterialUniformExpressionSine" => {
            let input = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let is_cosine = r.u32()? != 0;
            Ok(Sm3UniformExpr::Sine { input, is_cosine })
        }
        "FMaterialUniformExpressionPeriodic" => Ok(Sm3UniformExpr::Periodic(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionFrac" => Ok(Sm3UniformExpr::Frac(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionFloor" => Ok(Sm3UniformExpr::Floor(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionCeil" => Ok(Sm3UniformExpr::Ceil(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionAbs" => Ok(Sm3UniformExpr::Abs(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionSaturate" => Ok(Sm3UniformExpr::Saturate(Box::new(
            parse_uniform_expr(r, names, depth + 1)?,
        ))),
        "FMaterialUniformExpressionFmod" => {
            let a = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let b = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            Ok(Sm3UniformExpr::Fmod(a, b))
        }
        "FMaterialUniformExpressionMax" => {
            let a = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let b = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            Ok(Sm3UniformExpr::Max(a, b))
        }
        "FMaterialUniformExpressionClamp" => {
            let input = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let min = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let max = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            Ok(Sm3UniformExpr::Clamp { input, min, max })
        }
        "FMaterialUniformExpressionAppendVector" => {
            let a = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let b = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let num_components_a = r.u32()?;
            Ok(Sm3UniformExpr::AppendVector {
                a,
                b,
                num_components_a,
            })
        }
        "FMaterialUniformExpressionFoldedMath" => {
            let a = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let b = Box::new(parse_uniform_expr(r, names, depth + 1)?);
            let op_raw = r.u8()?;
            let op = Sm3FoldedMathOp::from_u8(op_raw).ok_or_else(|| {
                Sm3Error::CacheFormat(format!("unknown FoldedMath op {op_raw}"))
            })?;
            Ok(Sm3UniformExpr::FoldedMath { a, b, op })
        }
        other => Err(Sm3Error::CacheFormat(format!(
            "unsupported FMaterialUniformExpression type: {other}"
        ))),
    }
}

fn parse_uniform_expr_array(
    r: &mut SliceReader<'_>,
    names: &[String],
) -> Result<Vec<Sm3UniformExpr>, Sm3Error> {
    let count = r.u32()? as usize;
    if count > 1024 {
        return Err(Sm3Error::CacheFormat(format!(
            "unreasonable UniformExpression array count: {count}"
        )));
    }
    let mut out = Vec::with_capacity(count.min(r.remaining() / 8));
    for _ in 0..count {
        out.push(parse_uniform_expr(r, names, 0)?);
    }
    Ok(out)
}

fn parse_material_shader_map_uniforms(
    r: &mut SliceReader<'_>,
    names: &[String],
) -> Result<Sm3UniformExpressionSet, Sm3Error> {
    // Trailing FStaticParameterSet followed by the 6 FUniformExpressionSet arrays.
    let _static_params = parse_static_parameter_set(r, names)?;
    let pixel_vectors = parse_uniform_expr_array(r, names)?;
    let pixel_scalars = parse_uniform_expr_array(r, names)?;
    let textures_2d = parse_uniform_expr_array(r, names)?;
    let textures_cube = parse_uniform_expr_array(r, names)?;
    let vertex_vectors = parse_uniform_expr_array(r, names)?;
    let vertex_scalars = parse_uniform_expr_array(r, names)?;
    Ok(Sm3UniformExpressionSet {
        pixel_vectors,
        pixel_scalars,
        textures_2d,
        textures_cube,
        vertex_vectors,
        vertex_scalars,
    })
}

/// One cooked global shader entry from `GlobalShaderCache-PC-D3D-SM3.bin`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalShaderEntry {
    pub shader_type: String,
    pub shader_id: [u8; 16],
    pub platform: u8,
    pub frequency: u8,
    pub bytecode: Vec<u8>,
}

/// Parsed contents of `GlobalShaderCache-PC-D3D-SM3.bin` (`FHeightFog*`, `FEdgeDetection*`,
/// `FUberPostProcess*`, `FShadowDepth*`, `FGFx*`, `FBink*`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GlobalShaderCache {
    pub engine_version: u32,
    pub licensee_version: u16,
    pub platform: u8,
    pub shader_type_crcs: Vec<(String, u32)>,
    pub shaders: Vec<GlobalShaderEntry>,
}

impl GlobalShaderCache {
    /// Reads and parses `GlobalShaderCache-PC-D3D-SM3.bin` from disk.
    pub fn load_file(path: &Path) -> Result<Self, Sm3Error> {
        const MAX_GLOBAL_SHADER_CACHE_BYTES: u64 = 64 * 1024 * 1024;
        let meta = std::fs::metadata(path).map_err(|e| {
            Sm3Error::CacheFormat(format!("failed to stat {}: {e}", path.display()))
        })?;
        if !meta.is_file() || meta.len() > MAX_GLOBAL_SHADER_CACHE_BYTES {
            return Err(Sm3Error::CacheFormat(format!(
                "refusing GlobalShaderCache {} ({} bytes exceeds cap)",
                path.display(),
                meta.len()
            )));
        }
        let raw = std::fs::read(path)
            .map_err(|e| Sm3Error::CacheFormat(format!("failed to read {}: {e}", path.display())))?;
        Self::parse(&raw)
    }

    /// Parses raw bytes of a UE3 `GlobalShaderCache-PC-D3D-SM3.bin` file.
    pub fn parse(raw: &[u8]) -> Result<Self, Sm3Error> {
        let mut r = SliceReader::new(raw);
        r.require(17)?;
        if &raw[0..4] != b"BMSG" {
            return Err(Sm3Error::CacheFormat("invalid GlobalShaderCache magic".into()));
        }
        r.pos = 4;
        let engine_version = r.u32()?;
        let lic_word = r.u32()?;
        let licensee_version = (lic_word & 0xFFFF) as u16;
        let platform = r.u8()?;

        let num_types = r.u32()? as usize;
        if num_types > MAX_SHADER_CACHE_ENTRIES {
            return Err(Sm3Error::CacheFormat(format!(
                "unreasonable GlobalShaderCache type count: {num_types}"
            )));
        }
        let mut shader_type_crcs = Vec::with_capacity(num_types.min(r.remaining() / 8));
        for _ in 0..num_types {
            let name = r.fstring()?;
            let crc = r.u32()?;
            shader_type_crcs.push((name, crc));
        }

        let num_shaders = r.u32()? as usize;
        if num_shaders > MAX_SHADER_CACHE_ENTRIES {
            return Err(Sm3Error::CacheFormat(format!(
                "unreasonable GlobalShaderCache shader count: {num_shaders}"
            )));
        }
        let mut shaders = Vec::with_capacity(num_shaders.min(r.remaining() / 24));
        for _ in 0..num_shaders {
            let shader_type = r.fstring()?;
            let shader_id = r.guid()?;
            let skip_off = r.u32()? as usize;
            if skip_off < r.pos || skip_off > raw.len() {
                return Err(Sm3Error::CacheFormat(format!(
                    "GlobalShaderCache SkipOffset {skip_off} out of bounds [{}..{}]",
                    r.pos,
                    raw.len()
                )));
            }
            let body = &raw[r.pos..skip_off];
            if let Some((sh_plat, sh_freq, code_rel, code_len)) =
                locate_sm3_bytecode_in_fshader_body(body)
            {
                shaders.push(GlobalShaderEntry {
                    shader_type,
                    shader_id,
                    platform: sh_plat,
                    frequency: sh_freq,
                    bytecode: body[code_rel..code_rel + code_len].to_vec(),
                });
            }
            r.pos = skip_off;
        }

        Ok(Self {
            engine_version,
            licensee_version,
            platform,
            shader_type_crcs,
            shaders,
        })
    }

    /// Finds all global shaders whose type name contains `needle` (case-insensitive ASCII).
    pub fn find_by_name_contains(&self, needle: &str) -> Vec<&GlobalShaderEntry> {
        let lower = needle.to_ascii_lowercase();
        self.shaders
            .iter()
            .filter(|s| s.shader_type.to_ascii_lowercase().contains(&lower))
            .collect()
    }
}

/// Extracted `BaseMaterialId` GUID and basic metadata from an `Engine.Material` export in a map
/// UPK package (`Glacial_P.upk`, `SouthernShelf_P.upk`, `Sanctuary_P.upk`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapMaterialRef {
    pub export_index: i32,
    pub name: String,
    pub path: String,
    pub base_material_id: [u8; 16],
    pub num_user_tex_coords: u32,
    pub referenced_texture_count: u32,
}

struct NoArrayTyper;

impl ArrayTyper for NoArrayTyper {
    fn element(&self, _scope: &ArrayScope<'_>, _name: &str) -> Option<ElementType> {
        None
    }
}

/// Extracts every `Engine.Material` export's `BaseMaterialId` GUID from `pkg` by walking tagged
/// properties (`ow_package::props::read_tagged`) and parsing the trailing `FMaterial` header
/// (`CompileErrors`, `TextureDependencyLengthMap`, `MaxTextureDependencyLength`, `Id`).
pub fn extract_package_material_guids(pkg: &Package) -> Vec<MapMaterialRef> {
    let mut out = Vec::new();
    for (i, exp) in pkg.exports.iter().enumerate() {
        let Ok(cls) = pkg.path_of(exp.class) else {
            continue;
        };
        if cls != "Engine.Material" {
            continue;
        }
        let export_index = i as i32 + 1;
        let Ok(tagged) = read_tagged(pkg, export_index, 4, &NoArrayTyper) else {
            continue;
        };
        let Ok(start) = usize::try_from(exp.offset) else {
            continue;
        };
        let Ok(size) = usize::try_from(exp.size) else {
            continue;
        };
        let Some(tail_start) = start.checked_add(tagged.end) else {
            continue;
        };
        let Some(tail_end) = start.checked_add(size) else {
            continue;
        };
        if tagged.end > size {
            continue;
        }
        let Some(tail) = pkg.data.get(tail_start..tail_end) else {
            continue;
        };
        let mut r = SliceReader::new(tail);
        // CompileErrors: TArray<FString>
        let Ok(err_cnt) = r.u32() else { continue };
        if err_cnt > 1024 {
            continue;
        }
        let mut ok = true;
        for _ in 0..err_cnt {
            if r.fstring().is_err() {
                ok = false;
                break;
            }
        }
        if !ok {
            continue;
        }
        // TextureDependencyLengthMap: TMap<UTexture*, i32>
        let Ok(dep_cnt) = r.u32() else { continue };
        if dep_cnt > 4096 || r.skip((dep_cnt as usize) * 8).is_err() {
            continue;
        }
        // MaxTextureDependencyLength: i32
        if r.i32().is_err() {
            continue;
        }
        let Ok(base_material_id) = r.guid() else {
            continue;
        };
        let num_user_tex_coords = r.u32().unwrap_or(0);
        let referenced_texture_count = r.u32().unwrap_or(0);
        let path = pkg
            .path_of(export_index)
            .unwrap_or_else(|_| exp.name.clone());
        out.push(MapMaterialRef {
            export_index,
            name: exp.name.clone(),
            path,
            base_material_id,
            num_user_tex_coords,
            referenced_texture_count,
        });
    }
    out
}

// ============================================================================
// Part 4: Versioned Binary Disk Cache (`OWSM3W01`)
// ============================================================================

fn fnv1a_64_update(mut hash: u64, bytes: &[u8]) -> u64 {
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(FNV1A_PRIME);
    }
    hash
}

/// Emitter semantics revision mixed into [`sm3_bytecode_cache_key`] so disk-cached WGSL blobs
/// automatically invalidate when instruction lowering changes (preserving `SM3_DISK_CACHE_MAGIC`).
const SM3_EMITTER_REVISION: &[u8] = b"ow_sm3_emit_v3";

/// Deterministic 64-bit cache key derived from raw SM3 bytecode and emitter revision.
pub fn sm3_bytecode_cache_key(bytecode: &[u8]) -> u64 {
    let h = fnv1a_64_update(FNV1A_OFFSET_BASIS, SM3_DISK_CACHE_MAGIC);
    let h = fnv1a_64_update(h, SM3_EMITTER_REVISION);
    fnv1a_64_update(h, bytecode)
}

/// Encodes a [`CompiledSm3Shader`] into the versioned, checksummed `OWSM3W01` binary format.
pub fn encode_compiled_shader_blob(shader: &CompiledSm3Shader) -> Vec<u8> {
    let mut payload = Vec::with_capacity(shader.wgsl.len() + 256);
    let push_u8 = |buf: &mut Vec<u8>, v: u8| buf.push(v);
    let push_u16 = |buf: &mut Vec<u8>, v: u16| buf.extend_from_slice(&v.to_le_bytes());
    let push_u32 = |buf: &mut Vec<u8>, v: u32| buf.extend_from_slice(&v.to_le_bytes());
    let push_str = |buf: &mut Vec<u8>, s: &str| {
        buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    };

    push_u8(
        &mut payload,
        match shader.stage {
            Sm3Stage::Vertex => 0,
            Sm3Stage::Fragment => 1,
        },
    );
    push_u8(&mut payload, u8::from(shader.uses_relative_const));
    push_u32(&mut payload, shader.const_buffer_len);
    push_u32(&mut payload, shader.instruction_count);
    push_str(&mut payload, &shader.wgsl);

    push_u32(&mut payload, shader.inputs.len() as u32);
    for inp in &shader.inputs {
        push_u8(&mut payload, inp.semantic.to_u8());
        push_u8(&mut payload, inp.usage_index);
        push_u16(&mut payload, inp.reg);
        push_u8(&mut payload, inp.write_mask);
        match inp.wgsl_location {
            Some(loc) => {
                push_u8(&mut payload, 1);
                push_u32(&mut payload, loc);
            }
            None => {
                push_u8(&mut payload, 0);
                push_u32(&mut payload, 0);
            }
        }
    }

    push_u32(&mut payload, shader.outputs.len() as u32);
    for out in &shader.outputs {
        push_u8(&mut payload, out.semantic.to_u8());
        push_u8(&mut payload, out.usage_index);
        push_u16(&mut payload, out.reg);
        push_u8(&mut payload, u8::from(out.is_builtin_position));
        push_u8(&mut payload, u8::from(out.is_builtin_depth));
        match out.wgsl_location {
            Some(loc) => {
                push_u8(&mut payload, 1);
                push_u32(&mut payload, loc);
            }
            None => {
                push_u8(&mut payload, 0);
                push_u32(&mut payload, 0);
            }
        }
    }

    push_u32(&mut payload, shader.const_slots_used.len() as u32);
    for &slot in &shader.const_slots_used {
        push_u16(&mut payload, slot);
    }

    push_u32(&mut payload, shader.inline_defs.len() as u32);
    for &(slot, vals) in &shader.inline_defs {
        push_u16(&mut payload, slot);
        for v in vals {
            push_u32(&mut payload, v.to_bits());
        }
    }

    push_u32(&mut payload, shader.samplers_used.len() as u32);
    for smp in &shader.samplers_used {
        push_u16(&mut payload, smp.slot);
        push_u8(&mut payload, smp.dim.to_u8());
        push_u32(&mut payload, smp.texture_binding);
        push_u32(&mut payload, smp.sampler_binding);
    }

    push_u32(&mut payload, shader.bool_regs_used.len() as u32);
    for &b in &shader.bool_regs_used {
        push_u16(&mut payload, b);
    }

    push_u32(&mut payload, shader.int_regs_used.len() as u32);
    for &i in &shader.int_regs_used {
        push_u16(&mut payload, i);
    }

    push_u32(&mut payload, shader.param_map.len() as u32);
    for p in &shader.param_map {
        push_str(&mut payload, &p.name);
        push_u8(&mut payload, p.reg_set.to_u8());
        push_u16(&mut payload, p.base_index);
        push_u16(&mut payload, p.num_registers);
    }

    let checksum = fnv1a_64_update(FNV1A_OFFSET_BASIS, &payload);
    let mut out = Vec::with_capacity(20 + payload.len());
    out.extend_from_slice(SM3_DISK_CACHE_MAGIC);
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&checksum.to_le_bytes());
    out.extend_from_slice(&payload);
    out
}

/// Decodes and checksum-verifies an `OWSM3W01` binary blob. Returns `None` on any corruption,
/// truncation, bad magic, or checksum mismatch.
pub fn decode_compiled_shader_blob(raw: &[u8]) -> Option<CompiledSm3Shader> {
    if raw.len() < 20 || raw.len() > MAX_DISK_CACHE_BLOB_BYTES {
        return None;
    }
    if &raw[0..8] != SM3_DISK_CACHE_MAGIC {
        return None;
    }
    let payload_len = u32::from_le_bytes(raw[8..12].try_into().ok()?) as usize;
    let stored_checksum = u64::from_le_bytes(raw[12..20].try_into().ok()?);
    if raw.len() != 20usize.checked_add(payload_len)? {
        return None;
    }
    let payload = &raw[20..];
    if fnv1a_64_update(FNV1A_OFFSET_BASIS, payload) != stored_checksum {
        return None;
    }

    let mut pos = 0usize;
    let take_u8 = |p: &mut usize| -> Option<u8> {
        let v = *payload.get(*p)?;
        *p += 1;
        Some(v)
    };
    let take_u16 = |p: &mut usize| -> Option<u16> {
        let s = payload.get(*p..(*p).checked_add(2)?)?;
        *p += 2;
        Some(u16::from_le_bytes([s[0], s[1]]))
    };
    let take_u32 = |p: &mut usize| -> Option<u32> {
        let s = payload.get(*p..(*p).checked_add(4)?)?;
        *p += 4;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    };
    let take_str = |p: &mut usize| -> Option<String> {
        let len = take_u32(p)? as usize;
        let end = (*p).checked_add(len)?;
        let s = std::str::from_utf8(payload.get(*p..end)?).ok()?;
        *p = end;
        Some(s.to_string())
    };

    let stage = match take_u8(&mut pos)? {
        0 => Sm3Stage::Vertex,
        1 => Sm3Stage::Fragment,
        _ => return None,
    };
    let uses_relative_const = match take_u8(&mut pos)? {
        0 => false,
        1 => true,
        _ => return None,
    };
    let const_buffer_len = take_u32(&mut pos)?;
    if const_buffer_len > MAX_CONST_ARRAY_LEN {
        return None;
    }
    let instruction_count = take_u32(&mut pos)?;
    let wgsl = take_str(&mut pos)?;

    let in_cnt = take_u32(&mut pos)? as usize;
    if in_cnt > 128 {
        return None;
    }
    let mut inputs = Vec::with_capacity(in_cnt.min(payload.len().saturating_sub(pos) / 10));
    for _ in 0..in_cnt {
        let semantic = Sm3Semantic::from_u8(take_u8(&mut pos)?);
        let usage_index = take_u8(&mut pos)?;
        let reg = take_u16(&mut pos)?;
        let write_mask = take_u8(&mut pos)?;
        let has_loc = take_u8(&mut pos)?;
        let loc_val = take_u32(&mut pos)?;
        inputs.push(Sm3InputSemantic {
            semantic,
            usage_index,
            reg,
            write_mask,
            wgsl_location: if has_loc != 0 { Some(loc_val) } else { None },
        });
    }

    let out_cnt = take_u32(&mut pos)? as usize;
    if out_cnt > 128 {
        return None;
    }
    let mut outputs = Vec::with_capacity(out_cnt.min(payload.len().saturating_sub(pos) / 11));
    for _ in 0..out_cnt {
        let semantic = Sm3Semantic::from_u8(take_u8(&mut pos)?);
        let usage_index = take_u8(&mut pos)?;
        let reg = take_u16(&mut pos)?;
        let is_builtin_position = take_u8(&mut pos)? != 0;
        let is_builtin_depth = take_u8(&mut pos)? != 0;
        let has_loc = take_u8(&mut pos)?;
        let loc_val = take_u32(&mut pos)?;
        outputs.push(Sm3OutputSemantic {
            semantic,
            usage_index,
            reg,
            is_builtin_position,
            is_builtin_depth,
            wgsl_location: if has_loc != 0 { Some(loc_val) } else { None },
        });
    }

    let c_cnt = take_u32(&mut pos)? as usize;
    if c_cnt > MAX_CONST_ARRAY_LEN as usize {
        return None;
    }
    let mut const_slots_used = Vec::with_capacity(c_cnt.min(payload.len().saturating_sub(pos) / 2));
    for _ in 0..c_cnt {
        const_slots_used.push(take_u16(&mut pos)?);
    }

    let def_cnt = take_u32(&mut pos)? as usize;
    if def_cnt > MAX_CONST_ARRAY_LEN as usize {
        return None;
    }
    let mut inline_defs = Vec::with_capacity(def_cnt.min(payload.len().saturating_sub(pos) / 18));
    for _ in 0..def_cnt {
        let slot = take_u16(&mut pos)?;
        let vals = [
            f32::from_bits(take_u32(&mut pos)?),
            f32::from_bits(take_u32(&mut pos)?),
            f32::from_bits(take_u32(&mut pos)?),
            f32::from_bits(take_u32(&mut pos)?),
        ];
        inline_defs.push((slot, vals));
    }

    let smp_cnt = take_u32(&mut pos)? as usize;
    if smp_cnt > 64 {
        return None;
    }
    let mut samplers_used = Vec::with_capacity(smp_cnt.min(payload.len().saturating_sub(pos) / 11));
    for _ in 0..smp_cnt {
        let slot = take_u16(&mut pos)?;
        let dim = Sm3SamplerDim::from_u8(take_u8(&mut pos)?)?;
        let texture_binding = take_u32(&mut pos)?;
        let sampler_binding = take_u32(&mut pos)?;
        let expected_tex = u32::from(slot).checked_mul(2)?;
        let expected_smp = expected_tex.checked_add(1)?;
        if texture_binding != expected_tex || sampler_binding != expected_smp {
            return None;
        }
        samplers_used.push(Sm3SamplerDecl {
            slot,
            dim,
            texture_binding,
            sampler_binding,
        });
    }

    let b_cnt = take_u32(&mut pos)? as usize;
    if b_cnt > 64 {
        return None;
    }
    let mut bool_regs_used = Vec::with_capacity(b_cnt.min(payload.len().saturating_sub(pos) / 2));
    for _ in 0..b_cnt {
        bool_regs_used.push(take_u16(&mut pos)?);
    }

    let i_cnt = take_u32(&mut pos)? as usize;
    if i_cnt > 64 {
        return None;
    }
    let mut int_regs_used = Vec::with_capacity(i_cnt.min(payload.len().saturating_sub(pos) / 2));
    for _ in 0..i_cnt {
        int_regs_used.push(take_u16(&mut pos)?);
    }

    let p_cnt = take_u32(&mut pos)? as usize;
    if p_cnt > 4096 {
        return None;
    }
    let mut param_map = Vec::with_capacity(p_cnt.min(payload.len().saturating_sub(pos) / 9));
    for _ in 0..p_cnt {
        let name = take_str(&mut pos)?;
        let reg_set = Sm3ParamRegSet::from_u8(take_u8(&mut pos)?)?;
        let base_index = take_u16(&mut pos)?;
        let num_registers = take_u16(&mut pos)?;
        param_map.push(Sm3ParamBinding {
            name,
            reg_set,
            base_index,
            num_registers,
        });
    }

    if pos != payload.len() {
        return None;
    }

    Some(CompiledSm3Shader {
        stage,
        wgsl,
        inputs,
        outputs,
        const_slots_used,
        inline_defs,
        samplers_used,
        bool_regs_used,
        int_regs_used,
        param_map,
        const_buffer_len,
        uses_relative_const,
        instruction_count,
    })
}

/// Versioned (`OWSM3W01`), atomic, checksum-verified binary disk cache for translated WGSL shaders.
#[derive(Debug, Clone)]
pub struct Sm3DiskCache {
    dir: PathBuf,
}

impl Sm3DiskCache {
    /// Creates a cache handle rooted at `dir`.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Resolves the default host SM3->WGSL disk cache directory (`<cache_root>/sm3_wgsl_v1`).
    pub fn default_dir() -> Option<PathBuf> {
        let env_override = std::env::var_os(crate::gpu::CACHE_DIR_ENV);
        if let Some(raw) = env_override.as_deref()
            && let Some(text) = raw.to_str()
        {
            let t = text.trim();
            if t.eq_ignore_ascii_case("0")
                || t.eq_ignore_ascii_case("off")
                || t.eq_ignore_ascii_case("disable")
            {
                return None;
            }
        }
        let exe = std::env::current_exe().ok();
        Some(
            crate::gpu::resolve_cache_root(env_override.as_deref(), exe.as_deref())
                .join(SM3_DISK_CACHE_SUBDIR),
        )
    }

    fn entry_path(&self, key: u64) -> PathBuf {
        self.dir.join(format!("{key:016x}.owsm3w"))
    }

    /// Loads a cached [`CompiledSm3Shader`] if present and valid.
    pub fn load(&self, key: u64) -> Option<CompiledSm3Shader> {
        let path = self.entry_path(key);
        let meta = std::fs::metadata(&path).ok()?;
        if !meta.is_file()
            || meta.len() < 16
            || meta.len() > MAX_DISK_CACHE_BLOB_BYTES as u64
        {
            return None;
        }
        let raw = std::fs::read(&path).ok()?;
        decode_compiled_shader_blob(&raw)
    }

    /// Persists `shader` under `key` via atomic temporary-file write + rename.
    pub fn save(&self, key: u64, shader: &CompiledSm3Shader) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("create_dir_all({}): {e}", self.dir.display()))?;
        let blob = encode_compiled_shader_blob(shader);
        let seq = DISK_CACHE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = self
            .dir
            .join(format!("{key:016x}.{}.{seq}.tmp", std::process::id()));
        let dst = self.entry_path(key);
        std::fs::write(&tmp, &blob).map_err(|e| format!("write({}): {e}", tmp.display()))?;
        if let Err(e) = std::fs::rename(&tmp, &dst) {
            let _ = std::fs::remove_file(&tmp);
            return Err(format!("rename({}, {}): {e}", tmp.display(), dst.display()));
        }
        Ok(())
    }

    /// Returns a cached translation for `bytecode` when present, otherwise compiles and caches it.
    pub fn compile_or_load(&self, bytecode: &[u8]) -> Result<CompiledSm3Shader, Sm3Error> {
        let key = sm3_bytecode_cache_key(bytecode);
        if let Some(hit) = self.load(key) {
            return Ok(hit);
        }
        let compiled = compile_sm3_to_wgsl(bytecode)?;
        let _ = self.save(key, &compiled);
        Ok(compiled)
    }
}

// ============================================================================
// Synthetic Unit Tests (AGENTS.md Rule 9: 100% synthetic bytecode fixtures)
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::executor::block_on;

    /// Minimal synthetic D3D9 SM3 token builder for unit tests (100% synthetic fixtures).
    struct Sm3Builder {
        tokens: Vec<u32>,
    }

    impl Sm3Builder {
        fn vs_3_0() -> Self {
            Self {
                tokens: vec![SM3_VS_VERSION],
            }
        }

        fn ps_3_0() -> Self {
            Self {
                tokens: vec![SM3_PS_VERSION],
            }
        }

        fn op(opcode: u16, control: u8, arg_len: usize) -> u32 {
            u32::from(opcode) | (u32::from(control) << 16) | ((arg_len as u32) << 24)
        }

        fn reg_bits(reg_type: u8, reg_num: u16) -> u32 {
            let lo3 = u32::from(reg_type & 0x7) << 28;
            let hi2 = u32::from((reg_type >> 3) & 0x3) << 11;
            0x8000_0000 | lo3 | hi2 | u32::from(reg_num & 0x7FF)
        }

        fn dst(reg_type: u8, reg_num: u16, mask: u8, sat: bool) -> u32 {
            Self::reg_bits(reg_type, reg_num)
                | (u32::from(mask & 0xF) << 16)
                | if sat { 1 << 20 } else { 0 }
        }

        fn src(reg_type: u8, reg_num: u16, swz: [u8; 4], src_mod: u8) -> u32 {
            let s = u32::from(swz[0] & 3)
                | (u32::from(swz[1] & 3) << 2)
                | (u32::from(swz[2] & 3) << 4)
                | (u32::from(swz[3] & 3) << 6);
            Self::reg_bits(reg_type, reg_num) | (s << 16) | (u32::from(src_mod & 0xF) << 24)
        }

        fn src_rel(reg_type: u8, reg_num: u16, swz: [u8; 4], src_mod: u8) -> u32 {
            Self::src(reg_type, reg_num, swz, src_mod) | (1 << 13)
        }

        fn push_inst(&mut self, opcode: u16, control: u8, args: &[u32]) {
            self.tokens.push(Self::op(opcode, control, args.len()));
            self.tokens.extend_from_slice(args);
        }

        fn dcl_io(&mut self, usage: u8, usage_index: u8, reg_type: u8, reg_num: u16, mask: u8) {
            let u = 0x8000_0000 | u32::from(usage & 0x1F) | (u32::from(usage_index & 0xF) << 16);
            let d = Self::dst(reg_type, reg_num, mask, false);
            self.push_inst(31, 0, &[u, d]);
        }

        fn dcl_sampler(&mut self, slot: u16, dim_code: u8) {
            let u = 0x8000_0000 | (u32::from(dim_code & 0xF) << 27);
            let d = Self::dst(10, slot, 0xF, false);
            self.push_inst(31, 0, &[u, d]);
        }

        fn def_f4(&mut self, c_reg: u16, v: [f32; 4]) {
            let d = Self::dst(2, c_reg, 0xF, false);
            self.push_inst(
                81,
                0,
                &[d, v[0].to_bits(), v[1].to_bits(), v[2].to_bits(), v[3].to_bits()],
            );
        }

        fn defi(&mut self, i_reg: u16, v: [i32; 4]) {
            let d = Self::dst(7, i_reg, 0xF, false);
            self.push_inst(
                48,
                0,
                &[
                    d,
                    u32::from_ne_bytes(v[0].to_ne_bytes()),
                    u32::from_ne_bytes(v[1].to_ne_bytes()),
                    u32::from_ne_bytes(v[2].to_ne_bytes()),
                    u32::from_ne_bytes(v[3].to_ne_bytes()),
                ],
            );
        }

        fn defb(&mut self, b_reg: u16, val: bool) {
            let d = Self::dst(14, b_reg, 0xF, false);
            self.push_inst(47, 0, &[d, u32::from(val)]);
        }

        fn push_ctab(&mut self, entries: &[(&str, u16, u16, u16)]) {
            let mut blob = Vec::new();
            blob.extend_from_slice(b"CTAB");
            let header_start = blob.len();
            // 28-byte D3DXSHADER_CONSTANTTABLE header
            blob.extend_from_slice(&28u32.to_le_bytes()); // Size
            blob.extend_from_slice(&0u32.to_le_bytes()); // Creator
            blob.extend_from_slice(&SM3_PS_VERSION.to_le_bytes()); // Version
            blob.extend_from_slice(&(entries.len() as u32).to_le_bytes()); // Constants
            blob.extend_from_slice(&28u32.to_le_bytes()); // ConstantInfo offset
            blob.extend_from_slice(&0u32.to_le_bytes()); // Flags
            blob.extend_from_slice(&0u32.to_le_bytes()); // Target

            let strings_base = 28 + entries.len() * 20;
            let mut name_offsets = Vec::new();
            let mut cur_str_off = strings_base;
            for (name, _, _, _) in entries {
                name_offsets.push(cur_str_off as u32);
                cur_str_off += name.len() + 1;
            }
            for (idx, &(_, reg_set, base_index, num_regs)) in entries.iter().enumerate() {
                blob.extend_from_slice(&name_offsets[idx].to_le_bytes());
                blob.extend_from_slice(&reg_set.to_le_bytes());
                blob.extend_from_slice(&base_index.to_le_bytes());
                blob.extend_from_slice(&num_regs.to_le_bytes());
                blob.extend_from_slice(&0u16.to_le_bytes()); // Reserved
                blob.extend_from_slice(&0u32.to_le_bytes()); // TypeInfo
                blob.extend_from_slice(&0u32.to_le_bytes()); // DefaultValue
            }
            for (name, _, _, _) in entries {
                blob.extend_from_slice(name.as_bytes());
                blob.push(0);
            }
            let _ = header_start;
            while blob.len() % 4 != 0 {
                blob.push(0);
            }
            let dword_len = (blob.len() / 4) as u32;
            self.tokens.push(0xFFFE | (dword_len << 16));
            for chunk in blob.chunks_exact(4) {
                self.tokens
                    .push(u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
            }
        }

        fn finish(mut self) -> Vec<u8> {
            self.tokens.push(SM3_END_TOKEN);
            let mut out = Vec::with_capacity(self.tokens.len() * 4);
            for t in self.tokens {
                out.extend_from_slice(&t.to_le_bytes());
            }
            out
        }
    }

    const ID_SWZ: [u8; 4] = [0, 1, 2, 3];

    fn create_headless_device() -> Option<wgpu::Device> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: None,
            force_fallback_adapter: false,
            ..Default::default()
        }))
        .ok()?;
        let (device, _queue) =
            block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
        Some(device)
    }

    fn validate_wgsl_with_wgpu(device: &wgpu::Device, label: &str, wgsl: &str) {
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let _module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(wgsl.into()),
        });
        let err = block_on(scope.pop());
        assert!(
            err.is_none(),
            "wgpu/Naga validation failed for {label}: {err:?}\n--- WGSL ---\n{wgsl}"
        );
    }

    #[test]
    fn decodes_and_compiles_synthetic_fragment_alu_textures_and_flow_control() {
        let mut b = Sm3Builder::ps_3_0();
        b.push_ctab(&[
            ("DiffuseColor", 2, 0, 1),
            ("SpecularParams", 2, 1, 1),
            ("DiffuseTex", 3, 0, 1),
            ("EnvCubeTex", 3, 1, 1),
            ("VolumeLut", 3, 2, 1),
            ("EnableGlow", 0, 0, 1),
        ]);
        b.dcl_io(5, 0, 1, 0, 0x3); // v0.xy = TEXCOORD0
        b.dcl_io(5, 1, 1, 0, 0xC); // v0.zw = TEXCOORD1 (packed into v0!)
        b.dcl_io(10, 0, 1, 1, 0xF); // v1 = COLOR0
        b.dcl_io(0, 0, 17, 0, 0xF); // vPos
        b.dcl_io(0, 0, 17, 1, 0x1); // vFace
        b.dcl_sampler(0, 2); // 2D
        b.dcl_sampler(1, 3); // CUBE
        b.dcl_sampler(2, 4); // 3D
        b.def_f4(10, [0.5, 1.0, 2.0, -0.25]);
        b.defi(0, [3, 0, 1, 0]);
        b.defb(1, true);

        // texld r0, v0, s0
        b.push_inst(66, 0, &[Sm3Builder::dst(0, 0, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 0, ID_SWZ, 0)]);
        // texldp r1, v0, s0
        b.push_inst(66, 1, &[Sm3Builder::dst(0, 1, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 0, ID_SWZ, 0)]);
        // texldb r2, v0, s1 (cube)
        b.push_inst(66, 2, &[Sm3Builder::dst(0, 2, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 1, ID_SWZ, 0)]);
        // texldl r3, v0, s2 (3d)
        b.push_inst(95, 0, &[Sm3Builder::dst(0, 3, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 2, ID_SWZ, 0)]);
        // dsx / dsy in uniform control flow
        b.push_inst(91, 0, &[Sm3Builder::dst(0, 4, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0)]);
        b.push_inst(92, 0, &[Sm3Builder::dst(0, 5, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0)]);
        // texldd r4, v0, s0, r4, r5
        b.push_inst(
            93,
            0,
            &[
                Sm3Builder::dst(0, 4, 0xF, false),
                Sm3Builder::src(1, 0, ID_SWZ, 0),
                Sm3Builder::src(10, 0, ID_SWZ, 0),
                Sm3Builder::src(0, 4, ID_SWZ, 0),
                Sm3Builder::src(0, 5, ID_SWZ, 0),
            ],
        );
        // ALU variety: mad, dp2add, dp3, dp4, nrm, pow, rcp, rsq, exp, log, frc, lrp, cmp, slt, sge, min, max, abs, sincos, crs
        b.push_inst(4, 0, &[Sm3Builder::dst(0, 0, 0x7, true), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0), Sm3Builder::src(2, 10, ID_SWZ, 1)]);
        b.push_inst(90, 0, &[Sm3Builder::dst(0, 1, 0x1, false), Sm3Builder::src(0, 0, ID_SWZ, 4), Sm3Builder::src(0, 1, ID_SWZ, 11), Sm3Builder::src(2, 10, [0, 0, 0, 0], 0)]);
        b.push_inst(8, 0, &[Sm3Builder::dst(0, 1, 0x2, false), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(0, 2, ID_SWZ, 12)]);
        b.push_inst(9, 0, &[Sm3Builder::dst(0, 1, 0x4, false), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(0, 3, ID_SWZ, 6)]);
        b.push_inst(36, 0, &[Sm3Builder::dst(0, 2, 0x7, false), Sm3Builder::src(0, 2, ID_SWZ, 0)]);
        b.push_inst(32, 0, &[Sm3Builder::dst(0, 1, 0x8, true), Sm3Builder::src(0, 1, [0, 0, 0, 0], 0), Sm3Builder::src(2, 1, [0, 0, 0, 0], 0)]);
        b.push_inst(6, 0, &[Sm3Builder::dst(0, 5, 0x1, false), Sm3Builder::src(0, 1, [0, 0, 0, 0], 0)]);
        b.push_inst(7, 0, &[Sm3Builder::dst(0, 5, 0x2, false), Sm3Builder::src(0, 1, [1, 1, 1, 1], 0)]);
        b.push_inst(14, 0, &[Sm3Builder::dst(0, 5, 0x4, false), Sm3Builder::src(0, 1, [2, 2, 2, 2], 0)]);
        b.push_inst(15, 0, &[Sm3Builder::dst(0, 5, 0x8, false), Sm3Builder::src(0, 1, [3, 3, 3, 3], 0)]);
        b.push_inst(19, 0, &[Sm3Builder::dst(0, 5, 0xF, false), Sm3Builder::src(0, 5, ID_SWZ, 7)]);
        b.push_inst(18, 0, &[Sm3Builder::dst(0, 0, 0xF, false), Sm3Builder::src(0, 5, ID_SWZ, 0), Sm3Builder::src(0, 2, ID_SWZ, 0), Sm3Builder::src(0, 3, ID_SWZ, 0)]);
        b.push_inst(88, 0, &[Sm3Builder::dst(0, 0, 0xF, false), Sm3Builder::src(17, 1, [0, 0, 0, 0], 0), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(0, 4, ID_SWZ, 0)]);
        b.push_inst(12, 0, &[Sm3Builder::dst(0, 6, 0xF, false), Sm3Builder::src(0, 0, ID_SWZ, 2), Sm3Builder::src(0, 1, ID_SWZ, 3)]);
        b.push_inst(13, 0, &[Sm3Builder::dst(0, 6, 0xF, false), Sm3Builder::src(0, 6, ID_SWZ, 5), Sm3Builder::src(0, 1, ID_SWZ, 8)]);
        b.push_inst(10, 0, &[Sm3Builder::dst(0, 6, 0xF, false), Sm3Builder::src(0, 6, ID_SWZ, 9), Sm3Builder::src(0, 1, ID_SWZ, 10)]);
        b.push_inst(11, 0, &[Sm3Builder::dst(0, 6, 0xF, false), Sm3Builder::src(0, 6, ID_SWZ, 0), Sm3Builder::src(17, 0, ID_SWZ, 0)]);
        b.push_inst(35, 0, &[Sm3Builder::dst(0, 6, 0xF, false), Sm3Builder::src(0, 6, ID_SWZ, 0)]);
        b.push_inst(37, 0, &[Sm3Builder::dst(0, 6, 0x3, false), Sm3Builder::src(0, 6, [0, 0, 0, 0], 0)]);
        b.push_inst(33, 0, &[Sm3Builder::dst(0, 6, 0x7, false), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(0, 2, ID_SWZ, 0)]);

        // texkill r0
        b.push_inst(65, 0, &[Sm3Builder::dst(0, 0, 0xF, false)]);

        // Uniform if b0 { texld ... } else { ... }
        b.push_inst(40, 0, &[Sm3Builder::src(14, 0, ID_SWZ, 0)]);
        b.push_inst(66, 0, &[Sm3Builder::dst(0, 7, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 0, ID_SWZ, 0)]);
        b.push_inst(42, 0, &[]);
        b.push_inst(1, 0, &[Sm3Builder::dst(0, 7, 0xF, false), Sm3Builder::src(0, 6, ID_SWZ, 0)]);
        b.push_inst(43, 0, &[]);

        // Dynamic ifc_gt r0.x, c10.x { texld inside non-uniform CF -> must emit textureSampleLevel! }
        b.push_inst(41, 1, &[Sm3Builder::src(0, 0, [0, 0, 0, 0], 0), Sm3Builder::src(2, 10, [0, 0, 0, 0], 0)]);
        b.push_inst(66, 0, &[Sm3Builder::dst(0, 0, 0xF, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(10, 0, ID_SWZ, 0)]);
        b.push_inst(43, 0, &[]);

        // rep i0 { add r0, r0, c0; breakc_lt r0.x, c10.x } endrep
        b.push_inst(38, 0, &[Sm3Builder::src(7, 0, ID_SWZ, 0)]);
        b.push_inst(2, 0, &[Sm3Builder::dst(0, 0, 0xF, false), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        b.push_inst(45, 4, &[Sm3Builder::src(0, 0, [0, 0, 0, 0], 0), Sm3Builder::src(2, 10, [0, 0, 0, 0], 0)]);
        b.push_inst(39, 0, &[]);

        // Write MRT oC0, oC1 and oDepth
        b.push_inst(1, 0, &[Sm3Builder::dst(8, 0, 0xF, true), Sm3Builder::src(0, 0, ID_SWZ, 0)]);
        b.push_inst(1, 0, &[Sm3Builder::dst(8, 1, 0xF, true), Sm3Builder::src(0, 7, ID_SWZ, 0)]);
        b.push_inst(1, 0, &[Sm3Builder::dst(9, 0, 0x1, true), Sm3Builder::src(0, 0, [3, 3, 3, 3], 0)]);

        let bytecode = b.finish();
        let compiled = compile_sm3_to_wgsl(&bytecode).expect("synthetic PS must compile");
        assert_eq!(compiled.stage, Sm3Stage::Fragment);
        assert_eq!(compiled.const_slots_used, vec![0, 1]);
        assert_eq!(compiled.inline_defs.len(), 1);
        assert_eq!(compiled.samplers_used.len(), 3);
        assert_eq!(compiled.bool_regs_used, vec![0]);
        assert_eq!(compiled.param_map.len(), 6);
        assert!(compiled.wgsl.contains("ow_pow("));
        assert!(compiled.wgsl.contains("textureSampleLevel(t_s0, smp_s0"));
        assert!(compiled.wgsl.contains("if (_ow_discard) { discard; }"));
        assert!(compiled.wgsl.contains("@builtin(frag_depth)"));

        if let Some(device) = create_headless_device() {
            validate_wgsl_with_wgpu(&device, "synthetic_ps_full", &compiled.wgsl);
        }
    }

    #[test]
    fn decodes_and_compiles_synthetic_vertex_skinning_matrices_and_relative_addr() {
        let mut b = Sm3Builder::vs_3_0();
        b.push_ctab(&[
            ("ViewProjectionMatrix", 2, 0, 4),
            ("BoneMatrices", 2, 16, 120),
        ]);
        b.dcl_io(0, 0, 1, 0, 0xF); // POSITION v0
        b.dcl_io(3, 0, 1, 1, 0x7); // NORMAL v1
        b.dcl_io(2, 0, 1, 2, 0xF); // BLENDINDICES v2
        b.dcl_io(1, 0, 1, 3, 0xF); // BLENDWEIGHT v3
        b.dcl_io(0, 0, 6, 0, 0xF); // POSITION o0
        b.dcl_io(5, 0, 6, 1, 0xF); // TEXCOORD0 o1
        b.dcl_sampler(0, 2); // vertex texture fetch
        b.def_f4(200, [3.0, 0.0, 1.0, 0.0]);
        b.defi(0, [2, 0, 3, 0]);

        // mova a0.x, v2.x
        b.push_inst(46, 0, &[Sm3Builder::dst(3, 0, 0x1, false), Sm3Builder::src(1, 2, [0, 0, 0, 0], 0)]);
        // dp4 r0.x, v0, c[16 + a0.x]
        b.push_inst(
            9,
            0,
            &[
                Sm3Builder::dst(0, 0, 0x1, false),
                Sm3Builder::src(1, 0, ID_SWZ, 0),
                Sm3Builder::src_rel(2, 16, ID_SWZ, 0),
                Sm3Builder::src(3, 0, [0, 0, 0, 0], 0),
            ],
        );
        // loop aL, i0 { dp4 r0.y, v0, c[17 + aL] } endloop
        b.push_inst(27, 0, &[Sm3Builder::src(15, 0, ID_SWZ, 0), Sm3Builder::src(7, 0, ID_SWZ, 0)]);
        b.push_inst(
            9,
            0,
            &[
                Sm3Builder::dst(0, 0, 0x2, false),
                Sm3Builder::src(1, 0, ID_SWZ, 0),
                Sm3Builder::src_rel(2, 17, ID_SWZ, 0),
                Sm3Builder::src(15, 0, [0, 0, 0, 0], 0),
            ],
        );
        b.push_inst(29, 0, &[]);
        // m4x4 o0, r0, c0
        b.push_inst(20, 0, &[Sm3Builder::dst(6, 0, 0xF, false), Sm3Builder::src(0, 0, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        // m3x3 r1, v1, c0; m3x2 r2, v1, c0; m4x3 r3, v0, c0; m3x4 r4, v1, c0
        b.push_inst(23, 0, &[Sm3Builder::dst(0, 1, 0x7, false), Sm3Builder::src(1, 1, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        b.push_inst(24, 0, &[Sm3Builder::dst(0, 2, 0x3, false), Sm3Builder::src(1, 1, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        b.push_inst(21, 0, &[Sm3Builder::dst(0, 3, 0x7, false), Sm3Builder::src(1, 0, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        b.push_inst(22, 0, &[Sm3Builder::dst(0, 4, 0xF, false), Sm3Builder::src(1, 1, ID_SWZ, 0), Sm3Builder::src(2, 0, ID_SWZ, 0)]);
        // vertex texldl o1, v3, s0
        b.push_inst(95, 0, &[Sm3Builder::dst(6, 1, 0xF, false), Sm3Builder::src(1, 3, ID_SWZ, 0), Sm3Builder::src(10, 0, ID_SWZ, 0)]);

        let bytecode = b.finish();
        let compiled = compile_sm3_to_wgsl(&bytecode).expect("synthetic VS must compile");
        assert_eq!(compiled.stage, Sm3Stage::Vertex);
        assert!(compiled.uses_relative_const);
        assert!(compiled.const_buffer_len >= 256);
        assert!(compiled.wgsl.contains("@vertex"));
        assert!(compiled.wgsl.contains("@builtin(position)"));
        assert!(compiled.wgsl.contains("textureSampleLevel"));

        if let Some(device) = create_headless_device() {
            validate_wgsl_with_wgpu(&device, "synthetic_vs_skinning", &compiled.wgsl);
        }
    }

    #[test]
    fn refuses_malformed_truncated_and_unbalanced_bytecodes_without_panicking() {
        assert!(matches!(
            compile_sm3_to_wgsl(&[]),
            Err(Sm3Error::InvalidBytecodeLength(0))
        ));
        assert!(matches!(
            compile_sm3_to_wgsl(&[1, 2, 3]),
            Err(Sm3Error::InvalidBytecodeLength(3))
        ));
        assert!(matches!(
            compile_sm3_to_wgsl(&[0x12, 0x34, 0x56, 0x78, 0xFF, 0xFF, 0x00, 0x00]),
            Err(Sm3Error::UnsupportedVersion(0x7856_3412))
        ));
        // Missing end token
        let no_end: Vec<u8> = SM3_PS_VERSION
            .to_le_bytes()
            .into_iter()
            .chain(0u32.to_le_bytes())
            .collect();
        assert!(matches!(
            compile_sm3_to_wgsl(&no_end),
            Err(Sm3Error::Truncated { .. })
        ));
        // Unbalanced `if` without `endif`
        let mut b = Sm3Builder::ps_3_0();
        b.push_inst(40, 0, &[Sm3Builder::src(14, 0, ID_SWZ, 0)]);
        assert!(matches!(
            compile_sm3_to_wgsl(&b.finish()),
            Err(Sm3Error::UnbalancedControlFlow(_))
        ));
        // Comment overflowing stream
        let mut overflow = Vec::new();
        overflow.extend_from_slice(&SM3_PS_VERSION.to_le_bytes());
        overflow.extend_from_slice(&(0xFFFEu32 | (100u32 << 16)).to_le_bytes());
        overflow.extend_from_slice(&SM3_END_TOKEN.to_le_bytes());
        assert!(matches!(
            compile_sm3_to_wgsl(&overflow),
            Err(Sm3Error::CommentOverflow { .. })
        ));
    }

    #[test]
    fn disk_cache_round_trips_and_rejects_corruption() {
        let mut b = Sm3Builder::ps_3_0();
        b.push_ctab(&[("TintColor", 2, 0, 1)]);
        b.def_f4(4, [0.25, 0.5, 0.75, 1.0]);
        b.push_inst(
            2,
            0,
            &[
                Sm3Builder::dst(8, 0, 0xF, true),
                Sm3Builder::src(2, 0, ID_SWZ, 0),
                Sm3Builder::src(2, 4, ID_SWZ, 0),
            ],
        );
        let bytecode = b.finish();
        let compiled = compile_sm3_to_wgsl(&bytecode).unwrap();

        let blob = encode_compiled_shader_blob(&compiled);
        assert_eq!(&blob[0..8], SM3_DISK_CACHE_MAGIC);
        let decoded = decode_compiled_shader_blob(&blob).expect("valid blob must decode");
        assert_eq!(decoded, compiled);

        // Flip one byte in the payload -> checksum must reject
        let mut bad = blob.clone();
        let last = bad.len() - 1;
        bad[last] ^= 0x01;
        assert!(decode_compiled_shader_blob(&bad).is_none());

        // Reject const_buffer_len > MAX_CONST_ARRAY_LEN even with valid checksum
        let mut oversized = compiled.clone();
        oversized.const_buffer_len = MAX_CONST_ARRAY_LEN + 1;
        let oversized_blob = encode_compiled_shader_blob(&oversized);
        assert!(decode_compiled_shader_blob(&oversized_blob).is_none());

        // Reject mismatched texture_binding / sampler_binding even with valid checksum
        let mut bad_tex_bind = compiled.clone();
        bad_tex_bind.samplers_used = vec![Sm3SamplerDecl {
            slot: 2,
            dim: Sm3SamplerDim::Tex2D,
            texture_binding: 99,
            sampler_binding: 5,
        }];
        let bad_tex_blob = encode_compiled_shader_blob(&bad_tex_bind);
        assert!(decode_compiled_shader_blob(&bad_tex_blob).is_none());

        let mut bad_smp_bind = compiled.clone();
        bad_smp_bind.samplers_used = vec![Sm3SamplerDecl {
            slot: 2,
            dim: Sm3SamplerDim::Tex2D,
            texture_binding: 4,
            sampler_binding: 99,
        }];
        let bad_smp_blob = encode_compiled_shader_blob(&bad_smp_bind);
        assert!(decode_compiled_shader_blob(&bad_smp_blob).is_none());

        // File-backed cache round-trip
        let dir = std::env::temp_dir().join(format!(
            "ow-sm3-cache-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let cache = Sm3DiskCache::new(dir.clone());
        let first = cache.compile_or_load(&bytecode).unwrap();
        let second = cache.compile_or_load(&bytecode).unwrap();
        assert_eq!(first, second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parses_synthetic_global_shader_cache_blob() {
        let mut b = Sm3Builder::ps_3_0();
        b.push_ctab(&[("HeightFogParams", 2, 0, 2)]);
        b.push_inst(
            1,
            0,
            &[
                Sm3Builder::dst(8, 0, 0xF, true),
                Sm3Builder::src(2, 0, ID_SWZ, 0),
            ],
        );
        let code = b.finish();

        let mut raw = Vec::new();
        raw.extend_from_slice(b"BMSG");
        raw.extend_from_slice(&832u32.to_le_bytes());
        raw.extend_from_slice(&0x001A_002Eu32.to_le_bytes());
        raw.push(0); // SP_PCD3D_SM3
        // 1 shader type CRC
        raw.extend_from_slice(&1u32.to_le_bytes());
        let name = b"FHeightFogPixelShader\0";
        raw.extend_from_slice(&(name.len() as i32).to_le_bytes());
        raw.extend_from_slice(name);
        raw.extend_from_slice(&0x1234_5678u32.to_le_bytes());
        // 1 shader entry
        raw.extend_from_slice(&1u32.to_le_bytes());
        raw.extend_from_slice(&(name.len() as i32).to_le_bytes());
        raw.extend_from_slice(name);
        let guid = [0xAAu8; 16];
        raw.extend_from_slice(&guid);
        let skip_pos = raw.len();
        raw.extend_from_slice(&0u32.to_le_bytes()); // SkipOffset placeholder
        raw.push(0); // platform
        raw.push(3); // pixel shader
        raw.extend_from_slice(&(code.len() as u32).to_le_bytes());
        raw.extend_from_slice(&code);
        let end_off = raw.len() as u32;
        raw[skip_pos..skip_pos + 4].copy_from_slice(&end_off.to_le_bytes());

        let parsed = GlobalShaderCache::parse(&raw).expect("synthetic GlobalShaderCache");
        assert_eq!(parsed.engine_version, 832);
        assert_eq!(parsed.licensee_version, 46);
        assert_eq!(parsed.shaders.len(), 1);
        assert_eq!(parsed.shaders[0].shader_type, "FHeightFogPixelShader");
        let compiled = compile_sm3_to_wgsl(&parsed.shaders[0].bytecode).unwrap();
        assert_eq!(compiled.param_map.len(), 1);
        assert_eq!(compiled.param_map[0].name, "HeightFogParams");
    }
}
