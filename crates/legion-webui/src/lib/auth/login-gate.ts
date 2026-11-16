/**
 * **登录门开关** —— 决定 `main.ts` 挂 `Root`（登录门）还是 `App`（主界面）。
 *
 * ## 为什么单独成一个文件
 *
 * 这段逻辑守的是一条**安全性质**：
 *
 * > **release 构建里，没有任何办法跳过登录。**
 *
 * 那不是「界面好不好看」的问题。它写错一次，就等于给所有装了 release 包的人
 * 开了一个后门（`?skip-login=1` 直达主界面），而且**肉眼看代码看不出来**
 * —— 因为它在 dev 下工作得完全正常。
 *
 * ⇒ 抽成纯函数 + 可注入 `isDev`，让它**能被测试盯住**。
 *
 * ## 规则（按优先级，别在别处再写一遍）
 *
 * | 构建 | URL | 挂哪个 |
 * |---|---|---|
 * | 任意 | `?login=1` | 登录门（**幂等**，旧链接仍然有效）|
 * | release | `?skip-login=1` | **登录门**（参数被忽略）|
 * | dev | `?skip-login=1` | 主界面（逃生阀：验收/调试用）|
 * | 其它 | —— | 登录门 |
 */

/**
 * 这个 URL 要不要挂登录门。
 *
 * @param search `window.location.search`（形如 `"?login=1"`）
 * @param isDev  `true` = dev 构建。**必须由 Rust 的 `buildInfo` 给出**，
 *               不许用 `import.meta.env.DEV`（见 `contract.ts::buildInfo`）。
 * @returns `true` = 挂 `Root`（登录门）
 *
 * ⚠️ `isDev === null`（`buildInfo` 读失败）时**按 release 处理**。
 * 这是刻意的安全默认：宁可多要一次登录，也不要把没登录的人放进主界面。
 */
export function shouldMountLoginGate(
  search: string,
  isDev: boolean | null,
): boolean {
  const params = new URLSearchParams(search);

  // ① 显式要求进登录门 —— 无条件（也兼容翻转前的旧链接）
  if (params.has("login")) return true;

  // ② 想跳过 —— 只有 dev 认这个参数
  if (params.has("skip-login") && isDev === true) return false;

  // ③ 默认（含 release / isDev 未知）：挂登录门
  return true;
}
