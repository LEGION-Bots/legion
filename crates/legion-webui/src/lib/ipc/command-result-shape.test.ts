/**
 * ⭐ **跨语言契约检查：IPC 返回结构体的键名形式**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要这条（2026-11-26，`#155` 在场阈值存不住的元凶）
 * ══════════════════════════════════════════════════════════════
 *
 * `#[tauri::command]` 的 wrapper 只把**参数名**转 camelCase
 * （见 `command-args.test.ts`）。**返回值不转** —— 返回值用结构体自己的
 * serde 属性。少了 `#[serde(rename_all = "camelCase")]`，
 * Rust 就按字段名原样吐 `idle_secs` / `threshold_secs`，
 * 而契约和前端读的是 `idleSecs` / `thresholdSecs`。
 *
 * 后果不是报错，是**静默 undefined**：
 * - `thresholdIndex(undefined) = -1` ⇒ 设置页六档一个都不选中
 *   ⇒ 用户以为「设置没持久化」（其实是读回来时丢的）
 * - `formatDuration(undefined) = NaN` ⇒ 自检行「最后操作 **NaN** 分钟前」
 *
 * 同型前科：`#659`（`AccountInfo` 5 个字段静默 undefined）、
 * `#774`（providers DTO 少一行，设置页填了却说没填）。
 * 这已经是**第三次**，所以不只修一处，加一道闸门。
 *
 * ## 为什么现有的测试全都抓不到
 *
 * 同 `command-args.test.ts` 文件头：**mock adapter 是手写的，它按契约吐
 * camelCase** ⇒ 快通道（vitest + Chromium）两边互相印证，一路绿灯；
 * 真 Rust 的 serde 输出从来没被任何测试比过。
 * 唯一的守法是**静态比对两边**：这条测试干的就是这个。
 *
 * ## 判据
 *
 * 1. 收集所有带 `#[tauri::command]` 的函数，取它的**返回类型**
 *    （`Result<T, E>` 剥一层 ⇒ `T`）。
 * 2. 返回类型里出现的、**本仓定义的结构体**，才检查。
 * 3. 该结构体**有多词字段**（`snake_case` 里带 `_`）且**没有**
 *    `rename_all = "camelCase"` ⇒ 红。
 *
 * ## ⚠️ 为什么只查「有多词字段」的
 *
 * 单词字段（`presence` / `manual` / `count`）转不转都一样，没有坑。
 * 查它们只会制造噪音，最后没人看这条测试 —— 那就是空壳闸门。
 *
 * ## ⚠️ 为什么必须只扫 `#[...]` 属性、不能扫整段文本
 *
 * `PresenceView` 的文档注释里**写着** ``rename_all = "camelCase"``（讲事故）。
 * 若用窗口文本匹配，那个**只写在注释里**的结构体会被误判成「已有」——
 * 闸门看着绿，实际一行属性都没有。这是「判据本身没量」的典型写法，
 * 所以这里只收集紧邻的 `#[...]` 属性块（含多行续行），不碰注释。
 *
 * ## ⚠️ 可见性不是免检牌（#1608）
 *
 * 旧口径只收 `pub struct` + `pub` 字段 + `pub fn` 命令 —— 于是
 * `struct BuildInfo`（私有结构体、字段没写 pub）整个没被扫到，
 * 掉了 `rename_all` 也没人叫。 `#[tauri::command]` 返回什么跟 `pub` 与否无关，
 * 所以现在三个正则的 `pub` 都是**可选**的。
 *
 * ## ⚠️ 已知不覆盖
 *
 * - **非** `#[tauri::command]` 的 serde 类型（如落盘缓存 `CachedAvailable`）
 *   —— 它们不走 IPC，snake_case 是**自洽的**（Rust 自己写自己读）。
 *   硬加 `rename_all` 反而会让老缓存文件读不回来。
 * - 枚举的 `rename_all`、逐字段 `#[serde(rename)]` 的等价写法。
 *   遇到再补，别为了「看起来全覆盖」写一堆没验过的分支。
 */

import { describe, expect, it } from "vitest";

/** 所有 Rust 源文件（Vite 构建期读进来，同 `command-args.test.ts`）。 */
const RUST_SOURCES: Record<string, string> = import.meta.glob("/src-tauri/src/**/*.rs", {
  query: "?raw",
  import: "default",
  eager: true,
});

type StructDef = {
  name: string;
  file: string;
  /** 紧邻的 `#[...]` 属性块（**不含**文档注释）。 */
  attrs: string;
  /** 带下划线的字段（`pub` 与否都算 —— 私有结构体也走 IPC）。 */
  multiWordFields: string[];
};

/** 括号净增量（属性多行续行要用）。 */
function parenDelta(s: string): number {
  let d = 0;
  for (const c of s) {
    if (c === "(" || c === "[") d++;
    else if (c === ")" || c === "]") d--;
  }
  return d;
}

/**
 * 收集 `lines[i]` 紧邻上方的 `#[...]` 属性块。
 *
 * ⚠️ 只认以 `#[` 开头的行，遇到文档注释 / 空行就停 ——
 *    否则会把注释里提到的 `rename_all` 当成真属性。
 */
function collectAttrs(lines: string[], structLine: number): string {
  const out: string[] = [];
  let open = 0;
  for (let i = structLine - 1; i >= 0; i--) {
    const t = lines[i].trim();
    if (open > 0) {
      out.unshift(t);
      open += parenDelta(t);
      continue;
    }
    if (t.startsWith("#[")) {
      out.unshift(t);
      open += parenDelta(t);
      continue;
    }
    break;
  }
  return out.join("\n");
}

/** 解析本仓所有 `struct`（`pub` 与否都算 —— `pub` 只是可见性，不是免检牌）。 */
function parseStructs(sources: Record<string, string>): Map<string, StructDef> {
  const out = new Map<string, StructDef>();
  for (const [file, src] of Object.entries(sources)) {
    const lines = src.split("\n");
    for (let i = 0; i < lines.length; i++) {
      const m = /^\s*(?:pub(?:\([^)]*\))?\s+)?struct (\w+)/.exec(lines[i]);
      if (!m) continue;
      const name = m[1];

      const multiWordFields: string[] = [];
      for (let k = i + 1; k < lines.length; k++) {
        if (/^\}/.test(lines[k])) break;
        const f = /^\s*(?:pub(?:\([^)]*\))?\s+)?(\w+)\s*:/.exec(lines[k]);
        if (f && f[1].includes("_")) multiWordFields.push(f[1]);
      }

      out.set(name, { name, file, attrs: collectAttrs(lines, i), multiWordFields });
    }
  }
  return out;
}

/**
 * 取 `T<A, B, C>` 的顶层参数（按深度切，不切嵌套里的逗号）。
 * 例：`Result<Vec<Foo>, String>` ⇒ `["Vec<Foo>", "String"]`
 */
function genericArgs(t: string): string[] {
  const start = t.indexOf("<");
  if (start < 0) return [];
  const args: string[] = [];
  let depth = 0;
  let from = start + 1;
  for (let i = start; i < t.length; i++) {
    const c = t[i];
    if (c === "<") depth++;
    else if (c === ">") {
      depth--;
      if (depth === 0) {
        args.push(t.slice(from, i).trim());
        break;
      }
    } else if (c === "," && depth === 1) {
      args.push(t.slice(from, i).trim());
      from = i + 1;
    }
  }
  return args;
}

/** `Result<T, E>` ⇒ `T`（只剥最外层一层）。 */
function unwrapResult(t: string): string {
  const head = t.trim();
  if (!/^Result\s*</.test(head)) return head;
  return genericArgs(head)[0] ?? head;
}

type CommandReturn = { cmd: string; file: string; retType: string };

/** 收集所有 `#[tauri::command]` 的返回类型。 */
function parseCommandReturns(sources: Record<string, string>): CommandReturn[] {
  const out: CommandReturn[] = [];
  for (const [file, src] of Object.entries(sources)) {
    const lines = src.split("\n");
    for (let i = 0; i < lines.length; i++) {
      if (!/^\s*#\[tauri::command/.test(lines[i])) continue;

      // 往下找签名起点（`pub` 与否都算；`#[tauri::command]` 也可以挂在私有 `fn` 上）
      const sigRe = /^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+(\w+)/;
      let j = i + 1;
      while (j < lines.length && !sigRe.test(lines[j])) j++;
      if (j >= lines.length) continue;
      const cmd = sigRe.exec(lines[j])![1];

      // 把签名拼全（多行参数），直到 `->` 与 `{` 都出现
      let sig = "";
      let k = j;
      while (k < lines.length && k < j + 40) {
        sig += lines[k] + "\n";
        if (/->/.test(sig) && lines[k].includes("{")) break;
        k++;
      }

      const ret = /->\s*([^{]+)\{/.exec(sig);
      if (!ret) continue; // 返回 `()` 的命令没有 `->`
      out.push({ cmd, file, retType: ret[1].trim() });
    }
  }
  return out;
}

const STRUCTS = parseStructs(RUST_SOURCES);
const COMMAND_RETURNS = parseCommandReturns(RUST_SOURCES);

/** 命令返回类型里引用到的、本仓定义的结构体。 */
function structsInReturns(): { cmd: string; file: string; struct: StructDef }[] {
  const out: { cmd: string; file: string; struct: StructDef }[] = [];
  const seen = new Set<string>();
  for (const { cmd, file, retType } of COMMAND_RETURNS) {
    const inner = unwrapResult(retType);
    const names = inner.match(/[A-Za-z_]\w*/g) ?? [];
    for (const n of names) {
      const def = STRUCTS.get(n);
      if (!def) continue;
      const key = `${cmd}:${n}`;
      if (seen.has(key)) continue;
      seen.add(key);
      out.push({ cmd, file, struct: def });
    }
  }
  return out;
}

describe("IPC 返回结构体的键名形式（跨层契约）", () => {
  const checked = structsInReturns();

  /**
   * ⭐ **阴性对照不能是空的** —— 闸门自己要有活干。
   *
   * 如果解析退化成什么都匹配不到，下面的用例会全绿而实际什么都没验
   * （2026-11-26 在 `#155` 上用 `position()` 量错了对象，教训同名）。
   * 所以先钉住「至少扫到这么多个」。
   */
  it("解析器真的扫到了东西（阴性对照不是空的）", () => {
    expect(Object.keys(RUST_SOURCES).length).toBeGreaterThan(5);
    expect(COMMAND_RETURNS.length).toBeGreaterThan(20);
    expect(checked.length).toBeGreaterThan(5);
  });

  it("多词字段的 IPC 返回结构体必须声明 rename_all = \"camelCase\"", () => {
    const bad = checked
      .filter(({ struct }) => struct.multiWordFields.length > 0)
      .filter(({ struct }) => !/rename_all\s*=\s*"camelCase"/.test(struct.attrs))
      .map(
        ({ cmd, file, struct }) =>
          `${file} → struct ${struct.name}（命令 ${cmd}）` +
          `\n    多词字段：${struct.multiWordFields.join(", ")}` +
          `\n    ⇒ 缺 #[serde(rename_all = "camelCase")]，前端会读到 undefined`,
      );

    expect(bad, bad.join("\n\n")).toEqual([]);
  });
});
