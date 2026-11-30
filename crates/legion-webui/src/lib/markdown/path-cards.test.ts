/**
 * 本地文件链接 ⇒ 卡片（#1285）—— **纯函数 + 判据归属**那几半。
 *
 * ══════════════════════════════════════════════════════════════
 * 这里**测不到**什么（说清楚边界，免得下一个人以为覆盖了）
 * ══════════════════════════════════════════════════════════════
 *
 * 仓库里没有 jsdom / happy-dom（`vitest` 跑在 node 环境），所以
 * `attachPathCards` 的 DOM 行为一个都测不到：
 *
 * · 「锚点被换成卡片」「不在的路径留成链接」
 * · 「10 个路径只发 1 次 IPC」
 * · 「滚 20 帧后卡片实例数不涨」
 *
 * 这三条是**真机探针**验的（`probe-path-cards.html` + CDP 真鼠标），
 * 不在这里假装验过。
 *
 * 本文件守的是另外两件事：
 *
 * 1. **两个纯函数的边界**（`shortenPath` / `cardLabel`）—— caption 和标题
 *    最终长什么样，是用户唯一看得见的那部分。
 * 2. **「什么算本地文件」的判据只有一个来源**：`classifyLinkHref`。
 *    这里直接断言它的输出，等于给「别自己写 startsWith('/')」上锁 ——
 *    谁要是另写一份，`C:\x` 那条第一个红。
 */

import { describe, expect, it } from "vitest";
import { cardLabel, shortenPath, KEEP_SEGMENTS } from "./path-label";
import { classifyLinkHref } from "./link-click";

describe("shortenPath：caption 只留尾巴", () => {
  it("默认留最后 2 段（`…` 前缀表示被截过）", () => {
    expect(shortenPath("/Users/mima/Documents/legion_home/workspace/alex/out/x.dmg")).toBe(
      "…/out/x.dmg",
    );
  });

  it("Windows 反斜杠：截断后仍是反斜杠（不能把 `C:\\x` 显示成 `…/x`）", () => {
    expect(shortenPath("C:\\Users\\kalul\\Documents\\out\\报告.pdf")).toBe("…\\out\\报告.pdf");
  });

  it("段数 ≤ keep ⇒ 原样返回（不加 `…`）", () => {
    expect(shortenPath("/a/b")).toBe("/a/b");
    expect(shortenPath("a")).toBe("a");
  });

  it("边界：恰好比 keep 多一段才截（差一段就多截，是这类函数最常见的错）", () => {
    // 3 段 = keep+1 ⇒ 截；剩下最后 2 段
    expect(shortenPath("/a/b/c")).toBe("…/b/c");
    // 2 段 ⇒ 不截
    expect(shortenPath("/b/c")).toBe("/b/c");
  });

  it("keep 可调（将来卡片变宽了只改一个数）", () => {
    expect(shortenPath("/a/b/c/d", 3)).toBe("…/b/c/d");
    expect(KEEP_SEGMENTS).toBe(2);
  });

  it("中文 / 空格原样保留（不做 URL 编码 —— 那是 href 的事，不是 caption 的事）", () => {
    expect(shortenPath("/Users/x/Documents/工具开销基准-报告 DSH.md")).toBe(
      "…/Documents/工具开销基准-报告 DSH.md",
    );
  });

  it("⚠️ 它不判存在性，只负责显示 —— 传什么缩什么", () => {
    // 3 段 ⇒ 进截断分支；存不存在由 `pathsExist` 管，跟这里无关
    expect(shortenPath("/nope/sub/不存在.pdf")).toBe("…/sub/不存在.pdf");
  });
});

describe("cardLabel：链接文字不像路径才留", () => {
  it("人话标题 ⇒ 用它（`[季度报告]` 比 `2026-Q4.pdf` 有用）", () => {
    expect(cardLabel("季度报告", "C:\\x\\2026-Q4.pdf")).toBe("季度报告");
  });

  it("文字本身就是路径 ⇒ 退回家文件名（否则整条路径把卡撑爆）", () => {
    expect(cardLabel("C:\\x\\a.pdf", "C:\\x\\a.pdf")).toBe("a.pdf");
    expect(cardLabel("/abs/合页总图.pdf", "/abs/合页总图.pdf")).toBe("合页总图.pdf");
  });

  it("空文字（`[](/abs/a.pdf)`）⇒ 家文件名", () => {
    expect(cardLabel("", "/abs/a.pdf")).toBe("a.pdf");
    expect(cardLabel("   ", "/abs/a.pdf")).toBe("a.pdf");
  });

  it("路径取不到家文件名（结尾是分隔符）⇒ `—`，不是空串", () => {
    expect(cardLabel("", "/")).toBe("—");
  });
});

describe("判据归属：什么算本地文件只由 classifyLinkHref 决定", () => {
  /**
   * ⚠️ 这几条是**防第二份真相**的锁。
   *
   * `path-cards.ts` 自己不判「像不像路径」，它问 `classifyLinkHref`。
   * 谁要是哪天在 path-cards 里写了 `href.startsWith("/")`，
   * `C:\` 那条就会红 —— 那是真机踩过的形状（#530 / #680：正斜杠那条漏了）。
   */
  it("网址 ⇒ 不是 path（N1：`https://github.com/...` 绝不变成卡片）", () => {
    const t = classifyLinkHref("https://github.com/tachikoma-big-family/legion");
    expect(t.kind).toBe("url");
  });

  it("`#锚点` ⇒ anchor（N3：行为不变）", () => {
    expect(classifyLinkHref("#section").kind).toBe("anchor");
  });

  it("Unix 绝对路径 / Windows 盘符 / `file://` ⇒ 都是 path", () => {
    expect(classifyLinkHref("/abs/a.pdf").kind).toBe("path");
    expect(classifyLinkHref("C:\\x\\a.pdf").kind).toBe("path");
    expect(classifyLinkHref("C:/x/a.pdf").kind).toBe("path");
    expect(classifyLinkHref("file:///abs/a.pdf").kind).toBe("path");
  });

  it("相对路径 ⇒ relative（不出卡片：它按 legion 进程 cwd 解析，不是 agent 家目录）", () => {
    expect(classifyLinkHref("src/main.rs").kind).toBe("relative");
  });

  it("⭐ 中文路径的 `%XX` 会被解码（不解码 ⇒ 查存在必然假阴性）", () => {
    const t = classifyLinkHref("C:/x/%E5%B7%A5%E5%85%B7.md");
    expect(t.kind).toBe("path");
    expect(t.target).toBe("C:/x/工具.md");
  });
});
