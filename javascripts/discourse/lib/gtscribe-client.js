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

// One dictation over as many relay sessions as it takes. When the
// connection to the relay is lost before the final result (a phone
// changing networks), a new session takes over: what was shown stays in
// front of its text, and it is sent the audio that no result had
// covered yet. `open()` resolves with a connected WebSocket; `fail`
// makes the error for a message and the text shown so far.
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

export async function startDictation({ url, onPartial, locale, clean }) {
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
  // Stutters and fillers left out of the final text, when the forum asks for it.
  if (clean) {
    url += (url.includes("?") ? "&" : "?") + "clean=1";
  }
  const open = () => new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    socket.binaryType = "arraybuffer";
    socket.onopen = () => resolve(socket);
    socket.onerror = () => reject(new RelayError("unreachable"));
  });
  let capturing = true;
  let context, source, node;
  const stopCapture = () => {
    if (!capturing) {
      return;
    }
    capturing = false;
    source?.disconnect();
    node?.disconnect?.();
    stopTracks();
    context?.close();
  };
  // If the connection to the relay is lost in the middle, the dictation
  // goes on in a new session by itself; the draft in the editor keeps what
  // was shown (error.partial when it cannot go on).
  const session = relaySession(
    open,
    (text) => onPartial(text),
    () => {},
    stopCapture,
    (message, partial) => {
      const error = new RelayError(message === "speech session closed" ? "closed" : message);
      error.partial = partial || undefined;
      return error;
    },
  );
  try {
    await session.begin();
  } catch (error) {
    stopTracks();
    throw error;
  }

  context = new (window.AudioContext || window.webkitAudioContext)();
  source = context.createMediaStreamSource(stream);
  try {
    const module = URL.createObjectURL(new Blob([WORKLET], { type: "text/javascript" }));
    await context.audioWorklet.addModule(module);
    URL.revokeObjectURL(module);
    node = new AudioWorkletNode(context, "gtscribe-capture");
    node.port.onmessage = (event) => session.send(event.data);
    source.connect(node);
  } catch {
    // Sites whose security policy forbids worklets from blob: URLs fall
    // back to the older main-thread capture node.
    const resample = makeResampler(context.sampleRate);
    node = context.createScriptProcessor(4096, 1, 1);
    node.onaudioprocess = (event) => {
      const out = Int16Array.from(resample(event.inputBuffer.getChannelData(0)));
      if (out.length) session.send(out.buffer);
    };
    source.connect(node);
    node.connect(context.destination);
  }
  if (session.ended()) {
    capturing = true;
    stopCapture();
  }

  return {
    finish() {
      stopCapture();
      return session.finish();
    },
    cancel() {
      stopCapture();
      session.cancel();
    },
  };
}
