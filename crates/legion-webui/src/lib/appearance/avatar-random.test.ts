import { describe, it, expect } from "vitest";
import { randomAvatarSpec } from "./avatar-random";
import { AVATAR_COLORS, AVATAR_PRESETS } from "./avatar-presets";

/** 让 rng 在第 i 个数组（长度 len）里精确选中索引 k —— 落在格子正中，不赌边界 */
const at = (k: number, len: number) => (k + 0.5) / len;

/** 受控随机源：按给定序列吐值，并记下被调用了几次 */
function seqRng(values: number[]) {
  let i = 0;
  let calls = 0;
  return {
    rng: () => {
      const v = values[Math.min(i, values.length - 1)]!;
      i += 1;
      calls += 1;
      return v;
    },
    calls: () => calls,
  };
}

describe("randomAvatarSpec", () => {
  it("⭐ 双随机 —— 形状取第 k 个 preset、颜色取第 j 个色，互不串", () => {
    const k = 3;
    const j = 5;
    const { rng } = seqRng([at(k, AVATAR_PRESETS.length), at(j, AVATAR_COLORS.length)]);
    const spec = randomAvatarSpec(rng);

    expect(spec.id).toBe(AVATAR_PRESETS[k]!.id);
    expect(spec.color).toBe(AVATAR_COLORS[j]);
  });

  it("⭐ 形状、颜色各抽一次 —— rng 恰好被调用 2 次（锁死「只抽一次当两个索引」）", () => {
    const { rng, calls } = seqRng([0.5, 0.5]);
    randomAvatarSpec(rng);
    expect(calls()).toBe(2);
  });

  it("⭐ 同一个随机数喂两次：形状/颜色各自用它选自己的索引，不是共用一个", () => {
    // 0.5 → 形状 floor(0.5*25)=12、颜色 floor(0.5*6)=3
    // 若实现把同一个整数索引给两个数组，颜色会是 min(12,5)=5 ⇒ 这条会红
    const spec = randomAvatarSpec(() => 0.5);
    expect(spec.id).toBe(AVATAR_PRESETS[12]!.id);
    expect(spec.color).toBe(AVATAR_COLORS[3]);
  });

  it("id / path / eyes 必须来自同一个 preset（防张冠李戴）", () => {
    const k = 7;
    const spec = randomAvatarSpec(seqRng([at(k, AVATAR_PRESETS.length), 0]).rng);
    const preset = AVATAR_PRESETS[k]!;
    expect(spec.path).toBe(preset.path);
    expect(spec.eyes).toBe(preset.eyes);
    expect(spec.id).toBe(preset.id);
  });

  it("rng 返回 1 也不越界 —— 夹到最后一个 preset / 最后一个颜色", () => {
    const spec = randomAvatarSpec(() => 1);
    expect(spec.id).toBe(AVATAR_PRESETS[AVATAR_PRESETS.length - 1]!.id);
    expect(spec.color).toBe(AVATAR_COLORS[AVATAR_COLORS.length - 1]);
  });

  it("rng 返回 0 → 第一个 preset / 第一个颜色", () => {
    const spec = randomAvatarSpec(() => 0);
    expect(spec.id).toBe(AVATAR_PRESETS[0]!.id);
    expect(spec.color).toBe(AVATAR_COLORS[0]);
  });

  it("两个维度独立：固定形状换颜色、固定颜色换形状，产出不同 spec", () => {
    const shapeIdx = at(2, AVATAR_PRESETS.length);
    const c1 = randomAvatarSpec(seqRng([shapeIdx, at(0, AVATAR_COLORS.length)]).rng);
    const c2 = randomAvatarSpec(seqRng([shapeIdx, at(4, AVATAR_COLORS.length)]).rng);
    expect(c1.id).toBe(c2.id);
    expect(c1.color).not.toBe(c2.color);

    const colorIdx = at(1, AVATAR_COLORS.length);
    const s1 = randomAvatarSpec(seqRng([at(0, AVATAR_PRESETS.length), colorIdx]).rng);
    const s2 = randomAvatarSpec(seqRng([at(9, AVATAR_PRESETS.length), colorIdx]).rng);
    expect(s1.color).toBe(s2.color);
    expect(s1.id).not.toBe(s2.id);
  });

  it("正向对照：默认 Math.random 产出合法 combo（落在预设形状和色板里）", () => {
    const ids = new Set(AVATAR_PRESETS.map((p) => p.id));
    for (let n = 0; n < 200; n += 1) {
      const spec = randomAvatarSpec();
      expect(ids.has(spec.id)).toBe(true);
      expect(AVATAR_COLORS).toContain(spec.color);
      expect(spec.path).toBe(AVATAR_PRESETS.find((p) => p.id === spec.id)!.path);
    }
  });
});
