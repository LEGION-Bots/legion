/**
 * 埋点环境（版本 / OS）—— **纯逻辑，不碰 IPC**
 *
 * ## 为什么单独一个文件（同 `lib/ipc/naming.ts` 的手法）
 *
 * `index.ts` 里要 `import { ipc }`，而 `ipc` 的链条上挂着
 * `tauri-adapter.ts` —— 它 `import "@tauri-apps/api"`，**在 vitest 里跑不起来**。
 *
 * 所以凡是「能纯函数表达」的判断都搬到这儿：这文件只有类型和一个纯函数，
 * 零依赖 ⇒ 能覆盖全部失败组合（快、确定）。
 *
 * > 判据同 `naming.ts`：**判断逻辑和 IO 分开，才能各自被验。**
 */

/** 埋点需要的环境信息 —— 都从壳的原语拿（issue #2）。 */
export type TelemetryEnv = {
  appVersion: string;
  os: string;
};

/**
 * 版本降级值。
 *
 * ⚠️ 降级回 `0.0.0-dev` 是**故意的**：它一眼就能认出「这条数据环境不全」，
 * 比伪造一个像真版本号的占位值好（那种会被当成真数据混进分析）。
 */
export const FALLBACK_VERSION = "0.0.0-dev";

/**
 * OS 拿不到时的值。
 *
 * ⚠️ **不用空串、不省字段**：埋点里「没采集到」（字段缺失）和
 * 「采集了但确实是未知」（`unknown`）**含义不同**，必须能区分。
 */
export const FALLBACK_OS = "unknown";

/**
 * **纯函数**：从两个 `allSettled` 结果里挑出环境值。
 *
 * 两个输入互不依赖 ⇒ **一个失败不连累另一个**
 * （版本拿不到不代表 OS 拿不到）。
 *
 * ## 为什么这里要自己再验一遍类型
 *
 * 跨语言字段名是「**静默丢数据**」的经典位置：
 * Rust 那边漏了 `#[serde(rename_all = "camelCase")]` ⇒ 拿到 `os_name`，
 * 而这里读 `osName` ⇒ `undefined`，**TS 编译期完全看不出来**（契约是手写的）。
 *
 * 防线有两道：
 * 1. Rust 侧 `platform::tests::serializes_to_camel_case`（钉住真实 JSON 键名）
 * 2. 这里（拿不到就降级成 `unknown`，而不是把 `undefined` 塞进 props）
 *
 * ⚠️ 若少了第 2 道：`os: undefined` 在 JSON 序列化时**字段整个消失**，
 * 分析里就成了「没采集」而不是「采集错了」—— 查都不知道从哪查。
 */
export function pickTelemetryEnv(
  version: PromiseSettledResult<string>,
  platform: PromiseSettledResult<{ osName?: unknown } | null | undefined>,
): TelemetryEnv {
  const rawOs = platform.status === "fulfilled" ? platform.value?.osName : undefined;

  return {
    appVersion:
      version.status === "fulfilled" && typeof version.value === "string" && version.value
        ? version.value
        : FALLBACK_VERSION,
    os: typeof rawOs === "string" && rawOs.length > 0 ? rawOs : FALLBACK_OS,
  };
}
