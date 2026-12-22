package com.krostgames.altoque;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.os.Process;
import android.provider.Settings;
import android.text.TextUtils;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.File;
import java.util.HashMap;
import java.util.Map;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;

/** El programa, que está en Rust (crates/altoque-android): lo que se le cuenta y lo que él pide a Android. */
final class Core {
    static final String TAG = "AlToque";
    static final Handler MAIN = new Handler(Looper.getMainLooper());
    /** Para lo que puede tardar: abrir lo que prestan otras apps, copiar una versión nueva. */
    static final ExecutorService ASIDE = Executors.newSingleThreadExecutor();

    private static Context context;
    private static WifiManager.MulticastLock ears;

    static {
        System.loadLibrary("altoque");
    }

    private Core() {}

    private static native void start(String given);

    /** Un pedido como los de la página. Con {@code id} 0 nadie espera la respuesta. */
    static native void invoke(int id, String name, String args);

    /** Lo que miden los datos (cuatro bytes), los datos en JSON y el contenido. {@code null} si no existe. */
    static native byte[] page(String path, String range);

    private static native void tell(String news);

    /** La autoprueba: deja el resultado en el registro y en {@code result}. */
    static native void check(String dir, String result);

    static void begin(Context app) {
        context = app;
        ears = app.getSystemService(WifiManager.class).createMulticastLock("altoque-descubrimiento");
        ears.setReferenceCounted(false);
        Notices.prepare(app);
        String name = Settings.Global.getString(app.getContentResolver(), Settings.Global.DEVICE_NAME);
        start(json(
                "data", new File(app.getFilesDir(), "altoque"),
                "cache", app.getCacheDir(),
                "downloads", Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS),
                "device", TextUtils.isEmpty(name) ? Build.MODEL : name,
                "language", language(app)).toString());
    }

    static String language(Context app) {
        return app.getResources().getConfiguration().getLocales().get(0).toLanguageTag();
    }

    /** Le cuenta algo: {@code say("page", "there", true)}. */
    static void say(String what, Object... about) {
        JSONObject news = json(about);
        try {
            news.put("what", what);
        } catch (JSONException impossible) {
            throw new IllegalArgumentException(impossible);
        }
        tell(news.toString());
    }

    /** {@code json("a", 1, "b", null)} es {@code {"a": 1, "b": null}}. */
    static JSONObject json(Object... pairs) {
        Map<String, Object> all = new HashMap<>();
        for (int i = 0; i < pairs.length; i += 2) {
            all.put((String) pairs[i], pairs[i + 1]);
        }
        return new JSONObject(all);
    }

    /** Android descarta los anuncios de los demás equipos si nadie pide oírlos. Gasta batería: solo cuando hace falta. */
    static void listen() {
        if (MainActivity.isOpen() || TransferService.isWanted()) {
            ears.acquire();
        } else {
            ears.release();
        }
    }

    /** Lo llama Rust, desde cualquier hilo. */
    private static void hear(String what, String with) {
        MAIN.post(() -> {
            try {
                act(what, with);
            } catch (JSONException | RuntimeException problem) {
                Log.w(TAG, "No se pudo hacer «" + what + "»", problem);
            }
        });
    }

    private static void act(String what, String with) throws JSONException {
        MainActivity screen = MainActivity.current;
        switch (what) {
            case "page" -> {
                if (screen != null) {
                    screen.run(with);
                }
            }
            case "pick" -> {
                if (screen != null) {
                    screen.pick(new JSONObject(with));
                } else {
                    say("picked", "items", new JSONArray());
                }
            }
            case "open" -> {
                JSONObject file = new JSONObject(with);
                Files.open(context, file.getString("path"), file.getString("mime"));
            }
            case "reveal" -> Files.reveal(context, with);
            case "browse" -> Files.browse(context, with);
            case "received" -> Files.publish(context, new JSONArray(with));
            case "notice" -> Notices.put(context, new JSONObject(with));
            case "unnotice" -> Notices.remove(context, with);
            case "people" -> People.offer(context, new JSONArray(with));
            case "work" -> TransferService.show(context, new JSONObject(with));
            case "install" -> ASIDE.execute(() -> Updates.install(context, new File(with)));
            case "hide" -> {
                if (screen != null) {
                    screen.moveTaskToBack(true);
                }
            }
            case "restart" -> {
                context.startActivity(Intent.makeRestartActivityTask(new ComponentName(context, MainActivity.class)));
                Process.killProcess(Process.myPid());
            }
            default -> Log.w(TAG, "Android no sabe hacer «" + what + "»");
        }
    }
}
