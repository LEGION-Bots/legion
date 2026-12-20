/**
 * MCP 界面的**纯函数层** —— 分组 / 筛选 / 格式化 / 成本分档。
 *
 * ## 为什么单独放
 *
 * 判据（AGENTS.md §2.4）：**一段逻辑只能在浏览器里点着看、写不出单测 ⇒ 它该被挪出组件**。
 *
 * 这里全是可单测的推导，组件只管渲染。store 只管调 IPC + 接 `$state`。
 */

import type { HubEntry } from "./hub/types";
import { flattenArguments } from "./hub/normalize";
import type {
  McpAuthState,
  McpCapability,
  McpCost,
  McpRevocation,
  McpServerView,
} from "$lib/ipc/contract";

/* ══════════════════════════════════════════════════════════
   来源筛选
   ══════════════════════════════════════════════════════════ */

/** 所有出现过的来源 id（用于画筛选条） */
export function sourceIds(entries: HubEntry[]): string[] {
  const seen = new Set<string>();
  const out: string[] = [];
  for (const e of entries) {
    if (!seen.has(e.source)) {
      seen.add(e.source);
      out.push(e.source);
    }
  }
  return out;
}

/** 每个来源有多少条 */
export function countBySource(entries: HubEntry[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const e of entries) {
    out[e.source] = (out[e.source] ?? 0) + 1;
  }
  return out;
}

/**
 * 按来源筛选。
 *
 * ⚠️ `"all"` 是**特殊值**，不是某个来源的 id —— 所以不能写成
 * `entries.filter(e => e.source === filter)`，那样 `"all"` 会筛出空。
 */
export function filterBySource(entries: HubEntry[], filter: string): HubEntry[] {
  if (filter === ALL_SOURCES) return entries;
  return entries.filter((e) => e.source === filter);
}

export const ALL_SOURCES = "all";

/**
 * 内置源（dgc 自营 registry）的固定 id —— 发现页左侧「来源」的默认项。
 *
 * ⚠️ 它也是 Rust `Registry::builtin()` 的 id（`registries.toml` 里固定写 `builtin`）。
 * 界面上**不显示这个机器值**，显示的是 i18n 的 `sourceDefault`（「默认」）。
 * 不再有「全部」项 ⇒ 筛选永远落在一个具体源上，初始就是它。
 */
export const DEFAULT_SOURCE = "builtin";

/**
 * 新增自定义订阅源的 id —— `custom-1`、`custom-2`…（取最小没被占用的）。
 *
 * ⚠️ 它是**文件名**（`~/.legion/mcp/hub-cache/<id>.json` + Rust `validate_id`）：
 * 只用 ASCII 字母数字 + `-`。名字（可用中文）走 `name`，不是 id。
 */
export function nextRegistryId(existing: { id: string }[]): string {
  const taken = new Set(existing.map((r) => r.id));
  for (let n = 1; ; n++) {
    const id = `custom-${n}`;
    if (!taken.has(id)) return id;
  }
}

/** 按名字 / 描述模糊搜（大小写不敏感） */
export function searchEntries(entries: HubEntry[], query: string): HubEntry[] {
  const q = query.trim().toLowerCase();
  if (q === "") return entries;
  return entries.filter((e) => {
    const hay = (e.name + " " + (e.title ?? "") + " " + e.description).toLowerCase();
    return hay.includes(q);
  });
}

/**
 * ⭐ **「显示更多」该发什么请求** —— `null` = 不该翻页。
 *
 * ## 为什么单独抽出来
 *
 * 它有两道守卫，任何一道漏掉都是**静默错**，而且错得很像「正常」：
 *
 * | 漏掉的守卫 | 症状 | 界面看得出来吗 |
 * |---|---|---|
 * | 不带 `query` | 第 2 页起混进全量数据（cursor 不编码查询词）| **看不出来**，卡片照样渲染、照样能装 |
 * | 不比对输入框 | 新词的第 2 页被追加到旧词结果后面 | 看不出来，只会觉得「搜出些奇怪的东西」 |
 *
 * 放在组件里就测不到这两条，所以必须抽成纯函数。
 *
 * @param cursor      当前 `nextCursor`（`null` = 没有下一页）
 * @param loadedQuery **列表对应的**搜索词（不是输入框里正在打的）
 * @param inputQuery  输入框此刻的字
 */
export function nextPageQuery(
  cursor: string | null,
  loadedQuery: string,
  inputQuery: string,
): { cursor: string; query: string } | null {
  if (!cursor) return null;
  /*
   * ⚠️ 输入框已经改了词、但新请求还没落回来 ⇒ 这批数据马上要被换掉。
   * 这时候翻页 = 往一份即将消失的列表里追加数据，纯浪费且会串味。
   */
  if (inputQuery.trim() !== loadedQuery) return null;
  return { cursor, query: loadedQuery };
}

/* ══════════════════════════════════════════════════════════
   成本显示
   ══════════════════════════════════════════════════════════ */

/**
 * token 数量 → 人能一眼读的量级。
 *
 * | 输入 | 输出 |
 * |---|---|
 * | 0 | `0` |
 * | 154 | `154` |
 * | 1466 | `1.5k` |
 * | 88061 | `88.1k` |
 *
 * ⚠️ **别四舍五入到整数** —— `88k` 和 `88.1k` 对「要不要细看」这个判断没差别，
 * 但 `1.5k` 和 `2k` 有（后者看起来是前者的 1.3 倍，实际只差 0.5）。
 */
/* ══════════════════════════════════════════════════════════
   成本构成
   ══════════════════════════════════════════════════════════ */

/**
 * 成本的四个来源 —— 给界面画堆叠条。
 *
 * ⚠️ `jsonOverhead` 是**差额**，不是独立测量值：
 * `toolsTokensEst - (name + description + schema)`。实测差 12–17%（JSON 结构开销：
 * 引号、花括号、N 次重复的 `"name"`）。不单独显示，人会以为「三块加起来应该等于总数」。
 */
export interface CostBreakdown {
  name: number;
  description: number;
  schema: number;
  jsonOverhead: number;
}

/**
 * 从 `McpCost` 拆出四块。
 *
 * ⚠️ 字段名是 **camelCase** —— Rust 侧 `#[serde(rename_all = "camelCase")]`。
 * 之前那份 mock 用的是 `snake_case`（对齐更早的 Rust 形状），接真数据时整批改过来。
 * 这正是 mock 注释自己警告过的：「形状错了，接真数据那天整块 UI 要重写」。
 */
export function breakdown(cost: McpCost): CostBreakdown {
  const name = cost.perTool.reduce((a, t) => a + t.nameTokensEst, 0);
  const description = cost.perTool.reduce((a, t) => a + t.descriptionTokensEst, 0);
  const schema = cost.perTool.reduce((a, t) => a + t.schemaTokensEst, 0);
  return {
    name,
    description,
    schema,
    jsonOverhead: Math.max(0, cost.toolsTokensEst - (name + description + schema)),
  };
}

/* ══════════════════════════════════════════════════════════
   ⭐ owner 分组（#473 / S3）
   ══════════════════════════════════════════════════════════ */

/** 一组「同一个 owner 的 server」 */
export interface OwnerGroup {
  /** `null` = 公共（`~/.legion/mcp/`） */
  owner: string | null;
  servers: McpServerView[];
}

/**
 * ⭐⭐ **把已安装的按 owner 分组** —— 界面唯一的归属呈现方式。
 *
 * ## 判据（煊 2026-11-14）
 *
 * > hub 只显示「**这份配置在哪些目录里有**」。
 *
 * ⇒ `owner` 就是唯一的分组轴。**没有第二轴**（attach 不做：那是 agent 自己的事）。
 *
 * ## ⚠️ 这里过滤掉 `configPresent: false`
 *
 * 没有落盘 toml 的（`configPresent: false`）无法开关，
 * 「不需要被用户知道」。它们留在 store 的 `installed` 里（调试要看），
 * 但**不进这个函数的输出**。
 *
 * ## 排序
 *
 * **公共在最前**（那是所有人共享的、最常看的），然后按 owner 名字母序。
 * 组内保持后端给的顺序（它自己按 id 排好了）。
 *
 * ⚠️ 不按「工具多少」或「成本」排 —— 那会让列表在 server 起停之间跳来跳去，
 * 每次刷新都找不到上次看的那一行。
 */
export function groupByOwner(servers: McpServerView[]): OwnerGroup[] {
  const map = new Map<string | null, McpServerView[]>();
  for (const s of servers) {
    if (!s.configPresent) continue;
    const key = s.owner ?? null;
    const arr = map.get(key);
    if (arr) arr.push(s);
    else map.set(key, [s]);
  }

  const groups: OwnerGroup[] = [...map.entries()].map(([owner, servers]) => ({
    owner,
    servers,
  }));

  // 公共（null）排最前，其余按名字
  groups.sort((a, b) => {
    if (a.owner === null) return -1;
    if (b.owner === null) return 1;
    return a.owner.localeCompare(b.owner);
  });
  return groups;
}

/* ══════════════════════════════════════════════════════════
   一行该显示什么（#1058 阶段 0.6）
   ══════════════════════════════════════════════════════════ */

/**
 * ⭐ **一个 server 在一行里该说哪句话**。
 *
 * ## 为什么抽成纯函数
 *
 * 它原来散在组件的 `{#if s.enabled}{toolCount(s.tools.length)}{:else}已停用{/if}` 里，
 * 而这**恰好是那个 bug 的现场**：`tools.length === 0` 有两个答案，
 * 组件只会说「0 个工具」。把分支搬到组件里就永远验不了
 * 「要登录的那个有没有真的说成要登录」—— 在浏览器里点不到那种 server。
 *
 * ## 顺序是有意义的（不能乱调）
 *
 * 1. 人关掉的 —— 最优先，否则「已停用」会被说成「要登录」
 * 2. 没起 / 挂了 —— 那时根本没有 `capability`（不知道），不能说成「取不到」
 * 3. 要登录 —— `needsAuth` 是**类型给的事实**，不是从工具数猜的
 * 4. 取不到但非登录 —— 也不能说成「0 个工具」
 * 5. 剩下的才是「真有 N 个工具」
 *
 * ⚠️ **降级：老后端不发 `capability`** ⇒ `undefined` ⇒ 直接走第 5 条。
 * 不能因为缺字段就说「取不到」—— 那是拿「不知道」冒充「坏消息」。
 */
export type ServerHeadline =
  | { kind: "disabled" }
  | { kind: "stopped" }
  | { kind: "failed" }
  | { kind: "needsAuth"; loginEntry: string | null }
  | { kind: "unavailable"; reason: string | null }
  | { kind: "tools"; count: number; suspicious: boolean };

export function serverHeadline(
  s: Pick<McpServerView, "enabled" | "status" | "tools" | "capability">
): ServerHeadline {
  if (!s.enabled) return { kind: "disabled" };
  if (s.status === "stopped") return { kind: "stopped" };

  const cap = s.capability ?? null;

  /*
   * ⭐⭐ **「要登录」优先于「失败」**（2026-11-29 真机撞的）
   *
   * ## 为什么必须这个顺序
   *
   * 401 会出现在**两个不同阶段**，落到两个不同 status：
   *
   * | 401 出现在 | status | capability |
   * |---|---|---|
   * | `tools/list` | `ready` | `needsAuth: true` |
   * | `initialize` | **`failed`** | `needsAuth: true`（后端 2026-11-29 补上）|
   *
   * 第二行就是 Sentry。以前这条永远是假的 —— 后端把 `Failed` 压成一句话，
   * `capability` 是 `null`，于是「failed 先返回」这个顺序**看不出问题**。
   *
   * 后端一填上 capability，这个顺序就变成瓶颈：`kind` 仍是 `failed` ⇒
   * `canConnect()` 仍 false ⇒ **按钮仍然不出现**，而修的人会以为“修了没用”。
   *
   * ⇒ `needsAuth` 比 `failed` **更具体**：它们都说“它现在不可用”，
   *    但前者还说“而且你知道该怎么治”。界面优先说具体那个。
   *
   * ⚠️ `disabled` / `stopped` 仍然优先：
   * • 人关掉的 ⇒ 不该催他去登录（那就是他没开）
   * • `stopped` ⇒ 后端不会给它填 capability，真出现也是脏数据，不当依据
   */
  if (cap?.needsAuth) return { kind: "needsAuth", loginEntry: cap.loginEntry };

  if (s.status === "failed") return { kind: "failed" };
  if (cap && !cap.fetched) return { kind: "unavailable", reason: cap.error };

  return {
    kind: "tools",
    count: s.tools.length,
    // 「它说自己有工具，却一个都没给」—— 值得说一句可疑，但不能当错误
    suspicious: Boolean(cap?.declaresTools) && s.tools.length === 0,
  };
}

/* ══════════════════════════════════════════════════════════
   OAuth 授权（#1058 阶段 3a-2）

   ## 两个轴，不许互相顶替

   | 轴 | 回答 | 住哪 |
   |---|---|---|
   | `serverHeadline` | 「工具这次拿得到吗」 | 对方怎么回的 |
   | 下面这组 | 「票在我们盘上有没有」 | 我们自己的 secrets 目录 |

   「已连接」绝**不等于**「工具能用了」—— 票过期 / 被对方撤了，
   照样 401。两条都必须显示，见 `authVsCapabilityNote`。
   ══════════════════════════════════════════════════════════ */

/**
 * **「连接」按钮出不出现** —— 判据只有一个来源：`serverHeadline()`。
 *
 * ## ⚠️ 为什么不用 `authStatus === "idle"`
 *
 * `idle` 只回答「现在没人授权过」，**不回答「它要不要登录」**。
 * 拿它当判据 ⇒ 每个 `stopped` 的 server 都会长出一个「连接」按钮，
 * 而点击它只会得到一句「这个 server 现在没有登录入口」。
 *
 * `needsAuth` 才是「它真的要登录」这个事实（401 + 挑战头探测出来的）。
 * 而且走同一个函数 ⇒ 徽标说「要登录」而按钮不出现的情况结构上不可能。
 *
 * ## ⚠️ 代价：用户得先点「启动」撞上 401，才看得见这个按钮
 *
 * 那是真的，也是本阶段有意选的（煊 2026-11-29 拍的 A 方案）。
 * 另一种写法（只要 `idle` 就给）会让不需要登录的 server 也长出按钮 ——
 * 那比多一步更坏：人会去点一个永远失败的按钮。
 */
export function canConnect(
  s: Pick<McpServerView, "enabled" | "status" | "tools" | "capability">
): boolean {
  return serverHeadline(s).kind === "needsAuth";
}

/**
 * **「重新授权」出不出现** —— 只在 `retryable` 时。
 *
 * ⚠️ `retryable` 是**后端按阶段算好的**（`Stage::Discovery` / `Internal` ⇒ false），
 * 界面别自己按 `stage` 推：两个出口早晚会不一致。
 *
 * 给一个注定失败的按钮比不给更坏 —— 人会以为「是我点得不对」。
 */
export function canRetryAuth(a: McpAuthState | null | undefined): boolean {
  return a?.state === "failed" && a.retryable === true;
}

/** **「断开」出不出现** —— 只有真有一张票的时候。 */
export function canDisconnectAuth(a: McpAuthState | null | undefined): boolean {
  return a?.state === "connected";
}

/**
 * **授权那一块整块出不出现**。
 *
 * ## 三条任一成立就出现
 *
 * | 条件 | 为什么 |
 * |---|---|
 * | `canConnect(s)` | 它要登录 —— 得给入口 |
 * | `auth` 不是 `idle` | 票在 / 在飞 / 失败 —— 得让人看见并操作 |
 * | **有撤销消息** | 断开之后「对方那边撤没撤」只有这里知道 |
 *
 * ## ⚠️ 第三条是快通道真点出来的
 *
 * 点完「断开」之后，重连会把 `capability` 刷成 `fetched: true, needsAuth: false`，
 * 而 `auth` 已经是 `idle` —— 前两条**同时不成立**，整块消失。
 * 于是这一单新加的那句话（「对方那边可能还挂着这个应用」）一次都显示不出来：
 * 我写了一个永远看不见的提示，而**单元测试全绿**。
 *
 * ⇒ 这里抽成纯函数，就是为了让「块在不在」这件事能被判据守住。
 */
export function shouldShowAuthBlock(
  s: Pick<McpServerView, "enabled" | "status" | "tools" | "capability">,
  a: McpAuthState | null | undefined,
  revocation: McpRevocation | null | undefined
): boolean {
  if (canConnect(s)) return true;
  if (a != null && a.state !== "idle") return true;
  return revocation != null;
}

/**
 * **「取消」出不出现** —— 有在飞的授权时。
 *
 * ## ⚠️ `starting` 也算
 *
 * 草图里我只画了 `pending` 那一支（因为那时它是最明显的）。但发现链本身
 * 是一串网络请求（真机上几百毫秒到十几秒），这段时间用户看到的是
 * 「正在联系对方…」—— **一个字都点不动的十几秒**。
 * 后端两条支都支持取消（信号在占位时就建好），所以这里也放出来。
 */
export function canCancelAuth(a: McpAuthState | null | undefined): boolean {
  return a?.state === "pending" || a?.state === "starting";
}

/**
 * **拿到票之后要不要重连一次**（边沿触发）。
 *
 * ## ⚠️ 为什么必须有这条
 *
 * 授权成功只是**盘上多了一张票**。此刻那条已经连上的连接，
 * transport 是**授权前**建的（手里没 token）⇒ 工具照样取不到。
 * 不重连的话，用户看到的是「已连接」+「取不到工具」——
 * 两个都对，合起来像坏了。
 *
 * ## ⚠️ 为什么是边沿而不是电平
 *
 * 界面每秒轮询一次。电平触发（`next === connected` 就重连）
 * 等于每秒重启一次 server —— 那是刷屏式的重启，比不重连更糟。
 * 只有「上一次不是 connected、这一次是」那一下才是新拿到票。
 */
export function shouldReconnect(
  prev: McpAuthState | null | undefined,
  next: McpAuthState | null | undefined
): boolean {
  return next?.state === "connected" && prev?.state !== "connected";
}

/** 票还剩多久 —— 四档，`unknown` 单独一档。 */
export type AuthExpiryKind = "unknown" | "expired" | "soon" | "ok";

/** 快到期的阈值（5 分钟）。 */
const AUTH_EXPIRY_SOON_SECS = 300;

/**
 * 票的有效期离现在多远。
 *
 * ## ⚠️ `null` 是 `unknown`，不是「永不过期」
 *
 * 那是**对方没给 `expires_in`** —— 我们不知道。说成永不过期是编事实，
 * 而人会据此放心地把一个会过期的票当永久票用。
 *
 * ## ⚠️ `expired` 必须说出来
 *
 * 盘上有票、按我们自己记的时间已经过期了 —— 界面不能只写「已连接」。
 * 用户看到「已连接」而工具是空的，找不到任何线索。
 *
 * @param nowSecs 现在（unix 秒）—— **传进来而不是内部读时钟**，否则无法单测
 */
export function authExpiryKind(
  expiresAt: number | null | undefined,
  nowSecs: number
): AuthExpiryKind {
  if (expiresAt === null || expiresAt === undefined) return "unknown";
  if (expiresAt <= nowSecs) return "expired";
  if (expiresAt - nowSecs < AUTH_EXPIRY_SOON_SECS) return "soon";
  return "ok";
}

/** 「票在、工具在不在」的交叉判定。 */
export type AuthVsCapability = "expired" | "ok" | null;

/**
 * **票有了，对方还认吗** —— 两个轴的交叉点。
 *
 * | 返回值 | 含义 | 界面该做什么 |
 * |---|---|---|
 * | `"expired"` | 盘上有票，但对方仍然 401 | **必须说出来**：票过期或被撤了 |
 * | `"ok"` | 票在、工具也取到了 | 正常 |
 * | `null` | 没连上 / 没探测过 / 取不到但不是登录问题 | 不说（那是另一轴的事）|
 *
 * ## ⚠️ 为什么 `null` 不等于「正常」
 *
 * `capability === null` 是「这次没探测」—— 拿「不知道」冒充「没问题」
 * 是我们反复踩的那个坑。这里返回 `null` = **这一轴无话可说**，
 * 界面别拿它当「一切正常」。
 */
export function authVsCapabilityNote(
  auth: McpAuthState | null | undefined,
  cap: McpCapability | null | undefined
): AuthVsCapability {
  if (!auth || auth.state !== "connected") return null;
  if (!cap) return null;
  // 票在、对方还是要登录 ⇒ 这张票废了（过期 / 被撤）
  if (cap.needsAuth) return "expired";
  if (cap.fetched) return "ok";
  // 取不到但不是登录问题 —— 那是 capability 那一轴的事，这里不插嘴
  return null;
}

export function formatTokens(n: number): string {
  if (!Number.isFinite(n) || n < 0) return "—";
  if (n < 1000) return String(Math.round(n));
  const k = n / 1000;
  // 一位小数就够：88.1k / 1.5k / 100.0k
  return k.toFixed(1) + "k";
}

/**
 * 成本高低的三档 —— **只用来着色，不用来做判断**。
 *
 * ⚠️ 判据（#340）：**不写「超过 X 就警告」的红线**。
 * 88k 对只用 tushare 的股票 agent 可能完全合理，对同时挂 5 个 server 的就是灾难 ——
 * 判定权在人，界面只把量级摆出来。
 *
 * 所以这里返回的是「视觉档位」，不是「危险等级」。
 */
export type CostLevel = "low" | "mid" | "high";

export function costLevel(tokens: number): CostLevel {
  if (tokens < 5_000) return "low";
  if (tokens < 30_000) return "mid";
  return "high";
}

/**
 * 成本分解 → 四段的百分比。
 *
 * ⚠️⚠️ **四块，不是三块**。第四块 `jsonOverhead` 是总数减去三块之和，
 * 代表 JSON 结构（重复的 `"name"`、花括号、引号、逗号）的代价。
 *
 * 判据：**不把它显出来，人会以为「三块加起来应该等于总数」**，然后怀疑数字算错了。
 *
 * 实测（#341）：三块相加 1,381，完整 payload 1,666，差 17%。
 */
export interface BreakdownPercent {
  name: number;
  description: number;
  schema: number;
  jsonOverhead: number;
}

export function breakdownPercent(bd: CostBreakdown): BreakdownPercent {
  const total = bd.name + bd.description + bd.schema + bd.jsonOverhead;
  if (total <= 0) {
    return { name: 0, description: 0, schema: 0, jsonOverhead: 0 };
  }
  return {
    name: (bd.name / total) * 100,
    description: (bd.description / total) * 100,
    schema: (bd.schema / total) * 100,
    jsonOverhead: (bd.jsonOverhead / total) * 100,
  };
}

/* ══════════════════════════════════════════════════════════
   已安装列表
   ══════════════════════════════════════════════════════════ */

/**
 * 总账：**只算启用中的**。
 *
 * ⚠️ 停用的不占 context ⇒ 不能算进来。
 * 判据：停用的成本显示 `—` 而不是 `0`（`0` 和「不知道」是两件事）。
 */
export function totalEnabledCost(
  servers: Array<{ enabled: boolean; cost: McpCost | null }>,
): number {
  let sum = 0;
  for (const s of servers) {
    if (s.enabled && s.cost) sum += s.cost.toolsTokensEst;
  }
  return sum;
}

/**
 * 最贵的那个占总账的百分比 —— 用来说明「钱花在哪」。
 *
 * ⚠️ 只有一条 server 时返回 100（不是 0）：那时候「它占全部」是事实。
 */
export function dominantShare(
  servers: Array<{ enabled: boolean; cost: McpCost | null }>,
): number {
  const enabled = servers.filter((s) => s.enabled && s.cost);
  const total = totalEnabledCost(servers);
  if (total <= 0 || enabled.length === 0) return 0;
  const max = Math.max(...enabled.map((s) => s.cost?.toolsTokensEst ?? 0));
  return (max / total) * 100;
}

/** 上下文窗口的估算占比 —— 用来给「吃掉大半」一个参照点 */
export const CONTEXT_WINDOW = 128_000;

export function windowShare(tokens: number): number {
  if (tokens <= 0) return 0;
  return Math.min(100, (tokens / CONTEXT_WINDOW) * 100);
}

/* ══════════════════════════════════════════════════════════
   安装方式
   ══════════════════════════════════════════════════════════ */

/**
 * 安装方式的短标签。
 *
 * ⚠️ 返回的是**机器可读的 kind**，不是文案 —— 文案在 i18n 里。
 * 判据：纯函数里写中文，等于把 i18n 焊死在逻辑层（`platform-module-dev` §7 的坑）。
 */
export type InstallKind = "remote" | "npm" | "pypi" | "oci" | "package";

export function installKind(entry: HubEntry): InstallKind {
  if (entry.install.kind === "remote") return "remote";
  const rt = entry.install.registryType;
  if (rt === "npm") return "npm";
  if (rt === "pypi") return "pypi";
  if (rt === "oci") return "oci";
  return "package";
}

/* ── 安装形态筛选（发现页侧栏） ──
 *
 * ## 为什么筛这个、不筛「分类」
 *
 * 煊 2026-11-21 要「左边做个分类侧栏」，但官方 registry **没有分类字段**：
 *
 * | 候选轴 | 实测 |
 * |---|---|
 * | `_meta…publisher-provided.categories` | 800 条里 **3 条**（0.4%），取值两两不重叠 |
 * | `keywords` | 同样的 3 条（总 JSON 里全扫只有 categories 4 次 / keywords 3 次）|
 * | `tag` / `label` / `topic` / `industry` / `sector` | **0 次** |
 *
 * 拿 0.4% 的字段做侧栏，剩下 597 条无家可归。
 * 而 `install.kind` 是**每条都有的结构化字段**（实测 100 条：remote 94 / package 6）——
 * 这才是能当主轴的真数据。
 *
 * ⚠️ 它不是「分类」（「搜索工具」「数据库」那种），是「怎么装」。
 * 界面上得叫得准，别叫「分类」——否则用户以为分类是全的。
 */

export const ALL_INSTALLS = "all";

/**
 * 出现过的安装形态（**只含真的有的**）。
 *
 * ⚠️ 跟 `sourceIds` 同一条纪律：**从数据里扫，不硬编码全部分类**。
 * 实测 npm 6 / pypi 0 / oci 0 —— 把四个分类都列上去就是三项「0」。
 * 反过来，某天 registry 真出了 oci，它会自己冒出来，不用改代码。
 */
export function installKinds(entries: HubEntry[]): InstallKind[] {
  const seen = new Set<InstallKind>();
  const out: InstallKind[] = [];
  for (const e of entries) {
    const k = installKind(e);
    if (!seen.has(k)) {
      seen.add(k);
      out.push(k);
    }
  }
  return out;
}

/** 每种安装形态多少条 */
export function countByInstall(entries: HubEntry[]): Record<string, number> {
  const out: Record<string, number> = {};
  for (const e of entries) {
    const k = installKind(e);
    out[k] = (out[k] ?? 0) + 1;
  }
  return out;
}

/**
 * 按安装形态筛选。
 *
 * ⚠️ `"all"` 是**特殊值**，不是某个形态 —— 不能写成
 * `entries.filter(e => installKind(e) === filter)`，那样 `"all"` 会筛出空。
 * （跟 `filterBySource` 一模一样的坑，当初在那里踩过。）
 */
export function filterByInstall(entries: HubEntry[], filter: string): HubEntry[] {
  if (filter === ALL_INSTALLS) return entries;
  return entries.filter((e) => installKind(e) === filter);
}

/* ── 标签筛选（`_meta["cn.digitego/registry"].tags`，2026-12-17） ──
 *
 * 标签是 dgc 自营 registry 的私有扩展（官方 registry 没有），所以：
 * - 从**数据里扫**（`tagOptions`），不硬编码分类表
 * - 没打标签的条目（官方源全部 / dgc 未打标的）在任何具体 tag 筛选下都**不匹配**
 *   —— 阴性对照：不能被当成「空标签」或「全部」混进去
 */

/**
 * 标签筛选的「全部」哨兵。
 *
 * ⚠️ 故意**不用 `"all"`**：来源 / 安装方式的特殊值是 `"all"`，而标签是用户自由输入
 * 的值（`all` 完全可以是个真标签）—— 撞了就会把「筛标签 all」当成「全部」。
 * 下划线包起来的值正常不会被当标签（dgc 最多 8 个、每个 ≤ 20 字，但确实可能被输入）；
 * 这里靠的是「不与 `ALL_SOURCES` / `ALL_INSTALLS` 同值」这一条。
 */
export const ALL_TAGS = "__all_tags__";

/** 这条条目的标签；没打标签返回空数组（不编一个） */
export function entryTags(e: HubEntry): string[] {
  return e.tags ?? [];
}

export type TagOption = { tag: string; count: number };

/**
 * 出现过的标签 + 每条多少条 —— **只含真的有的**。
 *
 * 排序：条数从多到少，同数按首次出现顺序（稳定、可预期）。
 */
export function tagOptions(entries: HubEntry[]): TagOption[] {
  const counts = new Map<string, number>();
  for (const e of entries) {
    for (const tag of entryTags(e)) {
      counts.set(tag, (counts.get(tag) ?? 0) + 1);
    }
  }
  return [...counts.entries()]
    .map(([tag, count]) => ({ tag, count }))
    .sort((a, b) => b.count - a.count);
}

/**
 * 按标签筛选。
 *
 * ⚠️ 没打标签的条目在具体 tag 下**不匹配**（`entryTags` 为空数组）；
 * 只有 `ALL_TAGS` 才原样返回全部。
 */
export function filterByTag(entries: HubEntry[], filter: string): HubEntry[] {
  if (filter === ALL_TAGS) return entries;
  return entries.filter((e) => entryTags(e).includes(filter));
}

/** `auth` 枚举行上屏的文案 —— 调用方传当前语言的消息表（纯函数不写中文） */
export type AuthLabels = {
  authOAuth: string;
  authDgcToken: string;
  authApiKey: string;
  authNone: string;
};

/**
 * `_meta["cn.digitego/registry"].auth` → 上屏文案。
 *
 * - `OAuth` 是大写（dgc 侧按字面校验），其余三个是小写 —— 按字面比，不 toLowerCase
 * - **未知值原样返回**（枚举还会扩；不能整条丢掉 / 不能显示成空白）
 * - 没有声明 ⇒ `undefined`（界面不占位）
 */
export function authBadgeLabel(
  auth: string | undefined,
  labels: AuthLabels,
): string | undefined {
  if (!auth) return undefined;
  switch (auth) {
    case "OAuth":
      return labels.authOAuth;
    case "dgc-token":
      return labels.authDgcToken;
    case "api-key":
      return labels.authApiKey;
    case "none":
      return labels.authNone;
    default:
      return auth;
  }
}

/* ══════════════════════════════════════════════════════════════
 * 安装表单（#798）—— 从 hub 条目预填 + 命令分词
 * ══════════════════════════════════════════════════════════════ */

/**
 * registry 条目声明了 `auth: dgc-token` ⇒ 安装时要在 `InstallRequest` 写
 * `dgcCredential: true`（#1657）：只有 true 的 server 才读槽注 `X-DGC-Credential`。
 *
 * ⚠️ **精确等值（大小写敏感）** —— 同一个字段还有 `OAuth` 这种大写值；
 * 写成模糊匹配就会把别的鉴权方式也算成 dgc 凭据。
 */
export function isDgcTokenAuth(auth: string | undefined): boolean {
  return auth === "dgc-token";
}

/**
 * 命令分词的结果。
 *
 * ⚠️ **失败要说清是哪一种**，不能只返回空数组 ——
 * 「空命令」和「引号没闭合」用户要做的事完全不同。
 */
export type CommandSplit =
  | { ok: true; command: string; args: string[] }
  | { ok: false; reason: "empty" | "unclosed" };

/**
 * ⭐⭐ **把「命令」那一整行拆成 `command` + `args`**。
 *
 * ## 为什么需要它
 *
 * 界面上是一整行（照 magpie：`npx -y @modelcontextprotocol/server-github`），
 * 而 Rust 的 `McpTransport::Stdio` 存的是**分开的**
 * `{ command, args: Vec<String> }`。
 *
 * ⇒ 中间必须有一步分词。**引号里的空格不能切** ——
 * `npx -y "@scope/pkg" --flag "a b"` 切错的后果不是「格式难看」，
 * 是**装成另一个包**（`-y` 后面第一个参数就是包名，多切一刀就是另一个包）。
 *
 * ## 规则（故意简单）
 *
 * | 输入 | 结果 |
 * |---|---|
 * | `npx -y foo` | `npx` + `[-y, foo]` |
 * | `npx "@scope/pkg"` | `npx` + `[@scope/pkg]` |
 * | `foo --flag="a b"` | `foo` + [`--flag=a b`] |
 * | `foo 'a"b'` | `foo` + [`a"b`]（不同种引号互不干扰）|
 *
 * ⚠️ **不支持反斜杠转义** —— 转义规则一旦进来就要处理
 * `\\` / `\ ` / 引号内的 `\"`，每条都能写出一个反例，而收益极小
 * （要空格用引号即可）。宁可规则简单可预测，也不要「大致能用」。
 */
export function splitCommand(line: string): CommandSplit {
  const s = line.trim();
  if (!s) return { ok: false, reason: "empty" };

  const parts: string[] = [];
  let cur = "";
  /** 这个 token 是否已经「开始」（空引号 `""` 也是一个参数） */
  let started = false;
  let quote: '"' | "'" | null = null;

  for (const ch of s) {
    if (quote) {
      if (ch === quote) {
        quote = null;
      } else {
        cur += ch;
      }
      continue;
    }
    if (ch === '"' || ch === "'") {
      quote = ch;
      started = true;
    } else if (ch === " " || ch === "\t" || ch === "\n") {
      if (started) {
        parts.push(cur);
        cur = "";
        started = false;
      }
    } else {
      cur += ch;
      started = true;
    }
  }
  if (quote) return { ok: false, reason: "unclosed" };
  if (started) parts.push(cur);

  if (parts.length === 0) return { ok: false, reason: "empty" };
  return { ok: true, command: parts[0], args: parts.slice(1) };
}

/**
 * 从 registry 的 `name`（反向 DNS，如 `ai.1325/mcp`）派生一个**短名**。
 *
 * ⚠️ **必须清掉 `.`** —— 短名里的点是「归属」分隔符，Rust 侧会直接拦
 * （`t1.gitea` 当短名传进去会变成 `t1.t1.gitea`）。
 *
 * ⚠️ 拿不到就回 `"mcp"`，**不抛错** —— 名字是用户可以改的，
 * 为了「猜不出好名字」而挡住安装等于让用户先去想名字。
 */
export function shortNameFromRegistry(name: string): string {
  const tail = name.split("/").pop() ?? "";
  const cleaned = tail
    .replace(/[^A-Za-z0-9_-]/g, "-")
    .replace(/-+/g, "-")
    .replace(/^-|-$/g, "");
  return cleaned || "mcp";
}

/**
 * package 型的默认命令 —— **这行是我们拼的，不是 registry 给的**。
 *
 * registry 的 `packages[]` 只有 `{registryType, identifier, version, transport}`，
 * **没有 `command` 字段**（实测 6/6 条都没有）。所以：
 *
 * | registryType | 拼出来 |
 * |---|---|
 * | `npm`（实测 6/6） | `npx -y <identifier>` |
 * | `pypi` | `uvx <identifier>` |
 * | 其它 | 只给 identifier，让用户自己补 |
 *
 * ⇒ 界面上这一行**必须可编辑**：拼错了用户得能改，
 * 而不是装完收到一个看不懂的握手失败。
 */
export type PackageCommandParts = {
  registryType: string;
  identifier: string;
  runtimeHint?: string;
  runtimeArgs?: string[];
  args?: string[];
};

/**
 * package 型的启动命令（一行）—— **这份拼法只写在这里**：
 * 表单预填、粘 registry 原始条目、题词里的「启动命令」三处共用。
 *
 * | 输入 | 拼出来 |
 * |---|---|
 * | `runtimeHint: "npx"` + `runtimeArgs: ["-y","-p","sculta-3d"]` + `args: ["sculta-mcp"]` | `npx -y -p sculta-3d sculta-mcp` |
 * | 无 runtimeHint / runtimeArgs | 老行为：npm → `npx -y <identifier>`，pypi → `uvx <identifier>`，其它 → identifier |
 *
 * ⚠️ `runtimeArgs`（传给启动器）排在 `args`（传给包）前面 —— 顺序反了
 * 就是 `npx -y sculta-mcp -p sculta-3d`，装不起来。
 * ⚠️ npm 的 `-y` 是我们的老默认：`runtimeArgs` 已经写了 `-y` / `--yes` 就不重复补。
 */
export function packageCommand(p: PackageCommandParts): string {
  const rt = p.runtimeArgs ?? [];
  const yes = rt.includes("-y") || rt.includes("--yes");
  let head: string[];
  if (p.runtimeHint) {
    head = [p.runtimeHint];
    if (p.runtimeHint === "npx" && !yes) head.push("-y");
    head.push(...rt);
  } else if (rt.length > 0) {
    const launcher = p.registryType === "npm" ? "npx" : p.registryType === "pypi" ? "uvx" : "";
    if (launcher) {
      head = [launcher];
      if (launcher === "npx" && !yes) head.push("-y");
      head.push(...rt);
    } else {
      head = [p.identifier, ...rt];
    }
  } else if (p.registryType === "npm") {
    head = ["npx", "-y", p.identifier];
  } else if (p.registryType === "pypi") {
    head = ["uvx", p.identifier];
  } else {
    head = [p.identifier];
  }
  return [...head, ...(p.args ?? [])].map(quoteIfNeeded).join(" ");
}

/**
 * package 型的默认命令 —— 没有 runtimeArguments 时的老入口。
 *
 * registry 的 `packages[]` 早先只有 `{registryType, identifier, version, transport}`，
 * **没有 `command` 字段**，所以这行早先是纯靠 registryType 猜的。
 * 现在官方 registry 能给 `runtimeHint` + `runtimeArguments` + `packageArguments`
 * （sculta，2026-12-18 实测），有新字段时走 `packageCommand`，见那边。
 */
export function suggestCommand(registryType: string, identifier: string): string {
  return packageCommand({ registryType, identifier });
}
// ─────────────────────────────────────────────────────────────────────────────
// 从粘贴的 JSON 生成一份「安装草稿」（#808 阶段 2）
// ─────────────────────────────────────────────────────────────────────────────

/** 一份可以填进表单的草稿 —— 字段跟 `InstallDialog` 里的那批 state 一一对应 */
export type McpJsonDraft = {
  short: string;
  displayName: string;
  kind: "http" | "stdio";
  url: string;
  cmdLine: string;
  /** env（stdio）或 headers（http）—— 键名已知，值留给用户填 */
  rows: { k: string; v: string }[];
};

/**
 * 解析结果里除了草稿，还要带回「这段 JSON 里其实有几个」。
 *
 * ⚠️ 这里**不放文案**：`model.ts` 是纯函数模块，文案归 i18n。
 * 返回 `{ used, total }` 让组件去 `t()` 拼 —— 否则这个文件就成了
 * 「硬编码中文」的又一个窝点（`check:i18n` 当场红）。
 */
export type McpJsonExtra = { used: string; total: number };

export type McpJsonParse =
  | { ok: true; draft: McpJsonDraft; extra: McpJsonExtra | null }
  | { ok: false; reason: "empty" | "syntax" | "shape" | "sse" };

/**
 * 把用户粘的一段 JSON 解析成表单草稿。
 *
 * ## 认哪三种输入（都有真实来源，不是猜的）
 *
 * | 形状 | 从哪来 | 例 |
 * |---|---|---|
 * | `{ "mcpServers": { "<名>": {...} } }` | README 的标准写法（最常见） | `{"mcpServers":{"x":{"command":"npx","args":["-y","pkg"]}}}` |
 * | `{ "<名>": { "command"/"url": ... } }` | 上面剥掉外壳的单个 | `{"x":{"url":"https://…/mcp"}}` |
 * | registry 原始条目 | 官方 registry 的 API 返回 | `{"name":"ai.x/y","remotes":[{"url":"…"}]}` |
 *
 * ## ⚠️ 多条时**取第一条并说出来**
 *
 * `mcpServers` 里可以有 5 个 server。静默取第一条等于「你以为装了全部，其实只装了一个」——
 * 所以返回 `extra`，界面必须显示。
 *
 * ## ⚠️ sse 单独一种 `reason`
 *
 * legion 的 `McpTransport` 只有 `stdio | http`，**没有 SSE**。
 * 报「形状不对」会让用户去改 JSON 找语法错，而实际是这条我们根本不支持。
 */
export function parseMcpJson(text: string): McpJsonParse {
  const s = text.trim();
  if (!s) return { ok: false, reason: "empty" };

  let raw: unknown;
  try {
    raw = JSON.parse(s);
  } catch {
    return { ok: false, reason: "syntax" };
  }
  if (!isRec(raw)) return { ok: false, reason: "shape" };

  // ① registry 原始条目（靠 remotes / packages 认，这两个字段只有它用）
  if (Array.isArray(raw["remotes"]) || Array.isArray(raw["packages"])) {
    return fromRegistryEntry(raw);
  }

  // ② 标准 mcpServers（剥外壳）；没有外壳时把整个对象当 map
  const bag = isRec(raw["mcpServers"])
    ? (raw["mcpServers"] as Record<string, unknown>)
    : raw;
  const names = Object.keys(bag).filter((k) => isRec(bag[k]));
  if (names.length === 0) return { ok: false, reason: "shape" };

  const parsed = fromServerObject(
    names[0],
    bag[names[0]] as Record<string, unknown>,
  );
  if (!parsed.ok) return parsed;
  const extra = names.length > 1 ? { used: names[0], total: names.length } : null;
  return { ...parsed, extra };
}

function isRec(v: unknown): v is Record<string, unknown> {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}

/** 键值对表 —— 值可能是数字/布尔（README 里真见过），统一转字符串 */
function rowsOf(v: unknown): { k: string; v: string }[] {
  if (!isRec(v)) return [];
  return Object.entries(v).map(([k, val]) => ({
    k,
    // ⚠️ 不是 String(val)：null 会变成 "null" 这个字符串值，那是个假值
    v:
      val === null || val === undefined
        ? ""
        : typeof val === "string"
          ? val
          : JSON.stringify(val),
  }));
}

/** 标准 mcpServers 里的一个条目：有 `command` 是 stdio，有 `url` 是 http */
function fromServerObject(
  name: string,
  o: Record<string, unknown>,
): McpJsonParse {
  const type =
    typeof o["type"] === "string" ? (o["type"] as string).toLowerCase() : null;
  if (type === "sse") return { ok: false, reason: "sse" };

  const cmd = o["command"];
  if (typeof cmd === "string" && cmd.trim()) {
    const args = Array.isArray(o["args"])
      ? o["args"].map((a) => String(a))
      : [];
    return {
      ok: true,
      extra: null,
      draft: {
        short: name,
        displayName: "",
        kind: "stdio",
        url: "",
        // 参数带空格的必须加引号，否则 `splitCommand` 会把它切成两个
        cmdLine: [cmd, ...args.map(quoteIfNeeded)].join(" "),
        rows: rowsOf(o["env"]),
      },
    };
  }

  const url = o["url"];
  if (typeof url === "string" && url.trim()) {
    return {
      ok: true,
      extra: null,
      draft: {
        short: name,
        displayName: "",
        kind: "http",
        url: url.trim(),
        cmdLine: "",
        rows: rowsOf(o["headers"]),
      },
    };
  }
  return { ok: false, reason: "shape" };
}

/** registry 原始条目：`{name, remotes:[{type,url,headers:[{name}]}], packages:[{registryType,identifier,...}]}` */
function fromRegistryEntry(o: Record<string, unknown>): McpJsonParse {
  const fullName = typeof o["name"] === "string" ? o["name"] : "";
  const title = typeof o["title"] === "string" ? o["title"] : "";

  const remotes = Array.isArray(o["remotes"]) ? o["remotes"] : [];
  for (const r of remotes) {
    if (!isRec(r)) continue;
    const t =
      typeof r["type"] === "string" ? (r["type"] as string).toLowerCase() : "";
    if (t === "sse") continue; // 有 http 的就先用 http 的
    const url = typeof r["url"] === "string" ? r["url"] : "";
    if (!url) continue;
    return {
      ok: true,
      extra: null,
      draft: {
        short: fullName ? shortNameFromRegistry(fullName) : "",
        displayName: title,
        kind: "http",
        url,
        cmdLine: "",
        // registry 的 headers 只有名字（`{name, isRequired, isSecret}`），值得用户自己填
        rows: (Array.isArray(r["headers"]) ? r["headers"] : [])
          .filter(isRec)
          .map((h) => ({ k: String(h["name"] ?? ""), v: "" }))
          .filter((x) => x.k),
      },
    };
  }

  const pkgs = Array.isArray(o["packages"]) ? o["packages"] : [];
  for (const p of pkgs) {
    if (!isRec(p)) continue;
    const ident =
      typeof p["identifier"] === "string" ? (p["identifier"] as string) : "";
    if (!ident) continue;
    const rt =
      typeof p["registryType"] === "string"
        ? (p["registryType"] as string)
        : "";
    const runtimeHint =
      typeof p["runtimeHint"] === "string" && p["runtimeHint"].trim() !== ""
        ? p["runtimeHint"]
        : undefined;
    const runtimeArgs = flattenArguments(p["runtimeArguments"]);
    const pkgArgs =
      flattenArguments(p["packageArguments"]) ?? flattenArguments(p["arguments"]);
    return {
      ok: true,
      extra: null,
      draft: {
        short: fullName ? shortNameFromRegistry(fullName) : "",
        displayName: title,
        kind: "stdio",
        url: "",
        cmdLine: packageCommand({
          registryType: rt,
          identifier: ident,
          runtimeHint,
          runtimeArgs,
          args: pkgArgs,
        }),
        rows: (Array.isArray(p["environmentVariables"])
          ? p["environmentVariables"]
          : []
        )
          .filter(isRec)
          .map((v) => ({ k: String(v["name"] ?? ""), v: "" }))
          .filter((x) => x.k),
      },
    };
  }

  // 有 remotes 但全是 sse ⇒ 这是「我们不支持」，不是「格式错」
  if (remotes.length > 0) return { ok: false, reason: "sse" };
  return { ok: false, reason: "shape" };
}

/**
 * 参数里带空格就得加引号 —— `splitCommand` 按空格切，不加会被切成两个参数。
 *
 * ⚠️ 不能靠反斜杠转义：`splitCommand` **不处理转义**（遇到引号就闭合）。
 * 所以参数里有双引号就改用单引号包；两种都有时保持原样
 * （这种参数本来就用一行表达不了，不如让它当场看得出来不对）。
 */
/**
 * 一个参数该怎么写回命令行 —— **只在真的需要时才加引号**。
 *
 * ⚠️ 导出给「设置」编辑态：它要把盘上的 `command + args` 拼成一行给用户看/改。
 * 拼错（该加引号没加）的症状是**预览里切出来跟原参数不一样** ——
 * 而那正是预览存在的意义，它不能自己先骗人。
 */
export function quoteIfNeeded(a: string): string {
  if (!a) return '""'; // 空参数必须包成 ""，否则会直接消失
  if (!/[\s"']/.test(a)) return a;
  if (!a.includes('"')) return '"' + a + '"';
  if (!a.includes("'")) return "'" + a + "'";
  return a;
}
