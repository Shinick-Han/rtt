import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";
import { setImmediate as tick } from "node:timers/promises";
import vm from "node:vm";
import { MessageDecoder, encodeJson, encodePcm } from "./web/protocol.mjs";

// --- Framing ---

const concat = (...parts) => new Uint8Array(parts.flatMap((p) => [...p]));

test("frames have a 5-byte big-endian header", () => {
  assert.deepEqual([...encodeJson({ a: 1 })], [1, 0, 0, 0, 7, ...Buffer.from('{"a":1}')]);
  const pcm = encodePcm(new Int16Array(320).fill(-2).buffer);
  assert.deepEqual([...pcm.slice(0, 7)], [2, 0, 0, 0x02, 0x80, 0xfe, 0xff]);
  assert.equal(pcm.length, 645);
});

test("decoder reassembles split and coalesced frames", () => {
  const messages = [{ t: "ready", mode: "live" }, { t: "draft", uid: 1, final_text: "caf\u00e9 \u{1f600}", interim: "" }, {}];
  const bytes = concat(...messages.map(encodeJson));
  assert.deepEqual(new MessageDecoder().push(bytes), messages);
  for (const size of [1, 2, 3, 7, 40]) {
    const decoder = new MessageDecoder();
    const out = [];
    for (let i = 0; i < bytes.length; i += size) out.push(...decoder.push(bytes.subarray(i, i + size)));
    assert.deepEqual(out, messages, `chunk size ${size}`);
  }
});

test("decoder rejects frames the PC never sends", () => {
  assert.throws(() => new MessageDecoder().push(encodePcm(new ArrayBuffer(2))));
  assert.throws(() => new MessageDecoder().push(new Uint8Array([1, 0, 0, 0x10, 0x01])));
});

// --- Worklet ---

const workletSource = readFileSync(new URL("./web/pcm-worklet.js", import.meta.url), "utf8");

function loadWorklet(sampleRate) {
  const posted = [];
  let Processor;
  vm.runInNewContext(workletSource, {
    sampleRate,
    AudioWorkletProcessor: class {
      port = { postMessage: (m) => posted.push(m) };
    },
    registerProcessor: (_, cls) => (Processor = cls),
  });
  const node = new Processor();
  return {
    posted,
    send: (cmd, gen) => node.port.onmessage({ data: { cmd, gen } }),
    feed: (input, block = 128) => {
      for (let i = 0; i < input.length; i += block) node.process([[input.subarray(i, i + block)]]);
    },
    samples: () => posted.filter((m) => m.kind === "pcm").flatMap((m) => [...new Int16Array(m.pcm)]),
  };
}

const sine = (rate, n = rate) => Float32Array.from({ length: n }, (_, i) => 0.5 * Math.sin((2 * Math.PI * 440 * i) / rate));

for (const rate of [44100, 48000]) {
  test(`${rate} Hz resamples to exactly 16000 phase-continuous samples per second`, () => {
    const w = loadWorklet(rate);
    w.send("start", 1);
    w.feed(sine(rate));
    w.send("flush", 1);
    const out = w.samples();
    assert.equal(out.length, 16000);
    out.forEach((s, i) => {
      const want = 0.5 * 32767 * Math.sin((2 * Math.PI * 440 * i) / 16000);
      assert.ok(Math.abs(s - want) < 20, `sample ${i}: ${s} vs ${want}`);
    });
    const other = loadWorklet(rate);
    other.send("start", 1);
    other.feed(sine(rate), 333);
    other.send("flush", 1);
    assert.deepEqual(other.samples(), out, "block size must not matter");
  });
}

test("flush emits the tail then flushed; cancel and stale generations emit nothing", () => {
  const w = loadWorklet(48000);
  w.send("start", 1);
  w.feed(sine(48000, 1280)); // 427 outputs: one full frame and a 107-sample tail
  w.send("flush", 1);
  assert.deepEqual(w.posted.map((m) => [m.kind, m.gen, m.pcm?.byteLength]), [["pcm", 1, 640], ["pcm", 1, 214], ["flushed", 1, undefined]]);
  w.posted.length = 0;
  w.feed(sine(48000, 1280));
  w.send("start", 2);
  w.feed(sine(48000, 640));
  w.send("flush", 1);
  w.send("cancel", 2);
  w.feed(sine(48000, 1280));
  w.send("flush", 2);
  assert.deepEqual(w.posted, []);
  w.send("start", 3);
  w.send("flush", 3);
  assert.deepEqual(w.posted.map((m) => m.kind), ["flushed"]);
});

// --- app.js against a stub page, tunnel and microphone ---

const elements = {};
const target = () => {
  const on = {};
  return { on, addEventListener: (type, fn) => (on[type] = fn) };
};
const element = (id) =>
  (elements[id] ??= {
    ...target(),
    classList: { toggle() {} },
    setPointerCapture() {},
    fire(type, event = {}) {
      return this.on[type]({ button: 0, ...event });
    },
  });
const documentStub = { ...target(), getElementById: element, visibilityState: "visible" };
const sent = []; // "start 1", "pcm", ... in write order
const toWorklet = [];
let dialed, toPage, workletPort, gate;

function record(bytes) {
  if (bytes[0] === 2) return sent.push("pcm");
  const { t, uid } = JSON.parse(Buffer.from(bytes.subarray(5)));
  sent.push(uid ? `${t} ${uid}` : t);
}
const fromPc = async (msg) => {
  toPage(encodeJson(msg));
  await tick();
};
const fromMic = async (kind, gen) => {
  workletPort.onmessage({ data: { kind, gen, pcm: new ArrayBuffer(640) } });
  await tick();
};

function stubPage() {
  const node = { connect: (next) => next, port: { postMessage: (m) => toWorklet.push(`${m.cmd} ${m.gen}`) } };
  workletPort = node.port;
  const track = {};
  const globals = {
    document: documentStub,
    location: { hash: "#c=tcADDR&t=TOKEN", pathname: "/rtt/" },
    history: { replaceState: (...args) => (globals.replaced = args) },
    addEventListener() {},
    navigator: { mediaDevices: { getUserMedia: async () => ({ getAudioTracks: () => [track] }) } },
    AudioContext: class {
      state = "running";
      audioWorklet = { addModule: async () => {} };
      resume = async () => {};
      createMediaStreamSource = () => node;
    },
    AudioWorkletNode: function () {
      return node;
    },
    Go: class {
      run = () => globalThis.onTailcatReady();
    },
    fetch: async () => ({ ok: true, body: new Blob([]).stream() }),
    DecompressionStream: class extends TransformStream {
      constructor() {
        super();
      }
    },
    tailcatDial: async (options) => {
      dialed = options;
      return {
        read: () => new Promise((resolve) => (toPage = resolve)),
        write: async (bytes) => {
          await gate;
          record(bytes);
        },
        close() {},
      };
    },
  };
  for (const [name, value] of Object.entries(globals)) {
    Object.defineProperty(globalThis, name, { value, configurable: true, writable: true });
  }
  WebAssembly.instantiate = async () => ({ instance: {} });
  return globals;
}

test("app keeps utterance order, isolates canceled audio and gates Send", async () => {
  const globals = stubPage();
  await import("./web/app.js");
  for (let i = 0; i < 100 && sent.length === 0; i++) await tick();
  const { hold, send, cancel, "enable-mic": enable } = elements;
  assert.deepEqual(globals.replaced, [null, "", "/rtt/"]);
  assert.deepEqual(dialed, { addr: "tcADDR", port: 1, derpMapURL: "https://tailcat.dev/derpmap.json" });
  assert.deepEqual(sent.splice(0), ["hello"]);
  await fromPc({ t: "ready", mode: "live" });
  assert.equal(hold.disabled, true, "Hold waits for the microphone");
  await enable.fire("click");
  assert.equal(hold.disabled, false);

  // A second Hold is ignored until stop(1) is queued.
  await hold.fire("pointerdown", { pointerId: 1 });
  await fromMic("pcm", 1);
  hold.fire("pointerup", { pointerId: 1 });
  await hold.fire("pointerdown", { pointerId: 2 });
  await fromMic("pcm", 1);
  await fromMic("flushed", 1);
  assert.deepEqual(sent.splice(0), ["start 1", "pcm", "pcm", "stop 1"]);
  await hold.fire("pointerdown", { pointerId: 3 });
  await fromPc({ t: "done", uid: 1, chars: 4, secs: 1, can_send: false });
  assert.equal(send.disabled, true, "done(1) must not enable Send during utterance 2");

  // Cancel drops audio still queued behind a stalled write, and late worklet output.
  let open;
  gate = new Promise((resolve) => (open = resolve));
  await fromMic("pcm", 2);
  await fromMic("pcm", 2);
  cancel.fire("click");
  await fromMic("pcm", 2);
  await fromMic("flushed", 2);
  open();
  await tick();
  assert.deepEqual(sent.splice(0), ["start 2", "pcm", "cancel 2"]);
  hold.fire("pointerup", { pointerId: 3 });

  // Leaving the page cancels; a full queue cancels.
  await hold.fire("pointerdown", { pointerId: 4 });
  documentStub.visibilityState = "hidden";
  documentStub.on.visibilitychange();
  await tick();
  assert.deepEqual(sent.splice(0), ["start 3", "cancel 3"]);
  await hold.fire("pointerdown", { pointerId: 5 });
  await tick();
  gate = new Promise((resolve) => (open = resolve));
  for (let i = 0; i < 252; i++) workletPort.onmessage({ data: { kind: "pcm", gen: 6, pcm: new ArrayBuffer(640) } });
  open();
  await tick();
  assert.deepEqual(sent.splice(0), ["start 4", "pcm", "cancel 4"]);
  assert.match(elements.status.textContent, /too slow/);

  // Send is one-shot and blocks Hold until the PC answers.
  await hold.fire("pointerdown", { pointerId: 6 });
  hold.fire("pointerup", { pointerId: 6 });
  await fromMic("flushed", 8);
  assert.equal(send.disabled, true);
  await fromPc({ t: "done", uid: 5, chars: 9, secs: 1, can_send: true });
  assert.equal(send.disabled, false);
  send.fire("click");
  send.fire("click");
  assert.deepEqual([hold.disabled, send.disabled], [true, true]);
  await hold.fire("pointerdown", { pointerId: 7 });
  await fromPc({ t: "sent_enter", uid: 5 });
  assert.deepEqual([hold.disabled, send.disabled], [false, true]);
  assert.deepEqual(sent.splice(0), ["start 5", "stop 5", "send_enter 5"]);
  assert.deepEqual(toWorklet, ["start 1", "flush 1", "start 2", "cancel 2", "start 4", "cancel 4", "start 6", "cancel 6", "start 8", "flush 8"]);

  // B2: Cancel during finalizing rejects a late done(can_send=true) for that utterance.
  await hold.fire("pointerdown", { pointerId: 8 });
  await fromMic("pcm", 9);
  hold.fire("pointerup", { pointerId: 8 });
  await fromMic("flushed", 9);
  cancel.fire("click");
  await tick();
  assert.equal(send.disabled, true);
  await fromPc({ t: "done", uid: 6, chars: 5, secs: 1, can_send: true });
  await fromPc({ t: "state", uid: 6, state: "idle" });
  assert.equal(send.disabled, true, "late done after cancel must not re-enable Send");
  send.fire("click");
  await tick();
  assert.deepEqual(sent.splice(0), ["start 6", "pcm", "stop 6", "cancel 6"]);

  // B4: Repeated Hold+Cancel behind a stalled write drops unsent start frames and stays bounded;
  // filling the queue to the cap on control frames disconnects cleanly instead of overflowing.
  await hold.fire("pointerdown", { pointerId: 9 });
  gate = new Promise((resolve) => (open = resolve));
  await fromMic("pcm", 10);
  hold.fire("pointerup", { pointerId: 9 });
  await fromMic("flushed", 10);
  for (let i = 0; i < 40; i++) {
    await hold.fire("pointerdown", { pointerId: 100 + i });
    cancel.fire("click");
  }
  open();
  await tick();
  assert.deepEqual(sent.splice(0), ["start 7", "pcm", "stop 7"]);
  await fromPc({ t: "done", uid: 7, chars: 1, secs: 1, can_send: false });

  // Saturating the queue (249 queued PCM + 1 stop = 250 queued) causes the next start to disconnect.
  await hold.fire("pointerdown", { pointerId: 200 });
  gate = new Promise((resolve) => (open = resolve));
  await fromMic("pcm", 91); // shifted out into the stalled write; queue.length === 0
  for (let i = 0; i < 249; i++) {
    workletPort.onmessage({ data: { kind: "pcm", gen: 91, pcm: new ArrayBuffer(640) } });
  }
  hold.fire("pointerup", { pointerId: 200 });
  await fromMic("flushed", 91);
  // Queue now holds 249 PCM + 1 stop = 250 frames (cap reached); next start must disconnect.
  await hold.fire("pointerdown", { pointerId: 201 });
  assert.equal(hold.disabled, true, "overflow on control frame must disconnect");
  assert.match(elements.status.textContent, /too slow/);
  open();
  await tick();
});
