/**
 * 报告正文**出现动画**的纯逻辑 —— 不碰 DOM、不碰存储，所以能单测。
 *
 * ## 为什么需要它（#265）
 *
 * 汇报正文在轮次结束那一刻才允许显示（#264 的终态判据），
 * 所以是「`undefined` → 一整篇」的整块挂载，观感突兀。
 * 这里定「用哪种过渡方式」，渲染层照着挂 class。
 *
 * ## ⭐ 硬判据：时长必须与内容长度解耦
 *
 * 不然后果很具体（用户真实数据：平均 326 字、最长 5104 字）：
 * 打字机 @30 字/秒 → 最短 11 秒、最长 **170 秒**。
 * 那是把「等报告」换成「等动画」。
 *
 * 所以这里**故意不提供打字机选项** —— 它不是"效果差一点"，
 * 而是**结构上就不成立**（时长与内容量线性耦合）。
 *
 * ## 为什么用字母而不是名字
 *
 * 名字会束缚以后的实现：B 的位移从 6px 改成 8px，「上浮」还成立；
 * 但要是改成「淡入 + 轻微模糊」，叫「上浮」就撒谎了。
 * 字母是稳定标识，具体观感交给界面上那句中文副标题。
 */

/** 四种方案（`off` 表示不加任何动画 = 现状） */
export const ENTER_ANIMATIONS = ["off", "a", "b", "c", "d"] as const;

export type EnterAnimation = (typeof ENTER_ANIMATIONS)[number];

/**
 * 默认值：`a`（整块淡入）。
 *
 * 理由：它最中性 —— 不暗示方向（b）、不改变字形锐度（c）、
 * 不逐像素（d）。一个"默认为用户打开"的效果，应该是最不容易被察觉到的那个。
 */
export const DEFAULT_ENTER_ANIMATION: EnterAnimation = "a";

/** storage 键。⭐ **不复用主题那个** —— 两件事，两个键，合成一个将来拆不开。 */
export const ENTER_ANIMATION_KEY = "legion.reportEnter";

/**
 * 把存储里的任意字符串解析成合法值。
 *
 * 判据：**垃圾值一律归默认，不抛错、不返回 undefined** ——
 * 存储是外部输入（用户能改、版本升级会残留旧值），
 * 设置项不该因为一个脏字符串就整个挂掉。
 */
export function parseEnterAnimation(raw: string | null | undefined): EnterAnimation {
  if (!raw) return DEFAULT_ENTER_ANIMATION;
  return (ENTER_ANIMATIONS as readonly string[]).includes(raw)
    ? (raw as EnterAnimation)
    : DEFAULT_ENTER_ANIMATION;
}

/**
 * 给正文包裹层算 class 列表。
 *
 * ⚠️ **`off` 返回空数组，不是 `["anim-off"]`**。
 *
 * 「关闭」必须真的等于现状 —— 不是"加一个时长 0 的动画"。
 * 时长 0 仍会触发 `animationend`、仍会建合成层（`will-change`），
 * 那是"看起来关了其实还在"。不加 class 才是真的没有。
 */
export function enterAnimationClass(value: EnterAnimation): string[] {
  return value === "off" ? [] : [`enter-${value}`];
}

/**
 * 给界面用的元数据（顺序即展示顺序）。
 *
 * ⚠️ **这里没有中文副标题** —— 文案住 i18n（`t().settings.enterAnimA` 等），
 * 由 `SettingsPanel.enterLabel()` 取。
 *
 * 为什么（2026-11-09 自己踩到）：第一版在这里写了 `label: "淡入"`，
 * 结果跟 i18n 里那份**同一个值两个事实源** —— 改一处漏一处，
 * 而且 `check:i18n` 会把它们当硬编码 UI 文案报红（它是对的）。
 *
 * ⇒ 纯函数模块只管**稳定标识**（id + 字母），
 *   所有给人看的文字归 i18n。这也是「领域对象不碰框架」的同一条。
 */
export const ENTER_ANIMATION_META: {
  id: EnterAnimation;
  /** 字母标识 —— 稳定、不随实现变（不叫「淡入」是因为改名会束缚以后换实现） */
  letter: string;
}[] = [
  { id: "a", letter: "A" },
  { id: "b", letter: "B" },
  { id: "c", letter: "C" },
  { id: "d", letter: "D" },
];
