package dev.perigee.boltffi

import dev.perigee.boltffi.generated.PlatformDnd
import dev.perigee.boltffi.generated.PlatformDndStatus
import dev.perigee.boltffi.generated.PlatformDndWindow
import dev.perigee.dnd.AndroidDnd
import dev.perigee.dnd.DndSchedule
import dev.perigee.dnd.DndWindow

class HostDnd(private val host: AndroidDnd) : PlatformDnd {
    override fun status() = host.status().run { PlatformDndStatus(supported, granted) }
    override fun openAccessSettings() = host.openAccessSettings()
    override fun setRule(name: String, triggerDescription: String, windows: List<PlatformDndWindow>) =
        host.setRule(DndSchedule(name, triggerDescription, windows.map { DndWindow(it.fromMs, it.toMs, it.label) }))
    override fun removeRule() = host.removeRule()
}
