package com.krostgames.altoque;

import android.net.Uri;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;

import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayInputStream;
import java.io.FileNotFoundException;
import java.io.IOException;
import java.io.InputStream;
import java.nio.ByteBuffer;
import java.nio.charset.StandardCharsets;
import java.util.HashMap;
import java.util.Iterator;
import java.util.Map;

/** Las páginas y lo que muestran salen del propio programa, sin abrir ningún puerto. */
final class Pages {
    static final String HOST = "altoque.localhost";

    private Pages() {}

    static boolean isOurs(Uri url) {
        return "https".equals(url.getScheme()) && HOST.equals(url.getHost());
    }

    static WebResourceResponse answer(WebResourceRequest request) {
        Uri url = request.getUrl();
        if (!isOurs(url)) {
            return missing();
        }
        String path = url.getEncodedQuery() == null ? url.getEncodedPath() : url.getEncodedPath() + "?" + url.getEncodedQuery();
        String accept = request.getRequestHeaders().get("Accept");
        if (accept != null && accept.startsWith("image/")) {
            String type = path.endsWith(".svg") ? "image/svg+xml" : "image/jpeg";
            return new WebResourceResponse(type, null, 200, "OK", new HashMap<>(), new Picture(path));
        }
        Reply reply = Reply.to(path, request.getRequestHeaders().get("Range"));
        if (reply == null) {
            return missing();
        }
        String[] type = reply.header("content-type").split("; *charset=");
        String charset = type.length > 1 ? type[1] : null;
        if (reply.status != 206) {
            return new WebResourceResponse(type[0], charset, reply.status, "OK", reply.headers, reply.body());
        }
        Large large = new Large(path, reply);
        reply.headers.put("content-range", "bytes " + reply.first + "-" + (reply.total - 1) + "/" + reply.total);
        reply.headers.remove("content-length");
        return new WebResourceResponse(type[0], charset, 206, "Partial Content", reply.headers, large);
    }

    private static WebResourceResponse missing() {
        return new WebResourceResponse("text/plain", null, 404, "Not Found", new HashMap<>(), new ByteArrayInputStream(new byte[0]));
    }

    /** Lo que respondió el programa. */
    private static final class Reply {
        final Map<String, String> headers = new HashMap<>();
        final int status;
        /** Qué parte es y de cuánto, si se pidió por partes. */
        final long first;
        final long total;
        private final byte[] all;
        private final int start;

        private Reply(byte[] all) throws JSONException {
            this.all = all;
            int size = ByteBuffer.wrap(all).getInt();
            JSONObject about = new JSONObject(new String(all, 4, size, StandardCharsets.UTF_8));
            start = 4 + size;
            status = about.getInt("status");
            JSONObject given = about.getJSONObject("headers");
            for (Iterator<String> names = given.keys(); names.hasNext(); ) {
                String name = names.next();
                headers.put(name, given.getString(name));
            }
            String[] range = header("content-range").split("[ /-]");
            first = range.length > 3 ? Long.parseLong(range[1]) : 0;
            total = range.length > 3 ? Long.parseLong(range[3]) : length();
        }

        static Reply to(String path, String range) {
            byte[] all = Core.page(path, range);
            try {
                return all == null ? null : new Reply(all);
            } catch (JSONException | NumberFormatException impossible) {
                throw new IllegalStateException(impossible);
            }
        }

        String header(String name) {
            return headers.getOrDefault(name, "");
        }

        int length() {
            return all.length - start;
        }

        InputStream body() {
            return new ByteArrayInputStream(all, start, length());
        }
    }

    /**
     * Una imagen que no se busca hasta que se empieza a leer. El visor pide las respuestas de una en una: si cada foto de un
     * almacén se esperara ahí, saldrían en fila.
     */
    private static final class Picture extends InputStream {
        private final String path;
        private InputStream body;

        Picture(String path) {
            this.path = path;
        }

        @Override
        public int read(byte[] into, int offset, int length) throws IOException {
            if (body == null) {
                Reply reply = Reply.to(path, null);
                if (reply == null) {
                    throw new FileNotFoundException(path);
                }
                body = reply.body();
            }
            return body.read(into, offset, length);
        }

        @Override
        public int read() throws IOException {
            byte[] one = new byte[1];
            return read(one, 0, 1) < 0 ? -1 : one[0] & 0xff;
        }
    }

    /**
     * Un video o un audio, leído por partes. Cuando se le pide desde la mitad, el visor quiere el archivo entero y se salta él
     * mismo lo que no necesita; saltar aquí no cuesta nada.
     */
    private static final class Large extends InputStream {
        private final String path;
        private final long total;
        private Reply part;
        private long at;

        Large(String path, Reply first) {
            this.path = path;
            part = first;
            total = first.total;
        }

        @Override
        public long skip(long count) {
            long skipped = Math.max(0, Math.min(count, total - at));
            at += skipped;
            return skipped;
        }

        /** De más de 2 GB no cabe en la cuenta: con 0, el visor lo toma de las cabeceras. */
        @Override
        public int available() {
            return total > Integer.MAX_VALUE ? 0 : (int) (total - at);
        }

        @Override
        public int read(byte[] into, int offset, int length) throws IOException {
            if (at >= total) {
                return -1;
            }
            if (at < part.first || at >= part.first + part.length()) {
                part = Reply.to(path, "bytes=" + at + "-");
                if (part == null || part.status != 206 || part.first != at || part.length() == 0) {
                    throw new IOException("Ya no se puede leer " + path);
                }
            }
            int from = (int) (at - part.first);
            int count = Math.min(length, part.length() - from);
            System.arraycopy(part.all, part.start + from, into, offset, count);
            at += count;
            return count;
        }

        @Override
        public int read() throws IOException {
            byte[] one = new byte[1];
            return read(one, 0, 1) < 0 ? -1 : one[0] & 0xff;
        }
    }
}
