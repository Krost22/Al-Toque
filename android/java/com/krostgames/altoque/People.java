package com.krostgames.altoque;

import android.app.Person;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ShortcutInfo;
import android.content.pm.ShortcutManager;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.Color;
import android.graphics.Paint;
import android.graphics.Typeface;
import android.graphics.drawable.Icon;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.Set;

/** Los compañeros en el menú «Compartir» de las demás apps, y al dejar pulsado el ícono. */
final class People {
    /** Como en res/xml/shortcuts.xml. */
    private static final String CATEGORY = "com.krostgames.altoque.PERSON";
    private static final int SIDE = 216;

    private People() {}

    static void offer(Context context, JSONArray people) throws JSONException {
        List<ShortcutInfo> all = new ArrayList<>();
        for (int i = 0; i < people.length(); i++) {
            JSONObject person = people.getJSONObject(i);
            String id = person.getString("id");
            String name = person.getString("name");
            Icon icon = Icon.createWithAdaptiveBitmap(face(name, person.getString("color"), true));
            all.add(new ShortcutInfo.Builder(context, id)
                    .setShortLabel(name)
                    .setIcon(icon)
                    .setIntent(MainActivity.inside(context).setAction(Intent.ACTION_VIEW).putExtra(MainActivity.ROUTE, "/chat/" + id))
                    .setCategories(Set.of(CATEGORY))
                    .setPerson(new Person.Builder().setName(name).setKey(id).build())
                    .setLongLived(true)
                    .setRank(i)
                    .build());
        }
        context.getSystemService(ShortcutManager.class).setDynamicShortcuts(all);
    }

    /** La inicial de alguien sobre su color. {@code full} llena el cuadrado: lo recorta el sistema. */
    static Bitmap face(String name, String color, boolean full) {
        Bitmap made = Bitmap.createBitmap(SIDE, SIDE, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(made);
        Paint paint = new Paint(Paint.ANTI_ALIAS_FLAG);
        paint.setColor(Color.parseColor(color));
        float middle = SIDE / 2f;
        if (full) {
            canvas.drawPaint(paint);
        } else {
            canvas.drawCircle(middle, middle, middle, paint);
        }
        paint.setColor(Color.WHITE);
        paint.setTextAlign(Paint.Align.CENTER);
        paint.setTypeface(Typeface.DEFAULT_BOLD);
        paint.setTextSize(SIDE * (full ? .34f : .5f));
        String initial = name.isEmpty() ? "?" : name.substring(0, name.offsetByCodePoints(0, 1)).toUpperCase(Locale.getDefault());
        canvas.drawText(initial, middle, middle - (paint.ascent() + paint.descent()) / 2, paint);
        return made;
    }
}
