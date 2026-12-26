//! Edge-case guard tests for `ow-script` bytecode decoding and disassembly.
//!
//! Synthetic fixtures only. AI-assisted (Antigravity / swarm worker w27-ow-ai-attr-bal).

use std::path::PathBuf;

use ow_package::package::Package;
use ow_package::testkit::script::{Asm, DEFAULT_FLAGS, FunctionSpec, Param, ScriptToy};
use ow_script::decode::{DecodeError, decode};
use ow_script::disasm::disassemble;
use ow_script::function::{FunctionInfo, read_function};
use ow_script::ops::op;

fn make_pkg_with_body(body: &[u8]) -> (Package, i32) {
    let mut t = ScriptToy::new(&["Int", "Float"]);
    let thing = t.class("Thing", 0);
    t.prop("Int", thing, "Count", 0, 0);
    let params = [Param::new("Int", "A"), Param::new("Int", "B")];
    let spec = FunctionSpec::new(DEFAULT_FLAGS, "F");
    let raw = body.to_vec();
    let idx = t
        .function(1, "F", &params, None, &[], &spec, move |_| {
            let mut a = Asm::new();
            a.raw(&raw);
            Some(a)
        })
        .function;
    let package = Package::from_decoded(PathBuf::new(), "Toy".into(), t.build()).unwrap();
    (package, idx)
}

#[test]
fn decode_refuses_zero_size_and_overflowing_offsets() {
    let (pkg, idx) = make_pkg_with_body(&[op::END_OF_SCRIPT]);
    let mut info = read_function(&pkg, idx).unwrap();
    info.script_size = 0;
    assert_eq!(decode(&pkg, &info), Err(DecodeError::NoScript));

    let overflow = FunctionInfo {
        script_offset: usize::MAX - 2,
        script_size: 4,
        ..info
    };
    assert_eq!(decode(&pkg, &overflow), Err(DecodeError::PayloadBounds));
}

#[test]
fn decode_refuses_unterminated_strings_and_label_table() {
    // StringConst without terminating 0 byte.
    let (pkg, idx) = make_pkg_with_body(&[op::STRING_CONST, b'a', b'b']);
    let info = read_function(&pkg, idx).unwrap();
    assert_eq!(decode(&pkg, &info), Err(DecodeError::PastEnd));

    // UnicodeStringConst with odd trailing byte.
    let (pkg, idx) = make_pkg_with_body(&[op::UNICODE_STRING_CONST, b'a', 0, b'b']);
    let info = read_function(&pkg, idx).unwrap();
    assert_eq!(decode(&pkg, &info), Err(DecodeError::PastEnd));

    // LabelTable truncated before Name/Offset.
    let (pkg, idx) = make_pkg_with_body(&[op::LABEL_TABLE, 0, 0, 0]);
    let info = read_function(&pkg, idx).unwrap();
    assert_eq!(decode(&pkg, &info), Err(DecodeError::PastEnd));
}

#[test]
fn decode_refuses_stray_end_function_parms_at_statement_level() {
    let (pkg, idx) = make_pkg_with_body(&[op::END_FUNCTION_PARMS, op::END_OF_SCRIPT]);
    let info = read_function(&pkg, idx).unwrap();
    assert_eq!(decode(&pkg, &info), Err(DecodeError::StrayEndFunctionParms));
}

#[test]
fn decode_and_disassemble_non_utf8_string_const_and_default_case() {
    let (pkg, idx) = make_pkg_with_body(&[
        op::CASE,
        0xFF,
        0xFF,
        op::STRING_CONST,
        0x80,
        0xFF,
        0x00,
        op::END_OF_SCRIPT,
    ]);
    let info = read_function(&pkg, idx).unwrap();
    let code = decode(&pkg, &info).unwrap();
    let out = disassemble(&pkg, &info, &code).unwrap();
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("Case(65535)"), "unexpected disasm: {text}");
    assert!(text.contains("EndOfScript"), "unexpected disasm: {text}");
}
