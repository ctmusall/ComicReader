package io.github.ctmusall.comicreader;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.IBinder;
import android.os.PowerManager;

/**
 * Keeps the app's process running, with a notification, while downloads run in the background. Android freezes or
 * ends a backgrounded app otherwise. The downloads themselves run on a native thread; the app starts this service
 * when its download queue fills and stops it when the queue is empty.
 */
public class DownloadService extends Service {
    private static final String CHANNEL = "downloads";
    private PowerManager.WakeLock lock;

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        nm.createNotificationChannel(new NotificationChannel(CHANNEL, "Downloads", NotificationManager.IMPORTANCE_LOW));
        Intent open = getPackageManager().getLaunchIntentForPackage(getPackageName());
        // Sent again by the app with the current issue ("title"), its percent ("progress", -1 unknown) and the
        // number of active downloads ("active"); updates the same notification.
        String title = intent == null ? null : intent.getStringExtra("title");
        Notification.Builder b = new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle("Downloading comics")
                .setContentText("Panel Peeper keeps downloading while you use other apps.")
                .setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .setOnlyAlertOnce(true)
                .setOngoing(true);
        if (title != null) {
            int active = intent.getIntExtra("active", 1);
            int progress = intent.getIntExtra("progress", -1);
            b.setContentTitle(active == 1 ? "Downloading 1 comic" : "Downloading " + active + " comics")
                    .setContentText(title)
                    .setProgress(100, Math.max(progress, 0), progress < 0);
        }
        startForeground(1, b.build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        if (lock == null) {
            // Keeps the CPU running with the screen off.
            lock = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "PanelPeeper:download");
            lock.setReferenceCounted(false);
            lock.acquire(6 * 60 * 60 * 1000L);
        }
        return START_NOT_STICKY;
    }

    /** Android 15 caps data-sync services at 6 hours a day. */
    @Override
    public void onTimeout(int startId, int fgsType) {
        stopSelf();
    }

    @Override
    public void onDestroy() {
        if (lock != null) {
            lock.release();
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
