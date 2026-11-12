import { describe, it, expect } from "vitest";
import {
  AVATAR_PREFS_DEFAULTS,
  parseAvatarPrefs,
  createAvatarPrefsStore,
  memoryAvatarPrefsStorage,
} from "./avatar-prefs.svelte";

describe("parseAvatarPrefs —— 从 PreferencesFile 解出五个开关", () => {
  it("空文件 ⇒ 全是默认值", () => {
    expect(parseAvatarPrefs(null)).toEqual(AVATAR_PREFS_DEFAULTS);
    expect(parseAvatarPrefs({})).toEqual(AVATAR_PREFS_DEFAULTS);
  });

  it("⭐ `undefined` 不等于 `false` —— 没设过 ≠ 明确关掉", () => {
    // ⚠️ 这是这组开关最重要的判据。
    //
    // 如果实现写成 `value.avatarAnim ?? false`，老用户升级上来
    // （他们的 preferences.json 里根本没有这个键）会突然发现**动画全没了**，
    // 而且没人知道为什么。
    const empty = parseAvatarPrefs({});
    expect(empty.avatarAnim).toBe(true); // 默认开，不是关
    expect(empty.avatarFollow).toBe(true);
    expect(empty.watermarkOn).toBe(true);
    expect(empty.watermarkAnim).toBe(true);
    expect(empty.watermarkFollow).toBe(false); // 这个默认就是关
  });

  it("明确写了 false ⇒ 用 false（覆盖默认值）", () => {
    const p = parseAvatarPrefs({ avatarAnim: false, avatarFollow: false });
    expect(p.avatarAnim).toBe(false);
    expect(p.avatarFollow).toBe(false);
    // 没写的那些仍然是默认
    expect(p.watermarkOn).toBe(true);
  });

  it("只有部分字段 ⇒ 其余用默认值", () => {
    const p = parseAvatarPrefs({ watermarkFollow: true });
    expect(p.watermarkFollow).toBe(true); // 显式覆盖（默认是 false）
    expect(p.avatarAnim).toBe(true); // 没写 ⇒ 默认
  });

  it("⚠️ 类型不对的值不让它污染 —— 回落到默认", () => {
    // 手改 preferences.json 写成字符串 / 数字的情况。
    // 宁可当「没设过」，也不要让一个坏值把界面搞成半开半关。
    const p = parseAvatarPrefs({
      avatarAnim: "yes" as unknown as boolean,
      avatarFollow: 1 as unknown as boolean,
    });
    expect(p.avatarAnim).toBe(true);
    expect(p.avatarFollow).toBe(true);
  });

  it("不认识的字段不影响解析", () => {
    const p = parseAvatarPrefs({ submitMode: "send", somethingElse: 42 });
    expect(p).toEqual(AVATAR_PREFS_DEFAULTS);
  });
});

describe("createAvatarPrefsStore —— 读 / 改 / 存", () => {
  it("初始是默认值，load 后变成文件里的值", async () => {
    const storage = memoryAvatarPrefsStorage({ watermarkFollow: true, avatarAnim: false });
    const s = createAvatarPrefsStore(storage);

    // ⚠️ 初始（还没 load）是默认值 —— IPC 是异步的
    expect(s.value.avatarAnim).toBe(true);
    expect(s.ready).toBe(false);

    await s.load();

    expect(s.ready).toBe(true);
    expect(s.value.avatarAnim).toBe(false);
    expect(s.value.watermarkFollow).toBe(true);
  });

  it("set 立刻改内存（不等落盘）", () => {
    const s = createAvatarPrefsStore(memoryAvatarPrefsStorage());
    s.set("avatarFollow", false);
    // 同步就变了 —— 用户点一下要立刻看到效果
    expect(s.value.avatarFollow).toBe(false);
  });

  it("set 只写一个键，不碰别的", async () => {
    const storage = memoryAvatarPrefsStorage({ avatarAnim: true, watermarkOn: true });
    const s = createAvatarPrefsStore(storage);
    await s.load();

    s.set("watermarkFollow", true);
    // 等 fire-and-forget 落盘
    await new Promise((r) => setTimeout(r, 0));

    const saved = await storage.load();
    expect(saved?.watermarkFollow).toBe(true);
    expect(saved?.avatarAnim).toBe(true); // 没被删
    expect(saved?.watermarkOn).toBe(true); // 没被删
  });

  it("⭐ 存盘失败不阻断 —— 内存照改，只记日志", async () => {
    // 判据同 submit-mode：用户点一下就该看到变化，不该被磁盘问题打断。
    // 但**必须记日志**（否则「存不住」是永久的静默 bug）。
    const errs: unknown[] = [];
    const orig = console.error;
    console.error = (...a: unknown[]) => errs.push(a);

    try {
      const s = createAvatarPrefsStore({
        load: async () => null,
        save: async () => {
          throw new Error("磁盘满了");
        },
      });
      s.set("avatarAnim", false);
      await new Promise((r) => setTimeout(r, 0));

      expect(s.value.avatarAnim).toBe(false); // 内存生效
      expect(errs.length).toBe(1); // 而且留了痕
    } finally {
      console.error = orig;
    }
  });

  it("读失败 ⇒ 用默认值，不阻塞启动", async () => {
    const s = createAvatarPrefsStore({
      load: async () => {
        throw new Error("文件坏了");
      },
      save: async () => {},
    });
    await s.load();
    expect(s.ready).toBe(true);
    expect(s.value).toEqual(AVATAR_PREFS_DEFAULTS);
  });
});
