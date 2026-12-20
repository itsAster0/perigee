--!strict
-- Where the engine enters. Only the engine imports it.

-- Builds the screen that the pack's entry module returned.
local function mount(setup: () -> any)
	setup()
end

-- Handles one input and everything that follows from it.
local function dispatch(_kind: string, ...: any) end

-- Runs every cleanup.
local function dispose() end

return { mount = mount, dispatch = dispatch, dispose = dispose }
