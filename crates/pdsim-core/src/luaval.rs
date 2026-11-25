//! A Lua value as seen through the Playdate C API subset.

/// A Lua value crossing between Lua and native code.
#[derive(Debug, Clone, PartialEq)]
pub enum LuaValue {
    Nil,
    Bool(bool),
    Int(i32),
    Float(f32),
    /// Lua strings are byte strings and may contain NULs.
    Str(Vec<u8>),
    /// A native function, by its address in the emulated address space.
    CFunction(u32),
    /// A Lua type the C API subset can't represent; the payload is the SDK's
    /// `enum LuaType` value (table = 5, function = 6, thread = 7, ...).
    Other(u32),
}
