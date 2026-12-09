package com.novadroid.testapp;

import android.app.Activity;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.Configuration;
import android.graphics.Color;
import android.media.AudioAttributes;
import android.media.AudioFormat;
import android.media.AudioTrack;
import android.os.Bundle;
import android.text.Editable;
import android.text.TextWatcher;
import android.util.Log;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.View;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Test target for NovaDroid's end-to-end checks. Everything it observes is written to logcat with
 * the tag NOVATEST so the host can verify that input, network, audio and storage really work.
 */
public class MainActivity extends Activity {
    private static final String TAG = "NOVATEST";
    private TextView status;
    private EditText field;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        SharedPreferences prefs = getSharedPreferences("test", MODE_PRIVATE);
        int launches = prefs.getInt("launches", 0) + 1;
        prefs.edit().putInt("launches", launches).commit();

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(24, 28, 40));
        root.setFitsSystemWindows(true);

        status = new TextView(this);
        status.setTextColor(Color.WHITE);
        status.setTextSize(22);
        status.setPadding(32, 32, 32, 32);
        status.setText("Nova Test\nLaunch number " + launches);
        root.addView(status);

        field = new EditText(this);
        field.setHint("type here");
        field.setTextColor(Color.WHITE);
        field.setHintTextColor(Color.GRAY);
        field.setSingleLine(true);
        field.addTextChangedListener(new TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int a, int b, int c) { }
            @Override public void onTextChanged(CharSequence s, int a, int b, int c) { }
            @Override public void afterTextChanged(Editable s) {
                Log.i(TAG, "text=" + s);
            }
        });
        root.addView(field);

        View pad = new View(this) {
            @Override
            public boolean onTouchEvent(MotionEvent event) {
                StringBuilder line = new StringBuilder("touch action=")
                        .append(MotionEvent.actionToString(event.getActionMasked()))
                        .append(" pointers=").append(event.getPointerCount());
                int[] origin = new int[2];
                getLocationOnScreen(origin);
                for (int i = 0; i < event.getPointerCount(); i++) {
                    line.append(" p").append(event.getPointerId(i)).append('=')
                            .append(Math.round(event.getX(i) + origin[0])).append(',')
                            .append(Math.round(event.getY(i) + origin[1]));
                }
                Log.i(TAG, line.toString());
                return true;
            }

            @Override
            public boolean onGenericMotionEvent(MotionEvent event) {
                if (event.getActionMasked() == MotionEvent.ACTION_SCROLL) {
                    Log.i(TAG, "scroll v=" + event.getAxisValue(MotionEvent.AXIS_VSCROLL));
                    return true;
                }
                return super.onGenericMotionEvent(event);
            }
        };
        pad.setBackgroundColor(Color.rgb(45, 70, 120));
        root.addView(pad, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1));

        setContentView(root);
        status.setGravity(Gravity.CENTER_HORIZONTAL);
        Log.i(TAG, "created launches=" + launches);
        report(getResources().getConfiguration());
        handle(getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        handle(intent);
    }

    private void handle(Intent intent) {
        String command = intent.getStringExtra("cmd");
        if (command == null) {
            return;
        }
        SharedPreferences prefs = getSharedPreferences("test", MODE_PRIVATE);
        if (command.startsWith("write:")) {
            prefs.edit().putString("value", command.substring(6)).commit();
            Log.i(TAG, "written=" + command.substring(6));
        } else if (command.equals("read")) {
            Log.i(TAG, "value=" + prefs.getString("value", "") + " launches=" + prefs.getInt("launches", 0));
        } else if (command.equals("net")) {
            new Thread(this::fetch).start();
        } else if (command.equals("tone")) {
            new Thread(this::tone).start();
        } else if (command.equals("focus")) {
            field.requestFocus();
            Log.i(TAG, "focused");
        }
    }

    private void fetch() {
        try {
            HttpURLConnection connection =
                    (HttpURLConnection) new URL("https://www.google.com/generate_204").openConnection();
            connection.setConnectTimeout(15000);
            connection.setReadTimeout(15000);
            Log.i(TAG, "net code=" + connection.getResponseCode());
        } catch (Exception e) {
            Log.i(TAG, "net error=" + e);
        }
    }

    private void tone() {
        try {
            int rate = 44100;
            short[] samples = new short[rate * 6];
            for (int i = 0; i < samples.length; i++) {
                samples[i] = (short) (Math.sin(2 * Math.PI * 440 * i / rate) * 6000);
            }
            AudioTrack track = new AudioTrack.Builder()
                    .setAudioAttributes(new AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).build())
                    .setAudioFormat(new AudioFormat.Builder().setSampleRate(rate)
                            .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                            .setChannelMask(AudioFormat.CHANNEL_OUT_MONO).build())
                    .setTransferMode(AudioTrack.MODE_STATIC)
                    .setBufferSizeInBytes(samples.length * 2)
                    .build();
            track.write(samples, 0, samples.length);
            track.play();
            Log.i(TAG, "tone playing");
            Thread.sleep(6000);
            Log.i(TAG, "tone head=" + track.getPlaybackHeadPosition());
            track.release();
        } catch (Exception e) {
            Log.i(TAG, "tone error=" + e);
        }
    }

    private void report(Configuration config) {
        Log.i(TAG, "config orientation=" + (config.orientation == Configuration.ORIENTATION_LANDSCAPE ? "landscape" : "portrait")
                + " widthDp=" + config.screenWidthDp + " heightDp=" + config.screenHeightDp + " density=" + config.densityDpi);
    }

    @Override
    public void onConfigurationChanged(Configuration config) {
        super.onConfigurationChanged(config);
        report(config);
    }

    @Override
    public boolean dispatchKeyEvent(KeyEvent event) {
        if (event.getAction() == KeyEvent.ACTION_DOWN) {
            Log.i(TAG, "key=" + KeyEvent.keyCodeToString(event.getKeyCode()));
        }
        return super.dispatchKeyEvent(event);
    }
}
