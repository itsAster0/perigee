--!strict
local ui = require("@perigee/std")
local chips = require("@example/chips")
local player = require("@example/player")

return function()
	local visible, setVisible = ui.signal(true)
	local lastNote, setLastNote = ui.signal("idle")

	return ui.View({
		style = { padding = ui.md, gap = ui.sm },
		ui.Text({ text = "External player controller" }),
		ui.Show({
			when = visible,
			render = function()
				local session = player.open()
				local status = player.status({ session = session })
				return ui.View({
					style = { gap = ui.sm },
					chips.PlayerView({
						controller = session,
						label = "Primary Player",
					}),
					ui.Text({
						text = function()
							local current = status.value()
							if current then
								return `attached={current.attached} playing={current.playing} pos={current.position_ms}`
							end
							return "loading"
						end,
					}),
					ui.Button({
						label = "Play",
						on_press = function()
							local res = player.play({ session = session })
							setLastNote(`play:{res.command_count}`)
						end,
					}),
					ui.Button({
						label = "Seek 4200",
						on_press = function()
							local res = player.seek({ session = session, position_ms = 4200 })
							setLastNote(`seek:{res.position_ms}:{res.command_count}`)
						end,
					}),
					ui.Button({
						label = "Close",
						on_press = function()
							local closed = player.close({ session = session })
							setLastNote(`closed:{closed}`)
						end,
					}),
				})
			end,
		}),
		ui.Button({
			label = function()
				return if visible() then "Hide Player" else "Show Player"
			end,
			on_press = function()
				setVisible(not visible())
			end,
		}),
		ui.Text({ text = lastNote }),
	})
end
