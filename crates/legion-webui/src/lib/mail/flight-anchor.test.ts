/**
 * ⭐ **传呼飞行光球的锚点必须挂在 32px 头像容器上，不是整行 MenuButton**
 *
 * ## 现场（改前，真机报「飞得歪」）
 *
 * `data-mail-agent={a.id}` 挂在 `<Sidebar.MenuButton>` 上 —— 那是**整行**，
 * `getBoundingClientRect()` 的中心落在第二行 murmur 文字区。
 * 真机 CDP 实测：MenuButton 239×50、中心 x=128；头像容器 32×32、中心 x=32。
 * ⇒ 光球从文字里飞出来，不是从头像飞出来（用户 2026-12-06 截图）。
 *
 * ## 判据（可算成一个数，verify-discipline 坑 16b）
 *
 * `avatarCenter()` 量 `[data-mail-agent]` 的 rect 中心。
 * 锚点元素必须是 `size-8`（32px）的头像容器 —— 它的中心 x=32 = 头像圆心；
 * 一旦被挪回整行按钮，中心就跑到 x=128 的文字区，线就歪。
 *
 * ## ⚠️ 它测不到什么（别拿它当验收）
 *
 * · **测不到真实几何** —— 本仓库没 jsdom，getBoundingClientRect 在测试里返回 0。
 *   真实 32×32 / x=32 是 CDP 在真源码渲染的侧栏里量的（PR 正文有数据）。
 *   本测试只钉「源码结构没被改回去」这条 Contract。
 * · **测不到动画好不好看** —— 弧线、辉光、落点环是视觉，靠截图。
 *
 * ⚠️ 本仓库**没装 `@types/node`**，同样的取舍和写法见 `chief-crown-align.test.ts`。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

const read = (rel: string) =>
  readFileSync(fileURLToPath(new URL(rel, import.meta.url)), "utf8");

/**
 * 剥掉注释，只留真代码。
 * App.svelte 里那段踩坑注释大段复述了 `data-mail-agent` / `size-8` /
 * 「不要挂 MenuButton」，不剥的话断言会命中注释 ⇒ 恒绿（假绿）。
 * 同一个坑见 `chief-crown-align.test.ts` / `sidebar-brand.test.ts`。
 */
function stripComments(s: string): string {
  return s
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const APP = stripComments(read("../../App.svelte"));

/** 切出 agent 列表那个 `<Sidebar.MenuButton …>` 到它内部的头像 div 为止。 */
function menuButtonToAvatarBlock(src: string): string {
  const start = src.indexOf("<Sidebar.MenuButton");
  expect(start).toBeGreaterThan(-1);
  // 取足够长的一段，覆盖按钮开标签 + 头像容器；锚点两者都在这段里
  const end = src.indexOf("place=\"sidebar\"", start);
  expect(end).toBeGreaterThan(start);
  return src.slice(start, end);
}

describe("传呼飞行光球 · 锚点挂头像不挂整行", () => {
  const block = menuButtonToAvatarBlock(APP);

  it("`data-mail-agent` 挂在 `size-8` 头像容器上", () => {
    // 找 data-mail-agent 所在的开标签，断言它同一个标签里有 size-8。
    const lines = block.split("\n");
    const anchorIdx = lines.findIndex((l) => l.includes("data-mail-agent="));
    expect(anchorIdx).toBeGreaterThan(-1);
    // 从锚点行往上找到最近的 `<div` / `<Sidebar.MenuButton` 开标签
    let open = anchorIdx;
    while (open >= 0 && !/<(div|Sidebar\.MenuButton|LiveAgentAvatar)\b/.test(lines[open])) open--;
    expect(open).toBeGreaterThanOrEqual(0);
    // class 在锚点行之后（多行开标签），取到 class 那行为止
    const openTag = lines.slice(open, anchorIdx + 3).join(" ");
    expect(openTag).toMatch(/<div\b/);
    expect(openTag).toContain("size-8");
  });

  it("整行 MenuButton 上**没有** `data-mail-agent`（否则中心又跑回文字区）", () => {
    // MenuButton 开标签 = 从 <Sidebar.MenuButton 到第一个 '>' 之间。
    // 剥注释后，data-mail-agent 只应出现在更靠后的 div 上。
    const btnStart = block.indexOf("<Sidebar.MenuButton");
    const btnTagEnd = block.indexOf(">", btnStart);
    const btnOpenTag = block.slice(btnStart, btnTagEnd);
    expect(btnOpenTag).not.toContain("data-mail-agent");
  });
});
