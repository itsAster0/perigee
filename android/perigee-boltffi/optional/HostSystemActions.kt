package dev.perigee.boltffi

import dev.perigee.boltffi.generated.PlatformCredential
import dev.perigee.boltffi.generated.PlatformFile
import dev.perigee.boltffi.generated.PlatformSystemActions
import dev.perigee.view.AndroidSystemActions
import dev.perigee.view.ShareFile
import java.io.File

class HostSystemActions(private val actions: AndroidSystemActions) : PlatformSystemActions {
    override fun openFile(file: PlatformFile): Boolean =
        actions.openFile(File(file.path), file.mimeType, file.name)

    override fun printFile(file: PlatformFile): Boolean =
        actions.printFile(File(file.path), file.mimeType, file.name)

    override fun share(files: List<PlatformFile>, text: String?, title: String?): Boolean =
        actions.shareFiles(files.map { ShareFile(File(it.path), it.mimeType, it.name) }, text, title)

    override fun openUrl(url: String, inApp: Boolean): Boolean = actions.openUrl(url, inApp)

    override fun openAppSettings(page: String): Boolean = actions.openAppSettings(page)

    override fun exportFile(file: PlatformFile): Boolean =
        actions.exportToDownloads(File(file.path), file.name, file.mimeType)

    override fun haptic(kind: String): Boolean = actions.haptic(kind)

    override fun confirmDeviceOwner(reason: String): Boolean = actions.confirmDeviceOwner(reason)

    override fun confirmDeviceOwnerStatus(reason: String): String = actions.confirmDeviceOwnerStatus(reason)

    override fun copyText(text: String, label: String?, sensitive: Boolean): Boolean =
        actions.copyText(text, label, sensitive)

    override fun readText(): String? = actions.readText()

    override fun saveCredentials(username: String, password: String): Boolean =
        actions.saveCredentials(username, password)

    override fun pickCredentials(domain: String?): PlatformCredential? =
        actions.pickCredentials(domain)?.let { (username, password) -> PlatformCredential(username, password) }
}
