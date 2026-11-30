/**
 * 三栏宽度的计算 —— **纯函数，不碰 DOM 不碰 store**。
 *
 * ══════════════════════════════════════════════════════════════
 * 模型：右栏主导，聊天区永远是"剩余"（煊 2026-11-09 拍板）
 * ══════════════════════════════════════════════════════════════
 *
 *   左栏 236（固定，不可拖）
 *   聊天区 = 窗口 - 左栏 - 右栏 - gutter   ← **补集，不是被拖的那个**
 *   右栏 = 唯一被 split bar 拖的宽度
 *
 * ⇒ 只改一个变量，聊天区自动跟着（flex 天然如此）。
 *
 * ⚠️ **左栏没有 split bar** —— 它不是"主导"，也不该有拖拽入口。
 *    （踩过：第一版给左边也挂了一条 gutter，一拖它就去改右栏宽度。）
 *
 * ══════════════════════════════════════════════════════════════
 * 两个最小值从哪来：**借响应式标准，不拍脑袋**
 * ══════════════════════════════════════════════════════════════
 *
 * - 聊天区 375 = iPhone 当前最小在售机型竖屏宽（也在 Material Compact 上沿附近）
 * - 右栏   375 = 跟聊天区**同一个标准** —— 两个都是 pane，栏的最小宽度不该有两套标准
 * - 左栏   236 = 现状值（且 236 < 375，所以它天然满足"不小于手机宽"）
 *
 * ⚠️ 这不是"要做移动端适配"，是**用响应式标准解决"不知道该定多宽"的问题**。
 *    （煊 2026-11-09 原话：只是利用它的标准来定宽度而已。）
 */

/** 左栏固定宽度。它不参与拖拽。 */
export const MIN_LEFT = 236;

/** 聊天区最小宽度 —— iPhone 最小在售机型竖屏宽。 */
export const MIN_CHAT = 375;

/** 右栏最小宽度 —— 跟聊天区同一个标准。 */
export const MIN_RIGHT = 375;

/** 分割条宽度（一条）。左右各一条时占 2 倍。 */
export const GUTTER = 5;

/**
 * 三栏并存的**门槛**（**stage 口径** —— 不含左栏）= 375 + 375 + 5×2 = 760。
 *
 * ⚠️ 函数全部用这个口径：`stage` 是「聊天区 + gutter + 右栏」那个容器，
 *    **左栏不在里面** ⇒ 公式里不能再减 `MIN_LEFT`（减了就是重复扣减，
 *    实测把聊天区压到 616 而不是 375）。
 */
export const STAGE_THRESHOLD = MIN_CHAT + MIN_RIGHT + GUTTER * 2;

/**
 * 三栏并存的**全窗口门槛** = 236 + 760 = **996**。
 *
 * 这个给文档/判据用（"1024 窗口够不够"要按全窗口算）。
 * ⚠️ 函数**不要**用它 —— 见 `STAGE_THRESHOLD` 的注释。
 */
export const WINDOW_THRESHOLD = MIN_LEFT + STAGE_THRESHOLD;

/** 内容宽度上限（约 66 个汉字/行 @13px）。 */
export const CONTENT_MAX = 860;

/** 内容占聊天区的比例（窄屏时生效，避免留白边）。 */
export const CONTENT_RATIO = 0.92;

/**
 * 降级级别。
 *
 * - `0` 三栏正常（右栏 >= 375）
 * - `1` 右栏被迫收窄（< 375，但聊天区保住了 375）
 * - `2` 放不下（右栏退化为抽屉）
 */
export type DegradeLevel = 0 | 1 | 2;

/**
 * 右栏在当前窗口下的**动态边界**。
 *
 * ⭐ `upper` 是**动态**的，不是固定的 900 ——
 *    拖到聊天区撑不住 375 就该停（"怎么拉都被限位"）。
 */
export type RightLimits = {
  /** 右栏能用的最大空间（= 窗口 - 左栏 - 聊天最小 - gutter） */
  avail: number;
  /** 拖拽下限 */
  lower: number;
  /** 拖拽上限（= avail） */
  upper: number;
};

/**
 * 算右栏的边界。
 *
 * @param areaW  **三栏可用总宽** —— 即左栏 + 聊天区 + 右栏 + gutter 那个容器
 *               的实际宽度。
 *               ⚠️ **不是 `window.innerWidth`**：外层壳有 padding，
 *               实测两者差 20px（2026-11-09）。用 innerWidth 算会让
 *               聊天区被多压 20px，正好卡在 375 下面。
 * @param wbOpen 右栏是否展开（收起时下限为 0）
 */
export function rightLimits(areaW: number, wbOpen = true): RightLimits {
  const avail = areaW - MIN_CHAT - GUTTER * 2;
  const upper = Math.max(0, avail);
  const lower = wbOpen ? Math.min(MIN_RIGHT, upper) : 0;

  return { avail, lower, upper };
}

/** 当前窗口处于哪一档降级 */
export function degradeLevel(areaW: number): DegradeLevel {
  const { avail } = rightLimits(areaW);

  if (avail >= MIN_RIGHT) return 0;   // 三栏正常
  if (avail > 0) return 1;            // 右栏收窄，但还活着
  return 2;                           // 放不下 → 抽屉
}

/**
 * 响应式档位（**v18**，2026-11-10）。
 *
 * | 档 | 窗口宽 | 左栏 | 工作台 |
 * |---|---|---|---|
 * | `large`  | ≥ **1008** | 展开 236 | 栏（可拖） |
 * | `medium` | ≥ 641      | **图标栏 56** | 抽屉（stage × 90%） |
 * | `small`  | < 641      | **图标栏 56** | 抽屉（**全宽 + 返回**） |
 *
 * ## ⭐ 降级顺序是**不可换序**的策略，不是巧合
 *
 * **中间聊天区 > 右栏 > 左栏** —— 先收右，再收左，绝不主动收中间。
 * 理由：聊天是主任务，右栏是辅助观察，左栏是导航。导航没了还能用快捷键，
 * 主任务没了就没法干活。
 *
 * ## ⚠️ 为什么 large 门槛是 1008，而**不是**物理推导的 1016
 *
 * 物理推导：三栏要放得下 ⇒ `聊天375 + gutter5 + 右栏375 + gutter5 + 左栏236 + 壳20` = **1016**。
 * 而 1008 是 **Windows 11 NavigationView 的 `ExpandedModeThresholdWidth` 默认值**。
 *
 * 差 8px。**代价**：1008~1015 这 8px 里，三栏的右栏只有 367（比 `MIN_RIGHT` 375 少 8）。
 * **取舍**：煊在 4K 屏上用 v18 预演台实测「Windows 那套符合直觉」，8px 差异不可感知；
 * 而「一套值对齐桌面先例」比「两套值差 8px」更容易解释给下一个人。
 * ⇒ 选 1008，并把代价写在这里（而不是让后来人自己去发现）。
 *
 * ## ⚠️ v18 相对 v17 的两处行为变化
 *
 * 1. **large 门槛 1016 → 1008**
 * 2. ⭐ **`medium` 档左栏也收成图标栏**（v17 里 medium 是「按偏好展开」）。
 *    这是「Windows 那套」跟「v17 那套」**唯一的实质差异**：
 *    实测窗口 900 时，v17 是「左 236 + 聊 644」，Windows 是「左 56 + 聊 824」。
 *    v17 的写法让 641~1015 这段的左栏一直全展开，把聊天区挤掉 180px。
 *
 * ⚠️ **口径是「窗口宽」，不是 `stage`** —— 原因见下面 `CHROME_W` 那段（反馈环）。
 */
export type Tier = "large" | "medium" | "small";

/** 中档下界（stage 口径）：再窄一点 `avail` 就 ≤ 0，工作台彻底放不下。 */
export const TIER_MEDIUM_FLOOR = MIN_CHAT + GUTTER * 2; // 385

/**
 * 档位判定的死区（px）。
 *
 * ⚠️ 不加死区，窗口停在门槛上时鼠标一丝抖动就会让工作台在
 * 「栏 ↔ 浮层」之间反复跳 —— 浮层会闪。实测：门槛附近抖 40 次，
 * 无死区翻转 **40** 次，有死区 **0** 次。
 */
export const TIER_DEADBAND = 8;

/**
 * ⚠️⚠️ **档位判定必须用「窗口宽」，不能用 `stage` 宽** —— 这是个真踩过的坑。
 *
 * `stage = 窗口 - 左栏 - 壳边距`，而**左栏宽度又由档位决定**（大/中档 236，小档 56）。
 * 拿 stage 判档 ⇒ **反馈环**：
 *
 * ```
 * 窗口 600：左栏 236 → stage 344 → 判 small → 左栏收成 56
 *           → stage 变成 524 → 判 medium → 左栏回到 236 → stage 344 → …
 * ```
 *
 * 实测就是反复横跳（CDP 连读 5 次拿到 183 / 200 / …，`rail` class 时有时无）。
 * 差 180px 远大于死区 16px，**死区在这里救不了** —— 那是给鼠标抖动用的，不是给结构性振荡用的。
 *
 * ⇒ 判档输入换成 `window.innerWidth`，它**不随档位变**，环就断了。
 *
 * 代价：门槛要用「窗口口径」，比 stage 口径多 `左栏 236 + 壳边距 20`。
 * 这两个数字是**常量**（不用当前档位），所以仍然不构成环。
 */
export const CHROME_W = 20; // `--pad-app × 2 + --gap-app` = 6×2 + 8

/**
 * 大档的**窗口**门槛 = **1008**。
 *
 * ⚠️ 这是**对齐桌面先例的取舍值**，不是物理推导值（物理推导是 1016，见上面档位注释）。
 * 来源：Windows 11 NavigationView `ExpandedModeThresholdWidth` 默认 1008。
 *
 * 保留物理推导值在下面做对照 —— 将来若有人问「为什么不是 1016」，答案就在这里：
 * `STAGE_THRESHOLD + MIN_LEFT + CHROME_W = 375+375+10+236+20 = 1016`
 */
export const WINDOW_LARGE_IN = 1008;

/** 物理推导值（1016）—— **不再作为门槛**，只留作对照，说明 1008 让了哪 8px */
export const WINDOW_LARGE_IN_PHYSICAL = STAGE_THRESHOLD + MIN_LEFT + CHROME_W;

/**
 * 中档的**窗口**下界 = **641**。
 *
 * 巧合：物理推导 `TIER_MEDIUM_FLOOR + MIN_LEFT + CHROME_W = 385+236+20 = 641`
 * 跟 Windows 的 `CompactModeThresholdWidth` 默认值**一样**。
 * ⇒ 这里保留推导式（它不牺牲正确性），只注明这个巧合。
 */
export const WINDOW_MEDIUM_FLOOR = TIER_MEDIUM_FLOOR + MIN_LEFT + CHROME_W;

/**
 * 左栏从「展开」变「图标栏」的窗口门槛。
 *
 * v18 起 = `WINDOW_LARGE_IN`（即只有 large 档才展开左栏）。
 * 单独给个名字是为了**语义清晰**：将来若要「medium 展开、只 small 收图标」
 * （Windows 其实还有一档 LeftMinimal），改这一个常量就行，不用动档位逻辑。
 */
export const LEFT_RAIL_BELOW = WINDOW_LARGE_IN;

/**
 * 档位判定（窗口口径）—— **这是唯一该被 UI 用的那个**。
 *
 * 传 `window.innerWidth`，不要传 `stage` 宽（原因见上面那段）。
 */
export function tierOfWindow(winW: number): Tier {
  if (winW >= WINDOW_LARGE_IN) return "large";
  if (winW > WINDOW_MEDIUM_FLOOR) return "medium";
  return "small";
}

/** 带死区的窗口口径档位切换。`prev` 必须传上一档。 */
export function nextTierOfWindow(
  prev: Tier | null,
  winW: number,
  deadband = TIER_DEADBAND,
): Tier {
  if (prev === null) return tierOfWindow(winW);

  const largeIn = WINDOW_LARGE_IN + deadband;
  const largeOut = WINDOW_LARGE_IN - deadband;
  const medIn = WINDOW_MEDIUM_FLOOR + deadband;
  const medOut = WINDOW_MEDIUM_FLOOR - deadband;

  if (prev === "large") {
    if (winW >= largeOut) return "large";
    return winW > medOut ? "medium" : "small";
  }

  if (prev === "medium") {
    if (winW >= largeIn) return "large";
    if (winW < medOut) return "small";
    return "medium";
  }

  // ⚠️ 与 medium→small 的 `<` 对称：边界上留住，越过了才升。
  if (winW < medIn) return "small";
  return winW >= largeIn ? "large" : "medium";
}

/** 不带记忆的档位判定（纯查表，给首次进入/测试用）。 */
export function tierOf(areaW: number): Tier {
  const lv = degradeLevel(areaW);
  return lv === 0 ? "large" : lv === 1 ? "medium" : "small";
}

/**
 * 带死区的档位切换 —— **要传上一档**，因为「升档的门槛」和「降档的门槛」
 * 必须差 2×deadband，否则就是原地抖。
 *
 * 这正是纯查表做不到的事：查表只知道「现在多宽」，不知道「我是从哪边过来的」。
 */
export function nextTier(prev: Tier | null, areaW: number, deadband = TIER_DEADBAND): Tier {
  if (prev === null) return tierOf(areaW);

  // 换档门槛：进/出各差一个 deadband
  const largeIn = STAGE_THRESHOLD + deadband;      // 升到 large 要越过
  const largeOut = STAGE_THRESHOLD - deadband;     // 跌破才离开 large
  const medIn = TIER_MEDIUM_FLOOR + deadband;      // 升到 medium 要越过
  const medOut = TIER_MEDIUM_FLOOR - deadband;     // 跌破才离开 medium

  if (prev === "large") {
    if (areaW >= largeOut) return "large";
    return areaW > medOut ? "medium" : "small";
  }

  if (prev === "medium") {
    if (areaW >= largeIn) return "large";
    // ⚠️ 是 `<` 不是 `<=` —— 死区边界（385-8=377）上要**留着**，
    //    越过了才降。写成 `<=` 会早一格，实测被单测抓出来。
    if (areaW < medOut) return "small";
    return "medium";
  }

  // prev === "small"
  if (areaW <= medIn) return "small";
  return areaW >= largeIn ? "large" : "medium";
}

/**
 * 把"用户想要的右栏宽度"夹成合法值。
 *
 * ⚠️ 夹的是**动态**上下限 —— 这是"怎么拉都被限位"的实现处。
 */
export function clampRightWidth(areaW: number, desired: number): number {
  const { lower, upper } = rightLimits(areaW);
  if (upper <= 0) return 0;  // 放不下
  return Math.max(lower, Math.min(upper, desired));
}

/**
 * 内容区宽度 —— **消息区和输入框共用这一份**。
 *
 * 窄屏 `92%` 跟着走（几乎不留白），宽屏封顶 `860`（约 66 字/行）。
 * 一个公式兜住两头，不需要 media query。
 *
 * ⚠️ 浮层（停止生成 / 回到底部）也用它 ——
 *    三者的右边缘必须对齐，否则视线要横跨找按钮。
 */
export function contentWidth(chatW: number): number {
  return Math.min(chatW * CONTENT_RATIO, CONTENT_MAX);
}

/**
 * 按窗口宽算聊天区的实际宽度。
 *
 * @param rightW 右栏当前宽度（0 = 收起）
 */
export function chatWidth(areaW: number, rightW: number): number {
  // 右栏收起时**没有 gutter**（那条拖拽条跟着右栏一起消失）
  if (rightW <= 0) return areaW;
  return areaW - rightW - GUTTER * 2;
}

/**
 * 默认右栏宽度（首次打开、没有记忆时用）。
 *
 * ⚠️ 620 是 v6 定稿值，**不跟着窗口变** ——
 *    首次打开看到的就是设计稿那一版。
 */
export const DEFAULT_RIGHT_WIDTH = 620;

/** 右栏宽度的存储键（跟 `legion.submitMode` / `legion.theme` 同族） */
export const RIGHT_WIDTH_KEY = "legion.rightWidth";

/*
 * ⚠️ **开合状态不持久化**（2026-11-22 现状）：`collapsed` 是 `workbench/store`
 * 的内存 `$state`，重启后永远展开。
 *
 * 这里原本还有 `RIGHT_OPEN_KEY = "legion.rightOpen"` + `parseRightOpen()`，
 * 唯一读者是零生产消费者的 `layout.svelte.ts`（#851 已退役）⇒ 一起删了。
 * 将来要接开合持久化，语义是：只存 `"0"` = 收起，其余（缺省 / 垃圾值）= 展开；
 * 记的是**用户意图**而不是"当前是否可见"（小屏被迫收起时意图仍是"想开"，
 * 窗口拉宽后自动回来）。见 #851 §六。
 */

/**
 * 解析存储里的右栏宽度。
 *
 * 判据：**垃圾值一律归默认，不抛错**（同 `parseSubmitMode`）。
 */
export function parseRightWidth(raw: string | null | undefined): number {
  if (!raw) return DEFAULT_RIGHT_WIDTH;
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) return DEFAULT_RIGHT_WIDTH;
  return n;
}

/**
 * 右栏**实际渲染宽度** —— 给容器组件用的那一层兜底（#239 第二步）。
 *
 * ## 为什么需要它，而不是直接 `clampRightWidth()`
 *
 * `clampRightWidth(areaW, desired)` 在 `areaW = 0` 时返回 **0**
 * （`rightLimits(0).upper = max(0, 0-375-10) = 0`）。
 * 而「还没测到容器宽」恰好就是 `areaW = 0`：
 *
 * - **首帧**：`ResizeObserver` 的回调还没来
 * - **SSR**（`svelte/server` 的 `render()`）：根本没有 DOM
 *
 * 这两种情况下 `clampRightWidth` 会把右栏压成 0 宽 ⇒ 内容仍在 DOM 里但看不见，
 * 而 SSR 渲染测试**会因此断言不到任何东西**（空 HTML），红得莫名其妙。
 *
 * ⇒ 判据：**没量到就用「用户想要的宽度」原样渲染，量到了才夹。**
 *   夹的目的是「别把聊天区挤爆」，而没量到时连窗口多大都不知道，夹它毫无依据。
 *
 * @param areaW  三栏可用总宽（**不是 `window.innerWidth`**，见 `rightLimits`）
 * @param desired 用户想要的宽度（内存里的 / `localStorage` 里读出来的）
 */
export function dockWidth(areaW: number, desired: number): number {
  if (!(areaW > 0)) return Math.max(0, desired);
  return clampRightWidth(areaW, desired);
}

/**
 * 松手时该往存储里写什么 —— 右栏宽度的**持久化语义**（#851）。
 *
 * ## 为什么这个函数存在
 *
 * 这三条判据原本由 `lib/layout/layout.svelte.ts` 的测试守着，
 * 但那个 store **零生产消费者**（唯一 import 它的是它自己的测试），
 * 而真正在往 `RIGHT_WIDTH_KEY` 里写的是 `DockPane.svelte` —— 那边零覆盖。
 *
 * 2026-11-22 把 store 退役，判据搬到这里（有单测的地方），
 * 组件只负责调它 ⇒ 判据只有一份，不会两处互相兜住。
 *
 * ## 三条判据
 *
 * 1. 夹到**动态**上下限再存
 * 2. 存的是**夹完的值**，不是原始值 ——
 *    否则在窄窗口拖到 800（被夹成 279），换到 1920 窗口会突然变成 800
 *    （用户从没要过这个宽度）
 * 3. **放不下时返回 `null`**（= 别写），保留用户上次的意图
 *
 * ⚠️ 用 `clampRightWidth()` 而不是 `dockWidth()`：
 *    `dockWidth(0, desired)` 会原样返回 desired —— 那是给「首帧 / SSR 还没量到」的
 *    **渲染**兜底（不这样渲染，右栏宽度会算成 0，内容在 DOM 里却看不见）。
 *    但「存」必须在知道容器多大之后才做：量不到就不知道合不合法，一律不写。
 *
 * @param areaW   三栏可用总宽（同 `rightLimits`，**不是 `window.innerWidth`**）
 * @param desired 用户想要的宽度（拖拽过程中已经过 `dockWidth` 的那个值）
 * @returns 写进 `RIGHT_WIDTH_KEY` 的字符串；`null` = 不要写
 */
export function persistRightWidth(areaW: number, desired: number): string | null {
  const clamped = clampRightWidth(areaW, desired);
  // 放不下（夹成 0）⇒ 不写库，保留用户上次的意图
  if (clamped <= 0) return null;
  return String(Math.round(clamped));
}

/**
 * 右栏的两种画法（v18 拍板）。
 *
 * | 画法 | 什么时候 | 形态 |
 * |---|---|---|
 * | `column` | `large`（窗口 ≥ 1008） | 内联一栏，可拖宽 |
 * | `drawer` | `medium` / `small` | **浮层**盖在聊天上（中档 90%、小档全宽） |
 *
 * ⚠️⚠️ **判据的输入是窗口档位，不是 `degradeLevel(areaW)`。**
 * 后者看的是「聊天区放不放得下 375」，而聊天区宽度里含左栏宽、
 * 左栏宽又由档位决定 ⇒ 拿它判会成环（`tierOfWindow` 上面那段实测过
 * 600px 窗口反复横跳）。判档只认 `window.innerWidth`。
 *
 * ⚠️ 换画法**不是换组件实例** —— 抽屉和内联是同一个 `DockPane`，
 * 只切 CSS 定位。写成 `{#if large}<A/>{:else}<B/>{/if}` 会销毁重建，
 * 里面的 MCP App iframe 重载 ⇒ 用户在工作台里打了一半的字全没。
 */
export type DockPresentation = "column" | "drawer";

export function dockPresentation(tier: Tier): DockPresentation {
  return tier === "large" ? "column" : "drawer";
}

/**
 * **这个档位能不能把右栏直接摆在内联一栏里**（只回答「允许怎么展开」）。
 *
 * | 档位 | 画法 | 能不能直接开 |
 * |---|---|---|
 * | `large` | 内联一栏 | ✅ 不挤聊天区 |
 * | `medium` / `small` | 抽屉（浮层盖在聊天上） | ❌ 一开就吃掉 90% 聊天区 |
 *
 * ⚠️ 这个函数**不再回答「要不要开」**（#1291 改的）。以前它叫
 * 「首帧默认开不开」、并且吃掉了一个写死的默认值 —— 那是把
 * **「空间允许」**和**「用户想要」**两件事混成了一个字面量。现在：
 *   要不要开 = 用户偏好（`preferences.json` 的 `workbenchOpen`）；
 *   能不能开 = 这个函数。
 *
 * 默认偏好是 **收起**（煊 2026-11-30 要的），所以「一启动就展开」这个
 * 行为彻底没了 —— 包括大档。
 */
export function dockOpensByDefault(tier: Tier): boolean {
  return tier === "large";
}

/**
 * **偏好就位之后，右栏该开、该关、还是别动**（#1291）。
 *
 * ## 为什么必须是个三值判据而不是一个 bool
 *
 * 写成一个 `shouldClose` 布尔会漏掉「偏好是开、当前收着、档位又允许开」
 * 那支 —— 而那一支正是「设了展开、重启后该展开」的全部内容。
 * 两值判据在这里分辨力为零（两种情况都返回 false）。
 *
 * ## 判据表
 *
 * | 偏好 | 档位 | 当前 | 动作 | 理由 |
 * |---|---|---|---|---|
 * | 收（含没设过）| 任意 | 开着 | `close` | 用户要默认收起 |
 * | 收 | 任意 | 已收 | `none` | 幂等：重复应用不能把「关」翻成「开」|
 * | 开 | `large` | 收起 | `open` | 内联一栏，不挤聊天区 |
 * | 开 | `medium`/`small` | 收起 | `none` | 抽屉会盖住聊天 —— 空间不允许，留给用户点 |
 * | 开 | 任意 | 开着 | `none` | 已经开着 / 用户刚自己点开，别抢 |
 *
 * ## ⚠️ 最后一行为什么不是 `close`（这行真踩过）
 *
 * 第一版实现把「档位不允许开」直接归成 `close`，结果「偏好开 + 中档 + 当前开着」
 * 会被主动收起 —— 而那一格的真语义是「用户刚点开抽屉，偏好才读到」。
 * **只有偏好明确是「收」时才能主动关**；偏好是「开」而只是空间不允许时，
 * 「不动」比「替用户收」安全（收是 `shouldCollapseOnTierChange` 的活，
 * 它看的是档位**变化**，不是偏好）。
 *
 * ⚠️ 写成纯函数才能真单测（在 `App.svelte` 里写成一行表达式的话，
 * 只能靠 grep 源码字符串，而负向注入证明了那种断言抓不到极性写反 —— 真撞过）。
 *
 * @param tier      当前窗口档位
 * @param collapsed 当前是否已收起
 * @param wantOpen  用户偏好（`false` = 没设过 = 默认收起）
 */
export function paneActionOnPrefLoaded(
  tier: Tier,
  collapsed: boolean,
  wantOpen: boolean,
): "open" | "close" | "none" {
  if (wantOpen) return collapsed && dockOpensByDefault(tier) ? "open" : "none";
  // 偏好是「收」：只有当前开着时才有事可做；已收着就什么都不做（幂等）。
  return collapsed ? "none" : "close";
}

/**
 * 档位变化时，要不要**替用户收起**右栏（v18 拍板）。
 *
 * ## 判据：抽屉是「用户要的」，不是「默认给的」
 *
 * 煊 2026-11-10 验收时纠正的原文：
 *
 * > 「中档的有时候应该主动隐藏右侧栏，然后靠用户主动点击来点开抽屉。
 * >  现在的行为是中档的时候直接右侧栏抽屉展开挡住了聊天。」
 *
 * 当时 `wbOpen` 初值 `true`，窗口一进中档抽屉立刻盖住聊天，用户还没点任何东西
 * 就丢了半屏。⇒ 从大档**掉下来**那一瞬主动收一次。
 *
 * ⚠️ #1291 之后初值是 `false` 了，但这个函数**不能删**：用户在大档手动
 *    展开后往下拖，空间没了仍得收 —— 那是「当前开着」而不只是「默认开着」。
 *
 * ## 为什么只能「大档掉下来」那一瞬
 *
 * | 变化 | 收不收 | 理由 |
 * |---|---|---|
 * | `null → medium`（首帧） | **不归它管** | 见 `dockOpensByDefault()` —— 那不是「掉下来」，是「从来没给过」 |
 * | `large → medium/small` | **收** | 空间没了，先收起来，把「打开」留给用户点 |
 * | `medium → small` | **不收** | 用户在中档主动点开的抽屉，再拖窄一点点不该被抢走 |
 * | 任何 → `large` | **不收** | 越拉越宽，没有理由收 |
 *
 * 另：**已经收起的别再去 toggle** —— 那会把用户的「关」翻成「开」。
 */
export function shouldCollapseOnTierChange(
  prev: Tier | null,
  next: Tier,
  collapsed: boolean,
): boolean {
  if (prev === null) return false; // 首帧不归它管，见 `dockOpensByDefault()`
  if (prev !== "large") return false;
  if (next === "large") return false;
  return !collapsed;
}
