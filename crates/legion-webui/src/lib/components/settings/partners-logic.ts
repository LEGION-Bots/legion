/**
 * 「伙伴」列表的**纯逻辑** —— 过滤 + 排序 + 选中解析。
 *
 * ## 为什么单独一个文件（AGENTS.md §2.4）
 *
 * > **状态不能只活在组件里**：纯函数（vitest 可测）→ 薄 store → 组件只管渲染。
 * > 判据：一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出组件。
 *
 * 「搜索怎么匹配」「按什么排」「选中的人没了怎么办」这三件事
 * **跟 Svelte 无关**，能单测 ⇒ 不该埋在 `.svelte` 的 `$derived` 里。
 */
import type { DiscoveredAgent } from "$lib/ipc/contract";

/**
 * 按搜索词过滤 + 按 **id** 排序。
 *
 * ## ⚠️ 为什么按 id 排而不是昵称
 *
 * 昵称**可以改**。按昵称排的话，用户改个名 ⇒ 那一行跳到别的位置 ⇒
 * 「我刚才看的那个」找不着了。`id` 永不改（它是身份）⇒ 顺序稳定。
 *
 * （跟 `org.toml` 用 `BTreeMap` 而不是 `HashMap` 是同一个理由：顺序稳定。）
 *
 * ## ⚠️ 搜索匹配哪些字段
 *
 * `nickname`（用户平时怎么叫它）和 `id`（目录名）**都匹配** ——
 * 用户可能记得 id 但忘了改过昵称，也可能反过来。
 * 大小写不敏感、前后空格忽略。
 */
export function filterAndSortAgents(
  agents: readonly DiscoveredAgent[],
  query: string,
): DiscoveredAgent[] {
  const q = query.trim().toLowerCase();
  const hit = q
    ? agents.filter(
        (a) => (a.nickname ?? "").toLowerCase().includes(q) || a.id.toLowerCase().includes(q),
      )
    : agents;
  // ⚠️ 不改原数组（`agents` 来自 store，动了会污染唯一事实源）
  return [...hit].sort((x, y) => x.id.localeCompare(y.id));
}

/**
 * 从列表里找出被选中的那个。
 *
 * ## ⚠️ 为什么要单独一个函数
 *
 * `selected` 是**一个 id 字符串**，而列表是**会变的**（创建 / 移除 / 刷新）。
 * 用户选中 `adai` 之后把它移除了 ⇒ `selected` 还指着 `"adai"`，但人已经不在了。
 *
 * ⇒ 详情栏必须**安静地退回空态**，不能崩、不能留住幽灵。
 *   这个「查找不到就是 null」的语义值得单测，不该靠 `?.` 随手兜住。
 */
export function resolveSelected(
  agents: readonly DiscoveredAgent[],
  selected: string | null,
): DiscoveredAgent | null {
  if (!selected) return null;
  return agents.find((a) => a.id === selected) ?? null;
}
