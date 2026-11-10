/**
 * **订阅源的占位数据** —— 等 P2 的 `~/.legion/registries.toml` 接上就删。
 *
 * ## ⚠️ 为什么单独一个文件
 *
 * 里面是**假数据**（源的名字、上次拉取时间、错误原因），不是 UI 文案。
 * 跟 `mock-installed.ts` / `lib/todo/mock.ts` 同性质 ⇒ 登记进
 * `scripts/check-i18n.mjs` 的 `EXEMPT_FILES`。
 *
 * 放在 `.svelte` 里就没法豁免（组件里其余文案是真 UI），
 * 而且数据混在模板里会让人误以为是文案。
 *
 * ## 形状对齐 P2 的 `Registry`
 *
 * P2 正在做 `crates/legion-core/src/registries.rs`，字段是
 * `id` / `name` / `url` / `enabled` / `secretRef` / `lastFetchedAt` / `lastError`。
 * 这里用 `ok` + `at` + `reason` 是为了让界面好画；
 * 接真数据时在 store 里做一次映射，**组件不用改**。
 */

export interface SourceRow {
  id: string;
  name: string;
  /** 内置源没有 URL */
  url: string | null;
  builtin: boolean;
  count: number;
  /** 最近一次拉取成功了吗 */
  ok: boolean;
  /** 成功时是「多久之前」；失败时是**上次成功**的时间 */
  at: string;
  /** 失败原因（`ok: true` 时没有） */
  reason?: string;
}

/**
 * 三行覆盖三种「可信度 × 拿数据方式」：
 * 内置（随版本）/ 公开 registry（网络）/ 内网（要凭据 + 会失败）。
 */
export const FAKE_SOURCES: SourceRow[] = [
  {
    id: "builtin",
    name: "内置精选",
    url: null,
    builtin: true,
    count: 7,
    ok: true,
    at: "随版本",
  },
  {
    id: "official",
    name: "官方 MCP Registry",
    url: "https://registry.modelcontextprotocol.io/v0",
    builtin: false,
    count: 5,
    ok: true,
    at: "3 分钟前",
  },
  {
    id: "corp",
    name: "MyCompany 内网",
    url: "https://mcp-gateway.corp.internal/v0",
    builtin: false,
    count: 4,
    ok: false,
    at: "昨天 18:20",
    reason: "401 未授权",
  },
];

/**
 * 来源 id → 显示名。
 *
 * ⚠️ 这是**数据**（哪个 registry 叫什么），不是 UI 文案 ——
 * 所以放这个文件（已登记 i18n 豁免），不放组件里。
 * 未知 id 原样显示：自定义源的名字就是它自己起的 id。
 */
export const SOURCE_LABELS: Record<string, string> = {
  builtin: "内置精选",
  official: "官方 Registry",
};
