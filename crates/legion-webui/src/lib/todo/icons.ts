/**
 * Todo 左树的图标 —— **跟 v10 设计稿一字不差**。
 *
 * ## ⚠️ 为什么单独一个文件
 *
 * 图标是「**形状数据**」，不是逻辑。放组件里会跟状态/模板混在一起，
 * 而且一个组件里塞七八个长 SVG 字符串，读起来像一堵墙。
 *
 * ## 判据：现在只放这儿
 *
 * 只有 todo 用 ⇒ 放 `lib/todo/` 下（「只有一个消费者的能力，放消费者自己那儿」）。
 * 等日程/资料库也要同一套图标时，再抬到 `lib/components/icons.ts`。
 *
 * ## 为什么用 innerHTML 而不是内联 `<svg>`
 *
 * 这些是**静态受信常量**（不是用户输入），而且要保持跟设计稿逐字一致 ——
 * 逐字复制能保证「以后改设计稿能对着 diff」。
 * ⚠️ **绝不能**拿这个模式渲染任何外部/用户提供的内容（那是 XSS）。
 */

/** `<svg>` 的外壳属性（统一：24×24、描边、圆角端点）。 */
export const SVG_ATTRS =
  'viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" ' +
  'stroke-linecap="round" stroke-linejoin="round"';

/** 智能视图 —— 四个。 */
export const SMART_ICONS = {
  /** 任务：三条横线 */
  all: `<svg ${SVG_ATTRS}><path d="M4 6h16M4 12h16M4 18h10"/></svg>`,
  /** 重要：实心星（⚠️ 这颗是 fill，不用描边） */
  starred: '<svg viewBox="0 0 24 24" fill="currentColor"><path d="m12 3 2.6 5.6 6.1.8-4.5 4.2 1.2 6-5.4-3-5.4 3 1.2-6L3.3 9.4l6.1-.8z"/></svg>',
  /** 计划内：时钟 */
  planned: `<svg ${SVG_ATTRS}><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>`,
  /** 已分配：人 + 对勾 */
  assigned: `<svg ${SVG_ATTRS}><circle cx="9" cy="8" r="3.2"/><path d="M2.5 20a6.5 6.5 0 0 1 13 0"/><path d="M17 8.5 19 11l3-3.5"/></svg>`,
} as const;

/** 分组：四宫格（暗示「这里是看板」—— 点它出看板视图）。 */
export const GROUP_ICON = `<svg ${SVG_ATTRS}><rect x="3" y="3" width="7" height="7" rx="1.5"/><rect x="14" y="3" width="7" height="7" rx="1.5"/><rect x="3" y="14" width="7" height="7" rx="1.5"/><rect x="14" y="14" width="7" height="7" rx="1.5"/></svg>`;

/** 列表：三行 + 圆点（暗示「这里是一行行条目」—— 点它出列表视图）。 */
export const LIST_ICON = `<svg ${SVG_ATTRS}><path d="M8 6h13M8 12h13M8 18h13"/><circle cx="3.5" cy="6" r="1.2" fill="currentColor" stroke="none"/><circle cx="3.5" cy="12" r="1.2" fill="currentColor" stroke="none"/><circle cx="3.5" cy="18" r="1.2" fill="currentColor" stroke="none"/></svg>`;

/**
 * 新建组：四宫格 + 右下角加号（**跟 `GROUP_ICON` 同构**，一眼看出"新建的是组"）。
 *
 * ⚠️ 别用"纯 +"：左栏底下已经有个「＋ 新建列表」了，两个加号并排会认不出谁是谁。
 * 这个图标的信息量全在「它跟分组图标长得一样」。
 */
export const NEW_GROUP_ICON = `<svg ${SVG_ATTRS}><rect x="3" y="3" width="6" height="6" rx="1.2"/><rect x="12.5" y="3" width="6" height="6" rx="1.2"/><rect x="3" y="12.5" width="6" height="6" rx="1.2"/><path d="M15.5 15.5v5M13 18h5"/></svg>`;

/**
 * 新建列表：三条横线 + 加号。
 *
 * ⚠️ 跟 [`NEW_GROUP_ICON`] 形状分明（那个是"多个方块 + 加号"）——
 * 两个按钮挨在不同区块的标题上，图标一样就分不清点哪个。
 */
export const NEW_LIST_ICON = `<svg ${SVG_ATTRS}><path d="M8 6h13M8 12h13M8 18h9"/><path d="M15.5 15.5v5M13 18h5"/></svg>`;

/**
 * 改名（铅笔）。
 *
 * ⚠️ 放在内容区标题右边，是 **flat** 按钮（无底无边，平时很淡）——
 * 它常驻在那儿，做得太重会跟标题抢视觉重量。
 */
export const EDIT_ICON = `<svg ${SVG_ATTRS}><path d="M12.5 4.5l3 3L7 16H4v-3l8.5-8.5z"/><path d="M11 6l3 3"/></svg>`;

/**
 * 废纸篓：桶 + 盖子 + 两条竖线。
 *
 * ⚠️ 别画成"垃圾桶 + 一堆碎屑"那种复杂图标 —— 15px 下看不清，
 * 会退化成一团黑块。
 */
export const TRASH_ICON = `<svg ${SVG_ATTRS}><path d="M4 7h16"/><path d="M9 7V5h6v2"/><path d="M6 7l1 12h10l1-12"/><path d="M10 11v5M14 11v5"/></svg>`;

/** 恢复（逆时针箭头）—— 废纸篓里每项的「恢复」用。 */
export const RESTORE_ICON = `<svg ${SVG_ATTRS}><path d="M4 10a8 8 0 1 0 2.5-5.5"/><path d="M4 4v6h6"/></svg>`;

// ⚠️ 折叠箭头**没有**放在这里：它现在是 `.tgrp::after` 用 CSS 画的
// （2026-10-18：原本是个 17px 的小按钮，点不到；改成整行可点 + 伪元素画箭头）。
