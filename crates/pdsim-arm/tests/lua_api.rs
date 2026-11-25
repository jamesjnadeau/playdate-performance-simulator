//! The `pd->lua` subset, driven through `examples/hybrid-echo` (built with
//! the Playdate SDK when it and `arm-none-eabi-gcc` are available).

use pdsim_arm::emu::LUA_TO_C_CALL_CYCLES;
use pdsim_arm::{ArmGame, Backend};
use pdsim_core::Category;
use pdsim_core::{Calibration, LuaValue};
use pdsim_device::{Device, SharedDevice};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

fn build_example() -> Option<(PathBuf, PathBuf)> {
    build("hybrid-echo")
}

/// Builds `examples/<name>`; the ELF and the SDK path.
fn build(name: &str) -> Option<(PathBuf, PathBuf)> {
    type Built = Vec<(String, Option<(PathBuf, PathBuf)>)>;
    static BUILT: Mutex<Built> = Mutex::new(vec![]);
    let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, r)) = built.iter().find(|(n, _)| n == name) {
        return r.clone();
    }
    let r = (|| {
        let sdk = Device::sdk_from_env()?;
        if Command::new("arm-none-eabi-gcc")
            .arg("--version")
            .output()
            .is_err()
        {
            eprintln!("arm-none-eabi-gcc not found; skipping");
            return None;
        }
        let ex = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(name);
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
    })();
    built.push((name.to_string(), r.clone()));
    r
}

/// The SDK and the built example ELF, or `None` (printing why) to skip.
fn example() -> Option<(PathBuf, PathBuf)> {
    let r = build_example();
    if r.is_none() {
        eprintln!("PLAYDATE_SDK_PATH not set or arm-none-eabi-gcc missing; skipping");
    }
    r
}

fn device(elf: &Path, sdk: &Path, cal: Calibration) -> SharedDevice {
    let data = std::env::temp_dir().join(format!("pdsim-lua-api-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    Device::new(cal, elf.parent().unwrap(), &data, Some(sdk.to_path_buf())).shared()
}

/// Loads hybrid-echo with `load_hybrid`.
fn load_with(cal: Calibration, profile: bool, backend: Backend) -> Option<(ArmGame, SharedDevice)> {
    let (elf, sdk) = example()?;
    let dev = device(&elf, &sdk, cal);
    let g = ArmGame::load_hybrid(dev.clone(), &elf, Some(&sdk), profile, backend).unwrap();
    Some((g, dev))
}

fn load() -> Option<ArmGame> {
    load_with(Calibration::default_estimates(), false, Backend::default()).map(|l| l.0)
}

/// The address `c_*` was registered at (the registrations stay in the state
/// until `take_registrations`).
fn addr(g: &mut ArmGame, name: &str) -> u32 {
    g.state()
        .lua_registered
        .iter()
        .find(|(n, _)| n == name)
        .unwrap_or_else(|| panic!("{name} not registered"))
        .1
}

/// Calls the registered function `name` with `args` as Lua would.
fn call(g: &mut ArmGame, name: &str, args: Vec<LuaValue>) -> Result<Vec<LuaValue>, String> {
    let f = addr(g, name);
    g.call_lua_function(f, args, &[]).map_err(|e| e.0)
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

const NAMES: [&str; 15] = [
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
    "c_start",
    "c_short",
    "c_push_n",
    "c_push_big",
    "c_register",
];

#[test]
fn registrations_after_init_lua() {
    let Some(mut g) = load() else { return };
    let names: Vec<String> = g.take_registrations().into_iter().map(|r| r.0).collect();
    assert_eq!(names, NAMES);
    assert!(g.take_registrations().is_empty());
}

#[test]
fn ints_round_trip_and_wrong_types_read_as_zero() {
    let Some(mut g) = load() else { return };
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
    let Some(mut g) = load() else { return };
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
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_echo_str", vec![LuaValue::Str(vec![b'x'; 0x20000])]).unwrap_err();
    assert!(
        e.contains("getArgString/getArgBytes") && e.contains("131072"),
        "{e}"
    );
}

/// Largest string `getArgString` accepts: the scratch ring rounds
/// `len + 1 + 8` up to a multiple of 8 and it must fit in 0x18000 bytes.
const MAX_ARG_STRING: usize = 0x18000 - 9;

#[test]
fn string_just_under_the_scratch_limit_round_trips() {
    let Some(mut g) = load() else { return };
    let s = vec![b'y'; MAX_ARG_STRING];
    let mut want = s.clone();
    want.push(b'!');
    assert_eq!(
        call(&mut g, "c_echo_str", vec![LuaValue::Str(s)]).unwrap(),
        [LuaValue::Str(want)]
    );
}

#[test]
fn string_just_over_the_scratch_limit_is_an_error() {
    let Some(mut g) = load() else { return };
    // Fits the raw buffer but not once the ring rounding is counted.
    for len in [MAX_ARG_STRING + 1, MAX_ARG_STRING + 8] {
        let e = call(&mut g, "c_echo_str", vec![LuaValue::Str(vec![b'y'; len])])
            .map(|_| ())
            .unwrap_err();
        assert!(
            e.contains("getArgString/getArgBytes") && e.contains("does not fit"),
            "{len}: {e}"
        );
    }
}

#[test]
fn pushing_too_many_values_stops_the_game() {
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_push_n", vec![LuaValue::Int(257)]).unwrap_err();
    assert!(e.contains("256 values") && e.contains("pd->lua->push"), "{e}");
    let Some(mut g) = load() else { return };
    assert!(call(&mut g, "c_push_n", vec![LuaValue::Int(256)]).is_ok());
}

#[test]
fn pushing_too_many_bytes_stops_the_game() {
    let Some(mut g) = load() else { return };
    let mib = LuaValue::Int(1 << 20);
    let e = call(&mut g, "c_push_big", vec![mib.clone(), LuaValue::Int(17)]).unwrap_err();
    assert!(e.contains("16 MiB") && e.contains("pd->lua->push"), "{e}");
    let Some(mut g) = load() else { return };
    assert!(call(&mut g, "c_push_big", vec![mib, LuaValue::Int(16)]).is_ok());
}

#[test]
fn too_many_registrations_or_a_long_name_stops_the_game() {
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_register", vec![LuaValue::Int(5000), LuaValue::Int(4)]).unwrap_err();
    assert!(e.contains("4096") && e.contains("addFunction"), "{e}");
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_register", vec![LuaValue::Int(1), LuaValue::Int(300)]).unwrap_err();
    assert!(e.contains("256") && e.contains("addFunction"), "{e}");
    let Some(mut g) = load() else { return };
    assert!(call(&mut g, "c_register", vec![LuaValue::Int(10), LuaValue::Int(255)]).is_ok());
}

#[test]
fn arg_types_match_the_sdk_enum() {
    let Some(mut g) = load() else { return };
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
fn call_returns_top_n() {
    let Some(mut g) = load() else { return };
    // The function pushes 1, 2, 3 and returns 2: the caller gets the last two.
    assert_eq!(
        call(&mut g, "c_push_many", vec![]).unwrap(),
        [LuaValue::Int(2), LuaValue::Int(3)]
    );
}

#[test]
fn returning_more_than_pushed_is_an_error() {
    let Some((mut g, dev)) = load_with(Calibration::default_estimates(), false, Backend::default()) else {
        return;
    };
    let e = call(&mut g, "c_short", vec![]).unwrap_err();
    assert_eq!(e, "C function returned 3 values but pushed 1");
    assert_eq!(dev.borrow().stopped.as_deref(), Some(e.as_str()));
}

#[test]
fn unsupported_member_stops_the_game_by_name() {
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_bad", vec![]).unwrap_err();
    assert!(e.contains("registerClass") && e.contains("not supported"), "{e}");
}

#[test]
fn arg_bool_is_lua_truthiness() {
    let Some(mut g) = load() else { return };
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
    let Some(mut g) = load() else { return };
    let args = vec![LuaValue::Nil, LuaValue::Bool(false), LuaValue::Int(0)];
    let want = [1, 0, 0].map(LuaValue::Int);
    assert_eq!(call(&mut g, "c_nils", args).unwrap(), want);
}

#[test]
fn floats_round_trip_through_the_vfp_registers() {
    let Some(mut g) = load() else { return };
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
    let Some(mut g) = load() else { return };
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
    let Some(mut g) = load() else { return };
    let e = call(&mut g, "c_start", vec![]).unwrap_err();
    assert!(e.contains("pd->lua->start is not supported"), "{e}");
}

#[test]
fn lua_calls_need_a_lua_game() {
    let Some(mut g) = load() else { return };
    g.state().hybrid = false;
    let (entry, root) = (g.state().image.entry, g.state().api_root);
    let e = g.call_function(entry, &[root, 1, 0]).unwrap_err().0;
    assert!(
        e.contains("lua.addFunction needs a Lua game (hybrid mode)"),
        "{e}"
    );
}

#[test]
fn non_hybrid_load_still_requires_update_callback() {
    let Some((elf, sdk)) = example() else { return };
    let dev = device(&elf, &sdk, Calibration::default_estimates());
    // hybrid-echo sets no update callback.
    let e = ArmGame::load(dev, &elf, Some(&sdk), false, Backend::default())
        .err()
        .expect("a C-only load needs an update callback");
    assert!(
        e.0.contains("the game did not call setUpdateCallback during kEventInit"),
        "{}",
        e.0
    );
}

#[test]
fn call_charges_c_cycles_once_plus_the_flat_overhead() {
    let Some((mut g, dev)) = load_with(Calibration::default_estimates(), true, Backend::default()) else {
        return;
    };
    let before = dev.borrow().ledger.clone();
    let f = addr(&mut g, "c_echo_int");
    let prefix = vec!["update main.lua:12".to_string()];
    g.call_lua_function(f, vec![LuaValue::Int(1)], &prefix).unwrap();
    // The emulated blocks of this call (reset by each call).
    let blocks = g.state().frame_cycles;
    assert!(blocks > 0.0);
    let d = dev.borrow();
    let c_after = d.ledger.frame_cycles(Category::C);
    let c_before = before.frame_cycles(Category::C);
    let want = blocks + LUA_TO_C_CALL_CYCLES;
    assert!(
        ((c_after - c_before) as f64 - want).abs() <= 1.0,
        "C cycles {} vs blocks {blocks} + overhead",
        c_after - c_before
    );
    // Nothing else is charged to Lua or the other C-side categories twice:
    // the rest of the ledger is only the pd->lua calls (Other).
    for cat in Category::ALL {
        if cat != Category::C && cat != Category::Other {
            assert_eq!(d.ledger.frame_cycles(cat), before.frame_cycles(cat), "{cat:?}");
        }
    }
    // The profile carries the same cycles, nested under the Lua caller.
    let rows = &d.profile.folded;
    assert!(
        rows.keys()
            .any(|k| k.starts_with("update main.lua:12;c_echo_int")),
        "{rows:?}"
    );
    assert!(
        rows.keys().all(|k| k.starts_with("update main.lua:12")),
        "{rows:?}"
    );
    let c_rows: u64 = rows
        .iter()
        .filter(|(k, _)| !k.contains("[lua."))
        .map(|(_, v)| v)
        .sum();
    assert!((c_rows as f64 - want).abs() <= 2.0, "profile {c_rows} vs {want}");
}

#[test]
fn spin_hits_the_watchdog() {
    // The watchdog is 10 s of device time; shrink the clock so it is quick.
    let mut cal = Calibration::builtin();
    cal.cpu_hz = 1_000_000;
    let Some((mut g, dev)) = load_with(cal, false, Backend::default()) else {
        return;
    };
    let f = addr(&mut g, "c_spin");
    let e = g.call_lua_function(f, vec![LuaValue::Int(1)], &[]).unwrap_err().0;
    assert!(e.contains("over 10 s of device time"), "{e}");
    assert_eq!(dev.borrow().stopped.as_deref(), Some(e.as_str()));
}

#[test]
fn set_update_callback_is_ignored_in_hybrid() {
    // c-stress is a C-only game that sets an update callback.
    let Some((elf, sdk)) = build("c-stress") else {
        eprintln!("PLAYDATE_SDK_PATH not set or arm-none-eabi-gcc missing; skipping");
        return;
    };
    let dev = device(&elf, &sdk, Calibration::default_estimates());
    ArmGame::load_hybrid(dev.clone(), &elf, Some(&sdk), false, Backend::default()).unwrap();
    assert!(dev
        .borrow()
        .log
        .iter()
        .any(|l| l.contains("setUpdateCallback ignored in hybrid mode")));
}

#[test]
fn heap_is_reported_after_a_call() {
    let Some((mut g, dev)) = load_with(Calibration::default_estimates(), false, Backend::default()) else {
        return;
    };
    call(&mut g, "c_echo_str", vec![LuaValue::Str(b"abc".to_vec())]).unwrap();
    assert_eq!(dev.borrow().c_heap, g.state().heap.bytes_in_use);
}

/// Runs every example function (except the ones that stop the game) on
/// `backend`; the results and the per-category ledger.
#[cfg(feature = "thumb")]
fn run_all(backend: Backend) -> Option<(Vec<Vec<LuaValue>>, Vec<u64>)> {
    let (mut g, dev) = load_with(Calibration::default_estimates(), false, backend)?;
    let calls: [(&str, Vec<LuaValue>); 7] = [
        ("c_echo_int", vec![LuaValue::Int(41)]),
        ("c_echo_str", vec![LuaValue::Str(b"a\0b".to_vec())]),
        ("c_types", vec![LuaValue::Nil, LuaValue::Float(1.5)]),
        ("c_push_many", vec![]),
        ("c_bools", vec![LuaValue::Bool(false), LuaValue::Int(0)]),
        ("c_float", vec![LuaValue::Float(1.5)]),
        ("c_misc", vec![]),
    ];
    let mut out = vec![];
    for (name, args) in calls {
        out.push(call(&mut g, name, args).unwrap());
    }
    let d = dev.borrow();
    let cycles = Category::ALL.iter().map(|c| d.ledger.frame_cycles(*c)).collect();
    Some((out, cycles))
}

#[cfg(feature = "thumb")]
#[test]
fn unicorn_and_thumb_give_identical_ledgers() {
    let Some(u) = run_all(Backend::Unicorn) else {
        return;
    };
    let t = run_all(Backend::Thumb).unwrap();
    assert!(u.1.iter().sum::<u64>() > 0);
    assert_eq!(u, t);
}
