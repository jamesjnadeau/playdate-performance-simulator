-- Calls the C functions registered by src/main.c and shows the results.
import "CoreLibs/graphics"

local gfx = playdate.graphics
local lines = {}

local function show(label, ...)
	local parts = {}
	for i = 1, select("#", ...) do
		parts[#parts + 1] = tostring((select(i, ...)))
	end
	lines[#lines + 1] = label .. " = " .. table.concat(parts, ", ")
	print(lines[#lines])
end

show("c_echo_int(41)", c_echo_int(41))
show("c_echo_str('hi')", c_echo_str("hi"))
show("c_types(nil, true, 1, 1.5, 'x', {})", c_types(nil, true, 1, 1.5, "x", {}))
show("c_push_many()", c_push_many())

-- echo_result is what C computed on the latest frame (frames + 1).
local frames = 0
echo_result = 0

function playdate.update()
	frames = frames + 1
	echo_result = c_echo_int(frames)
	gfx.clear()
	for i, l in ipairs(lines) do
		gfx.drawText(l, 4, 4 + (i - 1) * 16)
	end
end
