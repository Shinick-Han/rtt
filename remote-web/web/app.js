import { MessageDecoder, encodeJson, encodePcm } from "./protocol.mjs";

const DERP_MAP_URL = "https://tailcat.dev/derpmap.json";
const MAX_QUEUED = 250; // 5 s of 20 ms PCM frames

const $ = (id) => document.getElementById(id);

let credentials = null; // { addr, token } from the QR code
let link = null; // { conn, queue, writing } for the current connection
let connecting = false;
let ready = false; // the PC accepted our token
let wakeLock = null;

let mic = null; // { ctx, node, stream }
let micStarting = false;

let uid = 0; // latest utterance
let captureGen = 0; // worklet output from any other generation is stale
let capture = null; // { uid, gen, flushing } until its stop or cancel is queued
let finalizing = false; // the PC is still working on the latest utterance
let awaitingDoneUid = null; // uid whose final done we still expect
let sendableUid = null;
let enterPending = false;
let activePointerId = null;

function setStatus(text, isError = false) {
  $("status").textContent = text;
  $("status").classList.toggle("error", isError);
}

function setDraft(final, interim) {
  $("final").textContent = final;
  $("interim").textContent = interim;
  $("draft").scrollTop = $("draft").scrollHeight;
}

const canHold = () => ready && mic !== null && !enterPending;
const canSend = () =>
  ready && sendableUid !== null && !capture && activePointerId === null && !enterPending;

function render() {
  $("reconnect").disabled = connecting || !credentials;
  $("enable-mic").hidden = mic !== null;
  $("enable-mic").disabled = micStarting;
  $("hold").hidden = mic === null;
  $("hold").disabled = !canHold();
  $("hold").classList.toggle("active", capture !== null && !capture.flushing);
  $("send").disabled = !canSend();
  $("cancel").disabled = !capture && !finalizing;
}

// --- Connection ---

async function loadTailcat() {
  let res = typeof DecompressionStream === "function" ? await fetch("main.wasm.gz") : null;
  if (res && res.ok) {
    res = new Response(res.body.pipeThrough(new DecompressionStream("gzip")));
  } else {
    res = await fetch("main.wasm");
    if (!res.ok) throw new Error(`main.wasm: HTTP ${res.status}`);
  }
  const go = new Go();
  const { instance } = await WebAssembly.instantiate(await res.arrayBuffer(), go.importObject);
  await new Promise((resolve) => {
    globalThis.onTailcatReady = resolve;
    go.run(instance);
  });
}

async function connect() {
  disconnect("Connecting…");
  connecting = true;
  render();
  let current = null;
  try {
    const conn = await tailcatDial({ addr: credentials.addr, port: 1, derpMapURL: DERP_MAP_URL });
    current = link = { conn, queue: [], writing: false };
    connecting = false;
    render();
    enqueue({ bytes: encodeJson({ t: "hello", v: 1, token: credentials.token }), kind: "hello" });
    const decoder = new MessageDecoder();
    for (;;) {
      const chunk = await conn.read();
      if (link !== current) return;
      if (!chunk) throw new Error("the PC closed the connection");
      decoder.push(chunk).forEach(onMessage);
    }
  } catch (err) {
    if (link !== current) return;
    connecting = false;
    disconnect(`Disconnected: ${err.message}`, true);
  }
}

function disconnect(text, isError) {
  const old = link;
  link = null;
  ready = false;
  abortCapture();
  finalizing = false;
  awaitingDoneUid = null;
  sendableUid = null;
  enterPending = false;
  if (old) old.conn.close();
  if (wakeLock) wakeLock.release();
  wakeLock = null;
  setStatus(text, isError);
  render();
}

// The only path to conn.write, so frames leave in the order they were queued.
function enqueue(frame) {
  const current = link;
  if (!current) return false;
  if (current.queue.length >= MAX_QUEUED) {
    disconnect("Disconnected: the connection is too slow", true);
    return false;
  }
  current.queue.push(frame);
  if (!current.writing) void drainQueue(current);
  return true;
}

async function drainQueue(current) {
  current.writing = true;
  try {
    while (link === current && current.queue.length > 0) {
      await current.conn.write(current.queue.shift().bytes);
    }
  } catch (err) {
    if (link === current) disconnect(`Disconnected: ${err.message}`, true);
  }
  current.writing = false;
}

function onMessage(msg) {
  const awaiting = msg.uid === awaitingDoneUid && !capture;
  switch (msg.t) {
    case "ready":
      ready = true;
      setStatus(mic ? "Ready" : "Connected");
      requestWakeLock();
      break;
    case "state":
      if (awaiting && finalizing && msg.state === "idle") {
        finalizing = false;
        awaitingDoneUid = null;
        setStatus("Ready");
      }
      break;
    case "draft":
      if (msg.uid === uid && (capture || msg.uid === awaitingDoneUid)) {
        setDraft(msg.final_text, msg.interim);
      }
      break;
    case "done":
      if (!awaiting) break;
      if (msg.chars > 0) setStatus(`Typed ${msg.chars} characters`);
      else if (finalizing) setStatus("No speech detected");
      finalizing = false;
      awaitingDoneUid = null;
      sendableUid = msg.can_send ? msg.uid : null;
      break;
    case "sent_enter":
      enterPending = false;
      setDraft("", "");
      setStatus("Sent");
      break;
    case "notice":
      if (msg.level === "error") {
        enterPending = false;
        if (msg.uid === uid) {
          finalizing = false;
          if (msg.uid === awaitingDoneUid) awaitingDoneUid = null;
          abortCapture();
        }
      }
      setStatus(msg.msg, msg.level === "error");
      break;
  }
  render();
}

async function requestWakeLock() {
  if (!navigator.wakeLock) return;
  try {
    wakeLock = await navigator.wakeLock.request("screen");
  } catch {
    // Low-power mode refuses it; the screen just dims as usual.
  }
}

// --- Microphone ---

async function enableMic() {
  micStarting = true;
  render();
  let ctx = null;
  let stream = null;
  try {
    // Created and resumed before the first await, while the tap still counts as a gesture.
    ctx = new AudioContext();
    const resumed = ctx.resume();
    stream = await navigator.mediaDevices.getUserMedia({
      audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
    });
    await resumed;
    await ctx.audioWorklet.addModule("pcm-worklet.js");
    const node = new AudioWorkletNode(ctx, "pcm-worklet", {
      channelCount: 1,
      channelCountMode: "explicit",
    });
    node.port.onmessage = onCaptured;
    // The worklet outputs silence; Safari only runs nodes that reach the destination.
    ctx.createMediaStreamSource(stream).connect(node).connect(ctx.destination);
    ctx.onstatechange = () => {
      if (ctx.state !== "running") abortCapture("Canceled: microphone interrupted");
    };
    stream.getAudioTracks()[0].onended = () => {
      abortCapture();
      mic = null;
      ctx.close();
      setStatus("Microphone stopped", true);
      render();
    };
    mic = { ctx, node };
    if (ready) setStatus("Ready");
  } catch (err) {
    if (stream) stream.getTracks().forEach((track) => track.stop());
    if (ctx) ctx.close();
    setStatus(`Microphone unavailable: ${err.message}`, true);
  }
  micStarting = false;
  render();
}

function onCaptured({ data }) {
  if (!capture || !link || data.gen !== capture.gen) return;
  if (data.kind === "pcm") {
    if (link.queue.length >= MAX_QUEUED - 1) {
      abortCapture("Canceled: the connection is too slow", true);
    } else {
      enqueue({ bytes: encodePcm(data.pcm), uid: capture.uid, kind: "pcm" });
    }
  } else {
    const doneUid = capture.uid;
    capture = null;
    if (!enqueue({ bytes: encodeJson({ t: "stop", uid: doneUid }), uid: doneUid, kind: "stop" })) {
      return;
    }
    awaitingDoneUid = doneUid;
    finalizing = true;
    setStatus("Finalizing…");
    render();
  }
}

// --- Hold, Cancel, Send ---

async function onHoldDown(e) {
  // A flushing capture has not queued its stop yet, so the next one must wait.
  if (!canHold() || capture || activePointerId !== null || e.button !== 0) return;
  activePointerId = e.pointerId;
  $("hold").setPointerCapture(e.pointerId);
  render();
  if (mic.ctx.state !== "running") {
    try {
      await mic.ctx.resume();
    } catch (err) {
      setStatus(`Microphone unavailable: ${err.message}`, true);
      return;
    }
    if (activePointerId !== e.pointerId || capture || !canHold()) return;
  }
  uid += 1;
  captureGen += 1;
  finalizing = false;
  awaitingDoneUid = null;
  sendableUid = null;
  if (!enqueue({ bytes: encodeJson({ t: "start", uid }), uid, kind: "start" })) {
    activePointerId = null;
    return;
  }
  capture = { uid, gen: captureGen, flushing: false };
  mic.node.port.postMessage({ cmd: "start", gen: captureGen });
  setDraft("", "");
  setStatus("Listening…");
  render();
}

function onHoldUp(e) {
  if (e.pointerId !== activePointerId) return;
  activePointerId = null;
  if (capture) {
    capture.flushing = true;
    mic.node.port.postMessage({ cmd: "flush", gen: capture.gen });
  }
  render();
}

// Tells the PC to drop an utterance, skipping unsent frames for it still queued here.
function sendCancel(target) {
  if (!link) return;
  let droppedStart = false;
  link.queue = link.queue.filter((frame) => {
    if (frame.uid !== target) return true;
    if (frame.kind === "start") droppedStart = true;
    return false;
  });
  if (!droppedStart) {
    enqueue({ bytes: encodeJson({ t: "cancel", uid: target }), uid: target, kind: "cancel" });
  }
}

function abortCapture(text, isError) {
  activePointerId = null;
  if (capture) {
    const { uid: target, gen } = capture;
    capture = null;
    captureGen += 1;
    awaitingDoneUid = null;
    mic.node.port.postMessage({ cmd: "cancel", gen });
    sendCancel(target);
    if (text && link) setStatus(text, isError);
  }
  render();
}

function onCancel() {
  if (capture) {
    abortCapture("Canceled");
  } else if (finalizing) {
    finalizing = false;
    awaitingDoneUid = null;
    sendableUid = null;
    sendCancel(uid);
    if (link) setStatus("Canceled");
    render();
  }
}

function onSend() {
  if (!canSend()) return;
  const targetUid = sendableUid;
  sendableUid = null;
  if (!enqueue({ bytes: encodeJson({ t: "send_enter", uid: targetUid }), uid: targetUid, kind: "send_enter" })) {
    return;
  }
  enterPending = true;
  setStatus("Sending…");
  render();
}

async function init() {
  const params = new URLSearchParams(location.hash.slice(1));
  history.replaceState(null, "", location.pathname);
  addEventListener("hashchange", () => location.reload()); // a new pairing URL in this tab

  const hold = $("hold");
  hold.addEventListener("pointerdown", onHoldDown);
  hold.addEventListener("pointerup", onHoldUp);
  hold.addEventListener("pointercancel", (e) => {
    if (e.pointerId === activePointerId) abortCapture("Canceled");
  });
  hold.addEventListener("contextmenu", (e) => e.preventDefault());
  $("enable-mic").addEventListener("click", enableMic);
  $("cancel").addEventListener("click", onCancel);
  $("send").addEventListener("click", onSend);
  $("reconnect").addEventListener("click", connect);
  document.addEventListener("visibilitychange", () => {
    if (document.visibilityState === "hidden") abortCapture("Canceled");
    else if (ready) requestWakeLock();
  });

  if (!params.get("c") || !params.get("t")) {
    setStatus("Scan the QR code shown by rtt dictate --remote", true);
    return;
  }
  try {
    await loadTailcat();
  } catch (err) {
    setStatus(`Could not load: ${err.message}`, true);
    return;
  }
  credentials = { addr: params.get("c"), token: params.get("t") };
  await connect();
}

init();
