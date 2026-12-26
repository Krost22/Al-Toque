package com.krostgames.altoque;

import android.Manifest;
import android.animation.Animator;
import android.animation.AnimatorListenerAdapter;
import android.animation.ObjectAnimator;
import android.app.Activity;
import android.content.ClipData;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.drawable.Drawable;
import android.net.Uri;
import android.os.Build;
import android.os.Bundle;
import android.provider.MediaStore;
import android.provider.Settings;
import android.util.Log;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.WindowManager;
import android.webkit.JavascriptInterface;
import android.webkit.RenderProcessGoneDetail;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.FrameLayout;
import android.window.OnBackInvokedDispatcher;

import org.json.JSONObject;

import java.io.File;
import java.util.ArrayList;
import java.util.List;

/** La única pantalla. Muestra las mismas páginas que la app de escritorio. */
public final class MainActivity extends Activity {
    /** La página que se abre: «/chat/…». */
    static final String ROUTE = "altoque_route";

    /** El otro nombre de esta pantalla: como solo la propia app puede usarlo, lo que llega por él es de fiar. */
    private static final String INSIDE = "com.krostgames.altoque.Inside";
    private static final String HOME = "https://" + Pages.HOST + "/app/panel.html";
    private static final int PICK = 1;
    private static final int PICK_PORTRAIT = 2;
    /** Lo más que se espera a la página antes de quitar el logo, en milisegundos. */
    private static final int PATIENCE = 6000;
    /** Con la app detrás, la página se conserva este rato. Son decenas de megas que «Mantener conectado» no necesita. */
    private static final int KEEP = 60000;

    /** La que existe ahora, si hay alguna. Solo se toca desde el hilo principal. */
    static MainActivity current;

    /** Si la app ya mostró su pantalla alguna vez: al girar el teléfono no vuelve a salir el logo. */
    private static boolean begun;
    private static boolean open;
    private static boolean focused;
    private static boolean awake;
    private static boolean asked;

    private FrameLayout root;
    private WebView web;
    /** Lo que tapan las barras del sistema, arriba y abajo, en las medidas de la página: «[24.0,16.0]». */
    private volatile String edges = "[0,0]";
    /** Si la página ya escucha. */
    private volatile boolean there;
    private boolean lifting;
    private final Runnable release = this::release;
    /** Con qué página se empieza. */
    private String route = "";

    static boolean isOpen() {
        return open;
    }

    /** Para abrir la app desde un aviso o un acceso directo. */
    static Intent inside(Context context) {
        return new Intent().setClassName(context, INSIDE).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
    }

    @Override
    @SuppressWarnings("deprecation")
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        current = this;
        root = new FrameLayout(this);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            Insets bars = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            int keyboard = insets.getInsets(WindowInsets.Type.ime()).bottom;
            // El teclado encoge la página. Las barras no: se dibuja por detrás de ellas.
            view.setPadding(bars.left, 0, bars.right, keyboard);
            float density = getResources().getDisplayMetrics().density;
            edges = "[" + bars.top / density + "," + (keyboard > 0 ? 0 : bars.bottom / density) + "]";
            run("window.altoqueEdges?.(..." + edges + ")");
            return WindowInsets.CONSUMED;
        });
        setContentView(root);
        getWindow().setDecorFitsSystemWindows(false);
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        }
        WebView.setWebContentsDebuggingEnabled((getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0);
        if (saved != null) {
            route = saved.getString(ROUTE, "");
        } else if ((getIntent().getFlags() & Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) == 0) {
            handle(getIntent());
        }
        load();
        if (saved == null || !begun) {
            cover();
        }
        begun = true;
        keepScreenOn(awake);
    }

    /** Android abre la app con su logo en el centro: se queda ahí hasta que la página tenga algo que mostrar. */
    private void cover() {
        lifting = false;
        root.setForeground(getDrawable(R.drawable.start).mutate());
        root.postDelayed(this::lift, PATIENCE);
    }

    /** Quita el logo y deja ver la página. */
    private void lift() {
        Drawable logo = root.getForeground();
        if (logo == null || lifting) {
            return;
        }
        lifting = true;
        ObjectAnimator fade = ObjectAnimator.ofInt(logo, "alpha", 255, 0).setDuration(160);
        fade.addListener(new AnimatorListenerAdapter() {
            @Override
            public void onAnimationEnd(Animator animation) {
                root.setForeground(null);
            }
        });
        fade.start();
    }

    private void load() {
        web = new WebView(this);
        web.setBackgroundColor(Color.TRANSPARENT);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        settings.setMediaPlaybackRequiresUserGesture(false);
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        web.addJavascriptInterface(new Bridge(), "altoque");
        web.setWebViewClient(new Client());
        root.addView(web);
        web.loadUrl(address(route));
        web.requestFocus();
    }

    private void unload() {
        there = false;
        Core.say("page", "there", false);
        root.removeView(web);
        web.destroy();
        web = null;
    }

    /**
     * Suelta la página, si no hay nada a medias en ella; al volver se carga donde estaba. Sin el servicio en marcha no hace falta:
     * Android ya duerme la app entera.
     */
    private void release() {
        if (web == null || !there || !TransferService.isWanted()) {
            return;
        }
        web.evaluateJavascript("altoqueSettled()", settled -> {
            if (web != null && !open && "true".equals(settled)) {
                route = here();
                unload();
            }
        });
    }

    private static String address(String route) {
        return HOME + "#" + Uri.encode(route, "/");
    }

    /** Dónde está la persona, para volver ahí si Android vuelve a crear la pantalla. */
    private String here() {
        String at = web == null || web.getUrl() == null ? null : Uri.parse(web.getUrl()).getFragment();
        return at == null ? route : at;
    }

    // ── La vida de la pantalla ──────────────────────────────────────────────────

    @Override
    protected void onSaveInstanceState(Bundle saved) {
        super.onSaveInstanceState(saved);
        saved.putString(ROUTE, here());
    }

    @Override
    protected void onStart() {
        super.onStart();
        open = true;
        Notices.clear(this);
        root.removeCallbacks(release);
        if (web == null) {
            cover();
            load();
        }
        web.onResume();
        seen();
    }

    @Override
    protected void onResume() {
        super.onResume();
        focused = true;
        seen();
    }

    @Override
    protected void onPause() {
        focused = false;
        seen();
        super.onPause();
    }

    @Override
    protected void onStop() {
        // Si solo cambia el idioma o el tamaño de la letra, la pantalla vuelve enseguida.
        open = isChangingConfigurations();
        if (web != null) {
            web.onPause();
            root.postDelayed(release, KEEP);
        }
        seen();
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        if (current == this) {
            current = null;
        }
        if (web != null) {
            unload();
        }
        super.onDestroy();
    }

    private static void seen() {
        Core.listen();
        Core.say("seen", "open", open, "focused", focused);
    }

    /** Si la pantalla se apaga, Android puede cortar la Wi-Fi a mitad de un envío. */
    static void keepScreenOn(boolean on) {
        awake = on;
        if (current == null) {
            return;
        }
        if (on) {
            current.getWindow().addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        } else {
            current.getWindow().clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON);
        }
    }

    /** Sin este permiso no se ve ningún aviso. Se pide cuando ya se entiende para qué es, y una sola vez por arranque. */
    static void askToNotify() {
        String permission = Manifest.permission.POST_NOTIFICATIONS;
        if (Build.VERSION.SDK_INT < 33 || asked || current == null || !focused) {
            return;
        }
        asked = true;
        if (current.checkSelfPermission(permission) != PackageManager.PERMISSION_GRANTED) {
            current.requestPermissions(new String[] {permission}, 0);
        }
    }

    // ── Volver ──────────────────────────────────────────────────────────────────

    private void back() {
        if (there) {
            run("altoqueBack()");
        } else {
            moveTaskToBack(true);
        }
    }

    /** Solo en Android 11 y 12. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        back();
    }

    // ── Lo que llega de fuera ───────────────────────────────────────────────────

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        handle(intent);
    }

    private void handle(Intent intent) {
        String action = intent.getAction();
        ComponentName by = intent.getComponent();
        if (intent.getBooleanExtra("altoque_selftest", false) && isUnderTest()) {
            Core.check(new File(getCacheDir(), "selftest").getPath(), new File(getFilesDir(), "selftest.txt").getPath());
        } else if (Intent.ACTION_SEND.equals(action) || Intent.ACTION_SEND_MULTIPLE.equals(action)) {
            share(intent);
        } else if (by != null && INSIDE.equals(by.getClassName())) {
            Notices.act(this, intent);
            if (intent.hasExtra(ROUTE)) {
                go(intent.getStringExtra(ROUTE));
            }
        }
        // Que volver a la app no lo haga otra vez.
        setIntent(new Intent());
    }

    /** La autoprueba se pide por USB. Las demás apps también podrían pedirla: en un teléfono sin la depuración activada, no. */
    private boolean isUnderTest() {
        return Settings.Global.getInt(getContentResolver(), Settings.Global.ADB_ENABLED, 0) == 1;
    }

    @SuppressWarnings("deprecation")
    private void share(Intent intent) {
        List<Uri> uris = new ArrayList<>();
        if (Intent.ACTION_SEND.equals(intent.getAction())) {
            Uri one = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (one != null) {
                uris.add(one);
            }
        } else {
            List<Uri> many = intent.getParcelableArrayListExtra(Intent.EXTRA_STREAM);
            if (many != null) {
                uris.addAll(many);
            }
        }
        CharSequence written = intent.getCharSequenceExtra(Intent.EXTRA_TEXT);
        String text = written == null ? null : written.toString();
        // Con un texto, lo adjunto es solo el dibujo que lo acompaña en el menú.
        if (uris.isEmpty() && text == null) {
            uris = uris(intent.getClipData());
        }
        String peer = intent.getStringExtra(Intent.EXTRA_SHORTCUT_ID);
        List<Uri> shared = uris;
        Core.ASIDE.execute(() -> Core.say("shared", "items", Files.take(this, shared), "text", text, "peer", peer));
    }

    private static List<Uri> uris(ClipData clip) {
        List<Uri> found = new ArrayList<>();
        for (int i = 0; clip != null && i < clip.getItemCount(); i++) {
            if (clip.getItemAt(i).getUri() != null) {
                found.add(clip.getItemAt(i).getUri());
            }
        }
        return found;
    }

    void go(String to) {
        if (there) {
            run("altoqueEvent('go'," + JSONObject.quote(to) + ")");
        } else if (web != null) {
            web.loadUrl(address(to));
        } else {
            route = to;
        }
    }

    // ── Elegir archivos ─────────────────────────────────────────────────────────

    @SuppressWarnings("deprecation")
    void pick(JSONObject what) {
        boolean photos = what.optBoolean("photos");
        boolean portrait = what.optBoolean("portrait");
        Intent ask;
        if (photos && Build.VERSION.SDK_INT >= 33) {
            ask = new Intent(MediaStore.ACTION_PICK_IMAGES);
            if (portrait) {
                ask.setType("image/*");
            } else {
                ask.putExtra(MediaStore.EXTRA_PICK_IMAGES_MAX, MediaStore.getPickImagesMaxLimit());
            }
        } else {
            ask = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(portrait ? "image/*" : "*/*")
                    .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, !portrait);
            if (photos && !portrait) {
                ask.putExtra(Intent.EXTRA_MIME_TYPES, new String[] {"image/*", "video/*"});
            }
        }
        startActivityForResult(ask, portrait ? PICK_PORTRAIT : PICK);
    }

    @Override
    @SuppressWarnings("deprecation")
    protected void onActivityResult(int request, int result, Intent data) {
        if (request != PICK && request != PICK_PORTRAIT) {
            super.onActivityResult(request, result, data);
            return;
        }
        List<Uri> picked = new ArrayList<>();
        if (result == RESULT_OK && data != null) {
            picked = uris(data.getClipData());
            if (picked.isEmpty() && data.getData() != null) {
                picked.add(data.getData());
            }
        }
        List<Uri> chosen = picked;
        Core.ASIDE.execute(() -> Core.say("picked", "items", Files.take(this, chosen), "portrait", request == PICK_PORTRAIT));
    }

    // ── La página ───────────────────────────────────────────────────────────────

    void run(String script) {
        if (web != null) {
            web.evaluateJavascript(script, null);
        }
    }

    /** La página ya tiene su contenido, pero el visor tarda un momento más en poder pintarlo. */
    private void whenDrawn() {
        if (web != null) {
            web.postVisualStateCallback(0, new WebView.VisualStateCallback() {
                @Override
                public void onComplete(long id) {
                    lift();
                }
            });
        }
    }

    private void paint(boolean dark) {
        int bars = WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS | WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS;
        getWindow().getInsetsController().setSystemBarsAppearance(dark ? 0 : bars, bars);
        root.setBackgroundColor(getColor(dark ? R.color.dark : R.color.light));
    }

    /** Lo que la página conoce como {@code window.altoque}. Llega por otro hilo. */
    private final class Bridge {
        @JavascriptInterface
        public void invoke(int id, String name, String args) {
            if (!there) {
                there = true;
                Core.say("page", "there", true);
            }
            if (name.equals("ready")) {
                runOnUiThread(MainActivity.this::whenDrawn);
            }
            Core.invoke(id, name, args);
        }

        @JavascriptInterface
        public void theme(boolean dark) {
            runOnUiThread(() -> paint(dark));
        }

        @JavascriptInterface
        public String edges() {
            return edges;
        }
    }

    private final class Client extends WebViewClient {
        @Override
        public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest request) {
            return Pages.answer(request);
        }

        @Override
        public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
            if (Pages.isOurs(request.getUrl())) {
                return false;
            }
            Files.browse(MainActivity.this, request.getUrl().toString());
            return true;
        }

        /** A Android le faltó memoria, o la página falló: se vuelve a cargar donde estaba. */
        @Override
        public boolean onRenderProcessGone(WebView view, RenderProcessGoneDetail detail) {
            Log.w(Core.TAG, "Se cerró la página" + (detail.didCrash() ? " por un fallo." : " por falta de memoria."));
            route = here();
            unload();
            if (open) {
                load();
            }
            return true;
        }
    }
}
