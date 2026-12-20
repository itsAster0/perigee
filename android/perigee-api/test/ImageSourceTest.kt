package dev.perigee.api

import java.io.File
import java.nio.file.Files
import java.util.Base64
import kotlin.test.Test
import kotlin.test.assertContentEquals
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertIs
import kotlin.test.assertNull
import kotlin.test.assertTrue

class ImageSourceTest {
    private val onePxPngBase64 =
        "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    private val onePxPngBytes = Base64.getDecoder().decode(onePxPngBase64)

    @Test
    fun decodes_supported_data_image_uris() {
        for (mime in listOf("image/png", "image/jpeg", "image/webp", "IMAGE/PNG")) {
            val uri = "data:$mime;base64,$onePxPngBase64"
            val resolved = assertIs<ImageSources.Resolved.Bytes>(ImageSources.resolve(uri))
            assertContentEquals(onePxPngBytes, resolved.data)
        }

        // Whitespace inside base64 payload is tolerated.
        val wrapped = "data:image/png;base64,\n  ${onePxPngBase64.take(20)}\r\n${onePxPngBase64.drop(20)} "
        val resolved = assertIs<ImageSources.Resolved.Bytes>(ImageSources.resolve(wrapped))
        assertContentEquals(onePxPngBytes, resolved.data)
    }

    @Test
    fun rejects_unsupported_malformed_and_oversized_data_uris() {
        assertNull(ImageSources.resolve("data:image/svg+xml;base64,$onePxPngBase64"))
        assertNull(ImageSources.resolve("data:text/plain;base64,SGVsbG8="))
        assertNull(ImageSources.resolve("data:image/png,raw-not-base64"))
        assertNull(ImageSources.resolve("data:image/png;base64,"))
        assertNull(ImageSources.resolve("data:image/png;base64,!!!not-valid-base64!!!"))
        assertNull(ImageSources.resolve("https://example.com/a.png"))
        assertNull(ImageSources.resolve("http://example.com/a.png"))
        assertNull(ImageSources.resolve("content://media/external/images/1"))

        val overLimit = Base64.getEncoder().encodeToString(ByteArray(33) { 1 })
        assertNull(ImageSources.resolve("data:image/png;base64,$overLimit", maxBytes = 32))
        val atLimit = Base64.getEncoder().encodeToString(ByteArray(32) { 2 })
        val resolved = assertIs<ImageSources.Resolved.Bytes>(
            ImageSources.resolve("data:image/png;base64,$atLimit", maxBytes = 32),
        )
        assertEquals(32, resolved.data.size)
    }

    @Test
    fun resolves_sandbox_file_uris_and_blocks_escapes() {
        val tmpRoot = Files.createTempDirectory("perigee-img-test").toFile()
        try {
            val sandbox = File(tmpRoot, "files").apply { mkdirs() }
            val siblingPrefix = File(tmpRoot, "files_evil").apply { mkdirs() }
            val inside = File(sandbox, "sub dir/pic.png").apply {
                parentFile.mkdirs()
                writeBytes(onePxPngBytes)
            }
            val outside = File(tmpRoot, "secret.png").apply { writeBytes(onePxPngBytes) }
            val prefixBypass = File(siblingPrefix, "pic.png").apply { writeBytes(onePxPngBytes) }
            val escapingLink = File(sandbox, "escape.png")
            Files.createSymbolicLink(escapingLink.toPath(), outside.toPath())

            // Valid file inside sandbox (both Java File.toURI() `file:/...` and RFC `file:///...`).
            val ok = assertIs<ImageSources.Resolved.Bytes>(
                ImageSources.resolve(inside.toURI().toString(), sandboxRoots = listOf(sandbox)),
            )
            assertContentEquals(onePxPngBytes, ok.data)
            val tripleSlash = "file://${inside.toURI().rawPath}"
            val okTriple = assertIs<ImageSources.Resolved.Bytes>(
                ImageSources.resolve(tripleSlash, sandboxRoots = listOf(sandbox)),
            )
            assertContentEquals(onePxPngBytes, okTriple.data)

            // Relative opaque file URI is rejected.
            assertNull(ImageSources.resolve("file:pic.png", sandboxRoots = listOf(sandbox)))

            // Traversal, symlink escape, sibling-prefix bypass, non-local authority, and oversized files fail.
            val traversalUri = "file://${sandbox.canonicalPath}/../secret.png"
            assertNull(ImageSources.resolve(traversalUri, sandboxRoots = listOf(sandbox)))
            assertNull(ImageSources.resolve(outside.toURI().toString(), sandboxRoots = listOf(sandbox)))
            assertNull(ImageSources.resolve(prefixBypass.toURI().toString(), sandboxRoots = listOf(sandbox)))
            assertNull(ImageSources.resolve(escapingLink.toURI().toString(), sandboxRoots = listOf(sandbox)))
            assertNull(ImageSources.resolve("file://evil.example${inside.canonicalPath}", sandboxRoots = listOf(sandbox)))
            assertNull(ImageSources.resolve(inside.toURI().toString(), sandboxRoots = listOf(sandbox), maxBytes = 10))
            assertNull(ImageSources.resolve(inside.toURI().toString(), sandboxRoots = emptyList()))
        } finally {
            tmpRoot.deleteRecursively()
        }
    }

    @Test
    fun resolves_drawable_resources_and_checks_dimensions() {
        assertEquals(ImageSources.Resolved.Resource("hero"), ImageSources.resolve("hero"))
        assertEquals(ImageSources.Resolved.Resource("hero"), ImageSources.resolve("drawable:hero"))
        assertNull(ImageSources.resolve(""))
        assertNull(ImageSources.resolve("drawable:"))
        assertNull(ImageSources.resolve("../hero"))

        assertTrue(ImageSources.validDimensions(1, 1))
        assertTrue(ImageSources.validDimensions(4096, 4096))
        assertFalse(ImageSources.validDimensions(0, 10))
        assertFalse(ImageSources.validDimensions(-1, 10))
        assertFalse(ImageSources.validDimensions(4097, 10))
    }
}
