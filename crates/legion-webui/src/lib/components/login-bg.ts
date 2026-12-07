/**
 * 登录页背景粒子场（#1304）—— Svelte action。
 *
 * 设计稿：`docs/design/feature/login-page/v01-center-wordmark.html`（权威来源）。
 *
 * ## 四个机制 ↔ 四个关键词（煊 2026-12-07 给的）
 *
 * | 关键词 | 落在哪 | 机制 |
 * |---|---|---|
 * | 蜂群 / 涌现 / 无中心 | 场的形态 | 每点只按自己的速度漂移，没有中心也没有领队 |
 * | 连接 / 关系 / 协同 | 那些线 | 距离内连线，越近越亮 |
 * | 记忆 | 线的**亮度不等于距离** | 强度会衰减（半衰期 18s），反复靠近的线更亮 —— 赫布定律 |
 * | 智能 / 自我意识 | 点的呼吸 | Kuramoto 相位同步：固有频率各不相同，连上才互相拉近 |
 *
 * ⭐ 第四行是核心：**要跑 20~40 秒，整片才会自己开始同频呼吸**。
 * 一进来是杂乱闪烁，之后自己长出秩序 —— 「涌现」最省成本的视觉表达。
 *
 * ## ⚠️ 三条硬约束（都不是审美偏好）
 *
 * 1. **不抢眼**：粒子只做背景。密度按面积归一（不是整屏网站的默认值），
 *    关系强度有上限（永远不到满），中心留一块暗区给登录框 ——
 *    但**粒子必须能穿到字底下**，压成黑洞就成了「一圈星星围着个黑盘子」。
 * 2. **性能**：节点数按画布面积算（55~110），每帧两轮 O(n²/2) 距离计算。
 *    登录页是**一进来就立刻可见**的窗口，密度按整屏网站调会在低端机上烧风扇。
 * 3. **尊重 `prefers-reduced-motion`**：系统开了「减少动效」就只画一帧静态星图，
 *    不跑循环、不装鼠标监听。不遵守的话用户一进登录页就头晕。
 *
 * ## ⚠️ 颜色从 token 读，不在这个文件里写字面量
 *
 * 点的颜色是 `--field-dot`、线是 `--field-line`（定义在 `app.css`），
 * 底色直接读画布父元素的 `background-color`（已经是解析好的值）。
 *
 * 为什么绕这一道：`light-dark()` 这类值**取 `getPropertyValue` 拿到的是原始
 * token 串**（`light-dark(#a, #b)`），不是解析后的颜色。所以要先挂一个探针元素
 * 让浏览器自己解析，再交给 canvas 的 `fillStyle` 归一成 `#rrggbb` / `rgba()`。
 *
 * ⚠️ 副作用：这套读法依赖「画布父元素有真实的 background-color」。
 * 父元素透明时读到 `rgba(0, 0, 0, 0)`，余晖会把画面越擦越黑 ——
 * 所以组件那边根节点**必须**带 `bg-background`。
 */

/** 一帧最多推进多少秒 —— 切回标签页 / 系统休眠回来时别让点瞬移 */
const MAX_DT = 0.05;

/** 关系强度低于这个值的线不画（省掉大量几乎看不见的 stroke） */
const MIN_LINE_ALPHA = 0.004;

export type LoginFieldOptions = {
  /**
   * 中心留白围绕的元素（登录框）。
   *
   * ⭐ 暗区**跟着这个元素的尺寸算**，不是写死的径向渐变 ——
   * 登录框一改宽高，暗区自动跟着走，不用回头调魔数。
   * `null` ⇒ 退回画布中心（也够用，只是不那么贴）。
   */
  focus?: HTMLElement | null;
};

type RGB = readonly [number, number, number];

type Node = {
  x: number;
  y: number;
  vx: number;
  vy: number;
  /** 呼吸相位（弧度） */
  phase: number;
  /** 固有角频率（rad/s）—— 各不相同，靠耦合才会同步 */
  omega: number;
};

const CFG = {
  /** 每这么多像素放一个节点，再夹到 [minCount, maxCount] */
  densityPx: 9000,
  minCount: 55,
  maxCount: 110,
  /** 连线距离 = 平均间距 × 这个系数 */
  linkFactor: 1.25,
  /** 漂移速度上限 px/s */
  maxSpeed: 11,
  /** 余晖：越小尾巴越长（0.05~0.12） */
  trail: 0.09,
  /** 关系强度累积 /s */
  weightGain: 0.16,
  /** 关系强度上限 —— 不到 1，画面永远留有余地 */
  weightCap: 0.72,
  /** 关系强度半衰期（秒）—— 这就是「记忆的长度」 */
  weightHalfLife: 18,
  /** 相位耦合强度（涌现同步）—— 调大同步更快，调小更杂乱 */
  phaseK: 2.2,
  dotAlpha: 0.55,
  lineAlpha: 0.3,
  /** 鼠标扰动半径 px */
  mouseRadius: 130,
  /** 扰动强度 px/s —— 很小，只是让开路，不是推开 */
  mousePush: 26,
  /** 中心压暗强度（0 = 不压） */
  vignette: 0.2,
} as const;

/** 兜底色（token 读不到时用）—— 跟 `app.css` 的暗色值一致 */
const FALLBACK_DOT: RGB = [170, 215, 255];
const FALLBACK_LINE: RGB = [120, 180, 255];
const FALLBACK_BG: RGB = [8, 8, 10];

/**
 * 把任意合法 CSS 颜色串归一成 RGB。
 *
 * ⚠️⚠️ **不能靠 `fillStyle` 的字符串回读**（我第一版就是这么写的，实测错了）：
 * `ctx.fillStyle = "oklch(0.145 0 0)"` 之后读回来**还是 `oklch(0.145 0 0)`** ——
 * Chromium 会按原色空间序列化，不会归一到 hex。而 `app.css` 的底色恰恰是 oklch
 * （`--background` 算出来就是 `oklch(0.145 0 0)`）⇒ 旧写法直接落到 fallback，
 * **而且一声不响**：暗色下 fallback 跟真值差不到 2 个灰阶，看不出来；
 * 浅色主题下就变成「浅色页面上抹一层黑」—— 静默的错比报错坏得多。
 *
 * ⇒ 改成**真画一个像素再读回来**：`getImageData` 给的永远是 sRGB 字节，
 * 不管源串是 hex / rgb() / oklch() / color-mix()。
 *
 * ⚠️ 还要有**控制臂**：不合法的颜色串赋给 `fillStyle` 会被**静默忽略**，
 * 留着上一次的值。所以涂两遍不同哨兵色：两次读回一样 ⇒ 真被覆盖了（合法）；
 * 两次不一样 ⇒ 赋值被拒（非法）⇒ 走 fallback。
 */
function toRgb(cssColor: string, fallback: RGB): RGB {
  const c = document.createElement("canvas");
  c.width = 1;
  c.height = 1;
  const g = c.getContext("2d", { willReadFrequently: true });
  if (!g) return fallback;
  // ⚠️ TS 的控制流收窄**不进闭包**：`paint` 是嵌套函数，TS 认为调用时机不可知，
  //    所以 `if (!g)` 之后在 `paint` 里 `g` 依然是 `CanvasRenderingContext2D | null`，
  //    报 TS18047 × 5。用带类型的局部量收口 —— **本文件第二次踩**（另一处是 `ctx2d`）。
  //    教训：改完代码要**重跑闸门**，不能引用改动前那次绿（bbebfa0 就是这么红的）。
  const g2: CanvasRenderingContext2D = g;

  function paint(sentinel: string): RGB {
    g2.clearRect(0, 0, 1, 1);
    g2.fillStyle = sentinel;
    g2.fillStyle = cssColor;
    g2.fillRect(0, 0, 1, 1);
    const d = g2.getImageData(0, 0, 1, 1).data;
    return [d[0], d[1], d[2]];
  }

  const a = paint("#ff00ff");
  const b = paint("#00ff00");
  // 两次一样 ⇒ 哨兵色真的被覆盖了
  if (a[0] === b[0] && a[1] === b[1] && a[2] === b[2]) return a;
  return fallback;
}

/**
 * 读一个 CSS 变量的**解析后**颜色。
 *
 * ⚠️ `getComputedStyle(el).getPropertyValue("--x")` 拿到的是**原始 token 串**，
 * `light-dark(#a, #b)` 原样返回 —— 所以必须挂个探针元素，让浏览器把它
 * 解析进 `color` 这个真属性里再取。
 */
function readTokenColor(name: string, fallback: RGB): RGB {
  const probe = document.createElement("span");
  probe.style.color = `var(${name})`;
  probe.style.display = "none";
  document.body.appendChild(probe);
  const resolved = getComputedStyle(probe).color;
  probe.remove();
  return toRgb(resolved, fallback);
}

/** 读元素真实的 background-color（已是解析后的值） */
function readBackground(el: Element, fallback: RGB): RGB {
  return toRgb(getComputedStyle(el).backgroundColor, fallback);
}

export function loginField(canvas: HTMLCanvasElement, options: LoginFieldOptions = {}) {
  const ctx2d = canvas.getContext("2d", { alpha: false });
  // 拿不到 2D 上下文就什么也不做 —— 别让一个装饰层把登录页整个搞挂
  if (!ctx2d) return { update() {}, destroy() {} };

  /**
   * ⚠️ 必须收一个**非空局部量**：
   * TypeScript 的控制流收窄**不进闭包** —— 上面那句 `if (!ctx2d) return` 之后，
   * 下面那些 `function xxx()` 里 `ctx2d` 仍然是 `T | null`，报 27 条 TS18047。
   * 换成 `const ctx: CanvasRenderingContext2D = ctx2d` 才把类型固定下来。
   */
  const ctx: CanvasRenderingContext2D = ctx2d;

  let opts = options;
  const host = canvas.parentElement ?? document.body;

  let bg: RGB = FALLBACK_BG;
  let dot: RGB = FALLBACK_DOT;
  let line: RGB = FALLBACK_LINE;

  let W = 0;
  let H = 0;
  let nodes: Node[] = [];
  /** n×n 关系强度矩阵 —— 全场的「记忆」都在这里 */
  let weight = new Float32Array(0);
  let count = 0;
  let linkDist = 0;

  const mouse = { x: -1e9, y: -1e9, active: false };
  const reduceMotion = window.matchMedia("(prefers-reduced-motion: reduce)");
  /**
   * ⚠️ **主题切换必须自己盯，不能靠 `prefers-color-scheme`**（2026-12-07 实测）。
   *
   * legion 切主题**只改 `:root[data-theme]` 一个属性**（`app.css` 文件头，
   * `mode.ts` 写得很明白）⇒ `color-scheme` 变了、`light-dark()` 重算了，
   * 但 **`matchMedia("(prefers-color-scheme: dark)")` 一点反应都没有**。
   *
   * 而 `bg` / `dot` / `line` 只在初始化时读一次 ⇒ 用户切主题后登录页背景
   * **还是旧主题的底色**：浅色页上抹一层黑。上一轮我分别用两种初始状态加载
   * 页面截图「验过」两态，那是**两份不同的树**，不是运行时切换 —— 没验到这条。
   *
   * ⇒ 两条路都听：`[data-theme]` 属性变化（应用内切）+ 系统主题变化。
   */
  const darkScheme = window.matchMedia("(prefers-color-scheme: dark)");
  const themeObserver = new MutationObserver(() => onThemeChange());

  let raf = 0;
  let last = 0;
  let resizeTimer = 0;
  let destroyed = false;

  function rgba(c: RGB, a: number): string {
    return `rgba(${c[0]},${c[1]},${c[2]},${a.toFixed(3)})`;
  }

  function refreshColors(): void {
    bg = readBackground(host, FALLBACK_BG);
    dot = readTokenColor("--field-dot", FALLBACK_DOT);
    line = readTokenColor("--field-line", FALLBACK_LINE);
  }

  function resize(): void {
    const dpr = Math.min(window.devicePixelRatio || 1, 2);
    W = Math.max(1, window.innerWidth);
    H = Math.max(1, window.innerHeight);
    canvas.width = Math.round(W * dpr);
    canvas.height = Math.round(H * dpr);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.fillStyle = rgba(bg, 1);
    ctx.fillRect(0, 0, W, H);
  }

  /** 按画布面积决定节点数与连线距离 */
  function layout(): void {
    const area = W * H;
    count = Math.max(CFG.minCount, Math.min(CFG.maxCount, Math.round(area / CFG.densityPx)));
    linkDist = Math.sqrt(area / count) * CFG.linkFactor;
  }

  function spawn(): void {
    nodes = new Array(count);
    for (let i = 0; i < count; i++) {
      const ang = Math.random() * Math.PI * 2;
      const spd = CFG.maxSpeed * (0.3 + Math.random() * 0.7);
      nodes[i] = {
        x: Math.random() * W,
        y: Math.random() * H,
        vx: Math.cos(ang) * spd,
        vy: Math.sin(ang) * spd,
        phase: Math.random() * Math.PI * 2,
        omega: 0.45 + Math.random() * 0.85,
      };
    }
    weight = new Float32Array(count * count);
  }

  function step(dt: number): void {
    const n = nodes.length;
    const decay = Math.pow(0.5, dt / CFG.weightHalfLife);
    for (let k = 0; k < weight.length; k++) weight[k] *= decay;

    const lim2 = linkDist * linkDist;
    const mR2 = CFG.mouseRadius * CFG.mouseRadius;

    for (let i = 0; i < n; i++) {
      const a = nodes[i];

      a.x += a.vx * dt;
      a.y += a.vy * dt;
      if (a.x < 0) {
        a.x = 0;
        a.vx = Math.abs(a.vx);
      } else if (a.x > W) {
        a.x = W;
        a.vx = -Math.abs(a.vx);
      }
      if (a.y < 0) {
        a.y = 0;
        a.vy = Math.abs(a.vy);
      } else if (a.y > H) {
        a.y = H;
        a.vy = -Math.abs(a.vy);
      }

      a.phase += a.omega * dt;

      if (mouse.active) {
        const mdx = a.x - mouse.x;
        const mdy = a.y - mouse.y;
        const md2 = mdx * mdx + mdy * mdy;
        if (md2 < mR2 && md2 > 1) {
          const md = Math.sqrt(md2);
          const f = (1 - md / CFG.mouseRadius) * CFG.mousePush * dt;
          a.x += (mdx / md) * f;
          a.y += (mdy / md) * f;
        }
      }

      for (let j = i + 1; j < n; j++) {
        const b = nodes[j];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const d2 = dx * dx + dy * dy;
        if (d2 > lim2) continue;

        const k = i * n + j;
        weight[k] = Math.min(CFG.weightCap, weight[k] + CFG.weightGain * dt);

        // Kuramoto：连着的两个，相位互相拉近
        const c = CFG.phaseK * dt;
        const diff = Math.sin(b.phase - a.phase);
        a.phase += c * diff;
        b.phase -= c * diff;
      }
    }
  }

  /**
   * 中心留白：椭圆，跟着登录框走。
   *
   * ⚠️ 用 `scale` 造椭圆而不是「取长边当半径」——
   * 后者在窄高的登录框上会把左右也一起压暗，粒子全被赶到两侧。
   */
  function drawVignette(): void {
    if (CFG.vignette <= 0) return;

    let cx = W / 2;
    let cy = H / 2;
    let rx = Math.min(W, H) * 0.45;
    let ry = rx;

    const el = opts.focus;
    if (el) {
      const r = el.getBoundingClientRect();
      if (r.width > 0 && r.height > 0) {
        cx = r.left + r.width / 2;
        cy = r.top + r.height / 2;
        rx = Math.max(r.width * 0.72, 150);
        ry = Math.max(r.height * 0.82, 170);
      }
    }

    ctx.save();
    ctx.translate(cx, cy);
    ctx.scale(1, ry / rx);

    const g = ctx.createRadialGradient(0, 0, 0, 0, 0, rx);
    const v = CFG.vignette;
    // 中心不压成黑洞：0 处也留个上限，衰减平缓 —— 粒子要能穿到字底下
    g.addColorStop(0.0, rgba(bg, v * 0.85));
    g.addColorStop(0.4, rgba(bg, v * 0.55));
    g.addColorStop(0.75, rgba(bg, v * 0.18));
    g.addColorStop(1.0, rgba(bg, 0));
    ctx.fillStyle = g;

    // 变换之后坐标系变了，直接铺一块足够大的矩形（比算精确边界便宜也稳）
    ctx.fillRect(-W * 2, -H * 2, W * 4, H * 4);
    ctx.restore();
  }

  function draw(): void {
    const n = nodes.length;

    // 余晖：不全清，旧像素被慢慢压回底色 —— 断开的关系会留一小段残影
    ctx.fillStyle = rgba(bg, CFG.trail);
    ctx.fillRect(0, 0, W, H);

    const lim2 = linkDist * linkDist;

    ctx.lineWidth = 0.6;
    for (let i = 0; i < n; i++) {
      const a = nodes[i];
      for (let j = i + 1; j < n; j++) {
        const b = nodes[j];
        const dx = b.x - a.x;
        const dy = b.y - a.y;
        const d2 = dx * dx + dy * dy;
        if (d2 > lim2) continue;

        const d = Math.sqrt(d2);
        const prox = 1 - d / linkDist;
        const w = weight[i * n + j];
        const alpha = CFG.lineAlpha * prox * prox * (0.15 + 0.85 * w);
        if (alpha < MIN_LINE_ALPHA) continue;

        ctx.strokeStyle = rgba(line, alpha);
        ctx.beginPath();
        ctx.moveTo(a.x, a.y);
        ctx.lineTo(b.x, b.y);
        ctx.stroke();
      }
    }

    for (let i = 0; i < n; i++) {
      const p = nodes[i];
      const br = 0.5 + 0.5 * Math.sin(p.phase);
      const r = 1.2 + 0.7 * br;

      // 最亮的那几个给一圈极淡的光晕
      if (br > 0.9) {
        ctx.fillStyle = rgba(line, 0.06);
        ctx.beginPath();
        ctx.arc(p.x, p.y, r * 4, 0, Math.PI * 2);
        ctx.fill();
      }

      ctx.fillStyle = rgba(dot, CFG.dotAlpha * (0.35 + 0.65 * br));
      ctx.beginPath();
      ctx.arc(p.x, p.y, r, 0, Math.PI * 2);
      ctx.fill();
    }

    drawVignette();
  }

  function loop(t: number): void {
    if (!last) last = t;
    let dt = (t - last) / 1000;
    last = t;
    if (dt > MAX_DT) dt = MAX_DT;
    step(dt);
    draw();
    raf = requestAnimationFrame(loop);
  }

  function start(): void {
    if (raf || destroyed || reduceMotion.matches) return;
    last = 0;
    raf = requestAnimationFrame(loop);
  }

  function stop(): void {
    if (raf) cancelAnimationFrame(raf);
    raf = 0;
  }

  /** 预热：让画面一进来就「活过」，不是一片空白 */
  function prewarm(frames: number): void {
    for (let f = 0; f < frames; f++) step(1 / 60);
  }

  function rebuild(): void {
    resize();
    layout();
    spawn();
    prewarm(reduceMotion.matches ? 900 : 180);
    // 「减少动效」下只画一帧静态星图
    if (reduceMotion.matches) draw();
  }

  function onMouseMove(e: MouseEvent): void {
    mouse.x = e.clientX;
    mouse.y = e.clientY;
    mouse.active = true;
  }

  function onMouseOut(): void {
    mouse.active = false;
  }

  function onResize(): void {
    window.clearTimeout(resizeTimer);
    resizeTimer = window.setTimeout(() => {
      if (destroyed) return;
      // 主题切换也可能在窗口尺寸不变时发生，顺手重读一次颜色
      refreshColors();
      rebuild();
      if (!reduceMotion.matches) start();
    }, 120);
  }

  function onVisibility(): void {
    if (document.hidden) stop();
    else start();
  }

  function onReduceMotionChange(): void {
    if (reduceMotion.matches) {
      stop();
      draw();
    } else {
      start();
    }
  }

  /** 主题变了 ⇒ 重读颜色，并**立即**把整屏刷成新底色 */
  function onThemeChange(): void {
    if (destroyed) return;
    refreshColors();
    // ⚠️ 不能只靠下一帧：`draw()` 的余晖是「每帧把旧像素压回底色一点点」
    // （`rgba(bg, CFG.trail)`），切主题后会有一段旧色鬼影，半黑半白很难看。
    // ⇒ 立刻用不透明新底色盖一遍，再让动画继续。
    ctx.fillStyle = rgba(bg, 1);
    ctx.fillRect(0, 0, W, H);
    if (reduceMotion.matches) draw();
  }

  refreshColors();
  rebuild();
  if (!reduceMotion.matches) start();

  window.addEventListener("mousemove", onMouseMove, { passive: true });
  window.addEventListener("mouseout", onMouseOut);
  window.addEventListener("resize", onResize);
  document.addEventListener("visibilitychange", onVisibility);
  reduceMotion.addEventListener("change", onReduceMotionChange);
  darkScheme.addEventListener("change", onThemeChange);
  themeObserver.observe(document.documentElement, {
    attributes: true,
    attributeFilter: ["data-theme"],
  });

  return {
    update(next: LoginFieldOptions = {}): void {
      const focusChanged = next.focus !== opts.focus;
      opts = next;
      // 登录框换了 / 尺寸变了 ⇒ 下一帧的暗区自己跟上，不用重建整场
      if (focusChanged && reduceMotion.matches) draw();
    },
    destroy(): void {
      destroyed = true;
      stop();
      window.clearTimeout(resizeTimer);
      window.removeEventListener("mousemove", onMouseMove);
      window.removeEventListener("mouseout", onMouseOut);
      window.removeEventListener("resize", onResize);
      document.removeEventListener("visibilitychange", onVisibility);
      reduceMotion.removeEventListener("change", onReduceMotionChange);
      darkScheme.removeEventListener("change", onThemeChange);
      themeObserver.disconnect();
      nodes = [];
      weight = new Float32Array(0);
    },
  };
}
