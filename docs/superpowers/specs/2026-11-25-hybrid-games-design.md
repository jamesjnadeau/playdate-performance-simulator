# Hybrid (Lua + C) games: design

Status: draft, awaiting approval.

## Intent

Real Playdate games often ship both `main.lua` and a C extension
(`pdex.elf` on device). The C side registers functions for Lua to call via
`pd->lua->addFunction`. Today the simulator runs one engine per game: Lua if
`main.lua` exists, otherwise C (`detect()` in `crates/pdsim-runner/src/lib.rs`).
A hybrid game therefore loses its C functions: they are nil in Lua. The
first test case, the Mochiko Engine Test (`C/test.c`, registers `c_rri` and
`c_rts`), shows `ERR` on its "C API" button.

Goal: run hybrid games in the simulator with device-speed accounting, so the
cost of the Lua side, the C side and the calls between them all land on the
same virtual clock and appear in the same report.

## Goals

- A new hybrid game kind that loads `pdex.elf` and `main.lua` together.
- C functions registered with `addFunction` are callable from Lua; their
  emulated cycles are charged to the virtual clock and attributed to the C
  symbol in the hotspot table.
- A subset of `pd->lua` (below) implemented, with a clear error for the rest.
- Works in the CLI, desktop app and browser build, with both CPU backends
  (`unicorn`, `thumb`) giving identical reports, as for C games today.
- Mochiko Engine Test runs: the C API button shows `Hello, World! | n | us`.

## Non-goals

- A C update callback running alongside Lua's `playdate.update`. Lua owns the
  frame loop in hybrid games.
- The rest of `pd->lua` (see "Not supported" below). Planned as a later phase.
- Running the host-built simulator library (`pdex.so`): never loaded.

## Anti-goals

- Silently ignoring unsupported `pd->lua` calls. A game that uses them must
  fail with an error naming the function, not run with wrong results.
- Changing the numbers reported for existing Lua-only or C-only games.

## Constraints

- One `Device` and one virtual clock shared by both engines.
- `pdsim-arm` and `pdsim-lua` are separate crates; hybrid glue lives where both
  are reachable (runner or a new crate), without a cyclic dependency.
- C games need the SDK's `C_API` headers; hybrid games inherit that
  requirement (error text already exists in `pdsim-runner`).
- Wasm build: must still compile; hybrid there uses the Thumb backend.

## Approaches considered

1. **A. Growing subset of the Lua C API (chosen).** Implement the
   argument/push functions, `addFunction` and `pushFunction`; stub the rest
   with named errors. Moderate work; covers games whose C side is helper
   functions.
2. **B. Only what Mochiko uses.** Smallest, but each new hybrid game would hit
   unimplemented functions.
3. **C. Full Lua C API up front (all 32 members of `struct playdate_lua`,
   including `callFunction_deprecated`).** Adds classes/userdata
   (`registerClass`, `pushObject`, `getArgObject`, `retainObject`,
   `releaseObject`, `setUserValue`, `getUserValue`, `indexMetatable`),
   bitmap/sprite handle passing (`getBitmap`, `getSprite`, `pushBitmap`,
   `pushSprite`), `callFunction`, and `start`/`stop`. Large and mostly
   untestable without sample games.

Chosen: A, because it unblocks Mochiko and typical helper-style C code, and
fails loudly on the rest so real games drive the next phase.

## Design

**Detection.** `detect()` gains `GameKind::Hybrid { source: PathBuf, elf:
PathBuf }`, chosen when the same folder (`dir` or `dir/Source`) holds both
`main.lua` and `pdex.elf`. CLI flags `--lua-only` and `--c-only` force one
side (a committed `pdex.elf` may be stale). Passing a `pdex.elf` path directly
still means C-only; passing `main.lua` directly still means Lua-only.

**Startup order.** Create the Device; load the ELF; send `kEventInit`
(system event 0) then `kEventInitLua`; during `kEventInitLua` the C code calls
`addFunction`; then run `main.lua`. The Lua VM must exist before
`kEventInitLua` so functions can be registered, but `main.lua` must not run
until the event returns. Whether C code can call `addFunction` earlier is for
the builder to check against the SDK.

**Ownership (my call).** A `HybridGame` implementing `Game` lives in
`pdsim-runner`, which already depends on both crates. Arguments and results
cross as plain data (`LuaValue` in `pdsim-core`): `ArmState` holds the current
call's argument and result lists, so no live bridge into the Lua state is
needed and `pdsim-lua` stays independent of `pdsim-arm`. Never hold a
`Device` `RefMut` across an ARM call.

**Registration and calls.** `addFunction(f, name, outErr)` records
`(name, ARM address f)` and creates a global Lua C function with that name.
When Lua calls it: set up the argument frame from the Lua call, then run the
emulator at `f` through a new public entry on `ArmGame` (e.g.
`call_lua_function`). Existing sprite callbacks use nested `emu::call`, which
needs an emulation already running; a Lua-to-C call has none, so it takes the
`top_call` path (resets SP and shadow stack, handles `frame_cycles`). The C
function's return value is a count N: the top N pushed values are returned to
Lua. Cycles are charged as `Category::C` and attributed to the ELF symbol by
the shadow call stack; the Lua side charges its usual native-call overhead.
Pending ARM cycles are flushed around each call so ordering is correct.

**Frame model.** A hybrid frame is the Lua frame; C calls nest inside it.
`HybridGame` calls `begin_frame`/`end_frame` once and passes both the Lua heap
and the C heap to the report (today each engine fills only one).

**`pd->lua` subset implemented:** `addFunction`, `pushFunction`,
`getArgCount`, `getArgType`, `argIsNil`, `getArgBool`, `getArgInt`,
`getArgFloat`, `getArgString`, `getArgBytes`, `pushNil`, `pushBool`,
`pushInt`, `pushFloat`, `pushString`, `pushBytes`.

**Not supported (error naming the function):** `callFunction_deprecated`, `registerClass`,
`indexMetatable`, `pushObject`, `getArgObject`, `retainObject`,
`releaseObject`, `setUserValue`, `getUserValue`, `getBitmap`, `getSprite`,
`pushBitmap`, `pushSprite`, `callFunction`, `start`, `stop`.

**Strings.** `getArgString` returns a pointer valid until the C function
returns. Use the existing `ArmState::scratch()` ring buffer (not the ARM heap,
which would distort `c_heap`), with a size guard so a large `getArgBytes` can't
wrap over earlier pointers. `pushString` copies from emulated memory into Lua.
Argument positions are 1-based.

**Unsupported calls.** Today every `lua.*` call falls to the generic stub, which
logs "not simulated (returns 0)" once and continues. Add explicit `lua.*` match
arms in `api.rs`; unsupported ones set `st.error` naming the function, which
surfaces as a `call_full` error, stops the game and is raised in Lua as a
runtime error.

**Startup split.** `LuaGame::load` currently creates the VM, installs the API
and runs `main.lua` in one step. Split it into create-VM and run-main.
`ArmGame::load` currently sends only event 0 and then errors "Lua+C hybrid games
are not supported" (in `emu.rs`, not `api.rs`) if no update callback was set;
add the `kEventInitLua` step and a hybrid flag that skips that check. The error
stays for C-only games. No later lifecycle events (Lock, Pause, Terminate) are
sent; documented.

**Reporting.** Hotspots show C symbols and Lua functions. C stacks are prefixed
with the Lua stack at the call site (`flush_profile` takes a prefix), so C rows
nest under the Lua function that called them.

**Features and detection edges.** Hybrid code is behind the same cfg as
`load_c` (`c-games` or `thumb`). In a build without C support, a folder with
both files runs Lua-only with a warning. `main.lua` in `Source/` plus
`pdex.elf` in the parent is not hybrid (same folder only); warn. Calls to
`pd->lua` cost a flat placeholder charge until measured on a device.

**Testing.**
- Unit/integration tests with a small hybrid example in `examples/` (C
  registers a function that echoes an int and a string; Lua asserts results);
  built with the SDK like `examples/c-stress`.
- A parity check that `unicorn` and `thumb` give identical reports.
- A test that calling an unsupported function yields the named error.
- Manual: Mochiko Engine Test, pressing the C API button, checked with a
  screenshot (read the on-screen text, not inferred).

## Left to the builder

- Where the glue lives (runner vs new crate) and how the shared `Device` is
  passed to both engines.
- How the Lua argument/return frame is exposed to ARM API handlers.
- Error propagation for a C function that faults mid-call.
- Docs: `docs/cli.md` (flags, detection rules), `README`, `docs/architecture.md`.
- Whether the committed `pdex.elf` in Mochiko is built against the same SDK
  version (3.1.2) as the headers the simulator parses.
