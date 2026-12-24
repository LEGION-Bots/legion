/**
 * ⭐ **跨语言契约检查：Rust 命令参数名 ↔ 前端传的 arg key**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要这条（2026-11-10，`submitMode` 存不住的元凶）
 * ══════════════════════════════════════════════════════════════
 * `#[tauri::command]` 生成的 wrapper 带 `rename_all = "camelCase"`
 * ⇒ Rust 的 `prefs_value` 会期待前端传 **`prefsValue`**。
 * 而当时契约和调用方传的是 `prefs` ⇒ key 对不上 ⇒ Tauri 报错
 * ⇒ 调用方的 `.catch()` 吞掉 ⇒ **设置永远存不下来，而所有测试全绿**。
 *
 * ## 为什么现有的测试全都抓不到
 *
 * mock adapter 只能对齐**契约**（它看不到 Rust 签名）⇒
 * 契约错、mock 跟着错，两边互相印证，vitest 一路绿灯。
 * Rust 侧的 18 条测试测的是 `preferences::save`（业务逻辑），
 * 碰不到命令宏生成的参数绑定。
 *
 * ⇒ 唯一能守住的是**静态比对两边**：这条测试干的就是这个。
 *
 * ## 判据（刻意宽松，避免误报）
 *
 * 只检查**多词参数**（`snake_case` 里带 `_` 的）—— 单词参数
 * （`bindings` / `text` / `id`）转不转都一样，没有坑。
 *
 * 对每个多词参数，要求它的 camelCase 形式**在前端源码里出现过**。
 * 这是必要条件不是充分条件（出现了不等于用在正确的命令上），
 * 但足以挡住「改名改一半」这类真实事故。
 *
 * ⚠️ 用 `import.meta.glob` 读文件而不是 `node:fs`：
 *    这个仓库没装 `@types/node`（`tsconfig` 只 include `src`），
 *    而 vite 的 glob 在 vitest 里本来就能用。
 */

import { describe, expect, it } from "vitest";

/** 所有 Rust 源文件的内容（Vite 在构建期就把它们读进来了） */
const RUST_SOURCES: Record<string, string> = import.meta.glob("/src-tauri/src/**/*.rs", {
  query: "?raw",
  import: "default",
  eager: true,
});

/** 前端源码全文（不含测试自己） */
const FRONTEND_SOURCES: Record<string, string> = import.meta.glob("/src/**/*.{ts,svelte}", {
  query: "?raw",
  import: "default",
  eager: true,
});

/** snake_case → camelCase（跟 Tauri 的 `rename_all = "camelCase"` 同规则） */
function toCamel(s: string): string {
  return s.replace(/_([a-z])/g, (_, c: string) => c.toUpperCase());
}

/**
 * 这些类型的参数由 Tauri **注入**，不从 JS 传 —— 不能算进「前端该传」。
 */
const INJECTED = ["AppHandle", "State<", "Window", "Webview"];

/**
 * ⚠️ **先有 Rust 命令、前端契约还没接**（有截止日的欠账，不是永久豁免）
 *
 * `board_*` 是 #1747（P1 后端）落的；前端契约 / 面板是 #1749（P3）。
 * 在 P3 接上 `contract.ts` 之前，它们的 camelCase 参数名在前端源码里本来就不存在。
 *
 * 🔚 **#1749 接上契约后把这份名单清空** —— 下面那条「欠账名单不许过期」会提醒：
 * 某个命令的多词参数已经全部出现在前端源码里（或命令本身没了）⇒ 豁免该删了。
 */
const PENDING_CONTRACT = new Set([
  "board_create_section",
  "board_add_member",
  "board_remove_member",
  "board_set_lead",
  "board_get_board",
  "board_read_post",
  "board_reply",
  "board_decide",
]);

type CommandParam = { command: string; param: string; camel: string };

/**
 * 从 Rust 源码里抠出 `#[tauri::command]` 的参数名。
 *
 * ⚠️ 手写解析而不是引依赖：这个文件只想回答一个问题，
 * 引个 syn / tree-sitter 反而让它变成需要维护的东西。
 * 解析失败（抠不出来）就**跳过**那个命令，不制造假红。
 */
function collectCommandParams(): CommandParam[] {
  const out: CommandParam[] = [];

  for (const source of Object.values(RUST_SOURCES)) {
    const lines = source.split("\n");
    for (let i = 0; i < lines.length; i++) {
      if (!lines[i].includes("#[tauri::command")) continue;

      // 往下找 fn 行（中间可能隔着文档注释 / 属性）
      let j = i + 1;
      while (j < lines.length && !/\bfn\s+\w+/.test(lines[j])) j++;
      const nameMatch = /\bfn\s+(\w+)/.exec(lines[j] ?? "");
      if (!nameMatch) continue;

      // 收集参数块（括号要配平 —— 类型里有 `State<'_, X>` 的尖括号）
      let buf = lines[j];
      let k = j;
      let depth = buf.split("(").length - buf.split(")").length;
      while (depth > 0 && k + 1 < lines.length) {
        k++;
        buf += "\n" + lines[k];
        depth += lines[k].split("(").length - lines[k].split(")").length;
      }
      if (depth !== 0) continue; // 没配平 ⇒ 解析不了，跳过

      const inner = buf.slice(buf.indexOf("(") + 1, buf.lastIndexOf(")"));
      // 按顶层逗号切（尖括号 / 括号里的逗号不算）
      const parts: string[] = [];
      let cur = "";
      let d = 0;
      for (const ch of inner) {
        if ("<([".includes(ch)) d++;
        else if (">)]".includes(ch)) d--;
        if (ch === "," && d === 0) {
          parts.push(cur);
          cur = "";
        } else cur += ch;
      }
      if (cur.trim()) parts.push(cur);

      for (const rawPart of parts) {
        // 去掉行内注释再取 `name:`
        const part = rawPart.replace(/\/\/[^\n]*/g, "").trim();
        const m = /^(\w+)\s*:/.exec(part);
        if (!m) continue;
        const param = m[1];
        if (param.startsWith("_")) continue;
        if (INJECTED.some((h) => part.includes(h))) continue;
        out.push({ command: nameMatch[1], param, camel: toCamel(param) });
      }
      i = k;
    }
  }
  return out;
}

/** 前端源码全文（快通道 / 真适配器 / 组件，不含测试） */
function frontendSource(): string {
  return Object.entries(FRONTEND_SOURCES)
    .filter(([path]) => !path.includes(".test."))
    .map(([, text]) => text)
    .join("\n");
}

describe("Rust 命令参数名 ↔ 前端 arg key", () => {
  it("解析得出命令参数（解析器本身是好的，否则下面那条会是假绿）", () => {
    const params = collectCommandParams();
    // 光靠「断言为空也不报错」会掩盖解析器坏掉 —— 这里要个下界
    expect(params.length).toBeGreaterThan(20);
    // 已知的多词参数必须被扫到（挑一个稳定的）
    expect(params.some((p) => p.command === "agent_submit_message" && p.param === "agent_id")).toBe(
      true
    );
  });

  /**
   * ⭐ 核心断言：多词参数的 camelCase 必须在前端源码里出现过。
   *
   * `prefs_value → prefsValue` 这条当年就没出现 ⇒ 这条测试会红。
   */
  it("多词参数的 camelCase 形式必须被前端使用（#308 的坑）", () => {
    const fe = frontendSource();
    const missing = collectCommandParams()
      .filter((p) => p.param.includes("_"))
      .filter((p) => !fe.includes(p.camel))
      .filter((p) => !PENDING_CONTRACT.has(p.command))
      .map((p) => `${p.command}.${p.param}（前端应传 ${p.camel}）`);

    expect(missing).toEqual([]);
  });

  it("欠账名单不许过期（PENDING_CONTRACT 里每条要么还没接、要么该删）", () => {
    const fe = frontendSource();
    const multiword = collectCommandParams().filter((p) => p.param.includes("_"));
    const stale = [...PENDING_CONTRACT].filter((cmd) => {
      const params = multiword.filter((p) => p.command === cmd);
      // 命令没了，或它的多词参数已经全部出现在前端源码里 ⇒ 豁免到期
      return params.length === 0 || params.every((p) => fe.includes(p.camel));
    });
    expect(stale).toEqual([]);
  });
});
