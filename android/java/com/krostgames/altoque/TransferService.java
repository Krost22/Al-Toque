package com.krostgames.altoque;

import android.app.Notification;
import android.app.Service;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.IBinder;
import android.os.PowerManager;
import android.util.Log;

import org.json.JSONObject;

/**
 * Mientras existe, Android no duerme la app aunque se cambie a otra: mientras pasan archivos, y siempre con «Mantener
 * conectado». Qué dice su aviso lo decide el programa.
 */
public final class TransferService extends Service {
    private static final int ID = 4583;

    /** Lo último que pidió el programa: keep, busy, percent, title y text. */
    private static JSONObject work = new JSONObject();
    private static TransferService running;
    private static PowerManager.WakeLock awake;
    private static WifiManager.WifiLock wifi;

    static boolean isWanted() {
        return work.optBoolean("busy") || work.optBoolean("keep");
    }

    static void show(Context context, JSONObject now) {
        boolean busy = now.optBoolean("busy");
        boolean keep = now.optBoolean("keep");
        if (busy != work.optBoolean("busy")) {
            hold(context, busy);
            MainActivity.keepScreenOn(busy);
        }
        if (keep != work.optBoolean("keep")) {
            int wake = keep ? PackageManager.COMPONENT_ENABLED_STATE_ENABLED : PackageManager.COMPONENT_ENABLED_STATE_DEFAULT;
            context.getPackageManager().setComponentEnabledSetting(new ComponentName(context, Wake.class), wake, PackageManager.DONT_KILL_APP);
        }
        work = now;
        Core.listen();
        if (isWanted()) {
            MainActivity.askToNotify();
        }
        again(context);
    }

    /** Deja el servicio como hace falta ahora. */
    static void again(Context context) {
        if (running != null) {
            if (isWanted()) {
                running.appear();
            } else {
                running.leave();
            }
        } else if (isWanted()) {
            try {
                context.startForegroundService(new Intent(context, TransferService.class));
            } catch (IllegalStateException notNow) {
                // Android 12 no lo permite con la app fuera de la vista. El envío sigue mientras no la duerma.
                Log.w(Core.TAG, "Android no dejó empezar el servicio: " + notNow.getMessage());
            }
        }
    }

    /** Que ni el procesador ni la Wi-Fi se duerman a mitad de un envío. */
    @SuppressWarnings("deprecation")
    private static void hold(Context context, boolean busy) {
        if (awake == null) {
            awake = context.getSystemService(PowerManager.class).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "altoque:envio");
            wifi = context.getSystemService(WifiManager.class).createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "altoque:envio");
            awake.setReferenceCounted(false);
            wifi.setReferenceCounted(false);
        }
        if (busy) {
            awake.acquire();
            wifi.acquire();
        } else {
            awake.release();
            wifi.release();
        }
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        running = this;
        // Lo primero, siempre: Android cierra la app si un servicio que empezó así no muestra su aviso.
        appear();
        // Un envío corto puede acabar antes de llegar aquí. Sin nada en «work», Android abrió la app él solo y falta que hable.
        if (work.length() > 0 && !isWanted()) {
            leave();
        }
        return work.optBoolean("keep") ? START_STICKY : START_NOT_STICKY;
    }

    private void leave() {
        running = null;
        stopSelf();
    }

    private void appear() {
        Notification.Builder made = Notices.builder(this, Notices.UNDER_WAY)
                .setContentTitle(work.optString("title", "Al Toque"))
                .setContentText(work.optString("text"))
                .setContentIntent(Notices.openApp(this, "service", ""))
                .setCategory(Notification.CATEGORY_SERVICE)
                // Aparte: si Android lo junta con los demás, esconde sus botones.
                .setGroup("servicio")
                .setOngoing(true)
                .setShowWhen(false);
        if (work.optBoolean("busy")) {
            made.setProgress(100, work.optInt("percent"), work.isNull("percent"));
        }
        try {
            startForeground(ID, made.build(), ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE);
        } catch (IllegalStateException | SecurityException denied) {
            Log.w(Core.TAG, "Android no dejó seguir al servicio: " + denied.getMessage());
            leave();
        }
    }

    @Override
    public void onDestroy() {
        if (running == this) {
            running = null;
        }
        super.onDestroy();
    }
}
