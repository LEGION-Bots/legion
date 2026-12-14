import { describe, expect, it } from "vitest";
import {
  TTS_MODE_KEY,
  nextTtsToggle,
  parseTtsToggle,
  pickModeOf,
  type TtsToggleMode,
} from "./tts-mode";
import { createTtsModeStore, type TtsModeStorage } from "./tts-mode.svelte";

/** 内存存储（注入给 store，不碰真 localStorage） */
function memoryStorage(init: Record<string, string> = {}): TtsModeStorage & { data: Record<string, string> } {
  const data: Record<string, string> = { ...init };
  return {
    data,
    get: (k) => data[k] ?? null,
    set: (k, v) => {
      data[k] = v;
    },
  };
}

describe("parseTtsToggle —— 存储值 → 三态", () => {
  it("缺省 / null / 空串 ⇒ off（默认关闭）", () => {
    expect(parseTtsToggle(null)).toBe("off");
    expect(parseTtsToggle(undefined)).toBe("off");
    expect(parseTtsToggle("")).toBe("off");
  });

  it("垃圾值 ⇒ off（不猜一个模式出来）", () => {
    expect(parseTtsToggle("FULL")).toBe("off");
    expect(parseTtsToggle("auto")).toBe("off");
    expect(parseTtsToggle("on")).toBe("off");
  });

  it("合法值原样返回", () => {
    expect(parseTtsToggle("off")).toBe("off");
    expect(parseTtsToggle("full")).toBe("full");
    expect(parseTtsToggle("smart")).toBe("smart");
  });
});

describe("nextTtsToggle —— 点一下往下推一格（煊 2026-12-13 定）", () => {
  it("off → full → smart → off（三下回到原点）", () => {
    expect(nextTtsToggle("off")).toBe("full");
    expect(nextTtsToggle("full")).toBe("smart");
    expect(nextTtsToggle("smart")).toBe("off");
  });

  it("走一圈正好回到出发态（没有漏掉任何一态）", () => {
    let m: TtsToggleMode = "off";
    const seen: TtsToggleMode[] = [m];
    for (let i = 0; i < 3; i++) {
      m = nextTtsToggle(m);
      seen.push(m);
    }
    expect(seen).toEqual(["off", "full", "smart", "off"]);
  });
});

describe("pickModeOf —— 三态 → 抽取器的模式", () => {
  it("full ⇒ auto（念全文）；smart ⇒ smart（≤300 字全文，＞300 只念重点）", () => {
    expect(pickModeOf("full")).toBe("auto");
    expect(pickModeOf("smart")).toBe("smart");
  });

  it("off ⇒ 兜底 auto（调用方不该走到这；不要静默变成 smart）", () => {
    expect(pickModeOf("off")).toBe("auto");
  });
});

describe("createTtsModeStore —— 状态 + 存储（薄）", () => {
  it("没有存储值 ⇒ 默认 off", () => {
    const s = createTtsModeStore(memoryStorage());
    expect(s.mode).toBe("off");
  });

  it("从存储读出上次的值（全量 / 智能都认）", () => {
    expect(createTtsModeStore(memoryStorage({ [TTS_MODE_KEY]: "full" })).mode).toBe("full");
    expect(createTtsModeStore(memoryStorage({ [TTS_MODE_KEY]: "smart" })).mode).toBe("smart");
  });

  it("cycle() 推一格，并把新值写回存储", () => {
    const st = memoryStorage();
    const s = createTtsModeStore(st);
    s.cycle();
    expect(s.mode).toBe("full");
    expect(st.data[TTS_MODE_KEY]).toBe("full");
    s.cycle();
    expect(s.mode).toBe("smart");
    expect(st.data[TTS_MODE_KEY]).toBe("smart");
    s.cycle();
    expect(s.mode).toBe("off");
    expect(st.data[TTS_MODE_KEY]).toBe("off");
  });

  it("set() 直接改，也落存储", () => {
    const st = memoryStorage();
    const s = createTtsModeStore(st);
    s.set("smart");
    expect(s.mode).toBe("smart");
    expect(st.data[TTS_MODE_KEY]).toBe("smart");
  });

  it("存储里的垃圾值 ⇒ off（不会把垃圾写回或显示成别的态）", () => {
    const s = createTtsModeStore(memoryStorage({ [TTS_MODE_KEY]: "wat" }));
    expect(s.mode).toBe("off");
  });
});
