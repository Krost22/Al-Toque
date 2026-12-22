package com.krostgames.altoque;

import android.app.DownloadManager;
import android.content.ActivityNotFoundException;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.database.Cursor;
import android.media.MediaScannerConnection;
import android.net.Uri;
import android.os.Environment;
import android.os.FileUtils;
import android.os.ParcelFileDescriptor;
import android.provider.DocumentsContract;
import android.provider.MediaStore;
import android.provider.OpenableColumns;
import android.util.Log;
import android.webkit.MimeTypeMap;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONException;

import java.io.File;
import java.io.FileNotFoundException;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.text.SimpleDateFormat;
import java.util.Date;
import java.util.List;
import java.util.Locale;

/** Los archivos de las demás apps, y mostrarles los que llegan. */
final class Files {
    /** Un video que la otra app todavía tiene que bajar de internet se demora: pasado esto, se dice. */
    private static final long SLOW = 1200;

    private Files() {}

    /** Abre lo que presta otra app: el nombre de cada archivo y su descriptor, que desde aquí es del programa. */
    static JSONArray take(Context context, List<Uri> uris) {
        ContentResolver from = context.getContentResolver();
        JSONArray items = new JSONArray();
        boolean missed = false;
        Runnable slow = () -> say(context, R.string.getting_ready);
        Core.MAIN.postDelayed(slow, SLOW);
        for (Uri uri : uris) {
            // Con «file://», otra app podría señalar los archivos privados de esta y hacer que se envíen.
            if (!ContentResolver.SCHEME_CONTENT.equals(uri.getScheme())) {
                continue;
            }
            try {
                items.put(Core.json("name", name(from, uri), "fd", descriptor(from, uri, context.getCacheDir())));
            } catch (IOException | RuntimeException problem) {
                Log.w(Core.TAG, "No se pudo abrir lo elegido", problem);
                missed = true;
            }
        }
        Core.MAIN.removeCallbacks(slow);
        if (missed) {
            Core.MAIN.post(() -> say(context, R.string.not_read));
        }
        return items;
    }

    private static void say(Context context, int text) {
        Toast.makeText(context, text, Toast.LENGTH_LONG).show();
    }

    private static int descriptor(ContentResolver from, Uri uri, File cache) throws IOException {
        try {
            ParcelFileDescriptor file = from.openFileDescriptor(uri, "r");
            if (file != null) {
                return file.detachFd();
            }
        } catch (FileNotFoundException notWhole) {
            // Algunas apps no tienen un archivo que prestar: lo van escribiendo.
        }
        File copy = File.createTempFile("copia", null, cache);
        try (InputStream in = from.openInputStream(uri); OutputStream out = new FileOutputStream(copy)) {
            if (in == null) {
                throw new FileNotFoundException(uri.toString());
            }
            FileUtils.copy(in, out);
            return ParcelFileDescriptor.open(copy, ParcelFileDescriptor.MODE_READ_ONLY).detachFd();
        } finally {
            // Ya abierto se puede seguir leyendo, y el espacio se libera solo al cerrarlo.
            copy.delete();
        }
    }

    private static String name(ContentResolver from, Uri uri) {
        String name = column(from, uri, OpenableColumns.DISPLAY_NAME);
        if (name == null) {
            name = uri.getLastPathSegment();
        }
        // La galería de Android 13 esconde el nombre de las fotos y da un número: mejor la fecha, como hacen las cámaras.
        if (name != null && name.matches("\\d+\\.\\w+") && MediaStore.AUTHORITY.equals(uri.getAuthority())) {
            String taken = column(from, uri, MediaStore.MediaColumns.DATE_TAKEN);
            if (taken != null) {
                String when = new SimpleDateFormat("yyyyMMdd_HHmmss", Locale.ROOT).format(new Date(Long.parseLong(taken)));
                String type = from.getType(uri);
                return (type != null && type.startsWith("video/") ? "VID_" : "IMG_") + when + name.substring(name.lastIndexOf('.'));
            }
        }
        return name == null ? "archivo" : name;
    }

    private static String column(ContentResolver from, Uri uri, String column) {
        try (Cursor found = from.query(uri, new String[] {column}, null, null, null)) {
            return found != null && found.moveToFirst() ? found.getString(0) : null;
        } catch (RuntimeException notThere) {
            return null;
        }
    }

    /** Para que lo recibido salga en la galería y en las demás apps. */
    static void publish(Context context, JSONArray paths) throws JSONException {
        String[] files = new String[paths.length()];
        for (int i = 0; i < files.length; i++) {
            files[i] = paths.getString(i);
        }
        MediaScannerConnection.scanFile(context, files, null, null);
    }

    static void open(Context context, String path, String mime) {
        String ending = path.substring(path.lastIndexOf('.') + 1).toLowerCase(Locale.ROOT);
        String known = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ending);
        String type = known == null ? mime : known;
        MediaScannerConnection.scanFile(context, new String[] {path}, new String[] {type}, (scanned, uri) -> Core.MAIN.post(() -> {
            if (uri == null) {
                reveal(context, new File(path).getParent());
            } else if (!start(context, new Intent(Intent.ACTION_VIEW).setDataAndType(uri, type).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION))) {
                say(context, R.string.nothing_opens);
            }
        }));
    }

    /** La carpeta en el gestor de archivos; si no la sabe abrir, las descargas. */
    static void reveal(Context context, String folder) {
        String inside = new File(folder).getPath().substring(Environment.getExternalStorageDirectory().getPath().length() + 1);
        Uri uri = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:" + inside);
        if (!start(context, new Intent(Intent.ACTION_VIEW).setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR))) {
            start(context, new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS));
        }
    }

    static void browse(Context context, String url) {
        if (url.startsWith("http://") || url.startsWith("https://")) {
            start(context, new Intent(Intent.ACTION_VIEW, Uri.parse(url)));
        }
    }

    private static boolean start(Context context, Intent intent) {
        try {
            context.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            return true;
        } catch (ActivityNotFoundException | SecurityException nobody) {
            return false;
        }
    }
}
