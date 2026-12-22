--!strict
-- What a screen can adapt to. Each getter follows one fact, so a new palette wakes nobody who
-- only reads the width.

local signals = require("@perigee/signals")

export type Contrast = "standard" | "medium" | "high"
export type ColorScheme = "light" | "dark"
export type AppState = "active" | "background"
export type Platform = "android" | "ios" | "web"

export type AppVersion = {
	read name: string,
	read build: string,
}

export type PlatformChoices<T> = {
	read android: T?,
	read ios: T?,
	read web: T?,
	read default: T?,
}

export type PlatformInfo = {
	read os: Platform,
	read is_android: boolean,
	read is_ios: boolean,
	read is_web: boolean,
	read select: <T>(choices: PlatformChoices<T>) -> T,
}

export type Insets = {
	read top: number,
	read bottom: number,
	read start: number,
	read ["end"]: number,
}

local ZERO_INSETS: Insets = table.freeze({
	top = 0,
	bottom = 0,
	start = 0,
	["end"] = 0,
})

local EMPTY_APP_VERSION: AppVersion = table.freeze({
	name = "",
	build = "",
})

-- Sizes are logical and leave out what system bars and the keyboard cover.
local width, set_width = signals.signal(0)
local height, set_height = signals.signal(0)
local viewport_width, set_viewport_width = signals.signal(0)
local viewport_height, set_viewport_height = signals.signal(0)
local smallest_width, set_smallest_width = signals.signal(0)
local platform, set_platform = signals.signal("android" :: Platform)
local display_scale, set_display_scale = signals.signal(1)
local insets, set_insets = signals.signal(ZERO_INSETS)
local font_scale, set_font_scale = signals.signal(1)
local locale, set_locale = signals.signal("en")
local rtl, set_rtl = signals.signal(false)
local contrast, set_contrast = signals.signal("standard" :: Contrast)
local reduced_motion, set_reduced_motion = signals.signal(false)
local reduced_transparency, set_reduced_transparency = signals.signal(false)
local without_color, set_without_color = signals.signal(false)
local dark, set_dark = signals.signal(false)
local color_scheme, set_color_scheme = signals.signal("light" :: ColorScheme)
local app_version, set_app_version = signals.signal(EMPTY_APP_VERSION)
local app_state, set_app_state = signals.signal("active" :: AppState)
local is_24_hour, set_is_24_hour = signals.signal(false)

local current_insets: Insets = ZERO_INSETS
local current_app_version: AppVersion = EMPTY_APP_VERSION
local current_platform: Platform = "android"

local function select_platform<T>(choices: PlatformChoices<T>): T
	local chosen = (choices :: any)[current_platform]
	if chosen ~= nil then
		return chosen :: T
	end
	return choices.default :: any
end

local platform_info: PlatformInfo = (
	setmetatable({}, {
		__index = function(_self: any, key: string): any
			if key == "os" then
				return current_platform
			elseif key == "is_android" then
				return current_platform == "android"
			elseif key == "is_ios" then
				return current_platform == "ios"
			elseif key == "is_web" then
				return current_platform == "web"
			elseif key == "select" then
				return select_platform
			end
			return nil
		end,
		__newindex = function()
			error("ui.platform is read-only", 2)
		end,
		__metatable = "locked",
	}) :: any
) :: PlatformInfo

local function update(env: any)
	set_width(env.width)
	set_height(env.height)
	set_viewport_width(if env.viewport_width ~= nil then env.viewport_width else env.width)
	set_viewport_height(if env.viewport_height ~= nil then env.viewport_height else env.height)
	if env.smallest_width ~= nil then
		set_smallest_width(env.smallest_width)
	else
		local vw = if env.viewport_width ~= nil then env.viewport_width else env.width
		local vh = if env.viewport_height ~= nil then env.viewport_height else env.height
		set_smallest_width(math.min(vw, vh))
	end
	if env.platform ~= nil then
		current_platform = env.platform
		set_platform(env.platform)
	end
	if env.display_scale ~= nil then
		set_display_scale(env.display_scale)
	end
	local raw_insets = env.insets
	if raw_insets ~= nil then
		local t = raw_insets.top or 0
		local b = raw_insets.bottom or 0
		local s = raw_insets.start or 0
		local e = raw_insets["end"] or 0
		if
			t ~= current_insets.top
			or b ~= current_insets.bottom
			or s ~= current_insets.start
			or e ~= current_insets["end"]
		then
			local next_insets: Insets = table.freeze({
				top = t,
				bottom = b,
				start = s,
				["end"] = e,
			})
			current_insets = next_insets
			set_insets(next_insets)
		end
	end
	set_font_scale(env.font_scale)
	set_locale(env.locale)
	set_rtl(env.rtl)
	set_contrast(env.contrast)
	set_reduced_motion(env.reduced_motion)
	set_reduced_transparency(env.reduced_transparency)
	set_without_color(env.differentiate_without_color)
	if env.dark ~= nil then
		local is_dark = env.dark == true
		set_dark(is_dark)
		set_color_scheme(if is_dark then "dark" else "light")
	elseif env.color_scheme == "dark" or env.color_scheme == "light" then
		set_color_scheme(env.color_scheme)
		set_dark(env.color_scheme == "dark")
	end
	local raw_ver = env.app_version
	if type(raw_ver) == "table" then
		local name = if type(raw_ver.name) == "string" then raw_ver.name else ""
		local build = if type(raw_ver.build) == "string" then raw_ver.build else ""
		if name ~= current_app_version.name or build ~= current_app_version.build then
			local next_ver: AppVersion = table.freeze({
				name = name,
				build = build,
			})
			current_app_version = next_ver
			set_app_version(next_ver)
		end
	end
	set_app_state(env.app_state)
	set_is_24_hour(env.is_24_hour)
end

return {
	update = update,
	platform = platform_info,
	env = table.freeze({
		width = width,
		height = height,
		viewport_width = viewport_width,
		viewport_height = viewport_height,
		smallest_width = smallest_width,
		platform = platform,
		display_scale = display_scale,
		insets = insets,
		font_scale = font_scale,
		locale = locale,
		rtl = rtl,
		contrast = contrast,
		reduced_motion = reduced_motion,
		reduced_transparency = reduced_transparency,
		differentiate_without_color = without_color,
		dark = dark,
		color_scheme = color_scheme,
		app_version = app_version,
		app_state = app_state,
		is_24_hour = is_24_hour,
	}),
}
