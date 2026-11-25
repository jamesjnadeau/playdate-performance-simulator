# Hybrid (Lua + C) Games Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Run a game that has both `main.lua` and `pdex.elf`: C functions registered with `pd->lua->addFunction` are callable from Lua, with cycles on the shared virtual clock.

**Architecture:** A new `HybridGame` in `pdsim-runner` owns one `LuaGame` and one `ArmGame` over a shared `Device`. Arguments and results cross the boundary as plain data (`LuaValue`, defined in `pdsim-core`), so `pdsim-lua` and `pdsim-arm` stay independent and no live bridge or shared ownership of the Lua state is needed. The ARM side records registrations and reads/writes an argument frame; the runner turns each registration into a Lua function that calls `ArmGame::call_lua_function`.

**Tech Stack:** Rust workspace, mlua (Lua 5.4), Unicorn and the pure-Rust Thumb CPU backends, Playdate SDK 3.1.2 headers (`C_API/pd_api/pd_api_lua.h`), `arm-none-eabi-gcc` for the test example.

**Spec:** `docs/superpowers/specs/2026-11-25-hybrid-games-design.md`. This plan changes one spec decision: the spec's "bridge trait" is replaced by the data-only frame above (simpler, same behavior). Task 6 updates the spec to match.

## Global Constraints

- Hybrid is chosen when `main.lua` and `pdex.elf` are in the same folder (`dir` or `dir/Source`). `--lua-only` / `--c-only` force one side. A direct `pdex.elf` path means C-only; a direct `main.lua` path means Lua-only.
- Lua owns the frame loop. A C `setUpdateCallback` in hybrid mode is ignored with a logged warning.
- `pd->lua` implemented: `addFunction`, `pushFunction`, `getArgCount`, `getArgType`, `argIsNil`, `getArgBool`, `getArgInt`, `getArgFloat`, `getArgString`, `getArgBytes`, `pushNil`, `pushBool`, `pushInt`, `pushFloat`, `pushString`, `pushBytes`. Argument positions are 1-based.
- Every other `pd->lua` member (`callFunction_deprecated`, `registerClass`, `indexMetatable`, `pushObject`, `getArgObject`, `retainObject`, `releaseObject`, `setUserValue`, `getUserValue`, `getBitmap`, `getSprite`, `pushBitmap`, `pushSprite`, `callFunction`, `start`, `stop`) stops the game with an error naming the function.
- Strings handed to C come from `ArmState::scratch()`, never the ARM heap (it would change `c_heap`).
- Events sent: `kEventInit` (0), then `kEventInitLua` (1). No Lock/Pause/Terminate.
- C cycles from Lua calls stay in `Category::C`. `pd->lua` calls and the Lua-to-C call overhead use a flat placeholder charge, documented as unmeasured in `docs/accuracy.md`.
- Existing Lua-only and C-only reports must not change. Never hold a `Device` `RefMut` across an ARM call.
- Hybrid code sits behind `cfg(any(feature = "c-games", feature = "thumb"))`; without them a folder with both files runs Lua-only with a warning.
- Tests that need the SDK or `arm-none-eabi-gcc` skip with a message when absent (pattern: `build_example()` in `crates/pdsim-arm/tests/c_game.rs`).

## Review Focus

- A C function faults or runs past the watchdog mid-call: the game stops with the Lua traceback plus the crash text, not a hang or panic.
- C returns a count larger than what it pushed, or pushes more than it returns: Lua gets the top N values; count > pushed gives an error, not garbage.
- A Lua argument of the wrong type (`getArgInt` on a string, on a float, a position past `getArgCount`): defined results (0 / empty / nil), no panic.
- Strings with embedded NULs or non-UTF-8 bytes through `pushString`/`pushBytes`/`getArgBytes`: round-trip intact via bytes; a huge `getArgBytes` doesn't wrap over earlier scratch pointers.
- Committed `pdex.elf` that doesn't call `addFunction` or was built for another SDK: loads without crashing, Lua sees the functions as nil, with a warning if the ELF registers nothing.
- The same function name registered twice: the later registration wins, with a logged line.

---

### Task 1: Shared value type and a Lua game that can be created before `main.lua` runs

**Files:**
- Create: `crates/pdsim-core/src/luaval.rs` (and `pub mod luaval; pub use luaval::LuaValue;` in `crates/pdsim-core/src/lib.rs`)
- Modify: `crates/pdsim-lua/src/game.rs` (split `LuaGame::load`)
- Test: `crates/pdsim-lua/tests/native_functions.rs`

**Interfaces:**
- Produces, in `pdsim-core`:
  ```rust
  #[derive(Debug, Clone, PartialEq)]
  pub enum LuaValue { Nil, Bool(bool), Int(i32), Float(f32), Str(Vec<u8>), CFunction(u32), Other(u32) }
  // Other(n): a Lua type the C API subset can't represent; n is the SDK's `enum LuaType` value (table, thread, ...)
  ```
- Produces, in `pdsim-lua`:
  ```rust
  pub type NativeFn = Box<dyn FnMut(Vec<LuaValue>) -> Result<Vec<LuaValue>, String>>;
  impl LuaGame {
      pub fn create(dev: SharedDevice, opts: LuaOptions) -> Result<LuaGame, GameError>; // VM, API, import(); main.lua NOT run
      pub fn run_main(&mut self) -> Result<(), GameError>;                              // runs main.lua, sets frame_fn and launch_cycles
      pub fn add_native(&mut self, name: &str, f: NativeFn) -> Result<(), GameError>;    // global function `name`
      pub fn load(dev: SharedDevice, opts: LuaOptions) -> Result<LuaGame, GameError>;   // unchanged behavior: create + run_main
  }
  ```
  A `CFunction(addr)` value returned by a native function becomes a Lua function that calls the same native dispatcher with that address; spell this as an extra hook: `pub fn set_cfunction_caller(&mut self, f: Rc<RefCell<dyn FnMut(u32, Vec<LuaValue>) -> Result<Vec<LuaValue>, String>>>)`.

- [ ] **Step 1: Write failing tests** in `native_functions.rs` (use `Device::new` with a temp dir and a one-file `main.lua`): `add_native_is_callable_from_lua` (native `double(n)` returns `Int(n*2)`; `main.lua` stores `print(double(21))` result in a global and the test reads `42`), `native_sees_all_value_types` (call with `nil, true, 3, 2.5, "a\0b"` → `[Nil, Bool(true), Int(3), Float(2.5), Str(b"a\0b")]`; a table argument arrives as `Other(5)`), `native_error_becomes_lua_error` (returns `Err("boom")`; `pcall` in Lua sees a message containing `boom`), `load_still_runs_main` (existing behavior), `create_does_not_run_main` (a global set by `main.lua` is nil after `create`, set after `run_main`).
- [ ] **Step 2: Run** `cargo test -p pdsim-lua --test native_functions`. Expected: compile failure (`create`, `add_native` undefined).
- [ ] **Step 3: Implement** `LuaValue` in `pdsim-core`, then the four `LuaGame` methods. `load` becomes `create` + `run_main`; the body of today's `load` after `install_import` moves into `run_main`, including the sampling hook, `launch_cycles` and `frame_fn`. Lua integers map to `Int` (wrap to i32), Lua floats to `Float`, numbers-as-strings are not coerced. `add_native` charges the existing Lua native-call overhead through the same path `Ctx::api` uses.
- [ ] **Step 4: Run** `cargo test -p pdsim-lua && cargo test -p pdsim-core`. Expected: all pass, including every pre-existing test (reports unchanged).
- [ ] **Step 5: Commit** `git commit -m "feat(lua): create LuaGame before main.lua and register native functions"`

### Task 2: The `pd->lua` subset and a hybrid example

**Files:**
- Create: `examples/hybrid-echo/` (`Makefile` copied from `examples/c-stress`, `src/main.c`, `Source/main.lua`, `Source/pdxinfo`, `README.md`)
- Modify: `crates/pdsim-arm/src/emu.rs` (`ArmState` fields), `crates/pdsim-arm/src/api.rs` (`run` match arms)
- Test: `crates/pdsim-arm/tests/lua_api.rs`

**Interfaces:**
- Produces on `ArmState`:
  ```rust
  pub lua_args: Vec<LuaValue>;            // current call's arguments
  pub lua_rets: Vec<LuaValue>;            // values pushed by the current call
  pub lua_registered: Vec<(String, u32)>; // (name, ARM address) from addFunction, drained by the caller
  pub hybrid: bool;                       // set by the loader; selects hybrid behavior below
  ```
- Behavior in `api.rs::run`, one arm per implemented name (`lua.addFunction`, `lua.getArgInt`, ...): getters read `lua_args` (1-based; out of range or wrong type returns 0 / null / `kTypeNil`; `getArgInt` on a float truncates; `getArgString` copies bytes plus a NUL into `st.scratch(len + 1)`; `getArgBytes` also writes `*outlen`); pushes append to `lua_rets`; `addFunction` pushes to `lua_registered`, writes 0 to `*outErr` if non-null and returns 1; `pushFunction(f)` appends `CFunction(f)`. When `!st.hybrid`, `addFunction` and every other `lua.*` name stop with `"C API lua.<member> needs a Lua game (hybrid mode)"` instead of the old silent stub. Unsupported names set `st.error = Some("pd->lua-><member> is not supported by the simulator yet")`, using the member name from the header.
- Scratch guard: a single request larger than `API_SIZE - (SCRATCH_ADDR - API_BASE)` sets `st.error` naming `getArgString/getArgBytes` and the size.
- `getArgType` values come from the SDK header `enum LuaType` (read the numeric values from `pd_api_lua.h`; do not guess).

- [ ] **Step 1: Write the example.** `main.c`: in `kEventInitLua` register `c_echo_int(n)` (returns `n+1`), `c_echo_str(s)` (returns `s .. "!"` built in C), `c_types()` (returns the `getArgType` of each of its args as ints), `c_push_many()` (pushes 3 ints, returns 2), `c_bad()` (calls `pd->lua->registerClass`), `c_spin()` (loops reading args forever). `main.lua` calls them and prints results on `playdate.update`.
- [ ] **Step 2: Write failing tests** in `lua_api.rs` (skip without SDK/gcc; build the example like `c_game.rs`): load with `ArmGame::load_hybrid` (added in Task 3 — for this task call `ArmGame::load` with `st.hybrid` set through a `#[doc(hidden)] set_hybrid(&mut self, bool)` and send `kEventInitLua` via `call_function(entry, &[api_root, 1, 0])`), then assert `state().lua_registered` names equal `["c_echo_int","c_echo_str","c_types","c_push_many","c_bad","c_spin"]`; set `lua_args = [Int(41)]`, call the registered address, assert `lua_rets == [Int(42)]`; the same for strings with an embedded NUL via `getArgBytes`/`pushBytes`; `c_types` with `[Nil, Bool(true), Int(1), Float(1.5), Str(..), Other(5)]` returns the header's enum values; `c_bad` returns `Err` containing `registerClass`; a non-hybrid load calling `addFunction` fails with the "needs a Lua game" text.
- [ ] **Step 3: Run** `cargo test -p pdsim-arm --test lua_api`. Expected: FAIL (arms missing; the old stub returns 0).
- [ ] **Step 4: Implement** the fields, the arms, the guard and `set_hybrid`. Generate the unsupported-name list from the parsed `Layout` (`playdate_lua` struct members) rather than hard-coding it, so a future SDK member also errors by name.
- [ ] **Step 5: Run** `cargo test -p pdsim-arm`. Expected: all pass, including `c_game`, `thumb_vs_unicorn` and `lockstep` unchanged.
- [ ] **Step 6: Commit** `git commit -m "feat(arm): pd->lua argument/push subset and hybrid example"`

### Task 3: Hybrid startup and Lua-to-C calls in `ArmGame`

**Files:**
- Modify: `crates/pdsim-arm/src/emu.rs` (`load`, new methods, `flush_profile`)
- Test: `crates/pdsim-arm/tests/lua_api.rs`

**Interfaces:**
- Consumes: Task 2's `ArmState` fields.
- Produces:
  ```rust
  impl ArmGame {
      pub fn load_hybrid(dev: SharedDevice, elf: &Path, sdk: Option<&Path>, profile: bool, backend: Backend) -> Result<ArmGame, GameError>;
      pub fn take_registrations(&mut self) -> Vec<(String, u32)>;
      pub fn call_lua_function(&mut self, addr: u32, args: Vec<LuaValue>, lua_stack: &[String]) -> Result<Vec<LuaValue>, GameError>;
  }
  ```
  `load_hybrid` does what `load` does but sends `kEventInit` then `kEventInitLua` (both through `top_call(entry, &[api_root, event, 0])`), skips the "no update callback" error, and logs `setUpdateCallback ignored in hybrid mode` if the game set one. `load` keeps its error for C-only.
- `call_lua_function`: clears `lua_rets`, sets `lua_args`, `top_call(addr, &[])`, takes r0 as N (a `u32`); if `N > lua_rets.len()` returns `Err("C function returned N values but pushed M")`; otherwise returns the last N of `lua_rets`. Then `sync()` and `flush_profile` with `lua_stack` prefixed to every C stack so C rows nest under the calling Lua function. On error sets `dev.stopped`. Charges the flat placeholder overhead via `Category::C` once per call.

- [ ] **Step 1: Write failing tests** (extend `lua_api.rs`, replacing Task 2's workaround with `load_hybrid`): `registrations_after_init_lua` (`take_registrations` returns the six names once, then empty), `call_returns_top_n` (`c_push_many` returns exactly 2 values: the last two pushed), `call_charges_c_cycles` (Category::C cycles in the device ledger increase and a hotspot named `c_echo_int` exists whose stack starts with the given prefix `["update main.lua:12"]`), `spin_hits_the_watchdog` (`c_spin` returns `Err` and `dev.stopped` is set), `non_hybrid_load_still_requires_update_callback` (existing message intact), `set_update_callback_is_ignored_in_hybrid` (the log line appears, load succeeds).
- [ ] **Step 2: Run** `cargo test -p pdsim-arm --test lua_api`. Expected: compile failure.
- [ ] **Step 3: Implement** the three methods, factoring the shared part of `load` into a private helper rather than duplicating it. Extend `flush_profile` with an internal `prefix: &[String]` parameter (empty for existing callers, so C-only reports are byte-identical).
- [ ] **Step 4: Run** `cargo test -p pdsim-arm` and, with both features, `cargo test -p pdsim-arm --features thumb`. Expected: all pass; Unicorn and Thumb give identical ledgers for the example calls.
- [ ] **Step 5: Commit** `git commit -m "feat(arm): load_hybrid and call_lua_function"`

### Task 4: `HybridGame` and detection in the runner

**Files:**
- Modify: `crates/pdsim-runner/src/lib.rs`
- Create: `crates/pdsim-runner/src/hybrid.rs`
- Test: `crates/pdsim-runner/tests/hybrid.rs`

**Interfaces:**
- Consumes: `LuaGame::{create, run_main, add_native, set_cfunction_caller}`, `ArmGame::{load_hybrid, take_registrations, call_lua_function}`.
- Produces:
  ```rust
  pub enum GameKind { Lua(PathBuf), C(PathBuf), Hybrid { source: PathBuf, elf: PathBuf } }
  pub enum Force { Lua, C }
  pub fn detect(path: &Path) -> Result<GameKind, GameError>;            // unchanged signature
  pub fn detect_with(path: &Path, force: Option<Force>) -> Result<GameKind, GameError>;
  // RunConfig gains: pub force: Option<Force>   (default None)
  ```
  `HybridGame` implements `Game`; `describe()` returns `"Hybrid game <main.lua> + <pdex.elf>"`. `GameKind::game_dir()` returns `source` for `Hybrid`.
- `HybridGame::load` order: Device, `LuaGame::create`, `ArmGame::load_hybrid` (shares the device), drain `take_registrations`, `add_native` for each (duplicate name: later wins, log `[pdsim] c function <name> registered twice`), warn if none registered, then `run_main`. The native closure holds `Rc<RefCell<ArmGame>>`, converts `Vec<LuaValue>` through `call_lua_function(addr, args, &lua_stack)` (the current Lua stack names, from `Ctx`), and forwards `Err` as the native's `Err`. `frame` is `LuaGame::frame` with the C heap added: after it returns, set `dev.c_heap` from `ArmGame::state().heap.bytes_in_use` before `end_frame`'s heap accounting runs; follow the existing split in `LuaGame::frame` (do not call `begin_frame`/`end_frame` twice).

- [ ] **Step 1: Write failing tests**: `detect_hybrid_same_dir` (temp dir with empty `main.lua` and `pdex.elf` → `Hybrid`), `detect_hybrid_in_source_subdir`, `detect_elf_in_parent_is_not_hybrid` (`pdex.elf` in `dir`, `main.lua` in `dir/Source` → `Lua`), `force_lua_ignores_elf`, `force_c_ignores_lua`, `direct_elf_path_is_c`, `direct_main_lua_is_lua`. SDK-gated: `hybrid_example_runs_and_calls_c` (load `examples/hybrid-echo`, run 5 frames, read the Lua global the example writes, assert it equals the value C computed; assert the report has `Category::C` cycles > 0 and hotspot `c_echo_int`), `c_fault_stops_game_with_context` (`c_spin` → `frame` returns `Err` whose text contains both the C error and a Lua function name), `unsupported_call_error_names_function` (`c_bad` → error contains `registerClass`), `report_memory_has_both_heaps` (`peak_memory` ledger shows Lua heap and `c_heap` both > 0), `no_registrations_warns` (an ELF that doesn't call `addFunction`; use `examples/c-stress` plus a `main.lua` copy in a temp dir; log line present).
- [ ] **Step 2: Run** `cargo test -p pdsim-runner`. Expected: compile failure.
- [ ] **Step 3: Implement** `detect_with`, the `Hybrid` variant, `hybrid.rs` and `load` dispatch. Without `c-games`/`thumb`, `Hybrid` detection returns `Lua(source)` and pushes a warning line instead.
- [ ] **Step 4: Run** `cargo test -p pdsim-runner` and `cargo test --workspace`. Expected: all pass; also `cargo build -p pdsim-runner --no-default-features` compiles.
- [ ] **Step 5: Commit** `git commit -m "feat(runner): HybridGame and hybrid detection"`

### Task 5: CLI, app, session and wasm entry points

**Files:**
- Modify: `crates/pdsim-cli/src/main.rs` (flags), any caller of `pdsim_runner::load`/`detect` found by `grep -rn "pdsim_runner" crates app/src-tauri` (session server, Tauri app, `pdsim-wasm`)
- Test: `crates/pdsim-cli/tests/` (add `hybrid_cli.rs`)

**Interfaces:**
- Consumes: `RunConfig.force`.
- Produces: `pdsim run --lua-only` and `--c-only` (mutually exclusive; clap `conflicts_with`). The `pdsim run` summary line says `Hybrid game ...`. The session protocol's game description (docs/session-protocol.md) carries the new text with no schema change.

- [ ] **Step 1: Write failing tests**: `lua_only_and_c_only_conflict` (exit code 2), `lua_only_runs_hybrid_folder_without_c_functions` (SDK-gated; output has no `Category::C` cycles), `hybrid_summary_names_both_files`.
- [ ] **Step 2: Run** `cargo test -p pdsim-cli`. Expected: FAIL (flags unknown).
- [ ] **Step 3: Implement** the flags. In the browser build (`pdsim-wasm`), a dropped folder containing both files uses the same `detect_with(None)`; check how the dropped-game path is built and make sure the Thumb backend is used and the existing "Load your SDK folder" message still appears. Do not change the app UI beyond the description string.
- [ ] **Step 4: Run** `cargo test --workspace` and `cargo clippy --workspace --all-targets -- -D warnings`. Expected: clean. If an emscripten toolchain is installed, also `scripts/wasm-parity.sh`.
- [ ] **Step 5: Commit** `git commit -m "feat(cli): --lua-only and --c-only, hybrid description"`

### Task 6: Run the Mochiko Engine Test, then docs

**Files:**
- Modify: `docs/cli.md`, `README.md` (the "C games" paragraph), `docs/architecture.md`, `docs/accuracy.md` (unmeasured placeholder costs), `docs/testing-games.md`, `docs/superpowers/specs/2026-11-25-hybrid-games-design.md` (replace "bridge trait" with the data-only frame)
- Modify: `.claude/skills/playdate-perf-test/` (mention hybrid detection and the flags)

- [ ] **Step 1: Rebuild Mochiko's ELF from source** with your SDK (do not trust the committed `pdex.elf`): copy `~/.hermes/cache/scratch/mochiko-review` to a scratch dir, run `make device_bin` there with `PLAYDATE_SDK_PATH=~/Developer/PlaydateSDK-3.1.2`. Expected: `Source/pdex.elf` rebuilt; record its sha256.
- [ ] **Step 2: Run** `pdsim run <copy> --frames 60 --input in.json --screenshot out.png` where `in.json` selects the C API button (`right`, then `a`). Expected: exit 0, hotspots list `respondToString` and `returnRandomInt` nested under `onInput Game/menu.lua:...`.
- [ ] **Step 3: Read the screenshot's on-screen text** (crop the bottom-left region and zoom; if the vision tool returns no text, upscale the crop with PIL first). Expected: `C Response: Hello, World! | <0-10> | <n>us`. Also screenshot the Filesystem and Internet buttons and record what they actually show. Do not report text you did not read.
- [ ] **Step 4: Run** the same game with `--lua-only`. Expected: `C Response: ERR | ERR | ...` (the baseline from before).
- [ ] **Step 5: Run** with `--cpu thumb` (build with `--features thumb` if needed). Expected: the same ledger as Unicorn.
- [ ] **Step 6: Write the docs**, then `cargo test --workspace` once more. Expected: pass.
- [ ] **Step 7: Commit** `git commit -m "docs: hybrid games"`

---

## Self-Review

- **Spec coverage:** detection and flags (Tasks 4, 5); startup order and `kEventInitLua` (3); registration and calls (2, 3, 4); the 16-function subset and named errors for the other 16 members (2); strings via scratch with a guard (2); frame model and both heaps (4); profile nesting (3); `setUpdateCallback` warning (3); feature gating and wasm (4, 5); testing and the Mochiko run (6); docs (6). The spec's "bridge trait" is replaced and Task 6 updates it.
- **Interface consistency:** `LuaValue` (Task 1) is the type in `lua_args`/`lua_rets` (2), `call_lua_function` (3) and the native closure (4); `take_registrations` (3) feeds `add_native` (4).
- **Proportion:** each task is signatures, behavior and tests; bodies are left to the implementer.
