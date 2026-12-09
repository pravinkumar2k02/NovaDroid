package com.novadroid.helper;

import android.app.Application;
import android.app.Instrumentation;
import android.app.usage.StorageStats;
import android.app.usage.StorageStatsManager;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.ResolveInfo;
import android.content.res.Configuration;
import android.content.res.Resources;
import android.graphics.Bitmap;
import android.graphics.Canvas;
import android.graphics.drawable.Drawable;
import android.os.Looper;
import android.os.UserHandle;
import android.os.storage.StorageManager;
import android.util.Base64;
import android.util.DisplayMetrics;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.lang.reflect.Constructor;
import java.lang.reflect.Field;
import java.net.HttpURLConnection;
import java.net.InetAddress;
import java.net.URL;
import java.util.HashSet;
import java.util.List;
import java.util.Set;

/**
 * Runs inside Android with `app_process` as the adb shell user, using only public package manager
 * calls. It is pushed to /data/local/tmp when needed and installs nothing.
 *
 *   NovaHelper apps          one JSON object per launchable app
 *   NovaHelper net <url>     DNS lookup and HTTP(S) request from inside Android
 */
public final class NovaHelper {
    private static final int ICON_SIZE = 96;

    public static void main(String[] args) {
        try {
            if (args.length >= 1 && "apps".equals(args[0])) {
                listApps();
            } else if (args.length >= 2 && "net".equals(args[0])) {
                checkNetwork(args[1]);
            } else {
                System.out.println("ERR usage: apps | net <url>");
                System.exit(2);
            }
            System.out.flush();
            System.exit(0);
        } catch (Throwable t) {
            System.out.println("ERR " + t);
            System.exit(1);
        }
    }

    private static void checkNetwork(String address) {
        try {
            URL url = new URL(address);
            long start = System.currentTimeMillis();
            String ip = InetAddress.getByName(url.getHost()).getHostAddress();
            System.out.println("DNS " + ip + " " + (System.currentTimeMillis() - start));
            start = System.currentTimeMillis();
            HttpURLConnection connection = (HttpURLConnection) url.openConnection();
            connection.setConnectTimeout(10000);
            connection.setReadTimeout(10000);
            connection.setInstanceFollowRedirects(false);
            int code = connection.getResponseCode();
            System.out.println("HTTP " + code + " " + (System.currentTimeMillis() - start));
            connection.disconnect();
        } catch (Exception e) {
            System.out.println("ERR " + e);
        }
    }

    private static Context systemContext() throws Exception {
        Looper.prepareMainLooper();
        Class<?> type = Class.forName("android.app.ActivityThread");
        Constructor<?> constructor = type.getDeclaredConstructor();
        constructor.setAccessible(true);
        Object thread = constructor.newInstance();
        Field current = type.getDeclaredField("sCurrentActivityThread");
        current.setAccessible(true);
        current.set(null, thread);
        Context context = (Context) type.getMethod("getSystemContext").invoke(thread);
        // Drawing some icons asks for the process's Application object; give it a plain one.
        Field initial = type.getDeclaredField("mInitialApplication");
        initial.setAccessible(true);
        initial.set(thread, Instrumentation.newApplication(Application.class, context));
        return context;
    }

    /** Code, data and cache size as Android itself reports it, or -1 if it will not say. */
    private static long storageBytes(Context context, ApplicationInfo app) {
        try {
            // The shell user holds the usage-stats permission, under its own package name.
            Context shell = context.createPackageContext("com.android.shell", 0);
            StorageStatsManager manager = (StorageStatsManager) shell.getSystemService(Context.STORAGE_STATS_SERVICE);
            StorageStats stats = manager.queryStatsForPackage(StorageManager.UUID_DEFAULT, app.packageName,
                    UserHandle.getUserHandleForUid(app.uid));
            return stats.getAppBytes() + stats.getDataBytes();
        } catch (Throwable e) {
            return -1;
        }
    }

    private static void listApps() throws Exception {
        Context context = systemContext();
        PackageManager pm = context.getPackageManager();
        Intent launcher = new Intent(Intent.ACTION_MAIN);
        launcher.addCategory(Intent.CATEGORY_LAUNCHER);
        List<ResolveInfo> activities = pm.queryIntentActivities(launcher, 0);
        Set<String> seen = new HashSet<>();
        for (ResolveInfo info : activities) {
            String name = info.activityInfo.packageName;
            if (!seen.add(name)) {
                continue;
            }
            ApplicationInfo app = info.activityInfo.applicationInfo;
            String version = "";
            try {
                PackageInfo details = pm.getPackageInfo(name, 0);
                version = details.versionName == null ? "" : details.versionName;
            } catch (PackageManager.NameNotFoundException ignored) {
            }
            boolean system = (app.flags & ApplicationInfo.FLAG_SYSTEM) != 0;
            long size = app.sourceDir == null ? 0 : new File(app.sourceDir).length();
            String label;
            try {
                label = String.valueOf(pm.getApplicationLabel(app));
            } catch (Exception e) {
                label = name;
            }
            String icon = "";
            try {
                icon = encode(loadIcon(pm, app));
            } catch (Throwable e) {
                // An app with an unreadable icon is still listed.
                Throwable cause = e;
                while (cause.getCause() != null) {
                    cause = cause.getCause();
                }
                System.out.println("NOICON " + name + " " + cause);
            }
            long bytes = storageBytes(context, app);
            System.out.println("{\"package\":" + json(name)
                    + ",\"totalBytes\":" + bytes
                    + ",\"label\":" + json(label)
                    + ",\"activity\":" + json(info.activityInfo.name)
                    + ",\"version\":" + json(version)
                    + ",\"system\":" + system
                    + ",\"apkBytes\":" + size
                    + ",\"icon\":" + json(icon) + "}");
        }
        System.out.println("END");
    }

    /**
     * This process has no display, so the app's resources are given a screen density before the icon
     * is resolved; without that every drawable lookup fails.
     */
    @SuppressWarnings("deprecation")
    private static Drawable loadIcon(PackageManager pm, ApplicationInfo app) throws Exception {
        Resources resources = pm.getResourcesForApplication(app);
        DisplayMetrics metrics = new DisplayMetrics();
        metrics.setToDefaults();
        metrics.densityDpi = DisplayMetrics.DENSITY_XHIGH;
        metrics.density = 2f;
        metrics.scaledDensity = 2f;
        metrics.widthPixels = 720;
        metrics.heightPixels = 1280;
        Configuration configuration = new Configuration(resources.getConfiguration());
        configuration.densityDpi = DisplayMetrics.DENSITY_XHIGH;
        configuration.screenWidthDp = 360;
        configuration.screenHeightDp = 640;
        configuration.smallestScreenWidthDp = 360;
        resources.updateConfiguration(configuration, metrics);
        int id = app.icon != 0 ? app.icon : android.R.drawable.sym_def_app_icon;
        // Many icons refer to theme colours.
        Resources.Theme theme = resources.newTheme();
        theme.applyStyle(android.R.style.Theme_DeviceDefault, true);
        if (app.theme != 0) {
            theme.applyStyle(app.theme, true);
        }
        return resources.getDrawableForDensity(id, DisplayMetrics.DENSITY_XHIGH, theme);
    }

    private static String encode(Drawable drawable) {
        Bitmap bitmap = Bitmap.createBitmap(ICON_SIZE, ICON_SIZE, Bitmap.Config.ARGB_8888);
        Canvas canvas = new Canvas(bitmap);
        drawable.setBounds(0, 0, ICON_SIZE, ICON_SIZE);
        drawable.draw(canvas);
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        bitmap.compress(Bitmap.CompressFormat.PNG, 100, out);
        bitmap.recycle();
        return Base64.encodeToString(out.toByteArray(), Base64.NO_WRAP);
    }

    private static String json(String value) {
        StringBuilder text = new StringBuilder("\"");
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c == '"' || c == '\\') {
                text.append('\\').append(c);
            } else if (c < 0x20 || c > 0x7e) {
                text.append(String.format("\\u%04x", (int) c));
            } else {
                text.append(c);
            }
        }
        return text.append('"').toString();
    }
}
