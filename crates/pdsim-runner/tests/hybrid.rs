//! Hybrid (Lua + C) detection, and, when the SDK and `arm-none-eabi-gcc` are
//! available, running `examples/hybrid-echo`.

use pdsim_runner::{detect, detect_with, Force, GameKind};
use std::path::{Path, PathBuf};

/// A fresh empty folder for one test.
fn tmp(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("pdsim-hybrid-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn touch(dir: &Path, name: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), b"").unwrap();
}

#[test]
fn detect_hybrid_same_dir() {
    let d = tmp("same");
    touch(&d, "main.lua");
    touch(&d, "pdex.elf");
    assert_eq!(
        detect(&d).unwrap(),
        GameKind::Hybrid {
            source: d.clone(),
            elf: d.join("pdex.elf")
        }
    );
}

#[test]
fn detect_hybrid_in_source_subdir() {
    let d = tmp("sub");
    touch(&d.join("Source"), "main.lua");
    touch(&d.join("Source"), "pdex.elf");
    let k = detect(&d).unwrap();
    assert_eq!(
        k,
        GameKind::Hybrid {
            source: d.join("Source"),
            elf: d.join("Source/pdex.elf")
        }
    );
    assert_eq!(k.game_dir(), d.join("Source"));
}

#[test]
fn detect_elf_in_parent_is_not_hybrid() {
    let d = tmp("parent");
    touch(&d, "pdex.elf");
    touch(&d.join("Source"), "main.lua");
    assert_eq!(detect(&d).unwrap(), GameKind::Lua(d.join("Source")));
}

#[test]
fn force_lua_ignores_elf() {
    let d = tmp("force-lua");
    touch(&d, "main.lua");
    touch(&d, "pdex.elf");
    assert_eq!(
        detect_with(&d, Some(Force::Lua)).unwrap(),
        GameKind::Lua(d.clone())
    );
    // Forcing a side that is not there is an error, not a silent fallback.
    let e = tmp("force-lua-missing");
    touch(&e, "pdex.elf");
    assert!(detect_with(&e, Some(Force::Lua)).is_err());
}

#[test]
fn force_c_ignores_lua() {
    let d = tmp("force-c");
    touch(&d, "main.lua");
    touch(&d, "pdex.elf");
    assert_eq!(
        detect_with(&d, Some(Force::C)).unwrap(),
        GameKind::C(d.join("pdex.elf"))
    );
    let e = tmp("force-c-missing");
    touch(&e, "main.lua");
    assert!(detect_with(&e, Some(Force::C)).is_err());
}

#[test]
fn direct_elf_path_is_c() {
    let d = tmp("direct-elf");
    touch(&d, "main.lua");
    touch(&d, "pdex.elf");
    assert_eq!(
        detect(&d.join("pdex.elf")).unwrap(),
        GameKind::C(d.join("pdex.elf"))
    );
}

#[test]
fn direct_main_lua_is_lua() {
    let d = tmp("direct-lua");
    touch(&d, "main.lua");
    touch(&d, "pdex.elf");
    assert_eq!(detect(&d.join("main.lua")).unwrap(), GameKind::Lua(d.clone()));
}

#[cfg(not(any(feature = "c-games", feature = "thumb")))]
#[test]
fn both_files_without_c_support_run_lua_only_with_a_warning() {
    let d = tmp("no-c");
    std::fs::write(d.join("main.lua"), "function playdate.update() end").unwrap();
    touch(&d, "pdex.elf");
    let cfg = pdsim_runner::RunConfig {
        data_dir: Some(d.join("data")),
        ..Default::default()
    };
    let mut g = pdsim_runner::load(&d, &cfg).unwrap();
    assert!(g.describe().starts_with("Lua game"), "{}", g.describe());
    g.frame(None).unwrap();
    let dev = g.device().borrow();
    assert!(
        dev.log.iter().any(|l| l.contains("no C support")),
        "{:?}",
        dev.log
    );
}

#[cfg(any(feature = "c-games", feature = "thumb"))]
mod with_c {
    use super::*;
    use pdsim_core::{Category, Report};
    use pdsim_device::{Device, Game};
    use pdsim_runner::{HybridGame, RunConfig};
    use std::process::Command;
    use std::sync::Mutex;

    /// Builds `examples/<name>`; the ELF and the SDK path, or `None`
    /// (printing why) when the SDK or the compiler is missing.
    fn build(name: &str) -> Option<(PathBuf, PathBuf)> {
        type Built = Vec<(String, Option<(PathBuf, PathBuf)>)>;
        static BUILT: Mutex<Built> = Mutex::new(vec![]);
        let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, r)) = built.iter().find(|(n, _)| n == name) {
            return r.clone();
        }
        let r = (|| {
            let Some(sdk) = Device::sdk_from_env() else {
                eprintln!("PLAYDATE_SDK_PATH not set; skipping");
                return None;
            };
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

    /// A game folder with `lua` as main.lua and the ELF of example `elf_of`.
    fn game(name: &str, lua: &str, elf_of: &str) -> Option<(PathBuf, RunConfig)> {
        let (elf, sdk) = build(elf_of)?;
        let d = tmp(name);
        std::fs::write(d.join("main.lua"), lua).unwrap();
        std::fs::copy(&elf, d.join("pdex.elf")).unwrap();
        let cfg = RunConfig {
            sdk: Some(sdk),
            data_dir: Some(d.join("data")),
            ..RunConfig::default()
        };
        Some((d, cfg))
    }

    fn open(dir: &Path, cfg: &RunConfig) -> HybridGame {
        let dev = Device::new(
            cfg.calibration.clone(),
            dir,
            cfg.data_dir.as_ref().unwrap(),
            cfg.sdk.clone(),
        )
        .shared();
        HybridGame::load(dev, &dir.join("pdex.elf"), cfg).unwrap()
    }

    #[test]
    fn hybrid_example_runs_and_calls_c() {
        let Some((elf, sdk)) = build("hybrid-echo") else {
            return;
        };
        let ex = elf.parent().unwrap().to_path_buf();
        let cfg = RunConfig {
            sdk: Some(sdk),
            data_dir: Some(tmp("example-data")),
            ..RunConfig::default()
        };
        assert!(matches!(detect(&ex).unwrap(), GameKind::Hybrid { .. }));
        let dev = Device::new(
            cfg.calibration.clone(),
            &ex,
            cfg.data_dir.as_ref().unwrap(),
            cfg.sdk.clone(),
        )
        .shared();
        let mut g = HybridGame::load(dev, &elf, &cfg).unwrap();
        assert!(g.describe().starts_with("Hybrid game "), "{}", g.describe());
        assert!(g.describe().contains("main.lua + ") && g.describe().ends_with("pdex.elf"));
        let mut frames = vec![];
        for _ in 0..5 {
            frames.push(g.frame(None).unwrap());
        }
        // C computed frames + 1 on the 5th frame.
        let v: i64 = g.lua_game().lua().globals().get("echo_result").unwrap();
        assert_eq!(v, 6);
        let hot = g.device().borrow().hotspots.clone();
        let r = Report::build("t", true, &frames, &hot);
        assert!(frames.iter().all(|f| f.cycles.get(Category::C) > 0));
        assert!(r.avg_category_ms[&Category::C] > 0.0);
        assert!(
            r.hotspots.iter().any(|h| h.name == "c_echo_int"),
            "{:?}",
            r.hotspots
        );
    }

    #[test]
    fn c_fault_stops_game_with_context() {
        let src = "function spinner() c_spin(1) end\nfunction playdate.update() spinner() end\n";
        let Some((d, mut cfg)) = game("spin", src, "hybrid-echo") else {
            return;
        };
        // The watchdog is 10 s of device time; shrink the clock.
        cfg.calibration.cpu_hz = 1_000_000;
        let mut g = open(&d, &cfg);
        let e = g.frame(None).unwrap_err().0;
        assert!(e.contains("over 10 s of device time"), "{e}");
        assert!(e.contains("spinner"), "{e}");
        // The game stays stopped.
        assert!(g.frame(None).is_err());
    }

    #[test]
    fn unsupported_call_error_names_function() {
        let src = "function playdate.update() c_bad() end\n";
        let Some((d, cfg)) = game("bad", src, "hybrid-echo") else {
            return;
        };
        let mut g = open(&d, &cfg);
        let e = g.frame(None).unwrap_err().0;
        assert!(e.contains("registerClass"), "{e}");
    }

    #[test]
    fn report_memory_has_both_heaps() {
        let src = "function playdate.update() local s = c_echo_str('hello'); t = {s, {}} end\n";
        let Some((d, cfg)) = game("mem", src, "hybrid-echo") else {
            return;
        };
        let mut g = open(&d, &cfg);
        let f = g.frame(None).unwrap();
        assert!(f.memory.lua_heap > 0, "{:?}", f.memory);
        assert!(f.memory.c_heap > 0, "{:?}", f.memory);
        let r = Report::build("t", true, std::slice::from_ref(&f), &g.device().borrow().hotspots);
        assert!(r.peak_memory >= f.memory.lua_heap + f.memory.c_heap);
    }

    #[test]
    fn no_registrations_warns() {
        // c-stress registers no Lua functions.
        let src = "function playdate.update() assert(c_echo_int == nil) end\n";
        let Some((d, cfg)) = game("noreg", src, "c-stress") else {
            return;
        };
        let mut g = open(&d, &cfg);
        g.frame(None).unwrap();
        let dev = g.device().borrow();
        assert!(
            dev.log.iter().any(|l| l.contains("registered no Lua functions")),
            "{:?}",
            dev.log
        );
    }

    #[test]
    fn c_function_value_returned_to_lua_is_callable() {
        // c_misc returns a C function value (pushFunction); Lua can call it.
        let src = "function playdate.update() local _, _, _, _, f = c_misc(); r = f(3) end\n";
        let Some((d, cfg)) = game("fnval", src, "hybrid-echo") else {
            return;
        };
        let mut g = open(&d, &cfg);
        g.frame(None).unwrap();
        let r: i64 = g.lua_game().lua().globals().get("r").unwrap();
        assert_eq!(r, 4);
    }

    /// The watch item: nothing is charged twice or lost between the Lua
    /// side (VM counters) and the C side (charged by the ARM game).
    #[test]
    fn hybrid_frame_is_lua_work_plus_c_cycles_only() {
        let Some((elf, sdk)) = build("hybrid-echo") else {
            return;
        };
        let ex = elf.parent().unwrap().to_path_buf();
        let cfg = RunConfig {
            sdk: Some(sdk.clone()),
            data_dir: Some(tmp("cycles-data")),
            ..RunConfig::default()
        };
        // Cost of one c_echo_int call, measured on its own: C cycles of the
        // blocks plus the flat overhead.
        let one = {
            let dev = Device::new(
                cfg.calibration.clone(),
                &ex,
                &tmp("cycles-one"),
                Some(sdk.clone()),
            )
            .shared();
            let mut arm =
                pdsim_arm::ArmGame::load_hybrid(dev.clone(), &elf, Some(&sdk), false, cfg.cpu).unwrap();
            let addr = arm
                .take_registrations()
                .into_iter()
                .find(|(n, _)| n == "c_echo_int")
                .unwrap()
                .1;
            let mut costs = vec![];
            for i in 0..3 {
                let before = dev.borrow().ledger.frame_cycles(Category::C);
                arm.call_lua_function(addr, vec![pdsim_core::LuaValue::Int(i)], &[])
                    .unwrap();
                costs.push(dev.borrow().ledger.frame_cycles(Category::C) - before);
            }
            // Block cycles are rounded when charged: allow 1 cycle of jitter.
            assert!(costs.iter().all(|c| c.abs_diff(costs[0]) <= 1), "{costs:?}");
            assert!(costs[0] as f64 > pdsim_arm::emu::LUA_TO_C_CALL_CYCLES);
            costs[0]
        };

        // The same Lua game with no-op natives instead of the C functions.
        let base_dir = tmp("cycles-base");
        std::fs::copy(ex.join("main.lua"), base_dir.join("main.lua")).unwrap();
        let dev = Device::new(
            cfg.calibration.clone(),
            &base_dir,
            &tmp("cycles-base-data"),
            Some(sdk),
        )
        .shared();
        let mut base = pdsim_lua::LuaGame::create(dev, pdsim_lua::LuaOptions::default()).unwrap();
        use pdsim_core::LuaValue as V;
        let add = |b: &mut pdsim_lua::LuaGame, n: &str, f: fn(Vec<V>) -> Vec<V>| {
            b.add_native(n, Box::new(move |a, _| Ok(f(a)))).unwrap();
        };
        add(&mut base, "c_echo_int", |a| match a.first() {
            Some(V::Int(i)) => vec![V::Int(i + 1)],
            _ => vec![V::Int(0)],
        });
        // Same results as the C functions, so the Lua work is identical.
        add(&mut base, "c_echo_str", |a| match a.first() {
            Some(V::Str(s)) => vec![V::Str([s.as_slice(), b"!"].concat())],
            _ => vec![],
        });
        add(&mut base, "c_types", |_| (0..6).map(V::Int).collect());
        add(&mut base, "c_push_many", |_| vec![V::Int(2), V::Int(3)]);
        base.run_main().unwrap();

        let mut hyb = HybridGame::load(
            Device::new(
                cfg.calibration.clone(),
                &ex,
                cfg.data_dir.as_ref().unwrap(),
                cfg.sdk.clone(),
            )
            .shared(),
            &elf,
            &cfg,
        )
        .unwrap();
        for i in 0..5 {
            let h = hyb.frame(None).unwrap();
            let b = base.frame(None).unwrap();
            for cat in Category::ALL {
                match cat {
                    // Lua, Gc, Gfx, Display, ...: identical to the same Lua work.
                    c if c != Category::C && c != Category::Other => {
                        assert_eq!(h.cycles.get(c), b.cycles.get(c), "frame {i} {c:?}");
                    }
                    Category::C => {
                        // One c_echo_int call per frame: exactly its own cost.
                        assert_eq!(b.cycles.get(Category::C), 0);
                        let got = h.cycles.get(Category::C) as i64;
                        assert!(
                            (got - one as i64).abs() <= 2,
                            "frame {i}: C {got} vs one call {one}"
                        );
                    }
                    _ => assert!(h.cycles.get(cat) >= b.cycles.get(cat), "frame {i} {cat:?}"),
                }
            }
        }
    }
}
