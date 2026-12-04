package io.github.ctmusall.comicreader;

import android.app.Activity;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.pm.PackageInstaller;
import android.net.Uri;
import android.provider.Settings;
import android.util.Log;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;

/**
 * Installs a downloaded APK over the running app. It updates in place only when signed with the same key as the
 * installed copy (CI's release key). Android shows its own confirmation screen; the app restarts on the new version.
 */
public final class Updater {
    private static final String ACTION = "io.github.ctmusall.comicreader.INSTALL_STATUS";
    private static boolean registered;

    /** False if the user must first allow this app to install apps: their settings page is opened instead. */
    public static boolean install(Activity a, String path) throws Exception {
        if (!a.getPackageManager().canRequestPackageInstalls()) {
            a.startActivity(new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + a.getPackageName())));
            return false;
        }
        if (!registered) {
            registered = true;
            a.getApplicationContext().registerReceiver(new BroadcastReceiver() {
                @Override
                public void onReceive(Context c, Intent i) {
                    int status = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
                    if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                        @SuppressWarnings("deprecation") // the typed overload needs API 33
                        Intent confirm = i.getParcelableExtra(Intent.EXTRA_INTENT);
                        if (confirm != null) a.startActivity(confirm.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                    } else if (status != PackageInstaller.STATUS_SUCCESS) {
                        Log.w("PanelPeeper", "update: " + i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
                    }
                }
            }, new IntentFilter(ACTION), Context.RECEIVER_NOT_EXPORTED);
        }
        PackageInstaller pi = a.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams params = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        params.setAppPackageName(a.getPackageName());
        int id = pi.createSession(params);
        try (PackageInstaller.Session s = pi.openSession(id)) {
            try (InputStream in = new FileInputStream(path); OutputStream out = s.openWrite("base.apk", 0, -1)) {
                byte[] buf = new byte[1 << 16];
                for (int n; (n = in.read(buf)) > 0; ) out.write(buf, 0, n);
                s.fsync(out);
            }
            Intent status = new Intent(ACTION).setPackage(a.getPackageName());
            s.commit(PendingIntent.getBroadcast(a, id, status, PendingIntent.FLAG_UPDATE_CURRENT | PendingIntent.FLAG_MUTABLE).getIntentSender());
        }
        return true;
    }
}
