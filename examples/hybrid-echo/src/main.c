// Hybrid sample for the Playdate performance simulator: a Lua game
// (Source/main.lua) that calls C functions registered with pd->lua->addFunction.

#include <stdlib.h>
#include <string.h>

#include "pd_api.h"

static PlaydateAPI* pd;

// Held for the whole run, so the C heap is never empty in memory reports.
static char* volatile scratch_state;

// c_echo_int(n) -> n + 1
static int c_echo_int(lua_State* L)
{
	(void)L;
	pd->lua->pushInt(pd->lua->getArgInt(1) + 1);
	return 1;
}

// c_echo_str(s) -> s .. "!" (byte-safe: embedded NULs survive)
static int c_echo_str(lua_State* L)
{
	(void)L;
	size_t len = 0;
	const char* s = pd->lua->getArgBytes(1, &len);
	char* out = malloc(len + 1);
	memcpy(out, s, len);
	out[len] = '!';
	pd->lua->pushBytes(out, len + 1);
	free(out);
	return 1;
}

// c_types(...) -> the pd->lua->getArgType of each argument, as ints
static int c_types(lua_State* L)
{
	(void)L;
	int n = pd->lua->getArgCount();
	for (int i = 1; i <= n; i++) {
		pd->lua->pushInt((int)pd->lua->getArgType(i, NULL));
	}
	return n;
}

// c_push_many() pushes three ints but returns only two of them
static int c_push_many(lua_State* L)
{
	(void)L;
	pd->lua->pushInt(1);
	pd->lua->pushInt(2);
	pd->lua->pushInt(3);
	return 2;
}

// c_bad() uses an unsupported part of pd->lua (the simulator must say so)
static int c_bad(lua_State* L)
{
	(void)L;
	const char* err = NULL;
	pd->lua->registerClass("Bad", NULL, NULL, 0, &err);
	return 0;
}

// c_spin() reads its argument forever (the simulator's watchdog must stop it)
static int c_spin(lua_State* L)
{
	(void)L;
	volatile int sum = 0;
	for (;;) {
		sum += pd->lua->getArgInt(1);
	}
	return 0;
}

// c_bools(...) -> getArgBool of each argument
static int c_bools(lua_State* L)
{
	(void)L;
	int n = pd->lua->getArgCount();
	for (int i = 1; i <= n; i++) {
		pd->lua->pushInt(pd->lua->getArgBool(i));
	}
	return n;
}

// c_nils(...) -> argIsNil of each argument
static int c_nils(lua_State* L)
{
	(void)L;
	int n = pd->lua->getArgCount();
	for (int i = 1; i <= n; i++) {
		pd->lua->pushInt(pd->lua->argIsNil(i));
	}
	return n;
}

// c_float(x) -> x * 2 + 0.25
static int c_float(lua_State* L)
{
	(void)L;
	pd->lua->pushFloat(pd->lua->getArgFloat(1) * 2.0f + 0.25f);
	return 1;
}

// c_misc() -> true, false, nil, "str", c_echo_int
static int c_misc(lua_State* L)
{
	(void)L;
	pd->lua->pushBool(1);
	pd->lua->pushBool(0);
	pd->lua->pushNil();
	pd->lua->pushString("str");
	pd->lua->pushFunction(c_echo_int);
	return 5;
}

// c_start() uses another unsupported member
static int c_start(lua_State* L)
{
	(void)L;
	pd->lua->start();
	return 0;
}

// c_short() pushes one value but claims to return three
static int c_short(lua_State* L)
{
	(void)L;
	pd->lua->pushInt(1);
	return 3;
}

// c_push_n(n) pushes n ints and returns 0 (a cap test: too many values)
static int c_push_n(lua_State* L)
{
	(void)L;
	int n = pd->lua->getArgInt(1);
	for (int i = 0; i < n; i++) {
		pd->lua->pushInt(i);
	}
	return 0;
}

// c_push_big(size, count) pushes `count` byte strings of `size` bytes each
// (a cap test: too many total bytes)
static int c_push_big(lua_State* L)
{
	(void)L;
	int size = pd->lua->getArgInt(1);
	int count = pd->lua->getArgInt(2);
	char* buf = malloc(size);
	memset(buf, 'x', size);
	for (int i = 0; i < count; i++) {
		pd->lua->pushBytes(buf, size);
	}
	free(buf);
	return 0;
}

// c_register(count, namelen) calls addFunction `count` times with a name of
// `namelen` letters (a cap test: registrations made after load)
static int c_register(lua_State* L)
{
	(void)L;
	int count = pd->lua->getArgInt(1);
	int namelen = pd->lua->getArgInt(2);
	char* name = malloc(namelen + 1);
	memset(name, 'r', namelen);
	name[namelen] = 0;
	const char* err = NULL;
	for (int i = 0; i < count; i++) {
		pd->lua->addFunction(c_echo_int, name, &err);
	}
	free(name);
	return 0;
}

int eventHandler(PlaydateAPI* playdate, PDSystemEvent event, uint32_t arg)
{
	(void)arg;
	if (event == kEventInit) {
		pd = playdate;
		scratch_state = malloc(4096);
		memset(scratch_state, 0, 4096);
	}
	if (event == kEventInitLua) {
		const char* err = NULL;
		pd->lua->addFunction(c_echo_int, "c_echo_int", &err);
		pd->lua->addFunction(c_echo_str, "c_echo_str", &err);
		pd->lua->addFunction(c_types, "c_types", &err);
		pd->lua->addFunction(c_push_many, "c_push_many", &err);
		pd->lua->addFunction(c_bad, "c_bad", &err);
		pd->lua->addFunction(c_spin, "c_spin", &err);
		pd->lua->addFunction(c_bools, "c_bools", &err);
		pd->lua->addFunction(c_nils, "c_nils", &err);
		pd->lua->addFunction(c_float, "c_float", &err);
		pd->lua->addFunction(c_misc, "c_misc", &err);
		pd->lua->addFunction(c_start, "c_start", &err);
		pd->lua->addFunction(c_short, "c_short", &err);
		pd->lua->addFunction(c_push_n, "c_push_n", &err);
		pd->lua->addFunction(c_push_big, "c_push_big", &err);
		pd->lua->addFunction(c_register, "c_register", &err);
	}
	return 0;
}
