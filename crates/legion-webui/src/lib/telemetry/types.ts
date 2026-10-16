/**
 * 埋点**契约** —— 前端能发什么事件、事件长什么形状。
 *
 * ## 为什么先定接口，不直接引 SDK
 *
 * 同 `lib/ipc/` 的手法：**先定契约**，实现（aptabase SDK）最后接。
 * ⇒ 现在没有 ten 的 App-Key 也能跑通、能单测（见 `transport.ts` 的内存实现）。
 * ⇒ 将来换 SDK 只换 transport，**这一层不动**。
 *
 * ## ⚠️ 红线（`docs/telemetry.md` §2）
 *
 * **只报元数据，不报用户内容** ——
 * 聊天内容、文件路径、工具参数原文、错误栈一律不进 `props`。
 *
 * ⚠️ 值类型**只有三种**（aptabase 的限制，逐字来自源码）：
 * `string | number | boolean` —— **不能嵌套对象 / 数组**。
 */

/** 事件属性 —— 收窄到 aptabase 认的三种（超了 SDK 会丢/报错） */
export type Props = Record<string, string | number | boolean>;

/** 一条埋点事件（= 上报 body 里的元素形状，见 telemetry.md §4.1） */
export type TelemetryEvent = {
  /** 事件名，`动词_对象` 全小写下划线（如 `workbench_opened`） */
  name: string;
  props: Props;
};

/**
 * **投递方式**（适配器）—— 唯一的可替换点。
 *
 * - `memoryTransport()` —— 测试 / 开发（收进数组，可断言）
 * - 将来：aptabase 的 `trackEvent(name, props)` 包一层
 *
 * ⚠️ 契约是**同步返回 void**：投递失败**不抛**（埋点不该拖垮业务），
 * 丢不丢由 transport 自己决定（② 可丢，① 不可丢 —— 见 telemetry.md §6.2）。
 */
export type Transport = (e: TelemetryEvent) => void;

/** 内存投递 —— 测试用（确定性：能断言收到了什么，不依赖网络） */
export function memoryTransport(sink: TelemetryEvent[] = []) {
  const send: Transport = (e) => sink.push(e);
  return { transport: send, sent: sink };
}
