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

  async function start(options) {
    const onPartial = options.onPartial || function () {};
    const stream = options.stream || await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    let url = options.url;
    if (options.locale) url += (url.includes("?") ? "&" : "?") + "locale=" + encodeURIComponent(options.locale);
    const socket = new WebSocket(url);
    socket.binaryType = "arraybuffer";
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = () => reject(new Error("cannot reach the speech relay"));
    });

    const context = new (root.AudioContext || root.webkitAudioContext)();
    const source = context.createMediaStreamSource(stream);
    const send = (buffer) => {
      if (socket.readyState === WebSocket.OPEN) socket.send(buffer);
    };
    let node;
    try {
      const module = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
      await context.audioWorklet.addModule(module);
      URL.revokeObjectURL(module);
      node = new AudioWorkletNode(context, "gtscribe-capture");
      node.port.onmessage = (event) => send(event.data);
      source.connect(node);
    } catch (error) {
      // Pages whose security policy forbids worklets from blob: URLs (and
      // old browsers) fall back to the main-thread capture node.
      const resample = makeResampler(context.sampleRate);
      node = context.createScriptProcessor(4096, 1, 1);
      node.onaudioprocess = (event) => {
        const out = Int16Array.from(resample(event.inputBuffer.getChannelData(0)));
        if (out.length) send(out.buffer);
      };
      source.connect(node);
      node.connect(context.destination);
    }

    let settle;
    const done = new Promise((resolve, reject) => { settle = { resolve, reject }; });
    done.catch(() => {});
    socket.onmessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.type === "partial") onPartial(message.text, message);
      else if (message.type === "final") {
        stopCapture();
        if (options.onFinal) options.onFinal(message);
        settle.resolve(message.text);
      }
      else if (message.type === "error") {
        const error = new Error(message.message);
        if (typeof message.partial === "string") error.partial = message.partial;
        settle.reject(error);
      }
    };
    socket.onclose = () => settle.reject(new Error("speech session closed"));

    let capturing = true;
    function stopCapture() {
      if (!capturing) return;
      capturing = false;
      source.disconnect();
      if (node.port) node.port.onmessage = null;
      else node.onaudioprocess = null;
      if (!options.stream) stream.getTracks().forEach((track) => track.stop());
      context.close();
    }

    return {
      // Stop listening and resolve with the final text.
      finish() {
        stopCapture();
        if (socket.readyState === WebSocket.OPEN) socket.send("finish");
        return done.finally(() => socket.close());
      },
      // Abort; nothing more is delivered.
      cancel() {
        stopCapture();
        if (socket.readyState === WebSocket.OPEN) socket.send("cancel");
        socket.close();
      },
      result: done,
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

    let url = options.url;
    if (options.locale) url += (url.includes("?") ? "&" : "?") + "locale=" + encodeURIComponent(options.locale);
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
