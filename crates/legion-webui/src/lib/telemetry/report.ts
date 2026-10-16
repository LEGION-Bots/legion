/**
 * **统一出口** `report(name, props)` —— 全应用**只有这一个地方**发埋点。
 *
 * ## 为什么要有统一出口
 *
 * 不统一的话，每个调用点都要自己补 `install_id`、自己记得红线
 * ⇒ **漏一个是常态**（同 D13 说的"每个调用点都要补检查"）。
 * 收敛到一处之后，公共字段和红线**只在这里管一次**。
 *
 * ## 它做三件事
 *
 * 1. 自动补 `install_id`（分组锚点，见 install-id.ts）
 * 2. `once` —— "只报一次"的事件（`first_run` 这类）靠本地标记去重
 * 3. **投递失败不抛** —— 埋点坏了不该拖垮应用
 */

import { getInstallId, ONCE_KEY_PREFIX, type IdStorage } from "./install-id";
import type { Props, TelemetryEvent, Transport } from "./types";

export type ReporterDeps = {
  /** 投递方式（测试传内存版，真环境传 SDK） */
  transport: Transport;
  /** 本地存储（install id + once 标记） */
  storage: IdStorage;
  /** 应用版本（塞进每个事件，便于按版本切分数据） */
  appVersion: string;
  /** 时间戳来源（注入 ⇒ 测试确定性） */
  now?: () => number;
};

export type ReportOptions = {
  /**
   * **只报一次**的标记键（如 `"first_run"`）。
   * 已报过则**静默跳过**（不是错误 —— 这是它该有的行为）。
   */
  once?: string;
};

export type Reporter = {
  /** 发一个事件。`props` 里**不要**自己塞 `install_id`（这里会补） */
  report: (name: string, props?: Props, opts?: ReportOptions) => void;
  /** 只读：当前 install id（调试 / 断言用） */
  installId: () => string;
};

export function createReporter(deps: ReporterDeps): Reporter {
  const { transport, storage, appVersion } = deps;
  const now = deps.now ?? (() => Date.now());
  const installId = getInstallId(storage);

  function report(name: string, props: Props = {}, opts: ReportOptions = {}): void {
    // 「只报一次」：已经报过就静默跳过（标记落盘 ⇒ 重启也不重报）
    if (opts.once) {
      const key = ONCE_KEY_PREFIX + opts.once;
      if (storage.get(key)) return;
      storage.set(key, "1");
    }

    const event: TelemetryEvent = {
      name,
      props: {
        install_id: installId, // ⭐ 每个事件都带（后台分组的锚点）
        app_version: appVersion,
        at: now(),
        ...props,
      },
    };

    try {
      transport(event);
    } catch {
      // ⚠️ 故意吞掉：埋点失败**不该**中断业务（② 可丢，见 telemetry.md §6.2）
    }
  }

  return { report, installId: () => installId };
}

/** 极简内存存储（测试 / SSR 兜底） */
export function memoryStorage(init: Record<string, string> = {}) {
  const map = new Map(Object.entries(init));
  return {
    get: (k: string) => map.get(k) ?? null,
    set: (k: string, v: string) => void map.set(k, v),
  };
}
