package com.krostgames.altoque;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Person;
import android.app.RemoteInput;
import android.content.Context;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.drawable.Icon;
import android.os.Bundle;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.List;

/** Los avisos. Qué dicen y qué hacen sus botones lo decide el programa (crates/altoque-android/src/notices.rs). */
final class Notices {
    /** El del servicio: lo que está en marcha. */
    static final String UNDER_WAY = "transferencias";
    private static final String MESSAGES = "mensajes";
    private static final int ID = 1;

    private static final String KEY = "altoque_key";
    private static final String NAME = "altoque_name";
    private static final String ARGS = "altoque_args";
    private static final String TEXT = "text";

    private Notices() {}

    private static NotificationManager manager(Context context) {
        return context.getSystemService(NotificationManager.class);
    }

    static void prepare(Context context) {
        manager(context).createNotificationChannels(List.of(
                new NotificationChannel(MESSAGES, context.getString(R.string.messages), NotificationManager.IMPORTANCE_HIGH),
                new NotificationChannel("solicitudes", context.getString(R.string.requests), NotificationManager.IMPORTANCE_HIGH),
                new NotificationChannel("recibidos", context.getString(R.string.finished), NotificationManager.IMPORTANCE_DEFAULT),
                new NotificationChannel(UNDER_WAY, context.getString(R.string.under_way), NotificationManager.IMPORTANCE_LOW)));
    }

    static Notification.Builder builder(Context context, String channel) {
        return new Notification.Builder(context, channel).setSmallIcon(R.drawable.ic_notification).setColor(context.getColor(R.color.accent));
    }

    static PendingIntent openApp(Context context, String id, String route) {
        Intent open = MainActivity.inside(context).setIdentifier(id).putExtra(MainActivity.ROUTE, route);
        return PendingIntent.getActivity(context, 0, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static void put(Context context, JSONObject notice) throws JSONException {
        String key = notice.getString("key");
        String who = notice.getString("who");
        String title = notice.getString("title");
        String text = notice.getString("text");
        Bitmap face = People.face(who, notice.getString("color"), false);
        Notification.Builder made = builder(context, notice.getString("channel"))
                .setContentTitle(title)
                .setContentText(text)
                .setLargeIcon(face)
                .setAutoCancel(true)
                .setContentIntent(openApp(context, key, notice.getString("route")));
        // Lo que pide una respuesta sigue esperándola aunque se aparte el aviso.
        String leaves = notice.getBoolean("waits") ? null : key;
        if (leaves != null) {
            made.setDeleteIntent(send(context, key + "#", new Intent().putExtra(KEY, key), false));
        }
        if (MESSAGES.equals(notice.getString("channel"))) {
            Person them = new Person.Builder().setName(who).setIcon(Icon.createWithBitmap(face)).build();
            Notification.MessagingStyle style = new Notification.MessagingStyle(new Person.Builder().setName(context.getString(R.string.you)).build());
            JSONArray lines = notice.getJSONArray("lines");
            for (int i = 0; i < lines.length(); i++) {
                style.addMessage(lines.getString(i), System.currentTimeMillis(), them);
            }
            made.setStyle(style).setCategory(Notification.CATEGORY_MESSAGE);
        } else {
            made.setStyle(new Notification.BigTextStyle().bigText(text));
        }
        JSONArray actions = notice.getJSONArray("actions");
        for (int i = 0; i < actions.length(); i++) {
            made.addAction(action(context, key + "#" + i, leaves, actions.getJSONObject(i)));
        }
        manager(context).notify(key, ID, made.build());
    }

    private static Notification.Action action(Context context, String id, String leaves, JSONObject what) throws JSONException {
        String label = what.getString("label");
        boolean reply = what.getBoolean("reply");
        Intent does = what.getBoolean("screen") ? MainActivity.inside(context).setIdentifier(id) : new Intent();
        does.putExtra(NAME, what.getString("name")).putExtra(ARGS, what.getString("args")).putExtra(KEY, leaves);
        PendingIntent pending = what.getBoolean("screen")
                ? PendingIntent.getActivity(context, 0, does, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT)
                : send(context, id, does, reply);
        Notification.Action.Builder made = new Notification.Action.Builder(null, label, pending);
        if (reply) {
            made.addRemoteInput(new RemoteInput.Builder(TEXT).setLabel(label).build()).setAllowGeneratedReplies(true);
        }
        return made.build();
    }

    /** Lo que se hace sin abrir la app. Para responder, Android escribe en él lo que se tecleó: por eso puede cambiar. */
    private static PendingIntent send(Context context, String id, Intent does, boolean reply) {
        int kind = reply ? PendingIntent.FLAG_MUTABLE : PendingIntent.FLAG_IMMUTABLE;
        does.setClass(context, Answers.class).setIdentifier(id);
        return PendingIntent.getBroadcast(context, 0, does, kind | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static void remove(Context context, String key) {
        manager(context).cancel(key, ID);
    }

    /** Con la app a la vista, lo mismo se ve en ella. */
    static void clear(Context context) {
        manager(context).cancelAll();
    }

    /** Se tocó un botón de un aviso, se respondió o se apartó. */
    static void act(Context context, Intent intent) {
        String name = intent.getStringExtra(NAME);
        String key = intent.getStringExtra(KEY);
        try {
            if (name != null) {
                JSONObject args = new JSONObject(intent.getStringExtra(ARGS));
                Bundle written = RemoteInput.getResultsFromIntent(intent);
                if (written != null) {
                    args.put("text", String.valueOf(written.getCharSequence(TEXT)));
                }
                Core.invoke(0, name, args.toString());
            }
        } catch (JSONException impossible) {
            Log.w(Core.TAG, "Un aviso trae datos que no se entienden", impossible);
        }
        if (key != null) {
            Core.invoke(0, "dismiss", Core.json("key", key).toString());
            remove(context, key);
        }
    }
}
