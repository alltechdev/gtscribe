// .NET binding over the C library (gtscribe.dll / libgtscribe.so).
// Put the native library next to the application or on the library path.
using System;
using System.Runtime.InteropServices;
using System.Text;

namespace Gtscribe
{
    /// <summary>A failed call; <see cref="Code"/> is the GTS_ERR_* value from gtscribe.h (-1: a session that could not start).</summary>
    public sealed class GtscribeException : Exception
    {
        public int Code { get; }

        public GtscribeException(int code, string message) : base(message)
        {
            Code = code;
        }
    }

    /// <summary>Session settings; the defaults match gts_options_default().</summary>
    public sealed class Options
    {
        /// <summary>Overall deadline in seconds; 0 = none.</summary>
        public double TimeoutSeconds { get; set; }

        /// <summary>null: HTTPS_PROXY from the environment; "": direct; else an HTTP CONNECT proxy URL.</summary>
        public string Proxy { get; set; }

        /// <summary>Recognition locale such as "en_GB"; null = en_US.</summary>
        public string Locale { get; set; }

        /// <summary>Request profile text (see docs/api-drift.md); null = built in.</summary>
        public string Profile { get; set; }

        /// <summary>Silence after the last audio in seconds; 0 = default (0.5), negative = none.</summary>
        public double TrailingSilenceSeconds { get; set; }
    }

    public static class Recognizer
    {
        public const int FormatSentences = 0;
        public const int FormatCommands = 1;
        public const int FormatAuto = 2;
        public const int FormatAutoGrammar = 3;

        public static string Version => Marshal.PtrToStringAnsi(Native.gts_version());

        /// <summary>Recognize a whole recording: 16 kHz mono 16-bit little-endian PCM, or the
        /// contents of a WAV file of any usual kind, which is converted. Sessions take raw PCM only.</summary>
        public static string Recognize(byte[] pcm, Options options = null, Action<string> onPartial = null, bool paced = false)
        {
            if (pcm == null) throw new ArgumentNullException(nameof(pcm));
            using (var native = new NativeOptions(options))
            {
                Native.PartialCallback callback = Native.Wrap(onPartial);
                int code = Native.gts_recognize(pcm, (UIntPtr)pcm.Length, paced ? 1 : 0, ref native.Value, callback, IntPtr.Zero, out IntPtr text, out IntPtr error);
                GC.KeepAlive(callback);
                return Native.Result(code, text, error);
            }
        }

        /// <summary>
        /// As Recognize, returning the whole result as a JSON object: text, confidence (0 to 1),
        /// channel, and segments (start_s, end_s, confidence, text, alternatives). A segment is one
        /// stretch of speech between pauses. System.Text.Json reads it.
        /// </summary>
        public static string RecognizeDetails(byte[] pcm, Options options = null, Action<string> onPartial = null, bool paced = false)
        {
            if (pcm == null) throw new ArgumentNullException(nameof(pcm));
            using (var native = new NativeOptions(options))
            {
                Native.PartialCallback callback = Native.Wrap(onPartial);
                int code = Native.gts_recognize_details(pcm, (UIntPtr)pcm.Length, paced ? 1 : 0, ref native.Value, callback, IntPtr.Zero, out IntPtr json, out IntPtr error);
                GC.KeepAlive(callback);
                return Native.Result(code, json, error);
            }
        }

        /// <summary>Open the connections ahead of the next session (for example when the microphone button is pressed).</summary>
        public static void Preconnect(Options options = null)
        {
            using (var native = new NativeOptions(options))
            {
                int code = Native.gts_preconnect(ref native.Value, out IntPtr error);
                Native.Check(code, error);
            }
        }

        /// <summary>Capitalize, punctuate or (mode 3) also fix grammar in recognized text.</summary>
        public static string Format(string text, int mode = FormatSentences, bool sentenceStart = true)
        {
            if (text == null) throw new ArgumentNullException(nameof(text));
            IntPtr input = Native.Utf8(text);
            try
            {
                IntPtr output = Native.gts_format(input, mode, sentenceStart ? 1 : 0);
                if (output == IntPtr.Zero) throw new GtscribeException(9, "text could not be formatted");
                return Native.TakeString(output);
            }
            finally
            {
                Marshal.FreeHGlobal(input);
            }
        }
    }

    /// <summary>A live session: write audio as it is captured, then Finish or Cancel.</summary>
    public sealed class Session : IDisposable
    {
        private IntPtr handle;
        private readonly Native.PartialCallback callback;
        private readonly object gate = new object();

        public Session(Action<string> onPartial = null, Options options = null)
        {
            callback = Native.Wrap(onPartial);
            using (var native = new NativeOptions(options))
            {
                handle = Native.gts_session_start(ref native.Value, callback, IntPtr.Zero, out IntPtr error);
                // A session that cannot start reports a message but no code.
                if (handle == IntPtr.Zero) throw new GtscribeException(-1, Native.TakeString(error) ?? "session could not start");
            }
        }

        private IntPtr Handle()
        {
            if (handle == IntPtr.Zero) throw new ObjectDisposedException(nameof(Session));
            return handle;
        }

        /// <summary>Queue PCM; blocks while the queue is full.</summary>
        public void Write(byte[] pcm, int offset, int count)
        {
            if (pcm == null) throw new ArgumentNullException(nameof(pcm));
            if (offset < 0 || count < 0 || offset > pcm.Length - count) throw new ArgumentOutOfRangeException(nameof(count));
            lock (gate)
            {
                var pin = GCHandle.Alloc(pcm, GCHandleType.Pinned);
                try
                {
                    int code = Native.gts_session_write(Handle(), pin.AddrOfPinnedObject() + offset, (UIntPtr)count, out IntPtr error);
                    Native.Check(code, error);
                }
                finally
                {
                    pin.Free();
                }
            }
        }

        /// <summary>Stop by itself once speech is followed by this much quiet; see SpeechEnded.</summary>
        public void DetectEndOfSpeech(double quietSeconds)
        {
            lock (gate)
            {
                if (Native.gts_session_detect_end_of_speech(Handle(), quietSeconds) != 0)
                    throw new GtscribeException(9, "quietSeconds must be at least 0.2");
            }
        }

        public bool SpeechEnded
        {
            get
            {
                lock (gate) return Native.gts_session_speech_ended(Handle()) == 1;
            }
        }

        /// <summary>
        /// How many words at the start of the latest partial result the service marks as settled:
        /// they rarely change again, the words after them often do. Meant to be read from the
        /// partial callback (it takes no lock, so it also works while Finish waits).
        /// </summary>
        public int SettledWords
        {
            get
            {
                IntPtr h = handle;
                return h == IntPtr.Zero ? 0 : Math.Max(0, Native.gts_session_settled_words(h));
            }
        }

        /// <summary>
        /// How far into the audio, in seconds, the latest partial result reaches. Meant to be
        /// read from the partial callback.
        /// </summary>
        public double AudioSeconds
        {
            get
            {
                IntPtr h = handle;
                return h == IntPtr.Zero ? 0 : Math.Max(0, Native.gts_session_audio_seconds(h));
            }
        }

        /// <summary>Send the end marker and wait for the final text.</summary>
        public string Finish()
        {
            lock (gate)
            {
                int code = Native.gts_session_finish(Handle(), out IntPtr text, out IntPtr error);
                return Native.Result(code, text, error);
            }
        }

        /// <summary>As Finish, returning the whole result as JSON (see Recognizer.RecognizeDetails).</summary>
        public string FinishDetails()
        {
            lock (gate)
            {
                int code = Native.gts_session_finish_details(Handle(), out IntPtr json, out IntPtr error);
                return Native.Result(code, json, error);
            }
        }

        /// <summary>Stop now; may be called from any thread, also while Finish waits.</summary>
        public void Cancel()
        {
            IntPtr h = handle;
            if (h != IntPtr.Zero) Native.gts_session_cancel(h);
        }

        public void Dispose()
        {
            Cancel();
            lock (gate)
            {
                if (handle != IntPtr.Zero)
                {
                    Native.gts_session_free(handle);
                    handle = IntPtr.Zero;
                }
            }
            GC.KeepAlive(callback);
        }
    }

    internal sealed class NativeOptions : IDisposable
    {
        public Native.GtsOptions Value;

        public NativeOptions(Options options)
        {
            Value = Native.gts_options_default();
            if (options == null) return;
            Value.timeout_seconds = options.TimeoutSeconds;
            Value.trailing_silence_seconds = options.TrailingSilenceSeconds;
            Value.proxy = Native.Utf8(options.Proxy);
            Value.locale = Native.Utf8(options.Locale);
            Value.profile = Native.Utf8(options.Profile);
        }

        public void Dispose()
        {
            Marshal.FreeHGlobal(Value.proxy);
            Marshal.FreeHGlobal(Value.locale);
            Marshal.FreeHGlobal(Value.profile);
        }
    }

    internal static class Native
    {
        private const string Library = "gtscribe";

        [StructLayout(LayoutKind.Sequential)]
        public struct GtsOptions
        {
            public double timeout_seconds;
            public IntPtr proxy;
            public IntPtr locale;
            public IntPtr profile;
            public double trailing_silence_seconds;
        }

        [UnmanagedFunctionPointer(CallingConvention.Cdecl)]
        public delegate void PartialCallback(IntPtr text, IntPtr user);

        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern GtsOptions gts_options_default();
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern IntPtr gts_version();
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_recognize(byte[] pcm, UIntPtr len, int paced, ref GtsOptions options, PartialCallback onPartial, IntPtr user, out IntPtr text, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_recognize_details(byte[] pcm, UIntPtr len, int paced, ref GtsOptions options, PartialCallback onPartial, IntPtr user, out IntPtr json, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_finish_details(IntPtr session, out IntPtr json, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_preconnect(ref GtsOptions options, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern IntPtr gts_session_start(ref GtsOptions options, PartialCallback onPartial, IntPtr user, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_write(IntPtr session, IntPtr pcm, UIntPtr len, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_detect_end_of_speech(IntPtr session, double quietSeconds);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_speech_ended(IntPtr session);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_settled_words(IntPtr session);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern double gts_session_audio_seconds(IntPtr session);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern int gts_session_finish(IntPtr session, out IntPtr text, out IntPtr error);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern void gts_session_cancel(IntPtr session);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern void gts_session_free(IntPtr session);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern IntPtr gts_format(IntPtr text, int mode, int sentenceStart);
        [DllImport(Library, CallingConvention = CallingConvention.Cdecl)] public static extern void gts_string_free(IntPtr s);

        /// <summary>A NUL-terminated UTF-8 copy (release with Marshal.FreeHGlobal); null gives a null pointer.</summary>
        public static IntPtr Utf8(string s)
        {
            if (s == null) return IntPtr.Zero;
            byte[] bytes = Encoding.UTF8.GetBytes(s);
            IntPtr p = Marshal.AllocHGlobal(bytes.Length + 1);
            Marshal.Copy(bytes, 0, p, bytes.Length);
            Marshal.WriteByte(p, bytes.Length, 0);
            return p;
        }

        public static string ReadUtf8(IntPtr p)
        {
            if (p == IntPtr.Zero) return null;
            int n = 0;
            while (Marshal.ReadByte(p, n) != 0) n++;
            byte[] bytes = new byte[n];
            Marshal.Copy(p, bytes, 0, n);
            return Encoding.UTF8.GetString(bytes);
        }

        /// <summary>Read a string the library allocated and release it.</summary>
        public static string TakeString(IntPtr p)
        {
            string s = ReadUtf8(p);
            if (p != IntPtr.Zero) gts_string_free(p);
            return s;
        }

        public static PartialCallback Wrap(Action<string> onPartial)
        {
            if (onPartial == null) return null;
            return (text, user) =>
            {
                // An exception must not cross into native code.
                try { onPartial(ReadUtf8(text)); } catch { }
            };
        }

        public static void Check(int code, IntPtr error)
        {
            string message = TakeString(error);
            Check(code, message);
        }

        public static void Check(int code, string message)
        {
            if (code != 0) throw new GtscribeException(code, message ?? "error " + code);
        }

        public static string Result(int code, IntPtr text, IntPtr error)
        {
            string result = TakeString(text);
            Check(code, error);
            return result ?? "";
        }
    }
}
