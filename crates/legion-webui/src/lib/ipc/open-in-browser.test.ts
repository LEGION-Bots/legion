/**
 * ⭐ **`openInBrowser` 的 URL 分档**（#914 ②）。
 *
 * ## 这条为什么值得单独测
 *
 * 「在浏览器打开」这个按钮的**唯一价值**是：用户点到的是**能读的那份**。
 *
 * | 档 | 该打开的 URL | 打开 `file://` 会怎样 |
 * |---|---|---|
 * | `markdown` | `/doc?file=…`（我们的 viewer） | 浏览器显示**源码**（`# 标题` 原样躺在等宽字体里） |
 * | `pdf` | `/doc?file=…` | 系统阅读器抢走，我们的标注层没了 |
 * | `html` / 图片 / 文本 | `file://…` | 正常（浏览器本来就该自己渲染） |
 *
 * 判错两边的后果不对称：**分到 `file://` 是静默降级**（窗口开了、内容也在，
 * 只是 md 变成源码）—— 用户会以为「legion 的 md 渲染坏了」。
 *
 * ## ⚠️ 这里测的是 mock，不是生产
 *
 * 真判据在 Rust 的 `document::show_external`（`renderer_for`）。mock 必须跟它一致，
 * 否则**快通道里这个按钮看起来对、真机上 URL 是错的**。
 * 所以这条钉的是「快通道有没有跟生产对齐」，不是「生产对不对」。
 */
import { describe, expect, it } from "vitest";
import { createMockAdapter } from "./mock-adapter";

/** `latency` 默认 0（AGENTS.md §2.1：快通道要确定性），所以这里不用关延迟。 */
const ipc = createMockAdapter();

describe("openInBrowser —— 我们的 viewer vs 浏览器自己", () => {
  it("⭐ markdown ⇒ 走我们的 `/doc?file=`（否则浏览器显示源码）", async () => {
    const r = await ipc.call("openInBrowser", { path: "/tmp/说明.md" });
    expect(r.mode).toBe("external");
    expect(r.kind).toBe("markdown");
    expect(r.external?.url).toContain("/doc?file=");
    expect(r.external?.url).not.toContain("file://");
  });

  it("⭐ pdf ⇒ 也走我们的 viewer（不然标注层没了）", async () => {
    const r = await ipc.call("openInBrowser", { path: "/tmp/图纸.pdf" });
    expect(r.kind).toBe("pdf");
    expect(r.external?.url).toContain("/doc?file=");
  });

  it("html / 图片 / 纯文本 ⇒ `file://`（浏览器自己会渲染，别抢）", async () => {
    for (const p of ["/tmp/报告.html", "/tmp/照片.png", "/tmp/build.log"]) {
      const r = await ipc.call("openInBrowser", { path: p });
      expect(r.external?.url, p).toContain("file://");
      expect(r.external?.url, p).not.toContain("/doc?file=");
    }
  });

  it("`mode` 一定是 `external` —— 这个按钮的语义就是「开外部窗口」", async () => {
    const r = await ipc.call("openInBrowser", { path: "/tmp/随便.txt" });
    expect(r.mode).toBe("external");
    // ⚠️ 反过来：它**不该**回 inline / embedded。回了就是「点了按钮进了右栏」
    expect(r.mode).not.toBe("inline");
    expect(r.mode).not.toBe("embedded");
  });

  it("路径要 encode 过（文件名里有空格 / 中文时 URL 不能断）", async () => {
    const r = await ipc.call("openInBrowser", { path: "/tmp/我的 报告.md" });
    const url = r.external?.url ?? "";
    expect(url).toContain("%20");
    expect(url).toContain("%E6%8A%A5"); // 「报」
  });

  it("⭐⭐ 编码口径跟 core 的 `urlencode` **逐字一致**（斜杠不编码）", async () => {
    /**
     * ⚠️ 我第一版 mock 用的是 `encodeURIComponent` —— 它把 `/` 编成 `%2F`，
     * 而 core 的 `urlencode`（`local_server/mod.rs`）白名单里有 `/`。
     *
     * 两种编码**功能上都对**（server 解出来一样），但 #914 的验收判据是
     * 「按钮打开的 URL 与 core 给的**逐字相等**」。差一个 `%2F` 就不等 ——
     * 而这在界面上**看不出来**（窗口照样开了、内容也对）。
     *
     * 这条钉的就是「快通道别自己发明一套编码」。
     */
    const r = await ipc.call("openInBrowser", { path: "/tmp/my report.md" });
    const url = r.external?.url ?? "";
    expect(url).toContain("/doc?file=/tmp/my%20report.md");
    expect(url).not.toContain("%2F");
  });
});
