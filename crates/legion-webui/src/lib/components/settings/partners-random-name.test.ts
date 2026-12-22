/**
 * 随机名字的**接线**断言 —— `$lib/agent/agent-name.test.ts` 证明「抽得出合法人名」，
 * 这份证明「新建伙伴的表单真的接上了」。
 *
 * ## 为什么纯函数测了还要这一层
 *
 * 纯函数绿了只说明零件对；「点 `+` 时有没有调它」「两个框是不是都被写」「按钮有没有
 * 绑对函数」全是接线，零件测试看不到（GeneralSection.test.ts 同款判据）。
 *
 * ## ⚠️ 这里测不到的
 *
 * 真的点一下之后输入框里出现名字 —— SSR 没有 DOM 事件。那条靠真壳 CDP 验。
 */
// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）—— 同 GeneralSection.test.ts。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

/** 剥掉注释（注释里也出现过 `shuffleName` 的说明文字，不剥会假绿） */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

const src = stripComments(
  readFileSync(fileURLToPath(new URL("./PartnersSection.svelte", import.meta.url)), "utf8"),
);

function fnBody(name: string): string {
  const m = src.match(new RegExp(`function ${name}\\([^)]*\\)[\\s\\S]*?\\n  \\}`));
  return m?.[0] ?? "";
}

describe("新建伙伴 · 随机名字接线", () => {
  it("点「+」打开表单时预填随机名字（openCreate 调 shuffleName）", () => {
    expect(fnBody("openCreate")).toContain("shuffleName()");
  });

  it("shuffleName 同时写 newId 和 newNick —— 两者来自同一个 pick（nickname = id）", () => {
    const body = fnBody("shuffleName");
    expect(body).toContain("newId = pick.id");
    expect(body).toContain("newNick = pick.nickname");
    expect(body).toContain("randomAgentName(");
  });

  it("已占用的 id = 在编 + 已移除（回收站里的也能恢复，同样不能被顶掉）", () => {
    const body = fnBody("shuffleName");
    expect(body).toContain("agents.map");
    expect(body).toContain("disabledAgents.map");
    // 「换一个」要真换一个：当前框里那个也排掉
    expect(body).toContain("newId.trim()");
  });

  it("昵称那一行有「换一个」按钮，绑着 shuffleName", () => {
    expect(src).toMatch(/data-testid="btn-shuffle-name"[\s\S]{0,200}onclick=\{shuffleName\}/);
    expect(src).toContain("t().settings.nameShuffle");
  });
});
