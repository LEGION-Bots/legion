import { describe, expect, it } from "vitest";
import { AGENT_NAME_POOL, randomAgentName } from "./agent-name";

/** Windows 保留名 —— 跟 PartnersSection 的 `RESERVED` / contract.ts 口径一致 */
const RESERVED = new Set([
  "con",
  "prn",
  "aux",
  "nul",
  ...Array.from({ length: 9 }, (_, i) => `com${i + 1}`),
  ...Array.from({ length: 9 }, (_, i) => `lpt${i + 1}`),
]);

describe("AGENT_NAME_POOL", () => {
  it("每个名字都是合法 id：小写字母 2–12 位，不是 Windows 保留名", () => {
    expect(AGENT_NAME_POOL.length).toBeGreaterThanOrEqual(80);
    for (const n of AGENT_NAME_POOL) {
      expect(n).toMatch(/^[a-z]{2,12}$/);
      expect(RESERVED.has(n)).toBe(false);
    }
  });

  it("没有重复", () => {
    expect(new Set(AGENT_NAME_POOL).size).toBe(AGENT_NAME_POOL.length);
  });
});

describe("randomAgentName", () => {
  it("id 与昵称同名", () => {
    const r = randomAgentName(() => 0);
    expect(r).toEqual({ id: AGENT_NAME_POOL[0], nickname: AGENT_NAME_POOL[0] });
  });

  it("rng 接近 1 / 越界返回 1 时取表尾，不越界", () => {
    const last = AGENT_NAME_POOL[AGENT_NAME_POOL.length - 1];
    expect(randomAgentName(() => 0.9999999)?.id).toBe(last);
    expect(randomAgentName(() => 1)?.id).toBe(last);
  });

  it("已占用的 id 会被跳过（rng=0 原本选中的是被占用的第一个）", () => {
    const first = AGENT_NAME_POOL[0]!;
    const r = randomAgentName(() => 0, [first]);
    expect(r?.id).toBe(AGENT_NAME_POOL[1]);
  });

  it("在编 + 已移除的 id 一起传进来，抽出来的仍不在其中", () => {
    const taken = AGENT_NAME_POOL.slice(0, 10);
    const r = randomAgentName(() => 0.5, taken);
    expect(taken).not.toContain(r?.id);
    expect(r?.id).toBe(AGENT_NAME_POOL[10 + Math.floor(0.5 * (AGENT_NAME_POOL.length - 10))]);
  });

  it("同一个 rng ⇒ 同一个结果", () => {
    expect(randomAgentName(() => 0.3)).toEqual(randomAgentName(() => 0.3));
  });

  it("表里所有名字都被占用 ⇒ null（不硬编一个撞名的）", () => {
    expect(randomAgentName(() => 0, AGENT_NAME_POOL)).toBeNull();
  });
});
