import { describe, it, expect } from "vitest";
import { encodeWav, bytesToBase64, WAV_SAMPLE_RATE } from "./wav-encoder";

function u16(b: Uint8Array, off: number) {
  return b[off] | (b[off + 1] << 8);
}
function u32(b: Uint8Array, off: number) {
  return b[off] | (b[off + 1] << 8) | (b[off + 2] << 16) | (b[off + 3] << 24);
}
function ascii(b: Uint8Array, off: number, n: number) {
  return String.fromCharCode(...b.subarray(off, off + n));
}

describe("encodeWav（对齐后端 parse_wav 的判据）", () => {
  it("空采样也出 44 字节合法头", () => {
    const w = encodeWav(new Float32Array(0));
    expect(w.length).toBe(44);
    expect(ascii(w, 0, 4)).toBe("RIFF");
    expect(ascii(w, 8, 4)).toBe("WAVE");
    expect(ascii(w, 12, 4)).toBe("fmt ");
    expect(ascii(w, 36, 4)).toBe("data");
    expect(u32(w, 4)).toBe(36); // RIFF size = 36 + 0
    expect(u32(w, 40)).toBe(0); // data size
  });

  it("★ 头字段布局正确（后端 parse_wav 逐字节读这些位置）", () => {
    const w = encodeWav(new Float32Array(100));
    expect(u16(w, 20)).toBe(1); // PCM
    expect(u16(w, 22)).toBe(1); // mono
    expect(u32(w, 24)).toBe(WAV_SAMPLE_RATE); // sampleRate
    expect(u32(w, 28)).toBe(WAV_SAMPLE_RATE * 2); // byteRate = rate * blockAlign
    expect(u16(w, 32)).toBe(2); // blockAlign
    expect(u16(w, 34)).toBe(16); // bits
    expect(u32(w, 4)).toBe(36 + 200); // RIFF size
    expect(u32(w, 40)).toBe(200); // data size = 100 samples * 2 bytes
  });

  it("PCM 长度 = 44 + 2×采样数", () => {
    const w = encodeWav(new Float32Array(1234));
    expect(w.length).toBe(44 + 1234 * 2);
  });

  it("静音 = 0x0000，满幅正负正确映射且不溢出", () => {
    const w = encodeWav(new Float32Array([0, 1, -1, 2, -2]));
    const i16 = (off: number) => {
      const v = u16(w, off);
      return v >= 0x8000 ? v - 0x10000 : v;
    };
    expect(i16(44)).toBe(0); // 静音
    expect(i16(46)).toBe(0x7fff); // +1 → +32767
    expect(i16(48)).toBe(-0x8000); // -1 → -32768
    expect(i16(50)).toBe(0x7fff); // +2 削波到 +1
    expect(i16(52)).toBe(-0x8000); // -2 削波到 -1
  });

  it("自定义 sampleRate 透传到头（后端按 byteRate 算时长）", () => {
    const w = encodeWav(new Float32Array(48000), 48000);
    expect(u32(w, 24)).toBe(48000);
    expect(u32(w, 28)).toBe(96000);
    // parse_wav 会算出 48000*2 字节 / 96000 byteRate = 1.0 秒
  });
});

describe("bytesToBase64", () => {
  it("空数组 = 空串", () => {
    expect(bytesToBase64(new Uint8Array(0))).toBe("");
  });

  it("★ 分块不丢字节（> 0x8000 触发分块，往返一致）", () => {
    const bytes = new Uint8Array(0x8000 + 17);
    for (let i = 0; i < bytes.length; i++) bytes[i] = i % 251;
    const b64 = bytesToBase64(bytes);
    const back = Uint8Array.from(atob(b64), (c) => c.charCodeAt(0));
    expect(back.length).toBe(bytes.length);
    expect(Array.from(back)).toEqual(Array.from(bytes));
  });
});
