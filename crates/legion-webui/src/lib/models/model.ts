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
    }
  | {
      kind: "explicit";
      /** 真模型 id（传回去用这个） */
      model: string;
      /** 显示名：清单里查得到就用 `display`，查不到就用 id 本身 */
      display: string;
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
 * 算出「现在选中的是哪个」。
 *
 * @param agentModel profile 里的 `model`（`undefined` / `null` = 没单独配 ⇒ 用平台默认）
 * @param choices    `list_models` 的返回（`null` = 还没拉）
 */
export function currentPick(
  agentModel: string | null | undefined,
  choices: ModelChoices | null,
): CurrentPick {
  const id = (agentModel ?? "").trim();
  if (id.length === 0) {
    const d = choices?.defaultModel?.trim() ?? "";
    // ⚠️ 空串 = 「服务端没说」，跟 `null` 同义 —— 别当成一个叫 "" 的模型
    if (d.length === 0) return { kind: "default", display: null };
    // ⭐ 默认值是**模型 id**（`deepseek-flash`），但界面上该显示**展示名**
    //    （`DeepSeek V4.1 Flash`）—— 同一件东西的两种写法，用户在清单里看到的是后者。
    //    查不到（清单还没拉 / 不在售）就老老实实显示 id —— 那也是事实。
    const hit = choices?.models.find((m) => m.model === d) ?? null;
    return { kind: "default", display: hit ? modelLabel(hit) : d };
  }
  const hit = choices?.models.find((m) => m.model === id) ?? null;
  if (hit) {
    return {
      kind: "explicit",
      model: id,
      display: modelLabel(hit),
      offCatalog: false,
    };
  }
  return { kind: "explicit", model: id, display: id, offCatalog: true };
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
 * 换模型 —— **`effort` 原样带过去**。
 *
 * ## ⚠️⚠️ 这条是 issue 没写但会咬人的坑
 *
 * `set_agent_model` 是「三个字段一起写」：只传 `model`、把 `effort` 留空，
 * 效果是**把用户的思考强度抹掉**（回到平台默认档）—— 而界面上什么都没变，
 * 用户只以为自己换了个模型。
 *
 * ⇒ 判据：**每次都要把「没变的那两个」也一并传**。
 *
 * @param provider 选清单里的模型 ⇒ `null`（清单就是平台在售的，provider = 平台默认）。
 *                 用户自定义 provider 的模型**不在清单里**，所以这里走不到那分支。
 */
export function withModel(cur: ModelPrefs, model: string | null): ModelPrefs {
  return { model, provider: null, effort: cur.effort };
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
