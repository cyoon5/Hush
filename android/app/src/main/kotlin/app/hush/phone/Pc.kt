package app.hush.phone

import java.security.MessageDigest
import java.security.cert.CertificateException
import java.security.cert.X509Certificate
import javax.net.ssl.SSLContext
import javax.net.ssl.SSLSocketFactory
import javax.net.ssl.X509TrustManager

/** The PC to sync with. [fingerprint] identifies its certificate, so no other PC can pretend to be it. */
data class Pc(val address: String, val code: String, val fingerprint: String) {
    companion object {
        private val QR = Regex("hush:1:(\\d{1,3}(?:\\.\\d{1,3}){3}:\\d{1,5}):([A-Z0-9-]{8,40}):([0-9a-f]{64})")

        /** Reads the QR code from Hush's settings on the PC. Returns null for any other code. */
        fun fromQr(text: String): Pc? = QR.matchEntire(text)?.destructured?.let { (address, code, fingerprint) ->
            Pc(address, code, fingerprint)
        }
    }
}

/**
 * Trusts only the certificate whose fingerprint was in the QR code. This is stricter than the usual
 * check, which trusts any certificate from a recognized company.
 */
class PinnedCertificate(private val fingerprint: String) : X509TrustManager {
    /** Whether something else answered at the PC's address. */
    @Volatile
    var refused = false
        private set

    fun socketFactory(): SSLSocketFactory =
        SSLContext.getInstance("TLSv1.3").apply { init(null, arrayOf(this@PinnedCertificate), null) }.socketFactory

    override fun checkServerTrusted(chain: Array<out X509Certificate>?, authType: String?) {
        val found = chain?.firstOrNull()?.let { MessageDigest.getInstance("SHA-256").digest(it.encoded) }
        if (found?.joinToString("") { "%02x".format(it) } != fingerprint) {
            refused = true
            throw CertificateException("This isn't the PC that was paired.")
        }
    }

    override fun checkClientTrusted(chain: Array<out X509Certificate>?, authType: String?) =
        throw CertificateException("Phones don't accept connections.")

    override fun getAcceptedIssuers(): Array<X509Certificate> = emptyArray()
}
