//! The `pd->lua` subset, driven through `examples/hybrid-echo` (built with
//! the Playdate SDK when it and `arm-none-eabi-gcc` are available).

use pdsim_arm::{ArmGame, Backend};
use pdsim_core::{Calibration, LuaValue};
use pdsim_device::Device;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn build_example() -> Option<(PathBuf, PathBuf)> {
    static BUILT: OnceLock<Option<(PathBuf, PathBuf)>> = OnceLock::new();
    BUILT
        .get_or_init(|| {
            let sdk = Device::sdk_from_env()?;
            if Command::new("arm-none-eabi-gcc")
                .arg("--version")
                .output()
                .is_err()
            {
                eprintln!("arm-none-eabi-gcc not found; skipping");
                return None;
            }
            let ex = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/hybrid-echo");
            let out = Command::new("make")
                .arg("device_bin")
                .current_dir(&ex)
                .env("PLAYDATE_SDK_PATH", &sdk)
                .output()
                .ok()?;
            assert!(
                out.status.success(),
                "make failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            Some((ex.join("Source/pdex.elf"), sdk))
        })
        .clone()
}

/// Loads hybrid-echo (`hybrid` selects the mode) and sends `kEventInitLua`.
/// `None` when the SDK or the compiler is missing.
fn load(hybrid: bool) -> Option<(ArmGame, Result<u32, String>)> {
    let Some((elf, sdk)) = build_example() else {
        eprintln!("PLAYDATE_SDK_PATH not set or arm-none-eabi-gcc missing; skipping");
        return None;
    };
    let data = std::env::temp_dir().join(format!("pdsim-lua-api-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    let dev = Device::new(
        Calibration::default_estimates(),
        elf.parent().unwrap(),
        &data,
        Some(sdk.clone()),
    )
    .shared();
    let mut g = ArmGame::load(dev, &elf, Some(&sdk), false, Backend::default()).unwrap();
    g.set_hybrid(hybrid);
    let (entry, root) = (g.state().image.entry, g.state().api_root);
    let r = g.call_function(entry, &[root, 1, 0]).map_err(|e| e.0);
    Some((g, r))
}

fn addr(g: &mut ArmGame, name: &str) -> u32 {
    g.state()
        .lua_registered
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("{name} not registered"))
        .1
}

/// Calls the registered function `name` with `args`; returns its pushed values.
fn call(g: &mut ArmGame, name: &str, args: Vec<LuaValue>) -> Result<Vec<LuaValue>, String> {
    let f = addr(g, name);
    g.state().lua_args = args;
    g.state().lua_rets.clear();
    g.call_function(f, &[0]).map_err(|e| e.0)?;
    Ok(std::mem::take(&mut g.state().lua_rets))
}

/// `enum LuaType` from the SDK header: name -> value.
fn lua_type(name: &str) -> u32 {
    let sdk = Device::sdk_from_env().unwrap();
    let h = std::fs::read_to_string(sdk.join("C_API/pd_api/pd_api_lua.h")).unwrap();
    let body = &h[h.find("enum LuaType").unwrap()..];
    let body = &body[body.find('{').unwrap() + 1..body.find('}').unwrap()];
    let mut next = 0;
    for item in body.split(',') {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let (n, v) = match item.split_once('=') {
            Some((n, v)) => (n.trim(), v.trim().parse().unwrap()),
            None => (item, next),
        };
        next = v + 1;
        if n == name {
            return v;
        }
    }
    panic!("{name} not in enum LuaType");
}

#[test]
fn add_function_registers_names_in_order() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let names: Vec<String> = g.state().lua_registered.iter().map(|(n, _)| n.clone()).collect();
    assert_eq!(
        names,
        [
            "c_echo_int",
            "c_echo_str",
            "c_types",
            "c_push_many",
            "c_bad",
            "c_spin",
            "c_bools",
            "c_nils",
            "c_float",
            "c_misc",
            "c_start"
        ]
    );
}

#[test]
fn ints_round_trip_and_wrong_types_read_as_zero() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    assert_eq!(
        call(&mut g, "c_echo_int", vec![LuaValue::Int(41)]).unwrap(),
        [LuaValue::Int(42)]
    );
    // A float truncates; a missing or non-number argument reads as 0.
    assert_eq!(
        call(&mut g, "c_echo_int", vec![LuaValue::Float(7.9)]).unwrap(),
        [LuaValue::Int(8)]
    );
    assert_eq!(call(&mut g, "c_echo_int", vec![]).unwrap(), [LuaValue::Int(1)]);
    assert_eq!(
        call(&mut g, "c_echo_int", vec![LuaValue::Nil]).unwrap(),
        [LuaValue::Int(1)]
    );
}

#[test]
fn bytes_round_trip_with_embedded_nul() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let s = b"a\0b\xffc".to_vec();
    let mut want = s.clone();
    want.push(b'!');
    assert_eq!(
        call(&mut g, "c_echo_str", vec![LuaValue::Str(s)]).unwrap(),
        [LuaValue::Str(want)]
    );
}

#[test]
fn oversized_string_is_an_error_naming_the_size() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let e = call(&mut g, "c_echo_str", vec![LuaValue::Str(vec![b'x'; 0x20000])]).unwrap_err();
    assert!(
        e.contains("getArgString/getArgBytes") && e.contains("131072"),
        "{e}"
    );
}

#[test]
fn arg_types_match_the_sdk_enum() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let args = vec![
        LuaValue::Nil,
        LuaValue::Bool(true),
        LuaValue::Int(1),
        LuaValue::Float(1.5),
        LuaValue::Str(b"x".to_vec()),
        LuaValue::Other(lua_type("kTypeTable")),
        LuaValue::CFunction(0x1234),
    ];
    let want: Vec<LuaValue> = [
        "kTypeNil",
        "kTypeBool",
        "kTypeInt",
        "kTypeFloat",
        "kTypeString",
        "kTypeTable",
        "kTypeFunction",
    ]
    .iter()
    .map(|n| LuaValue::Int(lua_type(n) as i32))
    .collect();
    assert_eq!(call(&mut g, "c_types", args).unwrap(), want);
}

#[test]
fn only_the_returned_count_is_the_callers_concern() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    // The function pushes three values and returns 2; the host sees all
    // pushes and the return value is the count to keep.
    let f = addr(&mut g, "c_push_many");
    g.state().lua_rets.clear();
    assert_eq!(g.call_function(f, &[0]).unwrap(), 2);
    assert_eq!(
        g.state().lua_rets,
        [LuaValue::Int(1), LuaValue::Int(2), LuaValue::Int(3)]
    );
}

#[test]
fn unsupported_member_stops_the_game_by_name() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let e = call(&mut g, "c_bad", vec![]).unwrap_err();
    assert!(e.contains("registerClass") && e.contains("not supported"), "{e}");
}

#[test]
fn arg_bool_is_lua_truthiness() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let args = vec![
        LuaValue::Nil,
        LuaValue::Bool(false),
        LuaValue::Bool(true),
        LuaValue::Int(0),
        LuaValue::Str(vec![]),
        LuaValue::Other(lua_type("kTypeTable")),
    ];
    let want = [0, 0, 1, 1, 1, 1].map(LuaValue::Int);
    assert_eq!(call(&mut g, "c_bools", args).unwrap(), want);
}

#[test]
fn arg_is_nil_reports_nil_only() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let args = vec![LuaValue::Nil, LuaValue::Bool(false), LuaValue::Int(0)];
    let want = [1, 0, 0].map(LuaValue::Int);
    assert_eq!(call(&mut g, "c_nils", args).unwrap(), want);
}

#[test]
fn floats_round_trip_through_the_vfp_registers() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    assert_eq!(
        call(&mut g, "c_float", vec![LuaValue::Float(1.5)]).unwrap(),
        [LuaValue::Float(3.25)]
    );
    // An integer argument reads as a float; a missing one as 0.
    assert_eq!(
        call(&mut g, "c_float", vec![LuaValue::Int(3)]).unwrap(),
        [LuaValue::Float(6.25)]
    );
    assert_eq!(call(&mut g, "c_float", vec![]).unwrap(), [LuaValue::Float(0.25)]);
}

#[test]
fn push_bool_nil_string_and_function() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let echo = addr(&mut g, "c_echo_int");
    assert_eq!(
        call(&mut g, "c_misc", vec![]).unwrap(),
        [
            LuaValue::Bool(true),
            LuaValue::Bool(false),
            LuaValue::Nil,
            LuaValue::Str(b"str".to_vec()),
            LuaValue::CFunction(echo),
        ]
    );
}

#[test]
fn another_unsupported_member_is_named_too() {
    let Some((mut g, r)) = load(true) else { return };
    r.unwrap();
    let e = call(&mut g, "c_start", vec![]).unwrap_err();
    assert!(e.contains("pd->lua->start is not supported"), "{e}");
}

#[test]
fn lua_calls_need_a_lua_game() {
    let Some((_, r)) = load(false) else { return };
    let e = r.unwrap_err();
    assert!(
        e.contains("lua.addFunction needs a Lua game (hybrid mode)"),
        "{e}"
    );
}
