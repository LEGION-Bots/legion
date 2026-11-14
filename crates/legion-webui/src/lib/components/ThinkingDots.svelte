<script lang="ts">
  /**
   * ⭐ **thinking 时的三点指示器**（2026-11-14，煊定「小而正确」）。
   *
   * ══════════════════════════════════════════════════════════════
   * 为什么需要它
   * ══════════════════════════════════════════════════════════════
   * 库自带的 thinking 姿态在 32px 下**几乎隐形**。实测各分量的实际幅度：
   *
   * | 动作 | 参数 | 32px 下的实际位移 |
   * |---|---|---|
   * | 歪头 | `roll = -5°` | 眼珠挪约 **2px** |
   * | 眼珠偏右 | `gazeX = 0.55` | 挪约 **1px** |
   * | 眯眼 | `squintL/R` | 眼珠缩小几个像素 |
   * | 侧转 | `yaw +0.12` | 头转 7°，圆脸上看不出来 |
   *
   * ⇒ 这套动作加起来在 32px 下读不出「它在思考」。
   *    这不是把动画做粗能解决的，需要**新增一个表达通道**。
   *
   * ══════════════════════════════════════════════════════════════
   * ⚠️ 为什么是三个点，不是更酷的「Circular Scribble」
   * ══════════════════════════════════════════════════════════════
   * 煊研究出这类「一团乱麻」动画叫 **Circular Scribble**（一般表示认知过载），
   * 而且指出它的精髓在**三张不同线团随机切换**（单张 rotate 出不来噪点感）。
   *
   * 我做了对照实验验证（2026-11-14）：
   *
   * | 方案 | 32px 下 |
   * |---|---|
   * | 单张线团旋转 | 一坨深色东西 |
   * | **三张随机切换** | **也是一坨，和上面肉眼分辨不出** |
   * | `feTurbulence` ink 位移 | 96px 下是「毛边」，但更像「画糊了」；32px 下**完全消失** |
   * | **三个点** | **一眼看懂** |
   *
   * ⇒ 结论：**ink 笔触的细节在 32px 根本活不下来。**
   *    三个点不是妥协 —— 判据是「**状态指示**」优先于「艺术表达」，
   *    而且它零学习成本（所有聊天产品的通用语言）、纯 CSS 零 JS。
   *
   * ⚠️ Circular Scribble 留给将来的**大尺寸**场景（64px+ 的 AvatarPickerDialog 预览），
   *    那时 ink 笔触才活得下来。**不要在 32px 上再试一次**。
   *
   * ══════════════════════════════════════════════════════════════
   * 实现约束
   * ══════════════════════════════════════════════════════════════
   * ① **纯 CSS 动画**（`@keyframes`）—— 不用 `setInterval` 改 DOM。
   *    Circular Scribble 那套每 100ms 改一次 transform，9 个头像同时跑就是
   *    每秒 90 次 DOM 写入；三个点用 CSS 交给合成器，主线程零成本。
   * ② **`prefers-reduced-motion` 时静止** —— 三点闪烁对前庭敏感用户不友好。
   *    静止时三点全部可见（不是全灭），语义仍然是「在处理」。
   * ③ **`aria-hidden`** —— 它是纯装饰。真正要读屏用户知道的「在思考」
   *    由旁边的 `TurnStatus` 负责，这里重复播报只会吵。
   */
  let {
    /** 头像边长（px）—— 三点的大小和位置都按它算 */
    size = 32,
    /** 显示 / 隐藏。调用方传 `mood === "thinking"` */
    active = false,
  }: {
    size?: number;
    active?: boolean;
  } = $props();

  /**
   * 三点整体的宽 / 高 / 单点直径 / 间距。
   *
   * ⚠️ 这些是**按比例的**，不是固定值 —— 头像有 32 / 40 / 64 几档，
   *    固定像素会让小尺寸显得笨重、大尺寸显得渺小。
   *
   * 比例依据：32px 下点直径约 2.6px（低于 2px 就看不清了），
   * 整组宽约 13px（约头像的 40%）。
   */
  const dot = $derived(Math.max(2.4, Math.round(size * 0.105 * 10) / 10));
  const gap = $derived(Math.max(1.6, Math.round(size * 0.072 * 10) / 10));
  const boxW = $derived(dot * 3 + gap * 2);
  const boxH = $derived(dot);

  /**
   * 位置：右上角，**大部分悬在头像外**，只压一点点边。
   *
   * ⚠️ 为什么不干脆放正中间或压更多 —— 头像本体是有信息的（表情、眼神），
   *    盖住它就得不偿失。悬在外面还顺带传达了「想法从它那儿冒出来」。
   */
  const offsetX = $derived(-Math.round(size * 0.16));
  const offsetY = $derived(-Math.round(size * 0.18));
</script>

{#if active}
  <span
    class="thinking-dots"
    aria-hidden="true"
    style="
      --dot: {dot}px;
      --gap: {gap}px;
      width: {boxW}px;
      height: {boxH}px;
      right: {offsetX}px;
      top: {offsetY}px;
    "
  >
    <span class="d d1"></span>
    <span class="d d2"></span>
    <span class="d d3"></span>
  </span>
{/if}

<style>
  /**
   * ⚠️ `position: absolute` + `pointer-events: none` ——
   *    它只是装饰，绝不能拦住头像/侧栏项的点击。
   */
  .thinking-dots {
    position: absolute;
    display: flex;
    align-items: center;
    gap: var(--gap);
    pointer-events: none;
    /* 保证在头像之上（库渲染的 canvas/scene 会自己开层） */
    z-index: 1;
    /**
     * ⚠️ **光晕是必须的**（实测：第一版没加，三点压在橙色头像上几乎看不见）。
     *
     * 三点的色是 `--accent`（棕色），压在同为暖色的头像上对比度不够。
     * 用 `drop-shadow` 描一圈背景色，等于给每个点加了一圈「白边」，
     * 但**不产生可见的容器形状** —— 比加 pill 底色轻得多。
     */
    filter: drop-shadow(0 0 1px var(--background)) drop-shadow(0 0 1px var(--background));
  }

  .d {
    width: var(--dot);
    height: var(--dot);
    border-radius: 50%;
    background: var(--accent);
    /*
     * ⚠️ 起始 `opacity` 不能是 0 ——
     * `animation-fill-mode: both` 之前的那一帧会闪一下全灭。
     * 给个中间值，动画起来才自然。
     *
     * ## 为什么闪烁用 `opacity` 而不是 `transform: scale()`
     *
     * 32px 下点直径只有 2.6px —— **scale 会让它糊掉**（抗锯齿把 2px 变成一个灰团）。
     * 而 opacity 改的是透明度，形状本身不变，小尺寸下更干净。
     */
    opacity: 0.45;
  }

  /*
   * 依次闪烁 —— 错开 1/3 个周期。
   *
   * 周期 1.25s：比常见的 1.4s 略快，因为头像只有 32px，
   * 太慢会让人怀疑「是不是卡住了」。
   */
  .d1 {
    animation: think-blink 1.25s ease-in-out infinite;
  }
  .d2 {
    animation: think-blink 1.25s ease-in-out 0.22s infinite;
  }
  .d3 {
    animation: think-blink 1.25s ease-in-out 0.44s infinite;
  }

  @keyframes think-blink {
    0%,
    100% {
      opacity: 0.3;
    }
    35% {
      opacity: 1;
    }
  }

  /**
   * ⚠️ 前庭敏感 / 偏头痛用户：**静止但保持可见**。
   *
   * 不能设成 `opacity: 0`（那就等于没了，用户以为卡住）；
   * 也不能全靠 `display:none`（那连「在思考」这个信息都没了）。
   * ⇒ 三点全亮，语义保留，只是不动。
   */
  @media (prefers-reduced-motion: reduce) {
    .d1,
    .d2,
    .d3 {
      animation: none;
      opacity: 0.8;
    }
  }
</style>
