/**
 * ⭐ **平台模块的「数据变了 → 界面刷新」接线**。
 *
 * ## 它解决什么
 *
 * 数据住在 Rust（SQLite），界面在前端进程。**改了数据不会自动同步** ——
 * agent 通过 tool 加了一条待办，用户正开着 todo 面板 ⇒ **他看不见**。
 *
 * > 「agent 说它加了、用户却看不到」**比没做还糟**。
 *
 * ## 为什么单独一个文件（不是塞进 `lib/events/wire.ts`）
 *
 * 两条通道**性质不同**，别混：
 *
 * | | `lib/events/wire.ts` | 本文件 |
 * |---|---|---|
 * | 谁发的 | **前端自己**（域之间解耦） | **Rust**（后端主动推） |
 * | 走什么 | 进程内 `Bus` | Tauri `emit` / IPC |
 * | 典型 | `workbench/say` → 落到某个会话 | `todo` 数据变了 → 面板刷新 |
 *
 * `legion_theme` 属于前者（数据住前端）；`todo` 属于后者（数据住 Rust）。
 * ⚠️ 2026-11-13：`legion_theme` 已删除（#453，它只是个 Rust 侧镜像）。
 *    这个对比仍然成立 —— 只是现在「数据住前端」那一类**没有活例子**了。
 *
 * ## ⭐ 加一个新的平台模块要做什么
 *
 * 1. `contract.ts` 的 `PlatformDomain` 加一项（如 `"mail"`）
 * 2. **本文件**的 `HANDLERS` 里加一行
 * 3. Rust 侧改完数据时调 `change_events::emit_domain_changed(app, "mail", ...)`
 *
 * ⚠️ **事件契约本身不用改** —— 只有一条通用的 `domain:changed`。
 *
 * ## ⚠️ 为什么一律「全量刷新」而不是「增量更新」
 *
 * 判据（煊 2026-10-21）：**数据量很小，直接刷新问题不大**。
 *
 * 增量更新要求前端维护一份「把某条 item 局部改掉」的逻辑 ——
 * **那份逻辑一旦跟真实数据漂移，就是「界面显示的和库里不一样」**，
 * 是最难查的一类 bug。
 *
 * ## ⚠️ 「全量刷新」不等于「界面重来」
 *
 * 这是最容易做错的地方，也是煊特意要求的：
 *
 * > 「不能把用户体验打断，能够像 vue 那样动态刷进去最好。
 * > 如果真的是闪一下、把界面刷没了重新点开来就太糟糕了。」
 *
 * 做到这点靠的是**状态分离**（前端已经这么做对了，不是这里新加的）：
 *
 * | 住哪 | 什么状态 | `refresh()` 会动它吗 |
 * |---|---|---|
 * | `todo` store | `items` / `groups` / `lists` | ✅ 换掉（这是数据） |
 * | `todo` store | `selection` / `viewMode` / `includeDone` / `openedId` | ❌ **不动**（这是 UI 状态） |
 * | `TodoPanel` 组件 | 展开/收起、输入框草稿 | ❌ 组件不重挂，不动 |
 * | `TodoDrawer` | 打开的是 `openedId`，内容从最新 `items` 里 `$derived` | ✅ **自动拿到新数据** |
 *
 * ⇒ 抽屉开着的时候 agent 改了那条待办，用户会**看到内容就地更新**，
 *   而不是「抽屉关掉、要重新点开」。
 */
import { ipc, type UnlistenFn } from "$lib/ipc";
import { todoStore } from "$lib/todo/store.svelte";
import { modelsStore } from "$lib/models/store.svelte";
import { scheduleStore } from "$lib/schedule/store.svelte";
import { messagesStore } from "$lib/messages/store.svelte";
import { mcpStore } from "$lib/mcp/store.svelte";
import { getUsageStore } from "$lib/usage/store.svelte";

/**
 * 哪个域变了 ⇒ 谁来刷新。
 *
 * ⚠️ **只在实现里写一次**，别在每个组件里各订阅一遍
 * （那样加一个模块要改 N 处，而且必然会漏）。
 */
// ⚠️ 导出是为了能**单测**「这个域登记了没」—— 那是加新模块时最容易漏的一步
//    （漏了的现象是「事件发出来了，界面永远不刷新」，只有真环境才看得见）。
export const DOMAIN_HANDLERS: Record<string, () => void> = {
  todo: () => {
    void todoStore.refresh();
  },
  /**
   * ⭐ 模型清单变了（#612 / 2026-11-17）。
   *
   * ## 什么时候会发
   *
   * | 时机 | 为什么 |
   * |---|---|
   * | 登录成功、`model_refresh::refresh()` 拉完 | 清单有了，界面该知道 |
   * | 登出 | 那份清单属于上一个账号了，要清空 |
   * | 启动时后台拉到 | 不然要等用户点开菜单才看得到 |
   *
   * ## ⚠️ `load(false)` = **读缓存**，不是重新拉网络
   *
   * Rust 侧在发事件**之前**已经把清单写进落盘缓存了（顺序不能反）。
   * 所以这里读一次是几毫秒的事 —— 用户看不到任何等待。
   */
  models: () => {
    void modelsStore.load();
  },
  /**
   * ⭐ 闹钟变了（2026-12-08）。
   *
   * ## 什么时候会发
   *
   * | 谁改的 | 入口 | `by` |
   * |---|---|---|
   * | 用户在这个面板上点 | `schedule_cmds.rs::notify_after` | `user` |
   * | agent 用 `legion_schedule_*` | `schedule_notifier.rs` | `agent` |
   * | 调度器（once 响完自动关） | 后台线程 | `system` |
   *
   * ## ⚠️ 为什么这条特别要紧
   *
   * 闹钟面板是按天铺开的网格 —— agent 新建的那条会落在**未来某一天的那一格**里。
   * 不刷新的症状是「agent 说建了，但用户在这一屏里找不到」，而且**看不出少了什么**。
   * （todo 那边少一行是一眼能看出来的，这里不是。）
   */
  schedule: () => {
    void scheduleStore.refresh();
  },
  /**
   * ⭐ 「你的消息」（#1467）—— 接口预留。
   *
   * ⚠️ 当前后端**不会**主动发 `domain:changed{messages}`：agent→user 的落信在
   *    `legion-mail::post()`，那一层没有 AppHandle，发事件得把 notifier 一路传进壳 ——
   *    那是 issue 第 4 条「云端通道」那单的活，本版不做。
   *    所以这里只是把 handler 接好：**等真通道那单开始发事件，这一行自动生效**。
   *    在那之前，面板靠首次 ensureLoaded + 用户手动刷新拿新消息（不是假绿：
   *    注释说清了它现在不响）。
   */
  messages: () => {
    void messagesStore.refresh();
  },
  /**
   * ⭐ MCP server 清单变了（#1691）。
   *
   * ## 什么时候会发
   *
   * | 谁改的 | 入口 | `by` |
   * |---|---|---|
   * | 用户在 MCP 面板装/删/开关 | `mcp_cmds.rs` | `user`（前端自己也会 loadInstalled，这里是幂等冗余） |
   * | agent 用 `legion_mcp install/remove` | `mcp_notifier.rs` | `agent`（前端只能靠这条） |
   *
   * 右栏启动台的源就是 `mcpStore.installed`，重拉一次入口就跟着更新。
   * `loadInstalled()` 内部有防重入，重复调不会打架。
   */
  mcp: () => {
    void mcpStore.loadInstalled();
  },
  /**
   * ⭐ 用量账本 / 价表变了（2026-12-23）—— 侧栏 footer 的今日 token / 累计估算。
   *
   * 后端每记一笔 LLM 请求、价表后台刷新完都发 `domain:changed{usage}`；
   * 这里只重拉 `getUsageStats`（本地读，微秒级）。
   */
  usage: () => {
    void getUsageStore().load();
  },
};

/**
 * ⭐ **注册一个「没有单例 store」的域处理器**（2026-12-07）。
 *
 * ## 为什么需要这个口子
 *
 * `DOMAIN_HANDLERS` 上面那些域读的是**模块级单例**（`todoStore` / `modelsStore`）。
 * 但 `agents` 域要刷的是 `wb`（`createWorkbenchStore()` 的实例）——
 * 它是 **`App.svelte` 造出来的**，模块层拿不到，而且测试会造第二份。
 * 硬让模块层去 import 一个单例，等于给 `wb` 再加一份「第二个真相」。
 *
 * ⇒ 留一个注册口：**谁拥有那个 store，谁来注册**（`App.svelte` 里一行）。
 *
 * ⚠️ 注册晚了会丢事件 —— 跟 `wireDomainChanges()` 一样，要在订阅**之前**注册。
 */
export function registerDomainHandler(domain: string, handler: () => void) {
  DOMAIN_HANDLERS[domain] = handler;
}

/**
 * 把一条变更事件分发给对应的刷新器。
 *
 * ⭐ **单独抽出来是为了能单测** —— `wireDomainChanges` 要真的挂 IPC，
 * 在 vitest 里不好造；而"分发给谁"是纯逻辑，能完整覆盖。
 *
 * 判据：一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出来。
 */
export function makeDomainDispatcher(
  handlers: Record<string, () => void>,
  onUnknown: (domain: string) => void = (domain) => {
    // ⚠️ **不静默吞掉**：说明 Rust 发了一个前端不认识的域
    //    （通常是加了新模块但忘了登记）。
    //    打日志而不是抛错 —— 一个域刷不了不该连累别的域。
    //
    // ⚠️ 下面**故意写在一行**：`check:i18n` 是按行扫的，
    //    多行 `console.warn(...)` 里的中文会被误判成硬编码 UI 文案。
    //    这是开发者日志（不进界面、不需要翻译），不该为它套 `t()`。
    // prettier-ignore
    console.warn(`[change-wire] 收到未知域 "${domain}" 的变更事件，没有对应的刷新器。如果刚加了平台模块，记得在 lib/platform/change-wire.ts 的 HANDLERS 里登记。`);
  },
): (e: { domain: string }) => void {
  return (e) => {
    const h = handlers[e.domain];
    if (!h) {
      onUnknown(e.domain);
      return;
    }
    h();
  };
}

/**
 * 订阅「某域数据变了」。
 *
 * @returns 取消订阅的句柄（`onMount` 的清理函数里调）
 */
export function wireDomainChanges(): Promise<UnlistenFn> {
  return ipc.listen("domain:changed", makeDomainDispatcher(DOMAIN_HANDLERS));
}
