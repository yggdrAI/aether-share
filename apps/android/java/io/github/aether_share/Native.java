package io.github.aether_share;

import android.content.Context;
import org.json.JSONException;
import org.json.JSONObject;

/** The engine, written in Rust: apps/android/native. Every answer is {"ok": …} or {"error": "…"}. */
final class Native {
    static { System.loadLibrary("aethershare"); }

    static native String start(Context app, String dir, String name, String downloads);
    static native String stop();
    static native String call(String cmd, String args);
    /** The files belong to the engine afterwards; -1 stands for a folder. */
    static native String add(String names, int[] fds);
    static native String next();

    static Object ok(String answer) throws Exception {
        JSONObject o = new JSONObject(answer);
        if (o.has("error")) throw new Exception(o.getString("error"));
        return o.opt("ok");
    }
    static Object call(String cmd, Object... args) throws Exception {
        JSONObject o = new JSONObject();
        for (int i = 0; i < args.length; i += 2) o.put((String) args[i], args[i + 1]);
        return ok(call(cmd, o.toString()));
    }
    private Native() {}
}
