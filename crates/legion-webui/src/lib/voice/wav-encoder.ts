/**
 * PCM → WAV 编码（issue #1490 B 阶段）—— 前端麦克风录音落成 ASR 能吃的格式。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么自己拼 WAV，不用 MediaRecorder
 * ══════════════════════════════════════════════════════════════
 *
 * 浏览器 MediaRecorder 默认出 webm(opus)，而 `legion-asr` 只收 WAV / Ogg Opus。
 * 让后端扩展收 webm 要动更多；这里直接走 Web Audio 的 PCM（A 阶段 AnalyserNode
 * 已经有那条流），float → int16 + 标准 44 字节 WAV 头，纯函数、可单测。
 *
 * ⚠️ 头布局必须对齐后端 `media_common::parse_wav`：
 *   RIFF(0..4) / size(4..8) / WAVE(8..12) / fmt (12..16) / fmtSize(16..20)
 *   / audioFormat(20..22) / channels(22..24) / sampleRate(24..28)
 *   / byteRate(28..32) / blockAlign(32..34) / bits(34..36)
 *   / data(36..40) / dataSize(40..44) / PCM(44..)
 * 全小端。sampleRate 用 24000，跟后端测试夹具一致（parse_wav 不挑采样率，
 * 但对齐一个常见值，dgc 那边也认）。
 */

/** 目标采样率 —— 跟 media_common 测试夹具一致 */
export const WAV_SAMPLE_RATE = 24000;

/**
 * 把 Web Audio 的 float PCM（[-1,1]）转成单声道 16bit WAV。
 *
 * @param samples 交错前的单声道 float 采样（AudioWorklet / ScriptProcessor 采出来的）
 * @param sampleRate 实际采样率
 * @returns 带 44 字节头的 WAV bytes
 */
export function encodeWav(samples: Float32Array, sampleRate = WAV_SAMPLE_RATE): Uint8Array {
  const numChannels = 1;
  const bitsPerSample = 16;
  const bytesPerSample = bitsPerSample / 8;
  const blockAlign = numChannels * bytesPerSample;
  const dataBytes = samples.length * bytesPerSample;
  const buffer = new ArrayBuffer(44 + dataBytes);
  const view = new DataView(buffer);

  const writeAscii = (offset: number, s: string) => {
    for (let i = 0; i < s.length; i++) view.setUint8(offset + i, s.charCodeAt(i));
  };

  writeAscii(0, "RIFF");
  view.setUint32(4, 36 + dataBytes, true); // RIFF size = 文件长 - 8
  writeAscii(8, "WAVE");
  writeAscii(12, "fmt ");
  view.setUint32(16, 16, true); // fmt chunk size（PCM 固定 16）
  view.setUint16(20, 1, true); // audioFormat = 1 (PCM)
  view.setUint16(22, numChannels, true);
  view.setUint32(24, sampleRate, true);
  view.setUint32(28, sampleRate * blockAlign, true); // byteRate
  view.setUint16(32, blockAlign, true);
  view.setUint16(34, bitsPerSample, true);
  writeAscii(36, "data");
  view.setUint32(40, dataBytes, true);

  // float → int16，削波到 [-1,1] 防溢出
  let off = 44;
  for (let i = 0; i < samples.length; i++) {
    const s = Math.max(-1, Math.min(1, samples[i]));
    // 负数用 0x8000，正数用 0x7FFF（标准 PCM16 转换）
    view.setInt16(off, s < 0 ? s * 0x8000 : s * 0x7fff, true);
    off += 2;
  }
  return new Uint8Array(buffer);
}

/**
 * Uint8Array → base64（分块，避免 apply 参数上限 / 大数组爆栈）。
 * 走 IPC 传 WAV bytes 用。
 */
export function bytesToBase64(bytes: Uint8Array): string {
  let binary = "";
  const CHUNK = 0x8000;
  for (let i = 0; i < bytes.length; i += CHUNK) {
    binary += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return btoa(binary);
}
