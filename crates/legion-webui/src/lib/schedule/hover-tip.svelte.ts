/**
 * 甘特图上**那个唯一的**悬浮提示的状态。
 *
 * ## 为什么是单例，不是每个点包一个 Tooltip 组件
 *
 * 这是 2026-12-09 加 hover 时刻时的取舍，写清理由免得后人"优化"回去：
 *
 * | | 每点一个 `<Tooltip.Root>` | 这一份（单例 + 事件委托） |
 * |---|---|---|
 * | 组件实例数 | = 点数。「未来一月」× 每行每天 4 点 × N 行，可上千 | **恒定 1** |
 * | 挂载/卸载 | 滚动、换范围时整批重建（bits-ui 每个 trigger 一个 portal） | 一个 `{#if}` 节点 |
 * | 定位 | 每个实例自己算 anchor，滚动容器里要额外修正 | 每次 hover 时读一次 `getBoundingClientRect` |
 *
 * ⚠️ 这里**没有**断言"组件版会卡"——没量过的话不写。选它的理由是
 *    成本结构：点数随窗口天数线性涨，而单例的 DOM 成本是常数。
 *
 * ## 状态只有四样，都是"当前悬停的那一个"
 *
 * ⚠️ 不要往这里加"历史 hover""多个同时显示"之类的东西：tooltip 的语义就是
 *    **有且只有一个**。想显示两条信息就写进同一个字符串。
 */
export class TipState {
  /** 要显示的文案；`null` = 不显示 */
  text = $state<string | null>(null);
  /** 锚点中心 x（**视口坐标**，因为浮层是 `position: fixed`） */
  x = $state(0);
  /** 锚点上边 / 下边（看 `below`） */
  y = $state(0);
  /** 上方放不下 ⇒ 翻到锚点下方 */
  below = $state(false);

  show(text: string, x: number, y: number, below: boolean): void {
    this.text = text;
    this.x = x;
    this.y = y;
    this.below = below;
  }

  hide(): void {
    this.text = null;
  }
}

/**
 * 全模块共用的那一份。
 *
 * ⚠️ 模块级单例 ⇒ 一个页面里即使同时挂两个面板，也只会有一个 tooltip。
 *    目前只可能有一个面板，接受这个限制（多实例要改成 context，不提前做）。
 */
export const tip = new TipState();
