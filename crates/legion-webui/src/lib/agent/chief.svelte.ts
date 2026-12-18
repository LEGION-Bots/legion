/**
 * **总管（chief of staff）的前端状态**（issue #1111 阶段二）。
 *
 * > 谁是这家公司的总协调 —— 启动时默认进入他的会话，左侧列表上给他一顶皇冠。
 *
 * ══════════════════════════════════════════════════════════════
 * 真相源在**磁盘**，不在这个文件
 * ══════════════════════════════════════════════════════════════
 * `~/.legion/org.toml` 的 `chief_of_staff` 是唯一真相；
 * 「这人还在不在」要跟 `profiles/` 对一遍（那是 Rust 侧的活）。
 *
 * 这里只做两件事：
 * 1. **缓存一次读回来的快照**（界面要它才能画皇冠，不能每次渲染都打 IPC）
 * 2. **把三态翻译成界面能直接用的两个问题**：谁是？有没有指错人？
 *
 * ⚠️ 缓存的是**读回来的值**，不是「我以为的值」—— 每次设完都用后端返回的
 * `OrgView` 整个替换（`orgSetChief` 返回完整回执，不是 `void`）。
 * 这样就不存在「本地乐观更新跟磁盘不一致」这种状态。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 为什么三态判定只写一遍（`chiefIdOf` / `staleIdOf`）
 * ══════════════════════════════════════════════════════════════
 * 消费方已经有两个（启动选谁、列表画皇冠），将来还会有（邮局默认收件人）。
 * 让每处自己 `view.chief.kind === "chief"` 的话：
 * - 加第四态（比如「总管位指向一个禁用的账号」）时**没人知道要改几处**
 * - `stale` 那种「有 id 但不该用」的态，是最容易被就地读成 `id` 的那种
 *
 * ⇒ 只在**这里**判，别处一律调这两个函数。
 */

import type { ChiefView, OrgView } from "$lib/ipc/contract";
import { ipc } from "$lib/ipc";

/**
 * ⭐ **有效总管的 id**（没有 ⇒ `null`）。
 *
 * ⚠️ `stale` 返回 `null` —— 它不是「有总管」，它是「配了个死人」。
 * 拿它去选会话 / 投信，就是拿一个不存在的收件人干活。
 */
export function chiefIdOf(view: OrgView | null | undefined): string | null {
  const c = view?.chief;
  return c && c.kind === "chief" ? c.id : null;
}

/**
 * ⭐ **总管位指向的那个「已经不在」的 id**（没指错 ⇒ `null`）。
 *
 * 这个值唯一的用途是**提示用户**：`org.toml` 里留了一个死 id，
 * 不提示就永远没人清（后端只在删 agent 的那一瞬间清，手改文件就绕过了）。
 */
export function staleIdOf(view: OrgView | null | undefined): string | null {
  const c = view?.chief;
  return c && c.kind === "stale" ? c.id : null;
}

/** 某个人是不是当前总管（画皇冠用）。 */
export function isChiefOf(view: OrgView | null | undefined, id: string): boolean {
  return chiefIdOf(view) === id;
}

/**
 * 启动时**选谁**：总管优先，否则第一个。
 *
 * ## ⚠️ 为什么「总管优先」还要再校一次 `agents.some(...)`
 *
 * 后端已经保证 `chief` 是「有效」的（人确实在 profiles 里）。
 * 但前端拿到的 `agents` 是**另一次 IPC** 的结果 —— 两个快照之间有窗口
 * （后端删了人、我读到的列表还是旧的）。校一次是 O(n) 的小事，
 * 而选一个不存在的 id 会让整个会话区空着，看起来像「应用坏了」。
 *
 * ## ⚠️ `agents` 为空 ⇒ `""`（不是 `undefined`）
 *
 * 跟改之前的行为**逐字一致**：`agents[0]?.id ?? ""`。空串在下游是
 * 「没选任何会话」，各处都已经处理过它。
 */
export function pickInitialAgentId(
  agents: readonly { id: string }[],
  chiefId: string | null,
): string {
  if (chiefId && agents.some((a) => a.id === chiefId)) return chiefId;
  return agents[0]?.id ?? "";
}

/**
 * 存储能力。异步（真实现走 IPC）。
 *
 * 单测注入内存版，不碰网络 / Tauri。
 */
export type ChiefStorage = {
  /** 读当前组织关系 */
  load(): Promise<OrgView>;
  /** 设（`id`）或清（`null`）总管，返回**写完之后**的完整快照 */
  setChief(agentId: string | null): Promise<OrgView>;
};

/** 真实现：`orgGet` / `orgSetChief` 两条 IPC。 */
export function ipcChiefStorage(): ChiefStorage {
  return {
    load: () => ipc.call("orgGet", {}),
    setChief: (agentId) => ipc.call("orgSetChief", { agentId }),
  };
}

/**
 * 内存存储（单测用）。
 *
 * ⚠️ **要模拟后端的三态判定**，不能直接回显传进来的 id ——
 * 真后端拿 `agentId` 跟 `profiles/` 对一遍，不存在就 reject。
 * 如果 mock 永远成功，前端「设了个已经没了的人」那条分支就永远测不到。
 */
export function memoryChiefStorage(
  initial: { chief?: string | null; known: string[] } = { known: [] },
): ChiefStorage {
  const known = new Set(initial.known);
  let chief: string | null = initial.chief ?? null;

  const view = (): OrgView => {
    let c: ChiefView;
    if (chief === null) c = { kind: "vacant" };
    else if (known.has(chief)) c = { kind: "chief", id: chief };
    else c = { kind: "stale", id: chief };
    return { sections: {}, chief: c, path: "~/.legion/org.toml" };
  };

  return {
    load: async () => view(),
    setChief: async (agentId) => {
      if (agentId !== null && !known.has(agentId)) {
        throw new Error(`agent "${agentId}" not found`);
      }
      chief = agentId;
      return view();
    },
  };
}

export function createChiefStore(storage: ChiefStorage = ipcChiefStorage()) {
  /** 最近一次读/写回来的快照。`null` = 还没读到（不是「没有总管」） */
  let value = $state<OrgView | null>(null);
  /** 是否已经尝试过至少一次读取 */
  let ready = $state(false);
  /** 读取失败的原因（`null` = 没失败）。**不伪装成 `vacant`** */
  let error = $state<string | null>(null);

  /** 有效总管 id（没有 ⇒ `null`）—— 消费方一律用这个，不要自己挖三态 */
  const id = $derived(chiefIdOf(value));
  /** 总管位指错人的那个 id（没有 ⇒ `null`） */
  const stale = $derived(staleIdOf(value));

  /**
   * 启动时读一次。
   *
   * ⚠️ **不只启动**（#1605）：`workbench/store.svelte.ts` 的 `loadAgents()` 末尾
   * 也会调它 —— `org.toml` 的 `chief_of_staff` 会被后端**跟伙伴名单同时**改掉
   * （全新安装建第一个 agent ⇒ 新来的顶上；删掉总管 ⇒ 清空），名单重读后不跟着重读
   * 就会停在启动那一瞬的 `vacant`。那个位置是重读的唯一入口，别另开第二条。
   *
   * ## ⚠️ **永不 reject**
   *
   * 调用点在启动链上（`App.svelte` onMount）。它失败只该导致
   * 「默认选 `agents[0]`」，不该让整个应用起不来。
   * 所以这里吞掉异常，只记下 `error`（界面想看能看到）。
   *
   * ⚠️ 但**不把失败伪装成 `vacant`**：`value` 保持 `null`，
   * `error` 有值。两者的区别是「真的没有总管」vs「不知道有没有」——
   * 后者如果显示成「还没有总管」，用户去设一个，而磁盘上其实早有一个。
   */
  async function load(): Promise<void> {
    try {
      value = await storage.load();
      error = null;
    } catch (e) {
      error = e instanceof Error ? e.message : String(e);
      // i18n-exempt: 只进 console，不上屏（界面上有 error 态可显示）
      console.warn("[legion] 读组织关系失败（总管标记不显示，默认选第一个）：", e);
    } finally {
      ready = true;
    }
  }

  /**
   * ⭐ 设 / 清总管。
   *
   * ## ⚠️ 这里**必须 await + 冒泡错误**（跟 `pinnedAgents.toggle` 相反）
   *
   * 置顶是**偏好**（存不住只是下次顺序变），总管是**数据**
   * （写没写上决定邮局收件人是谁）。所以：
   * - 不乐观更新 —— 界面等后端回执再变，避免「看着设上了、实际没写盘」
   * - 失败要 reject 出去，让调用方弹提示
   *
   * ## ⚠️ 用回执**整个替换**，不做局部 patch
   *
   * 后端返回的是写完之后重新算出来的完整 `OrgView`（含部门 / 路径 / 三态）。
   * 局部改 `value.chief` 就等于在前端第二份「三态怎么算」——
   * 而这个 PR 里唯一的三态判定只该在 `chiefIdOf` / `staleIdOf` 里。
   */
  async function setChief(agentId: string | null): Promise<void> {
    try {
      value = await storage.setChief(agentId);
      error = null;
    } catch (e) {
      // ⚠️ **先记下来再抛** —— 调用方（左栏那个图标的 onclick）
      //    不能弹出会话框，它只能把这个错误交给界面显示。
      //    吞掉不记的话，用户看到的就是「点了没反应」。
      error = e instanceof Error ? e.message : String(e);
      throw e;
    }
  }

  return {
    /** 最近一次快照（`null` = 还没读到） */
    get value() {
      return value;
    },
    /** 有效总管 id */
    get id() {
      return id;
    },
    /** 总管位指错人的 id */
    get stale() {
      return stale;
    },
    /** 读取是否已经尝试过 */
    get ready() {
      return ready;
    },
    /** 读取失败的原因 */
    get error() {
      return error;
    },
    isChief: (agentId: string) => isChiefOf(value, agentId),
    load,
    setChief,
  };
}

export type ChiefStore = ReturnType<typeof createChiefStore>;

/** 单例 */
let singleton: ChiefStore | null = null;

export function getChiefStore(): ChiefStore {
  if (!singleton) singleton = createChiefStore();
  return singleton;
}
