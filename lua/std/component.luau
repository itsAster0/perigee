--!strict
-- What generated component modules are made of. Screens import `@perigee/std` instead.

export type Node = { read kind: "node" }

-- A constant, or a getter that runs again when something it read changes.
export type Value<T> = T | (() -> T)

-- Either a role and its part, or one `#RRGGBB` for each appearance.
export type Color = {
	read kind: "color",
	read role: string?,
	read part: ("fill" | "ink")?,
	read light: string?,
	read dark: string?,
	read light_contrast: string?,
	read dark_contrast: string?,
}
export type Space = { read kind: "space", read id: string }
-- A background and the color that stays readable on it.
export type Pair = { read fill: Color, read ink: Color }

export type Span = {
	read text: string,
	read size: number?,
	read weight: number?,
	read italic: boolean?,
	read color: Color?,
}

-- Each name maps to the numbers that the engine knows it by.
type Fields = { read [string]: { number } }

export type Descriptor = {
	read name: string,
	read fingerprint: string,
	read children: "none" | "one" | "many",
	read props: Fields,
	read required: { string },
	read style: Fields,
	read a11y: Fields,
	-- Never called to find out what they are. Everything in here runs on delivery only.
	read events: { read [string]: number },
}

local function define(_descriptor: Descriptor): any
	error("components need the engine")
end

return { define = define }
