--!strict
-- What a screen can adapt to. Each getter follows one fact, so a new palette wakes nobody who
-- only reads the width.

local signals = require("@perigee/signals")

export type Contrast = "standard" | "medium" | "high"

-- Sizes are logical and leave out what system bars and the keyboard cover.
local width, set_width = signals.signal(0)
local height, set_height = signals.signal(0)
local font_scale, set_font_scale = signals.signal(1)
local locale, set_locale = signals.signal("en")
local rtl, set_rtl = signals.signal(false)
local contrast, set_contrast = signals.signal("standard" :: Contrast)
local reduced_motion, set_reduced_motion = signals.signal(false)
local reduced_transparency, set_reduced_transparency = signals.signal(false)
local without_color, set_without_color = signals.signal(false)

local function update(env: any)
	set_width(env.width)
	set_height(env.height)
	set_font_scale(env.font_scale)
	set_locale(env.locale)
	set_rtl(env.rtl)
	set_contrast(env.contrast)
	set_reduced_motion(env.reduced_motion)
	set_reduced_transparency(env.reduced_transparency)
	set_without_color(env.differentiate_without_color)
end

return {
	update = update,
	env = table.freeze({
		width = width,
		height = height,
		font_scale = font_scale,
		locale = locale,
		rtl = rtl,
		contrast = contrast,
		reduced_motion = reduced_motion,
		reduced_transparency = reduced_transparency,
		differentiate_without_color = without_color,
	}),
}
