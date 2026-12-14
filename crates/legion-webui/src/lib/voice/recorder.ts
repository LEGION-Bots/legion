/**
 * 麦克风采集 —— 真 MediaStream + AnalyserNode 音量 + PCM 录音（issue #1490 B 阶段）。
 *
 * ══════════════════════════════════════════════════════════════
 * 一条流，两路消费（关键：别开两次麦）
 * ══════════════════════════════════════════════════════════════
 *
 *   MediaStream ─┬─> AnalyserNode  → RMS → 外圈波动（可视化）
 *                └─> ScriptProcessor → 收集 float PCM → 松开时拼 WAV 送 ASR
 *
 * 生命周期：start() 申请 getUserMedia，stop() 立即 track.stop() + ctx.close()
 * 并**返回录到的 PCM**。⚠️ 竞态：授权异步，用户可能在授权回来前就松手 ——
 * token 作废那次请求，拿到流后立刻关掉，绝不漏一个开着灯的麦。
 */

export type Recorder = {
  /** 开始采集（音量回调 + PCM 收集），注入 getUserMedia 便于探针喂合成流 */
  start: (onLevel: (level: number) => void, getUserMedia?: () => Promise<MediaStream>) => Promise<void>;
  /** 停麦、释放资源，返回录到的 PCM（可能为空：没授权/没采到） */
  stop: () => Float32Array;
  readonly active: boolean;
};

const GAIN = 6.0;
const ATTACK = 0.5;
const RELEASE = 0.12;
const BUFFER_SIZE = 4096;

export function createRecorder(): Recorder {
  let stream: MediaStream | null = null;
  let ctx: AudioContext | null = null;
  let source: MediaStreamAudioSourceNode | null = null;
  let analyser: AnalyserNode | null = null;
  let processor: ScriptProcessorNode | null = null;
  let raf = 0;
  let token = 0;
  let smoothed = 0;
  const chunks: Float32Array[] = [];

  function stop(): Float32Array {
    token++; // 作废在途 start
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    // ScriptProcessor 要先断开，否则 dispose 时可能还在回调里写 chunks
    try {
      processor?.disconnect();
      source?.disconnect();
      analyser?.disconnect();
    } catch {
      /* 已经断了 */
    }
    processor = null;
    source = null;
    analyser = null;
    for (const t of stream?.getTracks() ?? []) t.stop();
    stream = null;
    void ctx?.close().catch(() => {});
    ctx = null;
    smoothed = 0;

    if (chunks.length === 0) return new Float32Array(0);
    const total = chunks.reduce((n, c) => n + c.length, 0);
    const out = new Float32Array(total);
    let off = 0;
    for (const c of chunks) {
      out.set(c, off);
      off += c.length;
    }
    chunks.length = 0;
    return out;
  }

  async function start(
    onLevel: (level: number) => void,
    getUserMedia: () => Promise<MediaStream> = () => navigator.mediaDevices.getUserMedia({ audio: true }),
  ) {
    const mine = ++token;
    chunks.length = 0;
    let s: MediaStream;
    try {
      s = await getUserMedia();
    } catch {
      return; // 拒绝授权 / 没设备：静默降级，外圈停最小
    }
    if (mine !== token) {
      for (const t of s.getTracks()) t.stop(); // 授权期间已松手，立刻关流
      return;
    }
    stream = s;
    const AudioCtx =
      globalThis.AudioContext ??
      (globalThis as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) {
      stop();
      return;
    }
    ctx = new AudioCtx();
    source = ctx.createMediaStreamSource(s);
    analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    source.connect(analyser);

    // ── 音量可视化（A 阶段链路原样保留）──
    const buf = new Uint8Array(analyser.fftSize);
    const tick = () => {
      if (!analyser) return;
      analyser.getByteTimeDomainData(buf);
      let sum = 0;
      for (let i = 0; i < buf.length; i++) {
        const v = (buf[i] - 128) / 128;
        sum += v * v;
      }
      const rms = Math.sqrt(sum / buf.length) * GAIN;
      const level = Math.max(0, Math.min(1, rms));
      smoothed += (level - smoothed) * (level > smoothed ? ATTACK : RELEASE);
      onLevel(smoothed);
      raf = requestAnimationFrame(tick);
    };
    raf = requestAnimationFrame(tick);

    // ── PCM 收集（B 阶段新增，与音量共用同一条流）──
    // ScriptProcessor 已 deprecated 但 WebView2/WebKit 都支持；AudioWorklet 要单独 module 文件，
    // 对一个输入框语音不值得。onaudio 在主线程，BUFFER_SIZE=4096 约 85ms@48k。
    processor = ctx.createScriptProcessor(BUFFER_SIZE, 1, 1);
    processor.onaudioprocess = (e) => {
      const input = e.inputBuffer.getChannelData(0);
      chunks.push(new Float32Array(input)); // 必须 copy：inputBuffer 会被复用
    };
    // 连到 destination 才会驱动 onaudioprocess；增益设 0 防止回放录到的声音
    const sink = ctx.createGain();
    sink.gain.value = 0;
    source.connect(processor);
    processor.connect(sink);
    sink.connect(ctx.destination);
  }

  return {
    start,
    stop,
    get active() {
      return stream !== null;
    },
  };
}
