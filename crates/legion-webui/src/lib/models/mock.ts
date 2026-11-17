/**
 * 模型选择的**假实现**（快通道 / 单测用）—— #619。
 *
 * ## ⚠️ 逻辑为什么不写在 `mock-adapter.ts` 里
 *
 * 同 Todo / 进程的做法：这份假实现要能被**单测直接调用**（`resetModelsMock()`），
 * 也要能按场景切（`?models=empty|offline|nogin`）—— 塞进那个 3000 行的
 * adapter 里就两样都做不到了。
 *
 * ## ⚠️ 夹具刻意覆盖了 issue #619 那四条陷阱
 *
 * | 夹具 | 覆盖哪条 |
 * |---|---|
 * | `qwen3.8-flash`：`vision: false` | 真·不能看图 ⇒ **该置灰** |
 * | `llama-x`：`vision: null` | **不知道** ⇒ **不许置灰**（混了就出错） |
 * | `vision-pro`：`context: 0` | 上下文未知 ⇒ 不显示（不是「0 tokens」）|
 * | 一个都不在售（`?models=empty`）| `empty: true` 但 **不是错误** |
 * | 拉不到（`?models=offline`）| `unavailableReason` 有值 |
 *
 * ⚠️ 顺序 = **商品排序**（前端不许重排）。夹具里 `deepseek-flash` 排第一，
 * 就是为了让「按字母重排」这种错在快通道里一眼看得出来（它排不到第一了）。
 */

import type { ModelChoices, ModelEffortValue } from "$lib/ipc/contract";

/** 一个 agent 的模型偏好（mock 里记的是这件事） */
export type MockPrefs = {
  model: string | null;
  provider: string | null;
  effort: ModelEffortValue | null;
};

/**
 * 在售模型夹具。
 *
 * ⚠️ 改这里时**不用**同步改 Rust —— 这是纯前端假数据（真清单来自 dgc）。
 * 但 `model` 的值要像真的（`deepseek-flash` 是本机网关照抄过来的真 id）。
 */
const READY_CHOICES: ModelChoices = {
  models: [
    {
      model: "deepseek-flash",
      display: "DeepSeek V4.1 Flash",
      context: 1048576,
      vision: true,
      isDefault: true,
      provider: "dgc",
    },
    {
      model: "qwen3.8-flash",
      display: "Qwen3.8 Flash",
      context: 128000,
      // ⚠️ 明确「不能看图」—— 界面上该有标记
      vision: false,
      isDefault: false,
      provider: "dgc",
    },
    {
      model: "opencode-go/gpt-5",
      // i18n-exempt: **服务端给的展示名**（真清单来自 dgc，本来就不翻译）。
      //   这里只是照抄一条像真的字符串 —— 它不是我们的 UI 文案。
      display: "GPT-5（第三方）",
      context: 400000,
      // ⚠️ **不知道**能不能看图 —— 不许当 false 处理
      vision: null,
      isDefault: false,
      provider: "dgc",
    },
    {
      model: "vision-pro",
      display: "Vision Pro",
      // ⚠️ 未知上下文 ⇒ 不显示
      context: 0,
      vision: true,
      isDefault: false,
      provider: "dgc",
    },
    // ── ⭐ BYOK 那半段（#625 P1）—— 自营的排在前面，这段跟在后面 ──
    //
    // ⚠️ 下面这条**跟第一条同名**（`deepseek-flash`），这是**故意的**：
    //    不同 provider 必然重名，界面上必须能区分出两条。
    //    只显示 display 的话用户会看到两个一模一样的「DeepSeek V4.1 Flash」。
    {
      model: "deepseek-flash",
      display: "DeepSeek V4.1 Flash",
      context: 0,
      vision: null,
      isDefault: false,
      provider: "magpie",
    },
    {
      model: "opencode-go/qwen3.8-flash",
      display: "opencode-go/qwen3.8-flash",
      context: 0,
      vision: null,
      isDefault: false,
      provider: "magpie",
    },
  ],
  defaultModel: "deepseek-flash",
  empty: false,
  unavailableReason: null,
  cachedAt: null,
  stale: false,
};

/**
 * 按 URL 参数选夹具 —— 跟 `?account=out` / `?processes=empty` 同一套手法。
 *
 * | `?models=` | 场景 |
 * |---|---|
 * | （不传）/ `ready` | 正常 |
 * | `empty` | 一个都不在售（**不是错误**）|
 * | `offline` | 拉不到（没登录 / 网络）|
 * | `noreason` | 空的、但后端没说为什么（用来验「别编原因」）|
 */
function fixture(signedIn = true): ModelChoices {
  const mode =
    typeof globalThis.location !== "undefined"
      ? new URLSearchParams(globalThis.location.search).get("models")
      : null;

  // ⚠️⚠️ **未登录就拿不到清单** —— 跟真实现（`list_models` 先判 `is_signed_in`）一致。
  //
  // 不这么做的话，快通道里「启动时已经有清单」和「登录后才有清单」**看不出区别**，
  // 那「登录 → 事件 → 清单刷出来」这条链路就永远验不到。
  //
  // ⚠️ 例外：`?models=offline` 之类显式指定**故障场景**时照旧返回 ——
  //    那些场景本身就是「后端给了原因」，不受登录态影响。
  if (!signedIn && mode === null) {
    return {
      models: [],
      defaultModel: null,
      empty: false,
      // i18n-exempt: mock 夹具，模拟 Rust 侧 `list_models` 给的字符串
      unavailableReason: "还没登录 —— 模型清单要登录后才能拿到。登录后会自动刷新。",
      cachedAt: null,
      stale: false,
    };
  }

  switch (mode) {
    case "empty":
      return {
        models: [],
        defaultModel: null,
        empty: true,
        unavailableReason: null,
        cachedAt: null,
        stale: false,
      };
    case "offline":
      return {
        models: [],
        defaultModel: null,
        empty: false,
        // i18n-exempt: mock 的夹具（模拟后端给的字符串）。真实现的
        //   `unavailableReason` 来自 Rust（`model_cmds`），前端只是转发 —— 外部串不进消息表。
        unavailableReason: "没登录 —— 登录后才有可选模型",
        cachedAt: null,
        stale: false,
      };
    case "noreason":
      return {
        models: [],
        defaultModel: null,
        empty: false,
        unavailableReason: null,
        cachedAt: null,
        stale: false,
      };
    default:
      // ⭐ `?models=many` —— **93 条**（本机 magpie 网关的真实规模）。
      //
      // ⚠️ 这个场景存在的唯一目的：**验证菜单不会「突破天际」**。
      //    2026-11-17 煊的截图就是它 —— 自己搓的那个 `Menu` 没有 `max-height`，
      //    93 条一路长到窗口顶端。换官方 `DropdownMenu` 之后必须能封顶 + 内部滚动。
      if (mode === "many") {
        // ⚠️ **两个 provider** —— 光有一家的话分组功能看不出来
        // （#625 P1 之后 `provider` 是真的了，分组该真的分组）。
        const models = Array.from({ length: 93 }, (_, i) => {
          // 前 60 条 dgc（在售商品），后 33 条 magpie（byok 网关）
          const provider = i < 60 ? "dgc" : "magpie";
          return {
            model: `${provider}/model-${String(i + 1).padStart(2, "0")}`,
            display: `Model ${String(i + 1).padStart(2, "0")}`,
            context: i % 3 === 0 ? 0 : 128000,
            vision: i % 5 === 0 ? false : i % 7 === 0 ? null : true,
            isDefault: i === 0,
            provider,
          };
        });
        return {
          models,
          defaultModel: models[0].model,
          empty: false,
          unavailableReason: null,
          cachedAt: Math.floor(Date.now() / 1000) - 60,
          stale: false,
        };
      }

      // ⭐ `?models=stale` —— 模拟「缓存超过 TTL」：数据可用，但界面该提示可能过时
      //
      // ⚠️ 用户点过「刷新」之后就该变新鲜 —— 否则快通道里那个按钮点了没反应。
      if (mode === "stale" && !forcedRefresh) {
        return {
          ...READY_CHOICES,
          models: READY_CHOICES.models.map((m) => ({ ...m })),
          cachedAt: Math.floor(Date.now() / 1000) - 3 * 24 * 60 * 60,
          stale: true,
        };
      }
      // ⭐ `?models=cached` —— 模拟「命中缓存」：数据可用且新鲜
      return {
        ...READY_CHOICES,
        models: READY_CHOICES.models.map((m) => ({ ...m })),
        cachedAt: Math.floor(Date.now() / 1000) - 90,
        stale: false,
      };
  }
}

/**
 * 假后端的**进程内状态**：每个 agent 的偏好。
 *
 * ⚠️ 为什么可变：`set_agent_model` 改完之后，界面必须能读到「改成功了」——
 *    写死的话「改完刷新又变回去」这种 bug 在快通道里永远复现不出来
 *    （同 `authLogin` 之后 `authState` 必须能读到「已登录」的判据）。
 */
let prefs: Record<string, MockPrefs> = initialPrefs();

/**
 * 用户点过「刷新清单」没（`?models=stale` 场景用）。
 *
 * ⚠️ 不模拟这件事的话，快通道里点「刷新」**什么都不会变** ——
 * 那就验不出「刷新之后提示消失了」这条。
 */
let forcedRefresh = false;

/**
 * 初始状态 —— 刻意为让**两种态都在屏幕上出现一次**：
 *
 * · `er` 配了 `qwen3.8-flash`（显式态 + 一个「不能看图」的模型）
 * · `adai` 什么都没配（默认态 —— 界面上该显示「默认」而不是假装选了第一个）
 *
 * `?models=offcatalog` 时把 `adai` 改成清单里没有的模型 —— 验「不纠正用户配置」。
 */
function initialPrefs(): Record<string, MockPrefs> {
  const mode =
    typeof globalThis.location !== "undefined"
      ? new URLSearchParams(globalThis.location.search).get("models")
      : null;
  if (mode === "offcatalog") {
    return { adai: { model: "byok/my-own-model", provider: null, effort: null } };
  }
  return {
    er: { model: "qwen3.8-flash", provider: null, effort: "high" },
  };
}

/** 重置（单测 / 换场景时用） */
export function resetModelsMock(): void {
  prefs = initialPrefs();
  forcedRefresh = false;
}

/**
 * 读清单。
 *
 * @param force `true` = 用户点了「刷新清单」—— 快通道里把「过期」变成「新鲜」，
 *              让「刷新之后提示消失」这条能被验到。
 *
 * ⚠️ 真实现里 `force` 是**真的重打网络**；mock 里没有网络，只能模拟结果。
 */
export function listModels(force = false, signedIn = true): ModelChoices {
  if (force) forcedRefresh = true;
  return fixture(signedIn);
}

/**
 * 改某个 agent 的偏好 —— 行为**对齐 Rust 侧 `set_agent_model`**。
 *
 * ⚠️ 三个字段**一起写**：传 `null` 就是抹掉（不是「这次不改」）。
 *    这正是前端必须在每次保存时把三个都传过来的原因（见 `withModel` / `withEffort`）。
 *
 * ⚠️ 不认识的强度 ⇒ `ok: false` + 明确报错（**不静默忽略**）。
 */
export function setAgentModel(args: {
  agentId: string;
  model: string | null;
  provider: string | null;
  effort: ModelEffortValue | null;
}): {
  ok: boolean;
  applied: MockPrefs | null;
  error: string | null;
} {
  // ⭐ `?models=fail` —— 模拟 Rust 侧那个**半成功**分支：
  //    「盘写成功了，但路由表重载失败 ⇒ 这一轮不会生效」。
  //    它不是编的，`model_cmds.rs` 里真有这条返回（`reload_routes` 失败那条）。
  //    ⚠️ 必须能验：这句话被吞掉的话，用户会以为改好了，实际下一轮还是旧模型。
  if (
    typeof globalThis.location !== "undefined" &&
    new URLSearchParams(globalThis.location.search).get("models") === "fail"
  ) {
    return {
      ok: false,
      applied: null,
      // i18n-exempt: 模拟 Rust 侧 `set_agent_model` 的报错原文（真实现由 Rust 生成）
      error: "已经写进配置了，但路由表重载失败 ⇒ 这一轮不会生效（重启后才行）",
    };
  }

  const EFFORTS: readonly ModelEffortValue[] = [
    "minimal",
    "low",
    "medium",
    "high",
    "xhigh",
  ];
  const raw = args.effort as string | null;
  if (raw !== null && raw !== "" && !EFFORTS.includes(raw as ModelEffortValue)) {
    return {
      ok: false,
      applied: null,
      // i18n-exempt: 同上 —— 这是**模拟 Rust 侧** `set_agent_model` 的报错原文，
      //   真实现里那句话由 Rust 生成（`model_cmds.rs`），前端只负责显示。
      error: `不认识的思考强度 ${JSON.stringify(raw)} —— 只能是 minimal / low / medium / high / xhigh 之一（或留空用平台默认）`,
    };
  }

  // ⚠️ 空串一律当「没给」（跟 Rust 的 `norm` 一致）—— 真存 `""` 会变成拿空模型名发请求
  const norm = (s: string | null) => {
    const v = (s ?? "").trim();
    return v.length > 0 ? v : null;
  };

  const next: MockPrefs = {
    model: norm(args.model),
    provider: norm(args.provider),
    effort: raw === null || raw === "" ? null : (raw as ModelEffortValue),
  };
  prefs = { ...prefs, [args.agentId]: next };
  // ⚠️ 返回 `applied`（磁盘真相），不是回显入参
  return { ok: true, applied: { ...next }, error: null };
}

/** 某个 agent 现在的偏好（快通道里 `listAgents` 读它，保证「改完还在」） */
export function prefsOfAgent(agentId: string): MockPrefs | null {
  return prefs[agentId] ?? null;
}
