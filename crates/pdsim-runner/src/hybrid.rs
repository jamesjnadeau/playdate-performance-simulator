//! A Lua game with a C extension: Lua owns the frame loop and calls the C
//! functions the extension registered with `pd->lua->addFunction`.

use crate::RunConfig;
use pdsim_core::{FrameStats, LuaValue};
use pdsim_device::{Game, GameError, InputScript, SharedDevice};
use pdsim_lua::{LuaGame, LuaOptions};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;

/// `main.lua` plus a `pdex.elf` whose registered functions Lua can call.
pub struct HybridGame {
    lua: LuaGame,
    /// Shared with the native closures registered in Lua.
    #[allow(dead_code)]
    arm: Rc<RefCell<pdsim_arm::ArmGame>>,
    main: String,
    elf: String,
}

/// Calls the C function at `addr`. No `Device` borrow is held across the
/// call, and a call made while another is running (C re-entering Lua) is an
/// error, not a panic.
fn call_c(
    arm: &Rc<RefCell<pdsim_arm::ArmGame>>,
    addr: u32,
    args: Vec<LuaValue>,
    stack: &[String],
) -> Result<Vec<LuaValue>, String> {
    let mut arm = arm
        .try_borrow_mut()
        .map_err(|_| "a C function cannot call back into Lua (not supported)".to_string())?;
    arm.call_lua_function(addr, args, stack).map_err(|e| e.0)
}

impl HybridGame {
    /// Creates the Lua side, loads the ELF on the same device, registers the
    /// C functions as Lua globals, then runs `main.lua`.
    pub fn load(dev: SharedDevice, elf: &Path, cfg: &RunConfig) -> Result<HybridGame, GameError> {
        let mut lua = LuaGame::create(
            dev.clone(),
            LuaOptions {
                profile: cfg.profile,
                ..Default::default()
            },
        )?;
        let mut arm =
            pdsim_arm::ArmGame::load_hybrid(dev.clone(), elf, cfg.sdk.as_deref(), cfg.profile, cfg.cpu)?;
        let regs = arm.take_registrations();
        let arm = Rc::new(RefCell::new(arm));
        let mut seen: Vec<String> = vec![];
        for (name, addr) in regs {
            if seen.contains(&name) {
                dev.borrow_mut().log_line(format!(
                    "[pdsim] c function {name} registered twice; the later one wins"
                ));
            } else {
                seen.push(name.clone());
            }
            let arm = arm.clone();
            lua.add_native(
                &name,
                Box::new(move |args, stack| call_c(&arm, addr, args, stack)),
            )?;
        }
        if seen.is_empty() {
            dev.borrow_mut().log_line(format!(
                "[pdsim] {} registered no Lua functions with pd->lua->addFunction; Lua sees none of its C functions",
                elf.display()
            ));
        }
        // C function values handed to Lua (pushFunction). The caller gets no
        // Lua stack, so these calls are profiled without a Lua parent.
        let caller_arm = arm.clone();
        lua.set_cfunction_caller(Rc::new(RefCell::new(move |addr, args| {
            call_c(&caller_arm, addr, args, &[])
        })));
        lua.run_main()?;
        let main = lua.describe().trim_start_matches("Lua game ").to_string();
        Ok(HybridGame {
            lua,
            arm,
            main,
            elf: elf.display().to_string(),
        })
    }

    /// The Lua side (for tests and tools).
    pub fn lua_game(&self) -> &LuaGame {
        &self.lua
    }
}

impl Game for HybridGame {
    fn device(&self) -> &SharedDevice {
        self.lua.device()
    }

    /// Lua's frame. `c_heap` is kept current by every C call, so the Lua
    /// frame's own heap accounting already includes it.
    fn frame(&mut self, script: Option<&InputScript>) -> Result<FrameStats, GameError> {
        self.lua.frame(script)
    }

    fn describe(&self) -> String {
        format!("Hybrid game {} + {}", self.main, self.elf)
    }
}
