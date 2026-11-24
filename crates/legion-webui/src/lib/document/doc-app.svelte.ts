/**
 * 「文档 app 现在要看哪一份」—— **一份状态，一个入口**。
 *
 * ## 为什么要单独一个模块，而不是组件内部的 `$state`
 *
 * 有**两个**来源要求文档 app 显示某份文件：
 *
 * | 来源 | 什么时候 |
 * |---|---|
 * | 人在 app 里点「打开…」 | 立刻 |
 * | 后端说「agent 调了 `legion_show({path})`」 | 下一步接线（Rust → 事件） |
 *
 * 状态住在组件里，第二条就够不着 —— 那就得给组件开一个 `export function`
 * 或塞一个 ref，两种都是「让外部改组件内部」。⇒ 状态放这儿，两边都只是写它。
 *
 * ⚠️ 这里**只管「是哪一份」**，不管「右栏开没开 / 有没有 tab」——
 * 那是 workbench store 的事（会话级）。混在一起会让「agent 展示一份文档」
 * 隐式地替用户改右栏布局。
 */

/** 要预览的文件绝对路径（`null` = 还没有）。 */
let path = $state<string | null>(null);

/**
 * ⭐ **该读写的那份**（PDF 的副本路径）。`null` = 这份不需要副本。
 *
 * ## 为什么这格必须由**外面**给，不能组件自己算
 *
 * 副本是 `legion-core` 在 `show_inline()` 里开的（`copy_for_edit`），
 * 前端算不出来 —— 它不知道该不该开、也不知道落哪个目录。
 *
 * ⚠️ 以前 `documentStore.loadExternal()` 里写着 `editing = path`，
 * 注释是「服务端已经保证这是副本」。那句话在**外部窗口**那条路上成立，
 * 在右栏这条路上**不成立**（右栏拿到的是 agent 给的原始路径）——
 * 直接传原件进来会让标注写进用户文件（#943 那个 P0 换条路重演）。
 */
let editing = $state<string | null>(null);

/**
 * 递增的「换了一份」计数。
 *
 * ⚠️ 为什么需要它：用户可能**再要一次同一份**（文件刚被 agent 重写过）。
 * 只比 `path` 变没变的话，第二次点击什么都不发生 —— 那看起来就是坏了。
 * 用计数当依赖，`open()` 每次都算「新的一份」。
 */
let seq = $state(0);

export const docApp = {
  /** 要看的那份（`null` = 空态：显示「打开一份文档」）。 */
  get path() {
    return path;
  },
  /**
   * 该读写的那份（副本）。`null` = 这份不需要副本（html / md / 图片…）。
   *
   * ⚠️ 组件**只该往这上面写**。`null` 时就是「这份不能标注」，
   * 不是「等于 path」—— 那个等号是 #943 的病根。
   */
  get editing() {
    return editing;
  },
  /** 换一份了的计数 —— 组件用它当 `$effect` 的依赖。 */
  get seq() {
    return seq;
  },
  /**
   * 让它看这一份（同一个路径再调一次也会重新加载）。
   *
   * @param p 原件路径（显示来源用）
   * @param copy 该读写的那份（副本）—— **PDF 必须给**，否则不能标注。
   *   其余类型给 `null`（我们不碰它们的文件）。
   */
  open(p: string, copy: string | null = null): void {
    path = p;
    editing = copy;
    seq += 1;
  },
  /** 清掉（关 tab / 出错退出时用）。 */
  clear(): void {
    path = null;
    editing = null;
    seq += 1;
  },
};
