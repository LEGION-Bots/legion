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

/** 右栏展开状态的存储键 */
export const RIGHT_OPEN_KEY = "legion.rightOpen";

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
 * 解析存储里的展开状态。
 *
 * ⚠️ 记的是**用户意图**，不是"当前是否可见" ——
 *    小屏被迫收起时意图仍是"想开"，窗口拉宽后自动回来。
 */
export function parseRightOpen(raw: string | null | undefined): boolean {
  if (raw === "0") return false;
  return true;  // 默认展开（缺省/垃圾值都当"想开"）
}
