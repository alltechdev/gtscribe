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
// If the relay runs with --auto-stop it ends the session by itself when the
// speaker stops; `session.result` resolves with the final text either way.
//
// If the session fails after partial results were shown, the rejection's
// error has `partial`: the last partial text. It was never confirmed, but it
// is what the user saw; keep it rather than clearing it.
//
// Captures the microphone, converts to 16 kHz mono 16-bit PCM in an
// AudioWorklet and streams it to the relay.
(function (root) {
  "use strict";

  const WORKLET = `
    class GtscribeCapture extends AudioWorkletProcessor {
      constructor(options) {
        super();
        this.ratio = sampleRate / 16000;
        this.position = 0;
        this.pending = [];
      }
      process(inputs) {
        const input = inputs[0] && inputs[0][0];
        if (!input) return true;
        // Linear-interpolating resampler to 16 kHz.
        const data = this.carry ? Float32Array.of(this.carry, ...input) : input;
        let i = this.position;
        for (; i + 1 < data.length; i += this.ratio) {
          const k = Math.floor(i), f = i - k;
          const s = data[k] * (1 - f) + data[k + 1] * f;
          this.pending.push(Math.max(-32768, Math.min(32767, Math.round(s * 32767))));
        }
        this.position = i - (data.length - 1);
        this.carry = data[data.length - 1];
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
      const ratio = context.sampleRate / 16000;
      node = context.createScriptProcessor(4096, 1, 1);
      node.onaudioprocess = (event) => {
        const input = event.inputBuffer.getChannelData(0);
        const out = new Int16Array(Math.floor(input.length / ratio));
        for (let i = 0; i < out.length; i++) {
          const position = i * ratio, k = Math.floor(position), f = position - k;
          const sample = input[k] * (1 - f) + (input[k + 1] === undefined ? input[k] : input[k + 1]) * f;
          out[i] = Math.max(-32768, Math.min(32767, Math.round(sample * 32767)));
        }
        send(out.buffer);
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

  root.Gtscribe = { start };
})(typeof window !== "undefined" ? window : globalThis);
