package app.hush.phone

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.os.IBinder
import android.os.PowerManager
import kotlinx.coroutines.MainScope
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

/** Keeps a long sync running if you leave the app or turn the screen off. Stops when it's done. */
class SyncService : Service() {
    private val scope = MainScope()
    private var lock: PowerManager.WakeLock? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        startForeground(NOTIFICATION, notification(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC)
        if (lock == null) {
            lock = getSystemService(PowerManager::class.java)
                .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "hush:sync")
                // The limit is only in case something goes wrong.
                .apply { acquire(60 * 60 * 1000L) }
            scope.launch {
                (application as HushApp).sync.first { it !is SyncState.Running }
                stopSelf()
            }
        }
        return START_NOT_STICKY
    }

    private fun notification() = android.app.Notification.Builder(this, channel())
        .setSmallIcon(R.drawable.ic_moon)
        .setContentTitle("Copying songs from your PC")
        .setContentIntent(
            PendingIntent.getActivity(this, 0, Intent(this, MainActivity::class.java), PendingIntent.FLAG_IMMUTABLE),
        )
        .setOngoing(true)
        .build()

    private fun channel(): String {
        val channel = NotificationChannel("sync", "Copying songs", NotificationManager.IMPORTANCE_LOW)
        getSystemService(NotificationManager::class.java).createNotificationChannel(channel)
        return channel.id
    }

    /** Newer Android versions limit how long this can run. The next sync continues where it stopped. */
    override fun onTimeout(startId: Int, fgsType: Int) = stopSelf()

    override fun onDestroy() {
        lock?.let { if (it.isHeld) it.release() }
        scope.cancel()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    companion object {
        private const val NOTIFICATION = 2001

        fun start(context: Context) {
            try {
                context.startForegroundService(Intent(context, SyncService::class.java))
            } catch (_: IllegalStateException) {
                // The app was closed just now. The sync still continues while Android allows it.
            }
        }
    }
}
