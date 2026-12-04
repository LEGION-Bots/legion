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

/**
 * 一个域的刷新器。
 *
 * ⚠️ 收下**整条事件**（不是只收 `domain`）：有些域需要知道「谁的那份变了」——
 * `chat` 就是（一轮跑完落库了，只该重读**那一个 agent**的会话）。
 * 不需要的域按 TS 的规则少写参数就行（`todo: () => {...}`）。
 *
 * ⚠️ 参数类型故意是 [`DomainChangeNotice`]（只有两个字段）而不是整个
 * `DomainChangedEvent`：分发器**只消费这两项**，剩下的原样透传。
 * 写成整个事件的话，单测里造一条事件就得填齐 `by` —— 而 `by`
 * 恰好是前端现在**不看**的那个字段（见 `contract.ts`）。
 */
export type DomainChangedHandler = (e: DomainChangeNotice) => void;

/**
 * 分发器**真正用得上**的那两个字段。
 *
 * ⚠️ 运行时拿到的是**整个事件对象**（分发处不拷贝、不重建）——
 * 这里窄只是为了「分发的契约说清楚」，不是为了丢字段。
 */
export type DomainChangeNotice = {
  /** 哪个域 */
  domain: string;
  /** ⭐ 哪个 agent 的那份变了（只有 `chat` 带） */
  agent?: string;
};

/**
 * 哪个域变了 ⇒ 谁来刷新。
 *
 * ⚠️ **只在实现里写一次**，别在每个组件里各订阅一遍
 * （那样加一个模块要改 N 处，而且必然会漏）。
 */
// ⚠️ 导出是为了能**单测**「这个域登记了没」—— 那是加新模块时最容易漏的一步
//    （漏了的现象是「事件发出来了，界面永远不刷新」，只有真环境才看得见）。
export const DOMAIN_HANDLERS: Record<string, DomainChangedHandler> = {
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
};

/**
 * 把一条变更事件分发给对应的刷新器。
 *
 * ⭐ **单独抽出来是为了能单测** —— `wireDomainChanges` 要真的挂 IPC，
 * 在 vitest 里不好造；而"分发给谁"是纯逻辑，能完整覆盖。
 *
 * 判据：一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出来。
 */
export function makeDomainDispatcher(
  handlers: Record<string, DomainChangedHandler>,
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
): (e: DomainChangeNotice) => void {
  return (e) => {
    const h = handlers[e.domain];
    if (!h) {
      onUnknown(e.domain);
      return;
    }
    h(e);
  };
}

/**
 * 订阅「某域数据变了」。
 *
 * @param extra  **调用方自己管的域** —— 这类刷新器需要调用方的状态（当前在看谁、
 *               要不要重拉库），收不进本模块的全量表。
 *
 *               ⭐ `chat` 就是这一类：一轮跑完落库后要重读**当前那个会话**，
 *               而“当前那个会话”住在 `App.svelte`（`chat.agentId`），
 *               本模块不碰 chat store（否则它要认识半个前端）。
 *
 *               ⚠️ 合并方向是 `{...DOMAIN_HANDLERS, ...extra}` —— 后者能盖掉前者。
 *               允许盖是故意的：App 有比本模块更具体的信息。
 *               但**不要**因此把 `todo` / `models` 搬到 App 去** —— 它们没有调用方状态,
 *               留在这里才能被 `DOMAIN_HANDLERS` 那张表钉住（加新模块必登记的纪律）。
 * @returns 取消订阅的句柄（`onMount` 的清理函数里调）
 */
export function wireDomainChanges(
  extra: Record<string, DomainChangedHandler> = {},
): Promise<UnlistenFn> {
  return ipc.listen(
    "domain:changed",
    makeDomainDispatcher({ ...DOMAIN_HANDLERS, ...extra }),
  );
}
