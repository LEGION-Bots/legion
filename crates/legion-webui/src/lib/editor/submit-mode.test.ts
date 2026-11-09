import { describe, it, expect } from "vitest";
import { createSubmitModeStore } from "./submit-mode.svelte";
import { SUBMIT_MODE_KEY, DEFAULT_SUBMIT_MODE } from "./enter";

/** 内存版存储 —— 不碰真 localStorage */
function memStorage(init: Record<string, string> = {}) {
  const data: Record<string, string> = { ...init };
  return {
    get: (k: string) => (k in data ? data[k] : null),
    set: (k: string, v: string) => {
      data[k] = v;
    },
    /** 测试用：偷看写进去什么 */
    peek: (k: string) => data[k],
  };
}

describe("createSubmitModeStore", () => {
  it("存储为空 ⇒ 用默认档（send）", () => {
    const s = createSubmitModeStore(memStorage());
    expect(s.value).toBe(DEFAULT_SUBMIT_MODE);
    expect(s.value).toBe("send");
  });

  it("存储里是合法档 ⇒ 读出来", () => {
    const s = createSubmitModeStore(memStorage({ [SUBMIT_MODE_KEY]: "double-enter" }));
    expect(s.value).toBe("double-enter");
  });

  it("存储里是垃圾值 ⇒ 归默认，不抛错", () => {
    const junkValues = ["", "asdf", "{}SEND", " send", "null", "undefined"];
    for (const junk of junkValues) {
      const s = createSubmitModeStore(memStorage({ [SUBMIT_MODE_KEY]: junk }));
      expect(s.value).toBe(DEFAULT_SUBMIT_MODE);
    };
  });

  it("set 会写回存储", () => {
    const st = memStorage();
    const s = createSubmitModeStore(st);
    s.set("cmd-enter");
    expect(s.value).toBe("cmd-enter");
    expect(st.peek(SUBMIT_MODE_KEY)).toBe("cmd-enter");
  });

  it("新建实例能从上次的选择恢复（模拟刷新）", () => {
    const st = memStorage();
    createSubmitModeStore(st).set("newline");
    const s2 = createSubmitModeStore(st);
    expect(s2.value).toBe("newline");
  });

  it("四个档位都能存能读（没有哪档被漏掉）", () => {
    for (const m of ["send", "cmd-enter", "double-enter", "newline"] as const) {
      const st = memStorage();
      createSubmitModeStore(st).set(m);
      expect(createSubmitModeStore(st).value).toBe(m);
    };
  });
});
