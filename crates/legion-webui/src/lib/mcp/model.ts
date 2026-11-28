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
import type { McpCost, McpServerView } from "$lib/ipc/contract";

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
 * 内置的（`stopwatch` / `demo`）没有配置文件、无法开关，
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
  if (s.status === "failed") return { kind: "failed" };

  const cap = s.capability ?? null;
  if (cap?.needsAuth) return { kind: "needsAuth", loginEntry: cap.loginEntry };
  if (cap && !cap.fetched) return { kind: "unavailable", reason: cap.error };

  return {
    kind: "tools",
    count: s.tools.length,
    // 「它说自己有工具，却一个都没给」—— 值得说一句可疑，但不能当错误
    suspicious: Boolean(cap?.declaresTools) && s.tools.length === 0,
  };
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

/* ══════════════════════════════════════════════════════════════
 * 安装表单（#798）—— 从 hub 条目预填 + 命令分词
 * ══════════════════════════════════════════════════════════════ */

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
export function suggestCommand(registryType: string, identifier: string): string {
  if (registryType === "npm") return `npx -y ${identifier}`;
  if (registryType === "pypi") return `uvx ${identifier}`;
  return identifier;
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
 * legion 的 `McpTransport` 只有 `stdio | http | inprocess`，**没有 SSE**。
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
    return {
      ok: true,
      extra: null,
      draft: {
        short: fullName ? shortNameFromRegistry(fullName) : "",
        displayName: title,
        kind: "stdio",
        url: "",
        cmdLine: suggestCommand(rt, ident),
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
