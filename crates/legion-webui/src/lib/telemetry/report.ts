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
 *
 * ## ⚠️ 时间戳**不在这里补** —— 用协议层那个（2026-10-16 煊拍）
 *
 * aptabase 的协议 body 顶层**自带 `timestamp`**（ISO / RFC3339，SDK 在发送时盖），
 * 我们**不再重复存一个自己的**（原有一个数字 `at`，已撤）。
 *
 * **判据（煊）：ISO 本身就是准确的** —— 它是标准格式、精度到毫秒，
 * 「不如人类直观」**是展示问题，不是存储问题**。
 *
 * ⇒ 规矩：**存储用标准格式，人类可读在【渲染时】转**（后端展示是后端的事，前端展示是前端的事）。
 * ⚠️ 别把"人类可读的文本"当数据存 —— 那是把展示层的东西漏进存储层。
 * （同 `app.css` 的 token、i18n 的 key：**内部语义与对外呈现分开**。）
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
  /**
   * OS 名（`windows` / `macos` / `linux`）。
   *
   * ⭐ 来自壳开的原语 `osInfo`（issue #2）—— SDK 的 `systemProps` 里**没有**它
   * （JS SDK 在浏览器/Tauri 里不发 UA，见 `docs/telemetry.md` §4.1）。
   *
   * ⚠️ **兜底值是 `"unknown"`，不是省略这个字段**：
   * 缺字段和「知道了但值是 unknown」在分析时含义不同 ——
   * 前者是**我们漏采**，后者是**确实拿不到**。埋点里这两种必须能区分。
   */
  os: string;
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
  const { transport, storage, appVersion, os } = deps;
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
        // ⚠️⚠️ **`...props` 必须在前面**（issue #66）
        //
        // 原先它展开在**最后** ⇒ 后写的赢 ⇒ 调用点传 `install_id` / `os`
        // 就能覆盖掉环境事实。实测（#66）三个字段全能被覆盖：
        //
        //   report("evil", { os: "伪造OS", install_id: "伪造id" })
        //   → {"install_id":"伪造id","app_version":"伪造版本","os":"伪造OS"}
        //
        // `install_id` 是后台算 DAU / 留存 / 漏斗分组的**唯一锚点**
        // （docs/telemetry.md §4.1），被污染 = 当天留存数据作废，
        // **而且埋点数据是一次性的，发现时补不回来**。
        //
        // ⇒ 这是**结构性保证**，不是靠「记得别传」的约定：
        //   环境字段写在后面，永远赢。（AGENTS.md：结构性保证 > 纪律）
        ...props,
        install_id: installId, // ⭐ 每个事件都带（后台分组的锚点）
        app_version: appVersion,
        // OS 维度（issue #2）—— SDK 的 systemProps 里没有，只能我们自己带
        os,
        // ⚠️ 时间戳不在这里 —— 协议层（aptabase body 顶层）自带（见文件头）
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
