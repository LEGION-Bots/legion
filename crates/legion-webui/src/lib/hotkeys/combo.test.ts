import { describe, it, expect } from "vitest";
import {
  normalizeKey,
  parseCombo,
  stringifyCombo,
  comboFromEvent,
  matchesCombo,
  formatCombo,
  findConflicts,
  conflictOf,
  isTextInput,
  shouldHandle,
  type KeyLike,
} from "./combo";

/** 造一个 keydown 事件形状（不碰真 DOM） */
function ev(key: string, mods: Partial<KeyLike> = {}): KeyLike {
  return {
    key,
    metaKey: false,
    ctrlKey: false,
    altKey: false,
    shiftKey: false,
    ...mods,
  };
}

describe("normalizeKey", () => {
  it("单字符转大写 —— 否则 Shift+K 和 K 会变成两个键", () => {
    expect(normalizeKey("k")).toBe("K");
    expect(normalizeKey("K")).toBe("K");
  });

  it("符号保持原样（大写转换对符号是幂等的）", () => {
    expect(normalizeKey(",")).toBe(",");
    expect(normalizeKey(".")).toBe(".");
  });

  it("方向键接受长短两种写法", () => {
    expect(normalizeKey("Down")).toBe("ArrowDown");
    expect(normalizeKey("ArrowDown")).toBe("ArrowDown");
  });

  it("空格归一成 Space", () => {
    expect(normalizeKey(" ")).toBe("Space");
    expect(normalizeKey("Spacebar")).toBe("Space");
  });

  it("Esc / Return 归一到规范名", () => {
    expect(normalizeKey("Esc")).toBe("Escape");
    expect(normalizeKey("Return")).toBe("Enter");
  });
});

describe("parseCombo", () => {
  it("解析修饰键 + 主键", () => {
    expect(parseCombo("Mod+Alt+K")).toEqual({
      mod: true,
      ctrl: false,
      alt: true,
      shift: false,
      key: "K",
    });
  });

  it("大小写不敏感（存储可能被手改）", () => {
    expect(parseCombo("mod+alt+k")?.mod).toBe(true);
    expect(parseCombo("MOD+ALT+K")?.key).toBe("K");
  });

  it("CmdOrCtrl 是 Mod 的别名（对齐 Tauri 的写法）", () => {
    expect(parseCombo("CmdOrCtrl+N")?.mod).toBe(true);
  });

  it("Alt 接受 Option 别名（mac 用户的习惯叫法）", () => {
    expect(parseCombo("Option+K")?.alt).toBe(true);
  });

  it("空 / null / 只有修饰键 ⇒ null", () => {
    expect(parseCombo("")).toBeNull();
    expect(parseCombo(null)).toBeNull();
    expect(parseCombo(undefined)).toBeNull();
    expect(parseCombo("Mod")).toBeNull(); // 没有主键
    expect(parseCombo("Mod+Alt")).toBeNull();
  });

  it("未知片段当主键保留，不抛错（存储被手改也不能让设置页打不开）", () => {
    const c = parseCombo("Mod+Weird");
    // 多字符主键保持原样 —— 真事件里多字符只会是命名键（ArrowDown / Enter…），
    // 垃圾值只要不崩就行，不必猜它想表达什么
    expect(c?.key).toBe("Weird");
    expect(c?.mod).toBe(true);
  });
});

describe("stringifyCombo", () => {
  it("修饰键按固定顺序输出 —— 否则 Alt+Mod+K 和 Mod+Alt+K 会判成两个绑定", () => {
    const a = parseCombo("Alt+Mod+K")!;
    const b = parseCombo("Mod+Alt+K")!;
    expect(stringifyCombo(a)).toBe(stringifyCombo(b));
    expect(stringifyCombo(a)).toBe("Mod+Alt+K");
  });

  it("parse → stringify 往返稳定", () => {
    for (const s of ["Mod+N", "Mod+Alt+K", "Mod+Shift+ArrowDown", "Ctrl+,"]) {
      expect(stringifyCombo(parseCombo(s)!)).toBe(s);
    }
  });
});

describe("comboFromEvent（录键）", () => {
  it("mac 上 metaKey 归一成 Mod（这样配置在 Windows 依然有效）", () => {
    expect(comboFromEvent(ev("n", { metaKey: true }), "macos")).toBe("Mod+N");
  });

  it("windows 上 ctrlKey 也归一成 Mod —— 跨平台录出的是同一份配置", () => {
    expect(comboFromEvent(ev("n", { ctrlKey: true }), "windows")).toBe("Mod+N");
  });

  it("只按修饰键 ⇒ null（等用户按主键）", () => {
    expect(comboFromEvent(ev("Meta", { metaKey: true }), "macos")).toBeNull();
    expect(comboFromEvent(ev("Shift", { shiftKey: true }), "windows")).toBeNull();
  });

  it("mac 上 ctrl 是独立修饰，记为 Ctrl 而不是 Mod", () => {
    expect(comboFromEvent(ev("k", { ctrlKey: true }), "macos")).toBe("Ctrl+K");
  });

  it("windows 上 Win 键（metaKey）不参与快捷键 —— 会被系统吃掉", () => {
    expect(comboFromEvent(ev("k", { metaKey: true }), "windows")).toBe("K");
  });

  it("多修饰键按固定顺序", () => {
    expect(comboFromEvent(ev("k", { metaKey: true, altKey: true, shiftKey: true }), "macos"))
      .toBe("Mod+Alt+Shift+K");
  });

  it("方向键归一", () => {
    expect(comboFromEvent(ev("ArrowDown", { metaKey: true, altKey: true }), "macos"))
      .toBe("Mod+Alt+ArrowDown");
  });
});

describe("matchesCombo（严格性）", () => {
  const combo = parseCombo("Mod+K")!;

  it("恰好匹配", () => {
    expect(matchesCombo(ev("k", { metaKey: true }), combo, "macos")).toBe(true);
    expect(matchesCombo(ev("k", { ctrlKey: true }), combo, "windows")).toBe(true);
  });

  it("⚠️ 多按了 Shift 不该命中 —— 否则 Shift 组合会顺带触发非 Shift 动作", () => {
    expect(matchesCombo(ev("k", { metaKey: true, shiftKey: true }), combo, "macos")).toBe(false);
  });

  it("⚠️ 多按了 Alt 不该命中", () => {
    expect(matchesCombo(ev("k", { metaKey: true, altKey: true }), combo, "macos")).toBe(false);
  });

  it("没按修饰键不该命中", () => {
    expect(matchesCombo(ev("k"), combo, "macos")).toBe(false);
  });

  it("⚠️ mac 上 Ctrl+K 不该命中 Mod+K（Ctrl 是独立修饰）", () => {
    expect(matchesCombo(ev("k", { ctrlKey: true }), combo, "macos")).toBe(false);
  });

  it("keysym 大小写不敏感（Shift 会让 e.key 变大写）", () => {
    expect(matchesCombo(ev("K", { metaKey: true }), combo, "macos")).toBe(true);
  });

  it("方向键长写法匹配", () => {
    const down = parseCombo("Mod+Alt+ArrowDown")!;
    expect(matchesCombo(ev("ArrowDown", { metaKey: true, altKey: true }), down, "macos")).toBe(true);
    expect(matchesCombo(ev("Down", { metaKey: true, altKey: true }), down, "macos")).toBe(true);
  });
});

describe("formatCombo（显示）", () => {
  it("mac 用符号", () => {
    expect(formatCombo("Mod+N", "macos")).toBe("⌘N");
    expect(formatCombo("Mod+Alt+K", "macos")).toBe("⌘⌥K");
    expect(formatCombo("Mod+Shift+K", "macos")).toBe("⌘⇧K");
  });

  it("windows 用词 + 分隔", () => {
    expect(formatCombo("Mod+N", "windows")).toBe("Ctrl+N");
    expect(formatCombo("Mod+Alt+K", "windows")).toBe("Ctrl+Alt+K");
  });

  it("⚠️ 方向键也要分平台（第一版漏了，mac 显示成 ⌘⌥DOWN，不伦不类）", () => {
    expect(formatCombo("Mod+Alt+ArrowDown", "macos")).toBe("⌘⌥↓");
    expect(formatCombo("Mod+Alt+ArrowDown", "windows")).toBe("Ctrl+Alt+Down");
  });

  it("特殊键分平台", () => {
    expect(formatCombo("Mod+Enter", "macos")).toBe("⌘↩");
    expect(formatCombo("Mod+Enter", "windows")).toBe("Ctrl+Enter");
    expect(formatCombo("Escape", "macos")).toBe("⎋");
    expect(formatCombo("Escape", "windows")).toBe("Esc");
  });

  it("空 / 无效 ⇒ 空串（不编「无」这类文案，交给界面表达）", () => {
    expect(formatCombo("", "macos")).toBe("");
    expect(formatCombo(null, "macos")).toBe("");
    expect(formatCombo("Mod", "macos")).toBe("");
  });

  it("符号键原样", () => {
    expect(formatCombo("Mod+,", "macos")).toBe("⌘,");
    expect(formatCombo("Mod+.", "windows")).toBe("Ctrl+.");
  });

  /*
   * ⭐ issue #741 —— 这一组是那幅截图（Windows 上显示 `⌘.`）的回归测试。
   *
   * 病根：`createHotkeyStore` 的 `initialPlatform` 默认 `"macos"`，
   * 而唯一纠它的 `osInfo` 调用在 App2 转正时丢了 ⇒ 真机上永远是 `⌘`。
   *
   * ⚠️ 负向验证：把 `store.svelte.ts` 里默认值改回 `"macos"`，
   * 「unknown 落 Ctrl 风格」这条**必须变红**（另外看 `wiring.test.ts`）。
   */
  it("⚠️ unknown（没问出平台）⇒ 落到 Ctrl 风格，不是 ⌘", () => {
    expect(formatCombo("Mod+.", "unknown")).toBe("Ctrl+.");
    expect(formatCombo("Mod+,", "unknown")).toBe("Ctrl+,");
    expect(formatCombo("Mod+Alt+K", "unknown")).toBe("Ctrl+Alt+K");
  });

  it("未知字符串（如 mock 适配器的 'mock'）也落 Ctrl 风格，不搞个奇怪的东西", () => {
    // mock-adapter.ts 的 `osInfo` 在认不出 UA 时会报 "mock"
    expect(formatCombo("Mod+.", "mock")).toBe("Ctrl+.");
    expect(formatCombo("Mod+.", "")).toBe("Ctrl+.");
  });
});

describe("findConflicts", () => {
  it("绑到同一个键 ⇒ 报冲突", () => {
    const c = findConflicts({ a: "Mod+K", b: "Mod+K" });
    expect(c.size).toBe(1);
    expect(c.get("Mod+K")).toEqual(["a", "b"]);
  });

  it("修饰键顺序不同但语义相同 ⇒ 也算冲突（这是 stringify 归一的意义）", () => {
    const c = findConflicts({ a: "Mod+Alt+K", b: "Alt+Mod+K" });
    expect(c.size).toBe(1);
  });

  it("不冲突的不报", () => {
    const c = findConflicts({ a: "Mod+K", b: "Mod+J" });
    expect(c.size).toBe(0);
  });

  it("多个未绑定不算冲突", () => {
    const c = findConflicts({ a: "", b: null, c: undefined });
    expect(c.size).toBe(0);
  });

  it("三个绑同一个 ⇒ 三个都列出来", () => {
    const c = findConflicts({ a: "Mod+K", b: "Mod+K", c: "Mod+K" });
    expect(c.get("Mod+K")).toEqual(["a", "b", "c"]);
  });
});

describe("conflictOf", () => {
  it("返回冲突的其它命令", () => {
    const r = conflictOf("a", { a: "Mod+K", b: "Mod+K", c: "Mod+J" });
    expect(r).toEqual({ combo: "Mod+K", others: ["b"] });
  });

  it("不冲突 ⇒ null", () => {
    expect(conflictOf("a", { a: "Mod+K", b: "Mod+J" })).toBeNull();
  });

  it("自己未绑定 ⇒ null", () => {
    expect(conflictOf("a", { a: "", b: "Mod+K" })).toBeNull();
  });
});

describe("isTextInput", () => {
  function fakeEl(tag: string, attrs: Record<string, string> = {}): Element {
    return {
      tagName: tag,
      isContentEditable: "contenteditable" in attrs,
      getAttribute: (n: string) => attrs[n] ?? null,
    } as unknown as Element;
  }

  it("input / textarea 算", () => {
    expect(isTextInput(fakeEl("INPUT"))).toBe(true);
    expect(isTextInput(fakeEl("TEXTAREA"))).toBe(true);
  });

  it("⚠️ contenteditable 也算 —— rich 内核（ProseMirror）是 div，漏了它两个输入框行为会不一致", () => {
    expect(isTextInput(fakeEl("DIV", { contenteditable: "" }))).toBe(true);
    expect(isTextInput(fakeEl("DIV", { contenteditable: "true" }))).toBe(true);
    expect(isTextInput(fakeEl("DIV", { contenteditable: "plaintext-only" }))).toBe(true);
  });

  it("普通 div 不算", () => {
    expect(isTextInput(fakeEl("DIV"))).toBe(false);
  });

  it("null（没有焦点元素）不算", () => {
    expect(isTextInput(null)).toBe(false);
  });
});

describe("shouldHandle（裸键让路）", () => {
  const inputEl = { tagName: "INPUT", isContentEditable: false, getAttribute: () => null } as unknown as Element;

  it("带修饰键 ⇒ 接管（明确意图）", () => {
    expect(shouldHandle(ev("n", { metaKey: true }), parseCombo("Mod+N")!, inputEl)).toBe(true);
  });

  it("⚠️ 裸键 + 焦点在输入框 ⇒ 让路（否则打字的 n 会变成新会话）", () => {
    expect(shouldHandle(ev("n"), parseCombo("N")!, inputEl)).toBe(false);
  });

  it("裸键 + 焦点不在输入框 ⇒ 接管", () => {
    expect(shouldHandle(ev("n"), parseCombo("N")!, null)).toBe(true);
  });

  it("⚠️ 方向键在输入框里也让路（那是移光标）", () => {
    expect(shouldHandle(ev("ArrowDown"), parseCombo("ArrowDown")!, inputEl)).toBe(false);
  });

  it("方向键 + 修饰键 ⇒ 接管", () => {
    expect(shouldHandle(ev("ArrowDown", { metaKey: true }), parseCombo("Mod+ArrowDown")!, inputEl)).toBe(true);
  });
});
