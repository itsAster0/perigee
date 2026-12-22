package dev.perigee.boltffi

import dev.perigee.api.AndroidDeviceKeyProvider
import dev.perigee.boltffi.generated.PlatformDeviceKey

class HostDeviceKey(private val provider: AndroidDeviceKeyProvider) : PlatformDeviceKey {
    override fun loadOrCreate() = provider.loadOrCreate()
}
