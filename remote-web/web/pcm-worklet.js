// Captures one utterance at a time as 16 kHz mono i16 chunks tagged with its generation.
const OUT_RATE = 16000;
const FRAME = 320; // 20 ms

class PcmWorklet extends AudioWorkletProcessor {
  constructor() {
    super();
    this.active = false;
    this.port.onmessage = ({ data: { cmd, gen } }) => {
      if (cmd === "start") {
        this.gen = gen;
        this.active = true;
        this.phase = 0; // next output position, in input samples from the block start
        this.prevSample = 0;
        this.frame = new Int16Array(FRAME);
        this.filled = 0;
      } else if (this.active && gen === this.gen) {
        this.active = false;
        if (cmd === "flush") {
          if (this.filled > 0) this.emit(this.frame.slice(0, this.filled));
          this.port.postMessage({ kind: "flushed", gen });
        }
      }
    };
  }

  emit(samples) {
    this.port.postMessage({ kind: "pcm", gen: this.gen, pcm: samples.buffer }, [samples.buffer]);
  }

  process(inputs) {
    const input = inputs[0][0];
    if (!this.active || !input) return true;
    const step = sampleRate / OUT_RATE;
    const last = input.length - 1;
    // phase lies in [-1, 0) when the next output falls between two blocks.
    while (this.phase <= last) {
      const i = Math.floor(this.phase);
      const a = i < 0 ? this.prevSample : input[i];
      const b = i < last ? input[i + 1] : a;
      const s = Math.max(-1, Math.min(1, a + (b - a) * (this.phase - i)));
      this.frame[this.filled++] = Math.round(s * 32767);
      if (this.filled === FRAME) {
        this.emit(this.frame);
        this.frame = new Int16Array(FRAME);
        this.filled = 0;
      }
      this.phase += step;
    }
    this.phase -= input.length;
    this.prevSample = input[last];
    return true;
  }
}

registerProcessor("pcm-worklet", PcmWorklet);
