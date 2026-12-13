package com.riseon.cockdex;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ActivityNotFoundException;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.net.http.SslError;
import android.provider.Settings;
import android.os.Build;
import android.os.Bundle;
import android.view.Gravity;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowManager;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
import android.webkit.PermissionRequest;
import android.webkit.SslErrorHandler;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceError;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.webkit.ValueCallback;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.widget.ScrollView;
import android.widget.Toast;
import android.widget.ProgressBar;
import com.google.firebase.FirebaseApp;
import com.google.firebase.messaging.FirebaseMessaging;
import java.net.URI;

public final class MainActivity extends Activity {
    private static final int BACKGROUND = Color.rgb(17, 17, 17);
    private static final int TEXT = Color.rgb(236, 236, 236);
    private static final int REQUEST_NOTIFICATIONS = 41;
    private static final int REQUEST_IMAGES = 42;
    private static final int REQUEST_CAPTURE_BASE = 0x5000;
    private int nextCaptureRequest=REQUEST_CAPTURE_BASE,pendingCaptureRequest=-1;
    private Uri pendingCaptureUri;
    private String pendingCapturePage;
    private ValueCallback<Uri[]> pendingCaptureCallback;
    private WebView pendingCaptureWeb;
    private long pendingCaptureNavigation;
    private boolean skipGalleryRefreshOnce;
    private ValueCallback<Uri[]> imageCallback;
    private NativeImagePaste nativeImagePaste;
    private InlineImageGallery imageGallery;
    private int lastKeyboardHeight;
    private URI imagePickerOrigin;
    private String imagePickerPageUrl;
    private boolean imagePickerImagesOnly;
    private SharedPreferences preferences;
    private FrameLayout root;
    private WebView web;
    private URI origin;
    private View setup;
    private LinearLayout errorBanner;
    private LinearLayout loadingOverlay;
    private TextView loadingMessage;
    private long navigationGeneration;
    private Connections connections;
    private LanDiscovery discovery;
    private EditText setupInput;
    private LinearLayout setupResults;
    private TextView discoveryStatus;
    private boolean resumed, discoveryAttempted, registeringPush;
    private String preparedNavigationAddress;
    private String lastNavigationAddress;
    private long addressGeneration;
    private String pendingAddress;
    private boolean backNavigationPending;

    @Override public void onCreate(Bundle state) {
        super.onCreate(state);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        getWindow().setStatusBarColor(BACKGROUND);
        getWindow().setNavigationBarColor(BACKGROUND);
        if (Build.VERSION.SDK_INT >= 30) getWindow().setDecorFitsSystemWindows(false);
        preferences = getSharedPreferences("cockpit", MODE_PRIVATE);
        RequestAlerts.removeLegacyMonitoring(this, preferences);
        discovery = new LanDiscovery(this);
        connections = new Connections(this,preferences,new Connections.Listener() {
            public void switchTo(String address) {
                // Recovery only emits a route after proving the paired PC. A
                // newly discovered address is not another manual pairing step.
                if (setup != null) { pendingAddress=null; closeSetup(); }
                loadAddress(address);
            }
            public void discover() {
                if (!resumed) return;
                if (setup != null) { startSetupDiscovery(false); return; }
                discovery.start(new LanDiscovery.Listener() {
                    public void found(String name,String address,String id) { connections.discovered(address,id); }
                    public void finished() { }
                });
            }
            public void paired() { startNotifications(); }
        });
        root = new FrameLayout(this);
        root.setBackgroundColor(BACKGROUND);
        root.setOnApplyWindowInsetsListener((view, insets) -> {
            if (Build.VERSION.SDK_INT >= 30) {
                android.graphics.Insets bars = insets.getInsets(WindowInsets.Type.systemBars());
                android.graphics.Insets keyboard = insets.getInsets(WindowInsets.Type.ime());
                if(keyboard.bottom>bars.bottom+dp(60))lastKeyboardHeight=keyboard.bottom-bars.bottom;
                view.setPadding(bars.left, bars.top, bars.right, Math.max(bars.bottom, keyboard.bottom));
            } else {
                view.setPadding(insets.getSystemWindowInsetLeft(), insets.getSystemWindowInsetTop(),
                        insets.getSystemWindowInsetRight(), insets.getSystemWindowInsetBottom());
            }
            return insets;
        });
        setContentView(root);
        if(Build.VERSION.SDK_INT<30)root.getViewTreeObserver().addOnGlobalLayoutListener(()->{
            android.graphics.Rect visible=new android.graphics.Rect();root.getWindowVisibleDisplayFrame(visible);
            int hidden=root.getRootView().getHeight()-visible.bottom;
            if(hidden>dp(100))lastKeyboardHeight=hidden;
        });
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(
                    android.window.OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::handleBack);
        }
        String incoming = deepLink(getIntent());
        String requestHash = requestHash(getIntent());
        String saved = preferences.getString("server_url", "");
        if (!saved.isEmpty()) {
            try { connections.selected(saved, false); } catch (IllegalArgumentException ignored) { }
        }
        if (incoming != null || "com.riseon.cockdex.SETUP".equals(getIntent().getAction())) showSetup(incoming == null ? saved : incoming);
        else if (saved.isEmpty()) showSetup("");
        else {
            try {
                ensureWeb();
                origin = ServerAddress.parse(saved);
                connections.selected(saved,false);
                if (!requestHash.isEmpty() || state == null || web.restoreState(state) == null) prepareAddress(saved + requestHash);
            } catch (IllegalArgumentException error) { showSetup(saved); }
        }
    }

    @Override protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        String incoming = deepLink(intent);
        String requestHash = requestHash(intent);
        if (incoming != null) showSetup(incoming);
        else if ("com.riseon.cockdex.SETUP".equals(intent.getAction())) showSetup(preferences.getString("server_url", ""));
        else if (!requestHash.isEmpty()) {
            closeSetup();
            String address = preferences.getString("server_url", "");
            origin = ServerAddress.parse(address);
            ensureWeb();
            showLoading();
            prepareAddress(address + requestHash);
        }
    }

    private String requestHash(Intent intent) {
        Uri data = intent.getData();
        if (!RequestAlerts.OPEN_REQUEST.equals(intent.getAction()) || data == null
                || !"cockdex".equals(data.getScheme()) || !"request".equals(data.getHost())) return "";
        java.util.List<String> parts = data.getPathSegments();
        if (parts.size() != 3 || !parts.get(0).equals(preferences.getString("paired_server_id", ""))
                || !RequestAlerts.validRequest(parts.get(1), parts.get(2))
                || preferences.getString("server_url", "").isEmpty()) return "";
        return "#control=" + parts.get(1) + (parts.get(2).startsWith("task-complete-") ? "" : "&request=" + parts.get(2));
    }

    private String deepLink(Intent intent) {
        Uri data = intent.getData();
        return data != null && "cockdex".equals(data.getScheme()) && "connect".equals(data.getHost())
                ? data.getQueryParameter("url") : null;
    }

    private void loadAddress(String address) {
        String pendingNavigation = preparedNavigationAddress;
        preparedNavigationAddress = null;
        ++addressGeneration;
        String hash="";
        try { String fragment=Uri.parse(pendingNavigation!=null?pendingNavigation:(web==null?"":web.getUrl())).getEncodedFragment();if(fragment!=null)hash="#"+fragment; } catch(Exception ignored) { }
        origin=ServerAddress.parse(address);ensureWeb();showLoading();web.loadUrl(address+hash);
    }

    // A retry carries only an encoded fragment from the selected origin. Never
    // copy a pairing query or another PC's route into the saved server address.
    static String retryNavigationTarget(String savedAddress, String... candidates) {
        URI selected = ServerAddress.parse(savedAddress);
        String base = ServerAddress.remembered(selected);
        for (String candidate : candidates) {
            try {
                URI page = ServerAddress.parse(candidate);
                if (ServerAddress.sameOrigin(selected, page)) {
                    String fragment = page.getRawFragment();
                    return base + (fragment == null ? "" : "#" + fragment);
                }
            } catch (IllegalArgumentException ignored) { }
        }
        return base;
    }

    private void rememberNavigation(WebView view, String address) {
        if (view != web || origin == null) return;
        try {
            if (ServerAddress.sameOrigin(origin, ServerAddress.parse(address)))
                lastNavigationAddress = retryNavigationTarget(origin.toASCIIString(), address);
        } catch (IllegalArgumentException ignored) { }
    }

    private void retryNavigation() {
        String saved = preferences.getString("server_url", "");
        try {
            // Snapshot before ensureWeb can replace a renderer that has died.
            String target = retryNavigationTarget(saved, preparedNavigationAddress,
                    web == null ? null : web.getUrl(), lastNavigationAddress);
            origin = ServerAddress.parse(saved);
            hideError(); ensureWeb(); showLoading();
            prepareAddress(target);
            connections.recover(false);
        } catch (IllegalArgumentException invalid) { showSetup(saved); }
    }

    private void prepareAddress(String address) {
        final URI expectedOrigin = ServerAddress.parse(address);
        final WebView ownedPage = web;
        final long generation = ++addressGeneration;
        preparedNavigationAddress = address;
        lastNavigationAddress = retryNavigationTarget(address, address);
        connections.prepareNavigation(address, () -> {
            if (!resumed || generation != addressGeneration || ownedPage == null || ownedPage != web
                    || origin == null || !ServerAddress.sameOrigin(origin, expectedOrigin)
                    || !address.equals(preparedNavigationAddress)) return;
            preparedNavigationAddress = null;
            ownedPage.loadUrl(address);
        });
    }

    private void closeSetup() {
        if(setup!=null)root.removeView(setup);
        setup=null;discovery.stop();
        if(pendingAddress!=null){String address=pendingAddress;pendingAddress=null;loadAddress(address);}
    }

    private void ensureWeb() {
        if (web != null) return;
        backNavigationPending = false;
        web = new ClipboardWebView(this,(images,release)->{
            if(nativeImagePaste!=null)nativeImagePaste.receive(images,release);else release.run();
        });
        WebView ownedPage=web;
        nativeImagePaste=new NativeImagePaste(ownedPage,()->attachmentPageReady(ownedPage));
        imageGallery=new InlineImageGallery(this,root,ownedPage,this::startImageCapture);
        web.setOnTouchListener((view,event)->{
            // The photo tray is a native sibling, so its own cell taps never
            // reach this listener. A page touch dismisses it like a keyboard.
            if(event.getActionMasked()==android.view.MotionEvent.ACTION_DOWN&&imageGallery!=null&&imageGallery.isOpen())cancelImagePicker();
            return false;
        });
        web.setBackgroundColor(BACKGROUND);
        web.setOverScrollMode(View.OVER_SCROLL_NEVER);
        WebSettings settings = web.getSettings();
        settings.setJavaScriptEnabled(true);
        settings.setDomStorageEnabled(true);
        // Carry only a sanitized, user-visible device label to the pairing form.
        // The server parses this UA token; no JS/native bridge or device identifier is exposed.
        settings.setUserAgentString(settings.getUserAgentString() + " CockdexAndroid/" + getString(R.string.cockpit_version)
                + " CockdexNotifications/1 CockdexAttachments/1 CockdexRichAttachments/1 CockdexInlinePhotos/1 CockdexDevice/" + deviceNameToken());
        settings.setAllowFileAccess(false);
        settings.setAllowContentAccess(false);
        settings.setMixedContentMode(WebSettings.MIXED_CONTENT_NEVER_ALLOW);
        settings.setSafeBrowsingEnabled(true);
        settings.setSupportMultipleWindows(false);
        settings.setJavaScriptCanOpenWindowsAutomatically(false);
        settings.setMediaPlaybackRequiresUserGesture(true);
        CookieManager.getInstance().setAcceptCookie(true);
        CookieManager.getInstance().setAcceptThirdPartyCookies(web, false);
        web.setWebChromeClient(new WebChromeClient() {
            @Override public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> callback,
                                                       FileChooserParams params) {
                cancelImagePicker();
                imageCallback = callback;
                try {
                    if (!attachmentPageReady(view)) {
                        cancelImagePicker();
                        Toast.makeText(MainActivity.this, "Kết nối máy tính đã thay đổi. Mở lại hội thoại rồi chọn tệp.", Toast.LENGTH_LONG).show();
                        return true;
                    }
                    imagePickerOrigin = origin;
                    imagePickerPageUrl=view.getUrl();
                    imagePickerImagesOnly = params.getAcceptTypes().length > 0
                            && java.util.Arrays.stream(params.getAcceptTypes()).allMatch(type -> type.startsWith("image/"));
                    if(imagePickerImagesOnly){
                        long pickerNavigation=navigationGeneration;
                        String pickerPage=imagePickerPageUrl;
                        imageGallery.show(lastKeyboardHeight,images->{
                            if(imageCallback!=callback)return;
                            cancelPendingCapture();
                            imageCallback=null;imagePickerOrigin=null;imagePickerPageUrl=null;
                            boolean samePage=attachmentPageReady(view)&&pickerNavigation==navigationGeneration&&java.util.Objects.equals(pickerPage,view.getUrl());
                            if(!samePage&&images!=null)Toast.makeText(MainActivity.this,"Hội thoại đã đổi. Chọn ảnh lại trong hội thoại hiện tại.",Toast.LENGTH_LONG).show();
                            callback.onReceiveValue(samePage?images:null);
                        });
                        return true;
                    }
                    Intent picker = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                            .addCategory(Intent.CATEGORY_OPENABLE).setType(imagePickerImagesOnly ? "image/*" : "*/*")
                            .putExtra(Intent.EXTRA_ALLOW_MULTIPLE, true);
                    if (imagePickerImagesOnly) picker.putExtra(Intent.EXTRA_MIME_TYPES,
                            new String[]{"image/png", "image/jpeg", "image/webp", "image/gif"});
                    startActivityForResult(picker, REQUEST_IMAGES);
                } catch (IllegalArgumentException | ActivityNotFoundException | SecurityException error) {
                    cancelImagePicker();
                    Toast.makeText(MainActivity.this, "Không mở được bộ chọn tệp. Kiểm tra ứng dụng Tệp của Android rồi thử lại.", Toast.LENGTH_LONG).show();
                }
                return true;
            }
            @Override public void onPermissionRequest(PermissionRequest request) { request.deny(); }
            @Override public void onProgressChanged(WebView view, int progress) {
                if (loadingMessage != null && progress < 100) loadingMessage.setText(
                        progress < 15 ? "Đang kết nối máy tính…" : "Đang tải Cockdex… " + progress + "%");
            }
        });
        web.setWebViewClient(new WebViewClient() {
            @Override public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest request) {
                if (!request.isForMainFrame()) return false;
                return route(request.getUrl().toString(), request.hasGesture());
            }
            @Override public void onPageStarted(WebView view, String url, android.graphics.Bitmap icon) {
                if (view != web) return;
                // A delayed start belongs to an already issued load. Only a
                // new explicit intent may supersede prepareAddress's callback.
                rememberNavigation(view, url);
                cancelImagePicker();
                if(nativeImagePaste!=null)nativeImagePaste.cancel();
                navigationGeneration++;
                hideError();
                showLoading();
            }
            @Override public void doUpdateVisitedHistory(WebView view,String url,boolean isReload){
                rememberNavigation(view, url);
                if(imageCallback!=null&&!java.util.Objects.equals(imagePickerPageUrl,url))cancelImagePicker();
            }
            @Override public void onPageCommitVisible(WebView view, String url) { dismissLoadingWhenVisible(view,navigationGeneration); }
            @Override public void onPageFinished(WebView view,String url) { dismissLoadingWhenVisible(view,navigationGeneration); connections.refresh(); }
            @Override public void onReceivedError(WebView view, WebResourceRequest request, WebResourceError error) {
                if (request.isForMainFrame()) {
                    try {
                        if (origin != null && !ServerAddress.sameOrigin(origin,ServerAddress.parse(request.getUrl().toString()))) return;
                    } catch (IllegalArgumentException ignored) { return; }
                    hideLoading();
                    showError("Không kết nối được máy chủ. Đang thử các địa chỉ PC đã ghép đôi.");
                    connections.recover(false);
                }
            }
            @Override public void onReceivedHttpError(WebView view, WebResourceRequest request, WebResourceResponse response) {
                if (!request.isForMainFrame() || response.getStatusCode() < 400) return;
                try {
                    if (origin != null && !ServerAddress.sameOrigin(origin,ServerAddress.parse(request.getUrl().toString()))) return;
                } catch (IllegalArgumentException ignored) { return; }
                hideLoading();
                showError("Máy chủ trả lỗi HTTP " + response.getStatusCode() + ". Đang thử các địa chỉ PC đã ghép.");
                connections.recover(false);
            }
            @Override public void onReceivedSslError(WebView view, SslErrorHandler handler, SslError error) {
                handler.cancel();
                hideLoading();
                showError("Chứng chỉ HTTPS không hợp lệ. Kết nối đã được chặn.");
            }
            @Override public boolean onRenderProcessGone(WebView view, android.webkit.RenderProcessGoneDetail detail) {
                rememberNavigation(view, view.getUrl());
                ++addressGeneration;
                cancelImagePicker();
                if(nativeImagePaste!=null){nativeImagePaste.destroy();nativeImagePaste=null;}
                if(imageGallery!=null){imageGallery.destroy();imageGallery=null;}
                root.removeView(view);
                view.destroy();
                web = null;
                showError("Giao diện đã dừng. Chạm Thử lại để mở lại.");
                return true;
            }
        });
        root.addView(web, 0, new FrameLayout.LayoutParams(-1, -1));
        showLoading();
    }

    private boolean route(String address, boolean gesture) {
        Uri uri = Uri.parse(address);
        if ("cockdex".equals(uri.getScheme()) && "external".equals(uri.getHost())) {
            if (!gesture || web == null || origin == null) return true;
            try {
                if (!ServerAddress.sameOrigin(origin,ServerAddress.parse(web.getUrl()))) return true;
                if (uri.getQueryParameters("url").size()!=1) return true;
                String target=ExternalUrl.validate(uri.getQueryParameter("url"));
                // Even a same-origin URL must not expose the external auth page
                // or its inputs to the Cockdex WebView/privileged renderer.
                startActivity(new Intent(Intent.ACTION_VIEW,Uri.parse(target)).addCategory(Intent.CATEGORY_BROWSABLE));
            } catch (IllegalArgumentException | ActivityNotFoundException error) {
                Toast.makeText(this,"Không mở được liên kết bằng trình duyệt ngoài.",Toast.LENGTH_SHORT).show();
            }
            return true;
        }
        if ("cockdex".equals(uri.getScheme()) && "settings".equals(uri.getHost())) {
            if (gesture && "/notifications".equals(uri.getPath())) showNotificationSettings();
            else if (gesture) showSetup(preferences.getString("server_url", ""));
            return true;
        }
        try {
            URI target = ServerAddress.parse(address);
            if (origin != null && ServerAddress.sameOrigin(origin, target)) return false;
            if (gesture) {
                try { startActivity(new Intent(Intent.ACTION_VIEW, uri).addCategory(Intent.CATEGORY_BROWSABLE)); }
                catch (ActivityNotFoundException ignored) { Toast.makeText(this, "Không có ứng dụng mở liên kết này.", Toast.LENGTH_SHORT).show(); }
            }
        } catch (IllegalArgumentException ignored) { }
        return true;
    }

    private void cancelImagePicker() {
        cancelPendingCapture();
        if(imageGallery!=null)imageGallery.close(false);
        ValueCallback<Uri[]> callback = imageCallback;
        imageCallback = null;
        imagePickerOrigin = null;
        imagePickerPageUrl = null;
        if (callback != null) callback.onReceiveValue(null);
    }
    private void clearPendingCapture(){
        pendingCaptureUri=null;pendingCapturePage=null;pendingCaptureCallback=null;pendingCaptureWeb=null;pendingCaptureNavigation=-1;pendingCaptureRequest=-1;
    }
    private void releaseCapture(Uri uri,boolean delete){
        if(uri==null)return;
        try{revokeUriPermission(uri,Intent.FLAG_GRANT_READ_URI_PERMISSION|Intent.FLAG_GRANT_WRITE_URI_PERMISSION);}catch(SecurityException ignored){}
        if(delete)try{getContentResolver().delete(uri,null,null);}catch(IllegalArgumentException|SecurityException ignored){}
    }
    private void cancelPendingCapture(){
        Uri uri=pendingCaptureUri;clearPendingCapture();releaseCapture(uri,true);
    }
    private boolean attachmentPageReady(WebView view){
        if(view==null||view!=web||!resumed||isDestroyed()||setup!=null||origin==null||!view.isAttachedToWindow())return false;
        try{return ServerAddress.sameOrigin(origin,ServerAddress.parse(view.getUrl()));}
        catch(IllegalArgumentException invalid){return false;}
    }
    private void startImageCapture(){
        if(pendingCaptureUri!=null||imageCallback==null||imageGallery==null||!imageGallery.isOpen()||!attachmentPageReady(web))return;
        try{
            pendingCaptureUri=CaptureProvider.create(this);pendingCapturePage=web.getUrl();
            pendingCaptureCallback=imageCallback;pendingCaptureWeb=web;pendingCaptureNavigation=navigationGeneration;
            pendingCaptureRequest=nextCaptureRequest++;if(nextCaptureRequest>0xffff)nextCaptureRequest=REQUEST_CAPTURE_BASE;
            Intent camera=new Intent(android.provider.MediaStore.ACTION_IMAGE_CAPTURE).putExtra(android.provider.MediaStore.EXTRA_OUTPUT,pendingCaptureUri)
                .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION|Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
            camera.setClipData(android.content.ClipData.newRawUri("Cockdex camera output",pendingCaptureUri));
            startActivityForResult(camera,pendingCaptureRequest);
        }catch(ActivityNotFoundException|java.io.IOException|SecurityException failed){
            cancelPendingCapture();
            Toast.makeText(this,"Không mở được camera. Kiểm tra ứng dụng camera rồi thử lại.",Toast.LENGTH_LONG).show();
        }
    }

    @Override protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        if(requestCode>=REQUEST_CAPTURE_BASE&&requestCode<=0xffff){
            if(requestCode!=pendingCaptureRequest)return;
            Uri captured=pendingCaptureUri;String page=pendingCapturePage;
            ValueCallback<Uri[]> captureCallback=pendingCaptureCallback;WebView captureWeb=pendingCaptureWeb;long captureNavigation=pendingCaptureNavigation;
            clearPendingCapture();skipGalleryRefreshOnce=true;
            if(captured==null)return;
            boolean accepted=false;
            try{
                boolean samePage=imageCallback!=null&&imageCallback==captureCallback&&web==captureWeb&&navigationGeneration==captureNavigation
                    &&imageGallery!=null&&imageGallery.isOpen()&&web!=null&&origin!=null&&setup==null&&!isDestroyed()
                    &&java.util.Objects.equals(page,web.getUrl())&&ServerAddress.sameOrigin(origin,ServerAddress.parse(web.getUrl()));
                if(resultCode==RESULT_OK&&samePage){try(android.content.res.AssetFileDescriptor file=getContentResolver().openAssetFileDescriptor(captured,"r")){
                    if(file!=null&&file.getLength()>0){imageGallery.addCaptured(captured);accepted=true;}
                }}
            }catch(java.io.IOException|IllegalArgumentException|SecurityException invalid){accepted=false;}
            finally{releaseCapture(captured,!accepted);}
            return;
        }
        if (requestCode != REQUEST_IMAGES || imageCallback == null) return;
        ValueCallback<Uri[]> callback = imageCallback;
        URI pickerOrigin = imagePickerOrigin;
        String pickerPage=imagePickerPageUrl;
        imageCallback = null;
        imagePickerOrigin = null;
        imagePickerPageUrl=null;
        java.util.ArrayList<Uri> chosen = new java.util.ArrayList<>();
        try {
            if (resultCode == RESULT_OK && data != null && web != null && pickerOrigin != null
                    && java.util.Objects.equals(pickerPage,web.getUrl())&&ServerAddress.sameOrigin(pickerOrigin, ServerAddress.parse(web.getUrl()))) {
                android.content.ClipData clip = data.getClipData();
                int count = clip == null ? 1 : clip.getItemCount();
                for (int index = 0; index < count; index++) {
                    Uri uri = clip == null ? data.getData() : clip.getItemAt(index).getUri();
                    if (uri == null || !"content".equals(uri.getScheme())) continue;
                    String mime = getContentResolver().getType(uri);
                    if (!imagePickerImagesOnly || java.util.Arrays.asList("image/png", "image/jpeg", "image/webp", "image/gif").contains(mime)) chosen.add(uri);
                }
            }
        } catch (IllegalArgumentException | SecurityException ignored) { chosen.clear(); }
        callback.onReceiveValue(chosen.isEmpty() ? null : chosen.toArray(new Uri[0]));
    }

    private void showNotificationSettings() {
        boolean enabled = preferences.getBoolean(RequestAlerts.ENABLED, false);
        boolean allowed = RequestAlerts.allowed(this);
        String server = preferences.getString("paired_server_id", "");
        String message;
        if (!enabled || !allowed) message = "Bật quyền thông báo để nhận câu hỏi và yêu cầu duyệt.";
        else if (server.isEmpty()) message = "Ghép đôi với máy tính để nhận thông báo.";
        else if (registeringPush) message = "Đang đăng ký thông báo với máy tính…";
        else if (server.equals(preferences.getString(PushAlerts.ACTIVE_SERVER, ""))) {
            message = "Đã đăng ký thông báo. Chạm thông báo để mở yêu cầu trong Cockdex.";
        } else message = "Chưa đăng ký được thông báo. Kiểm tra kết nối và cấu hình FCM trên máy tính rồi thử lại.";
        AlertDialog.Builder dialog = new AlertDialog.Builder(this).setTitle("Thông báo yêu cầu")
                .setMessage(message)
                .setNegativeButton("Đóng", null);
        if (!enabled || !allowed) dialog.setPositiveButton("Bật", (d, w) -> enableNotifications());
        if (enabled) dialog.setNeutralButton("Tắt", (d, w) -> {
            preferences.edit().putBoolean(RequestAlerts.ENABLED, false).remove(PushAlerts.ACTIVE_SERVER).apply();
            connections.registerPush(null, ignored -> {});
        });
        if (enabled && allowed && !server.isEmpty() && !registeringPush
                && !server.equals(preferences.getString(PushAlerts.ACTIVE_SERVER, ""))) {
            dialog.setPositiveButton("Thử lại", (d, w) -> startNotifications());
        }
        dialog.show();
    }

    private void offerNotifications() {
        if (preferences.contains(RequestAlerts.ENABLED)) {
            startNotifications();
            return;
        }
        boolean allowed = RequestAlerts.allowed(this);
        preferences.edit().putBoolean(RequestAlerts.ENABLED, allowed).apply();
        if (allowed) {
            startNotifications();
        } else if (Build.VERSION.SDK_INT >= 33 && !preferences.getBoolean("requested_notifications", false)) {
            preferences.edit().putBoolean("requested_notifications", true).apply();
            requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, REQUEST_NOTIFICATIONS);
        }
    }

    private void enableNotifications() {
        if (Build.VERSION.SDK_INT >= 33 && checkSelfPermission(android.Manifest.permission.POST_NOTIFICATIONS)
                != android.content.pm.PackageManager.PERMISSION_GRANTED
                && (!preferences.getBoolean("requested_notifications", false)
                    || shouldShowRequestPermissionRationale(android.Manifest.permission.POST_NOTIFICATIONS))) {
            preferences.edit().putBoolean("requested_notifications", true).apply();
            requestPermissions(new String[]{android.Manifest.permission.POST_NOTIFICATIONS}, REQUEST_NOTIFICATIONS);
        } else if (RequestAlerts.allowed(this)) {
            preferences.edit().putBoolean(RequestAlerts.ENABLED, true).apply();
            startNotifications();
        } else {
            preferences.edit().putBoolean(RequestAlerts.ENABLED, true).apply();
            startActivity(new Intent(Settings.ACTION_APP_NOTIFICATION_SETTINGS).putExtra(Settings.EXTRA_APP_PACKAGE, getPackageName()));
        }
    }

    @Override public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        super.onRequestPermissionsResult(requestCode, permissions, results);
        if(requestCode==InlineImageGallery.REQUEST_PERMISSION){if(imageGallery!=null)imageGallery.permissionsReturned();return;}
        if (requestCode == REQUEST_NOTIFICATIONS && RequestAlerts.allowed(this)) {
            preferences.edit().putBoolean(RequestAlerts.ENABLED, true).apply();
            startNotifications();
        }
    }

    private void startNotifications() {
        String server = preferences.getString("paired_server_id", "");
        if (!resumed || server.isEmpty() || !preferences.getBoolean(RequestAlerts.ENABLED, false)
                || !RequestAlerts.allowed(this) || !connections.hasPairedCookie()) return;
        if (registeringPush || FirebaseApp.getApps(this).isEmpty()) return;
        registeringPush = true;
        // An Activity-scoped listener is removed onStop and can leave this
        // in-flight flag stuck forever when the user backgrounds the app.
        FirebaseMessaging.getInstance().getToken().addOnCompleteListener(task -> {
            if (!task.isSuccessful() || !resumed || isDestroyed() || !preferences.getBoolean(RequestAlerts.ENABLED, false)
                    || !server.equals(preferences.getString("paired_server_id", ""))) {
                registeringPush = false;
                return;
            }
            connections.registerPush(task.getResult(), enabled -> {
                registeringPush = false;
                if (!isDestroyed()) PushAlerts.recordRegistration(preferences, server, enabled);
            });
        });
    }

    private void showSetup(String prefill) {
        cancelImagePicker();
        if(nativeImagePaste!=null)nativeImagePaste.cancel();
        hideLoading();
        discovery.stop();
        discoveryAttempted=false;
        if (setup != null) root.removeView(setup);
        LinearLayout page = new LinearLayout(this);
        ScrollView scroll=new ScrollView(this);
        scroll.setFillViewport(true);
        scroll.setBackgroundColor(BACKGROUND);
        page.setOrientation(LinearLayout.VERTICAL);
        page.setGravity(Gravity.CENTER_VERTICAL);
        page.setPadding(dp(28), dp(24), dp(28), dp(24));
        page.setBackgroundColor(BACKGROUND);
        TextView mark = label("›_", 34, TEXT);
        mark.setTypeface(Typeface.MONOSPACE, Typeface.BOLD);
        page.addView(mark);
        TextView heading = label(getString(R.string.app_name), 27, TEXT);
        heading.setTypeface(Typeface.DEFAULT, Typeface.BOLD);
        LinearLayout.LayoutParams headingParams = new LinearLayout.LayoutParams(-1, -2);
        headingParams.topMargin = dp(24);
        page.addView(heading, headingParams);
        TextView description = label("Kết nối với Cockdex trên PC. Khi ở xa, bật Tailscale trên cả hai thiết bị.", 15, Color.rgb(160,160,160));
        description.setLineSpacing(dp(3), 1);
        LinearLayout.LayoutParams descriptionParams = new LinearLayout.LayoutParams(-1, -2);
        descriptionParams.topMargin = dp(12);
        descriptionParams.bottomMargin = dp(24);
        page.addView(description, descriptionParams);
        discoveryStatus=label("Đang tìm PC trong cùng mạng…",13,Color.rgb(160,160,160));
        page.addView(discoveryStatus);
        setupResults=new LinearLayout(this);
        setupResults.setOrientation(LinearLayout.VERTICAL);
        page.addView(setupResults,new LinearLayout.LayoutParams(-1,-2));
        Button scan=new Button(this);
        scan.setText("Tìm lại PC"); scan.setAllCaps(false); scan.setTextColor(TEXT); scan.setBackgroundColor(Color.TRANSPARENT);
        scan.setOnClickListener(view -> startSetupDiscovery());
        page.addView(scan);
        EditText input = new EditText(this);
        setupInput=input;
        input.setSingleLine(true);
        input.setTextColor(TEXT);
        input.setHintTextColor(Color.rgb(120,120,120));
        input.setTextSize(15);
        input.setHint("https://ten-may.tailnet.ts.net");
        input.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_VARIATION_URI);
        input.setPadding(dp(15), dp(14), dp(15), dp(14));
        input.setBackground(rounded(Color.rgb(35,35,35), Color.rgb(65,65,65), 12));
        input.setText(prefill);
        page.addView(input, new LinearLayout.LayoutParams(-1,-2));
        TextView validation = label("", 13, Color.rgb(245,150,150));
        validation.setPadding(0, dp(8), 0, dp(8));
        page.addView(validation);
        Button connect = new Button(this);
        connect.setText("Kết nối");
        connect.setTextColor(Color.rgb(20,20,20));
        connect.setAllCaps(false);
        connect.setTextSize(15);
        connect.setBackground(rounded(Color.rgb(235,235,235), Color.TRANSPARENT, 24));
        page.addView(connect, new LinearLayout.LayoutParams(-1, dp(48)));
        connect.setOnClickListener(view -> {
            try {
                URI address = ServerAddress.parse(input.getText().toString());
                pendingAddress=null;
                origin = address;
                connections.selected(address.toASCIIString(),true);
                preferences.edit().putString("server_url", ServerAddress.remembered(address)).apply();
                ((InputMethodManager)getSystemService(INPUT_METHOD_SERVICE)).hideSoftInputFromWindow(input.getWindowToken(), 0);
                root.removeView(scroll);
                setup = null;
                discovery.stop();
                ensureWeb();
                showLoading();
                prepareAddress(address.toASCIIString());
            } catch (IllegalArgumentException error) { validation.setText(error.getMessage()); }
        });
        if (web != null) {
            Button cancel = new Button(this);
            cancel.setText("Quay lại");
            cancel.setAllCaps(false);
            cancel.setTextColor(TEXT);
            cancel.setBackgroundColor(Color.TRANSPARENT);
            cancel.setOnClickListener(view -> closeSetup());
            page.addView(cancel);
        }
        scroll.addView(page,new ScrollView.LayoutParams(-1,-2));
        setup = scroll;
        root.addView(scroll, new FrameLayout.LayoutParams(-1, -1));
        if(resumed) startSetupDiscovery();
    }

    private void startSetupDiscovery() {
        startSetupDiscovery(true);
    }

    private void startSetupDiscovery(boolean retrySaved) {
        if(!resumed || setup == null) return;
        discoveryAttempted=true;
        LinearLayout results=setupResults; EditText input=setupInput; TextView status=discoveryStatus;
        results.removeAllViews(); status.setText("Đang tìm PC trong mạng nội bộ…");
        String pairedAddress = preferences.getString("server_url", "");
        String pairedId = preferences.getString("paired_server_id", "");
        boolean paired = !pairedId.isEmpty() && !pairedAddress.isEmpty();
        if (paired) {
            Button savedPC = new Button(this);
            savedPC.setText(preferences.getString("paired_server_name", "PC đã ghép") + "\nKết nối lại qua LAN hoặc Tailscale");
            savedPC.setAllCaps(false); savedPC.setTextColor(TEXT);
            savedPC.setBackground(rounded(Color.rgb(35,35,35),Color.rgb(65,65,65),10));
            savedPC.setOnClickListener(view -> { closeSetup(); loadAddress(preferences.getString("server_url", "")); connections.recover(false); });
            results.addView(savedPC,new LinearLayout.LayoutParams(-1,-2));
            if(retrySaved) connections.recover(true);
        }
        java.util.Set<String> found=new java.util.HashSet<>();
        boolean[] pairedFound = {false};
        discovery.start(new LanDiscovery.Listener() {
            public void found(String name,String address,String id) {
                if(setup == null || setupResults != results) return;
                connections.discovered(address,id);
                if (paired && pairedId.equals(id)) {
                    pairedFound[0]=true;
                    status.setText("Đã tìm thấy PC đã ghép. Đang tự kết nối…");
                    return;
                }
                if(!found.add(address) || found.size()>3) return;
                Button option=new Button(MainActivity.this);
                option.setText(name+"\n"+address); option.setAllCaps(false); option.setTextColor(TEXT); option.setTextSize(13);
                option.setBackground(rounded(Color.rgb(35,35,35),Color.rgb(65,65,65),10));
                LinearLayout.LayoutParams params=new LinearLayout.LayoutParams(-1,-2); params.topMargin=dp(6); params.bottomMargin=dp(6);
                option.setOnClickListener(view -> input.setText(address)); results.addView(option,params);
                status.setText(pairedFound[0] ? "Đã tìm thấy PC đã ghép. Đang tự kết nối…"
                        : "Chọn PC để kết nối; xác nhận ghép đôi trên PC một lần.");
                if(found.size()==1 && input.getText().toString().trim().isEmpty()) input.setText(address);
            }
            public void finished() {
                if(setup != null && setupResults==results) status.setText(pairedFound[0]
                        ? "Đã tìm thấy PC đã ghép. Đang tự kết nối…"
                        : found.isEmpty()
                        ? paired ? "Không có PC mới trong mạng nội bộ. PC đã ghép vẫn kết nối được qua Tailscale."
                                 : "Chưa tìm thấy PC trong mạng nội bộ. Có thể dùng địa chỉ Tailscale để ghép lần đầu."
                        : "Chọn PC để kết nối; xác nhận ghép đôi trên PC một lần.");
            }
        });
    }

    private void showError(String message) {
        hideLoading();
        hideError();
        errorBanner = new LinearLayout(this);
        errorBanner.setOrientation(LinearLayout.VERTICAL);
        errorBanner.setPadding(dp(20),dp(16),dp(20),dp(16));
        errorBanner.setBackground(rounded(Color.rgb(36,36,36),Color.rgb(65,65,65),16));
        errorBanner.addView(label(message, 14, TEXT));
        LinearLayout actions = new LinearLayout(this);
        Button retry = new Button(this); retry.setText("Thử lại"); retry.setAllCaps(false);
        retry.setOnClickListener(view -> retryNavigation());
        Button server = new Button(this); server.setText("Máy chủ"); server.setAllCaps(false);
        server.setOnClickListener(view -> showSetup(preferences.getString("server_url", "")));
        actions.addView(retry); actions.addView(server); errorBanner.addView(actions);
        FrameLayout.LayoutParams params = new FrameLayout.LayoutParams(-1,-2,Gravity.BOTTOM);
        params.setMargins(dp(16),dp(16),dp(16),dp(16)); root.addView(errorBanner,params);
    }

    private void hideError() { if(errorBanner != null) { root.removeView(errorBanner); errorBanner = null; } }
    private void showLoading() {
        if (setup != null) return;
        if (loadingOverlay != null) return;
        LinearLayout overlay = new LinearLayout(this);
        loadingOverlay = overlay;
        overlay.setOrientation(LinearLayout.VERTICAL); overlay.setGravity(Gravity.CENTER);
        overlay.setPadding(dp(28),dp(28),dp(28),dp(28)); overlay.setBackgroundColor(BACKGROUND);
        ProgressBar spinner = new ProgressBar(this);
        spinner.setIndeterminate(true);
        overlay.addView(spinner,new LinearLayout.LayoutParams(dp(36),dp(36)));
        loadingMessage = label("Đang kết nối máy tính…",15,TEXT);
        loadingMessage.setGravity(Gravity.CENTER); loadingMessage.setPadding(0,dp(18),0,dp(12));
        overlay.addView(loadingMessage,new LinearLayout.LayoutParams(-1,-2));
        Button servers = new Button(this); servers.setText("Máy tính đã ghép"); servers.setAllCaps(false);
        servers.setTextColor(TEXT); servers.setBackgroundColor(Color.TRANSPARENT);
        servers.setOnClickListener(view -> showSetup(preferences.getString("server_url", "")));
        overlay.addView(servers);
        root.addView(overlay,new FrameLayout.LayoutParams(-1,-1));
        overlay.postDelayed(() -> {
                if (loadingOverlay == overlay) {
                loadingMessage.setText("Kết nối đang chậm. Đang thử lại các địa chỉ máy tính…");
                connections.recover(false);
            }
        },10000);
    }
    private void hideLoading() {
        if (loadingOverlay != null) root.removeView(loadingOverlay);
        loadingOverlay=null; loadingMessage=null;
    }
    private void dismissLoadingWhenVisible(WebView view, long navigation) {
        if (!resumed || view != web || loadingOverlay == null || navigation != navigationGeneration || origin == null) return;
        // WebView can commit about:blank or an empty intermediate frame while
        // the real request is still stalled. Keep feedback and its retry timer
        // until the application has content that can actually be painted.
        String expectedOrigin = org.json.JSONObject.quote(origin.toASCIIString());
        view.evaluateJavascript("location.origin===new URL("+expectedOrigin+").origin && !!document.querySelector('#boot-feedback,.app-shell')", visible -> {
            if (view != web || loadingOverlay == null || navigation != navigationGeneration) return;
            if ("true".equals(visible)) {
                view.postVisualStateCallback(navigation,new WebView.VisualStateCallback() {
                    @Override public void onComplete(long requestId) {
                        if(view == web && navigation == navigationGeneration && loadingOverlay != null) {
                            hideLoading();
                            checkPresentation(view);
                        }
                    }
                });
            } else view.postDelayed(() -> dismissLoadingWhenVisible(view,navigation),300);
        });
    }
    private TextView label(String text, int sp, int color) {
        TextView label = new TextView(this); label.setText(text); label.setTextSize(sp); label.setTextColor(color); return label;
    }
    private GradientDrawable rounded(int fill, int stroke, int radius) {
        GradientDrawable drawable = new GradientDrawable(); drawable.setColor(fill); drawable.setCornerRadius(dp(radius)); drawable.setStroke(dp(1),stroke); return drawable;
    }
    private int dp(int value) { return Math.round(value * getResources().getDisplayMetrics().density); }

    private String deviceNameToken() {
        String name = null;
        try { name = Settings.Global.getString(getContentResolver(), "device_name"); } catch (RuntimeException ignored) { }
        if (name == null || name.trim().isEmpty()) name = Build.MANUFACTURER + " " + Build.MODEL;
        name = name.replaceAll("\\s+", " ").trim();
        if (name.isEmpty()) name = "Android device";
        if (name.length() > 40) name = name.substring(0, 40).trim();
        return android.util.Base64.encodeToString(name.getBytes(java.nio.charset.StandardCharsets.UTF_8),
                android.util.Base64.URL_SAFE | android.util.Base64.NO_WRAP | android.util.Base64.NO_PADDING);
    }
    @Override public boolean dispatchKeyEvent(android.view.KeyEvent event){
        if(event.getKeyCode()==android.view.KeyEvent.KEYCODE_BACK&&imageGallery!=null&&imageGallery.isOpen()){
            if(event.getAction()==android.view.KeyEvent.ACTION_UP)cancelImagePicker();
            return true;
        }
        return super.dispatchKeyEvent(event);
    }
    @Override public void onBackPressed() { handleBack(); }
    private void handleBack() {
        if(imageGallery!=null&&imageGallery.isOpen()){cancelImagePicker();}
        else if (setup != null && web != null) { closeSetup(); }
        else if (web != null) {
            if (backNavigationPending) return;
            WebView current = web;
            long generation = navigationGeneration;
            URI expectedOrigin = origin;
            backNavigationPending = true;
            // The page owns its route/overlay stack. Never traverse an old
            // connection origin just because WebView still has it in history.
            current.evaluateJavascript("(()=>{if(window.CockdexNavigation&&typeof window.CockdexNavigation.back==='function')return window.CockdexNavigation.back()?'handled':'root';const d=document.querySelector('.shell-settings-dialog[open]');if(d){d.close();return 'handled';}const s=document.querySelector('.app-shell.sidebar-open');const b=document.getElementById('sidebar-close');if(s&&b){b.click();return 'handled';}return 'legacy';})()", handled -> {
                if (current != web) return;
                backNavigationPending = false;
                if (isFinishing() || setup != null || generation != navigationGeneration
                        || !java.util.Objects.equals(expectedOrigin, origin)) return;
                if ("\"root\"".equals(handled)) finish();
                else if (!"\"handled\"".equals(handled)) {
                    if (canGoBackWithinOrigin(current, expectedOrigin)) current.goBack(); else finish();
                }
            });
        } else finish();
    }
    private boolean canGoBackWithinOrigin(WebView view, URI expectedOrigin) {
        if (expectedOrigin == null) return false;
        android.webkit.WebBackForwardList history = view.copyBackForwardList();
        int previous = history.getCurrentIndex() - 1;
        if (previous < 0) return false;
        android.webkit.WebHistoryItem item = history.getItemAtIndex(previous);
        try { return item != null && ServerAddress.sameOrigin(expectedOrigin, ServerAddress.parse(item.getUrl())); }
        catch (IllegalArgumentException ignored) { return false; }
    }
    @Override protected void onSaveInstanceState(Bundle state) { if(web != null) web.saveState(state); super.onSaveInstanceState(state); }
    @Override protected void onPause() { ++presentationCheck; resumed=false;if(nativeImagePaste!=null)nativeImagePaste.cancel(); discovery.stop(); connections.stop(); if(web != null) { web.onPause(); web.pauseTimers(); } CookieManager.getInstance().flush(); super.onPause(); }
    private int presentationCheck;

    // Only this emulator/provider pair has reproduced the solid, empty frames.
    // Never capture the physical phone display or change its rendering mode.
    private void checkPresentation(WebView page) {
        if (Build.VERSION.SDK_INT != 36 || !"ranchu".equals(Build.HARDWARE)
                || loadingOverlay != null || page == null || !resumed || setup != null) return;
        android.content.pm.PackageInfo provider = WebView.getCurrentWebViewPackage();
        if (provider == null || !"com.google.android.webview".equals(provider.packageName)
                || provider.versionName == null || !provider.versionName.startsWith("159.")) return;
        int check = ++presentationCheck;
        long navigation = navigationGeneration;
        for (int delay : new int[]{450, 1800, 5500, 9000}) {
            page.postDelayed(() -> samplePresentation(page, check, navigation, false), delay);
        }
    }

    private boolean currentPresentation(WebView page, int check, long navigation) {
        return resumed && page == web && check == presentationCheck && navigation == navigationGeneration
                && setup == null && loadingOverlay == null && page.isShown() && page.hasWindowFocus()
                && page.getWidth() >= 128 && page.getHeight() >= 128 && page.getLayerType() == View.LAYER_TYPE_NONE;
    }

    private void samplePresentation(WebView page, int check, long navigation, boolean confirming) {
        if (!currentPresentation(page, check, navigation)) return;
        int[] xy = new int[2];
        page.getLocationInWindow(xy);
        android.graphics.Rect area = new android.graphics.Rect(xy[0], xy[1],
                xy[0] + page.getWidth(), xy[1] + page.getHeight());
        android.graphics.Bitmap sample = android.graphics.Bitmap.createBitmap(96, 96, android.graphics.Bitmap.Config.ARGB_8888);
        try {
            android.view.PixelCopy.request(getWindow(), area, sample, result -> {
                try {
                    if (result != android.view.PixelCopy.SUCCESS || !currentPresentation(page, check, navigation)) return;
                    // Text and icons in the persistent header have bright pixels.
                    int[] pixels = new int[96 * 96];
                    sample.getPixels(pixels, 0, 96, 0, 0, 96, 96);
                    for (int pixel : pixels) {
                        if (Color.red(pixel) > 100 || Color.green(pixel) > 100 || Color.blue(pixel) > 100) return;
                    }
                    if (!confirming) {
                        page.postDelayed(() -> samplePresentation(page, check, navigation, true), 300);
                        return;
                    }
                    page.setLayerType(View.LAYER_TYPE_SOFTWARE, null);
                    page.postInvalidateOnAnimation();
                } finally {
                    sample.recycle();
                }
            }, page.getHandler());
        } catch (IllegalArgumentException unavailableSurface) {
            sample.recycle();
        }
    }

    @Override protected void onResume() {
        super.onResume();
        resumed = true;
        connections.start();
        if (web != null) { web.resumeTimers(); web.onResume(); checkPresentation(web); }
        if(nativeImagePaste!=null)nativeImagePaste.resume();
        if(imageGallery!=null&&imageGallery.isOpen()&&pendingCaptureUri==null&&!skipGalleryRefreshOnce)imageGallery.refresh();
        skipGalleryRefreshOnce=false;
        // A cookie/proof check may have been invalidated by onPause before its
        // callback could navigate. Resume that exact selection, never the old page.
        if (setup == null && web != null && preparedNavigationAddress != null) prepareAddress(preparedNavigationAddress);
        if (web != null && loadingOverlay != null) dismissLoadingWhenVisible(web,navigationGeneration);
        if (setup != null && !discoveryAttempted) startSetupDiscovery();
        offerNotifications();
    }
    @Override protected void onDestroy() {
        cancelImagePicker();
        if(nativeImagePaste!=null){nativeImagePaste.destroy();nativeImagePaste=null;}
        if(imageGallery!=null){imageGallery.destroy();imageGallery=null;}
        discovery.stop(); connections.destroy();
        if(web != null) { root.removeView(web); web.destroy(); web = null; }
        super.onDestroy();
    }
}
