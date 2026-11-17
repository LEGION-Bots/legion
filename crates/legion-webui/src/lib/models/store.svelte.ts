/**
 * 模型选择的 store（#619）—— **薄薄一层**：调 IPC + 把结果接到 `$state`。
 *
 * ## ⚠️ 判据（`AGENTS.md` §5）：业务逻辑放纯函数，组件只管渲染
 *
 * 三态判断、`vision` 的 `null` / `false`、`models[0]` 兜底、三元组合并 ——
 * 全在 `./model.ts`（有单测）。这个文件只做三件事：
 * 1. **懒加载** `listModels`（打网络，15s 超时）
 * 2. 调 `setAgentModel`，把 `applied`（磁盘真相）记下来
 * 3. 把错误**留住**（不吞）给组件显示
 *
 * ## ⚠️ 为什么懒加载，而不是启动就拉
 *
 * `list_models` **会打网络**（15 秒超时）。启动路径上拉一次 =
 * 没登录 / 网络差的时候启动多等 15 秒，而绝大多数用户这一轮根本不换模型。
 *
 * ⇒ 用户**第一次点开选择器**才拉。拉过就缓存（同一份清单不重复拉，
 *   除非 `load(true)` 显式要求）。
 *
 * ## ⚠️ 为什么 override 只记「改过的」
 *
 * profile 里的 `model` / `provider` / `effort` 是**磁盘事实**（`listAgents` 带回来的）。
 * 改完模型后磁盘变了，但 `listAgents` 不会重新跑 ⇒ 这里记一份 `applied`，
 * 读的时候**优先用 override**。
 *
 * 跟「两份存储会漂」的区别：override 的**生命周期只到下次 `listAgents`**，
 * 而且它存的是**后端刚刚返回的磁盘真相**，不是前端自己算的。
 */

import { ipc } from "$lib/ipc";
import type { ModelChoices } from "$lib/ipc/contract";
import { prefsOf, type ModelPrefs } from "./model";

/** 把 `unknown` 的异常变成一句人能读的话（别把 `[object Object]` 给用户看）。 */
function msgOf(e: unknown): string {
  if (e instanceof Error) return e.message;
  if (typeof e === "string") return e;
  return String(e);
}

export function createModelsStore() {
  /** 清单；`null` = **还没拉过**（跟「拉到了是空的」是两件事） */
  let choices = $state<ModelChoices | null>(null);

  /** 正在拉清单 */
  let loading = $state(false);

  /**
   * 拉清单这一层失败（IPC 抛错 / 后端崩）。
   *
   * ⚠️ 跟 `choices.unavailableReason` **不是一回事**：
   * 那个是「后端正常回答，但拉不到 dgc 的清单」（没登录 / 网络）；
   * 这个是「这条 IPC 本身炸了」。分开存，因为修法不同。
   */
  let loadError = $state<string | null>(null);

  /** 正在保存（防连点） */
  let saving = $state(false);

  /** 保存失败了吗（后端 `ok: false` 或这条 IPC 直接抛了） */
  let saveFailed = $state(false);

  /** 保存失败的原因；空串 = 失败了但后端没给原因（**别自己编一句**） */
  let saveError = $state<string | null>(null);

  /** 每个 agent 的**磁盘真相**（`set_agent_model` 的 `applied`） */
  let applied = $state<Record<string, ModelPrefs>>({});

  /** 同一次拉清单的并发合并（连点两下选择器不该打两遍网络） */
  let inflight: Promise<void> | null = null;

  /**
   * 拉清单（幂等）。
   *
   * @param force 忽略缓存的 `choices` 重新拉（目前只有「重试」按钮用）
   */
  function load(force = false): Promise<void> {
    if (inflight) return inflight;
    if (choices !== null && !force) return Promise.resolve();

    loading = true;
    loadError = null;
    inflight = (async () => {
      try {
        choices = await ipc.call("listModels", {});
      } catch (e) {
        // ⚠️ **不把 choices 置空** —— 之前拉到过的清单比「什么都没有」有用
        loadError = msgOf(e);
      } finally {
        loading = false;
        inflight = null;
      }
    })();
    return inflight;
  }

  /**
   * 某个 agent 现在**实际**的偏好。
   *
   * 优先级：刚保存的磁盘真相（`applied`）> profile 里的值 > `null`（没配）。
   */
  function prefsFor(
    agentId: string,
    agent:
      | {
          model?: string;
          provider?: string;
          effort?: ModelPrefs["effort"] | undefined;
        }
      | null,
  ): ModelPrefs {
    return applied[agentId] ?? prefsOf(agent);
  }

  /**
   * 保存。
   *
   * @returns 成功了没（失败原因留在 `saveError` 里，**不吞**）
   *
   * ⚠️ 三件事都写进注释是因为它们都会「静默错」：
   * · 三个字段**一起传**（只传一个会把另外两个抹掉 —— 见 `withModel` / `withEffort`）
   * · 成功时用返回的 `applied` 刷新，**不用入参**（trim / 被拒过时两者不同）
   * · 后端说「写进去了但路由表没重载」时 `ok` 是 **false** —— 那句错误必须显示出来
   */
  async function save(agentId: string, next: ModelPrefs): Promise<boolean> {
    saving = true;
    saveFailed = false;
    saveError = null;
    try {
      const r = await ipc.call("setAgentModel", {
        agentId,
        model: next.model,
        provider: next.provider,
        effort: next.effort,
      });
      if (!r.ok) {
        // ⚠️ 后端没给原因就**留空**，不自己编一句 —— 文案由组件用 `t()` 兜底
        saveFailed = true;
        saveError = r.error ?? "";
        return false;
      }
      if (r.applied) {
        applied = {
          ...applied,
          [agentId]: {
            model: r.applied.model,
            provider: r.applied.provider,
            effort: r.applied.effort,
          },
        };
      }
      return true;
    } catch (e) {
      saveFailed = true;
      saveError = msgOf(e);
      return false;
    } finally {
      saving = false;
    }
  }

  /** 这一次的错误（拉清单 / 保存，谁最近谁说话）；空串也算「有错误」 */
  const error = $derived(saveFailed ? (saveError ?? "") : loadError);

  return {
    get choices() {
      return choices;
    },
    get loading() {
      return loading;
    },
    get saving() {
      return saving;
    },
    get error() {
      return error;
    },
    get saveFailed() {
      return saveFailed;
    },
    load,
    prefsFor,
    save,
    /** 清掉上一次的保存错误（重新打开菜单时用，别让旧错误一直挂着） */
    clearError() {
      saveFailed = false;
      saveError = null;
      loadError = null;
    },
  };
}

export type ModelsStore = ReturnType<typeof createModelsStore>;
