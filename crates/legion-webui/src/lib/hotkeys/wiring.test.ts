/**
 * ⭐ **契约测试：带默认键位的命令，源码里必须有 `registerHandler`**
 *
 * ## 为什么需要它（issue #741）
 *
 * 2026-11-11 `2288c0a`（App2 转正）删掉了原版 `App.svelte`（1162 行），
 * 里面四个与热键相关的调用**没迁到新壳**：
 *
 * ```ts
 * void initHotkeys().then(() => {
 *   unwireHotkeys = installHotkeyDispatcher();
 *   registerHandler("chat.abort",    () => bus.emit({ type: "chat/stop" }));
 *   registerHandler("settings.open", () => shell.selectNav("settings"));
 * });
 * ```
 *
 * 后果：`Mod+.` / `Mod+,` 的键位在设置界面**照旧显示**，按下去什么也不发生。
 * 而且**不报错** —— 因为对应用来说这个键就是不存在。
 * 隔了 9 天（2026-11-20）靠人肉读代码才发现。
 *
 * `registry.ts` 那句「`defaultCombo` 只在执行体接好时才给值」当时是**假的**，
 * 注释守不住纪律。所以这里把它变成一道会红的测试。
 *
 * ## 为什么是「扫源码」而不是「跑起来验」
 *
 * 跑起来验需要 DOM + Tauri IPC + 组件树，那是 e2e 的成本，而且
 * **恰好会跑在组装好的壳上** —— 换壳丢接线这种事，e2e 挂在 CI 之前就被跳过了。
 *
 * 静态扫描的判据很硬：**新壳里没有那行 `registerHandler("xx")`，这里就红**，
 * 不需要任何东西跑起来。代价见下面「局限性」。
 *
 * ## 局限性（写清楚，别当成全覆盖）
 *
 * · 它验的是「源码里**出现过**这个调用」，不是「运行时真的注册了」。
 *   把 `registerHandler` 写在—个永不被挂载的组件里，这里仍然绿。
 * · 所以还需要 `verifyHotkeyWiring()`（启动时点名）。两道**不能互相代替**：
 *   静态那道守「代码被删了」，运行时那道守「代码在但没被执行」。
 */

import { describe, it, expect } from "vitest";
/*
 * ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 项目既有取舍，
 * 同样的处理见 `src/lib/markdown/bubble-css.test.ts` 头部。
 * 测试跑在 node 环境，运行时没问题，只是 tsc 不认识 `node:` 模块。
 */
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:path"（运行时存在，见上）
import { join } from "node:path";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";

import { COMMANDS } from "./registry";

/**
 * `src/` 的绝对路径 —— 从本文件位置往上退。
 *
 * 本文件在 `src/lib/hotkeys/wiring.test.ts`：
 *   `..`        ⇒ `src/lib/hotkeys/`（基准目录是**文件所在目录**）
 *   `../..`     ⇒ `src/`              ✓
 *   `../../..`  ⇒ 项目根             ✗ （会把 node_modules 也扫进去）
 *
 * ⚠️ 这条曾经写成 `../../..`，结果是每个用例都 **5s 超时** ——
 * 扫一整个 node_modules 当然超时。教训：这种路径不需要“大概对”，要算。
 */
const SRC_ROOT = fileURLToPath(new URL("../..", import.meta.url));

/**
 * 递归收集 `src/` 下所有 `.ts` / `.svelte` 文件。
 *
 * ⚠️ **排除自己** —— 本文件里就有 `registerHandler` 这个词（在注释和正则里），
 * 把测试文件算进扫描范围会让「删掉 main.ts 的注册」这种负向验证**不红**。
 */
function collectSources(dir: string, out: string[] = []): string[] {
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) {
      collectSources(p, out);
      continue;
    }
    if (!/\.(ts|svelte)$/.test(name)) continue;
    if (/\.test\.ts$/.test(name)) continue; // 测试文件不算实现
    out.push(p);
  }
  return out;
}

/**
 * 去掉注释后的源码。
 *
 * ⚠️ **必须去**：`main.ts` / `dispatcher.ts` / `registry.ts` 的注释里都写了
 * `registerHandler("chat.abort")` 这种**举例**。不去注释，把真实调用删掉
 * 测试照样绿 —— 那就成了「假绿」，比没有测试更糟。
 *
 * 实现是有意的朴素状态机（不追求完美 JS 词法分析）：只为正确跳过
 * `//` 行注释和 `/* *\/` 块注释，够用即可。字符串里的 `//`（如 URL）会让
 * 该行剩余部分被当注释 —— 那些行不含 `registerHandler`，不影响本判据。
 */
function stripComments(code: string): string {
  const out: string[] = [];
  let inBlock = false;
  for (const rawLine of code.split(/\r?\n/)) {
    let line = rawLine;
    if (inBlock) {
      const end = line.indexOf("*/");
      if (end === -1) continue;
      line = line.slice(end + 2);
      inBlock = false;
    }
    // 只要第一个 `/*` 出现在第一个 `//` 之前，就当块注释开始
    const block = line.indexOf("/*");
    const lineC = line.indexOf("//");
    if (block !== -1 && (lineC === -1 || block < lineC)) {
      const before = line.slice(0, block);
      const end = line.indexOf("*/", block);
      if (end === -1) {
        inBlock = true;
        line = before;
      } else {
        line = before + line.slice(end + 2);
      }
    }
    const cut = line.indexOf("//");
    if (cut !== -1) line = line.slice(0, cut);
    out.push(line);
  }
  return out.join("\n");
}

/**
 * 源码里所有 `registerHandler("id", ...)` 的字面量 id。
 *
 * ⚠️ **只认字符串字面量**。`registerHandler(id, fn)` 传变量的一律不算 ——
 * 这正是想要的严格度：变量形式没法静态确认是哪个命令，
 * 会让所有命令都「看起来注册了」。
 */
function registeredIds(): Set<string> {
  const ids = new Set<string>();
  const re = /registerHandler\s*\(\s*["'`]([^"'`]+)["'`]/g;
  for (const file of collectSources(SRC_ROOT)) {
    const code = stripComments(readFileSync(file, "utf8"));
    for (const m of code.matchAll(re)) ids.add(m[1]);
  }
  return ids;
}

describe("热键接线契约（issue #741）", () => {
  /** 带默认键位的命令 —— 这些「按了应该有反应」 */
  const withDefault = COMMANDS.filter((c) => c.defaultCombo).map((c) => c.id);

  it("SRC_ROOT 指向 `src/` —— 否则整个测试都是假绿", () => {
    /*
     * ⚠️ 这条是**元测试**，它防的是「扫错目录」：
     * collectSources 返回空数组（或扫到别处）时，下面「每个命令都有 registerHandler」
     * 会**因为什么都没扫到而全绿** —— 绿得毫无意义。
     *
     * 用 `existsSync` 直查一个**必须存在**的文件，不扫全树：
     * 元测试自己不能慢 —— 它要是也超时，就保护不了任何东西（已经踩过一次）。
     */
    expect(existsSync(join(SRC_ROOT, "main.ts"))).toBe(true);
    expect(existsSync(join(SRC_ROOT, "lib", "hotkeys", "registry.ts"))).toBe(true);
    // 反向：不能退到项目根（那里也有 src/，但 main.ts 不在根）
    expect(existsSync(join(SRC_ROOT, "node_modules"))).toBe(false);
  });

  it("命令表里至少有一个带键位的命令 —— 否则下面的断言是空的", () => {
    expect(withDefault.length).toBeGreaterThan(0);
  });

  it("每个带默认键位的命令，源码里都有 registerHandler 调用", () => {
    const registered = registeredIds();
    const missing = withDefault.filter((id) => !registered.has(id));

    // 报错信息要**直接给出修法**，不然看 CI 的人还得回来读这个文件
    expect(
      missing,
      missing.length === 0
        ? ""
        : `这些命令在 registry.ts 里带着 defaultCombo，但全仓找不到 registerHandler("..."):\n` +
            missing.map((id) => `  · ${id}`).join("\n") +
            `\n\n两种修法：\n` +
            `  A) 补上执行体（不依赖组件的话放 main.ts，依赖组件 context / 局部 store 的放 HotkeyHost.svelte）\n` +
            `  B) 把 registry.ts 里它的 defaultCombo 改回 null（「没绑」比「绑了没反应」诚实）\n\n` +
            `⚠️ 2026-11-11 的 App2 转正就是这么丢了 4 个调用，键位死了 9 天没人发现。`,
    ).toEqual([]);
  });

  /**
   * 反向：**不许出现「注册了但命令表里没有」的孤儿**。
   *
   * 判据比较宽松（只警告不失败）—— 因为 `registerHandler` 将来可能被
   * 别的表（面板 / 快捷键之外）复用。但现在它是热键专用，所以留一条提示。
   */
  it("登记的 id 都应该在命令表里（拼写错误 / 命令被删了）", () => {
    const known = new Set(COMMANDS.map((c) => c.id));
    const orphans = [...registeredIds()].filter((id) => !known.has(id));
    expect(
      orphans,
      orphans.length === 0
        ? ""
        : `这些 registerHandler 的 id 在 COMMANDS 里不存在（拼错？命令被删？）：${orphans.join(", ")}`,
    ).toEqual([]);
  });
});

describe("stripComments（上面那条测试的地基）", () => {
  it("行注释里的 registerHandler 不算数", () => {
    const code = `// registerHandler("fake", fn)\nreal();`;
    expect(stripComments(code)).not.toContain("registerHandler");
  });

  it("块注释里（含跨行）的 registerHandler 不算数", () => {
    const code = `/*\n * registerHandler("fake", fn)\n */\nreal();`;
    expect(stripComments(code)).not.toContain("registerHandler");
  });

  it("真代码里的 registerHandler 保留", () => {
    const code = `  store.registerHandler("chat.abort", () => {});`;
    expect(stripComments(code)).toContain(`registerHandler("chat.abort"`);
  });

  it("块注释结束后同一行的真代码保留", () => {
    const code = `/* x */ store.registerHandler("a", fn);`;
    expect(stripComments(code)).toContain(`registerHandler("a"`);
  });
});
