//! Native functions registered on a LuaGame, and create/run_main.

use pdsim_core::{Calibration, LuaValue};
use pdsim_device::Device;
use pdsim_lua::{LuaGame, LuaOptions};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

struct TempGame {
    dir: PathBuf,
}

impl TempGame {
    fn new(name: &str, main: &str) -> TempGame {
        let dir = std::env::temp_dir().join(format!("pdsim-native-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("game")).unwrap();
        std::fs::create_dir_all(dir.join("data")).unwrap();
        std::fs::write(dir.join("game/main.lua"), main).unwrap();
        TempGame { dir }
    }

    fn dev(&self) -> pdsim_device::SharedDevice {
        Device::new(
            Calibration::default_estimates(),
            &self.dir.join("game"),
            &self.dir.join("data"),
            None,
        )
        .shared()
    }

    fn create(&self) -> LuaGame {
        LuaGame::create(self.dev(), LuaOptions::default()).unwrap()
    }
}

impl Drop for TempGame {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn global_i64(g: &LuaGame, name: &str) -> Option<i64> {
    g.lua().globals().get::<Option<i64>>(name).unwrap()
}

#[test]
fn add_native_is_callable_from_lua() {
    let t = TempGame::new("double", "result = double(21)\nfunction playdate.update() end\n");
    let mut g = t.create();
    g.add_native(
        "double",
        Box::new(|args, _| match args.as_slice() {
            [LuaValue::Int(n)] => Ok(vec![LuaValue::Int(n * 2)]),
            other => Err(format!("bad args {other:?}")),
        }),
    )
    .unwrap();
    g.run_main().unwrap();
    assert_eq!(global_i64(&g, "result"), Some(42));
}

#[test]
fn native_sees_all_value_types() {
    let t = TempGame::new(
        "types",
        "seen(nil, true, 3, 2.5, \"a\\0b\")\nseen({})\nfunction playdate.update() end\n",
    );
    let mut g = t.create();
    let calls: Rc<RefCell<Vec<Vec<LuaValue>>>> = Rc::default();
    let c = calls.clone();
    g.add_native(
        "seen",
        Box::new(move |args, _| {
            c.borrow_mut().push(args);
            Ok(vec![])
        }),
    )
    .unwrap();
    g.run_main().unwrap();
    let calls = calls.borrow();
    assert_eq!(
        calls[0],
        vec![
            LuaValue::Nil,
            LuaValue::Bool(true),
            LuaValue::Int(3),
            LuaValue::Float(2.5),
            LuaValue::Str(b"a\0b".to_vec())
        ]
    );
    assert_eq!(calls[1], vec![LuaValue::Other(5)]);
}

#[test]
fn native_error_becomes_lua_error() {
    let t = TempGame::new(
        "err",
        "ok, msg = pcall(fail)\nmsg = tostring(msg)\nfunction playdate.update() end\n",
    );
    let mut g = t.create();
    g.add_native("fail", Box::new(|_, _| Err("boom".into()))).unwrap();
    g.run_main().unwrap();
    let ok: bool = g.lua().globals().get("ok").unwrap();
    let msg: String = g.lua().globals().get("msg").unwrap();
    assert!(!ok);
    assert!(msg.contains("boom"), "{msg}");
}

#[test]
fn native_sees_calling_lua_function_in_stack() {
    let t = TempGame::new(
        "stack",
        "function outer() probe() end\nouter()\nfunction playdate.update() end\n",
    );
    let mut g = t.create();
    let stacks: Rc<RefCell<Vec<Vec<String>>>> = Rc::default();
    let s = stacks.clone();
    g.add_native(
        "probe",
        Box::new(move |_, stack| {
            s.borrow_mut().push(stack.to_vec());
            Ok(vec![])
        }),
    )
    .unwrap();
    g.run_main().unwrap();
    let stacks = stacks.borrow();
    assert!(!stacks[0].is_empty());
    assert!(
        stacks[0].iter().any(|f| f.starts_with("outer ")),
        "{:?}",
        stacks[0]
    );
}

#[test]
fn returned_cfunction_calls_caller_with_address() {
    let t = TempGame::new("cfn", "f = mk()\nresult = f(4)\nfunction playdate.update() end\n");
    let mut g = t.create();
    g.add_native("mk", Box::new(|_, _| Ok(vec![LuaValue::CFunction(0x1234)])))
        .unwrap();
    g.set_cfunction_caller(Rc::new(RefCell::new(|addr: u32, args: Vec<LuaValue>| {
        match (addr, args.as_slice()) {
            (0x1234, [LuaValue::Int(n)]) => Ok(vec![LuaValue::Int(n + 1)]),
            _ => Err("unexpected".to_string()),
        }
    })));
    g.run_main().unwrap();
    assert_eq!(global_i64(&g, "result"), Some(5));
}

#[test]
fn load_still_runs_main() {
    let t = TempGame::new("load", "ran = 1\nfunction playdate.update() end\n");
    let g = LuaGame::load(t.dev(), LuaOptions::default()).unwrap();
    assert_eq!(global_i64(&g, "ran"), Some(1));
}

#[test]
fn create_does_not_run_main() {
    let t = TempGame::new("create", "ran = 1\nfunction playdate.update() end\n");
    let mut g = t.create();
    assert_eq!(global_i64(&g, "ran"), None);
    g.run_main().unwrap();
    assert_eq!(global_i64(&g, "ran"), Some(1));
}

#[test]
fn reentered_cfunction_is_a_lua_error_not_a_panic() {
    let t = TempGame::new(
        "reenter",
        "f = mk()\n\
         function inner() inner_ok, inner_msg = pcall(f); inner_msg = tostring(inner_msg) end\n\
         f()\n\
         function playdate.update() end\n",
    );
    let mut g = t.create();
    g.add_native("mk", Box::new(|_, _| Ok(vec![LuaValue::CFunction(1)])))
        .unwrap();
    let lua = g.lua().clone();
    g.set_cfunction_caller(Rc::new(RefCell::new(move |_: u32, _: Vec<LuaValue>| {
        // Like ARM code calling back into Lua, which calls the CFunction again.
        lua.globals()
            .get::<mlua::Function>("inner")
            .unwrap()
            .call::<()>(())
            .map_err(|e| e.to_string())?;
        Ok(vec![])
    })));
    g.run_main().unwrap();
    let ok: bool = g.lua().globals().get("inner_ok").unwrap();
    let msg: String = g.lua().globals().get("inner_msg").unwrap();
    assert!(!ok);
    assert!(msg.contains("re-entered"), "{msg}");
}
