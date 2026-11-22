/**
 * ⭐ **跨语言契约检查：前端 `Commands` 的命令名 ↔ Rust 里真实存在 + 真注册**
 *
 * ══════════════════════════════════════════════════════════════
 * 为什么需要这条（`command-args.test.ts` 管不到这一半）
 * ══════════════════════════════════════════════════════════════
 * 同目录的 `command-args.test.ts` 只验**参数名**（`prefs_value → prefsValue`）。
 * **命令名一个都没人管**，而它坏掉的方式更毒：
 *
 * - Tauri 2 **不做命令名大小写转换**（见 `naming.ts`）—— 前端 `paymentPlans`
 *   必须在适配器里转成 `payment_plans` 才能命中 Rust 函数。
 * - 转了之后**对不对**，取决于 Rust 那边**有没有这个函数**、以及
 *   `tauri::generate_handler![]` 里**有没有注册**。两件事都在 `.rs` 里，
 *   vitest 看不见。
 * - mock 适配器更看不见 —— 它只能对齐 `contract.ts`，契约错它就跟着错，
 *   两边互相印证，快通道一路绿灯。
 *
 * ⇒ 唯一能守的是**静态比对三边**：`contract.ts` 的 `Commands` 字段、
 *   `#[tauri::command] fn` 的函数集、`generate_handler![]` 的注册表。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 这个文件的解析器自己出过一次「P0 假警报」
 * ══════════════════════════════════════════════════════════════
 * 第一版用 `split(",")` 切 `generate_handler![]` 的列表，断言报红说四个命令
 * 没注册 —— 去 `main.rs` 逐个核，**四个全在**：
 *
 * ```rust
 * // ⭐ 构建模式原语（issue #486 §5.2）—— 前端不许自己判 dev/release
 * build_info,
 * ```
 *
 * **注释行末尾没有逗号** ⇒ `split(",")` 把注释和命令连成一段 ⇒ `trim()`
 * 后不是纯标识符 ⇒ 被当垃圾丢掉。而这四个恰好都紧贴一行注释 ——
 * 不是巧合，重要命令才有人写注释。
 *
 * 那两个命令里的 `payment_plans` 是**付钱路径**。那次要是没核就报出去，
 * 就是一个「付钱路径命令没注册」的 P0 假警报。
 *
 * ⇒ 本文件因此有三条硬纪律，改动时别省：
 *   1. **先剥行注释，再切逗号**（`stripLineComments`）
 *   2. **解析不出来的条目不许静默丢弃** —— 收集到 `unparsed` 并断言为空。
 *      静默丢弃 = 假绿 / 假红，两者都是灾难。
 *   3. **必须有自检**（下面 `describe("解析器自检")` 那两节）——
 *      没有自检的跨语言解析测试是假绿温床。
 *
 * ══════════════════════════════════════════════════════════════
 * 判据来源
 * ══════════════════════════════════════════════════════════════
 * 命令名 + 参数名的真实形状不是猜的，2026-11-21 在**真 Tauri 壳**里用 CDP
 * 调 `__TAURI_INTERNALS__.invoke` 做过 A/B 对照（证据在 issue #814）：
 *
 * | 调用 | 结果 |
 * |---|---|
 * | `invoke("payment_plans")` | ✅ 4 档数据 |
 * | `invoke("paymentPlans")` | ❌ `Command paymentPlans not found` |
 * | `invoke("payment_order", { orderNo })` | ✅ 接受 |
 * | `invoke("payment_order", { order_no })` | ❌ `missing required key orderNo` |
 */

import { describe, expect, it } from "vitest";
import { toSnake } from "./naming";

/**
 * 所有 Rust 源文件（Vite 在构建期读进来）。
 *
 * ⚠️ 用 `import.meta.glob` 而不是 `node:fs`：这个仓库没装 `@types/node`
 * （`tsconfig` 只 include `src`），vite 的 glob 在 vitest 里本来就能用。
 */
const RUST_SOURCES: Record<string, string> = import.meta.glob("/src-tauri/src/**/*.rs", {
  query: "?raw",
  import: "default",
  eager: true,
});

/** 契约原文（要自己解析 `interface Commands` 的一级字段） */
const CONTRACT_TEXT: string =
  Object.values(
    import.meta.glob("/src/lib/ipc/contract.ts", {
      query: "?raw",
      import: "default",
      eager: true,
    }) as Record<string, string>
  )[0] ?? "";

// ══════════════════════════ 解析器 ══════════════════════════

/**
 * 剥掉 `//` 行注释（够用即可，不追求完整 Rust 词法）。
 *
 * 为什么不用正则 `\/\/.*$`：字符串字面量里的 `//`（URL）会被误伤。
 * 这里跟踪双引号状态；Rust 的 `'a` 生命周期不处理 —— 这个函数的输入
 * 只有 `generate_handler![]` 的块，那里不会出现 char/生命周期。
 */
function stripLineComments(text: string): string {
  return text
    .split("\n")
    .map((line) => {
      let inString = false;
      for (let i = 0; i < line.length; i++) {
        const ch = line[i];
        if (ch === '"' && line[i - 1] !== "\\") inString = !inString;
        if (!inString && ch === "/" && line[i + 1] === "/") return line.slice(0, i);
      }
      return line;
    })
    .join("\n");
}

/**
 * 从 `contract.ts` 抽出 `interface Commands` 的**一级字段名**。
 *
 * 一级 = 花括号深度恰好为 1。二级往上（参数/返回类型里的字段）不算。
 * 不依赖缩进宽度 —— 按深度算，格式化改了也不误伤。
 */
function contractCommandNames(): string[] {
  const start = CONTRACT_TEXT.indexOf("export interface Commands {");
  if (start < 0) return [];

  const names: string[] = [];
  let depth = 0;
  for (const line of CONTRACT_TEXT.slice(start).split("\n")) {
    if (depth === 1) {
      // 一级字段形如 `  paymentPlans: { args: ...; result: ... };`
      // 也认 `?:`（可选）和末尾无分号的写法
      const m = /^\s+([A-Za-z_$][\w$]*)\s*[?:]/.exec(line);
      if (m) names.push(m[1]);
    }
    depth += (line.match(/\{/g) ?? []).length;
    depth -= (line.match(/\}/g) ?? []).length;
    if (depth <= 0 && names.length > 0) break; // interface 结束
  }
  return names;
}

/** 所有 `#[tauri::command]` 标注的 Rust 函数名 */
function rustCommandFns(): Set<string> {
  const out = new Set<string>();
  for (const src of Object.values(RUST_SOURCES)) {
    const lines = src.split("\n");
    for (let i = 0; i < lines.length; i++) {
      if (!lines[i].includes("#[tauri::command")) continue;
      // 属性之后往下找函数签名（中间可能隔着文档注释 / 其它属性）
      let j = i;
      while (j < lines.length && !/\bfn\s+[A-Za-z_]\w*/.test(lines[j])) j++;
      const m = /\bfn\s+([A-Za-z_]\w*)/.exec(lines[j] ?? "");
      if (m) out.add(m[1]);
    }
  }
  return out;
}

type Handlers = {
  /** 注册表里的命令名（已取路径最后一段：`cmds::foo` → `foo`） */
  names: string[];
  /** ⚠️ 解析不出来的条目 —— 必须为空，否则静默漏检 */
  unparsed: string[];
  /**
   * 「紧贴一行注释」的条目。
   *
   * 这不是装饰：上一版解析器正是在这里出过假阳性（见文件头）。
   * 自检要断言**这些条目必须被解析出来** —— 换成别的实现也能测到同一个坑。
   */
  afterComment: string[];
};

/** 解析 `tauri::generate_handler![]` */
function registeredHandlers(): Handlers {
  const entry = Object.entries(RUST_SOURCES).find(([, text]) => text.includes("generate_handler!"));
  if (!entry) return { names: [], unparsed: [], afterComment: [] };

  const src = entry[1];
  const open = src.indexOf("generate_handler![");
  if (open < 0) return { names: [], unparsed: [], afterComment: [] };

  // 找到与 `[` 配平的 `]`
  let depth = 0;
  let end = -1;
  for (let i = open + "generate_handler!".length; i < src.length; i++) {
    if (src[i] === "[") depth++;
    else if (src[i] === "]") {
      depth--;
      if (depth === 0) {
        end = i;
        break;
      }
    }
  }
  if (end < 0) return { names: [], unparsed: [], afterComment: [] };

  const block = src.slice(open, end + 1);

  // ⭐ 先剥注释再切 —— 就是这一步省掉，导致过「注释末尾没逗号」把命令吞掉
  const stripped = stripLineComments(block);

  // 「紧贴注释」的条目：剥注释前，该条目前面最近的非空行以 `//` 开头
  const afterComment: string[] = [];
  const rawLines = block.split("\n");
  for (let i = 0; i < rawLines.length; i++) {
    const m = /^\s*([A-Za-z_]\w*)\s*,?\s*$/.exec(rawLines[i]);
    if (!m) continue;
    for (let k = i - 1; k >= 0; k--) {
      const prev = rawLines[k].trim();
      if (prev === "") continue;
      if (prev.startsWith("//")) afterComment.push(m[1]);
      break;
    }
  }

  const names: string[] = [];
  const unparsed: string[] = [];
  for (const raw of stripped.split(",")) {
    const s = raw
      .replace(/generate_handler!\s*\[/g, "")
      .replace(/[\s[\]]+/g, "")
      .trim();
    if (!s) continue;
    const m = /^(?:[A-Za-z_]\w*::)*([A-Za-z_]\w*)$/.exec(s);
    if (m) names.push(m[1]);
    else unparsed.push(s);
  }

  return { names, unparsed, afterComment };
}

// ══════════════════════════ 测试 ══════════════════════════

describe("解析器自检（没有这节，下面的断言全是假绿）", () => {
  it("三边都解析出了东西，数量级对得上", () => {
    const contract = contractCommandNames();
    const rustFns = rustCommandFns();
    const handlers = registeredHandlers();

    // 光靠「空集合也不报错」会掩盖解析器坏掉 —— 要下界
    expect(contract.length).toBeGreaterThan(50);
    expect(rustFns.size).toBeGreaterThan(50);
    expect(handlers.names.length).toBeGreaterThan(50);
  });

  it("`generate_handler![]` 里没有解析不出来的条目（不许静默丢）", () => {
    // ⚠️ 这条红了的意思是「解析器跟不上 Rust 的新写法了」，
    //    **不是**「有命令没注册」。别去改 Rust，改解析器。
    expect(registeredHandlers().unparsed).toEqual([]);
  });

  it("紧贴注释的注册项必须被解析出来（上一版解析器就栽在这）", () => {
    const handlers = registeredHandlers();
    // main.rs 里确实存在这种形态（重要命令才有人写注释）
    expect(handlers.afterComment.length).toBeGreaterThan(0);

    const missing = handlers.afterComment.filter((n) => !handlers.names.includes(n));
    expect(missing, `这些命令紧贴注释、被解析器吞掉了：${missing.join(", ")}`).toEqual([]);
  });

  it("付钱路径的三个命令被解析到了（#655 的命根子）", () => {
    const rustFns = rustCommandFns();
    for (const cmd of ["payment_plans", "create_payment_order", "payment_order"]) {
      expect(rustFns.has(cmd), `Rust 里找不到 #[tauri::command] fn ${cmd}`).toBe(true);
    }
    const handlers = registeredHandlers();
    for (const cmd of ["payment_plans", "create_payment_order", "payment_order"]) {
      expect(handlers.names.includes(cmd), `generate_handler![] 里没注册 ${cmd}`).toBe(true);
    }
  });
});

describe("前端 Commands ↔ Rust 命令名", () => {
  /**
   * ⭐ 核心 A：契约里的每个命令，转成 snake 之后**必须是真实存在的 Rust 函数**。
   *
   * 这条挡的是「契约写了、Rust 没写」（或者写了但改名了）。
   */
  it("契约的每个命令，`toSnake` 后都必须是 Rust 里真实存在的 `#[tauri::command] fn`", () => {
    const rustFns = rustCommandFns();
    const missing = contractCommandNames()
      .map((c) => ({ contract: c, snake: toSnake(c) }))
      .filter(({ snake }) => !rustFns.has(snake));

    expect(
      missing.map((m) => `${m.contract} → ${m.snake}（Rust 里没有这个命令）`),
      "契约有、Rust 没有 —— 前端调了必然 Command not found"
    ).toEqual([]);
  });

  /**
   * ⭐ 核心 B：同样的命令还必须**在 `generate_handler![]` 里注册**。
   *
   * 函数写了但没注册，Tauri 一样是 `Command not found` ——
   * 而这条比 A 更容易漏：`main.rs` 那个列表在另一个文件里。
   */
  it("契约的每个命令，`toSnake` 后都必须在 `generate_handler![]` 里注册", () => {
    const handlers = registeredHandlers();
    const missing = contractCommandNames()
      .map((c) => ({ contract: c, snake: toSnake(c) }))
      .filter(({ snake }) => !handlers.names.includes(snake));

    expect(
      missing.map((m) => `${m.contract} → ${m.snake}（没在 generate_handler! 注册）`),
      "契约有、注册表没有 —— 前端调了必然 Command not found"
    ).toEqual([]);
  });

  /**
   * ⭐ 自检 2：断言本身得有效。
   *
   * 编一个绝对不存在的命令名，必须能被上面那两条判据抓到 ——
   * 否则「断言永远为空 ⇒ 永远绿」，它就是摆设。
   */
  it("断言有效性：编一个不存在的命令名，必须被抓到", () => {
    const rustFns = rustCommandFns();
    const handlers = registeredHandlers();
    const bogus = "cet_probe_this_command_does_not_exist";

    expect(rustFns.has(bogus)).toBe(false);
    expect(handlers.names.includes(bogus)).toBe(false);
  });

  /**
   * ⭐ 负向验证过的形态：`toSnake` 变成原样返回（模拟「忘转」这个真实事故），
   * 上面的 A/B 会大面积变红 —— 2026-11-21 实测 94 个立刻显形。
   *
   * 这里不做注入（注入要改源码，测试里做不来），
   * 只断言「camelCase 与 snake_case 确实不同」这个前提成立 ——
   * 如果哪天所有命令都是单词，A/B 就变成永远绿的摆设，这条会提醒你。
   */
  it("前提成立：契约里确实存在多词命令（否则 A/B 退化成摆设）", () => {
    const multiWord = contractCommandNames().filter((c) => toSnake(c) !== c);
    expect(multiWord.length).toBeGreaterThan(10);
  });
});
