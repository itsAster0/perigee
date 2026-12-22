package dev.perigee.api

import java.io.File
import java.io.FileOutputStream
import java.io.RandomAccessFile
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.KeyStore
import java.security.SecureRandom
import java.security.spec.AlgorithmParameterSpec
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Use the application's noBackupFilesDir and a distinct alias for each secure store. */
class AndroidDeviceKeyProvider(private val directory: File, private val alias: String) {
    init {
        require(alias.matches(Regex("[a-zA-Z0-9_.-]{1,100}")))
    }

    fun loadOrCreate(): ByteArray = synchronized(lock) {
        val target = File(directory, "$alias.wrapped")
        RandomAccessFile(File(directory, "$alias.lock"), "rw").use { file ->
            file.channel.lock().use {
                val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
                val existing = store.getKey(alias, null) as SecretKey?
                if (target.exists()) {
                    check(target.length() == 60L)
                    return unwrap(checkNotNull(existing), target.readBytes())
                }
                val wrappingKey = existing ?: generateKey()
                val master = ByteArray(32).also { SecureRandom().nextBytes(it) }
                val temp = File.createTempFile("key", ".tmp", directory)
                try {
                    FileOutputStream(temp).use { out ->
                        out.write(wrap(wrappingKey, master))
                        out.fd.sync()
                    }
                    Files.move(temp.toPath(), target.toPath(), StandardCopyOption.ATOMIC_MOVE)
                    master
                } finally {
                    temp.delete()
                }
            }
        }
    }

    // perigee-api is a JVM module. Resolve the public Android SDK builder only on device.
    private fun generateKey(): SecretKey {
        val type = Class.forName("android.security.keystore.KeyGenParameterSpec\$Builder")
        val builder = type.getConstructor(String::class.java, Int::class.javaPrimitiveType)
            .newInstance(alias, 3) // PURPOSE_ENCRYPT | PURPOSE_DECRYPT
        type.getMethod("setKeySize", Int::class.javaPrimitiveType).invoke(builder, 256)
        type.getMethod("setBlockModes", Array<String>::class.java).invoke(builder, arrayOf("GCM"))
        type.getMethod("setEncryptionPaddings", Array<String>::class.java).invoke(builder, arrayOf("NoPadding"))
        val spec = type.getMethod("build").invoke(builder) as AlgorithmParameterSpec
        return KeyGenerator.getInstance("AES", "AndroidKeyStore").apply { init(spec) }.generateKey()
    }

    internal companion object {
        private val lock = Any()

        fun wrap(key: SecretKey, master: ByteArray): ByteArray {
            require(master.size == 32)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.ENCRYPT_MODE, key)
            check(cipher.iv.size == 12)
            return cipher.iv + cipher.doFinal(master)
        }

        fun unwrap(key: SecretKey, blob: ByteArray): ByteArray {
            require(blob.size == 60)
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(128, blob, 0, 12))
            return cipher.doFinal(blob, 12, blob.size - 12)
        }
    }
}
