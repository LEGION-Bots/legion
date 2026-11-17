/**
 * ⭐ 账户域的**纯逻辑**（无 runes、无 DOM、无 IPC）—— 可 vitest。
 *
 * ## 分层（AGENTS.md §1.4）
 *
 * | 层 | 在哪 |
 * |---|---|
 * | 类型 + 状态推导 | **本文件**（纯函数） |
 * | 接线到界面 | `account/store.svelte.ts` |
 * | 渲染 | `App.svelte` 的 `Sidebar.Footer` 账户条目 / `SettingsPanel` 的 account 节 |
 *
 * ## ⭐ 一条纪律：**存事实，不存状态**
 *
 * {@link AccountInfo} 里**没有** `isLow` / `isSignedIn` 之外的任何"结论"字段 ——
 * 「额度告急」是从 `usedThisMonth / monthlyQuota` **推**出来的（{@link quotaLevel}）。
 *
 * 判据（AGENTS.md「能推导的别存」）：存了就有两份真相要对账，
 * 而阈值将来一定会调（0.9？0.95？按余额能跑多久？）—— 调的时候得改两处。
 */

/**
 * 账户信息 —— **界面和 agent tool 共用这一份形状**。
 *
 * ⚠️ 字段全是 `| null`：未登录、或数据源还没接上时，**如实说"没有"**，
 * 不要用 0 冒充（`0 积分` 和 `不知道多少积分` 是两件事）。
 */
export type AccountInfo = {
  /** 登录状态 —— 唯一能区分"三态"的根本事实 */
  signedIn: boolean;
  /** 显示名（未登录 = null） */
  name: string | null;
  /**
   * 邮箱。
   *
   * ⚠️ **界面显示用；agent tool 不给这个字段**（隐私 —— agent 用不上它，
   * 给了只会出现在它写给用户的话里）。
   */
  email: string | null;
  /** 登录方式（GitHub / 邮箱 …），界面显示用 */
  provider: string | null;
  /** 积分余额 */
  balance: number | null;
  /** 今日已用积分 */
  usedToday: number | null;
  /** 本月已用积分 */
  usedThisMonth: number | null;
  /** 本月额度上限（null = 无限 / 未知） */
  monthlyQuota: number | null;
  /** 已登录设备数（详情列表不在这里 —— 那是另一个界面的事） */
  deviceCount: number | null;
};

/** 三态（**推导出来的**，不是存的） */
export type QuotaLevel =
  /** 未登录，或数据没接上 ⇒ 什么都别显示 */
  | "unknown"
  /** 正常 */
  | "ok"
  /** 快用完（比例到阈值） */
  | "low"
  /** 已用完（余额 <= 0，或本月用光） */
  | "out";

/**
 * 告急阈值。
 *
 * ⚠️ 这是**展示用的**判据，不是业务规则 —— 真正的拦截在服务端
 * （用完了平台会拦，不靠界面变个颜色）。
 */
export const QUOTA_LOW_RATIO = 0.9;

/**
 * 本月额度用了多少（0~1）。没有额度信息时返回 `null`（**不是 0**）。
 */
export function quotaRatio(a: AccountInfo): number | null {
  if (a.usedThisMonth === null || a.monthlyQuota === null || a.monthlyQuota <= 0) {
    return null;
  }
  const r = a.usedThisMonth / a.monthlyQuota;
  // 超额时不让进度条超过 100%（数据异常也不该画出界）
  return Math.max(0, Math.min(1, r));
}

/**
 * 三态判定 —— **界面和 tool 描述都读这一个函数**，别各写一份。
 */
export function quotaLevel(a: AccountInfo): QuotaLevel {
  if (!a.signedIn) return "unknown";

  // 余额已经没了
  if (a.balance !== null && a.balance <= 0) return "out";

  const r = quotaRatio(a);
  if (r === null) return "unknown";
  if (r >= 1) return "out";
  if (r >= QUOTA_LOW_RATIO) return "low";
  return "ok";
}

/**
 * 现在该不该为了额度去打扰用户（侧栏数字变色 + 浮层里一句话）。
 *
 * ⚠️ **"打扰"和"显示"是两件事**：`unknown` 时什么都不做（不是显示 0）。
 */
export function shouldWarnQuota(a: AccountInfo): boolean {
  const lv = quotaLevel(a);
  return lv === "low" || lv === "out";
}

/** 千分位（`12480` → `12,480`）。空值给占位符而不是 0。 */
export function formatCredits(n: number | null, empty = "—"): string {
  if (n === null) return empty;
  return n.toLocaleString("en-US");
}

/**
 * 「这个数是多久以前读到的」—— 喂给界面用来**标注旧值**（#618）。
 *
 * ## 为什么需要它
 *
 * 余额是全应用**最容易过期**的数据（对话一轮轮在烧），而上游拉取必然有
 * 缓存 / 失败 / 间隔。「显示一个数」和「这个数还作数吗」是两件事 ——
 * 不给时间戳的话，界面上 5 分钟前的余额和刚刚拉到的余额**长得一模一样**，
 * 用户没法判断能不能信。
 *
 * ## 为什么返回语义结构而不是拼好的字符串
 *
 * 文案要走 `t()`（双语文案在这里，翻译在 `i18n/messages/`）。
 * 这个函数只负责**分档**，措辞交给调用方 —— 它保持纯函数、可单测。
 *
 * @param elapsedMs 距今毫秒（负数 / NaN 当 `null` 处理：时钟回拨不是「刚刚」）
 */
export type AgeBucket =
  | { kind: "justNow" }
  | { kind: "minutes"; n: number }
  | { kind: "hours"; n: number }
  | { kind: "days"; n: number };

export function ageBucket(elapsedMs: number | null): AgeBucket | null {
  if (elapsedMs === null || !Number.isFinite(elapsedMs) || elapsedMs < 0) return null;
  const min = Math.floor(elapsedMs / 60_000);
  if (min < 1) return { kind: "justNow" };
  if (min < 60) return { kind: "minutes", n: min };
  const hr = Math.floor(min / 60);
  if (hr < 24) return { kind: "hours", n: hr };
  return { kind: "days", n: Math.floor(hr / 24) };
}

/**
 * 一次 LLM 调用返回 401 的**真正原因**（#621）。
 *
 * 形状跟着 Rust 侧 `legion_core::domain::account::LlmAuthIssue` 走
 * （`#[serde(tag = "kind", rename_all = "snake_case")]`）。
 * ⚠️ 改这里必须同步改那边 —— 两边漂移的表现是「界面上少一个分支」，
 * 而 TypeScript 的穷尽检查**拦不住**跨语言的不同步。
 */
export type LlmAuthIssue =
  | { kind: "quota_exhausted"; balance: number }
  | { kind: "mirror_lagging"; remain_quota: number }
  | { kind: "key_invalid" }
  | { kind: "unknown"; why: string };

/**
 * 这个 401 该**由谁动手** —— 界面据此决定给哪个按钮。
 *
 * ## 为什么单独抽出来（不是直接在界面里 switch）
 *
 * 因为这条判据**反复出现过误判**：New API 把「余额不足」报成
 * `Invalid token`，用户看到就去重新登录 —— 而 dgc 的 key 永不更换，
 * 重登拿回同一把，还是 401 ⇒ **死循环**。
 *
 * ⇒ 判据落在一个纯函数里，能被单测锁住，而不是散在模板的 if 里。
 *
 * | 返回 | 意思 | 界面给什么 |
 * |---|---|---|
 * | `topUp` | 没钱了 | 「去充值」 |
 * | `wait` | 刚充值、网关未同步 | 「稍后重试」（**不要**给重登） |
 * | `relogin` | key 真坏了 | 「重新登录」 |
 * | `inspect` | 诊断不出来 | 什么都不给（别瞎引导） |
 *
 * ⚠️ `topUp` 和 `wait` **绝不能**变成 `relogin` —— 那是死循环的入口。
 */
export type LlmAuthAction = "topUp" | "wait" | "relogin" | "inspect";

export function llmAuthAction(issue: LlmAuthIssue): LlmAuthAction {
  switch (issue.kind) {
    case "quota_exhausted":
      return "topUp";
    case "mirror_lagging":
      return "wait";
    case "key_invalid":
      return "relogin";
    case "unknown":
      return "inspect";
  }
}

/** 未登录时的占位账户（不编造任何数字） */
export const SIGNED_OUT: AccountInfo = {
  signedIn: false,
  name: null,
  email: null,
  provider: null,
  balance: null,
  usedToday: null,
  usedThisMonth: null,
  monthlyQuota: null,
  deviceCount: null,
};

/**
 * ⭐ **给 agent 看的那一份**（`legion_account` 的返回）。
 *
 * 判据：**agent 拿不到的就是它用不上的** ——
 * 邮箱、设备列表都不给（隐私，且 agent 无法据此做任何可靠判断）。
 * 余额信息给，是因为 agent 需要能**如实告诉用户**「快用完了」。
 */
export function forAgent(a: AccountInfo) {
  return {
    signedIn: a.signedIn,
    name: a.name,
    balance: a.balance,
    usedToday: a.usedToday,
    usedThisMonth: a.usedThisMonth,
    monthlyQuota: a.monthlyQuota,
    quotaLevel: quotaLevel(a),
  };
}
