// Microphone capture and relay client. Mirrors crates/gtscribe-server/web/gtscribe.js.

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
    constructor() { super(); this.resample = makeResampler(sampleRate); this.pending = []; }
    process(inputs) {
      const input = inputs[0] && inputs[0][0];
      if (!input) return true;
      for (const s of this.resample(input)) this.pending.push(s);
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
