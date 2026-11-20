/**
 * ⭐ **中断闸的判据**（issue #739）
 *
 * 这一组是**纯函数**的用例：不碰 DOM、不碰时钟、不 mock 任何东西 ——
 * `now` 全是显式传进去的。判据（`now - armedAt <= ABORT_GATE_MS`）错一位，
 * 结果就是「第一下就中断」或「按两下没反应」，两种都很难靠手点发现。
 */

import { describe, it, expect, beforeEach } from "vitest";
/*
 * ⚠️ 本仓库没装 `@types/node`（项目既有取舍，同 `markdown/bubble-css.test.ts`）。
 * 运行时存在，只是 tsc 不认识 `node:` 模块。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"
import { fileURLToPath } from "node:url";
import { ABORT_GATE_MS, IDLE_GATE, gateTrigger } from "./abort-gate";
import {
  abortGateArmed,
  abortGateArmSeq,
  gateMs,
  setAbortGateEnabled,
  triggerAbortGate,
} from "./abort-gate.svelte";

/** 读一个源文件（接线契约用） */
function readSrc(rel: string): string {
  return readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");
}
const readPaneSource = () => readSrc("../components/ChatPane.svelte");
const readMainSource = () => readSrc("../../main.ts");

describe("gateTrigger（纯函数）", () => {
  it("第一下只 arm，**不** fire", () => {
    const r = gateTrigger(IDLE_GATE, 1000, true);
    expect(r.outcome).toBe("armed");
    expect(r.state.armedAt).toBe(1000);
  });

  it("900ms 后第二下 ⇒ fire（用户说的「1s 内」）", () => {
    const a = gateTrigger(IDLE_GATE, 1000, true);
    const b = gateTrigger(a.state, 1900, true);
    expect(b.outcome).toBe("fired");
  });

  it("⭐ 正好 1000ms ⇒ fire（边界算在窗口内，不是外）", () => {
    const a = gateTrigger(IDLE_GATE, 1000, true);
    const b = gateTrigger(a.state, 1000 + ABORT_GATE_MS, true);
    expect(b.outcome).toBe("fired");
  });

  it("⭐ 1001ms ⇒ 只重新 arm，**不** fire", () => {
    // 负向：把纯函数里的 `<=` 改成 `<` 或把窗口放大，这条会红
    const a = gateTrigger(IDLE_GATE, 1000, true);
    const b = gateTrigger(a.state, 1000 + ABORT_GATE_MS + 1, true);
    expect(b.outcome).toBe("armed");
    expect(b.state.armedAt).toBe(2001);
  });

  it("超时重 arm 之后，窗口从**那一刻**重新算（不是从原来那下）", () => {
    const a = gateTrigger(IDLE_GATE, 1000, true); // arm @1000
    const b = gateTrigger(a.state, 5000, true); // 超时 ⇒ 重新 arm @5000
    expect(b.outcome).toBe("armed");
    const c = gateTrigger(b.state, 5900, true); // 900ms 后
    expect(c.outcome).toBe("fired");
  });

  it("fire 之后状态清空 —— 第三下是新的第一下", () => {
    const a = gateTrigger(IDLE_GATE, 1000, true);
    const b = gateTrigger(a.state, 1500, true);
    expect(b.outcome).toBe("fired");
    expect(b.state.armedAt).toBeNull();

    const c = gateTrigger(b.state, 1600, true);
    expect(c.outcome).toBe("armed"); // 不是又 fire 一次
  });

  it("三连点：arm → fire → arm（不会第二下和第三下都 fire）", () => {
    const t1 = gateTrigger(IDLE_GATE, 0, true);
    const t2 = gateTrigger(t1.state, 300, true);
    const t3 = gateTrigger(t2.state, 600, true);
    expect([t1.outcome, t2.outcome, t3.outcome]).toEqual(["armed", "fired", "armed"]);
  });

  it("enabled=false ⇒ ignored，且**清掉**已 arm 的窗口", () => {
    /*
     * 治这个残留：arm 之后流自己跑完了（streaming → false），
     * 下一轮开始时用户点一下 —— 落在上一轮 armedAt 的 1s 窗口里 ⇒ 直接 fire，
     * 第一下就把新一轮打断了，而用户以为在按第一下。
     */
    const a = gateTrigger(IDLE_GATE, 1000, true);
    const b = gateTrigger(a.state, 1500, false); // 没东西可停
    expect(b.outcome).toBe("ignored");
    expect(b.state.armedAt).toBeNull(); // ← 关键

    // 新一轮：第一次点击必须是 armed
    const c = gateTrigger(b.state, 1600, true);
    expect(c.outcome).toBe("armed");
  });

  it("enabled=false 时连按也不会 fire", () => {
    const a = gateTrigger(IDLE_GATE, 0, false);
    const b = gateTrigger(a.state, 100, false);
    expect([a.outcome, b.outcome]).toEqual(["ignored", "ignored"]);
  });

  it("时钟回退（now < armedAt）⇒ 判 fire，安全侧", () => {
    // 用户明确按了第二下，不能因为时钟怪就说「没反应」
    const a = gateTrigger(IDLE_GATE, 5000, true);
    const b = gateTrigger(a.state, 4000, true);
    expect(b.outcome).toBe("fired");
  });

  it("**不改入参**（纯函数）", () => {
    const s = { armedAt: 1000 };
    gateTrigger(s, 1500, true);
    expect(s.armedAt).toBe(1000); // 原对象没被动
  });

  it("ABORT_GATE_MS 是 1000（拍板值）", () => {
    expect(ABORT_GATE_MS).toBe(1000);
  });
});

/**
 * ⭐⭐ **模块级单例：鼠标和键盘必须共用同一份 state**
 *
 * 这是选「快捷键也加闸」逼出来的核心约束，也是这一组里最该有的一条：
 * 两个入口各持一份 state ⇒ 鼠标 arm + 键盘按 ⇒ 两边都以为自己是第一下 ⇒ **永不 fire**。
 *
 * ⚠️ 负向验证：把 `abort-gate.svelte.ts` 里的 `state` 从模块级挪进函数内部
 * （或让两个入口各 `createXxx()`），本组第二条会红。
 */
describe("单例：两个入口共用一份闸", () => {
  beforeEach(() => {
    // 每个用例从干净态开始（`setAbortGateEnabled(false)` 会清 armed）
    setAbortGateEnabled(false);
  });

  it("鼠标 arm（第 1 下）→ 键盘按（第 2 下）⇒ 真的 fire", () => {
    setAbortGateEnabled(true);

    const first = triggerAbortGate(1000); // 「鼠标」那一路
    expect(first).toBe("armed");

    const second = triggerAbortGate(1500); // 「键盘」那一路，同一个函数
    expect(second).toBe("fired");
  });

  it("键盘 arm → 鼠标确认，同样成立（顺序反过来）", () => {
    setAbortGateEnabled(true);
    expect(triggerAbortGate(2000)).toBe("armed");
    expect(triggerAbortGate(2900)).toBe("fired");
  });

  it("没 enabled 时不该 fire —— 也不该留下 armed", () => {
    setAbortGateEnabled(false);
    expect(triggerAbortGate(1000)).toBe("ignored");
    // 就算现在打开了，之前那次 ignored 不该被当成第一下
    setAbortGateEnabled(true);
    expect(triggerAbortGate(1100)).toBe("armed");
  });

  it("★ enabled 关掉再打开，会清掉残留的 armed", () => {
    setAbortGateEnabled(true);
    expect(triggerAbortGate(1000)).toBe("armed");

    setAbortGateEnabled(false); // 流结束了
    setAbortGateEnabled(true); // 下一轮开始

    // 落在上一轮 1s 窗口里（1100 - 1000 = 100ms）⇒ 如果不复位就会 fire
    expect(triggerAbortGate(1100)).toBe("armed");
  });

  it("abortGateArmed() 跟随状态（环该不该显示）", () => {
    setAbortGateEnabled(true);
    expect(abortGateArmed()).toBe(false);

    triggerAbortGate(1000);
    expect(abortGateArmed()).toBe(true);

    triggerAbortGate(1500); // fire
    expect(abortGateArmed()).toBe(false);
  });

  it("★ 每次 arm 都递增 armSeq —— 环的动画要能重播", () => {
    /*
     * 没有这个，连续两次 arm（中间超时没 fire）时环**不转** ——
     * 因为 DOM 没重建，跑完的 CSS 动画不会自己重播，用户以为第一下没生效。
     */
    setAbortGateEnabled(true);
    const before = abortGateArmSeq();

    triggerAbortGate(1000);
    const afterFirst = abortGateArmSeq();
    expect(afterFirst).toBeGreaterThan(before);

    triggerAbortGate(5000); // 超时 ⇒ 重新 arm
    expect(abortGateArmSeq()).toBeGreaterThan(afterFirst);
  });

  it("fire 不递增 armSeq（环该消失，不是重播）", () => {
    setAbortGateEnabled(true);
    triggerAbortGate(1000); // arm
    const seq = abortGateArmSeq();
    triggerAbortGate(1500); // fire
    expect(abortGateArmSeq()).toBe(seq);
  });

  it("gateMs() 是 ABORT_GATE_MS 的唯一来源", () => {
    // 环的动画时长从这里注入 —— CSS 里不许自己写 1s
    expect(gateMs()).toBe(`${ABORT_GATE_MS}ms`);
  });
});

/**
 * ⭐⭐ **接线契约**（issue #739）—— 扫源码，防止两个入口有一个绕过闸
 *
 * 这一组跟 `hotkeys/wiring.test.ts` 同一个思路：闸本身算得再对，
 * 只要有一个入口没接上（比如哪天有人把 `onclick={handleStopClick}` 改回 `onStop`），
 * 行为就回退到「一下就能中断」，而所有单元测试仍然绿。
 *
 * ⚠️ 静态扫描有它的局限：它验的是「这行代码存在」，不是「运行时真的跑了」。
 *    但这两个入口的接线是**一句话**，靠它守住很划算。
 */
describe("接线契约（源码级）", () => {
  it("★ 停止按钮过闸（不是直接 onStop）", () => {
    const src = readPaneSource();
    expect(src).toContain("onclick={handleStopClick}");
    // 反向：直通写法不能回来
    expect(src).not.toContain("onclick={onStop}");
  });

  it("★ 键盘入口也过闸（chat.abort 不许直接 emit）", () => {
    const src = readMainSource();
    // 两行必须同时存在：先问闸、只有 fired 才 emit
    expect(src).toMatch(/if \(triggerAbortGate\(\) !== "fired"\) return;/);
    expect(src).toContain("triggerAbortGate");
  });

  it("★ 环的时长走 var(--gate-ms)，CSS 里不写时长字面量", () => {
    /*
     * 这是 #739 验收判据 13 的自动化版：
     * 把 `ABORT_GATE_MS` 改成 3000、只改这一个文件，环必须跟着变 3s。
     * 要是 CSS 里写死了 `1s`，改常量后环还是 1s ⇒ 「环已经停了，闸还开着」。
     */
    const src = readPaneSource();
    expect(src).toMatch(/animation:\s*abort-gate-spin\s+var\(--gate-ms\)/);
    // 反向：不许出现 `animation: abort-gate-spin 1s` 这种形式
    expect(src).not.toMatch(/animation:\s*abort-gate-spin\s+[\d.]+m?s/);
  });

  it("模板把 ABORT_GATE_MS 注入成 --gate-ms", () => {
    expect(readPaneSource()).toContain("--gate-ms: {gateMs()}");
  });

  it("enabled 由 ChatPane 按 streaming 写入（否则闸一直 ignored）", () => {
    const src = readPaneSource();
    expect(src).toContain("setAbortGateEnabled(streaming)");
  });
});
