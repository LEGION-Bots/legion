/**
 * shell store 的开合分离 —— 单测（issue #1476）
 *
 * ## 病根
 *
 * 旧实现把「设置开合」塞进 `activeNav` 单槽：`openSettings()` 调
 * `selectNav("settings")`，把当前平台模块（todo/schedule/mcp）冲掉；
 * `moduleFor("settings")` 返回 null ⇒ 主区 `{#if platformModule}` 掉回聊天 stage；
 * 关掉时 `selectNav("")` 又回不到原模块。
 *
 * ## 判据（可证伪的形状）
 *
 * 1. **不变量**：`openSettings()` / `closeSettings()` 都不许改 `activeNav`。
 *    旧实现 `selectNav("settings")` 会把 `activeNav` 从 "todo" 改成 "settings" ⇒ 红。
 * 2. **正交性**：`settingsOpen` 与 `activeNav` 互不干扰 —— 切导航不动设置开合，
 *    开合设置不动导航。只测「开→开为 true」不足以抓住共槽，得测「开之后 nav 还在」。
 * 3. **路由守卫**：`settings` 不登记在平台模块表里（它不是「待着」的地方）——
 *    这条钉住「为什么不能用 activeNav 表示它」。谁把 settings 塞进 registry，这里红。
 *
 * ⚠️ 这里不测 Svelte 组件（SettingsPanel 的 open prop 接线）。那属于组件层，
 * 证据来自快通道真机点击（见 PR）。单测只守 store 的不变量。
 */

import { describe, it, expect } from "vitest";
import { createShellStore } from "./shell.svelte";
import { moduleFor } from "$lib/platform/registry";

describe("shell store — 设置开合与导航正交（#1476）", () => {
  /** 三个平台模块 + 默认聊天位 —— 穷举「从哪儿开设置」 */
  const fromNavs = ["", "todo", "schedule", "mcp"];

  for (const from of fromNavs) {
    it(`从 activeNav=${JSON.stringify(from)} 开设置：nav 不动、settingsOpen=true`, () => {
      const shell = createShellStore();
      shell.selectNav(from);

      shell.openSettings();

      // 不变量：开设置不改路由槽（旧实现这里会变成 "settings"）
      expect(shell.activeNav).toBe(from);
      expect(shell.settingsOpen).toBe(true);
    });

    it(`从 activeNav=${JSON.stringify(from)} 开→关设置：nav 原地不动、settingsOpen=false`, () => {
      const shell = createShellStore();
      shell.selectNav(from);

      shell.openSettings();
      shell.closeSettings();

      // 旧实现 onClose 走 selectNav("") —— 从平台模块开就再也回不去
      expect(shell.activeNav).toBe(from);
      expect(shell.settingsOpen).toBe(false);
    });
  }

  it("切导航不动设置开合（开着设置点伙伴回聊天，不应把设置也关了）", () => {
    const shell = createShellStore();
    shell.selectNav("todo");
    shell.openSettings();

    shell.selectNav("");

    expect(shell.activeNav).toBe("");
    expect(shell.settingsOpen).toBe(true); // 正交：互不干扰
  });

  it("重复开/关幂等", () => {
    const shell = createShellStore();
    shell.selectNav("mcp");
    shell.openSettings();
    shell.openSettings();
    expect(shell.settingsOpen).toBe(true);
    expect(shell.activeNav).toBe("mcp");
    shell.closeSettings();
    shell.closeSettings();
    expect(shell.settingsOpen).toBe(false);
    expect(shell.activeNav).toBe("mcp");
  });

  it("settings 不是平台模块 —— activeNav 不能表示它（病根守卫）", () => {
    // moduleFor("settings") 必须是 null，否则「落到 stage 被盖上」的假设不成立。
    expect(moduleFor("settings")).toBeNull();
  });
});
