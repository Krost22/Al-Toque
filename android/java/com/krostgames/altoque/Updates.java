package com.krostgames.altoque;

import android.app.PendingIntent;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageInstaller;
import android.os.Build;
import android.util.Log;
import android.widget.Toast;

import java.io.File;
import java.io.IOException;
import java.io.OutputStream;
import java.nio.file.Files;

/** Instala una versión nueva encima de esta. Android solo acepta la que lleva la misma firma, y suele preguntar antes. */
final class Updates {
    static final String INSTALLED = "com.krostgames.altoque.INSTALLED";

    private Updates() {}

    static void install(Context context, File apk) {
        PackageInstaller installer = context.getPackageManager().getPackageInstaller();
        PackageInstaller.SessionParams how = new PackageInstaller.SessionParams(PackageInstaller.SessionParams.MODE_FULL_INSTALL);
        how.setAppPackageName(context.getPackageName());
        if (Build.VERSION.SDK_INT >= 31) {
            how.setRequireUserAction(PackageInstaller.SessionParams.USER_ACTION_NOT_REQUIRED);
        }
        try (PackageInstaller.Session session = installer.openSession(installer.createSession(how))) {
            try (OutputStream out = session.openWrite("altoque", 0, apk.length())) {
                Files.copy(apk.toPath(), out);
                session.fsync(out);
            }
            Intent answer = new Intent(INSTALLED).setClass(context, Answers.class);
            int kind = PendingIntent.FLAG_MUTABLE | PendingIntent.FLAG_UPDATE_CURRENT;
            session.commit(PendingIntent.getBroadcast(context, 0, answer, kind).getIntentSender());
        } catch (IOException | RuntimeException problem) {
            failed(context, String.valueOf(problem));
        }
    }

    @SuppressWarnings("deprecation")
    static void answered(Context context, Intent intent) {
        int status = intent.getIntExtra(PackageInstaller.EXTRA_STATUS, PackageInstaller.STATUS_FAILURE);
        if (status == PackageInstaller.STATUS_PENDING_USER_ACTION) {
            Intent ask = intent.getParcelableExtra(Intent.EXTRA_INTENT);
            context.startActivity(ask.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        } else if (status != PackageInstaller.STATUS_SUCCESS && status != PackageInstaller.STATUS_FAILURE_ABORTED) {
            failed(context, intent.getStringExtra(PackageInstaller.EXTRA_STATUS_MESSAGE));
        }
    }

    private static void failed(Context context, String why) {
        Log.w(Core.TAG, "No se instaló la versión nueva: " + why);
        Core.MAIN.post(() -> Toast.makeText(context, R.string.not_installed, Toast.LENGTH_LONG).show());
    }
}
