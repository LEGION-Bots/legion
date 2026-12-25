/**
 * 部门白板右栏（「部门待办」投射）的**布局判据** —— 纯函数，不碰 DOM 不碰 store。
 *
 * ## 为什么要单独一份，不再用 `window.innerWidth`
 *
 * P7 第一版的响应用的是 `window.innerWidth` 套聊天那套档位（`tierOfWindow`）。
 * 那是**错的尺子**：白板不住在窗口里，它住在 `Sidebar.Inset` 里 ——
 * 左栏展开吃掉 256px，同一扇窗下白板比窗口窄一截。
 * 窗口 1290 时白板只有 ~1033：拿窗口判「大档」，右栏就按大档内联，
 * 板面被两边一挤（煊 2026-12-25 截图：右栏被挤到只剩一条）。
 *
 * ⇒ 判据只认**白板自己这块容器的宽**（`ResizeObserver` 量 `.relative` 那一行），
 *   跟聊天区的 `rightLimits(areaW)` 同一套口径。
 *
 * ## 复用聊天右栏的三个零件
 *
 * | 零件 | 在哪 | 干什么 |
 * |---|---|---|
 * | `degradeLevel(areaW)` | `$lib/layout/columns` | 0 放得下三栏 / 1 只能缩 / 2 彻底放不下 |
 * | `dockWidth(areaW, desired)` | 同上 | 实际渲染宽（动态夹上下限；没量到时用 desired） |
 * | `persistRightWidth(areaW, desired)` | 同上 | 松手时该往存储里写什么（放不下 → `null` 不写） |
 *
 * 只有两样是白板自己的：**默认宽**（320 → 640，煊 2026-12-25「加宽一倍」）
 * 和**存储键**（跟聊天右栏的 `legion.rightWidth` 分开，两边各记各的）。
 */
import { degradeLevel, dockWidth, persistRightWidth } from "$lib/layout/columns";

/** 右栏默认宽度。P7 是 320，煊 2026-12-25「默认宽度加宽一倍」→ 640。 */
export const DEFAULT_BOARD_PANE_WIDTH = 640;

/** 右栏宽度的存储键（跟聊天右栏的 `legion.rightWidth` 是两个键，各自记） */
export const BOARD_PANE_WIDTH_KEY = "legion.board.todoPaneWidth";

/**
 * 右栏的两种画法（跟聊天右栏同构）：
 *
 * | 画法 | 什么时候（容器宽） | 怎么画 |
 * |---|---|---|
 * | `"column"` | `degradeLevel(areaW) === 0`（≥ 760） | 内联一栏，宽 `dockWidth()`，带拖拽条 |
 * | `"drawer"` | 否则（< 760） | `position:absolute` 浮在板面上，无拖拽条 |
 *
 * ⚠️ 还没量到容器宽（`areaW <= 0`，首帧 / SSR）时判 **`"column"`** ——
 *    跟 `dockWidth()` 的兜底同一条原则：量不到就别下结论，按用户想要的画。
 *    （若这里判 drawer，首帧会闪一下浮层再跳回内联。）
 */
export type BoardPaneMode = "column" | "drawer";

export function boardPaneMode(areaW: number): BoardPaneMode {
  if (!(areaW > 0)) return "column";
  return degradeLevel(areaW) === 0 ? "column" : "drawer";
}

/**
 * 浮层（drawer）形态下的宽度 —— **容器百分比**，不是固定 px。
 *
 * 跟聊天右栏抽屉同一个配方（`DockPane`：中档 90% 留条缝看得见背后、小档 100%）：
 * `degradeLevel(areaW) === 2`（容器连 375+ 的聊区都放不下）→ 全宽，
 * 否则 90% —— 留一条缝，让人看得见背后是板面。
 */
export function boardPaneDrawerWidth(areaW: number): string {
  return degradeLevel(areaW) === 2 ? "100%" : "90%";
}

/**
 * 解析存储里的白板右栏宽度。
 *
 * 判据同 `parseRightWidth`：**垃圾值一律归默认，不抛错**；
 * 只是默认值换成白板自己的 640（`parseRightWidth` 的默认是聊天那档的 620）。
 */
export function parseBoardPaneWidth(raw: string | null | undefined): number {
  if (!raw) return DEFAULT_BOARD_PANE_WIDTH;
  const n = Number(raw);
  if (!Number.isFinite(n) || n <= 0) return DEFAULT_BOARD_PANE_WIDTH;
  return n;
}

/** 实际渲染宽 —— 直接复用 `dockWidth()`（没量到 → desired；量到了 → 夹动态上下限） */
export function boardPaneWidth(areaW: number, desired: number): number {
  return dockWidth(areaW, desired);
}

/**
 * 松手时要写进 `BOARD_PANE_WIDTH_KEY` 的字符串；`null` = **别写**（放不下时保住上次的意图）。
 * 判据本身在 `persistRightWidth()` 里（#851），这里不另立一份。
 */
export function persistBoardPaneWidth(areaW: number, desired: number): string | null {
  return persistRightWidth(areaW, desired);
}
