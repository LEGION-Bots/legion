/**
 * 模型供应商的 mock 后端 —— **快通道的假实现**（#614）。
 *
 * ## 为什么不只是静态夹具
 *
 * 静态夹具验不了「保存后列表多一条」「删掉后少一条」。所以这里是**有内存状态的假实现**。
 *
 * ⚠️ 但它**不是模拟器**（AGENTS.md §2.1 明令禁止的那种）：
 *
 * | 模拟器（禁止） | 这个（允许） |
 * |---|---|
 * | 靠 timer / 随机自己长 | **只在你操作时变** |
 * | 同样的输入，结果看运气 | **确定性**：同样的操作序列 ⇒ 同样结果 |
 * | 想看某个状态得碰运气 | 直接 `?providers=empty\|filled\|error` 切场景 |
 *
 * ## ⚠️ 跟 Rust 的一致性（`src-tauri/src/providers_cmds.rs`）
 *
 * 这里必须**跟着 Rust 的判据走**，不是反过来：
 *
 * - `apiKey === undefined / null` ⇒ **不改**（保留原来的 key 状态）
 * - `apiKey === ""`（或全空白）⇒ **清空**（`keyState: "none"`）
 * - 清空之后 custom 过不了校验 ⇒ **报错且什么都不改**（Rust 是「validate 在前、落盘在后」）
 * - `apiKey` 有值 ⇒ 写成 `keyState: "plain"`，并把 `secretName` 清掉
 * - 平台那条（`dgc`）**永远不出现在列表里**，也不许通过 save / delete 碰它
 * - 删除**不删** `secrets/` 里的文件 ⇒ 这里也没有任何对应动作
 * - 测试连接的结果**不存**，返回给调用方就完事
 *
 * ⚠️ 跨语言没法共享字面量，只能靠注释纪律 + review。**这条链上最危险的是
 *    「留空 = 不改」被写成「留空 = 清空」** —— 那会让用户以为自己删了 key 而实际没删，
 *    或者反过来（更糟：把 `api_key_secret` 引用偷偷抹了）。
 *    Rust 侧有 `草稿留空_不动已存的_*` 两条盯这个，这边有 `providers-mock.test.ts`。
 *
 * ⚠️ 本文件已登记在 `crates/legion-webui/scripts/check-i18n.mjs` 的 `EXEMPT_FILES` 里 ——
 * 里面是**夹具数据**（假网关名、假地址），跟 `fixtures.ts` / `lib/todo/mock.ts` 同性质。
 */

import type {
  ProviderDraft,
  ProviderRow,
  ProviderSaveOutcome,
  ProviderTestOutcome,
  ProvidersView,
} from "../ipc/contract";

/** 场景：空 / 有内容 / 读不到。`?providers=empty` 等。 */
export type ProvidersScenario = "filled" | "empty" | "error";

/** 假的配置文件路径（给界面显示用，跟 `~/.legion` 对齐）。 */
const MOCK_PATH = "/Users/you/.legion/providers.toml";

/**
 * 初始夹具 —— ⚠️ **只有 `custom`**。
 *
 * 没有「Legion 云端」那条：平台的是内置的、隐藏的（煊 2026-11-20）。
 */
function fixtures(): ProviderRow[] {
  return [
    {
      id: "magpie",
      displayName: "本地网关",
      kind: "custom",
      baseUrl: "http://127.0.0.1:3425",
      // ⭐ 「引用 secrets/ 下那个文件」这种老写法 —— 设置页要能显示出来，
      //   而且**留空保存不能把它抹掉**（Rust 侧 `草稿留空_不动已存的_secret_引用` 测的就是它）。
      keyState: "secret",
      secretName: "magpie-key",
      // 自动拉 /models（默认）
      models: null,
    },
    {
      id: "corp",
      displayName: "公司网关",
      kind: "custom",
      baseUrl: "https://llm.corp.example.com",
      keyState: "plain",
      secretName: null,
      // ⭐ 手工清单（#902）—— 夹具里留一条，详情页 / 编辑态回填才有得看
      models: ["gpt-4o", "qwen-max"],
    },
  ];
}

let rows: ProviderRow[] = [];
/** 是否已经 seed 过 —— 避免每次读都把用户刚删的夹具又灌回来。 */
let seeded = false;

/** 从 URL 读场景。`?providers=empty` / `?providers=error`。 */
export function providersScenario(): ProvidersScenario {
  if (typeof location === "undefined") return "filled";
  const v = new URLSearchParams(location.search).get("providers");
  return v === "empty" || v === "error" ? v : "filled";
}

function ensureSeeded() {
  if (seeded) return;
  seeded = true;
  rows = providersScenario() === "empty" ? [] : fixtures();
}

/** 测试用：把内存态复位。 */
export function resetProvidersMock() {
  seeded = false;
  rows = [];
}

function view(): ProvidersView {
  // ⚠️ 返回**拷贝**：调用方改返回值的数组不该影响内部状态
  //   （Rust 侧返回的是序列化过的副本，行为一致）。
  return { providers: rows.map((r) => ({ ...r })), path: MOCK_PATH };
}

/**
 * 在一个已有行上套用草稿 —— **纯函数**。
 *
 * ⚠️ 纯函数是刻意的：它跟 Rust 的 `merge_draft` 一一对应，
 * 能单测、能撞红，不依赖模块级状态。
 *
 * 返回 `null` 表示「这一行不存在，要新增」。
 */
export function applyDraft(
  prev: ProviderRow | undefined,
  draft: ProviderDraft,
): ProviderRow {
  // ① 先用原状态打底 —— `apiKey` 缺席时**一点都不改**
  let keyState = prev?.keyState ?? "none";
  let secretName = prev?.secretName ?? null;

  const raw = draft.apiKey;
  if (typeof raw === "string") {
    if (raw.trim() === "") {
      // ② 清空 —— 两样都删
      keyState = "none";
      secretName = null;
    } else {
      // ③ 换新 key ⇒ 明文，并把 secret 引用一起清掉
      //   （两个都填 Rust 的 validate 会报错 —— #630 的「二选一」）
      keyState = "plain";
      secretName = null;
    }
  }

  // ③ 手工模型清单（#902）—— 跟 Rust 的 `merge_draft` 同一条判据：
  //     trim、丢空白项、空数组 ⇒ null（回到自动拉）
  const ids = (draft.models ?? [])
    .map((x) => x.trim())
    .filter((x) => x.length > 0);

  return {
    id: draft.id.trim(),
    displayName: draft.displayName?.trim() || null,
    kind: "custom",
    baseUrl: draft.baseUrl?.trim() || null,
    keyState,
    secretName,
    models: ids.length > 0 ? ids : null,
  };
}

/**
 * 把草稿合进一份列表 —— 纯函数，**不改入参**。
 *
 * 顺序（相对 Rust 的 `save_provider`）：
 * 1. 合并
 * 2. `validate` 该拦的拦住
 * 3. 通过才「落盘」
 *
 * 2 失败时**返回的列表不会被采用** —— 调用方保持原状。
 */
export function mergeInto(
  list: readonly ProviderRow[],
  draft: ProviderDraft,
): { next: ProviderRow[]; error?: string } {
  if (draft.id.trim() === "dgc") {
    return {
      next: [...list],
      error:
        'provider id "dgc" 是**平台保留**的名字（Legion 云端那条），设置页不能改它。换一个 id。',
    };
  }
  if (!draft.id.trim()) {
    return { next: [...list], error: "provider 的 id 不能为空" };
  }
  if (!draft.baseUrl?.trim()) {
    return { next: [...list], error: `provider "${draft.id.trim()}" 是 custom 类型，必须写 base_url` };
  }

  const i = list.findIndex((r) => r.id === draft.id.trim());
  const merged = applyDraft(i >= 0 ? list[i] : undefined, draft);

  if (merged.keyState === "none") {
    // 跟 `validate` 的文案对齐：空 key 是**错误**，不是「用默认」
    return {
      next: [...list],
      error: `provider "${merged.id}" 还没配 key —— custom 类型必须有一个（明文 api_key 或 secrets/ 下的引用）。`,
    };
  }

  const next = list.map((r) => ({ ...r }));
  if (i >= 0) next[i] = merged;
  else next.push(merged);
  return { next };
}

export const providersMockHandlers = {
  listProviders: async (): Promise<ProvidersView> => {
    if (providersScenario() === "error") {
      // ⚠️ 读不出来**要 reject**，不要吞成空列表 —— 那会让人以为配置丢了
      throw new Error("读 /Users/you/.legion/providers.toml 失败：Permission denied");
    }
    ensureSeeded();
    return view();
  },

  saveProvider: async ({ draft }: { draft: ProviderDraft }): Promise<ProviderSaveOutcome> => {
    ensureSeeded();
    const { next, error } = mergeInto(rows, draft);
    // ⚠️ 校验不过 ⇒ **什么都不改**（Rust 的 validate 在落盘之前）
    if (error) throw new Error(error);
    rows = next;
    return { view: view(), notice: null };
  },

  deleteProvider: async ({ id }: { id: string }): Promise<ProviderSaveOutcome> => {
    ensureSeeded();
    if (id === "dgc") {
      throw new Error('provider id "dgc" 是**平台保留**的名字，设置页不能删它。');
    }
    const before = rows.length;
    rows = rows.filter((r) => r.id !== id);
    if (rows.length === before) {
      // 没有这条 —— 不静默当成功（界面会显示「已删除」而其实什么都没发生）
      throw new Error(`没有 id 为 "${id}" 的 provider，可能已经被删掉了`);
    }
    // ⚠️ 这里**没有**任何删 secrets/ 文件的动作 —— 跟 Rust 一致（煊 2026-11-20 拍）
    return { view: view(), notice: null };
  },

  /**
   * 测试连接 —— **只反映当时**，不写任何状态。
   *
   * ⚠️ 结果**不存**（煊：「这个结果是以前的，不代表之后」）。
   * 关掉设置页、或者点别的行，这个结果就该丢。
   *
   * 失败用**确定性**的开关触发：地址里含 `fail` 就失败 —— 这样截图验收
   * 「失败态」不用碰运气，也不用再加一个场景参数。
   */
  testProvider: async ({ draft }: { draft: ProviderDraft }): Promise<ProviderTestOutcome> => {
    const url = draft.baseUrl?.trim() ?? "";
    if (!url) throw new Error("还没填地址 —— 测试连接需要知道打到哪");

    // ⭐ 手工清单**先判**（#902）：它连 URL 都不该碰。
    //
    // ⚠️ 顺序在这里是判据本身 —— 判在 `fail` 之后的话，
    //    一个地址里带 `fail` 的手工清单 provider 会被误报成「连不上」，
    //    而它根本没打算连。Rust 侧同理（那段在 `fetch_from` 之前）。
    const manual = (draft.models ?? []).map((x) => x.trim()).filter((x) => x.length > 0);
    if (manual.length > 0) {
      return {
        modelCount: manual.length,
        sample: manual.slice(0, 3),
        note: `模型清单是你手工指定的（${manual.length} 条）—— 这一项**没有探测** \`/models\` 端点，所以只能说明清单填好了，不能说明上游通了。`,
      };
    }

    if (url.includes("fail")) {
      throw new Error(
        "测试失败：连接返回 401 Unauthorized —— key 不对，或者这个网关不认这种 key。",
      );
    }
    // key 从哪来：草稿优先，留空则用已保存的 —— 跟 Rust 一致
    if (draft.apiKey !== undefined && draft.apiKey !== null) {
      if (!draft.apiKey.trim()) throw new Error("还没填 key —— 测试连接要带凭据");
    } else {
      ensureSeeded();
      const saved = rows.find((r) => r.id === draft.id);
      if (!saved || saved.keyState === "none") {
        throw new Error("这个 provider 还没配 key —— 填一个再试");
      }
    }
    return {
      modelCount: 12,
      sample: ["deepseek-flash", "deepseek-pro", "qwen-max"],
      note: null,
    };
  },
};
