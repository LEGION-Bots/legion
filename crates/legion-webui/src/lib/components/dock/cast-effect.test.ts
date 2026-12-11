/**
 * ⭐ **CastApp `$effect` 不成环判据**（2026-12-09 真机 bug 回灌）。
 *
 * # 病根
 * 真机上右栏投屏 app 一直卡在「正在接上浏览器画面…」（starting），日志连续
 * 15 次 `svelte.dev/e/effect_update_depth_exceeded`，紧接着 `[TAURI] Couldn't
 * find callback id`。根因：`$effect` 里 `void store.start(id)` 是同步调用，
 * `start()` 在第一个 `await` 之前的 `byAgent = { ...byAgent, ... }` 展开**读**了
 * `$state` ⇒ effect 追踪到 byAgent ⇒ 写它触发自己重跑 ⇒ 成环。
 *
 * # 修法（同 App.svelte / runtimes.svelte.ts 既有纪律）
 * 会写 state 的调用（`store.start` / cleanup 里的 `store.close`）必须用 `untrack`
 * 包住，effect 的依赖面只留 `const id = agentId` 那一处。
 *
 * # 这是接线判据，防回退
 * 项目测试走 `svelte/server` SSR（不跑 $effect）+ 纯 store 单测（不挂组件），
 * 没有 jsdom，没法在 vitest 里真挂组件抓成环。所以这里钉**源码结构**：
 * 谁把 untrack 去掉，这两条当场红。真机行为靠重新打包后手点复验。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 dock.test.ts / chat-dock-toggle.test.ts）
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

/** 剥注释——不然断言的文本会命中注释里自己的描述（同 first-agent-bound.test.ts）。 */
function stripComments(src: string): string {
  return src.replace(/\/\*[\s\S]*?\*\//g, "").replace(/\/\/[^\n]*/g, "");
}

const src = stripComments(
  readFileSync(new URL("./CastApp.svelte", import.meta.url), "utf8"),
);

describe("CastApp $effect 不读它写的 state（防 effect_update_depth_exceeded）", () => {
  it("⭐ store.start 调用必须包在 untrack 里", () => {
    // 不包的话 start() 同步段展开读 byAgent → effect 依赖它 → 写它触发自己 → 死环。
    // start 后面接 .then 回填地址栏（2026-12-11）——那也是异步，不在 effect 同步段。
    expect(src, "store.start 脱离 untrack ⇒ 真机卡在 starting + effect 成环").toMatch(
      /untrack\(\(\)\s*=>\s*void\s+store\.start\(id\)\.then\(/,
    );
  });

  it("⭐ cleanup 里的 store.close 必须包在 untrack 里", () => {
    // close() 里 `agentId in byAgent` 也读 byAgent；同样会成环。
    expect(src, "cleanup 的 store.close 脱离 untrack ⇒ 重跑时又读又写成环").toMatch(
      /untrack\(\(\)\s*=>\s*void\s+store\.close\(id\)\)/,
    );
  });

  it("⭐ import 里确有 untrack（不是只改了调用名忘了 import）", () => {
    expect(src).toMatch(/import\s*\{[^}]*\buntrack\b[^}]*\}\s*from\s*"svelte"/);
  });

  it("⭐ 打开投屏后回填当前地址（castNav current）—— 页面有地址却空着是真不一致", () => {
    expect(src, "start ready 后必须回填地址栏").toMatch(
      /status === "ready"[^;]*syncAddress\(id\)/,
    );
    expect(src, "回填走只读的 current 命令，不导航").toMatch(
      /cmd:\s*"current"/,
    );
  });

  it("⭐ 外部打开按钮走 openWithDefault，且只对 http(s) 启用", () => {
    expect(src, "地址栏的外部打开必须交给系统默认程序").toMatch(
      /call\("openWithDefault"/,
    );
    expect(src, "外部打开按钮的可点判据要过 isOpenableUrl（挡 about:blank / chrome-error://）")
      .toMatch(/disabled=\{!isOpenableUrl\(address\)/);
    expect(src, "要有 isOpenableUrl 判据本身").toMatch(/function isOpenableUrl/);
  });

  it("state 的读取留在 $derived 模板侧，不在 $effect 里裸读 store.get", () => {
    // $effect 的依赖面只能是 agentId；读 castUrl/status 走模板的 $derived。
    const effectStart = src.indexOf("$effect(");
    const effectBlock = src.slice(effectStart, src.indexOf("});", effectStart));
    expect(effectBlock, "$effect 里出现 store.get ⇒ 追踪到 byAgent 成环").not.toContain(
      "store.get(",
    );
  });
});
