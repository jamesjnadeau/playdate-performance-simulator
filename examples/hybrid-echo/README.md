# hybrid-echo

A small Lua game that calls C functions registered through
`pd->lua->addFunction`, used to test the simulator's hybrid (Lua + C) support.

Build the device binary (needs `PLAYDATE_SDK_PATH` and `arm-none-eabi-gcc`):

    make device_bin

The C functions: `c_echo_int`, `c_echo_str`, `c_types`, `c_push_many`, plus two
failure cases: `c_bad` (uses `registerClass`, unsupported) and `c_spin`
(never returns). `Source/main.lua` calls the first four at load and `c_echo_int` every frame
(storing the result in the Lua global `echo_result`). The C side also keeps
4 KB allocated for the whole run.
