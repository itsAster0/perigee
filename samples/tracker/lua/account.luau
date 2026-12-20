--!strict
-- Account & access screen: active account, grant permissions, offline toggle,
-- and safe revoked fallback when tracker.read is absent.

local ui = require("@perigee/std")
local types = require("./types")

type AccountProps = types.AccountProps

local function Account(props: AccountProps): ui.Node
	return ui.Scroll({
		style = {
			direction = "column",
			gap = ui.md,
			padding = ui.md,
			grow = 1,
			background = ui.surface.fill,
		},
		ui.Text({
			text = "Account & Permissions",
			role = "title",
			color = ui.surface.ink,
			a11y = { role = "heading" },
		}),
		ui.View({
			style = {
				direction = "column",
				gap = ui.xs,
				padding = ui.md,
				radius = 12,
				border_width = 1,
				border_color = ui.accent.fill,
				background = ui.surface.fill,
			},
			ui.Text({
				text = function(): string
					return `Active account: {props.account()}`
				end,
				weight = 600,
				color = ui.surface.ink,
			}),
			ui.Text({
				text = function(): string
					return `Repository sync: {props.sync_status()}`
				end,
				color = ui.surface.ink,
			}),
			ui.Text({
				text = function(): string
					return `tracker.read: {if props.has_read() then "granted" else "revoked"}`
				end,
				color = ui.surface.ink,
			}),
			ui.Text({
				text = function(): string
					return `tracker.write: {if props.has_write() then "granted" else "revoked"}`
				end,
				color = ui.surface.ink,
			}),
		}),
		ui.Show({
			when = function(): boolean
				return not props.has_read()
			end,
			render = function(): ui.Node
				return ui.View({
					style = {
						direction = "column",
						gap = ui.xs,
						padding = ui.md,
						radius = 12,
						background = ui.critical.fill,
					},
					a11y = { live = "polite" },
					ui.Text({
						text = "Safe fallback active: tracker.read is revoked.",
						weight = 600,
						color = ui.critical.ink,
					}),
					ui.Text({
						text = "Live course streams are closed and local session views have been cleared.",
						color = ui.critical.ink,
					}),
				})
			end,
		}),
		ui.View({
			style = {
				direction = "row",
				align = "center",
				justify = "between",
				gap = ui.sm,
				min_height = 48,
			},
			ui.Text({
				text = "Simulate offline refresh",
				color = ui.surface.ink,
			}),
			ui.Switch({
				checked = props.simulate_offline,
				label = "Simulate offline refresh",
				style = { min_width = 52, min_height = 48 },
				a11y = { label = "Simulate offline refresh" },
				on_change = function(ev)
					props.on_toggle_offline(ev.checked)
				end,
			}),
		}),
		ui.Button({
			label = "Sync courses now",
			variant = "filled",
			disabled = function(): boolean
				return not props.has_read()
			end,
			style = { width = "100%", min_height = 48 },
			on_press = props.on_refresh,
		}),
	})
end

return Account
