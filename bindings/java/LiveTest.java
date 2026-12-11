import dev.alltech.gtscribe.Gtscribe;
import dev.alltech.gtscribe.GtscribeException;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.ArrayList;
import java.util.Collections;
import java.util.List;

/** Live test of the Java binding. usage: LiveTest path/to/public-jfk.pcm */
public class LiveTest {
    static final String EXPECTED = "and so my fellow Americans ask not what your country can do for you ask "
            + "what you can do for your country";
    static int failures = 0;

    static void check(boolean ok, String what) {
        System.out.println((ok ? "ok   " : "FAIL ") + what);
        if (!ok) failures++;
    }

    static int codeOf(ThrowingRunnable r) {
        try {
            r.run();
            return 0;
        } catch (GtscribeException e) {
            return e.getCode();
        } catch (Exception e) {
            return -1;
        }
    }

    interface ThrowingRunnable {
        void run() throws Exception;
    }

    public static void main(String[] args) throws Exception {
        byte[] pcm = Files.readAllBytes(Paths.get(args[0]));
        System.out.println("gtscribe " + Gtscribe.version() + ", " + pcm.length + " PCM bytes");

        List<String> partials = Collections.synchronizedList(new ArrayList<>());
        String text = Gtscribe.recognize(pcm, false, 60, null, partials::add);
        check(EXPECTED.equals(text), "one-shot transcript");
        check(partials.size() > 5 && EXPECTED.equals(partials.get(partials.size() - 1)), "one-shot partials");

        // The same audio as a stereo WAV file in memory: converted, same text.
        java.nio.ByteBuffer wav = java.nio.ByteBuffer.allocate(44 + pcm.length * 2).order(java.nio.ByteOrder.LITTLE_ENDIAN);
        wav.put("RIFF".getBytes()).putInt(0).put("WAVEfmt ".getBytes()).putInt(16).putShort((short) 1).putShort((short) 2)
            .putInt(16000).putInt(64000).putShort((short) 4).putShort((short) 16).put("data".getBytes()).putInt(pcm.length * 2);
        for (int i = 0; i + 1 < pcm.length; i += 2) {
            wav.put(pcm[i]).put(pcm[i + 1]).put(pcm[i]).put(pcm[i + 1]);
        }
        check(EXPECTED.equals(Gtscribe.recognize(wav.array(), false, 60, null, null)), "WAV buffer (stereo) transcript");

        long p0 = System.nanoTime();
        Gtscribe.preconnect(null);
        long preconnectMs = (System.nanoTime() - p0) / 1_000_000L;
        check(EXPECTED.equals(Gtscribe.recognize(pcm, null)), "transcript after preconnect (opening took " + preconnectMs + " ms)");
        check(codeOf(() -> Gtscribe.preconnect("socks5://nope")) == GtscribeException.PROXY, "preconnect with a bad proxy");

        partials.clear();
        try (Gtscribe.Session s = new Gtscribe.Session(60, null, partials::add)) {
            long start = System.nanoTime();
            for (int off = 0; off < pcm.length; off += 3200) {
                long due = start + off / 32L * 1_000_000L;
                long wait = (due - System.nanoTime()) / 1_000_000L;
                if (wait > 0) Thread.sleep(wait);
                s.write(pcm, off, Math.min(3200, pcm.length - off));
            }
            check(EXPECTED.equals(s.finish()), "real-time session transcript");
            check(partials.size() > 5, "session partials");
            check(codeOf(s::finish) == GtscribeException.ARGUMENT, "second finish rejected");
        }

        long t0 = System.nanoTime();
        check(codeOf(() -> Gtscribe.recognize(pcm, true, 2, null, null)) == GtscribeException.TIMEOUT, "deadline");
        check((System.nanoTime() - t0) < 4_000_000_000L, "deadline returned promptly");

        // The whole recording, unpaced: Google needs about 2.5 s to answer it,
        // so a cancel 100 ms into finish() always lands while finish() waits.
        // (With 2 s of audio and a 500 ms delay, a fast direct connection got
        // the final result before the cancel, as on the Windows runner.)
        Gtscribe.Session c = new Gtscribe.Session(60, null, null);
        c.write(pcm);
        new Thread(() -> {
            try { Thread.sleep(100); } catch (InterruptedException e) { }
            c.cancel();
        }).start();
        t0 = System.nanoTime();
        int cancelCode = codeOf(c::finish);
        long cancelMs = (System.nanoTime() - t0) / 1_000_000L;
        check(cancelCode == GtscribeException.CANCELLED,
                "cancel from another thread during finish (code " + cancelCode + ", " + cancelMs + " ms)");
        check(cancelMs < 3_000, "cancel returned promptly");
        c.close();
        c.close();
        check(codeOf(() -> c.write(pcm, 0, 2)) == GtscribeException.ARGUMENT, "write after close rejected");

        check(codeOf(() -> Gtscribe.recognize(pcm, false, 60, null, p -> { throw new IllegalStateException("listener bug"); }))
                == GtscribeException.CALLBACK, "listener exception aborts the session");
        check(EXPECTED.equals(Gtscribe.recognize(pcm, null)), "still works after a listener exception");

        check(codeOf(() -> Gtscribe.recognize(new byte[3], null)) == GtscribeException.PROTOCOL, "odd PCM");
        check(codeOf(() -> Gtscribe.recognize(null, null)) == GtscribeException.ARGUMENT, "null PCM");
        check(codeOf(() -> Gtscribe.recognize(new byte[2], false, 0, "socks5://nope", null)) == GtscribeException.PROXY, "bad proxy");
        check(codeOf(() -> Gtscribe.recognize(new byte[2], false, -1, null, null)) == GtscribeException.ARGUMENT, "negative timeout");
        try (Gtscribe.Session s = new Gtscribe.Session(null)) {
            check(codeOf(() -> s.write(pcm, 10, pcm.length)) == GtscribeException.ARGUMENT, "offset/length out of range");
            s.cancel();
        }
        check("".equals(Gtscribe.recognize(new byte[64000], true, 60, null, null)), "silence gives empty text");

        try (Gtscribe.Session s = new Gtscribe.Session(60, null, null)) {
            check(codeOf(() -> s.detectEndOfSpeech(0.05)) == GtscribeException.ARGUMENT, "too short a quiet time rejected");
            s.detectEndOfSpeech(2.0);
            byte[] silence = new byte[3200];
            int chunks = 0;
            for (int off = 0; chunks < 600 && !s.speechEnded(); off += 3200, chunks++) {
                if (off < pcm.length) s.write(pcm, off, Math.min(3200, pcm.length - off));
                else s.write(silence);
            }
            check(chunks >= 115 && chunks <= 135, "speech end detected two seconds after the recording (" + chunks + " chunks)");
            check(EXPECTED.equals(s.finish()), "transcript after automatic stop");
            check(!s.speechEnded(), "finished session reports false");
        }
        check(Gtscribe.recognize(pcm, false, 60, null, "en_GB", null).contains("for your country"), "locale en_GB accepted");
        try (Gtscribe.Session s = new Gtscribe.Session(60, null, "en_AU", null)) {
            s.write(pcm);
            check(s.finish().contains("for your country"), "session with locale");
        }
        String fullProfile = "# the built-in profile, written out\n"
                + "locale = en_US\nclient = voice-access\nos = Android\ndevice = E4810 dictation test\n"
                + "model = E4810\napplication = com.google.android.apps.accessibility.voiceaccess\n"
                + "settings = 3:5 5:1 7:0 13:0 20:1 21:1\n"
                + "up_path = /m/voice-search/up\ndown_path = /m/voice-search/down\n";
        check(EXPECTED.equals(Gtscribe.recognize(pcm, false, 60, null, null, fullProfile, null)),
                "profile written out in full");
        try (Gtscribe.Session s = new Gtscribe.Session(60, null, null, fullProfile, null)) {
            s.write(pcm);
            check(EXPECTED.equals(s.finish()), "session with a profile");
        }
        int wrongPath = codeOf(() -> Gtscribe.recognize(pcm, false, 60, null, null,
                "up_path = /m/voice-search/no-such-path", null));
        System.out.println("     wrong upload path: code " + wrongPath);
        check(wrongPath != 0 && wrongPath != -1, "profile paths are used");
        check(EXPECTED.equals(Gtscribe.recognize(pcm, false, 60, null, null,
                "up_path = /m/voice-search/no-such-path\n---\n", null)), "fallback profile used after a rejected one");
        check(codeOf(() -> Gtscribe.recognize(pcm, false, 60, null, null, "colour = blue", null))
                == GtscribeException.ARGUMENT, "invalid profile rejected");
        check(codeOf(() -> new Gtscribe.Session(60, null, null, "up_path = no-slash", null).close())
                == GtscribeException.ARGUMENT, "invalid profile rejected by session");
        check("Hello I am here. Is it ok".equals(Gtscribe.format("hello i am here. is it ok", Gtscribe.FORMAT_SENTENCES, true)), "format sentences");
        check("Hello, world.".equals(Gtscribe.format("hello comma world period", Gtscribe.FORMAT_COMMANDS, true)), "format commands");
        check("What time is it? I think we should leave now.".equals(
                Gtscribe.format("what time is it i think we should leave now", Gtscribe.FORMAT_AUTO, true)), "automatic punctuation");
        check("They were late and I have gone home.".equals(
                Gtscribe.format("they was late and i have went home", Gtscribe.FORMAT_AUTO_GRAMMAR, true)), "grammar correction");
        check("So, we sold it.".equals(Gtscribe.clean("So, you know, we we sold it.")), "cleanup");
        // Escapes, not literal characters: javac on Windows reads sources in the
        // ANSI code page unless told otherwise, which broke this check there.
        check("\u00dcn\u00efcode \ud83d\ude42 ok".equals(
                Gtscribe.format("\u00fcn\u00efcode \ud83d\ude42 ok", Gtscribe.FORMAT_SENTENCES, true)),
                "format keeps non-ASCII text");
        check(codeOf(() -> Gtscribe.format(null, 0, true)) == GtscribeException.ARGUMENT, "format null");
        {
            final Gtscribe.Session[] holder = new Gtscribe.Session[1];
            final int[] seen = new int[4]; // partials, most settled, beyond the words, open tail
            holder[0] = new Gtscribe.Session(60, null, partial -> {
                int settled = holder[0].settledWords();
                int words = partial.trim().isEmpty() ? 0 : partial.trim().split("\\s+").length;
                seen[0]++;
                seen[1] = Math.max(seen[1], settled);
                if (settled > words) seen[2]++;
                if (settled < words) seen[3]++;
            });
            check(holder[0].settledWords() == 0, "settled words: 0 before any partial");
            for (int off = 0; off < pcm.length; off += 3200) {
                holder[0].write(pcm, off, Math.min(3200, pcm.length - off));
            }
            holder[0].finish();
            check(seen[0] > 5 && seen[1] >= 7 && seen[2] == 0 && seen[3] > 0,
                    "settled words: grow with the partials, never beyond them, tail left open (" + seen[0] + " partials, up to "
                            + seen[1] + ")");
            holder[0].close();
            check(holder[0].settledWords() == 0, "settled words: 0 after close");
        }
        String details = Gtscribe.recognizeDetails(pcm, false, 60, null, null, null, null);
        check(details.startsWith("{\"text\": \"and so my fellow Americans ask not"), "details: text first");
        check(details.contains("\"confidence\": 0.") && details.contains("\"segments\": [{\"start_s\": 0.")
                && details.contains("\"alternatives\": [{\"text\": \""), "details: confidence, segment times and other readings");
        try (Gtscribe.Session d = new Gtscribe.Session(null)) {
            d.write(pcm, 0, pcm.length);
            String json = d.finishDetails();
            check(json.contains("\"segments\": [{") && json.contains("for your country\""), "details: session finish");
        }
        Gtscribe.LivePunctuation live = new Gtscribe.LivePunctuation();
        {
            String[] words = "what time is it i think we should leave now".split(" ");
            String shown = "";
            boolean trailingMark = false;
            for (int n = 1; n <= words.length; n++) {
                shown = live.partial(String.join(" ", java.util.Arrays.copyOf(words, n)));
                trailingMark |= shown.endsWith(".") || shown.endsWith("?") || shown.endsWith(",");
            }
            check("What time is it? I think we should leave now".equals(shown) && !trailingMark, "live punctuation of partials");
            check("What time is it? I think we should leave now.".equals(live.finish(String.join(" ", words))),
                    "live punctuation final");
            check(codeOf(() -> live.partial(null)) == GtscribeException.ARGUMENT, "live punctuation null");
            // A pause in the audio after "americans" puts a comma there.
            byte[] speech = new byte[32000];
            for (int i = 0; i < speech.length; i += 2) {
                short v = (short) ((i / 40) % 2 == 0 ? -8000 : 8000);
                speech[i] = (byte) v;
                speech[i + 1] = (byte) (v >> 8);
            }
            live.partial("and so my fellow americans");
            live.audio(speech, 0, speech.length);
            live.audio(new byte[19200], 0, 19200);
            live.audio(speech, 0, 6400);
            String paused = live.finish("and so my fellow americans ask not what your country can do for you ask what you can do for your country");
            check(paused.contains("Americans, ask not") || paused.contains("Americans. Ask not"),
                    "live punctuation puts a mark at a pause in the audio (" + paused + ")");
            live.partial("and so my fellow americans");
            check(live.finish("and so my fellow americans ask not what your country can do for you ask what you can do for your country").contains("Americans ask not"),
                    "no mark there without the pause");
            check(codeOf(() -> live.audio(null, 0, 4)) == GtscribeException.ARGUMENT, "live audio null");
            // By position: the audio is all known before any words, as
            // when a recording is uploaded.
            live.audio(speech, 0, speech.length);
            live.audio(new byte[19200], 0, 19200);
            live.audio(speech, 0, 6400);
            live.partial("and so my fellow americans", 0.9);
            live.partial("and so my fellow americans ask not what your", 2.5);
            check(live.finish("and so my fellow americans ask not what your country can do for you ask what you can do for your country").contains("Americans, ask not"),
                    "pause placed by its position in the audio");
            // Live: the whole recording written at once, its pauses still found.
            live.audio(pcm, 0, pcm.length);
            final Gtscribe.Session[] holder = new Gtscribe.Session[1];
            final double[] reach = new double[1];
            try (Gtscribe.Session s = new Gtscribe.Session(p -> {
                Gtscribe.Session current = holder[0];
                if (current == null) return;
                try {
                    double at = current.audioSeconds();
                    reach[0] = Math.max(reach[0], at);
                    live.partial(p, at);
                } catch (GtscribeException e) {
                    throw new RuntimeException(e);
                }
            })) {
                holder[0] = s;
                s.write(pcm, 0, pcm.length);
                String placed = live.finish(s.finish());
                check(placed.contains("Americans, ask not") || placed.contains("Americans. Ask not"),
                        "recording sent at once keeps the mark its pause gives (" + placed + ")");
                check(reach[0] > 5 && reach[0] < 12, "partials say how far into the audio they reach (" + reach[0] + " s)");
                holder[0] = null;
            }
            live.close();
            live.close();
            check(codeOf(() -> live.partial("x")) == GtscribeException.ARGUMENT, "live punctuation after close");
            check(codeOf(() -> live.audio(new byte[4], 0, 4)) == GtscribeException.ARGUMENT, "live audio after close");
        }
        check(codeOf(() -> Gtscribe.format("x", 99, true)) == GtscribeException.ARGUMENT, "format bad mode");
        check(Gtscribe.format("i bambini e i genitori", Gtscribe.FORMAT_SENTENCES_OTHER_LANGUAGE, true).equals("I bambini e i genitori"),
                "sentence capitals for another language leave its word i");
        check(Gtscribe.format("istanbul", Gtscribe.FORMAT_SENTENCES_TURKISH, true).equals("\u0130stanbul"), "Turkish dotted capital");
        // Another language from its model file (no network).
        if (args.length > 1) {
            byte[] model = Files.readAllBytes(Paths.get(args[1]));
            try (Gtscribe.LivePunctuation es = new Gtscribe.LivePunctuation(model, "es_ES")) {
                es.partial("d\u00f3nde est\u00e1 la estaci\u00f3n");
                String shown = es.finish("d\u00f3nde est\u00e1 la estaci\u00f3n de tren no lo s\u00e9 creo que est\u00e1 cerca del centro");
                check(shown.startsWith("\u00bfD\u00f3nde est\u00e1 la estaci\u00f3n de tren?") && shown.endsWith("."),
                        "Spanish punctuation from a model file (" + shown + ")");
            }
            check(codeOf(() -> new Gtscribe.LivePunctuation(java.util.Arrays.copyOf(model, 16), "es_ES")) == GtscribeException.ARGUMENT,
                    "a cut-off model is refused");
            check(codeOf(() -> new Gtscribe.LivePunctuation(null, "es_ES")) == GtscribeException.ARGUMENT, "null model is refused");
            try (Gtscribe.LivePunctuation any = new Gtscribe.LivePunctuation(model, null)) {
                check(any.finish("hola").startsWith("Hola"), "a model without a locale is taken");
            }
        }

        Thread[] threads = new Thread[4];
        List<String> results = Collections.synchronizedList(new ArrayList<>());
        for (int i = 0; i < threads.length; i++) {
            threads[i] = new Thread(() -> {
                try { results.add(Gtscribe.recognize(pcm, false, 60, null, null)); } catch (Exception e) { results.add("ERR " + e); }
            });
            threads[i].start();
        }
        for (Thread t : threads) t.join();
        boolean parallelOk = results.size() == 4 && results.stream().allMatch(EXPECTED::equals);
        if (!parallelOk) System.out.println("     results: " + results);
        check(parallelOk, "4 parallel recognitions");

        System.out.println(failures == 0 ? "ALL PASSED" : "FAILED (" + failures + ")");
        System.exit(failures == 0 ? 0 : 1);
    }
}
