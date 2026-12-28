/**
 * ⭐ **TodoDrawer shadcn 化的接线闸门** —— 换了皮，不许把行为/几何一起换丢。
 *
 * # 这个病是什么
 *
 * 2026-12-06（#1382 阶段③）把 `TodoDrawer.svelte` 的 12 个手搓 `<button>` +
 * 4 个手搓 `<input>` 换成 shadcn 组件。这类重构最危险的失败不是「编译不过」
 * （那会当场红），而是**静默丢东西**：
 *
 * | 静默丢掉的 | 肉眼能不能看出来 |
 * |---|---|
 * | `disabled={!hasContent}`（审批按钮） | 能看：空内容也能点通过 |
 * | `store.review()` 的空串校验 | **看不出来**：后台多一条空理由记录 |
 * | `.e-clear` 的 `onmousedown` preventDefault | **看不出来**：清空日期时多写一次库 |
 * | 编辑态 Esc 的 `stopPropagation` | 能看：按 Esc 想把输入框取消，抽屉整个关了 |
 * | 标题静态/编辑态的 `px + -mx` 配方 | 「好像有点歪」：文字右跳 6px |
 * | `size="sm"` 的 `text-[0.8rem]` | 「字怎么小了点」：12.8px vs 14px |
 * | 小图标的 `!` | 「图标好像偏大」：12px vs 8px，撑满 16px 的标签 |
 *
 * 后四条是**我自己在这次迁移里真踩到的**（全部靠量 computedStyle 才发现，
 * 肉眼看不出来），所以更要锁住 —— 踩过一次不代表下次不踩。
 *
 * # 为什么扫源码而不是渲染
 *
 * 同 `delete-wire.test.ts` / `me-label.test.ts` / `panel-shadcn.test.ts`：
 * 全仓 0 个 `.svelte.test.ts`、没有 testing-library，真验「观感对不对」
 * 只能真机/快通道截图 + 量 computedStyle（PR 里另附）。
 * 这一层只保证**接线和几何不会被谁顺手删掉**。
 */

import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 me-label.test.ts）
import { readFileSync } from "node:fs";

const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/**
 * 剔注释。
 *
 * ⚠️ 必须剔：这个文件里的注释**大量复述**被删掉的类名和 reason
 * （「原来 `.tag-x` 已换成…」「裸 `<button>` 会撞闸门」……）。
 * 不剔的话判据会被「说明文字」自己喂饱 —— 删掉真代码、只留注释，测试照样绿。
 */
const stripComments = (src: string) =>
  src
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\{\/\*[\s\S]*?\*\/\}/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

/**
 * 切一个 `const xxx = ...;` 常量定义（源码文本）。
 *
 * ⚠️ **必须支持「拼接的多行字符串」**（`"a" +\n "b"`）：`panel-shadcn.test.ts`
 * 里第一版写成 `"[^"]*";`（单行），常量改成两行拼接后直接 0 命中 ⇒ 假红。
 * 判据自己也会随代码形状失效，所以这里只认「从 `const X =` 到第一个 `;`」。
 */
const grab = (name: string) =>
  src.match(new RegExp(`const ${name} =[\\s\\S]*?;`))?.[0] ?? "";

const DRAWER = "TodoDrawer.svelte";
const raw = read(DRAWER);
const src = stripComments(raw);

/** 模板区（`<style>` 之前）—— 裸元素只看这一块 */
const template = src.split("<style>")[0] ?? "";
/** 样式区 —— 看有没有残留的旧规则 */
const styleBlock = src.split("<style>")[1] ?? "";

describe("接线不许丢（换皮时最容易顺手删掉）", () => {
  it("审批 + 提交：只剩三处 `disabled={!hasContent}` —— 通过必须是可点的", () => {
    // ⚠️ 锁的是「每一处都有」，不是「有一处」—— 第一版只 match 到一个就绿了。
    // 2026-12-06 从 2 变 3：pending/doing 的「提交」也搬进按钮行（noteTools）。
    //
    // ⚠️ **2026-12-07 从 3 降回 2**（煊 2026-12-07 派单原文：「输入框空的就直接发送 [通过]」）。
    //    通过只打 `approved: true`，不需要理由 ⇒ 它不该发灰。剩下两处是
    //    打回（空理由 = 静默扔回 doing）和提交（空笔记 = 多一张空卡片）。
    //
    // ⚠️ **2026-12-07 又从 2 回到 3**（同天第三单：「通过的 todo detial 里 通过按钮要隐藏」）。
    //    已通过的条目里「通过」那颗被换成「提交」（理由见 `reviewTools` 里的注释）——
    //    于是又多了个带 `hasContent` 守卫的提交按钮。三处分别是：
    //      reviewTools：提交（已通过分支） · 打回
    //      noteTools　：提交
    //    数字又变了，但**含义没变**：它们都是「空内容点了等于没写」的动作。
    //
    //    ⚠️ 这不是数字放水：**
    //    「谁被锁着」比「锁了几个」更要紧，所以下面另有一条锁「通过没被锁」。
    const n = (template.match(/disabled=\{!hasContent\}/g) ?? []).length;
    expect(
      n,
      "打回、提交（两个 snippet 各一处）要 disabled={!hasContent}；通过不该在其中。" +
        `实际 ${n} 处。多一处 = 空内容时点不动（这条判据就是防它退回去）`,
    ).toBe(3);
  });

  it("「通过」那颗按钮上不许有 disabled（空输入框也能一点就通过）", () => {
    // ⚠️ 不能只看总数：把 `disabled` 从打回挪到通过，总数仍是 2，上一条照样绿。
    //    所以直接切「通过」那颗按钮的标签体，看它自己身上有没有 disabled。
    //
    // ⚠️ 第一版用 `<InputGroup\.Button[\s\S]*?onclick=...` —— **惰性匹配会跨标签**：
    //    它从模板里**第一个** `InputGroup.Button`（附件）开始拉，一直拉到通过那颗的
    //    onclick，中间会括进打回的 `disabled` ⇒ 误报。
    // ⚠️ 第二版改成 split 切块，又**被脚本区喂饱**：`split` 的第 0 块是「第一个按钮之前
    //    的所有内容」= 整个 `<script>`，而里面正好有 `async function approveReview()` /
    //    `rejectReview()` —— 拿 `approveReview()` 当关键字会命中那块（它没 disabled，
    //    于是通过那条**假绿**；打回那条又因为命中的是同一块而假红）。
    //    ⇒ 两处修正：只取 `slice(1)`（跳过前缀），关键字带上 `onclick=` 前缀。
    const chunks = template.split("<InputGroup.Button").slice(1);
    const chunkFor = (handler: string) => chunks.find((c) => c.includes(handler)) ?? "";
    const btn = chunkFor("onclick={() => void approveReview()}");
    expect(btn, "找不到「通过」那颗按钮（onclick → approveReview）").not.toBe("");
    expect(
      btn,
      "「通过」不能绑 disabled —— 空输入框时它必须能点（派单原文：输入框是空的就直接发送 [通过]）",
    ).not.toMatch(/disabled=/);
    // 打回那颗反过来：必须还带着 disabled（换位置不算丢，但丢了就真丢了）
    const rejectBtn = chunkFor("onclick={() => void rejectReview()}");
    expect(rejectBtn, "找不到「打回」那颗按钮（onclick → rejectReview）").not.toBe("");
    expect(rejectBtn, "「打回」空理由就不该能点").toMatch(/disabled=\{!hasContent\}/);
  });

  it("store.review 只对「打回」守空 —— 通过的空理由不许被 return 掉", () => {
    // 这条锁的是**入口层**（组件那层可被绕过）。病根形态：
    // 旧代码是 `if (trimmed === "") return;` 一刀切 ⇒ 空输入框点「通过」
    // **什么都不会发生**，界面上看不出区别（静默失效）。
    const store = stripComments(read("store.svelte.ts"));
    expect(
      store,
      "store.review 必须只对打回守空：`if (kind === \"reject\" && trimmed === \"\") return;`",
    ).toMatch(/if \(kind === "reject" && trimmed === ""\) return;/);
    expect(
      store,
      "不许回到一刀切 `if (trimmed === \"\") return;` —— 那会让「通过」变成点不动的静默按钮",
    ).not.toMatch(/if \(trimmed === ""\) return;/);
  });

  it("输入框底下不再挂提示行（煊 2026-12-28：「待办抽屉输入框最下面的这句说明去掉」）", () => {
    // 原先那一行是 `hintSubmit` / `hintClose` / `hintRejectNeedsNote` 三段（截图里被框住的那整行）。
    // 整行撤掉是**决定**，不是遗漏 —— 所以这里锁反向：别把哪一段顺手加回来，
    // 也别把只为它存在的 `.hint-reject` 规则 / 三条 i18n 文案留成死代码。
    for (const k of ["hintSubmit", "hintClose", "hintRejectNeedsNote"]) {
      expect(template, `提示行已撤，模板里不许再出现 ${k}`).not.toMatch(new RegExp(k));
      expect(read("../i18n/messages/zh.ts"), `zh.ts 里那条死文案要跟着删：${k}`).not.toMatch(
        new RegExp(k),
      );
      expect(read("../i18n/messages/en.ts"), `en.ts 里那条死文案要跟着删：${k}`).not.toMatch(
        new RegExp(k),
      );
    }
    expect(
      styleBlock,
      "`.hint-reject` 规则跟着撤 —— 文案没了，它还留着就是没人知道它在给谁上色的死代码",
    ).not.toMatch(/\.hint-reject\s*\{/);
  });

  it("清空日期只有一个入口（`clearDue`），且不再靠 `onmousedown` 防抢焦点", () => {
    // 2026-12-07 换成 shadcn Calendar + Popover 之后，这条判据的**理由消失了**：
    // 原来 `<input type="date">` 有 `onblur` 提交路径，点清空叉会先让 input blur
    // → commitDue() 写入 → clearDue() 再删，两件事都跑、多写一次库。
    // 日历是「点一下就是一个决定」，没有 blur 提交 ⇒ 那条 onmousedown 接线不再需要。
    //
    // ⚠️ 但**不许因此变成两个入口**：清空仍然只能走 clearDue 一处。
    const n = (template.match(/void clearDue\(\)/g) ?? []).length;
    expect(n, "清空日期只能有一个入口（调用点正好 1 处）").toBe(1);
    expect(
      template,
      "不许留旧的 `onmousedown` 接线 —— 它防的那个 blur 竞态已经不存在，留着就是没人知道它在防什么",
    ).not.toMatch(/onmousedown=\{\(e\) => e\.preventDefault\(\)\}/);
  });

  it("编辑态 Esc 必须 stopPropagation（总数精确 + 两个编辑态各一处）", () => {
    // 不 stop 的话事件冒泡到抽屉的 onKeydown → 抽屉整个关掉。
    // 原注释写着「实测踩到：只想取消编辑，结果抽屉没了」。
    //
    // ⚠️⚠️ 判据自己曾被抓过一次假绿（2026-12-06）：第一版写 `count >= 3`，
    //    而模板里实际有 **4 处** `e.stopPropagation()`（另一处在抽屉自己的
    //    `onKeydown` → Esc 关面板）。负向注入「删掉标签那一处」→ 3 ≥ 3 照样绿。
    //    **跨度比被测对象宽 = 假绿**，所以改成两条同时成立：
    //    ① 总数精确等于 N（函数里 1 + 每个原地编辑态各 1）
    //    ② 每个编辑态的**终端调用**前 400 字符内必须有 `e.stopPropagation()`
    //       （光锁总数改不到「搬了位置」：把标题的 stop 挪到日期框里，总数仍是 N）
    //
    // ⚠️ 2026-12-07：截止日期不再是**原地编辑**（换成 Popover + Calendar）⇒ 它那份 Esc
    //    拦截整个不存在了，总数从 4 降为 3。这不是放水：弹出层在 body 下（portal），
    //    Esc 事件根本不经过抽屉的 DOM 路径，Popover 自己关掉自己 ——
    //    反过来，如果哪天有人把日历改成内联渲染，这条数字会红，因为那时才真的需要拦截。
    const total = (template.match(/e\.stopPropagation\(\)/g) ?? []).length;
    expect(
      total,
      "`e.stopPropagation()` 应该正好 3 处：抽屉 onKeydown 1 + 标题/标签两个编辑态各 1。" +
        "少一处就说明某个编辑态的 Esc 会冒泡出去把抽屉关掉",
    ).toBe(3);

    // ⚠️ 编辑态的**相邻关系**（而不是「前 400 字符里有」）：
    //    第一版用 `indexOf(terminal)` 取位置，但 `cancelTitle();` 在模板里出现 2 次、
    //    `tagDraft = "";` 出现 4 次 —— indexOf 拿到的不是 Escape 分支里那一个（判据当场假红）。
    //    ⇒ 改成「stop 后面紧跟本分支独有的终端」，跨度收紧到 40~120 字符，删了就断。
    //    ⚠️ 每个模式必须**各自只命中一次**，否则就是锁到了错的地方。
    const chains: [string, RegExp][] = [
      ["标题编辑态", /e\.stopPropagation\(\);[\s\S]{0,40}cancelTitle/],
      ["标签编辑态", /e\.stopPropagation\(\);[\s\S]{0,80}tagDraft = ""/],
    ];
    for (const [label, re] of chains) {
      const hits = (template.match(new RegExp(re.source, "g")) ?? []).length;
      expect(
        hits,
        `${label}里没有「e.stopPropagation() 紧跟本分支终端」这个链条（命中 ${hits} 次，应为 1）` +
          ` —— 按 Esc 会把整个抽屉关掉`,
      ).toBe(1);
    }
  });

  it("取消：只有一个入口，住在 pending/doing 的按钮行里", () => {
    // 2026-12-07 煊定：连 done 也不给取消入口。原来 done 的字段区有一整行
    // 「⊘ 取消这条 + 灰字说明」，那行已经拿掉 —— 取消只剩按钮行这一处。
    // 锁「刚好一处」：只锁「至少一处」的话，哪天字段区那份又长回来也照样绿。
    const calls = (template.match(/void deleteOne\(\)/g) ?? []).length;
    expect(calls, `取消入口应该正好 1 处（只 pending/doing 的按钮行），实际 ${calls}`).toBe(1);

    // 字段区那份不许回来
    expect(
      template,
      "字段区的 `d-del` 取消行 2026-12-07 已拿掉，不许长回来",
    ).not.toMatch(/d-field d-del/);

    // 那唯一一份住在 noteTools —— 只有非 done 才拿到它（done 拿到的是 reviewTools）
    const start = template.indexOf("{#snippet noteTools");
    const end = template.indexOf("{/snippet}", start);
    expect(start, "`noteTools` snippet 不见了：pending/doing 没有按钮行了").toBeGreaterThan(-1);
    const noteTools = template.slice(start, end);
    expect(noteTools, "取消必须住在 noteTools 里（它现在只有这一个入口）").toMatch(
      /void deleteOne\(\)/,
    );
    expect(
      template,
      "`toolbar` 必须按状态只二选一：done → reviewTools，其余 → noteTools",
    ).toMatch(/toolbar=\{item\.status === "done" \? reviewTools : noteTools\}/);
  });

  it("抽屉自己的 Esc 关闭与焦点归还都还在", () => {
    expect(template, "容器上的 onkeydown={onKeydown} 不能丢").toMatch(/onkeydown=\{onKeydown\}/);
    expect(template, "关掉要把焦点还给打开它的那一行").toMatch(/returnFocusTo/);
  });

  it("笔记草稿仍然内存级承接（关掉再开还在）", () => {
    expect(template, "onchange 写回 noteDraft").toMatch(/onchange=\{\(md\) => \(noteDraft = md\)\}/);
    expect(template, "重建时用 initialValue 塞回去").toMatch(/initialValue=\{noteDraft\}/);
    // ⚠️ 不传 onescape：让 Esc 冒泡给抽屉去关自己（原注释）。
    expect(template, "MarkdownInput 不该接 onescape").not.toMatch(/onescape=/);
  });
});

describe("审批态的语义必须走 model，不许自己判", () => {
  it("待审批 / 已通过 都来自 model.ts 的判定函数", () => {
    expect(template, "必须用 isPendingApproval(item)").toMatch(/isPendingApproval\(item\)/);
    expect(template, "必须用 isApproved(item)").toMatch(/isApproved\(item\)/);
    expect(
      template,
      "不许自己写 approvedAt !== null —— 判据的语义只能有一处定义",
    ).not.toMatch(/approvedAt\s*!==?\s*null/);
  });
});

describe("换皮后的形状（这几条都是实测踩出来的）", () => {
  it("裸元素清零：模板区没有手搓 `<button>` / `<input>`", () => {
    // 剔过注释之后还剩下的才是真元素。原来 12 个 button + 4 个 input。
    const btns = (template.match(/<button[\s>]/g) ?? []).length;
    const inputs = (template.match(/<input[\s>]/g) ?? []).length;
    expect(btns, "模板区不该再有裸 <button>（全换 Button 了）").toBe(0);
    expect(inputs, "模板区不该再有裸 <input>（全换 Input 了）").toBe(0);
  });

  it("旧 class 的 scoped 规则必须删干净（不删 utility 就被压住）", () => {
    // 无层 CSS 永远赢 @layer utilities ⇒ 旧规则留着 = 新写的 utility 静默失效。
    const dead = [
      ".d-title {",
      ".d-title-input {",
      ".x:hover",
      ".tag-x {",
      ".tag {",
      ".e-clear {",
      ".e-opt {",
      ".v-btn {",
      ".review-pending {",
      ".review-approved {",
    ];
    const leftovers = dead.filter((sel) => styleBlock.includes(sel));
    expect(
      leftovers,
      `这些选择器的 scoped 规则应该已删（换成常量了）：${leftovers.join(" / ")}`,
    ).toEqual([]);
  });

  it("标题静态/编辑态用**同一对** `px-1.5 -mx-1.5`（这是 dLeft=0 的源码前提）", () => {
    const btn = grab("titleBtn");
    const inp = grab("titleInput");
    expect(btn, "titleBtn 要有 px-1.5").toContain("px-1.5");
    expect(btn, "titleBtn 要有 -mx-1.5").toContain("-mx-1.5");
    expect(inp, "titleInput 要有 px-1.5").toContain("px-1.5");
    expect(inp, "titleInput 要有 -mx-1.5").toContain("-mx-1.5");
    // ⚠️ 只给一边加负 margin，另一边不加 ⇒ 文字右跳 6px（2026-12-06 实测 1242→1248）。
  });

  it("titleBtn 显式写 `text-sm`（`size=\"sm\"` 的 0.8rem 会盖掉 base 的 14px）", () => {
    expect(
      grab("titleBtn"),
      "不写 text-sm 的话实测 fontSize = 12.8px（Button sm 档自带 text-[0.8rem]）",
    ).toContain("text-sm");
  });

  it("小图标尺寸要带 `!`（`icon-xs` 的 `[&_svg:not(...)]:size-3` 更具体）", () => {
    // 8px 的删除叉 / 10px 的清空叉 —— 不加 ! 就被 icon-xs 的 12px 压住。
    expect(grab("tagRemove"), "标签删除叉 8px 必须加 !").toMatch(/\[&_svg\]:size-2!/);
    expect(grab("clearBtn"), "日期清空叉 10px 必须加 !").toMatch(/\[&_svg\]:size-\[10px\]!/);
  });

  it("用在 `Input` 上的字号常量必须带 `md:` 变体（否则宽屏下被 `md:text-sm` 盖掉）", () => {
    // ⚠️ 2026-12-06 实测踩到：`Input` base 带一条 `md:text-sm`（14px），
    //    而 tailwind-merge 把带变体的类**单独算一组** —— 只写 `text-[length:var(--fs-meta)]`
    //    压不住它，宽屏下字号就是 14px 而不是 12px（高度跟着从 26.5 涨到 30）。
    //    ⇒ 判据扫**模板里所有用在 `<Input>` 上的 class 常量**，只要里面有字号就要求 md 同款。
    // ⚠️ `/<Input[\s\S]*?\/>/` 会把 `<InputGroup…` 也算进来（2026-12-07 实测 7 个）。
    //    `<Input` 后面必须紧跟空白才是那个组件 —— 前缀匹配是这类判据的经典假数。
    const inputBlocks = template.match(/<Input\s[\s\S]*?\/>/g) ?? [];
    // ⚠️ 2026-12-07：截止日期不再是 `<Input type="date">`（换成 Popover + Calendar），
    //    所以这里从 `>= 3` 收成**正好 2**（标题 / 标签）。
    //    别写成 `>= 2`：多回来一个 Input 就说明有人把原生日期框又塞回来了。
    expect(inputBlocks.length, "模板里应该正好 2 个 Input（标题 / 标签）—— 截止日期已换成 Calendar").toBe(2);
    const offenders: string[] = [];
    for (const block of inputBlocks) {
      const cls = block.match(/class=\{[^}]*\}/)?.[0] ?? "";
      for (const name of cls.match(/\b[a-zA-Z_]\w*\b/g) ?? []) {
        const body = grab(name);
        if (!body) continue; // 不是常量（如 cn 的函数名），跳过
        if (!body.includes("text-[length:")) continue;
        if (body.includes("md:text-[length:")) continue;
        if (!offenders.includes(name)) offenders.push(name);
      }
    }
    expect(
      offenders,
      `这些常量用在 <Input> 上、写了字号却没有 md: 同款（宽屏下会被 md:text-sm 盖成 14px）：` +
        offenders.join(" / "),
    ).toEqual([]);
  });

  it("十个常量都在、且真被模板用到", () => {
    const names = [
      "closeBtn",
      "titleBtn",
      "titleBtnDone",
      "titleBtnCancelled",
      "titleInput",
      "tagChip",
      "tagRemove",
      "tagAddChip",
      "clearBtn",
      "fieldInput",
      "optBtn",
      "optOn",
      "reviewPendingChip",
      "reviewApprovedChip",
      "fieldBtn",
    ];
    const missing = names.filter((n) => !grab(n));
    expect(missing, `常量定义缺失：${missing.join(" / ")}`).toEqual([]);
    // 定义了但没人用 = 等于没接上
    const unused = names.filter((n) => {
      const uses = template.match(new RegExp(`\\b${n}\\b`, "g")) ?? [];
      return uses.length === 0;
    });
    expect(unused, `常量定义了却没在模板里用：${unused.join(" / ")}`).toEqual([]);
  });

  it("shadcn 组件都真的 import 了", () => {
    expect(src, "Button 没 import").toMatch(/import \{ Button \} from "\$lib\/components\/ui\/button\/index\.js"/);
    expect(src, "Input 没 import").toMatch(/import \{ Input \} from "\$lib\/components\/ui\/input\/index\.js"/);
    expect(src, "Badge 没 import").toMatch(/import \{ Badge \} from "\$lib\/components\/ui\/badge\/index\.js"/);
    expect(src, "X 图标没 import").toMatch(/from "@lucide\/svelte"/);
  });
});

describe("抽屉自己的设计语言不许被「统一」掉", () => {
  it("「待审批」= warning 琥珀、「已通过」= 绿（2026-12-06 煊定的语义）", () => {
    // 用户原话：「待审批标志统一成 warning chip，绿 badge 让人觉得不用注意。
    //           审批通过用绿 chip。都用实线。」
    // ⇒ 两个 chip 的颜色**语义分工**必须反向：待审批不能是绿的。
    const pending = grab("reviewPendingChip");
    const approved = grab("reviewApprovedChip");
    expect(pending, "reviewPendingChip 常量找不到").not.toBe("");
    expect(approved, "reviewApprovedChip 常量找不到").not.toBe("");

    expect(pending, "待审批要用 warning 那套（--brand-*）").toContain("--brand-line");
    expect(pending).toContain("--brand-soft");
    expect(pending, "待审批不许是绿的 —— 绿会让人以为不用处理").not.toContain("--ok");

    expect(approved, "已通过用绿（--ok-*）").toContain("--ok-line");
    expect(approved).toContain("--ok-bg");
    expect(approved, "已通过不该再是蓝（--info-*，这是改之前的旧口径）").not.toContain("--info");

    // 实线：两个 chip 都不许有 border-dashed（虚线是更早的旧口径）
    expect(pending + approved, "两个状态徽标都是实线").not.toContain("dashed");
  });

  it("标签的 max-width 是 160px（抽屉窄，190px 会挤成三行）", () => {
    expect(grab("tagChip"), "抽屉的标签上限是 160px，不是面板的 190px").toContain("max-w-[160px]");
  });

  it("骨架（机制层）仍留在 scoped CSS 里 —— 它们是布局契约不是皮", () => {
    // 这些丢了会真的坏布局，而且不是「换个数字」能补回来的。
    const skeleton = [
      ".d-notes {",        // 唯一滚动区（flex:1 + min-height:0 + overflow-y）
      ".d-foot {",         // position:relative = 输入框拖拽手柄的锚点
      ".d-field .k {",     // 52px 标签列宽（视觉对齐契约）
      ".d-sep {",
    ];
    const lost = skeleton.filter((sel) => !styleBlock.includes(sel));
    expect(lost, `这些骨架规则不该被当成「皮」删掉：${lost.join(" / ")}`).toEqual([]);
  });
});

/**
 * ⭐ **截止日期 = shadcn Calendar + Popover**（2026-12-07，煊拍板）。
 *
 * # 换掉的是什么
 *
 * 原来是 `<Input type="date">` —— 外层是 shadcn 的 `Input`，但 `type="date"`
 * 把控件本体交给了浏览器：Chromium 弹英文 `Dec 2026` / `Su Mo Tu…`，
 * Safari / Firefox 各一套，主题变量一个都不认。
 * 那行 `[color-scheme:light_dark]` 就是给它打补丁的**证据**——
 * 真组件不需要这种补丁，它的存在本身就说明「这不是我们的控件」。
 *
 * # 为什么这里锁「没有 X」而不是「有 Y」
 *
 * 「有 Calendar」只证明有人装了日历；证明不了**旧路径已经拆掉**。
 * 两条同时锁：新路径在 + 老路径不在。只锁一半的话，
 * 一份既留着 `type="date"` 又加了 Calendar 的代码也能绿（用户还是可能点到原生的那个）。
 */
describe("截止日期：shadcn Calendar，不再是浏览器的 date input", () => {
  it("原生日期路径必须拆干净（`type=\"date\"` 和 color-scheme 补丁都不许在）", () => {
    expect(
      template,
      "模板里不该再有 `type=\"date\"` —— 那是浏览器自己的日历，主题变量一个都不认",
    ).not.toMatch(/type="date"/);
    expect(
      template,
      "`[color-scheme:light_dark]` 是给原生弹层打的补丁；日历换成我们的组件后它没有存在理由",
    ).not.toMatch(/color-scheme/);
  });

  it("Calendar 必须传 `locale`（不传就恒是 en-US）", () => {
    // `calendar.svelte` 的默认值写死 `locale = "en-US"` —— 中文界面下会显示
    // `December 2026` / `Su Mo`。这不是「样式难看」，是**语言错了**。
    expect(template, "Calendar 必须传 locale={getLocale()}").toMatch(
      /<Calendar[\s\S]*?locale=\{getLocale\(\)\}/,
    );
  });

  it("Calendar 必须传 `calendarLabel`（不传读屏会念英文 \"Event\"）", () => {
    // bits-ui 的 `calendarLabel` 默认值是字面量 "Event"，它被拼进那个
    // `role="heading"` 的 aria 文本里：「Event 2026年12月」。
    // 这不是样式问题 —— 中文界面里读屏用户听到的是英文单词。
    // 2026-12-07 实测：传 locale 之后月份名变成「十二月 2026年」，但这个 "Event" 还在。
    expect(template, "Calendar 必须传 calendarLabel（走 i18n，别写死）").toMatch(
      /calendarLabel=\{t\(\)\.todo\.drawer\.calendarLabel\}/,
    );
  });

  it("选中即提交：`onValueChange` 接到 `pickDue`", () => {
    expect(template, "Calendar 的 onValueChange 必须接 pickDue").toMatch(
      /onValueChange=\{\(v\) => void pickDue\(v\)\}/,
    );
    expect(
      template,
      "选了日期必须立刻写库 —— 没有 pickDue 就等于「点了一点反应都没有」",
    ).toMatch(/void pickDue\(v\)/);
  });

  it("换算只有一个入口：`dueValue` 走 `isoToDateInput`，提交走 `dateInputToIso`", () => {
    // ⚠️ 这两条是同一个坑的两半：`@internationalized/date` 的 DateValue
    //    和我们的 `dueAt`（UTC RFC3339）之间如果各写一份换算，
    //    东八区晚上会出现「差一天」，而且两处会各自漂移。
    expect(grab("dueValue"), "dueValue 必须复用 isoToDateInput（本地日期口径）").toContain(
      "isoToDateInput(",
    );
    expect(src, "pickDue 必须复用 dateInputToIso，不许自己 parse").toMatch(
      /dateInputToIso\(v\.toString\(\)\)/,
    );
  });

  // ⚠️ 这一块拆成三个 it（2026-12-07）：塞一个 it 里时，注入「删关闭分支」
  //    只会看见「1 failed」，分不清是条数错了还是那一条路径错了。
  //    一条断言一个 it，负向注入才数得清。
  it("`dueOpen = false` 一共 4 处（关闭 / 换条目 / 选完 / 清空）", () => {
    // 少任何一处，日历就会在某条路径上飘着 —— 那时 `item` 可能已经换了，
    // 浮层上选的还是上一条的日期。
    const n = (src.match(/dueOpen = false/g) ?? []).length;
    expect(n, "应该覆盖：抽屉关闭 1 + 换条目 1 + pickDue 1 + clearDue 1").toBe(4);
  });

  it("关闭抽屉时收起浮层", () => {
    expect(src, "关闭分支里必须收起浮层").toMatch(
      /if \(cur === null\) \{\s*editing = null;\s*dueOpen = false;/,
    );
  });

  it("换条目时收起浮层", () => {
    expect(src, "换条目时也必须收起浮层").toMatch(
      /if \(lastId !== null && cur !== lastId\) \{[\s\S]{0,160}dueOpen = false/,
    );
  });

  it("`editing` 状态机里不许再有 `due`（两套状态机并存必然漂移）", () => {
    // 日历是弹层，字段本身一直是那个按钮 —— 它不参与「原地变成输入框」这条规则。
    // 如果 `EditField` 还留着 "due"，下一个人会照着它再写一遍原地编辑。
    const decl = src.match(/type EditField = [^;]+;/)?.[0] ?? "";
    expect(decl, "找不到 EditField 类型声明").not.toBe("");
    expect(decl, "EditField 里不许再有 \"due\"（截止日期已改成弹层，不再原地编辑）").not.toContain(
      '"due"',
    );
  });

  it("清空叉只在**有日期**时出现（空态下别给一个点了没反应的按钮）", () => {
    expect(template, "清空叉必须包在 `{#if item.dueAt}` 里").toMatch(/\{#if item\.dueAt\}[\s\S]{0,600}clearDue\(\)/);
  });
});

// ════════════════════════════════════════════════════════════════
// 2026-12-07 第三单：done 之后的状态收口
// ════════════════════════════════════════════════════════════════

describe("已通过的条目：通过按钮消失，但**回退通道不许跟着消失**", () => {
  it("「通过」包在 `{#if !isApproved(item)}` 里（已通过的再点一次 = 重复写 approvedAt）", () => {
    // ⚠️ 切到按钮前面那段再看 —— 全模板搜 `isApproved` 会随便在哪命中就绿。
    //
    // ⚠️ 第一版写成 `before` 以 `{#if !isApproved(item)}` **结尾**（`/\{...\}\s*$/`），
    //    当场红了 —— 因为中间还隔着 `<InputGroup.Button variant=... size=...>` 三行属性。
    //    ⇒ 改成「往前找**最近**一个 `{#if ...}`，再看中间有没有 `{:else}` / `{/if}`」，
    //    那才真正在问「这颗按钮是不是就在那个分支里」。
    const idx = template.indexOf('onclick={() => void approveReview()}');
    expect(idx, "找不到「通过」那颗按钮（onclick → approveReview）").toBeGreaterThan(-1);
    const ifIdx = template.lastIndexOf("{#if !isApproved(item)}", idx);
    expect(ifIdx, "「通过」前面没有 `{#if !isApproved(item)}`").toBeGreaterThan(-1);
    const between = template.slice(ifIdx, idx);
    expect(
      between,
      "「通过」不在那个 if 的直接分支里（中间出现了 `{:else}`）—— 它会被渲染出来",
    ).not.toContain("{:else}");
    expect(
      between,
      "「通过」不在那个 if 的直接分支里（中间出现了 `{/if}`）—— if 已经结束了",
    ).not.toContain("{/if}");
  });

  it("「打回」**在 if 块之外** —— 它是已通过条目唯一的回退方式", () => {
    // 这条是「别把需求做过头」的闸门：圆圈已经锁死（done 不归它管），
    // 要是打回也跟着藏起来，已通过的条目就**永远改不回来**了。
    const ifStart = template.indexOf("{#if !isApproved(item)}");
    const elseIdx = template.indexOf("{:else}", ifStart);
    const ifEnd = template.indexOf("{/if}", elseIdx);
    const rejectIdx = template.indexOf('onclick={() => void rejectReview()}');
    expect(ifStart, "找不到 `{#if !isApproved(item)}`").toBeGreaterThan(-1);
    expect(elseIdx, "找不到 `{:else}`").toBeGreaterThan(ifStart);
    expect(ifEnd, "找不到 `{/if}`").toBeGreaterThan(elseIdx);
    expect(rejectIdx, "找不到「打回」那颗按钮").toBeGreaterThan(-1);
    expect(rejectIdx, "「打回」被藏到 if/else 里了 —— 那已通过的条目就退不回去了").toBeGreaterThan(ifEnd);
  });

  it("if 块里是「通过」、else 块里是「提交」（位子不空着）", () => {
    const ifStart = template.indexOf("{#if !isApproved(item)}");
    const elseIdx = template.indexOf("{:else}", ifStart);
    const ifEnd = template.indexOf("{/if}", elseIdx);
    const approveBlock = template.slice(ifStart, elseIdx);
    const submitBlock = template.slice(elseIdx, ifEnd);
    expect(approveBlock, "if 块里应该是「通过」").toContain("approveReview()");
    expect(approveBlock, "if 块里不许混进「提交」").not.toContain("submit()");
    expect(
      submitBlock,
      "else 块里应该是「提交」—— 拔掉通过后位子不能空着，否则写笔记的人伸手就撞上「打回」",
    ).toContain("submit()");
  });
});

describe("详情里的元信息：作者总显示、列表要显示", () => {
  it("作者直接读 createdBy（不走 ownerMarks 的「同名去重」）", () => {
    // ⚠️ 这就是「作者显示不出来」的真凶：`ownerMarks` 在作者==归属时把 author 置 null
    //    （列表行需要，避免 `#煊 @煊`），详情要是也用它，自己建自己派的条目就没这行。
    // ⚠️ 2026-12-09 加了第 4 个 labeler 参数（统一显示名），签名变成
    //    ownerName(item.createdBy, myName, null, labelOf) —— 守卫本意不变：
    //    作者名必须来自 ownerName(item.createdBy, ...)，不被 ownerMarks 吞掉。
    expect(src, "作者名必须来自 ownerName(item.createdBy, ...)").toMatch(
      /ownerName\(\s*item\.createdBy\s*,\s*myName\s*,/,
    );
    expect(
      template,
      "作者行不许再依赖 marks(item).author —— 那条在「作者 == 归属」时会整行消失",
    ).not.toContain("marks(item).author");
  });

  it("所属列表读后端的 listName / groupName，不查树", () => {
    // ⚠️ 第一版写的是 `expect(template).toContain("t().todo.drawer.list")` ——
    //    被下面那条 `t().todo.drawer.listNone` **前缀喟饱**（`...drawer.list` 是它的子串），
    //    于是把这一整栏删掉、换成 `<span class="k">X</span>`，判据照样绿。
    //    注入 ⑧ 组当场抽了这个假绿。
    //    ⇒ 改成**锁整个标签内容**：少一个字都红。
    expect(
      template,
      "「列表」那一栏的标签必须是 `{t().todo.drawer.list}` —— 不是 listNone、不是 listXxx",
    ).toContain('<span class="k">{t().todo.drawer.list}</span>');
    expect(template, "列表名来自 item.listName（后端读时 join 好的）").toMatch(/item\.listName/);
    expect(template, "分组名可选，来自 item.groupName").toMatch(/item\.groupName/);
    expect(
      template,
      "孤儿条目要说「无列表」，不能留空位 —— 空着跟「没加载出来」长得一样",
    ).toContain("t().todo.drawer.listNone");
  });
});

// ════════════════════════════════════════════════════════════════
// 2026-12-12 第四单：打开抽屉，笔记区自动滚到底（看最新一条）
// ════════════════════════════════════════════════════════════════

describe("笔记区打开后滚到底：三根接线缺一不可", () => {
  it("从 svelte import 了 tick（await tick 才能滚到刚渲染的那条）", () => {
    expect(src, "必须 import tick").toMatch(/import\s*\{\s*tick\s*\}\s*from\s*["']svelte["']/);
  });

  it("`.d-notes` 滚动容器绑了 bind:this（effect 要拿到这个元素）", () => {
    // 锁的是「那一个滚动容器上有 bind:this」，不是全文件随便有个 bind:this
    expect(template, "笔记容器必须 bind:this={notesEl}").toMatch(
      /<div\s+class="d-notes"\s+bind:this=\{notesEl\}>/,
    );
  });

  it("effect 在 tick 后把 scrollTop 推到 scrollHeight，且依赖 noteCount", () => {
    // ⚠️ 漏了 noteCount 依赖 ⇒ 同条追加笔记时不滚（第一版最容易犯的静默失效）
    expect(src, "effect 必须读 notes.length 作为依赖").toMatch(/notes\.length\s*\?\?\s*0/);
    // ⚠️ 锁 await tick 在前、scrollTop = scrollHeight 在后（顺序反了滚的是旧高度）
    const eff = src.match(/\$effect\(\(\) => \{[\s\S]*?await tick\(\);[\s\S]*?scrollTop\s*=\s*el\.scrollHeight[\s\S]*?\}\);/);
    expect(eff, "缺 await tick → scrollTop = scrollHeight 的 effect").not.toBeNull();
  });
});
