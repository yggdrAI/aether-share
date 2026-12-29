package io.github.aether_share;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;
import android.provider.Settings;
import android.util.Log;
import java.io.File;
import org.json.JSONObject;

/** Keeps the engine alive while the app is open, while something is on its way, or always if the person wants that. */
public class Engine extends Service {
    static final String TAG = "AetherShare", ACCEPT = "accept", DECLINE = "decline", QUIT = "quit";
    private static final int HERE = 1;
    /** The window, if there is one. */
    static volatile MainActivity window;
    static volatile String problem;
    private static volatile int live;
    private static Engine self;

    private final Handler main = new Handler(Looper.getMainLooper());
    private NotificationManager notes;
    private WifiManager.MulticastLock multicast;
    private WifiManager.WifiLock wifi;
    private PowerManager.WakeLock awake;
    private ConnectivityManager.NetworkCallback networks;
    private String said = "";

    static void start(Context c) { c.startForegroundService(new Intent(c, Engine.class)); }
    static boolean always(Context c) { return c.getSharedPreferences("app", 0).getBoolean("always", false); }
    static void always(Context c, boolean on) { c.getSharedPreferences("app", 0).edit().putBoolean("always", on).apply(); }
    /** Nobody looks any more: end, unless there is a reason to stay. */
    static void leave() {
        Engine e = self;
        if (e != null && window == null && live == 0 && !always(e)) e.stopSelf();
    }

    @Override public void onCreate() {
        super.onCreate();
        self = this;
        notes = getSystemService(NotificationManager.class);
        channel("here", R.string.channel_here, NotificationManager.IMPORTANCE_LOW);
        channel("ask", R.string.channel_ask, NotificationManager.IMPORTANCE_HIGH);
        channel("end", R.string.channel_end, NotificationManager.IMPORTANCE_DEFAULT);
        front(here(getString(R.string.ready), -1));

        WifiManager w = getApplicationContext().getSystemService(WifiManager.class);
        multicast = w.createMulticastLock(TAG); // without it Android throws away what finds other devices
        multicast.setReferenceCounted(false);
        multicast.acquire();
        wifi = w.createWifiLock(Build.VERSION.SDK_INT >= 34 ? WifiManager.WIFI_MODE_FULL_LOW_LATENCY : WifiManager.WIFI_MODE_FULL_HIGH_PERF, TAG);
        wifi.setReferenceCounted(false);
        awake = getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, TAG + ":transfer");
        awake.setReferenceCounted(false);

        String name = Settings.Global.getString(getContentResolver(), Settings.Global.DEVICE_NAME);
        File to = new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Aether Share");
        String device = name == null || name.isBlank() ? Build.MODEL : name;
        new Thread(() -> {
            try {
                Native.ok(Native.start(getApplicationContext(), new File(getFilesDir(), "engine").getPath(), device, to.getPath()));
                problem = null;
            } catch (Exception e) {
                Log.e(TAG, "start", e);
                problem = e.getMessage();
            }
            main.post(this::watchNetworks);
            tell("{}");
            for (String s; (s = Native.next()) != null; ) event(s);
        }, "engine").start();
    }
    private void watchNetworks() {
        if (self != this) return;
        networks = new ConnectivityManager.NetworkCallback() {
            private String last;
            private Boolean metered;
            @Override public void onLinkPropertiesChanged(Network n, LinkProperties p) {
                String now = n + " " + p.getLinkAddresses();
                if (last != null && !last.equals(now)) changed();
                last = now;
            }
            // Comes at once for the network that is there, too
            @Override public void onCapabilitiesChanged(Network n, NetworkCapabilities c) {
                boolean now = !c.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED);
                if (metered != null && metered == now) return;
                metered = now;
                tellMetered();
            }
            @Override public void onLost(Network n) { last = ""; }
        };
        getSystemService(ConnectivityManager.class).registerDefaultNetworkCallback(networks);
    }
    /** Updates are fetched by themselves only where that costs nothing. Asks again, because threads may overtake each other. */
    private void tellMetered() {
        ConnectivityManager m = getSystemService(ConnectivityManager.class);
        new Thread(() -> { try { Native.call("metered", "on", m.isActiveNetworkMetered()); } catch (Exception e) { Log.w(TAG, "metered", e); } }).start();
    }
    private static void changed() {
        new Thread(() -> { try { Native.call("network"); } catch (Exception e) { Log.w(TAG, "network", e); } }).start();
    }

    @Override public int onStartCommand(Intent i, int flags, int id) {
        String what = i == null ? null : i.getAction();
        if (QUIT.equals(what)) {
            always(this, false);
            MainActivity w = window;
            if (w != null) w.finishAndRemoveTask();
            stopSelf();
        } else if (ACCEPT.equals(what) || DECLINE.equals(what)) {
            String transfer = i.getStringExtra("id");
            notes.cancel(transfer, 0);
            new Thread(() -> { try { Native.call("answer", "transfer", transfer, "accept", ACCEPT.equals(what)); } catch (Exception e) { Log.w(TAG, "answer", e); } }).start();
        }
        return always(this) ? START_STICKY : START_NOT_STICKY;
    }
    @Override public void onDestroy() {
        self = null;
        live = 0;
        if (networks != null) getSystemService(ConnectivityManager.class).unregisterNetworkCallback(networks);
        multicast.release();
        wifi.release();
        awake.release();
        Native.stop();
        super.onDestroy();
    }
    @Override public IBinder onBind(Intent i) { return null; }
    @Override public void onTaskRemoved(Intent i) { window = null; leave(); }

    private static void tell(String event) {
        MainActivity w = window;
        if (w != null) w.event(event);
    }
    private void event(String s) {
        try {
            JSONObject o = new JSONObject(s);
            tell(o.getString("event"));
            JSONObject note = o.optJSONObject("note");
            int now = o.getInt("live"), share = o.getInt("share");
            double speed = o.getDouble("speed");
            main.post(() -> {
                if (self != this) return;
                boolean was = live > 0;
                live = now;
                if (now > 0) { awake.acquire(60 * 60 * 1000L); wifi.acquire(); } else if (was) { awake.release(); wifi.release(); }
                String text = now == 0 ? getString(R.string.ready) : getString(R.string.moving, share, speed / 1e6);
                if (!text.equals(said)) { said = text; notes.notify(HERE, here(text, now == 0 ? -1 : share)); }
                if (note != null) note(note);
                if (now == 0 && was) main.postDelayed(Engine::leave, 5000); // what was sent last still has to say goodbye
            });
        } catch (Exception e) { Log.w(TAG, "event", e); }
    }

    private void channel(String id, int name, int importance) { notes.createNotificationChannel(new NotificationChannel(id, getString(name), importance)); }
    private void front(Notification n) { startForeground(HERE, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE); }
    private PendingIntent open() {
        return PendingIntent.getActivity(this, 0, new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP), PendingIntent.FLAG_IMMUTABLE);
    }
    private Notification.Action act(String what, String id, int label) {
        Intent i = new Intent(this, Engine.class).setAction(what).putExtra("id", id);
        return new Notification.Action.Builder(null, getString(label), PendingIntent.getService(this, (what + id).hashCode(), i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT)).build();
    }
    private Notification here(String text, int share) {
        Notification.Builder b = new Notification.Builder(this, "here").setSmallIcon(R.drawable.note).setContentTitle(getString(R.string.app)).setContentText(text)
            .setContentIntent(open()).setOngoing(true).setOnlyAlertOnce(true).addAction(act(QUIT, "", R.string.quit));
        if (share >= 0) b.setProgress(100, share, false);
        return b.build();
    }
    private void note(JSONObject n) {
        String kind = n.optString("kind"), id = n.optString("id");
        MainActivity w = window;
        if (kind.equals("end")) notes.cancel(id, 0); // the question is settled
        if (w != null && w.visible) return;
        Notification.Builder b = new Notification.Builder(this, kind.equals("end") ? "end" : "ask").setSmallIcon(R.drawable.note)
            .setContentTitle(n.optString("title")).setContentText(n.optString("body")).setContentIntent(open()).setAutoCancel(true);
        if (kind.equals("offer")) b.addAction(act(DECLINE, id, R.string.decline)).addAction(act(ACCEPT, id, R.string.accept)).setTimeoutAfter(120_000);
        notes.notify(id, 0, b.build());
    }

    /** After the phone was switched on, for those who want to be reachable always. */
    public static class Boot extends android.content.BroadcastReceiver {
        @Override public void onReceive(Context c, Intent i) {
            if (Intent.ACTION_BOOT_COMPLETED.equals(i.getAction()) && always(c)) Engine.start(c);
        }
    }
}
