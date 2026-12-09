/**
 * 品牌过场的停留时长（煊 2026-12-09：先定 5s，快通道验收后改 3s）。
 *
 * ⭐ 一处定义，两处消费：`Root.svelte`（启动已登录路径）和 `LoginPage.svelte`（登录动作路径）
 * 都要靠它把门关满这么久。写两份迟早 drift —— 曾经就是把 5s 改 3s 时漏改一处的活。
 *
 * 登录 IPC 本身要 2-5s，那段耗时算在停留里（登录动作路径取 `max(实际耗时, 本值)`）。
 */
export const BRAND_HOLD_MS = 3000;

/**
 * 品牌门的**状态转移**（纯函数，供 `Root.svelte` 的 effect 调用 + 单测钉死）。
 *
 * 门开 = `signedIn && brandGateDone`。这个函数回答：「给定此刻的观测，门/过场该怎么变」。
 * 抽成纯函数是因为登出再登录那个 bug（brandGateDone 残留 true 导致二次登录过场被打断）
 * 光靠读 effect 推演容易漏 —— 状态机要有可枚举、可复现的判据。
 */
export type BrandGateInput = {
  /** auth.authState 读盘完成没有 */
  ready: boolean;
  /** 磁盘里有没有凭证（异步快照） */
  signedIn: boolean;
  /** 过场是否已在演（登录动作 submit 或本 effect 置位）；调用方 untrack 读 */
  branding: boolean;
  /** 当前门状态 */
  brandGateDone: boolean;
};

export type BrandGateOutput = {
  /** 新的门状态 */
  brandGateDone: boolean;
  /** 是否要开始演启动过场（effect 据此置 branding + 起 3s timer） */
  startSplash: boolean;
};

export function nextBrandGate(i: BrandGateInput): BrandGateOutput {
  // 还没读盘：什么都别做（signedIn 初值 false 是安全默认，不代表真的没登录）
  if (!i.ready) return { brandGateDone: i.brandGateDone, startSplash: false };
  // 未登录 / 已登出：门必须关 —— 否则下次登录时门残留 true，过场会被提前放行。
  if (!i.signedIn) return { brandGateDone: false, startSplash: false };
  // 门已开：幂等，不重演
  if (i.brandGateDone) return { brandGateDone: true, startSplash: false };
  // 登录动作正在演过场（submit 置了 branding）：不重复演，等 submit 自己放行
  if (i.branding) return { brandGateDone: false, startSplash: false };
  // 启动已登录：证据齐了（ready + signedIn + 门没开 + 没人演），演一次
  return { brandGateDone: false, startSplash: true };
}
