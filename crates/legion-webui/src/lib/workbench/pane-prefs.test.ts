/**
 * **右栏开合的偏好**（#1291）—— 存储层判据。
 *
 * ## 这里守的是什么
 *
 * 三层，缺一层就会出「不报错但不对」的 bug：
 *
 * | 层 | 判据 | 漏了会怎样 |
 * |---|---|---|
 * | 解析 | `undefined` / 垃圾值 ⇒ 默认 **收起** | 用户手改 json 写个 `"true"`，界面进未知状态 |
 * | 记账 | 只有 `toggle` 该写盘 | 「拖窄一次窗口」或「agent 展示一份文档」永久改掉偏好 |
 * | 整份合并 | `save` 前先读、合并后整份写回 | 改右栏把 `submitMode` / `language` / 头像开关抹掉 |
 *
 * ⚠️ 第三层是**本仓踩过的真坑**：`writePreferences` 是整份覆盖，
 *    `avatar-prefs` 当初就是这么把 `preferences.json` 从来没创建过、而所有测试全绿。
 */
import { describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  /** `ipc.call` 的替身 —— 每个用例自己编排返回值 */
  call: vi.fn(),
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: h.call,
    listen: vi.fn(async () => () => {}),
  },
}));

import {
  WORKBENCH_OPEN_DEFAULT,
  ipcPanePrefStorage,
  memoryPanePrefStorage,
  parseWorkbenchOpen,
} from "$lib/workbench/pane-prefs";

describe("parseWorkbenchOpen —— 三态归两态（#1291）", () => {
  it("⭐ 默认是**收起** —— 这是整单的起点", () => {
    expect(WORKBENCH_OPEN_DEFAULT).toBe(false);
  });

  it("文件不存在 / 空 ⇒ 收起（不是抛错、不是开着）", () => {
    expect(parseWorkbenchOpen(null)).toBe(false);
    expect(parseWorkbenchOpen(undefined)).toBe(false);
    expect(parseWorkbenchOpen({})).toBe(false);
  });

  it("明确写了 true / false ⇒ 照写", () => {
    expect(parseWorkbenchOpen({ workbenchOpen: true })).toBe(true);
    expect(parseWorkbenchOpen({ workbenchOpen: false })).toBe(false);
  });

  /**
   * ⚠️ 垃圾值**不猜**（不像 `"true"` 那样转成 true）：
   * 猜错时用户感觉是「我没动它，它自己变了」。归默认 = 收起，后果最小。
   */
  it("垃圾值 ⇒ 收起（不猜用户意图）", () => {
    const bads = ["true", "false", 1, 0, null, {}, [true]] as unknown as boolean[];
    for (const bad of bads) {
      expect(parseWorkbenchOpen({ workbenchOpen: bad })).toBe(false);
    }
  });

  it("别的字段不影响它（不是「文件非空就算开」）", () => {
    expect(parseWorkbenchOpen({ submitMode: "send", language: "zh" })).toBe(false);
  });
});

describe("memoryPanePrefStorage —— 记账本（单测专用）", () => {
  it("save 合并整份、并**逐次记账**", async () => {
    const s = memoryPanePrefStorage({ submitMode: "send" });
    expect(s.saves).toEqual([]);

    await s.save({ workbenchOpen: true });
    await s.save({ workbenchOpen: false });

    expect(s.saves).toEqual([{ workbenchOpen: true }, { workbenchOpen: false }]);
    // ⭐ 合并是**保留别的字段**（不是把整份换成 patch）
    expect(s.file).toEqual({ submitMode: "send", workbenchOpen: false });
  });

  it("load 返回的始终是当前盘上的整份", async () => {
    const s = memoryPanePrefStorage(null);
    expect(await s.load()).toBeNull();
    await s.save({ workbenchOpen: true });
    expect(await s.load()).toEqual({ workbenchOpen: true });
  });
});

describe("ipcPanePrefStorage —— 整份合并 + 看返回值（#1291）", () => {
  it("⭐ save 前先读一次、合并后整份写回（别抹掉别的设置）", async () => {
    h.call.mockReset();
    h.call.mockImplementation(async (cmd: string) => {
      if (cmd === "readPreferences") {
        return { submitMode: "send", language: "zh", avatarAnim: false };
      }
      return true; // writePreferences
    });

    await ipcPanePrefStorage().save({ workbenchOpen: true });

    const write = h.call.mock.calls.find((c) => c[0] === "writePreferences");
    expect(write, "没发 writePreferences").toBeTruthy();
    expect(write![1]).toEqual({
      prefs: {
        submitMode: "send",
        language: "zh",
        avatarAnim: false,
        workbenchOpen: true,
      },
    });
  });

  /**
   * ⚠️ Rust 侧写失败返回 `false`，**不会 reject** ——
   * 光靠 `.catch()` 接不到。这条守的是「返回值真被看了」。
   */
  it("writePreferences 返回 false ⇒ 抛（否则写盘失败永远静默）", async () => {
    h.call.mockReset();
    h.call.mockImplementation(async (cmd: string) =>
      cmd === "readPreferences" ? null : false,
    );

    await expect(ipcPanePrefStorage().save({ workbenchOpen: true })).rejects.toThrow(
      /writePreferences/,
    );
  });

  it("读不到旧文件也照样写（至少把这次改动存下去）", async () => {
    h.call.mockReset();
    h.call.mockImplementation(async (cmd: string) => {
      if (cmd === "readPreferences") throw new Error("boom");
      return true;
    });

    await ipcPanePrefStorage().save({ workbenchOpen: false });
    const write = h.call.mock.calls.find((c) => c[0] === "writePreferences");
    expect(write![1]).toEqual({ prefs: { workbenchOpen: false } });
  });
});
