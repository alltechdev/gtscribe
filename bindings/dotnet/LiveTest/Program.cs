// Live check of the .NET binding: dotnet run --project bindings/dotnet/LiveTest -- <audio.pcm> [models/punct-es.bin]
// The native library must be on the library path (PATH on Windows,
// LD_LIBRARY_PATH on Linux). Sends the recording to Google.
using System;
using System.Collections.Generic;
using System.IO;
using System.Threading;
using Gtscribe;

static class Program
{
    const string Expected = "and so my fellow Americans ask not what your country can do for you ask what you can do for your country";
    static int failures;

    static void Check(bool ok, string what)
    {
        Console.WriteLine((ok ? "ok   " : "FAIL ") + what);
        if (!ok) failures++;
    }

    static int CodeOf(Action action)
    {
        try { action(); return 0; }
        catch (GtscribeException e) { return e.Code; }
    }

    static int Main(string[] args)
    {
        if (args.Length < 1 || args.Length > 2) { Console.Error.WriteLine("usage: LiveTest <audio.pcm> [models/punct-es.bin]"); return 2; }
        byte[] pcm = File.ReadAllBytes(args[0]);
        Check(!string.IsNullOrEmpty(Recognizer.Version), "version " + Recognizer.Version);

        // Offline: formatting and argument errors.
        Check(Recognizer.Format("hello there") == "Hello there", "format sentences");
        Check(Recognizer.Format("what time is it i think we should leave now", Recognizer.FormatAuto) == "What time is it? I think we should leave now.", "automatic punctuation");
        Check(Recognizer.Format("they was late and i have went home", Recognizer.FormatAutoGrammar) == "They were late and I have gone home.", "grammar correction");
        Check(Recognizer.Clean("So, you know, we we sold it.") == "So, we sold it.", "cleanup");
        Check(Recognizer.Format("ünïcode 🙂 ok").StartsWith("Ünïcode 🙂"), "format keeps non-ASCII text");
        Check(CodeOf(() => Recognizer.Recognize(pcm, new Options { TimeoutSeconds = -1 })) == 9, "negative timeout rejected");
        Check(CodeOf(() => Recognizer.Recognize(pcm, new Options { Profile = "nonsense line" })) == 9, "invalid profile rejected");
        Check(CodeOf(() => Recognizer.Recognize(pcm, new Options { Proxy = "http://127.0.0.1:9" })) != 0, "unreachable proxy fails");

        // One-shot.
        var partials = new List<string>();
        string text = Recognizer.Recognize(pcm, null, p => { lock (partials) partials.Add(p); });
        Check(text == Expected, "one-shot text");
        Check(partials.Count > 0 && Expected.StartsWith(partials[0].Split(' ')[0], StringComparison.OrdinalIgnoreCase), "partials delivered (" + partials.Count + ")");

        // The same audio as a stereo WAV file in memory: converted, same text.
        var wav = new System.IO.MemoryStream();
        using (var w = new System.IO.BinaryWriter(wav, System.Text.Encoding.ASCII, true))
        {
            w.Write("RIFF".ToCharArray()); w.Write(0); w.Write("WAVEfmt ".ToCharArray()); w.Write(16);
            w.Write((short)1); w.Write((short)2); w.Write(16000); w.Write(64000); w.Write((short)4); w.Write((short)16);
            w.Write("data".ToCharArray()); w.Write(pcm.Length * 2);
            for (int i = 0; i + 1 < pcm.Length; i += 2) { w.Write(pcm, i, 2); w.Write(pcm, i, 2); }
        }
        Check(Recognizer.Recognize(wav.ToArray()) == Expected, "WAV buffer (stereo) text");

        // The whole result as JSON.
        string details = Recognizer.RecognizeDetails(pcm);
        Check(details.StartsWith("{\"text\": \"and so my fellow Americans ask not"), "details: text first");
        Check(details.Contains("\"confidence\": 0.") && details.Contains("\"segments\": [{\"start_s\": 0.")
            && details.Contains("\"alternatives\": [{\"text\": \""), "details: confidence, segment times and other readings");
        using (var json = System.Text.Json.JsonDocument.Parse(details))
        {
            var root = json.RootElement;
            Check(root.GetProperty("text").GetString() == Expected && root.GetProperty("segments").GetArrayLength() >= 2
                && root.GetProperty("confidence").GetDouble() > 0.5, "details: valid JSON");
        }
        using (var s = new Session())
        {
            s.Write(pcm, 0, pcm.Length);
            Check(s.FinishDetails().Contains("\"segments\": [{"), "details: session finish");
        }

        // A throwing callback must not break the call.
        Check(Recognizer.Recognize(pcm, null, p => throw new InvalidOperationException("x")) == Expected, "callback exception is contained");

        // Session, written in pieces.
        Recognizer.Preconnect();
        int seen = 0;
        using (var s = new Session(p => Interlocked.Increment(ref seen)))
        {
            for (int off = 0; off < pcm.Length; off += 3200) s.Write(pcm, off, Math.Min(3200, pcm.Length - off));
            Check(s.Finish() == Expected, "session text");
            Check(seen > 0, "session partials (" + seen + ")");
            Check(CodeOf(() => s.Finish()) != 0, "second finish fails cleanly");
        }

        // Settled words, read from inside the partial callback.
        {
            Session live = null;
            int calls = 0, most = 0, beyond = 0, open = 0;
            double reach = 0;
            live = new Session(p =>
            {
                int settled = live.SettledWords;
                reach = Math.Max(reach, live.AudioSeconds);
                int words = p.Split(new[] { ' ' }, StringSplitOptions.RemoveEmptyEntries).Length;
                calls++;
                most = Math.Max(most, settled);
                if (settled > words) beyond++;
                if (settled < words) open++;
            });
            for (int off = 0; off < pcm.Length; off += 3200) live.Write(pcm, off, Math.Min(3200, pcm.Length - off));
            live.Finish();
            Check(reach > 5 && reach < 12, "partials say how far into the audio they reach (" + reach.ToString("F2") + " s)");
            Check(calls > 5 && most >= 7 && beyond == 0 && open > 0, "settled words (" + calls + " partials, up to " + most + ")");
            live.Dispose();
        }

        // Another locale.
        string british = Recognizer.Recognize(pcm, new Options { Locale = "en_GB" });
        Check(british.Length > 40, "en_GB locale: " + british);

        // Cancel from another thread while audio is still being written.
        using (var s = new Session())
        {
            var canceller = new Thread(() => { Thread.Sleep(300); s.Cancel(); });
            canceller.Start();
            int code = CodeOf(() =>
            {
                for (int off = 0; off < pcm.Length; off += 3200) { s.Write(pcm, off, Math.Min(3200, pcm.Length - off)); Thread.Sleep(100); }
                s.Finish();
            });
            canceller.Join();
            Check(code == 7, "cancel from another thread (code " + code + ")");
        }

        // End of speech: two seconds of quiet after the recording.
        using (var s = new Session())
        {
            s.DetectEndOfSpeech(2.0);
            Check(CodeOf(() => s.DetectEndOfSpeech(0.05)) == 9, "too short a quiet time rejected");
            for (int off = 0; off < pcm.Length; off += 3200) s.Write(pcm, off, Math.Min(3200, pcm.Length - off));
            byte[] quiet = new byte[3200];
            int chunks = 0;
            while (!s.SpeechEnded && chunks < 40) { s.Write(quiet, 0, quiet.Length); chunks++; }
            // The recording itself ends with most of a second of quiet.
            Check(s.SpeechEnded && chunks >= 5 && chunks <= 25, "speech end detected after two seconds of quiet (" + chunks + " more chunks)");
            Check(s.Finish() == Expected, "text after end of speech");
        }

        // Punctuation of partial results.
        const string Jfk = "and so my fellow americans ask not what your country can do for you ask what you can do for your country";
        using (var live = new LivePunctuation())
        {
            string[] words = "what time is it i think we should leave now".Split(' ');
            string shown = "";
            bool trailingMark = false;
            for (int n = 1; n <= words.Length; n++)
            {
                shown = live.Partial(string.Join(" ", words, 0, n));
                trailingMark |= shown.EndsWith(".") || shown.EndsWith("?") || shown.EndsWith(",");
            }
            Check(shown == "What time is it? I think we should leave now" && !trailingMark, "live punctuation of partials");
            Check(live.Finish(string.Join(" ", words)) == "What time is it? I think we should leave now.", "live punctuation final");
            Check(CodeOf(() => live.Partial(null)) == 9, "live punctuation null");
            // A pause in the audio after "americans" puts a comma there.
            byte[] speech = new byte[32000];
            for (int i = 0; i < speech.Length; i += 2)
            {
                short v = (short)((i / 40) % 2 == 0 ? -8000 : 8000);
                speech[i] = (byte)v;
                speech[i + 1] = (byte)(v >> 8);
            }
            live.Partial("and so my fellow americans");
            live.Audio(speech, 0, speech.Length);
            live.Audio(new byte[19200], 0, 19200);
            live.Audio(speech, 0, 6400);
            string paused = live.Finish(Jfk);
            Check(paused.Contains("Americans, ask not") || paused.Contains("Americans. Ask not"), "live punctuation puts a mark at a pause in the audio (" + paused + ")");
            live.Partial("and so my fellow americans");
            Check(live.Finish(Jfk).Contains("Americans ask not"), "no mark there without the pause");
            Check(CodeOf(() => live.Audio(null, 0, 4)) == 9, "live audio null");
            Check(CodeOf(() => live.Audio(speech, 4, speech.Length)) == 9, "live audio outside the buffer");
            // By position: the audio is all known before any words, as when
            // a recording is uploaded.
            live.Audio(speech, 0, speech.Length);
            live.Audio(new byte[19200], 0, 19200);
            live.Audio(speech, 0, 6400);
            live.Partial("and so my fellow americans", 0.9);
            live.Partial("and so my fellow americans ask not what your", 2.5);
            Check(live.Finish(Jfk).Contains("Americans, ask not"), "pause placed by its position in the audio");
        }

        // A live session with punctuated partials: the words stay the
        // recognizer's, the final text has its marks.
        using (var live = new LivePunctuation())
        {
            var shown = new List<string>();
            Session session = null;
            session = new Session(text => { lock (shown) shown.Add(live.Partial(text, session.AudioSeconds)); });
            using (session)
            {
                for (int off = 0; off < pcm.Length; off += 3200)
                {
                    int n = Math.Min(3200, pcm.Length - off);
                    live.Audio(pcm, off, n);
                    session.Write(pcm, off, n);
                    Thread.Sleep(100);
                }
                string final = live.Finish(session.Finish());
                Check(shown.Count > 3, "punctuated partials arrived (" + shown.Count + ")");
                Check(final.StartsWith("And so my fellow Americans") && final.EndsWith("for your country."), "live session, punctuated (" + final + ")");
                Check(final.Replace(",", "").Replace(".", "").ToLowerInvariant() == Expected.ToLowerInvariant(), "the words are the recognizer's");
            }
        }

        // Another language from a model file.
        Check(Recognizer.Format("i tak. i nie", Recognizer.FormatSentencesOtherLanguage) == "I tak. I nie", "sentence capitals in another language");
        Check(Recognizer.Format("istanbul. izmir", Recognizer.FormatSentencesTurkish) == "\u0130stanbul. \u0130zmir", "Turkish capitals");
        if (args.Length > 1)
        {
            byte[] model = File.ReadAllBytes(args[1]);
            using (var es = new LivePunctuation(model, "es_ES"))
            {
                es.Partial("d\u00f3nde est\u00e1 la estaci\u00f3n");
                string shown = es.Finish("d\u00f3nde est\u00e1 la estaci\u00f3n de tren no lo s\u00e9 creo que est\u00e1 cerca del centro");
                Check(shown.StartsWith("\u00bfD\u00f3nde est\u00e1 la estaci\u00f3n de tren?") && shown.EndsWith("."), "Spanish punctuation from a model file (" + shown + ")");
            }
            byte[] cut = new byte[16];
            Array.Copy(model, cut, 16);
            Check(CodeOf(() => new LivePunctuation(cut, "es_ES")) == 9, "a cut-off model is refused");
            Check(CodeOf(() => new LivePunctuation(null, "es_ES")) == 9, "null model is refused");
            using (var any = new LivePunctuation(model, null))
            {
                Check(any.Finish("hola").StartsWith("Hola"), "a model without a locale is taken");
            }
        }
        var gone = new LivePunctuation();
        gone.Dispose();
        gone.Dispose();
        bool liveDisposed = false;
        try { gone.Partial("hello"); } catch (ObjectDisposedException) { liveDisposed = true; }
        Check(liveDisposed, "live punctuation: use after dispose");

        // Use after dispose.
        var closed = new Session();
        closed.Dispose();
        closed.Dispose();
        bool disposed = false;
        try { closed.Write(pcm, 0, 2); } catch (ObjectDisposedException) { disposed = true; }
        Check(disposed, "use after dispose");

        Console.WriteLine(failures == 0 ? "ALL PASSED" : "FAILED (" + failures + ")");
        return failures == 0 ? 0 : 1;
    }
}
