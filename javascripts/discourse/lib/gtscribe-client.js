// Microphone capture and relay client. Mirrors crates/gtscribe-server/web/gtscribe.js.

const WORKLET = `
  class GtscribeCapture extends AudioWorkletProcessor {
    constructor() { super(); this.ratio = sampleRate / 16000; this.position = 0; this.pending = []; }
    process(inputs) {
      const input = inputs[0] && inputs[0][0];
      if (!input) return true;
      const data = this.carry !== undefined ? Float32Array.of(this.carry, ...input) : input;
      let i = this.position;
      for (; i + 1 < data.length; i += this.ratio) {
        const k = Math.floor(i), f = i - k;
        const s = data[k] * (1 - f) + data[k + 1] * f;
        this.pending.push(Math.max(-32768, Math.min(32767, Math.round(s * 32767))));
      }
      this.position = i - (data.length - 1);
      this.carry = data[data.length - 1];
      if (this.pending.length >= 800) {
        const out = new Int16Array(this.pending);
        this.pending = [];
        this.port.postMessage(out.buffer, [out.buffer]);
      }
      return true;
    }
  }
  registerProcessor("gtscribe-capture", GtscribeCapture);`;

export class MicrophoneError extends Error {}
export class RelayError extends Error {}

export async function startDictation({ url, onPartial, locale }) {
  let stream;
  try {
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
  } catch (error) {
    throw new MicrophoneError(error.message);
  }

  const stopTracks = () => stream.getTracks().forEach((track) => track.stop());
  // The language spoken, when it is not the relay's default.
  if (locale) {
    url += (url.includes("?") ? "&" : "?") + "locale=" + encodeURIComponent(locale);
  }
  const socket = new WebSocket(url);
  socket.binaryType = "arraybuffer";
  try {
    await new Promise((resolve, reject) => {
      socket.onopen = resolve;
      socket.onerror = () => reject(new RelayError("unreachable"));
    });
  } catch (error) {
    stopTracks();
    throw error;
  }

  const context = new (window.AudioContext || window.webkitAudioContext)();
  const source = context.createMediaStreamSource(stream);
  const send = (buffer) => {
    if (socket.readyState === WebSocket.OPEN) {
      socket.send(buffer);
    }
  };

  let node;
  try {
    const module = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
    await context.audioWorklet.addModule(module);
    URL.revokeObjectURL(module);
    node = new AudioWorkletNode(context, "gtscribe-capture");
    node.port.onmessage = (event) => send(event.data);
    source.connect(node);
  } catch {
    // Sites whose security policy forbids worklets from blob: URLs fall
    // back to the older main-thread capture node.
    const ratio = context.sampleRate / 16000;
    node = context.createScriptProcessor(4096, 1, 1);
    node.onaudioprocess = (event) => {
      const input = event.inputBuffer.getChannelData(0);
      const out = new Int16Array(Math.floor(input.length / ratio));
      for (let i = 0; i < out.length; i++) {
        const position = i * ratio;
        const k = Math.floor(position);
        const f = position - k;
        const sample = input[k] * (1 - f) + (input[k + 1] ?? input[k]) * f;
        out[i] = Math.max(-32768, Math.min(32767, Math.round(sample * 32767)));
      }
      send(out.buffer);
    };
    source.connect(node);
    node.connect(context.destination);
  }

  let settle;
  const result = new Promise((resolve, reject) => {
    settle = { resolve, reject };
  });
  result.catch(() => {});
  socket.onmessage = (event) => {
    const message = JSON.parse(event.data);
    if (message.type === "partial") {
      onPartial(message.text);
    } else if (message.type === "final") {
      settle.resolve(message.text);
    } else if (message.type === "error") {
      // The draft in the editor keeps the last partial (message.partial).
      const error = new RelayError(message.message);
      error.partial = message.partial;
      settle.reject(error);
    }
  };
  socket.onclose = () => settle.reject(new RelayError("closed"));

  const stopCapture = () => {
    source.disconnect();
    node.disconnect?.();
    stopTracks();
    context.close();
  };

  return {
    finish() {
      stopCapture();
      if (socket.readyState === WebSocket.OPEN) {
        socket.send("finish");
      }
      return result.finally(() => socket.close());
    },
    cancel() {
      stopCapture();
      if (socket.readyState === WebSocket.OPEN) {
        socket.send("cancel");
      }
      socket.close();
    },
  };
}
