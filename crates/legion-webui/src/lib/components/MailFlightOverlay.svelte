<script lang="ts">
  /**
   * 传呼飞行覆盖层 —— 画「一封信被投向对方」的光球弧线（纯表现，不改发信逻辑）。
   *
   * ## 它画的是什么（语义别夸大）
   *
   * 工具调用 `send_msg` 触发的那一刻画一条光球弧线：从发信 agent 行飞向收件 agent 行。
   * 到达时收件人头像亮一下暖环 + 冒一个「已投递邮局」气泡。
   * ⚠️ 这是「投进邮局」不是「对方收到」—— 文案与 `flight.ts` 头注释同口径。
   *
   * ## 坐标怎么来
   *
   * 两个端点都从 DOM 量：`[data-mail-agent="<id>"]` 的头像元素。
   * 量不到（折叠态 / 还没加载 / agent 不在列表）→ 直接出队，不画。
   * 用 `fixed` 覆盖层 + 视口坐标，跟滚动无关。
   *
   * ## 动画
   *
   * 光球沿 SVG 二次贝塞尔飞（`offset-path`），虚线尾迹是同一条 path 的静态描边。
   * `prefers-reduced-motion` 下不飞，只在终点静态亮一下环（信息不丢，动效去掉）。
   */
  import { onMount, untrack } from "svelte";
  import { t } from "$lib/i18n/index.svelte";
  import type { ActiveFlight } from "$lib/mail/flight.svelte";

  let {
    flights,
    onDone,
  }: {
    flights: ActiveFlight[];
    onDone: (callId: string) => void;
  } = $props();

  type Placed = ActiveFlight & {
    x1: number;
    y1: number;
    x2: number;
    y2: number;
  };

  let placed = $state<Placed[]>([]);
  /** 已经到达、正在展示落点反馈的（callId → 坐标）—— 落点反馈比球体多留一会儿 */
  let landed = $state<Array<{ callId: string; to: string; x: number; y: number }>>([]);

  const FLIGHT_MS = 900;
  const LAND_MS = 1600;

  function avatarCenter(id: string): { x: number; y: number } | null {
    const el = document.querySelector(`[data-mail-agent="${CSS.escape(id)}"]`);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    if (r.width === 0 && r.height === 0) return null;
    return { x: r.left + r.width / 2, y: r.top + r.height / 2 };
  }

  function placeAndAnimate() {
    for (const f of flights) {
      if (placed.some((p) => p.callId === f.callId)) continue;
      const a = avatarCenter(f.from);
      const b = avatarCenter(f.to);
      if (!a || !b) {
        // 端点看不见 → 不出动画，但要把这条出队，别卡在队列里
        onDone(f.callId);
        continue;
      }
      placed = [
        ...placed,
        { ...f, x1: a.x, y1: a.y, x2: b.x, y2: b.y },
      ];

      const reduce = window.matchMedia?.("(prefers-reduced-motion: reduce)").matches;
      if (reduce) {
        // 系统关动效：不飞，直接落点反馈
        window.setTimeout(() => {
          showLanded(f, b);
          drop(f.callId);
        }, 0);
      } else {
        window.setTimeout(() => {
          showLanded(f, b);
        }, FLIGHT_MS);
        window.setTimeout(() => drop(f.callId), FLIGHT_MS + LAND_MS);
      }
    }
    // 清理队列里已被删但还留在 placed 的（防御：外部 dismiss）
    const live = new Set(flights.map((f) => f.callId));
    placed = placed.filter((p) => live.has(p.callId));
  }

  function showLanded(f: ActiveFlight, at: { x: number; y: number }) {
    landed = [...landed, { callId: f.callId, to: f.to, x: at.x, y: at.y }];
    window.setTimeout(() => {
      landed = landed.filter((l) => l.callId !== f.callId);
    }, LAND_MS);
  }

  function drop(callId: string) {
    placed = placed.filter((p) => p.callId !== callId);
    onDone(callId);
  }

  /** 二次贝塞尔的控制点：两端中点往上拱一点，成一条弧 */
  function control(p: Placed): { x: number; y: number } {
    const mx = (p.x1 + p.x2) / 2;
    const my = (p.y1 + p.y2) / 2;
    const dx = p.x2 - p.x1;
    const dy = p.y2 - p.y1;
    const len = Math.hypot(dx, dy) || 1;
    // 法线方向拱起，幅度随距离但有上限（避免近距离拱成夸张大圈）
    const lift = Math.min(70, Math.max(18, len * 0.22));
    return { x: mx + (-dy / len) * lift, y: my + (dx / len) * lift };
  }

  function pathOf(p: Placed): string {
    const c = control(p);
    return `M ${p.x1} ${p.y1} Q ${c.x} ${c.y} ${p.x2} ${p.y2}`;
  }

  $effect(() => {
    // 读 flights 触发响应式；untrack 里做 DOM 量测和队列变更，避免 effect 自激
    const fs = flights;
    untrack(() => placeAndAnimate());
  });
</script>

<div class="mail-flight-layer" aria-hidden="true">
  {#each placed as p (p.callId)}
    {@const d = pathOf(p)}
    <!-- 虚线尾迹：静态整条弧 -->
    <svg class="trail" width="100%" height="100%">
      <path {d} fill="none" stroke="var(--brand-line)" stroke-width="1" stroke-dasharray="3 4" />
    </svg>
    <!-- 光球：沿同一条弧飞，offset-distance 0→100% -->
    <div
      class="orb"
      style:offset-path="path('{d}')"
      style:animation-duration="{FLIGHT_MS}ms"
    ></div>
  {/each}

  {#each landed as l (l.callId)}
    <div class="landing" style:left="{l.x}px" style:top="{l.y}px">
      <span class="ring"></span>
      <span class="bubble">{t().mailFlight.delivered}</span>
    </div>
  {/each}
</div>

<style>
  .mail-flight-layer {
    position: fixed;
    inset: 0;
    z-index: 60;
    pointer-events: none;
    overflow: hidden;
  }
  .trail {
    position: absolute;
    inset: 0;
    animation: trail-in 400ms ease-out both;
  }
  .orb {
    position: absolute;
    top: 0;
    left: 0;
    width: 14px;
    height: 14px;
    /* spacing-exempt: -7px = 光球半径(7px)的负偏移，用来把球心钉在 offset-path 坐标上；拉到 --sp-1 会偏 4px 不再居中 */
    margin: -7px 0 0 -7px;
    border-radius: 50%;
    /* token-exempt: 辉光球的径向渐变是纯装饰、不随主题变；末端必须是带 alpha 的透明色渐变到无 */
    background: radial-gradient(
      circle,
      /* token-exempt: 渐变中心高光，纯白，不是语义色 */
      #fff 0%,
      var(--primary) 45%,
      /* token-exempt: 渐变末端透明，必须是带 alpha 的同色，token 表里没有带 alpha 的透明色 */
      rgba(245, 165, 36, 0) 72%
    );
    box-shadow: 0 0 12px 3px var(--brand-line);
    offset-rotate: 0deg; /* 旋转对称，不需要朝向 */
    animation: fly linear both;
  }
  @keyframes fly {
    from {
      offset-distance: 0%;
      opacity: 0;
    }
    10% {
      opacity: 1;
    }
    90% {
      opacity: 1;
    }
    to {
      offset-distance: 100%;
      opacity: 0;
    }
  }
  @keyframes trail-in {
    from {
      opacity: 0;
    }
    to {
      opacity: 1;
    }
  }
  .landing {
    position: absolute;
    transform: translate(-50%, -50%);
    display: flex;
    align-items: center;
  }
  .ring {
    position: absolute;
    /* spacing-exempt: -20px = 环半径(40px/2)。.landing 是 0×0（两个子元素都 absolute），
       translate(-50%,-50%) 对 0 尺寸无效，.ring 水平走 static position 落在 content-box 起点，
       环心因此偏右 20px。负 margin 把环心拉回锚点(头像中心)；垂直方向 dy 已由 align-items:center
       归零，无需动。真机/CDP 量：改前 dx=20 → 改后 dx=0。 */
    margin-left: -20px;
    width: 40px;
    height: 40px;
    border-radius: 50%;
    border: 2px solid var(--primary);
    animation: ring-pulse 1600ms ease-out both;
  }
  @keyframes ring-pulse {
    0% {
      transform: scale(0.5);
      opacity: 0;
    }
    25% {
      opacity: 1;
    }
    100% {
      transform: scale(1.15);
      opacity: 0;
    }
  }
  .bubble {
    position: absolute;
    left: 26px;
    top: -10px;
    white-space: nowrap;
    font-size: var(--fs-meta);
    color: var(--text-2);
    background: var(--pane-2);
    border: 1px solid var(--border);
    border-radius: var(--r-sm);
    padding: var(--sp-hair) var(--sp-2);
    animation: bubble-in 1600ms ease-out both;
  }
  @keyframes bubble-in {
    0% {
      opacity: 0;
      transform: translateX(-6px);
    }
    15%,
    75% {
      opacity: 1;
      transform: translateX(0);
    }
    100% {
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    /* 关动效：不画飞行球和尾迹，落点反馈改为静态短暂显示 */
    .trail,
    .orb {
      display: none;
    }
    .ring,
    .bubble {
      animation-duration: 1ms;
    }
    .bubble {
      opacity: 1;
    }
  }
</style>
