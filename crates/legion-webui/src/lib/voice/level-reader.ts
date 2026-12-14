/**
 * 麦克风音量采集 —— 真 MediaStream + AnalyserNode（issue #1490 A 阶段）。
 *
 * ══════════════════════════════════════════════════════════════
 * 生命周期（谁申请谁释放）
 * ══════════════════════════════════════════════════════════════
 *
 * start() 申请 getUserMedia，stop() 立即 track.stop() + audioCtx.close()。
 * ⚠️ 竞态：授权是异步的，用户可能在授权回来前就松手 —— 用 token 作废那次
 *    请求，拿到流后立刻关掉，绝不漏一个开着灯麦克风。
 *
 * ⚠️ 本阶段只做**音量可视化**，不做识别 / 录音上传（A 口径）。
 *    真接 ASR 时这路 stream 应与录音共用同一条，别开两次麦。
 */

export type LevelReader = {
  /** 启动采集，回调收到 0..1 的平滑音量 */
  start: (onLevel: (level: number) => void) => Promise<void>;
  /** 停麦并释放所有资源；幂等 */
  stop: () => void;
  readonly active: boolean;
};

const GAIN = 6.0; // 说话 RMS 常在 0.02~0.15，放大到能看见的区间
const ATTACK = 0.5; // 上升快
const RELEASE = 0.12; // 下降慢（不然抖成锯齿）

/**
 * 造一个音量采集器。注入 getUserMedia 便于单测 / 探针喂合成流。
 */
export function createLevelReader(
  getUserMedia: (constraints: MediaStreamConstraints) => Promise<MediaStream> = (c) =>
    navigator.mediaDevices.getUserMedia(c),
): LevelReader {
  let stream: MediaStream | null = null;
  let ctx: AudioContext | null = null;
  let raf = 0;
  let token = 0;
  let smoothed = 0;

  function stop() {
    token++; // 作废在途的 start
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
    for (const t of stream?.getTracks() ?? []) t.stop();
    stream = null;
    void ctx?.close().catch(() => {});
    ctx = null;
    smoothed = 0;
  }

  async function start(onLevel: (level: number) => void) {
    const mine = ++token;
    let s: MediaStream;
    try {
      s = await getUserMedia({ audio: true });
    } catch {
      // 拒绝授权 / 没设备：静默降级，录音态外圈停在最小，不崩
      return;
    }
    if (mine !== token) {
      // 授权期间已松手 —— 立刻关掉这条流，不漏麦
      for (const t of s.getTracks()) t.stop();
      return;
    }
    stream = s;
    const AudioCtx = globalThis.AudioContext ?? (globalThis as unknown as { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
    if (!AudioCtx) {
      stop();
      return;
    }
    ctx = new AudioCtx();
    const src = ctx.createMediaStreamSource(s);
    const analyser = ctx.createAnalyser();
    analyser.fftSize = 1024;
    src.connect(analyser);
    const buf = new Uint8Array(analyser.fftSize);

    const tick = () => {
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
  }

  return {
    start,
    stop,
    get active() {
      return stream !== null;
    },
  };
}
