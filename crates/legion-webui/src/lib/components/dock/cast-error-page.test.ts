/**
 * ⭐ **投屏 error 态全屏错误页 / nav 失败浮条 回退判据**（#1575，2026-12-16）。
 *
 * # 为什么钉源码结构
 * 这两块的硬约束是 **absolute 不占布局**：一改成流内元素，`.cast-view` 掉高度 ⇒
 * ResizeObserver → castFit → 重建投屏（闪 + 多打 IPC）。项目 vitest 没有 jsdom，
 * 没法在单测里真挂组件量 rect（真浏览器 DOM 断言在 #1575 验收时跑过）。
 * 谁把 absolute 去掉 / 把 `.cast-err` 那具尸体加回来 / 把重试改回只读文案，这里当场红。
 *
 * 真浏览器数据（2026-12-16 快通道实测，见 PR #1575）：
 *   - error 态：全屏容器 rect == .cast rect（496×616），徽章 56×56，标题 15px
 *   - 点重试：castStart 被重发（startCalls 1→2），状态回 starting + `.cast-loading` 遮罩
 *   - nav 失败：浮条出现前后 `.cast-view` height 均为 579（不变），浮条 absolute top=37
 *   - 点 ✕：浮条消失，`.cast-view` 仍 579
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 cast-effect.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import { zh } from "../../i18n/messages/zh";
import { en } from "../../i18n/messages/en";

function stripComments(src: string): string {
  return src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");
}

const raw = readFileSync(new URL("./CastApp.svelte", import.meta.url), "utf8");
const src = stripComments(raw);
const css = src.slice(src.indexOf("<style"));

function ruleBody(selector: string): string {
  const m = css.match(new RegExp(`\\${selector}\\s*\\{([^}]*)\\}`));
  return m ? m[1] : "";
}

describe("CastApp 投屏 error 态全屏错误页 / nav 浮条（#1575 回退判据）", () => {
  it("⭐ 全屏状态页必须 absolute inset-0（同 .cast-loading 槽位）", () => {
    const body = ruleBody(".cast-state-page");
    expect(body, ".cast-state-page 规则不见了").toContain("position: absolute");
    expect(body, "缺 inset: 0 ⇒ 盖不满投屏区").toMatch(/inset:\s*0/);
    expect(body, "缺 z-index 分层").toMatch(/z-index:\s*2/);
  });

  it("⭐ nav 失败浮条必须 absolute 且贴在 toolbar 下方（top: 37px）", () => {
    const body = ruleBody(".cast-nav-error");
    expect(body, ".cast-nav-error 规则不见了").toContain("position: absolute");
    expect(body, "浮条要贴 toolbar 下沿（37px）").toMatch(/top:\s*37px/);
    expect(body, "浮条要浮在上面，不被画面压住").toMatch(/z-index:\s*3/);
  });

  it("⭐ .cast-err 尸体已删（testid 已挪到全屏容器）", () => {
    expect(src).not.toMatch(/\.cast-err\s*\{/);
    expect(src).not.toContain('class="cast-err"');
  });

  it("error 态的 testid 挂在新全屏容器上，并带标题 / 原话 / 重试 / 脚注", () => {
    expect(src).toContain('class="cast-state-page" data-testid="dock-cast-error"');
    expect(src).toContain("t().dock.castErrorTitle");
    expect(src).toContain("{castState.message}");
    expect(src).toContain('data-testid="dock-cast-retry"');
    expect(src).toContain("t().dock.castRetryHint");
  });

  it("⭐ 重试走 store.start(agentId)，且包 untrack（event handler 里，不成环）", () => {
    expect(src, "retryCast 里必须调 store.start").toMatch(/store\.start\(id\)/);
    expect(src, "重试调用必须包 untrack").toMatch(/untrack\(\(\)\s*=>\s*\n?\s*void store\.start\(id\)/);
    expect(src, "重试按钮绑定 retryCast").toContain("onclick={retryCast}");
  });

  it("⭐ nav 浮条可关：✕ 把 navError 清空", () => {
    expect(src).toContain('data-testid="dock-cast-nav-error-close"');
    expect(src).toContain('onclick={() => (navError = "")}');
    expect(src).toContain("t().dock.castNav.dismiss");
  });

  it("no-browser 同族全屏空态（没有重试按钮 —— 不是故障）", () => {
    expect(src).toContain('class="cast-state-page" data-testid="dock-cast-empty"');
    expect(src).toContain("t().dock.castNoBrowserTitle");
    // 重试按钮只在 error 分支（dock-cast-retry 在源码里只出现一次）
    expect(src.split('data-testid="dock-cast-retry"').length - 1).toBe(1);
  });

  it("zh / en 两边新增的 i18n key 齐全", () => {
    for (const [name, d] of [
      ["zh", zh],
      ["en", en],
    ] as const) {
      expect(d.dock.castErrorTitle, `${name}.dock.castErrorTitle 缺失`).toBeTruthy();
      expect(d.dock.castRetry, `${name}.dock.castRetry 缺失`).toBeTruthy();
      expect(d.dock.castRetryHint, `${name}.dock.castRetryHint 缺失`).toBeTruthy();
      expect(d.dock.castNoBrowserTitle, `${name}.dock.castNoBrowserTitle 缺失`).toBeTruthy();
      expect(d.dock.castNav.dismiss, `${name}.dock.castNav.dismiss 缺失`).toBeTruthy();
    }
  });
});
