import { describe, it, expect } from "vitest";
import {
  mergeBindings,
  diffFromDefault,
  validateCombo,
  memoryStorage,
  type Bindings,
} from "./bindings";
import { DEFAULT_BINDINGS, COMMANDS, COMMAND_BY_ID } from "./registry";
import { findConflicts, parseCombo } from "./combo";

describe("registry 表本身", () => {
  it("id 唯一 —— 重复 id 会让配置互相覆盖", () => {
    const ids = COMMANDS.map((c) => c.id);
    expect(new Set(ids).size).toBe(ids.length);
  });

  it("id 都在 DEFAULT_BINDINGS 里（两处必须同步）", () => {
    for (const c of COMMANDS) {
      expect(DEFAULT_BINDINGS).toHaveProperty(c.id);
    }
  });

  it("默认键位本身不冲突 —— 出厂就是坏的会让用户第一次打开就看到红", () => {
    const conflicts = findConflicts(DEFAULT_BINDINGS as Bindings);
    expect([...conflicts.keys()]).toEqual([]);
  });

  it("每条命令都有 labelKey（否则设置界面显示空白）", () => {
    for (const c of COMMANDS) {
      expect(c.labelKey).toBeTruthy();
      expect(c.labelKey.startsWith("settings.hotkeys")).toBe(true);
    }
  });

  it("默认键位都能被解析（不能有语法坏的默认值）", () => {
    for (const c of COMMANDS) {
      if (c.defaultCombo === null) continue;
      /*
       * 普通命令必须有修饰键：裸键在输入框里会被 shouldHandle 让路给打字，
       * 绑上去就是「设置里显示、按下没反应」的死键（同 #741 那类）。
       *
       * ⚠️ hold 命令例外（issue #1490 语音输入）：它不走全局派发，
       *    由消费组件读 bindings 后本地 keydown/keyup 匹配（matchesCombo，
       *    不看 shouldHandle），裸键 Space 正是设计——短按=空格、长按=语音。
       *    对它只要求「能被 parseCombo 解析成有效键」，不放宽普通命令的判据。
       */
      if (c.hold) {
        expect(parseCombo(c.defaultCombo)).not.toBeNull();
      } else {
        expect(c.defaultCombo).toMatch(/^(Mod|Ctrl|Alt|Shift)(\+(Mod|Ctrl|Alt|Shift))*\+.+$/);
      }
    }
  });
});

describe("mergeBindings（用户配置 + 默认值）", () => {
  it("没有用户配置 ⇒ 全是默认值", () => {
    const m = mergeBindings(null);
    expect(m["chat.abort"]).toBe(DEFAULT_BINDINGS["chat.abort"]);
  });

  it("用户改过的覆盖默认", () => {
    const m = mergeBindings({ "chat.abort": "Mod+Shift+X" });
    expect(m["chat.abort"]).toBe("Mod+Shift+X");
    // 没改的保持默认
    expect(m["settings.open"]).toBe(DEFAULT_BINDINGS["settings.open"]);
  });

  it("⚠️ 用户显式清空（null）要保留 —— 否则「清空后重启又自己回来了」", () => {
    const m = mergeBindings({ "chat.abort": null });
    expect(m["chat.abort"]).toBeNull();
  });

  it("⚠️ 孤儿配置（命令已删除）丢弃，不污染", () => {
    const m = mergeBindings({ "nonexistent.cmd": "Mod+Q" });
    expect(m).not.toHaveProperty("nonexistent.cmd");
  });

  it("规范化修饰键顺序 —— 否则 Alt+Mod+K 和 Mod+Alt+K 会被当成两个绑定", () => {
    const m = mergeBindings({ "chat.abort": "Alt+Mod+K" });
    expect(m["chat.abort"]).toBe("Mod+Alt+K");
  });

  it("垃圾值归 null（不让坏配置把界面搞崩）", () => {
    const m = mergeBindings({ "chat.abort": "Mod" }); // 只有修饰键，无主键
    expect(m["chat.abort"]).toBeNull();
  });

  it("不修改传入的对象（纯函数）", () => {
    const user = { "chat.abort": "Mod+X" };
    mergeBindings(user);
    expect(user).toEqual({ "chat.abort": "Mod+X" });
  });
});

describe("diffFromDefault（落盘只存差异）", () => {
  it("跟默认一样 ⇒ 空对象（不落冗余数据）", () => {
    const eff = mergeBindings(null);
    expect(diffFromDefault(eff)).toEqual({});
  });

  it("只有改过的才落盘", () => {
    const eff = mergeBindings({ "chat.abort": "Mod+X" });
    expect(diffFromDefault(eff)).toEqual({ "chat.abort": "Mod+X" });
  });

  it("⚠️ 清空键位也要落盘（null 是有效值，不是「没配」）", () => {
    const eff = mergeBindings({ "chat.abort": null });
    const d = diffFromDefault(eff);
    expect(d).toHaveProperty("chat.abort");
    expect(d["chat.abort"]).toBeNull();
  });

  it("round-trip：diff 后再 merge 结果不变", () => {
    const eff = mergeBindings({ "chat.abort": "Mod+X", "settings.open": null });
    const back = mergeBindings(diffFromDefault(eff));
    expect(back).toEqual(eff);
  });
});

describe("validateCombo", () => {
  it("正常组合 ⇒ null（可设）", () => {
    expect(validateCombo("Mod+K")).toBeNull();
  });

  it("清空 ⇒ null（合法）", () => {
    expect(validateCombo(null)).toBeNull();
    expect(validateCombo("")).toBeNull();
  });

  it("只有修饰键 ⇒ invalid", () => {
    expect(validateCombo("Mod+Alt")).toBe("invalid");
  });

  it("⚠️ 裸单字符不禁止 —— 配裸键是用户自由，由 shouldHandle 在输入框让路", () => {
    expect(validateCombo("K")).toBeNull();
  });
});

describe("memoryStorage", () => {
  it("存了能读回来", async () => {
    const s = memoryStorage();
    await s.save({ "chat.abort": "Mod+X" });
    expect(await s.load()).toEqual({ "chat.abort": "Mod+X" });
  });

  it("初始值可注入", async () => {
    const s = memoryStorage({ "chat.abort": "Mod+Y" });
    expect(await s.load()).toEqual({ "chat.abort": "Mod+Y" });
  });

  it("保存是拷贝 —— 外部改原对象不影响存储", async () => {
    const s = memoryStorage();
    const b: Bindings = { "chat.abort": "Mod+X" };
    await s.save(b);
    b["chat.abort"] = "Mod+Z";
    expect((await s.load())?.["chat.abort"]).toBe("Mod+X");
  });
});

describe("COMMAND_BY_ID 索引", () => {
  it("按 id 能查到", () => {
    expect(COMMAND_BY_ID.get("chat.abort")?.id).toBe("chat.abort");
  });

  it("不存在的 id ⇒ undefined", () => {
    expect(COMMAND_BY_ID.get("nope")).toBeUndefined();
  });
});
