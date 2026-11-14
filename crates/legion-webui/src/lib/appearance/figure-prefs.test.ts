import { describe, it, expect } from "vitest";
import {
  FIGURE_PREFS_DEFAULTS,
  parseFigurePrefs,
  createFigurePrefsStore,
  memoryFigurePrefsStorage,
} from "./figure-prefs.svelte";

describe("parseFigurePrefs —— 从 PreferencesFile 解出展示模式", () => {
  it("空文件 ⇒ 用默认值 expanded", () => {
    expect(parseFigurePrefs(null)).toEqual(FIGURE_PREFS_DEFAULTS);
    expect(parseFigurePrefs({})).toEqual(FIGURE_PREFS_DEFAULTS);
  });

  /**
   * ⭐ **这组开关最重要的判据**。
   *
   * 如果实现写成 `file.figureMode ?? "collapsed"`（或者更糟，`|| "collapsed"`），
   * 老用户升级上来（他们的 preferences.json 里根本没这个键）
   * 会突然发现**所有图都收起来了**，而且没人知道为什么。
   *
   * 判据：**「没设过」和「明确选了 collapsed」是两件事。**
   */
  it("⭐ `undefined` 不等于 `collapsed` —— 没设过 ≠ 用户选了收起", () => {
    expect(parseFigurePrefs({}).figureMode).toBe("expanded");
    expect(parseFigurePrefs(null).figureMode).toBe("expanded");
  });

  it("明确写了 collapsed ⇒ 用 collapsed", () => {
    expect(parseFigurePrefs({ figureMode: "collapsed" }).figureMode).toBe("collapsed");
  });

  it("明确写了 expanded ⇒ 用 expanded", () => {
    expect(parseFigurePrefs({ figureMode: "expanded" }).figureMode).toBe("expanded");
  });

  /**
   * ⚠️ 用户的 `preferences.json` 是**他能手改的文件**。
   * 写进一个我们不认识的值时，界面不能进入未知状态 —— 走默认值。
   */
  it("非法值 ⇒ 回落到默认值（别让界面进入未知状态）", () => {
    expect(parseFigurePrefs({ figureMode: "foo" as never }).figureMode).toBe("expanded");
    expect(parseFigurePrefs({ figureMode: 42 as never }).figureMode).toBe("expanded");
    expect(parseFigurePrefs({ figureMode: null as never }).figureMode).toBe("expanded");
  });

  it("别的偏好键不受影响（同一个文件、互不干扰）", () => {
    const p = parseFigurePrefs({ figureMode: "collapsed", avatarAnim: false });
    expect(p.figureMode).toBe("collapsed");
    // parseFigurePrefs 只管自己那几个键
    expect(Object.keys(p)).toEqual(["figureMode"]);
  });
});

describe("createFigurePrefsStore —— 内存先改、落盘异步", () => {
  it("load 之后能拿到存过的值", async () => {
    const storage = memoryFigurePrefsStorage({ figureMode: "collapsed" });
    const store = createFigurePrefsStore(storage);
    await store.load();
    expect(store.value.figureMode).toBe("collapsed");
    expect(store.ready).toBe(true);
  });

  it("空存储 ⇒ 载入后是默认 expanded", async () => {
    const store = createFigurePrefsStore(memoryFigurePrefsStorage(null));
    await store.load();
    expect(store.value.figureMode).toBe("expanded");
  });

  it("set 立刻改内存（不等落盘）", async () => {
    const store = createFigurePrefsStore(memoryFigurePrefsStorage(null));
    await store.load();
    store.set("collapsed");
    // 同步就能读到新值 —— 用户点一下要立刻看到变化
    expect(store.value.figureMode).toBe("collapsed");
  });

  it("set 会落到存储里（下次 load 能读回来）", async () => {
    const storage = memoryFigurePrefsStorage(null);
    const a = createFigurePrefsStore(storage);
    await a.load();
    a.set("collapsed");
    // save 是 fire-and-forget，等一个微任务
    await new Promise((r) => setTimeout(r, 0));

    const b = createFigurePrefsStore(storage);
    await b.load();
    expect(b.value.figureMode).toBe("collapsed");
  });

  /**
   * ⚠️ 落盘失败**不能影响界面** —— 用户点一下就得看到变化。
   * 但也不能吞干净（吞了就是「重启后设置莫名丢失」的永久静默 bug）。
   * 这里守的是「不抛」那条：抛出去会让控件的 onCheckedChange 炸掉。
   */
  it("落盘失败不抛（内存改动仍然生效）", async () => {
    const failing = {
      load: async () => null,
      save: async () => {
        throw new Error("写盘失败");
      },
    };
    const store = createFigurePrefsStore(failing);
    await store.load();
    expect(() => store.set("collapsed")).not.toThrow();
    expect(store.value.figureMode).toBe("collapsed");
  });
});
