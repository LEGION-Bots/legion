/**
 * `saveTextAs` 的**三态**（issue #334）。
 *
 * ## 这里守的是什么
 *
 * 「保存 markdown」现在走系统「另存为」对话框，有**三种结局**。
 * 写错的地方从来不是「成功」，是**取消被当成失败**：
 *
 * ```ts
 * if (r !== "saved") flash("downloadFailed");   // ← 用户按一下 Esc 就被报错
 * ```
 *
 * ⇒ 这两组测试就是那个判据。
 *
 * ⚠️ `$lib/ipc` 必须 mock 掉：真模块会拉进 `tauri-adapter`，
 * 而它顶层 `import "@tauri-apps/api"`，在 vitest 里起不来
 * （`clipboard.ts` 里的 import 是动态的，正是为了这条）。
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
  /** 当前是不是 Tauri runtime（**故意保留**：用来证明调用方不看它） */
  tauri: { value: false },
  /** `ipc.call` 的替身 —— 每个用例自己编排返回值 */
  call: vi.fn(),
}));

vi.mock("$lib/ipc", () => ({
  // ⚠️ 必须用 getter：模块初始化时求值一次的话，测试里改 `h.tauri.value` 就没用了
  get isTauri() {
    return h.tauri.value;
  },
  ipc: { call: h.call },
}));

import { downloadFeedbackFor, saveTextAs } from "./clipboard";

describe("saveTextAs —— 保存对话框的三态", () => {
  beforeEach(() => {
    h.call.mockReset();
    h.tauri.value = false;
  });

  it("⭐ 保存成功：拿回路径 ⇒ saved，且把正文、文件名、过滤器原样交出去", async () => {
    h.call.mockResolvedValue("/Users/x/Desktop/legion-turn-a.md");

    const r = await saveTextAs("# 正文", "legion-turn-a.md");

    expect(r.outcome).toBe("saved");
    // ⚠️ 参数名必须和 Rust 侧对齐（`suggested_name` ⇒ 前端传 `suggestedName`），
    //    这条由 `ipc/command-args.test.ts` 静态守着；这里守的是调用点没传错
    expect(h.call).toHaveBeenCalledWith("saveTextFile", {
      content: "# 正文",
      suggestedName: "legion-turn-a.md",
      filters: [{ name: "Markdown", extensions: ["md"] }],
    });
  });

  it("⭐ 用户取消：返回 null ⇒ cancelled（**不是 failed**）", async () => {
    h.call.mockResolvedValue(null);

    const r = await saveTextAs("# 正文", "legion-turn-a.md");

    expect(r.outcome).toBe("cancelled");
    expect(r.reason).toBeUndefined();
  });

  it("⭐ 写失败：reject ⇒ failed，且**原因要带出来**（不能吞成一句「失败」）", async () => {
    const msg = "写入失败（/readonly/a.md）：Permission denied";
    h.call.mockRejectedValue(new Error(msg));

    const r = await saveTextAs("# 正文", "legion-turn-a.md");

    expect(r.outcome).toBe("failed");
    expect(r.reason).toBe(msg);
  });

  /**
   * ⭐ **不判 `isTauri`**（第一版判了，被这条需求逼着改掉）。
   *
   * 判了的话，快通道（mock）里 `isTauri` 永远是 `false` ⇒ 永远走 Blob 兜底
   * ⇒ `mockConfig.saveText` 那三档一次也演不到，成了假旋钮。
   *
   * 判据：**能不能拿到 Tauri 能力是适配器的事，不是调用方的事**
   * （同 `pickFiles` —— `MarkdownInput.svelte` 也是不看 `isTauri` 直接调）。
   */
  it("⭐ 不看 isTauri：快通道里也发 IPC（否则 mock 三态演不到）", async () => {
    h.tauri.value = false;
    h.call.mockResolvedValue("/Users/x/Desktop/legion-turn-a.md");

    const r = await saveTextAs("# 正文", "legion-turn-a.md");

    expect(r.outcome).toBe("saved");
    expect(h.call).toHaveBeenCalledTimes(1);
  });
});

/**
 * ⭐ 三态 → 界面反馈。这是整个功能里**最容易写错的一行**（#334）。
 *
 * 常见错法：`if (outcome !== "saved") flash("downloadFailed")`
 * ⇒ 用户按一下 Esc、正常取消，界面上冒出「下载失败」。
 */
describe("downloadFeedbackFor —— 取消不算失败", () => {
  it("成功 ⇒ 闪「已下载」", () => {
    expect(downloadFeedbackFor("saved")).toBe("downloaded");
  });

  it("失败 ⇒ 闪「下载失败」", () => {
    expect(downloadFeedbackFor("failed")).toBe("downloadFailed");
  });

  it("⭐ 取消 ⇒ **null**（界面一动不动，不是任何反馈）", () => {
    expect(downloadFeedbackFor("cancelled")).toBeNull();
    // 尤其绝不能是 downloadFailed —— 用户正常取消不该被告知失败
    expect(downloadFeedbackFor("cancelled")).not.toBe("downloadFailed");
  });
});
