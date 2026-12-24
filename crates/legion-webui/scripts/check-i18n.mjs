#!/usr/bin/env node
/**
 * 硬编码 UI 文案校验 —— 拦「组件里写死中文」。
 *
 * ## 为什么要有这个脚本
 *
 * legion 原本有 **~120 处硬编码中文 UI 文案**，散在 19 个文件里。
 * 那意味着：**「多语言无处可去」** —— 想加英文得满仓翻。
 * （这正是煊说的「要提前弄好，别像 ides 那样」的由来。）
 *
 * 替换是一次的，但**人会继续写新的** ⇒ 规矩必须能自动执行
 * （同 `check-tokens.mjs` 的手法：让工具挡住，别靠自觉）。
 *
 * ## 判据
 *
 * - **UI 文案**（用户看得见）→ 必须走 `t().xxx`（消息表见 `src/lib/i18n/messages/`）
 * - **其它中文** → 豁免：夹具假数据 / 测试描述 / 注释 / 调试日志 /
 *   开发期界面 / 模拟的第三方页面
 *
 * ## 豁免机制（三类）
 *
 * | 类型 | 怎么写 | 用于 |
 * |---|---|---|
 * | **文件级** | 见下面 `EXEMPT_FILES` | 整个文件都是 dev 工具（probe / StateWall） |
 * | **区块级** | `<!-- i18n-exempt-start: 理由 -->` … `<!-- i18n-exempt-end -->` | 模拟第三方页面等成片区域 |
 * | **区块级（自动）** | `{#if ...isDev}` 块 | 开发面板（跟着 `isDev` 走，自带语义） |
 * | **行内** | 注 `i18n-exempt: 理由` | 个别例外 |
 *
 * 用法：`npm run check:i18n`
 */

import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
// ⚠️ Windows: `new URL(...).pathname` 给出 `/C:/...`（带前导斜杠），
//    拼上 join 就变 `C:\C:\...` ⇒ 这两个闸门在 Windows 上从来没真跑过。
import { fileURLToPath } from "node:url";

const ROOT = fileURLToPath(new URL("..", import.meta.url));
const SRC = join(ROOT, "src");

const CJK = /[\u4e00-\u9fff]/;
const EXEMPT_RE = /i18n-exempt/;

/**
 * 文件级豁免（整个文件不面向用户，或本就是数据）。
 * 匹配方式是 `includes`（所以 `fixtures.ts` 能盖住任何路径下的夹具）。
 */
const EXEMPT_FILES = [
  // 开发工具（试验台）
  "probe/",
  // 代码块查证页（2026-10-26）—— 跟 probe/ 同性质：**不进产品包**，
  // 里面全是「打印测量结果给开发者看」的中文，不是 UI 文案。
  "code-probe.ts",
  // 切会话落位查证页（2026-11-05，#191）—— 同性质：dev-only 挂载页，
  // 页面上的中文是「给开发者看的测量说明」，不是产品 UI。
  "chat-scroll-probe.ts",
  "lib/dev/ChatScrollProbe.svelte",
  // 耗时 ticker 状态墙（2026-11-09，#266）—— 同性质：dev-only 挂载页，
  // 页面上全是「三种状态各自的测量说明」，不进产品包。
  "elapsed-probe.ts",
  "lib/components/ElapsedProbe.svelte",
  // 电脑操控活跃检测 probe（2026-12-21，#1688）—— 同性质：dev-only 挂载页，
  // 页面上的中文是「按哪个按钮看哪个状态」的说明，不进产品包。
  "desktop-activity-probe.ts",
  // 快捷键 tip 查证页（2026-11-09，#304）—— 同性质：dev-only 挂载页。
  // 为什么需要它：`use:hotkeyTip` 是 DOM action，项目**没有 jsdom**
  // ⇒ 单测跑不了；只能像 code-probe 那样在真浏览器里挂最小页面验。
  "hotkey-tip-probe.ts",
  // mermaid 骨架高度查证页（2026-11-20，#693）—— 同性质：dev-only 挂载页。
  // 为什么需要它：这个结论**只有在真浏览器里能量**（`getBoundingClientRect`），
  // vitest 是 node 环境、没有布局引擎 ⇒ 「骨架多高、图出来后是否长高」永远测不到。
  // 页面上的中文是「给开发者看的测量表」，不进产品包。
  "mermaid-height-probe.ts",
  // 数学公式查证页（2026-12-03，#1345）—— 同性质：dev-only 挂载页。
  // 为什么需要它：类里那几条结论**只有在真浏览器里能量** ——
  //   ① 超宽公式到底有没有撑破气泡（`scrollWidth` vs `clientWidth`）
  //   ② KaTeX 字体有没有真的加载（`document.fonts` 里那 5 个家族）
  //   ③ 货币串有没有被误认成公式（看的是**渲染后的 DOM**，不是 tokenizer 中间态）
  // vitest 是 node 环境、没有布局引擎也没有字体 ⇒ 「撑没撑破」永远测不到。
  // 页面上的中文是「给开发者看的样本与测量结果」，不进产品包。
  "math-probe.ts",
  // 性能打点工具（2026-10-31）—— 同性质：阶段名只进 `console.table`，
  // **一个字符都不上屏**。中文标签是给开发者读日志用的。
  // ⚠️ 只豁免这一个文件；`App.svelte` 里的调用点**逐个注了 `i18n-exempt`**，
  //    因为那个文件里其余文案都是真 UI。
  "lib/perf.ts",
  // ⭐ 两个 shadcn 试穿稿的豁免已在 2026-11-11 删掉（文件物理删除、路由拆了）。
  //    （历史：`DemoShadcn` 的 `/demo`、`DemoSidebarSettings` 的 `/demo-sidebar`）
  // ⭐ `App2.svelte` 的豁免已在 2026-11-11 转正时删掉 ——
  //    它改名成了 `App.svelte`，里面的文案逐条换成了 `t()`。
  //    （历史：那是「按 shadcn sidebar-07 搭的三栏骨架」，数据全假。）
  // 开发期界面
  "lib/components/StateWall.svelte",
  "lib/components/ManagersPanel.svelte",
  // 夹具假数据（是数据，不是文案）
  //
  // ⭐ #1555：这一条原来是 `"fixtures.ts"`（`includes` 匹配 ⇒ 盖住任意路径下
  //    叫这个名的文件）。但 `lib/workbench/fixtures.ts` 里住着**真 UI 数据**
  //    （启动台 app 卡片的 name / src）—— 它被豁免、中文硬编码就从闸门眼底溜过去了。
  //    ⇒ 改成只豁免两个确实全是假数据的：
  //      · `lib/chat/fixtures.ts`（假对话）
  //      · `lib/document/fixtures.ts`（假文档）
  //    `lib/workbench/fixtures.ts` 不再豁免 —— 里面确实假的 `AGENTS` 那段
  //    自己注 `i18n-exempt-start/end`（区块豁免）。
  "lib/chat/fixtures.ts",
  "lib/document/fixtures.ts",
  // ⭐ App2 骨架的假消息（2026-11-11）。
  //
  // 跟 `fixtures.ts` 同性质：里面是**假的聊天内容**（问行数、看文件大小这种），
  // 是给 `ChatPane2` 喂数据看形状用的，不是产品 UI 文案。
  //
  // ⚠️ 这个文件在接真 store 那天就删掉（`ChatPane2` 改成从 chat store 拿消息）。
  "app2/fake-messages.ts",
  "mock-adapter.ts",
  // 宣传片演示夹具（2026-12-19）—— 里面全是**假人设 / 假对话 / 假待办**（数据，
  // 不是 UI 文案），跟 `mock-adapter.ts` 同性质。只有 `?promo=1` 的快通道会读到它。
  "lib/ipc/promo-fixture.ts",
  // todo 的假后端：里面是**假任务内容**（"买猫粮"这种），跟 fixtures.ts 同性质。
  // ⚠️ 只有 `mock.ts` 豁免；`TodoPanel.svelte` / `store.svelte.ts` 里**没有**豁免，
  //    那些是真 UI 文案，走 t()。
  "lib/todo/mock.ts",
  // 模型供应商的假后端（#614）：里面是**假网关名 / 假地址 / 假错误文案**，
  // 跟 `todo/mock.ts` 同性质（夹具数据，不是 UI 文案）。
  // ⚠️ 只有 `mock.ts` 豁免；设置页那几个 `.svelte` 里**没有**豁免，那些走 t()。
  "lib/providers/mock.ts",
  // 闹钟的假后端（#1277）：里面是**假闹钟名 / 假 prompt**，跟 `todo/mock.ts` 同性质。
  // ⚠️ 只有 `mock.ts` 豁免；`SchedulePanel.svelte` / `store.svelte.ts` 里**没有**豁免，
  //    那些是真 UI 文案，走 t()。
  //
  // ⭐ **全仓只留这一处豁免。** 这一条两边各自加过一遍（他加这条、我在
  //    同一位置也加了），合并时确认只留一处：两处都留 ⇒ 其中一处是死代码，
  //    将来有人删了另一个以为没用 ⇒ 静默失效。当时那边另有一份**文件内区块豁免**，
  //    已撤，原因写在 `lib/schedule/mock.ts` 的注释里。判据：`check:i18n` 绿。
  "lib/schedule/mock.ts",
  // 部门白板的假后端（#1749）：假章程 / 假公告 / 假 propose，跟 `todo/mock.ts` 同性质。
  // ⚠️ 只有 `mock.ts` 豁免；`BoardPanel.svelte` / 弹窗 / `store.svelte.ts` 不豁免，那些走 t()。
  "lib/board/mock.ts",
  // ⭐ `lib/mcp/mock-installed.ts` 已删（2026-11-14，#473 S3）——
  //    已安装列表接上真 IPC 了，假后端**整个消失**（注释里当初预告的就是这一步）。
  //    `breakdown` / `CostBreakdown` 搬进了 `lib/mcp/model.ts`（那是纯函数，该在的地方）。
  // ⭐ `lib/mcp/mock-sources.ts` 已删（2026-11-14，#473 S4）——
  //    订阅视图接上真 IPC 了，假源数据整个消失。
  //    里面那个 `SOURCE_LABELS`（"内置精选" / "官方 Registry"）是**真 UI 文案**，
  //    一直靠这条豁免绕过 i18n —— 搬进 `t().mcp.sourceBuiltin/sourceOfficial` 了。
  // MCP 官方源的技术诊断（2026-11-10，#355 P4）—— **这一条跟上面几条性质不同，说明白**。
  //
  // 里面是 4 条 `throw new Error(...)`：HTTP 状态码、超时秒数、被挡住的可能。
  // 它们经 `hubError` **确实会显示在界面的错误条里**（不是纯日志）。
  //
  // 为什么还是豁免：
  //   `hub/` 是**数据层**，不该 import i18n（判定逻辑跟语言无关）。
  //   而这些文案的本质是**技术诊断细节**（`HTTP 503` / `连不上：fetch failed`），
  //   照原样显示比翻译有用 —— 用户拿着它去搜或报 issue。
  //   错误条的**框架文案**（「拉取失败」）在 `HubView` 里走 `t()`，那部分没豁免。
  //
  // ⚠️ **代价如实记下**：英文界面里这 4 条仍是中文。
  //   如果以后觉得碍眼，正确解法是让 Error 带一个 `kind` 码（`network` / `timeout` / `http`），
  //   UI 侧 `t().mcp.hubError[kind]` 映射，detail 另存。
  //   v1 不做：多一层机件，而这类错误是「网络出问题」时才出现。
  "lib/mcp/hub/official-source.ts",
  // i18n 自己（消息表就是中文）
  "lib/i18n/",
  // 宿主原语层：全是 `log()` 诊断 + 开发者 Error，**不显示给用户**
  // （对比：`runtimes.svelte.ts` 的 `noUiTool` 会显示在失败 overlay 里 ⇒ 那个要国际化）
  "lib/workbench/host.ts",
  // HTTP 适配层：全是**开发者错误**（throw Error → 进 console / 失败态），
  // 不是 UI 文案。真正的界面文案在 ViewerApp.svelte（那里走 t()）。
  "lib/ipc/http-adapter.ts",
];

/** 剥掉行尾 `//` 注释（跳过 URL 里的 `//`） */
function stripLineComment(line) {
  const m = line.match(/(?<![:\w])\/\//);
  return m ? line.slice(0, m.index) : line;
}

function walk(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    const p = join(dir, name);
    if (statSync(p).isDirectory()) out.push(...walk(p));
    else if (name.endsWith(".svelte") || name.endsWith(".ts")) out.push(p);
  }
  return out;
}

const problems = [];
let scanned = 0;

for (const file of walk(SRC)) {
  // ⚠️ Windows: `relative()` 给的是**反斜杠**（`lib\i18n\messages\zh.ts`），
  //    而下面的 `EXEMPT_FILES` 全写成**正斜杠**（`lib/i18n/`）⇒ `includes` 永远不匹配
  //    ⇒ **整个豁免机制在 Windows 上完全失效**，把所有豁免文件的中文全报成"硬编码"。
  //    实测（2026-10-25）：331 处全都是假阳性，其中 250 处来自 `lib/i18n/messages/zh.ts`
  //    （消息表本身就是中文！），其余是 mock.ts / ManagersPanel / probe/*——**全在豁免表里**。
  //    假阳性会让人习惯性无视这个闸门（劣币驱逐良币）⇒ 归一化成 `/` 再比。
  const rel = relative(SRC, file).split("\\").join("/");
  if (rel.includes(".test.")) continue;
  if (EXEMPT_FILES.some((e) => rel.includes(e))) continue;

  const lines = readFileSync(file, "utf8").split("\n");
  let inStyle = false;
  let devDepth = 0; // `{#if ...isDev}` 区块嵌套深度
  let exemptBlock = false; // `i18n-exempt-start/end` 显式区块
  let inHtmlComment = false; // 多行 `<!-- ... -->` 注释（Svelte template 区）
  let inBlockComment = false; // 多行 `/* ... */`（JS 块注释，含**无星号续行**的写法）

  for (let i = 0; i < lines.length; i++) {
    const raw = lines[i];
    const s = raw.trim();

    // 显式区块豁免
    if (/i18n-exempt-start/.test(raw)) {
      exemptBlock = true;
      continue;
    }
    if (/i18n-exempt-end/.test(raw)) {
      exemptBlock = false;
      continue;
    }
    if (exemptBlock) continue;

    // `{#if ...isDev}` 区块：跳过整块（跟着 isDev 走，自带语义）
    if (devDepth > 0) {
      if (/\{#if\b/.test(raw)) devDepth++;
      if (/\{\/if\}/.test(raw)) devDepth--;
      continue;
    }
    if (/\{#if\b[^}]*isDev/.test(raw)) {
      devDepth = 1;
      continue;
    }

    // 样式块里的中文只可能是注释，跳过
    if (/<style[^>]*>/.test(raw)) inStyle = true;
    if (/<\/style>/.test(raw)) {
      inStyle = false;
      continue;
    }
    if (inStyle) continue;

    // ⚠️ 多行 HTML 注释（Svelte template 区）——**整块跳过**。
    // 坑（2026-10-16 踩到）：原来只判「整行以 `<!--` 开头」，
    // 于是多行注释的**中间行**（既不以 `//` 也不以 `<!--` 开头）被当成文案 ⇒ 假阳性。
    // 假阳性会逼人加豁免或不敢写块注释（劣币驱逐良币）⇒ 按注释处理。
    if (inHtmlComment) {
      if (/-->/.test(raw)) inHtmlComment = false;
      continue;
    }
    if (/<!--/.test(raw)) {
      // 同一行闭合 = 单行注释（本条已跳过，不进入状态）
      if (!/-->/.test(raw)) inHtmlComment = true;
      continue;
    }

    // ⚠️ JS 块注释（`/* ... */`）——**整块跳过**。
    // 坑（2026-10-22 踩到）：原来只判「整行以 `*` / `/*` 开头」，
    // 于是**无星号续行**的块注释（合法写法，画框线的注释常这么写）中间行被当成文案 ⇒ 假阳性。
    // 同上面 HTML 注释那条：假阳性会逼人加豁免或不敢写块注释 ⇒ 按注释处理。
    // ⚠️ 只认「行首就是 `/*`」—— 行内有代码的 `const x = 1; /* 注 */` 不在此列。
    if (inBlockComment) {
      if (/\*\//.test(raw)) inBlockComment = false;
      continue;
    }
    if (/^\s*\/\*/.test(raw)) {
      if (!/\*\//.test(raw)) inBlockComment = true;
      continue;
    }

    if (!CJK.test(s)) continue;
    // 整行注释
    if (/^(\/\/|\*|\/\*|<!--)/.test(s)) continue;

    scanned++;
    // 剥掉行尾注释后还有中文才算
    const code = stripLineComment(s);
    if (!CJK.test(code)) continue;
    // 纯调试日志（`log(...)` / `console.*`）不算 —— 但 `throw new Error` 算
    if (/\b(log|console\.\w+)\(/.test(code) && !/throw new Error/.test(code))
      continue;
    // ⚠️ **多行调用**（2026-10-24 修）：上面那条只检查**当前行**，
    // 所以这种写法的第二行会被误判成 UI 文案：
    //
    //     console.warn(
    //       "字符串在这行",        ← 这行没有 `console.`，旧逻辑判它是 UI 文案
    //     );
    //
    // 判据：上一行以 `console.xxx(` **结尾**（调用开了头还没收）⇒ 本行仍是日志内容。
    // ⚠️ 只认「以调用开头结尾」这个形状（`console.warn(` 后面什么都没有），
    //    不做括号配对 —— 那需要真解析器，代价不值得。
    if (i > 0 && /\b(log|console\.\w+)\(\s*$/.test(lines[i - 1])) continue;

    const exempt =
      EXEMPT_RE.test(raw) ||
      (i > 0 && EXEMPT_RE.test(lines[i - 1])) ||
      (i > 1 && EXEMPT_RE.test(lines[i - 2]));

    if (!exempt) {
      problems.push({
        file: rel,
        line: i + 1,
        text: s.slice(0, 90),
      });
    }
  }
}

/* ══════════════════════════════════════════════════════════════════════
 * 第二条规则：硬编码英文（#1555）
 * ══════════════════════════════════════════════════════════════════════
 *
 * 上面那条只认 CJK —— 英文文案完全抓不到。2026-12-14 排查（#1555）实锤：
 * shadcn 基座（`lib/components/ui/*`）里 6 处写死英文（`Close` / `More` /
 * `Toggle Sidebar` / `Sidebar` …）—— 中文界面下读屏器念英文，
 * `dialog-footer` 那个可见的 `Close` 还直接上屏。
 *
 * ⚠️ **故意不做「全仓英文文本节点」那一条**：误报率高（品牌 `LEGION`、
 *    技术标识 `startedAt` / `call id` / `tok`、`<Kbd>Tab</Kbd>`、`svelte/server`
 *    断言里的…），误报会把人逼到习惯性无视闸门（同 skill §8.1「331 处假阳性」）。
 *    只钉两块**结构上说得清**的：
 *
 *   ① 任何 `.svelte` 里 `class="…sr-only…"` 元素的文本必须是 `{…}`（走 t()）
 *      —— 读屏文案和可见文案是两类受众，这一类从前**完全没有闸门**。
 *   ② `lib/components/ui/`（shadcn 基座）里的文本节点不许是字面英文
 *      —— 那一层是复制粘贴的来源，不拦它，下次丢 shadcn 组件又会重犯。
 *
 * 豁免照旧：`i18n-exempt: 理由`（注在文本所在行或前 2 行内）。
 */

/** shadcn 基座目录（相对 `src/`）—— ② 只扫这一层 */
const UI_PREFIX = "lib/components/ui/";
const SR_ONLY_RE = /\bsr-only\b/;
/** HTML 空元素（没有结束标签，不该入栈） */
const VOID_TAGS = new Set([
  "area", "base", "br", "col", "embed", "hr", "img", "input",
  "link", "meta", "param", "source", "track", "wbr",
]);

/**
 * 扫一个 `.svelte` 的**模板区**里的字面文本节点（#1555）。
 *
 * 模板区 = 最后一个 `</script>` 之后、第一个 `<style>` 之前（同 `check-icons.mjs`
 * 的 `templateRegion`：一个组件可以有两个 script）。
 *
 * 逐字符小状态机（不是正则）：要区分「标签里 / 文本里 / `{…}` 表达式里 /
 * `<!-- -->` 注释里 / 引号里的 `>`」—— 正则分不清，会把属性值里的 `>` 当成标签结束。
 *
 * @returns {{ line: number, text: string, why: string }[]}
 */
function scanLiteralText(lines, rel) {
  const out = [];
  let start = 0;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i].includes("</script>")) start = i + 1;
  }
  let end = lines.length;
  for (let i = start; i < lines.length; i++) {
    if (/<style[^>]*>/.test(lines[i])) {
      end = i;
      break;
    }
  }

  const isUi = rel.startsWith(UI_PREFIX);
  /** 当前打开的标签栈（只记 name + 是否 sr-only） */
  const stack = [];
  let inComment = false;
  let inTag = false;
  let tagBuf = "";
  let tagStartLine = 0;
  let quote = "";
  let braceDepth = 0;
  let text = "";
  let textLine = 0;

  const flushText = () => {
    const trimmed = text.replace(/\s+/g, " ").trim();
    if (trimmed && /[A-Za-z]{2,}/.test(trimmed)) {
      const srOnly = stack.some((s) => s.srOnly);
      if (srOnly || isUi) {
        out.push({
          line: textLine,
          text: trimmed.slice(0, 90),
          why: srOnly
            ? "sr-only 里的文案写死了英文 —— 读屏器会念它"
            : "shadcn 基座（components/ui）里的文案写死了英文",
        });
      }
    }
    text = "";
  };

  for (let i = start; i < end; i++) {
    const lineNo = i + 1;
    const raw = lines[i];
    let j = 0;
    while (j < raw.length) {
      const c = raw[j];

      if (inComment) {
        if (raw.startsWith("-->", j)) {
          inComment = false;
          j += 3;
        } else j++;
        continue;
      }

      if (braceDepth > 0) {
        if (c === "{") braceDepth++;
        else if (c === "}") braceDepth--;
        j++;
        continue;
      }

      if (inTag) {
        tagBuf += c;
        j++;
        if (quote) {
          if (c === quote) quote = "";
          continue;
        }
        if (c === '"' || c === "'") {
          quote = c;
          continue;
        }
        if (c === "{") {
          // 标签里的表达式（`bind:open={() => …}` / `class={cn(…)}`）
          // ⚠️ 不认它的话，箭头函数里的 `>` 会把标签提前截断，后面的属性值当正文。
          braceDepth = 1;
          continue;
        }
        if (c === ">") {
          inTag = false;
          const tb = tagBuf;
          tagBuf = "";
          const srOnlyTag = SR_ONLY_RE.test(tb);
          // 属性里的字面英文（#1555）：`aria-label="pixels…"` 同样是读屏念的文案。
          // 只扫 ui 基座 + sr-only 标签（`aria-label={t().x}` 带 `{` ⇒ 跳过）。
          if (isUi || srOnlyTag) {
            for (const m of tb.matchAll(/\b(aria-label|title)\s*=\s*"([^"]*)"/g)) {
              const v = m[2];
              if (v.includes("{") || !/[A-Za-z]{2,}/.test(v)) continue;
              const lineOff = (tb.slice(0, m.index).match(/\n/g) || []).length;
              out.push({
                line: tagStartLine + lineOff,
                text: `${m[1]}="${v}"`,
                why: "aria-label / title 写死了英文 —— 读屏器会念它",
              });
            }
          }
          const close = tb.match(/^<\s*\/\s*([A-Za-z][\w.:-]*)/);
          if (close) {
            // 弹到同名开标签（别把不匹配的也弹了）
            for (let k = stack.length - 1; k >= 0; k--) {
              if (stack[k].name === close[1]) {
                stack.length = k;
                break;
              }
            }
          } else {
            const open = tb.match(/^<\s*([A-Za-z][\w.:-]*)/);
            if (open && !/\/\s*>$/.test(tb) && !VOID_TAGS.has(open[1].toLowerCase())) {
              stack.push({ name: open[1], srOnly: srOnlyTag });
            }
          }
        }
        continue;
      }

      if (c === "{") {
        flushText();
        braceDepth = 1;
        j++;
        continue;
      }
      if (c === "<") {
        flushText();
        if (raw.startsWith("<!--", j)) {
          inComment = true;
          j += 4;
        } else {
          inTag = true;
          quote = "";
          tagBuf = "<";
          tagStartLine = lineNo;
          j++;
        }
        continue;
      }
      if (!text) textLine = lineNo;
      text += c;
      j++;
    }
    // 行尾保留一个空白送进文本缓冲（多行文本拼成一句）；标签里则保留换行
    //（多行标签的属性行号要靠它算）
    if (inTag) tagBuf += "\n";
    else if (!inComment && braceDepth === 0) text += " ";
  }
  flushText();
  return out;
}

for (const file of walk(SRC)) {
  if (!file.endsWith(".svelte")) continue;
  const rel = relative(SRC, file).split("\\").join("/");
  if (rel.includes(".test.")) continue;
  if (EXEMPT_FILES.some((e) => rel.includes(e))) continue;
  const lines = readFileSync(file, "utf8").split("\n");
  for (const hit of scanLiteralText(lines, rel)) {
    const at = hit.line - 1;
    const exempt =
      EXEMPT_RE.test(lines[at]) ||
      (at > 0 && EXEMPT_RE.test(lines[at - 1])) ||
      (at > 1 && EXEMPT_RE.test(lines[at - 2]));
    if (!exempt) {
      problems.push({ file: rel, line: hit.line, text: hit.text, why: hit.why });
    }
  }
}

if (problems.length === 0) {
  console.log(`✅ i18n 校验通过（扫了 ${scanned} 行含中文的代码，无硬编码 UI 文案）`);
  process.exit(0);
}

console.error(`\n❌ 发现 ${problems.length} 处硬编码 UI 文案 —— 必须走 t()\n`);
for (const p of problems) {
  console.error(`  ${p.file}:${p.line}`);
  console.error(`      ${p.text}`);
  if (p.why) console.error(`      ↳ ${p.why}`);
}
console.error(`
怎么改：加进消息表（src/lib/i18n/messages/zh.ts + en.ts），代码里用 t().xxx。
确有必要保留：注 \`i18n-exempt: 理由\`。

为什么：硬编码文案 = 加一门语言要满仓翻（ides 踩过的坑）。
`);
process.exit(1);
