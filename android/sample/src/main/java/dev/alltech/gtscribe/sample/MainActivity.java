package dev.alltech.gtscribe.sample;

import android.Manifest;
import android.app.Activity;
import android.content.pm.PackageManager;
import android.media.AudioFormat;
import android.media.AudioRecord;
import android.media.MediaRecorder;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import android.util.TypedValue;
import android.view.View;
import android.widget.Button;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;
import dev.alltech.gtscribe.Gtscribe;
import dev.alltech.gtscribe.GtscribeException;
import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;

/**
 * One screen: Start/Stop records from the microphone and streams it to a
 * {@link Gtscribe.Session}; "Test with built-in recording" transcribes the
 * bundled public-jfk.pcm with {@link Gtscribe#recognize}. Every control is a
 * plain focusable Button, so a D-pad or keypad works.
 */
public class MainActivity extends Activity {
    private static final String TAG = "gtscribe";
    private static final int SAMPLE_RATE = 16000;
    private static final int CHUNK_BYTES = 3200; // 100 ms of 16-bit mono
    private static final int REQUEST_MIC = 1;
    private static final String FIXTURE = "public-jfk.pcm";
    private static final String FIXTURE_EXPECTED = "and so my fellow Americans ask not what your country can do "
            + "for you ask what you can do for your country";

    private final Handler ui = new Handler(Looper.getMainLooper());

    private Button startStop;
    private Button selfTest;
    private TextView status;
    private TextView text;

    private Thread worker;
    private volatile boolean recording;
    private volatile boolean destroyed;
    private volatile Gtscribe.Session session;
    /** A partial result is on screen that no final result has confirmed yet. */
    private volatile boolean unconfirmed;
    /** Punctuation for the microphone session's partials, settling instead of flickering. */
    private volatile Gtscribe.LivePunctuation punctuation;

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        int pad = dp(16);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setPadding(pad, pad, pad, pad);
        root.setFitsSystemWindows(true);

        startStop = new Button(this);
        startStop.setText("Start");
        startStop.setOnClickListener(v -> onStartStop());
        root.addView(startStop, matchWidth());

        selfTest = new Button(this);
        selfTest.setText("Test with built-in recording");
        selfTest.setOnClickListener(v -> runSelfTest());
        root.addView(selfTest, matchWidth());

        status = new TextView(this);
        status.setPadding(0, pad / 2, 0, pad / 2);
        root.addView(status, matchWidth());

        text = new TextView(this);
        text.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
        text.setTextIsSelectable(false);
        ScrollView scroll = new ScrollView(this);
        scroll.setFocusable(false);
        scroll.addView(text);
        root.addView(scroll, new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));

        setContentView(root);
        startStop.requestFocus();

        try {
            status.setText("gtscribe " + Gtscribe.version());
        } catch (UnsatisfiedLinkError e) {
            status.setText("native library missing: " + e.getMessage());
            startStop.setEnabled(false);
            selfTest.setEnabled(false);
            Log.e(TAG, "Self-test error: native library missing: " + e.getMessage());
            return;
        }
        // adb shell am start -n dev.alltech.gtscribe.sample/.MainActivity --ez selftest true
        if (getIntent().getBooleanExtra("selftest", false)) {
            runSelfTest();
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (startStop.isEnabled()) {
            preconnect();
        }
    }

    /**
     * Open the next session's connections now, off the main thread, so that
     * Start sends audio at once. Optional: a session connects by itself if
     * these are gone (closed, or older than 20 s) or failed to open.
     */
    private void preconnect() {
        Thread t = new Thread(() -> {
            try {
                Gtscribe.preconnect(null);
            } catch (GtscribeException | UnsatisfiedLinkError e) {
                Log.d(TAG, "preconnect: " + e.getMessage());
            }
        }, "gtscribe-preconnect");
        t.setDaemon(true);
        t.start();
    }

    @Override
    protected void onDestroy() {
        destroyed = true;
        recording = false;
        Gtscribe.Session s = session;
        if (s != null) {
            s.cancel(); // safe from any thread, also while the worker is in write or finish
        }
        super.onDestroy();
    }

    // ---- live microphone ----

    private void onStartStop() {
        if (recording) {
            recording = false; // the worker stops reading and calls finish()
            startStop.setEnabled(false);
            status.setText("Finishing...");
            return;
        }
        if (worker != null) {
            return;
        }
        if (Build.VERSION.SDK_INT >= 23
                && checkSelfPermission(Manifest.permission.RECORD_AUDIO) != PackageManager.PERMISSION_GRANTED) {
            requestPermissions(new String[] {Manifest.permission.RECORD_AUDIO}, REQUEST_MIC);
            return;
        }
        startRecording();
    }

    @Override
    public void onRequestPermissionsResult(int requestCode, String[] permissions, int[] results) {
        if (requestCode != REQUEST_MIC) {
            return;
        }
        if (results.length > 0 && results[0] == PackageManager.PERMISSION_GRANTED) {
            startRecording();
        } else {
            status.setText("Microphone permission denied");
        }
    }

    private void startRecording() {
        int min = AudioRecord.getMinBufferSize(SAMPLE_RATE, AudioFormat.CHANNEL_IN_MONO,
                AudioFormat.ENCODING_PCM_16BIT);
        if (min <= 0) {
            status.setText("16 kHz mono recording is not supported here");
            return;
        }
        AudioRecord rec;
        try {
            rec = new AudioRecord(MediaRecorder.AudioSource.VOICE_RECOGNITION, SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_MONO, AudioFormat.ENCODING_PCM_16BIT, Math.max(min, CHUNK_BYTES * 4));
        } catch (RuntimeException e) {
            status.setText("Cannot open the microphone: " + e.getMessage());
            return;
        }
        if (rec.getState() != AudioRecord.STATE_INITIALIZED) {
            rec.release();
            status.setText("Cannot open the microphone");
            return;
        }

        recording = true;
        startStop.setText("Stop");
        selfTest.setEnabled(false);
        text.setText("");
        status.setText("Listening...");
        worker = new Thread(() -> record(rec), "gtscribe-mic");
        worker.start();
    }

    /** Worker thread: microphone -> session -> final text. */
    private void record(AudioRecord rec) {
        unconfirmed = false;
        try (Gtscribe.LivePunctuation live = new Gtscribe.LivePunctuation();
                Gtscribe.Session s = new Gtscribe.Session(this::showPartial)) {
            punctuation = live;
            session = s;
            if (destroyed) {
                s.cancel();
            }
            rec.startRecording();
            byte[] buf = new byte[CHUNK_BYTES];
            while (recording) {
                int n = rec.read(buf, 0, buf.length);
                if (n < 0) {
                    throw new IOException("AudioRecord.read returned " + n);
                }
                if (n > 0) {
                    s.write(buf, 0, n);
                    // Pauses in the speech help place sentence ends and commas.
                    live.audio(buf, 0, n);
                }
            }
            rec.stop();
            String raw = s.finish();
            String result = raw.isEmpty() ? "(nothing recognized)" : live.finish(raw);
            unconfirmed = false;
            post(() -> {
                text.setText(result);
                status.setText("Done");
            });
        } catch (GtscribeException e) {
            // A partial already on screen stays: it is what the speaker saw,
            // but no final result confirmed it.
            String msg = (e.isCancelled() ? "Cancelled" : "Error " + e.getCode() + ": " + e.getMessage())
                    + (unconfirmed ? " (the text shown is unconfirmed)" : "");
            post(() -> status.setText(msg));
        } catch (IOException | RuntimeException e) {
            post(() -> status.setText("Error: " + e.getMessage()));
        } finally {
            session = null;
            punctuation = null;
            recording = false;
            rec.release();
            post(this::idle);
        }
    }

    // ---- self-test on the bundled recording ----

    private void runSelfTest() {
        if (worker != null) {
            return;
        }
        byte[] pcm;
        try {
            pcm = readAsset(FIXTURE);
        } catch (IOException e) {
            status.setText("Cannot read asset " + FIXTURE + ": " + e.getMessage());
            return;
        }
        startStop.setEnabled(false);
        selfTest.setEnabled(false);
        text.setText("");
        status.setText("Self-test: sending " + pcm.length + " bytes (" + pcm.length / 32000.0 + " s)...");
        worker = new Thread(() -> {
            long t0 = System.nanoTime();
            try {
                String raw = Gtscribe.recognize(pcm, false, 60, null, this::showPartial);
                long ms = (System.nanoTime() - t0) / 1_000_000L;
                String formatted = Gtscribe.format(raw, Gtscribe.FORMAT_AUTO, true);
                boolean pass = FIXTURE_EXPECTED.equals(raw);
                Log.i(TAG, "Self-test " + (pass ? "PASSED" : "FAILED") + " in " + ms + " ms: " + formatted);
                post(() -> {
                    text.setText(formatted);
                    status.setText("Self-test " + (pass ? "PASSED" : "FAILED: unexpected text") + " in " + ms + " ms");
                });
            } catch (GtscribeException e) {
                Log.e(TAG, "Self-test error " + e.getCode() + ": " + e.getMessage());
                post(() -> status.setText("Self-test error " + e.getCode() + ": " + e.getMessage()));
            } finally {
                post(this::idle);
            }
        }, "gtscribe-selftest");
        worker.start();
    }

    private byte[] readAsset(String name) throws IOException {
        try (InputStream in = getAssets().open(name)) {
            ByteArrayOutputStream out = new ByteArrayOutputStream(400_000);
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) {
                out.write(buf, 0, n);
            }
            return out.toByteArray();
        }
    }

    // ---- helpers ----

    /** Called on a native thread; each partial replaces the previous one. */
    private void showPartial(String partial) {
        if (destroyed) {
            // Throwing from the listener aborts the recognition (code CALLBACK).
            throw new IllegalStateException("activity destroyed");
        }
        unconfirmed = true;
        Gtscribe.LivePunctuation live = punctuation;
        String shown = partial;
        if (live != null) {
            try {
                // Pauses are matched to the words by how far into the audio
                // this result reaches, so a slow network does not misplace
                // them. (The session is not known yet for a result that
                // arrives while it is being opened.)
                Gtscribe.Session current = session;
                shown = current != null ? live.partial(partial, current.audioSeconds()) : live.partial(partial);
            } catch (GtscribeException e) {
                // Show the raw words rather than nothing.
            }
        }
        String text = shown;
        post(() -> this.text.setText(text));
    }

    private void idle() {
        worker = null;
        startStop.setText("Start");
        startStop.setEnabled(true);
        selfTest.setEnabled(true);
        preconnect(); // ready for the next press of Start
        if (getCurrentFocus() == null) {
            startStop.requestFocus();
        }
    }

    private void post(Runnable r) {
        ui.post(() -> {
            if (!destroyed) {
                r.run();
            }
        });
    }

    private int dp(int v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private static LinearLayout.LayoutParams matchWidth() {
        return new LinearLayout.LayoutParams(LinearLayout.LayoutParams.MATCH_PARENT,
                LinearLayout.LayoutParams.WRAP_CONTENT);
    }
}
