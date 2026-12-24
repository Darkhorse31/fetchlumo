package com.jyroxa.app.data.repository

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Protects the download list, whose URLs may carry access tokens, while it is stored. */
interface StorageCipher {
    fun encrypt(plain: ByteArray): ByteArray
    fun decrypt(sealed: ByteArray): ByteArray
}

private val MAGIC = "FLE1".toByteArray()
private const val IV_BYTES = 12
private const val TAG_BITS = 128
private const val TRANSFORMATION = "AES/GCM/NoPadding"

/** Tells an encrypted list from the plaintext JSON that earlier versions wrote. */
internal fun isSealed(data: ByteArray): Boolean =
    data.size > MAGIC.size + IV_BYTES && data.copyOfRange(0, MAGIC.size).contentEquals(MAGIC)

/**
 * AES-GCM, stored as magic + IV + ciphertext with tag. [key] must not create a key when asked
 * only to read: a new key could never open the existing data.
 */
class AesGcmStorageCipher(private val key: (createIfMissing: Boolean) -> SecretKey) : StorageCipher {
    override fun encrypt(plain: ByteArray): ByteArray {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key(true))
        return MAGIC + cipher.iv + cipher.doFinal(plain)
    }

    override fun decrypt(sealed: ByteArray): ByteArray {
        require(isSealed(sealed)) { "Not an encrypted download list" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(false), GCMParameterSpec(TAG_BITS, sealed, MAGIC.size, IV_BYTES))
        val start = MAGIC.size + IV_BYTES
        return cipher.doFinal(sealed, start, sealed.size - start)
    }
}

private const val KEYSTORE = "AndroidKeyStore"
private const val KEY_ALIAS = "jyroxa_download_list"

/** The app's AES-256 key, which never leaves the Android Keystore. */
fun androidKeystoreKey(createIfMissing: Boolean): SecretKey {
    val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
    (store.getKey(KEY_ALIAS, null) as SecretKey?)?.let { return it }
    check(createIfMissing) { "The storage key is missing" }
    val spec = KeyGenParameterSpec.Builder(KEY_ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
        .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
        .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
        .setKeySize(256)
        .build()
    return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE).run {
        init(spec)
        generateKey()
    }
}
