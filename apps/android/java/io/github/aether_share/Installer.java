package io.github.aether_share;

import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.IntentSender;
import android.content.pm.PackageInstaller;
import android.os.Build;
import java.io.File;
import java.io.OutputStream;
import java.nio.file.Files;

/** Hands a verified package to Android. Android asks the person, and refuses anything that has another key than this app. */
final class Installer {
    private static final String ANSWER = "io.github.aether_share.INSTALLED";
    private static BroadcastReceiver receiver;

    @SuppressWarnings("deprecation") static synchronized void install(Context any, File apk) throws Exception {
        Context c = any.getApplicationContext();
        if (receiver == null) {
            receiver = new BroadcastReceiver() {
                @Override public void onReceive(Context x, Intent i) {
                    int s = i.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
                    if (s == PackageInstaller.STATUS_PENDING_USER_ACTION) {
                        Intent ask = i.getParcelableExtra(Intent.EXTRA_INTENT);
                        MainActivity w = Engine.window;
                        if (ask != null && w != null) w.startActivity(ask);
                    } else if (s != PackageInstaller.STATUS_SUCCESS) {
                        String why = s == PackageInstaller.STATUS_FAILURE_ABORTED ? "Not installed. Nothing has changed, you can install it later" : "Android did not install it, this version stays: " + i.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE);
                        new Thread(() -> { try { Native.call("update_failed", "text", why); } catch (Exception e) { /* the engine has ended */ } }).start();
                    }
                }
            };
            if (Build.VERSION.SDK_INT >= 33) c.registerReceiver(receiver, new IntentFilter(ANSWER), Context.RECEIVER_NOT_EXPORTED);
            else c.registerReceiver(receiver, new IntentFilter(ANSWER));
        }
        PackageInstaller all = c.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams p = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        p.setAppPackageName(c.getPackageName());
        int id = all.createSession(p);
        try (PackageInstaller.Session s = all.openSession(id)) {
            try (OutputStream o = s.openWrite("app", 0, apk.length())) { Files.copy(apk.toPath(), o); s.fsync(o); }
            int mutable = Build.VERSION.SDK_INT >= 31 ? PendingIntent.FLAG_MUTABLE : 0;
            IntentSender t = PendingIntent.getBroadcast(c, id, new Intent(ANSWER).setPackage(c.getPackageName()), PendingIntent.FLAG_UPDATE_CURRENT | mutable).getIntentSender();
            s.commit(t);
        } catch (Exception e) { all.abandonSession(id); throw e; }
    }
}
