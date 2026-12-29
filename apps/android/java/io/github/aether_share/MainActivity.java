package io.github.aether_share;

import android.Manifest;
import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.DownloadManager;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Insets;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.os.Environment;
import android.os.Parcelable;
import android.provider.DocumentsContract;
import android.provider.Settings;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.webkit.JavascriptInterface;
import android.webkit.PermissionRequest;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import java.io.ByteArrayInputStream;
import java.io.IOException;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

/** A window for the same page that the desktop app shows. Everything else happens in Engine and Native. */
public class MainActivity extends Activity {
    // Never leaves the phone: every request to it is answered from the app's own files
    private static final String HOME = "https://app.aethershare.invalid/";
    private static final int FILES = 1, FOLDER = 2, CAMERA = 3, INSTALLING = 4;

    private final ExecutorService work = Executors.newCachedThreadPool();
    private WebView web;
    private int picking = -1, installing = -1;
    private PermissionRequest camera;
    volatile boolean visible;

    @SuppressLint("SetJavaScriptEnabled")
    @Override protected void onCreate(Bundle old) {
        super.onCreate(old);
        Engine.window = this;
        Engine.start(this);
        web = new WebView(this);
        web.setBackgroundColor(Color.TRANSPARENT);
        web.getSettings().setJavaScriptEnabled(true);
        web.getSettings().setDomStorageEnabled(true);
        web.getSettings().setAllowFileAccess(false);
        web.getSettings().setAllowContentAccess(false);
        web.getSettings().setMediaPlaybackRequiresUserGesture(false);
        web.getSettings().setTextZoom(100);
        web.addJavascriptInterface(new Host(), "Host");
        web.setWebViewClient(new WebViewClient() {
            @Override public WebResourceResponse shouldInterceptRequest(WebView v, WebResourceRequest r) { return asset(r.getUrl()); }
            @Override public boolean shouldOverrideUrlLoading(WebView v, WebResourceRequest r) { return true; }
        });
        web.setWebChromeClient(new WebChromeClient() {
            @Override public void onPermissionRequest(PermissionRequest r) {
                if (!r.getOrigin().toString().startsWith(HOME.substring(0, HOME.length() - 1)) || !List.of(r.getResources()).equals(List.of(PermissionRequest.RESOURCE_VIDEO_CAPTURE))) { r.deny(); return; }
                if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) r.grant(r.getResources());
                else { camera = r; requestPermissions(new String[] {Manifest.permission.CAMERA}, CAMERA); }
            }
        });
        FrameLayout frame = new FrameLayout(this);
        frame.addView(web);
        frame.setOnApplyWindowInsetsListener((v, i) -> {
            Insets s = i.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout() | WindowInsets.Type.ime());
            v.setPadding(s.left, s.top, s.right, s.bottom);
            return WindowInsets.CONSUMED;
        });
        getWindow().setDecorFitsSystemWindows(false);
        setContentView(frame);
        if (Build.VERSION.SDK_INT >= 33) getOnBackInvokedDispatcher().registerOnBackInvokedCallback(0, this::back);
        web.loadUrl(HOME + "index.html");
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED)
            requestPermissions(new String[] {Manifest.permission.POST_NOTIFICATIONS}, 0);
        if (old == null) shared(getIntent());
    }
    @Override protected void onNewIntent(Intent i) { super.onNewIntent(i); shared(i); }
    @Override protected void onStart() { super.onStart(); visible = true; event("{}"); }
    @Override protected void onStop() { visible = false; super.onStop(); }
    @Override protected void onDestroy() {
        if (Engine.window == this) Engine.window = null;
        work.shutdown();
        web.destroy();
        Engine.leave();
        super.onDestroy();
    }
    @SuppressWarnings("deprecation") @Override public void onBackPressed() { back(); }
    private void back() { web.evaluateJavascript("window.__back()", r -> { if (!"true".equals(r)) moveTaskToBack(true); }); }

    private WebResourceResponse asset(Uri u) {
        String path = u.toString().startsWith(HOME) ? u.getPath().substring(1) : "?";
        String type = path.endsWith(".html") ? "text/html" : path.endsWith(".js") ? "text/javascript" : path.endsWith(".css") ? "text/css" : null;
        try {
            if (type != null) return new WebResourceResponse(type, "utf-8", 200, "OK", Map.of("Cache-Control", "no-store"), getAssets().open(path));
        } catch (IOException e) { /* not there */ }
        return new WebResourceResponse("text/plain", "utf-8", 404, "Not found", Map.of(), new ByteArrayInputStream(new byte[0]));
    }

    // ---- to the page
    /** Only ever gets JSON, which is also safe as JavaScript. */
    private void run(String js) { runOnUiThread(() -> { if (!isDestroyed()) web.evaluateJavascript(js, null); }); }
    void event(String json) { run("window.__event && __event(" + json + ")"); }
    private void reply(int id, String answer) { run("__reply(" + id + "," + answer + ")"); }
    private static String good(Object v) { try { return new JSONObject().put("ok", v == null ? JSONObject.NULL : v).toString(); } catch (Exception e) { return "{}"; } }
    private static String bad(Exception e) {
        try { return new JSONObject().put("error", String.valueOf(e.getMessage())).toString(); } catch (Exception x) { return "{}"; }
    }

    private final class Host {
        @JavascriptInterface public void invoke(int id, String cmd, String args) {
            work.execute(() -> {
                String a;
                try { a = here(id, cmd, new JSONObject(args), args); } catch (Exception e) { a = bad(e); }
                if (a != null) reply(id, a);
            });
        }
    }
    /** What only Android can do; everything else goes to the engine. Null: the answer comes later. */
    private String here(int id, String cmd, JSONObject a, String raw) throws Exception {
        switch (cmd) {
            case "pick": {
                boolean folder = a.optBoolean("folder");
                Intent i = folder ? new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE) : new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*").putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                runOnUiThread(() -> { picking = id; startActivityForResult(i, folder ? FOLDER : FILES); });
                return null;
            }
            case "open_folder": folder(new java.io.File(a.getString("path"))); return good(null);
            case "open_item": case "reveal_item": {
                JSONObject i = new JSONObject(Native.call("item", raw));
                if (!i.has("ok")) return i.toString();
                i = i.getJSONObject("ok");
                if (cmd.equals("open_item") && !i.getBoolean("folder")) { if (!i.getBoolean("opens")) throw new Exception("this kind is not opened from here. Show it in its folder instead"); view(id, i.getString("path")); return null; }
                java.io.File f = new java.io.File(i.getString("path"));
                folder(i.getBoolean("folder") && cmd.equals("open_item") ? f : f.getParentFile());
                return good(null);
            }
            case "open_page": startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse("https://github.com/yggdrAI/aether-share/releases/latest"))); return good(null);
            case "install_update": {
                if (getPackageManager().canRequestPackageInstalls()) return install();
                // The first time. Asking for this in the middle of an installation would end it
                Intent i = new Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + getPackageName()));
                runOnUiThread(() -> {
                    installing = id;
                    try { startActivityForResult(i, INSTALLING); } catch (RuntimeException e) { installing = -1; reply(id, bad(e)); }
                });
                return null;
            }
            case "copy": getSystemService(ClipboardManager.class).setPrimaryClip(ClipData.newPlainText("Aether Share", a.getString("text"))); return good(null);
            case "paste": {
                ClipData c = getSystemService(ClipboardManager.class).getPrimaryClip();
                return good(c == null || c.getItemCount() == 0 ? "" : c.getItemAt(0).coerceToText(this).toString());
            }
            case "bars": {
                boolean light = a.getBoolean("light");
                int colour = Color.parseColor(a.getString("colour")), both = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
                runOnUiThread(() -> {
                    ((View) web.getParent()).setBackgroundColor(colour);
                    getWindow().getInsetsController().setSystemBarsAppearance(light ? both : 0, both);
                });
                return good(null);
            }
            case "set_autostart": Engine.always(this, a.getBoolean("on")); return good(null);
            case "state": {
                if (Engine.problem != null) throw new Exception(Engine.problem);
                JSONObject s = new JSONObject(Native.call(cmd, raw));
                if (s.has("ok")) s.getJSONObject("ok").put("autostart", Engine.always(this));
                return s.toString();
            }
            default: return Native.call(cmd, raw);
        }
    }

    private String install() throws Exception {
        JSONObject r = new JSONObject(Native.call("ready_update", "{}"));
        if (!r.has("ok")) return r.toString();
        try { Installer.install(this, new java.io.File(r.getString("ok"))); return good(null); }
        catch (Exception e) { Native.call("update_failed", "text", "Installing did not work, this version stays: " + e.getMessage()); throw e; }
    }

    // ---- files
    /** Other apps get a file through the system's media list, for reading only. */
    private void view(int id, String path) {
        MediaScannerConnection.scanFile(this, new String[] {path}, null, (p, u) -> {
            try {
                if (u == null) throw new Exception("Android does not find this file");
                String type = getContentResolver().getType(u);
                startActivity(Intent.createChooser(new Intent(Intent.ACTION_VIEW).setDataAndType(u, type == null ? "*/*" : type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION), null));
                reply(id, good(null));
            } catch (Exception e) { reply(id, bad(e)); }
        });
    }
    /** The Files app at this place; if it cannot do that, the list of downloads. */
    private void folder(java.io.File f) {
        String root = Environment.getExternalStorageDirectory() + "/", p = f.getPath() + "/";
        try {
            if (!p.startsWith(root)) throw new IllegalArgumentException();
            Uri u = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:" + f.getPath().substring(root.length()));
            startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(u, DocumentsContract.Document.MIME_TYPE_DIR));
        } catch (RuntimeException e) { startActivity(new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS)); }
    }
    private interface Turn { String into(Uri u) throws Exception; }
    private JSONArray all(List<Uri> l, Turn t) throws Exception {
        JSONArray out = new JSONArray();
        for (Uri u : l) out.put(t.into(u));
        return out;
    }
    private static List<Uri> uris(Intent i) {
        List<Uri> l = new ArrayList<>();
        ClipData c = i.getClipData();
        if (c != null) for (int n = 0; n < c.getItemCount(); n++) if (c.getItemAt(n).getUri() != null) l.add(c.getItemAt(n).getUri());
        if (l.isEmpty() && i.getData() != null) l.add(i.getData());
        return l;
    }
    @Override protected void onActivityResult(int what, int result, Intent i) {
        if (what == INSTALLING) {
            int id = installing;
            installing = -1;
            if (id >= 0) work.execute(() -> {
                String a;
                try { a = getPackageManager().canRequestPackageInstalls() ? install() : bad(new Exception("Android does not allow it yet. Press Install again, and allow Aether Share")); } catch (Exception e) { a = bad(e); }
                reply(id, a);
            });
            return;
        }
        int id = picking;
        picking = -1;
        if (id < 0) return;
        List<Uri> l = result == RESULT_OK && i != null ? uris(i) : List.of();
        work.execute(() -> {
            try { reply(id, good(all(l, u -> what == FOLDER ? Files.folder(this, u) : Files.file(this, u)))); } catch (Exception e) { reply(id, bad(e)); }
        });
    }
    @Override public void onRequestPermissionsResult(int what, String[] names, int[] results) {
        if (what != CAMERA || camera == null) return;
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) camera.grant(camera.getResources()); else camera.deny();
        camera = null;
    }
    /** From the share menu of another app. */
    @SuppressWarnings("deprecation") private void shared(Intent i) {
        String a = i == null ? null : i.getAction();
        if (!Intent.ACTION_SEND.equals(a) && !Intent.ACTION_SEND_MULTIPLE.equals(a)) return;
        List<Uri> l = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(a)) { if (i.getParcelableExtra(Intent.EXTRA_STREAM) instanceof Uri u) l.add(u); }
        else { ArrayList<Parcelable> m = i.getParcelableArrayListExtra(Intent.EXTRA_STREAM); if (m != null) for (Parcelable p : m) if (p instanceof Uri u) l.add(u); }
        CharSequence text = i.getCharSequenceExtra(Intent.EXTRA_TEXT);
        work.execute(() -> {
            try {
                if (!l.isEmpty()) Native.call("give", "paths", all(l, u -> Files.file(this, u)));
                else if (text != null) Native.call("give", "text", text.toString());
                event("{}");
            } catch (Exception e) { event("{\"event\":\"problem\",\"data\":" + JSONObject.quote(String.valueOf(e.getMessage())) + "}"); }
        });
    }
}
