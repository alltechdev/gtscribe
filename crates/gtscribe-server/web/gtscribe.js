// Browser client for gtscribe-server. No dependencies.
//
//   const session = await Gtscribe.start({
//     url: "wss://forum.example/gtscribe/ws",
//     onPartial: (text, record) => { box.value = text; },   // replaces the
//         // draft; record.settled_words says how many words at its start
//         // the service will hardly change again (the rest often does)
//     locale: "es_ES",                               // optional: the language
//                                                   // spoken (relay default: en_US)
//     onFinal: (record) => { ... },                 // optional: the whole final
//                                                   // record (text, raw_text,
//                                                   // confidence from 0 to 1)
//     settings: { punctuate: true, grammar: false,  // optional: this session's
//                 format: true, auto_stop: 2,       // text options, instead of
//                 steady_level: false },            // the relay's (docs/relay-api.md)
//   });
//   const text = await session.finish();            // or session.cancel()
//
// A recording instead of the microphone:
//
//   const text = await Gtscribe.transcribeFile(fileInput.files[0], { url, onPartial });
//
// If the relay runs with --auto-stop it ends the session by itself when the
// speaker stops; `session.result` resolves with the final text either way.
//
// If the connection to the relay is lost in the middle (a phone changing
// networks), the session goes on in a new one by itself: the text so far
// stays, the audio not yet recognized is sent again, and it keeps trying
// for 20 seconds before giving up.
//
// If the session fails after partial results were shown, the rejection's
// error has `partial`: the last partial text. It was never confirmed, but it
// is what the user saw; keep it rather than clearing it.
//
// Captures the microphone, converts to 16 kHz mono 16-bit PCM in an
// AudioWorklet (filtering out what 16 kHz cannot carry) and streams it to
// the relay.
(function (root) {
  "use strict";

  // Brings audio at the browser's rate (usually 44.1 or 48 kHz) to 16 kHz.
  // A windowed-sinc filter removes what 16 kHz cannot carry before samples
  // are dropped; without it, sound above 8 kHz (hiss, sibilants) lands
  // inside the speech band and words are misheard. Returns a function that
  // takes a Float32Array of input and gives the 16-bit samples it completes.
  // Self-contained: its source is also loaded into the AudioWorklet.
  function makeResampler(inputRate) {
    const ratio = inputRate / 16000;
    const cutoff = Math.min(1, 1 / ratio) * 0.94;
    const reach = Math.ceil(8 / cutoff);
    const PHASES = 128;
    const kernels = [];
    for (let p = 0; p < PHASES; p++) {
      const kernel = new Float32Array(2 * reach);
      let sum = 0;
      for (let j = 0; j < 2 * reach; j++) {
        const x = p / PHASES - (j - (reach - 1));
        const t = x / reach;
        let w = 0;
        if (Math.abs(t) < 1) {
          const phase = Math.PI * cutoff * x;
          w = (Math.abs(phase) < 1e-9 ? 1 : Math.sin(phase) / phase) * (0.5 + 0.5 * Math.cos(Math.PI * t));
        }
        kernel[j] = w;
        sum += w;
      }
      for (let j = 0; j < kernel.length; j++) kernel[j] /= sum;
      kernels.push(kernel);
    }
    // Input not yet left behind, after `reach - 1` samples of silence so the
    // first output sample has a full window.
    let held = new Float32Array(reach - 1);
    let position = reach - 1;                     // of the next output, in `held`
    return function (input) {
      const data = new Float32Array(held.length + input.length);
      data.set(held);
      data.set(input, held.length);
      const out = [];
      while (Math.floor(position) + reach < data.length) {
        const centre = Math.floor(position);
        const kernel = kernels[Math.min(PHASES - 1, Math.round((position - centre) * PHASES))];
        let sum = 0;
        for (let j = 0, k = centre - reach + 1; j < kernel.length; j++, k++) sum += kernel[j] * data[k];
        out.push(Math.max(-32768, Math.min(32767, Math.round(sum * 32767))));
        position += ratio;
      }
      const keep = Math.max(0, Math.min(data.length, Math.floor(position) - reach + 1));
      held = data.subarray(keep);
      position -= keep;
      return out;
    };
  }

  // Assigned by name inside the worklet, so that a minifier renaming the
  // function here does not break the call there.
  const WORKLET = "const makeResampler = " + makeResampler.toString() + ";" + `
    class GtscribeCapture extends AudioWorkletProcessor {
      constructor(options) {
        super();
        this.resample = makeResampler(sampleRate);
        this.pending = [];
      }
      process(inputs) {
        const input = inputs[0] && inputs[0][0];
        if (!input) return true;
        for (const s of this.resample(input)) this.pending.push(s);
        if (this.pending.length >= 800) {              // 50 ms
          const out = new Int16Array(this.pending);
          this.pending = [];
          this.port.postMessage(out.buffer, [out.buffer]);
        }
        return true;
      }
    }
    registerProcessor("gtscribe-capture", GtscribeCapture);`;

  // One dictation over as many relay sessions as it takes. When the
  // connection to the relay is lost before the final result (a phone
  // changing networks), a new session takes over: what was shown stays in
  // front of its text, and it is sent the audio that no result had
  // covered yet. `open()` resolves with a connected WebSocket; `fail`
  // makes the error for a message and the text shown so far.
  // The relay's address with the session's language and settings.
  function sessionUrl(options) {
    const query = [];
    if (options.locale) query.push("locale=" + encodeURIComponent(options.locale));
    for (const [name, value] of Object.entries(options.settings || {})) {
      if (value === undefined || value === null) continue;
      const v = value === true ? "1" : value === false ? "0" : String(value);
      query.push(encodeURIComponent(name) + "=" + encodeURIComponent(v));
    }
    const url = options.url;
    return query.length ? url + (url.includes("?") ? "&" : "?") + query.join("&") : url;
  }

  function relaySession(open, onPartial, onFinal, onEnd, fail) {
    const RECONNECT_FOR_MS = 20000;    // how long it keeps trying
    const KEEP_SAMPLES = 30 * 16000;   // audio kept for the next session
    const join = (a, b) => (a && b ? a + " " + b : a || b || "");
    let socket = null;
    let settle;
    let settled = false;
    const done = new Promise((resolve, reject) => {
      settle = {
        resolve: (value) => { settled = true; resolve(value); },
        reject: (error) => { settled = true; reject(error); },
      };
    });
    done.catch(() => {});
    // What earlier sessions of this dictation had shown.
    const before = { text: "", raw: "", words: 0, seconds: 0 };
    let current = null;                // the current session's latest partial record
    // Audio sent to the current session that no result has covered yet;
    // `keptFrom` is where it starts, in samples of this session's audio.
    let kept = [];
    let keptFrom = 0;
    let keptSamples = 0;
    let finishing = false;
    let cancelled = false;
    let barren = 0;                    // sessions in a row that ended without any result

    function trim() {
      const reach = current && current.audio_seconds ? Math.floor(current.audio_seconds * 16000) : 0;
      while (kept.length > 1 &&
             (keptFrom + kept[0].byteLength / 2 <= reach || keptSamples > KEEP_SAMPLES)) {
        const gone = kept.shift().byteLength / 2;
        keptFrom += gone;
        keptSamples -= gone;
      }
    }
    // A record of the current session as the page sees it: with the earlier
    // sessions' text in front and counts that cover the whole dictation.
    function whole(message) {
      let text = message.text || "";
      // A new session's text begins with a capital as a sentence would;
      // in the middle of one it is taken back, unless the word has it in
      // the unformatted text as well (a name).
      const raw = typeof message.raw_text === "string" ? message.raw_text : "";
      if (before.text && !/[.?!]$/.test(before.text) && raw && text &&
          text[0] !== raw[0] && text[0].toLowerCase() === raw[0]) {
        text = raw[0] + text.slice(1);
      }
      const out = Object.assign({}, message, { text: join(before.text, text) });
      if (typeof message.raw_text === "string") out.raw_text = join(before.raw, message.raw_text);
      if (typeof message.settled_words === "number") out.settled_words = before.words + message.settled_words;
      if (typeof message.audio_seconds === "number") out.audio_seconds = before.seconds + message.audio_seconds;
      return out;
    }
    function give_up() {
      onEnd();
      settle.reject(fail("speech session closed", before.text));
    }
    function attach(next) {
      socket = next;
      socket.onmessage = (event) => {
        const message = JSON.parse(event.data);
        if (message.type === "partial") {
          current = message;
          barren = 0;
          trim();
          const record = whole(message);
          onPartial(record.text, record);
        } else if (message.type === "final") {
          onEnd();
          const record = whole(message);
          onFinal(record);
          settle.resolve(record.text);
        } else if (message.type === "error") {
          settle.reject(fail(message.message, join(before.text, typeof message.partial === "string" ? message.partial : "")));
        }
      };
      socket.onerror = null;
      socket.onclose = () => {
        if (!settled && !cancelled) reconnect();
      };
    }
    async function reconnect() {
      barren = current ? 0 : barren + 1;
      if (barren > 5) return give_up();
      if (current) {
        const text = whole(current).text;
        before.raw = join(before.raw, typeof current.raw_text === "string" ? current.raw_text : current.text);
        before.text = text;
        before.words = text.trim() ? text.trim().split(/\s+/).length : 0;
      }
      trim();
      before.seconds += keptFrom / 16000;
      current = null;
      keptFrom = 0;
      const until = Date.now() + RECONNECT_FOR_MS;
      for (;;) {
        if (settled || cancelled) return;
        try {
          const next = await open();
          if (settled || cancelled) return next.close();
          attach(next);
          for (const buffer of kept) socket.send(buffer);
          if (finishing) socket.send("finish");
          return;
        } catch (error) {
          if (Date.now() >= until) return give_up();
          await new Promise((resolve) => setTimeout(resolve, 500));
        }
      }
    }
    const live = () => socket && socket.readyState === WebSocket.OPEN;
    return {
      begin: () => open().then(attach),
      send(buffer) {
        kept.push(buffer);
        keptSamples += buffer.byteLength / 2;
        trim();
        if (live()) socket.send(buffer);
      },
      finish() {
        finishing = true;
        if (live()) socket.send("finish");
        return done.finally(() => socket.close());
      },
      cancel() {
        cancelled = true;
        if (live()) socket.send("cancel");
        if (socket) socket.close();
      },
      ended: () => settled || cancelled,
      result: done,
    };
  }

  async function start(options) {
    const stream = options.stream || await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    const url = sessionUrl(options);
    const open = () => new Promise((resolve, reject) => {
      const socket = new WebSocket(url);
      socket.binaryType = "arraybuffer";
      socket.onopen = () => resolve(socket);
      socket.onerror = () => reject(new Error("cannot reach the speech relay"));
    });
    let capturing = true;
    let context, source, node;
    function stopCapture() {
      if (!capturing) return;
      capturing = false;
      if (source) source.disconnect();
      if (node && node.port) node.port.onmessage = null;
      else if (node) node.onaudioprocess = null;
      if (!options.stream) stream.getTracks().forEach((track) => track.stop());
      if (context) context.close();
    }
    const session = relaySession(
      open,
      options.onPartial || function () {},
      options.onFinal || function () {},
      stopCapture,
      (message, partial) => {
        const error = new Error(message);
        if (partial) error.partial = partial;
        return error;
      },
    );
    await session.begin();

    context = new (root.AudioContext || root.webkitAudioContext)();
    source = context.createMediaStreamSource(stream);
    try {
      const module = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
      await context.audioWorklet.addModule(module);
      URL.revokeObjectURL(module);
      node = new AudioWorkletNode(context, "gtscribe-capture");
      node.port.onmessage = (event) => session.send(event.data);
      source.connect(node);
    } catch (error) {
      // Pages whose security policy forbids worklets from blob: URLs (and
      // old browsers) fall back to the main-thread capture node.
      const resample = makeResampler(context.sampleRate);
      node = context.createScriptProcessor(4096, 1, 1);
      node.onaudioprocess = (event) => {
        const out = Int16Array.from(resample(event.inputBuffer.getChannelData(0)));
        if (out.length) session.send(out.buffer);
      };
      source.connect(node);
      node.connect(context.destination);
    }
    // Ended while the capture was being set up.
    if (session.ended()) {
      capturing = true;
      stopCapture();
    }

    return {
      // Stop listening and resolve with the final text.
      finish() {
        stopCapture();
        return session.finish();
      },
      // Abort; nothing more is delivered.
      cancel() {
        stopCapture();
        session.cancel();
      },
      result: session.result,
    };
  }

  // Transcribe a recording instead of the microphone: a File, Blob or
  // ArrayBuffer in any format the browser can decode (WAV, MP3, M4A, Ogg,
  // WebM...). Takes the same `url`, `locale`, `onPartial` and `onFinal` as
  // start() and resolves with the final text. The audio is sent as fast as
  // the connection takes it, so a minute of speech needs a few seconds.
  async function transcribeFile(file, options) {
    const onPartial = options.onPartial || function () {};
    const bytes = file instanceof ArrayBuffer ? file : await file.arrayBuffer();
    const context = new (root.AudioContext || root.webkitAudioContext)();
    let audio;
    try {
      audio = await context.decodeAudioData(bytes.slice(0));
    } catch (error) {
      throw new Error("this file is not audio the browser can read");
    } finally {
      context.close();
    }
    // All channels to one, then to 16 kHz.
    const mono = new Float32Array(audio.length);
    for (let c = 0; c < audio.numberOfChannels; c++) {
      const channel = audio.getChannelData(c);
      for (let i = 0; i < mono.length; i++) mono[i] += channel[i] / audio.numberOfChannels;
    }
    const resample = makeResampler(audio.sampleRate);
    let pcm = new Int16Array(Math.ceil(mono.length * 16000 / audio.sampleRate) + 16);
    let filled = 0;
    const add = (input) => {
      const out = resample(input);
      for (let i = 0; i < out.length && filled < pcm.length; i++) pcm[filled++] = out[i];
    };
    // A second at a time, so an hour of audio does not become one huge list.
    for (let i = 0; i < mono.length; i += audio.sampleRate) add(mono.subarray(i, i + audio.sampleRate));
    // A little silence pushes the last samples through the filter.
    add(new Float32Array(Math.ceil(audio.sampleRate / 50)));
    pcm = pcm.subarray(0, Math.min(filled, Math.round(mono.length * 16000 / audio.sampleRate)));

    const url = sessionUrl(options);
    const socket = new WebSocket(url);
    socket.binaryType = "arraybuffer";
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = () => reject(new Error("cannot reach the speech relay"));
    });
    const done = new Promise((resolve, reject) => {
      socket.onmessage = (event) => {
        const message = JSON.parse(event.data);
        if (message.type === "partial") onPartial(message.text, message);
        else if (message.type === "final") {
          if (options.onFinal) options.onFinal(message);
          resolve(message.text);
        } else if (message.type === "error") {
          const error = new Error(message.message);
          if (typeof message.partial === "string") error.partial = message.partial;
          reject(error);
        }
      };
      socket.onclose = () => reject(new Error("speech session closed"));
    });
    // A tenth of a second per message, never ahead of the socket by more
    // than a few seconds of audio.
    for (let i = 0; i < pcm.length; i += 1600) {
      while (socket.bufferedAmount > 256000 && socket.readyState === WebSocket.OPEN) {
        await new Promise((resolve) => setTimeout(resolve, 10));
      }
      if (socket.readyState !== WebSocket.OPEN) break;
      socket.send(pcm.slice(i, i + 1600).buffer);
    }
    if (socket.readyState === WebSocket.OPEN) socket.send("finish");
    return done.finally(() => socket.close());
  }

  root.Gtscribe = { start, transcribeFile };
})(typeof window !== "undefined" ? window : globalThis);
