package dev.perigee.boltffi

import dev.perigee.boltffi.generated.PlatformPicker
import dev.perigee.boltffi.generated.SelectedFile
import dev.perigee.view.AndroidDocumentPicker

class HostPicker(private val picker: AndroidDocumentPicker) : PlatformPicker {
    override fun selectFile(mimeTypes: List<String>, maxBytes: Int): SelectedFile? =
        picker.pickBlocking(mimeTypes, maxBytes)?.let { SelectedFile(it.name, it.mimeType, it.bytes) }
}
