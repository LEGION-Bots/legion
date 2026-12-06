/**
 * 列表视图四个分组的**折叠状态** —— 纯逻辑（有单测），持久化在 store 里。
 *
 * ## 为什么单独一个文件（而不是塞进 `model.ts`）
 *
 * `model.ts` 是「条目长什么样 / 怎么筛怎么分」（业务逻辑）；这里是
 * **纯界面状态**（哪一段收起来了）。两者变更原因不同：
 * 换个排序规则不该碰折叠，加个分组也不该顺手改默认值。
 *
 * ## 为什么不是「收起来 = 不渲染」
 *
 * 收起只影响**条目**，组头（标题 + 计数）一定要还在 —— 见 `TodoPanel`
 * 模板里 `{#if !collapsed}` 只包 `{#each grp.items}`。
 * 「查到了却整段消失」跟 `model.ts` 里 `isVisible` 注释讲的是同一条：
 * 数据没丢，只是这一段合上了。
 */

import type { TodoStatus } from "./model";

/**
 * 列表视图里四个分组的**固定顺序**。
 *
 * ⚠️ 模板、折叠状态、序列化三处共用这一份 —— 原来模板里手写了一遍
 * `[{ key: "doing" }, { key: "pending" }, …]`，再加折叠状态就会有两份顺序。
 */
export const LIST_GROUP_ORDER: TodoStatus[] = ["doing", "pending", "done", "cancelled"];

/**
 * 默认哪些组是**收起**的。
 *
 * 判据（煊 2026-12-06）：「这玩意儿不能折叠」（指着已完成 / 已取消）。
 * 这两组是**归档性质**的 —— 已做完的、已放弃的，平时不需要逐条看，
 * 但计数得留着，让人知道"里面有多少"。
 *
 * ⚠️ 不要顺手把 `doing` / `pending` 也塞进来：那是**正在干的活**，
 * 默认看不见会让人以为列表空了。
 */
export const DEFAULT_COLLAPSED: TodoStatus[] = ["done", "cancelled"];

/** localStorage 键 —— 前缀 `legion.todo.` 跟其它界面状态分开 */
export const COLLAPSED_STORAGE_KEY = "legion.todo.collapsedGroups";

const LEGAL = new Set<string>(LIST_GROUP_ORDER);

/** 这一组现在是收起的吗 */
export function isGroupCollapsed(collapsed: readonly TodoStatus[], key: TodoStatus): boolean {
  return collapsed.includes(key);
}

/** 翻一下这一组 —— 返回新数组，不改入参 */
export function toggleCollapsed(collapsed: readonly TodoStatus[], key: TodoStatus): TodoStatus[] {
  return collapsed.includes(key)
    ? collapsed.filter((k) => k !== key)
    : [...collapsed, key];
}

/**
 * 存进 localStorage 的形态：按 `LIST_GROUP_ORDER` 排序的 JSON 数组。
 *
 * ⚠️ 排序不是强迫症：`["done","cancelled"]` 和 `["cancelled","done"]` 语义一样，
 * 但存成两种串会让"状态变没变"没法用字符串比对，也让人肉看存储时多一层噪音。
 */
export function serializeCollapsed(collapsed: readonly TodoStatus[]): string {
  return JSON.stringify(LIST_GROUP_ORDER.filter((k) => collapsed.includes(k)));
}

/**
 * 从 localStorage 读回来的东西 → 折叠集合。
 *
 * ⭐ **三种「空」要分开**（这里踩过一个很容易塌缩成两种的坑）：
 *
 * | 输入 | 含义 | 结果 |
 * |---|---|---|
 * | `null`（键不存在） | 用户从没用过这个版本 | **默认**（done + cancelled 收起） |
 * | `"[]"` | 用户**把所有组都展开了** | **空数组**（一个都不收） |
 * | 垃圾（非 JSON / 非数组 / `""`） | 存储坏了或被别人写过 | **默认** |
 *
 * ⚠️ 如果把 `"[]"` 也归到默认，用户手点开四个组 → 刷新 → 又收起来了，
 * 这就是「记忆状态」没记住。
 *
 * 数组里**非法项直接丢**（`"trash"` / 数字 / 大小写不对的），
 * 不因为一项脏数据就把整份丢掉 —— 那是把能救的信息一起扔。
 */
export function parseCollapsed(raw: string | null | undefined): TodoStatus[] {
  if (raw == null) return [...DEFAULT_COLLAPSED];

  let value: unknown;
  try {
    value = JSON.parse(raw);
  } catch {
    return [...DEFAULT_COLLAPSED];
  }
  if (!Array.isArray(value)) return [...DEFAULT_COLLAPSED];

  const wanted = new Set(value.filter((v): v is string => typeof v === "string"));
  return LIST_GROUP_ORDER.filter((k) => wanted.has(k) && LEGAL.has(k));
}
