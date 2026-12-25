/**
 * 模型选择（#619）—— **纯逻辑**，一个 DOM 都不碰。
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么这一层存在
 * ══════════════════════════════════════════════════════════════
 *
 * issue #619 列了四条「会做错的地方」，每一条都是**判断**而不是渲染：
 *
 * | # | 陷阱 | 这条命中的函数 |
 * |---|---|---|
 * | ① | `vision: null`（不知道）≠ `vision: false`（不能） | [`visionBlocked`] |
 * | ② | `defaultModel: null` 时**别**拿 `models[0]` 兜底 | [`currentPick`] |
 * | ③ | `empty: true` 是「还没配货」，**不是**故障 | [`catalogState`] |
 * | ④ | `context: 0` = 未知，别写成「0 tokens」 | [`contextLabel`] |
 *
 * 把它们抠成纯函数，测试才能**真的测到**（组件里写 `{#if}` 的话，
 * 只能靠人肉点，而人肉点不到「`null` 和 `false` 混了」这种）。
 *
 * ⚠️ 这一层**不认识 i18n**：返回的是「事实」（`null` / 枚举），
 *    文案由组件翻译。反过来的话，纯函数就得依赖 `t()` 的当前语言，
 *    同一条判据在不同语言下会测出不同结果。
 */

import type {
  ModelChoices,
  ModelEffortValue,
  ModelOption,
} from "$lib/ipc/contract";

/**
 * 思考强度的档位顺序 —— **从轻到重**。
 *
 * ⚠️ 顺序是**产品语义**（用户扫一眼就知道哪头更重），不是字母序。
 *    跟 Rust 的 `ModelEffort` 枚举顺序一致（那边也是从 Minimal 到 Xhigh）。
 */
export const EFFORT_VALUES: readonly ModelEffortValue[] = [
  "minimal",
  "low",
  "medium",
  "high",
  "xhigh",
];

/**
 * 清单现在是什么状态。
 *
 * ## ⚠️ 三态而不是「有没有 models」
 *
 * | 返回 | 含义 | 界面该显示 |
 * |---|---|---|
 * | `ready` | 有可选模型 | 清单 |
 * | `empty` | 一个在售的都没有（`empty: true`）—— **正常状态** | 「暂无可选模型」，**不是错误** |
 * | `unavailable` | 拉不到（`unavailableReason` 有值） | 把那句原因**原样显示** |
 *
 * 判据：**「还没配货」和「我们坏了」是两件事**，混成一个空下拉框，
 * 用户只能去查网络（而他什么都没做错）。
 *
 * ⚠️ `choices === null`（还没拉过）也算 `unavailable` —— 但我们**不编原因**，
 *    文案由调用方给「还没加载」。
 */
export type CatalogState = "ready" | "empty" | "unavailable";

export function catalogState(choices: ModelChoices | null): CatalogState {
  if (!choices) return "unavailable";
  // ⚠️ 顺序有讲究：`unavailableReason` 优先于 `empty`。
  //    两个都真的时候（拉失败了）—— 用户要看到的是**为什么拉不到**，
  //    而不是「暂无可选模型」（那听着像我们自己没进货）。
  if (choices.unavailableReason !== null) return "unavailable";
  if (choices.empty) return "empty";
  if (choices.models.length === 0) return "empty";
  return "ready";
}

/**
 * 展示名 —— 服务端保证非空，但**空串也不能给出空气泡**。
 *
 * 兜底成 `model`（id），**不编名字**：拿 id 当名字至少是事实。
 */
export function modelLabel(m: ModelOption): string {
  const d = (m.display ?? "").trim();
  return d.length > 0 ? d : m.model;
}

/** 清单内外的模型共用搜索规则；显示名不一定包含原始 ID。 */
export function matchesModel(
  m: { display?: string | null; model: string; provider: string | null },
  query: string,
): boolean {
  const term = query.trim().toLowerCase();
  return !term || [m.display, m.model, m.provider].some((s) => s?.toLowerCase().includes(term));
}

/**
 * 这个模型**确定**不能看图吗？
 *
 * ⚠️⚠️ `null` = **不知道** ⇒ 返回 `false`（**不置灰**）。
 *
 * | `vision` | 返回 | 为什么 |
 * |---|---|---|
 * | `true` | `false` | 能看 |
 * | `false` | `true` | **确定**不能（置灰有依据） |
 * | `null` | `false` | **不知道** —— 置灰等于说「它不能」，那是编的 |
 *
 * 两个方向的代价都是实测过的（#612）：
 * 把 `null` 当 `false` ⇒ 能看图的模型被置灰，用户用不了；
 * 把 `null` 当 `true` ⇒ 用户传图撞 `[Unsupported Image]`。
 *
 * ⇒ 判据：**只有拿到明确的 `false` 才敢拦**，不知道就放行（放行的代价
 *   由上游那句 `[Unsupported Image]` 说出来，比我们自己编判断强）。
 */
export function visionBlocked(vision: boolean | null): boolean {
  return vision === false;
}

/**
 * 上下文窗口的显示文案；`null` = **别显示**。
 *
 * ⚠️ `0` = 未知（不是「零上下文」）—— 写成「0 tokens」会让用户以为
 * 这个模型一次只能说 0 个字。
 */
export function contextLabel(context: number): string | null {
  if (!Number.isFinite(context) || context <= 0) return null;
  // 1M / 128K / 8K —— 这一列是「扫一眼量级」，不是精确值
  if (context >= 1_000_000) {
    // ⚠️ `1048576`（= 1 MiB）除下来是 `1.048576` —— 直接 `toFixed(1)` 会给出
    //    「1.0M」，用户以为这是另一个数。先四舍五入到一位，再去掉末尾的 `.0`。
    const m = Math.round((context / 1_000_000) * 10) / 10;
    return `${m}M`;
  }
  if (context >= 1000) return `${Math.round(context / 1000)}K`;
  return `${context}`;
}

/**
 * 「这个 agent 现在到底用什么」—— 两态。
 *
 * ## ⚠️ 为什么 `null` 的默认模型**不能**拿 `models[0]` 兜底
 *
 * `defaultModel === null` 的含义是「**服务端没说**」（没登录 / 拉不到）。
 * 拿第一个顶上 = 「我们替它选」，而用户以为自己选的就是那个 ——
 * 这个谎**没有任何界面能纠正**（他看到的和实际用的是两回事）。
 *
 * ⇒ 那种情况返回 `kind: "default"` 但 `display: null`，界面显示「默认」
 *   而**不显示具体名字**。
 */
export type CurrentPick =
  | {
      kind: "default";
      /** 平台默认模型的名字；`null` = **不知道**（服务端没说） */
      display: string | null;
      /**
       * 菜单里该打勾的那一项的 key（[`pickKey`]）；`null` = **不知道是哪条**。
       *
       * ⚠️ 用 `defaultModel` + `isDefault` 一起定位（见 [`defaultPickKey`]）——
       *    同名模型可能有多条，光靠 `model` 会同时勾中好几条。
       */
      key: string | null;
    }
  | {
      kind: "explicit";
      /** 真模型 id（传回去用这个） */
      model: string;
      /**
       * 这个模型属于哪个 provider（**`set_agent_model` 必须一起传**）。
       *
       * `null` = profile 里没写 ⇒ 当时走的是平台默认 provider。
       * （清单里查不到时也 `null` —— 我们不知道，不编。）
       */
      provider: string | null;
      /** 显示名：清单里查得到就用 `display`，查不到就用 id 本身 */
      display: string;
      /**
       * 菜单里该打勾的那一项的 key；`null` = 清单里没有它（见 `offCatalog`）。
       */
      key: string | null;
      /**
       * 这个 id **不在**当前清单里。
       *
       * 两种情况都会这样，而且都合法：
       * · 用户配了自定义 provider 的模型（`providers.toml`，本来就不在 dgc 清单里）
       * · 清单没拉到（没登录）
       *
       * ⚠️ **不能因此在界面上「纠正」它** —— 那就是把用户的配置改掉。
       */
      offCatalog: boolean;
    };

/**
 * 默认态该打勾的那一项 —— `(provider, model)` 的 key；`null` = 不知道。
 *
 * ## ⚠️ 为什么要 `defaultModel` + `isDefault` **两个一起**用
 *
 * | 只用 `defaultModel` | 只用 `isDefault` |
 * |---|---|
 * | 同名模型有多条时（`deepseek-flash` 在 dgc 和 byok 都有）**分不清是哪条** | 契约说它「可能多条，也可能一条都没有」 |
 *
 * ⇒ 先用 `defaultModel`（**权威**，契约明写「判断当前是哪个默认用它」），
 *    再用 `isDefault` 消歧。两个都命中才是那一条。
 *
 * - BYOK 的模型 `isDefault` **恒为 false**（它们没有「平台默认」这个概念），
 *   所以这个组合不会把 byok 的同名模型误标成默认。
 * - 都找不到 ⇒ `null`（**不猜**、不拿 `models[0]` 兜底）。
 */
export function defaultPickKey(choices: ModelChoices | null): string | null {
  const d = choices?.defaultModel?.trim() ?? "";
  if (!choices || d.length === 0) return null;
  // ① 先找「model 对得上 **且** 服务端标了默认」的那条（消歧）
  const byBoth = choices.models.find((m) => m.model === d && m.isDefault);
  if (byBoth) return pickKey(byBoth.provider, byBoth.model);
  // ② 退一步：只按 model 找（`isDefault` 没标 —— 服务端可能只给了 `defaultModel`）
  const byModel = choices.models.find((m) => m.model === d);
  if (byModel) return pickKey(byModel.provider, byModel.model);
  // ③ 清单里没这条 ⇒ 不知道它在哪个 provider ⇒ 不打勾（**不编**）
  return null;
}

/**
 * 算出「现在选中的是哪个」。
 *
 * @param agentModel    profile 里的 `model`（`undefined` / `null` = 没单独配 ⇒ 用平台默认）
 * @param choices       `list_models` 的返回（`null` = 还没拉）
 * @param agentProvider profile 里的 `provider`（`null` = 没写 ⇒ 走平台默认 provider）
 */
export function currentPick(
  agentModel: string | null | undefined,
  choices: ModelChoices | null,
  agentProvider?: string | null,
): CurrentPick {
  const id = (agentModel ?? "").trim();

  // ── 没单独配 ⇒ 平台默认 ──
  if (id.length === 0) {
    const key = defaultPickKey(choices);
    const d = choices?.defaultModel?.trim() ?? "";
    // ⚠️ 空串 = 「服务端没说」，跟 `null` 同义 —— 别当成一个叫 "" 的模型
    if (d.length === 0) return { kind: "default", display: null, key };

    // ## ⚠️ `display` 和 `key` 是**两件事**，别混
    //
    // | 字段 | 回答什么 | 拿不到时 |
    // |---|---|---|
    // | `display` | 「你现在用的是**哪个模型**」→ 触发按钮上写它 | 服务端没说 ⇒ `null` |
    // | `key` | 「菜单里**勾哪一条**」→ RadioGroup 的 value | 定位不到那一条 ⇒ `null` |
    //
    // 所以「`defaultModel` 有值、但清单里没这条」的时候：
    // **display 照旧显示它**（那是服务端给的事实），只是**没法打勾**（不知道在哪个 provider）。
    //
    // ⚠️ 第一版我在这里直接 `return { display: null }` —— 那是**回退**：
    //    用户会看到「默认」两个字，而服务端明明告诉了 defaultModel 是啥。
    const hit = choices?.models.find((m) => m.model === d) ?? null;
    return {
      kind: "default",
      // 清单里查得到 ⇒ 展示名（用户在清单里看到的是它）；查不到 ⇒ id 本身
      display: hit ? modelLabel(hit) : d,
      key,
    };
  }

  // ── 显式配了 ──
  //
  // ⚠️ 写了 provider 就必须**精确命中** `(provider, model)` —— 不许按 model 名去借别的 provider。
  //
  //    2026-12-25 真机：profile 存的是 `deepseek:deepseek-flash`（这个 BYOK provider
  //    迁移时没带过来），清单里只剩 `dgc:deepseek-flash`（外加别的 provider 的同名条目）。
  //    以前 `loose` 只按 model 找 ⇒ 命中别人的同名那条 ⇒ `key` 拼成**那条的** key ⇒
  //    界面在别人的「DeepSeek V4.1 Flash」上打勾；用户点 dgc 那条，值跟它一样，
  //    RadioGroup **不触发 onValueChange** ⇒ 不写盘 ⇒ 永远切不过来。
  if (agentProvider) {
    const exact =
      choices?.models.find(
        (m) => m.model === id && m.provider === agentProvider,
      ) ?? null;
    if (exact) {
      return {
        kind: "explicit",
        model: id,
        provider: agentProvider,
        display: modelLabel(exact),
        key: pickKey(exact.provider, exact.model),
        offCatalog: false,
      };
    }
    // provider 对不上任何一条（provider 被删 / 没迁过来）⇒ 就是「清单外」，不纠正。
    // `key` 用**存着的**那个 `(provider, model)`：清单外那条自己打勾，用户看得见自己
    // 配的到底是谁；点清单里任一真条目 ⇒ 值变了 ⇒ 会写盘。
    return {
      kind: "explicit",
      model: id,
      provider: agentProvider,
      display: id,
      key: pickKey(agentProvider, id),
      offCatalog: true,
    };
  }

  // ── 老 profile 没写 provider（`null`）⇒ 退化成只按 model 找（那时它确实走的是平台默认 provider）──
  const loose = choices?.models.find((m) => m.model === id) ?? null;

  if (loose) {
    return {
      kind: "explicit",
      model: id,
      provider: loose.provider,
      display: modelLabel(loose),
      key: pickKey(loose.provider, loose.model),
      offCatalog: false,
    };
  }
  return {
    kind: "explicit",
    model: id,
    provider: null,
    display: id,
    key: null,
    offCatalog: true,
  };
}

/**
 * 「哪个是平台默认」—— **用 `defaultModel` 判，不要遍历 `isDefault`**。
 *
 * 契约里写得很清楚：`isDefault` 是服务端打的标（可能多条，也可能一条都没有），
 * 而 `defaultModel` 是**唯一的答案**。两处都读 ⇒ 两处会漂。
 */
export function isPlatformDefault(
  m: ModelOption,
  choices: ModelChoices | null,
): boolean {
  const d = choices?.defaultModel;
  return d !== null && d !== undefined && d === m.model;
}

/**
 * 思考强度的值规范化：`undefined` / 空串 / 不认识的词 ⇒ `null`（= 用平台默认）。
 *
 * ⚠️ 三条边界的判据在 Rust 侧（`set_agent_model`）已经钉死了，这里只是
 *    **别在前端提前把 `null` 变成某个具体档**——那等于替用户选。
 */
export function effortFromProfile(
  effort: ModelEffortValue | null | undefined,
): ModelEffortValue | null {
  if (!effort) return null;
  return EFFORT_VALUES.includes(effort) ? effort : null;
}

/**
 * 清单是不是真的拉到了（用来区分「loading」和「拉完了是空的」）。
 *
 * 判据：`choices === null` ⇒ 没拉过。**别用 `models.length === 0` 判断** ——
 * 那会把「还没拉」和「拉到了没有在售的」混成一件事。
 */
export function hasLoaded(choices: ModelChoices | null): boolean {
  return choices !== null;
}

/**
 * 服务端给的顺序就是**商品排序**（我们先给用户看什么）。
 *
 * ⚠️ 这个函数只是把「不许重排」这条写成一个可断言的东西 —— 它原样返回。
 *    存在的理由：review 时看到 `buildModelList(...).sort()` 会立刻扎眼。
 */
export function buildModelList(choices: ModelChoices | null): ModelOption[] {
  return choices ? [...choices.models] : [];
}

/**
 * 菜单要用的**分组**形状 —— 照 shadcn 官方 prompt-input 示例那个 `providers`。
 *
 * ## ⚠️ 为什么菜单要"分组"而不是一长条
 *
 * 服务端清单可能很多（本机 magpie 一家就 93 条）。一长条:
 *
 * | 问题 | 后果 |
 * |---|---|
 * | 没有分组标题 | 用户看不出「这 93 条是谁家的」 |
 * | 没有上限 | 菜单一路长到窗口顶（真的"突破天际"，2026-11-17 煊的截图）|
 * | 不能折叠 | 找一条要滚很久 |
 *
 * ⇒ 有 provider 就按 provider 分组；**没有就一个无名组**（不编一个假的分组名）。
 *
 * ⚠️ 顺序仍是**服务端给的顺序**（商品排序）—— 分组只做"归类"，
 *    组内顺序一律不动（`buildModelList` 那条判据）。
 */
export type ModelGroup = {
  /**
   * 分组标题。`null` = **没有分组**（清单里没有 provider 信息）——
   * 界面就画一条不带你标题的列表，**不要编一个「其他」/「默认」出来**。
   */
  title: string | null;
  models: ModelOption[];
};

/**
 * 端上来的清单 → 分组（保持服务端顺序）。
 *
 * ## ⭐ `provider` 从哪来（#625 P1，2026-11-17）
 *
 * `ModelOption.provider` 是**必填**字段 —— Rust 侧把 dgc 的在售商品和
 * byok 的 `/v1/models` 合并进一份清单，每条都带着它是谁家的。
 *
 * ⚠️ 这个函数**不猜** provider：清单里给什么就用什么。
 *    空串（理论上不该有）当成「没有分组」，不编一个名字出来。
 */
export function groupByProvider(
  models: readonly ModelOption[],
  providerOf: (m: ModelOption) => string | null = (m) =>
    m.provider.trim() === "" ? null : m.provider,
): ModelGroup[] {
  if (models.length === 0) return [];

  // 用 Map 而不是 groupBy：**保留首次出现顺序**（= 服务端顺序）。
  // ⚠️ 排序会打乱商品排序 —— 那正是 issue #619 明确禁止的事。
  const order: (string | null)[] = [];
  const buckets = new Map<string | null, ModelOption[]>();

  for (const m of models) {
    const key = providerOf(m);
    let bucket = buckets.get(key);
    if (!bucket) {
      bucket = [];
      buckets.set(key, bucket);
      order.push(key);
    }
    bucket.push(m);
  }

  return order.map((key) => ({ title: key, models: buckets.get(key) ?? [] }));
}

/**
 * 菜单项的**稳定 key** —— `(provider, model)` 的组合（#625 P1）。
 *
 * ## ⚠️ 为什么不能只用 `model` 当 key
 *
 * 不同 provider **必然重名**（`deepseek-flash` 在 dgc 和 byok 网关都有）。
 * 只用 `model` 的话：
 *
 * - 两条菜单项会**同时打勾**（RadioGroup 按 value 匹配）
 * - 选中哪条传回去都一样 ⇒ **走错上游、换错账单账户，界面上看不出来**
 *
 * ## ⚠️ 为什么用 `:` 分隔是**安全的**（不是「概率低」）
 *
 * `providers::validate` 把 provider id 的字符集限制在**字母 / 数字 / `-` / `_`**
 * （注释里写明「拼不出别的东西」）—— **不含 `:`**。
 * ⇒ `key` 里**第一个** `:` 一定是分隔符，右边整段是 model（model 名里可以有 `:`）。
 *
 * 判据：靠**结构约束**，不靠「名字里大概不会有」。后者总有一天会破。
 */
export function pickKey(provider: string, model: string): string {
  return `${provider}:${model}`;
}

/** [`pickKey`] 的反解。第一个 `:` 就是分隔符（见那个函数的注释）。 */
export function parsePickKey(key: string): { provider: string; model: string } {
  const i = key.indexOf(":");
  // ⚠️ 没有 `:` ⇒ 不是 pickKey 造出来的（`""` / 脏值）⇒ provider 空、整段当 model
  if (i < 0) return { provider: "", model: key };
  return { provider: key.slice(0, i), model: key.slice(i + 1) };
}

/**
 * 一个 agent 的模型偏好**三元组** —— 就是 `set_agent_model` 的三个入参。
 *
 * ⚠️ 三个一起存在是有原因的：Rust 侧 `update_model(agent_id, model, provider, effort)`
 *    是「**三个字段一起写**」—— 传 `None` 就是**抹掉**，不是「这次不改」。
 */
export type ModelPrefs = {
  model: string | null;
  provider: string | null;
  effort: ModelEffortValue | null;
};

/** 从 profile（`Agent`）里取出三元组 */
export function prefsOf(
  agent:
    | {
        model?: string;
        provider?: string;
        /** ⚠️ 允许 `null`：`Agent` 那边的字段是可选的，调用方可能已经规整成 `null` 了 */
        effort?: ModelEffortValue | null;
      }
    | null
    | undefined,
): ModelPrefs {
  return {
    model: agent?.model ?? null,
    provider: agent?.provider ?? null,
    effort: effortFromProfile(agent?.effort),
  };
}

/**
 * 换模型 —— **`effort` 原样带过去**，**`provider` 一起写**。
 *
 * ## ⚠️⚠️ 两个都会静默咬人
 *
 * ### ① 少传 `effort` ⇒ 把用户的思考强度抹回默认档
 *
 * `set_agent_model` 是「三个字段一起写」：只传 `model`、`effort` 留空，
 * 效果是**把用户设的强度清掉** —— 而界面上什么都没变，用户只以为换了个模型。
 *
 * ### ② 少传 `provider` ⇒ 走错上游（#625 P1，2026-11-17）
 *
 * **唯一标识是 `(provider, model)`**。`deepseek-flash` 在 dgc 和 byok 网关都有；
 * 只传 model 的话请求会落到**平台默认 provider**的同名模型上 ——
 * **花的钱换了账户、能力可能完全不同，而界面上看不出来**。
 *
 * ⚠️ 这条极其重要且容易漏：`set_agent_model` 的 `provider` 参数接 `null`
 *    **不代表「保持不变」**，而是「用平台默认 provider」。
 *
 * @param model    真模型 id；`null` = 不单独指定（回平台默认）
 * @param provider 那个模型属于哪个 provider（[`ModelOption.provider`]）；
 *                 `null` 只在「回平台默认」时有意义
 */
export function withModel(
  cur: ModelPrefs,
  model: string | null,
  provider: string | null,
): ModelPrefs {
  return { model, provider, effort: cur.effort };
}

/**
 * 换思考强度 —— **`model` / `provider` 原样带过去**。
 *
 * ⚠️ 同一个陷阱的镜面：只传 `effort` 会把用户选的模型**清回平台默认**，
 *    而界面上的模型名看起来没变（那更坑 —— 用户下次发消息才发错模型）。
 */
export function withEffort(
  cur: ModelPrefs,
  effort: ModelEffortValue | null,
): ModelPrefs {
  return { model: cur.model, provider: cur.provider, effort };
}
