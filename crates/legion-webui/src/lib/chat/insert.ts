/**
 * 「把一段选中的话引用进聊天输入框」—— **全应用只有这一条路**。
 *
 * ## 为什么要有这个文件
 *
 * 到 2026-11-23 为止，划词引用有**两个入口**：
 *
 * | 入口 | 在哪 |
 * |---|---|
 * | 聊天气泡里划词（#716） | `ChatPane.svelte` 的 `quoteSelection()` |
 * | 右栏文档里划词（#239） | `Dock` 的 `DocApp.svelte` |
 *
 * 两处各自去拿 `MarkdownInputApi`，就会有两份「怎么插」的判据 —— 而这份判据
 * 有坑（见下），漂了就是「从文档里引用多一个空行 / 从气泡里引用吃掉了光标位置」。
 * ⇒ 输入框句柄和插入动作都收到这里，两个入口都只喊一声。
 *
 * ## ⚠️ 那条判据：必须 `insertParagraph()`，不能 `insertText("\n\n")`
 *
 * 实测（2026-11-20，真 MarkdownInput 探针）：文本节点里的连续换行会被序列化成
 * HTML 实体 `&#xA;`，agent 收到的是 `\> a&#xA;&#xA;评语`。真段落节点才是干净的
 * `\n\n`。原话见 `MarkdownInputApi.insertParagraph`。
 *
 * ## ⚠️ 返回 `false` 的两种情况，调用方**必须**说出来
 *
 * | 情况 | 意思 |
 * |---|---|
 * | 还没有句柄 | 输入框还没挂上（首帧 / 聊天区没显示） |
 * | 选中的是空白 | 没什么可引用 |
 *
 * 别静默失败 —— 用户点了「引用」什么都没发生，比按钮不存在更让人困惑。
 */

import { toQuote } from "./quote";

/**
 * 本模块**只用到两个方法** —— 所以这里写的是收窄后的结构类型，
 * 不是 `MarkdownInputApi` 全量。
 *
 * ⚠️ 为什么不 import 那个类型：`tsc` 对 `*.svelte` 只认默认导出
 * （`error TS2614`），而且收窄本身是对的 —— 一个只需要「插入」能力的地方
 * 不该握着「清空 / 覆盖 / 弹文件框」的句柄。
 */
export type ChatInputHandle = {
  /** 在光标处插入文本（有选区则替换） */
  insertText: (text: string) => void;
  /** 在光标处另起一个空段落 */
  insertParagraph: () => void;
};

/** 当前聊天输入框的句柄（`null` = 还没挂上 / 已经卸了）。 */
let handle: ChatInputHandle | null = null;

/**
 * 登记 / 注销聊天输入框。
 *
 * ⚠️ 谁登记谁**负责注销**（传 `null`）：组件销毁时不注销，这里就留着一个
 * 指向死编辑器的句柄，再点「引用」会静默插进一个没人看的文档里。
 */
export function setChatInput(api: ChatInputHandle | null): void {
  handle = api;
}

/**
 * 选中的文本 ⇒ 引用块 + 另起一个空段落（光标落在那儿）。
 *
 * @returns 真的插进去了吗（`false` 的两种情况见文件头，别当成功）
 */
export function quoteIntoInput(selected: string): boolean {
  const api = handle;
  if (!api) return false;
  const md = toQuote(selected);
  if (!md) return false;
  api.insertText(md);
  api.insertParagraph();
  return true;
}
