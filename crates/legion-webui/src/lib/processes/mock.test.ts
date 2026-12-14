/**
 * `lib/processes/mock.ts` 里 `listWatchdogs` 的单测。
 *
 * ## 为什么值得单独一组（快通道的「只点亮自己头像」）
 *
 * avatar 环走的是 `agent: null` 全量 + 前端按 agent 归属过滤，那条判据在
 * `phase.test.ts`。但快通道面板（npm run dev、无 Rust）里 `processesMockHandlers`
 * 是假后端：它若不像真后端 `list_rows_inner` 那样按 agent 过滤，就会出现
 * 「打开 adai 的面板却看见 t2 的看门狗」—— 快通道里人肉验的跟真机不一致。
 *
 * 两条夹具分属 adai / t2，正是为了这组能验「按归属切开」。
 */

import { beforeEach, describe, expect, it } from "vitest";
import { processesMockHandlers, resetProcessesMock } from "./mock";

beforeEach(() => resetProcessesMock());

describe("mock listWatchdogs —— agent 归属过滤（对齐真后端 list_rows_inner）", () => {
  it("agent 为空（全量）⇒ 两条都给，分属 adai / t2", () => {
    const all = processesMockHandlers.listWatchdogs({ agent: null });
    expect(all).toHaveLength(2);
    expect(new Set(all.map((w) => w.agent))).toEqual(new Set(["adai", "t2"]));
    // 省略 agent 参数同义
    expect(processesMockHandlers.listWatchdogs({})).toHaveLength(2);
  });

  it("指定 agent ⇒ 只给这个人的，不串给 adai/t2 之外或另一个人", () => {
    const t2 = processesMockHandlers.listWatchdogs({ agent: "t2" });
    expect(t2).toHaveLength(1);
    expect(t2[0].agent).toBe("t2");

    const adai = processesMockHandlers.listWatchdogs({ agent: "adai" });
    expect(adai).toHaveLength(1);
    expect(adai[0].agent).toBe("adai");
  });

  it("没人认领的 agent ⇒ 空表，不误亮", () => {
    expect(processesMockHandlers.listWatchdogs({ agent: "nobody" })).toEqual([]);
  });

  it("⚠️ 负向对照的锚：停掉一条后全量只剩一条", () => {
    const before = processesMockHandlers.listWatchdogs({ agent: null });
    processesMockHandlers.stopWatchdog({ tag: before[0].tag });
    expect(processesMockHandlers.listWatchdogs({ agent: null })).toHaveLength(1);
  });
});
