import { describe, expect, it } from "vitest";
import wire from "../../../../../contracts/agent-event-wire.json";
import type { AgentStreamEvent, IterEndReason } from "$lib/ipc";

/**
 * agent 事件的**线格式防漂移测试**。
 *
 * # 它守什么
 *
 * 守「前端 TS 联合类型」和 `contracts/agent-event-wire.json` 一致。
 * Rust 那边（`crates/legion-core/tests/agent_event_contract.rs`）读**同一个文件**。
 *
 * ## ⚠️ 为什么需要它（2026-10-26 真踩过）
 *
 * Rust 侧 serde 出的是 `toolCall`，前端契约写的是 `tool_call`。
 * **两边各自都自洽、各自测试都绿，但对不上。**
 * 一直没暴露是因为 legion 一个工具都没有 ⇒ 那两个事件从来不发。
 * 工具一接上就是「工具块静默不显示」，还不报错。
 *
 * ⇒ 判据：**跨语言的形状，「两边各自自洽」不等于「两边对得上」。**
 *    必须有一个**两边都读的同一份文件**。
 *
 * ## 这套检查怎么工作
 *
 * 1. `ALL_TYPES` 用 `Record<AgentStreamEvent["type"], true>`
 *    ⇒ 联合类型**新增/删除**变体时，TS 编译期就报缺字段/多字段（穷尽性检查）。
 * 2. 再拿它和共享 JSON 的 `types` 比
 *    ⇒ JSON 改了而 TS 没改（或反过来）时，运行期报错。
 *
 * 两条都过 = 三方对齐：Rust 序列化 ↔ JSON ↔ TS 联合类型。
 */
describe("agent 事件线格式（与 contracts/agent-event-wire.json 对齐）", () => {
  /**
   * ⚠️ 这里必须**穷举**联合类型的所有 `type`。
   * 少一个 / 多一个 → TS 编译失败（`Record` 要求键完全覆盖）。
   * 这就是「用类型挡住错误，不靠记得」。
   */
  const ALL_TYPES: Record<AgentStreamEvent["type"], true> = {
    turnStart: true,
    iterStart: true,
    delta: true,
    thinkingDelta: true,
    toolCall: true,
    toolResult: true,
    iterDone: true,
    done: true,
    error: true,
  };

  it("⭐ 联合类型的 type 集合 == 共享契约（新增变体必须两边一起改）", () => {
    const fromTs = Object.keys(ALL_TYPES).sort();
    const fromWire = [...(wire as { types: string[] }).types].sort();
    expect(fromTs).toEqual(fromWire);
  });

  it("⭐ 每个样本的 type 字段 == 它自己的键名（防止抄错）", () => {
    const samples = (wire as { samples: Record<string, { type: string }> }).samples;
    for (const [key, sample] of Object.entries(samples)) {
      expect(sample.type, `样本 ${key} 的 type 字段和键名不一致`).toBe(key);
    }
  });

  it("样本的键集合 == types 列表（不能有只声明不举例的变体）", () => {
    const w = wire as { types: string[]; samples: Record<string, unknown> };
    expect(Object.keys(w.samples).sort()).toEqual([...w.types].sort());
  });

  /**
   * ⭐ 字段名对齐。
   *
   * 手写期望值而不是「从类型里算」—— 因为类型算不出「线格式字段名」。
   * 这个清单的作用是：一旦有人改了 JSON 里的字段名，这里会红，
   * 逼他同步改 TS 的 interface（那边没有运行期反射，只能靠这份清单兜）。
   */
  it("⭐ 每个变体的线格式字段名（camelCase）", () => {
    const samples = (wire as { samples: Record<string, Record<string, unknown>> }).samples;
    const expectedFields: Record<string, string[]> = {
      turnStart: ["type", "turnId"],
      iterStart: ["type", "turnId", "iter"],
      delta: ["type", "turnId", "iter", "text"],
      thinkingDelta: ["type", "turnId", "iter", "text"],
      toolCall: ["type", "turnId", "iter", "callId", "name", "args"],
      toolResult: [
        "type",
        "turnId",
        "iter",
        "callId",
        "name",
        "result",
        "ok",
        "elapsedMs",
        "detail",
      ],
      iterDone: ["type", "turnId", "iter", "hasMessage", "endReason"],
      // ⚠️ `lastFinish` 是**可选**的（只在这轮被截断/被拦截时才有），
      //    但样本里故意给上 —— 因为「可选字段」最容易被漏掉，样本带一个
      //    才能真正验到这条线路上它存在。
      done: ["type", "turnId", "elapsedMs", "lastFinish", "usage"],
      error: ["type", "turnId", "detail"],
    };

    for (const [name, want] of Object.entries(expectedFields)) {
      const got = Object.keys(samples[name]).sort();
      expect(got, `变体 ${name} 的字段名和期望不一致`).toEqual([...want].sort());
    }
  });

  it("IterEndReason 的取值和前端联合类型一致", () => {
    // 这三档必须和 `IterEndReason` 联合类型一致。
    // `Record<IterEndReason, true>` 保证「少写一个就编译失败」。
    const fromTs: Record<IterEndReason, true> = {
      aborted: true,
      max_iterations: true,
      failed: true,
    };
    expect(Object.keys(fromTs).sort()).toEqual([
      "aborted",
      "failed",
      "max_iterations",
    ]);
  });
});
