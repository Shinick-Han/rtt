// Wire format shared with the PC: [kind: u8][len: u32 BE][payload].
// 0x01 carries UTF-8 JSON both ways, 0x02 carries 16 kHz mono i16 LE PCM to the PC.
const KIND_JSON = 0x01;
const KIND_PCM = 0x02;
const HEADER = 5;
const MAX_JSON = 4096;

function encode(kind, payload) {
  const frame = new Uint8Array(HEADER + payload.length);
  frame[0] = kind;
  new DataView(frame.buffer).setUint32(1, payload.length);
  frame.set(payload, HEADER);
  return frame;
}

export const encodeJson = (msg) => encode(KIND_JSON, new TextEncoder().encode(JSON.stringify(msg)));
export const encodePcm = (buffer) => encode(KIND_PCM, new Uint8Array(buffer));

// Reassembles JSON messages from arbitrarily split or merged TCP chunks.
export class MessageDecoder {
  constructor() {
    this.pending = new Uint8Array(0);
  }

  push(chunk) {
    const buf = new Uint8Array(this.pending.length + chunk.length);
    buf.set(this.pending);
    buf.set(chunk, this.pending.length);
    const view = new DataView(buf.buffer);
    const messages = [];
    let at = 0;
    while (buf.length - at >= HEADER) {
      const len = view.getUint32(at + 1);
      if (buf[at] !== KIND_JSON || len > MAX_JSON) throw new Error("Unexpected data from the PC");
      const end = at + HEADER + len;
      if (buf.length < end) break;
      messages.push(JSON.parse(new TextDecoder().decode(buf.subarray(at + HEADER, end))));
      at = end;
    }
    this.pending = buf.slice(at);
    return messages;
  }
}
