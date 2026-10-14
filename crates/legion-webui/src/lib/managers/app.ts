/**
 * **App manager** —— 管 legion 应用本身（前端 + 配置）。
 *
 * ## 它是"管家工作台工具面"的第一个 manager（D8）
 *
 * 心智模型：**管家的工位 = 操作系统的"运维后台"**。
 * 每个 manager 管一类资源，各自暴露一组能力。
 *
 * ## 能力分档（D8：管理拆两半）
 *
 * - **运维档** → 开放给管家（看状态、改配置、启停）
 * - **分配档** → 留人类（改授权表、装新东西）—— ⚠️ 这个 manager 现在**没有**分配档能力
 *
 * ## 现状：骨架
 *
 * 只有 `getVersion` 一项真能力（煊：这个是基础能力，先带上）。
 * 其余等真做平台功能时再加 —— 别发明用不上的能力。
 */

/** 应用信息 */
export type AppInfo = {
  /** 版本号，如 `0.1.0` */
  version: string;
  /** 运行形态（webui / tauri）—— 骨架期先只有这两个 */
  runtime: "webui" | "tauri";
};

export type AppManager = {
  /** 取应用信息。**这是这个 manager 现在唯一真有的能力。** */
  getVersion: () => Promise<string>;
};

export function createAppManager(deps: {
  /** 版本号来自哪 —— 骨架期由调用方注入（将来走 Rust `app.getVersion`） */
  version: () => Promise<string>;
  runtime: "webui" | "tauri";
}): AppManager {
  return {
    getVersion: deps.version,
  };
}
