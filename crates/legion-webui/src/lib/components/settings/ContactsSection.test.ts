/**
 * 设置 · 授信名单 —— SSR 初态断言 + 源码针（#1283）。
 *
 * ## 这里测得到的
 *
 * - **初态**：挂载前是「正在读取」，**不假装空列表**（三态里的第 1 态）。
 * - **源码针**：保存 / 删除的 `catch`、错误行、错误态、三条 IPC 命令名、列表行的 testid 都在 ——
 *   这几样 SSR 触发不了（onMount 不跑、没有 DOM 事件），而删了它们测试会全绿。
 *
 * ## 这里测不到的（别假装覆盖了）
 *
 * - 列表 / 空 / 读不到三态摆出来的样子：靠快通道（`?contacts=empty|error`）。
 * - 「点保存真的写进库」：靠真 Tauri（mock 只存内存，刷新即失效）。
 */

// ⚠️ 本仓库**没装 `@types/node`**（`tsconfig` 只 include `src`）——
//    同 `GeneralSection.test.ts`：运行时存在，只是 tsc 不认识 `node:` 模块。
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在，见上）
import { readFileSync } from "node:fs";
// @ts-expect-error —— TS2307：找不到模块 "node:url"（运行时存在，见上）
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { render } from "svelte/server";
import { t } from "$lib/i18n/index.svelte";
import ContactsSection from "./ContactsSection.svelte";

/** 剥掉注释（`<!-- -->` / 块 / 行）—— 跟 `GeneralSection.test.ts` 同一份。 */
function stripComments(s: string): string {
  return s
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/\/\/[^\n]*/g, "");
}

function html(): string {
  return render(ContactsSection).body;
}

/**
 * 取一个顶层函数的**函数体**：从 `[async] function <name>(` 到下一个同层函数声明。
 *
 * ⚠️ 为什么不用「从函数名起 N 个字符」的窗口：`{0,1400}` 会把下一个函数 `remove`
 * 的 `catch (e)` 也算进 `save` 里 —— 删掉 `save` 的 `catch` 整块（`try/finally` 仍合法），
 * 针还是绿的（李维斯 26001 实测）。拿函数边界切，窗口就不再是判据。
 *
 * ⚠️ 右边界也要算 `onMount(`：`refresh` 后面紧跟的是 `onMount(() => {…})`
 * （不是 `function` 声明）—— 不切在它前面的话，将来 onMount 里加个 try/catch
 * 就能顶替 `refresh` 自己的 catch（李维斯 26007 nit）。
 */
function fnBody(src: string, name: string): string {
  const m = new RegExp(`(?:async\\s+)?function\\s+${name}\\s*\\(`).exec(src);
  if (!m) throw new Error(`找不到函数 ${name} —— 它不见了`);
  const rest = src.slice(m.index);
  const next = /\n[ \t]*(?:(?:async\s+)?function\s+[A-Za-z_$]|onMount\s*\()/.exec(rest.slice(1));
  return next ? rest.slice(0, next.index + 1) : rest;
}

describe("授信名单节 —— 初态", () => {
  it("渲染出 section 容器 + 「正在读取」占位", () => {
    const h = html();
    expect(h).toContain('data-testid="mail-contacts-section"');
    expect(h).toContain('data-testid="mail-contacts-loading"');
  });

  it("⭐ 挂载前不假装空列表 / 不假装出错 / 不假装有行", () => {
    const h = html();
    expect(h).not.toContain('data-testid="mail-contacts-empty"');
    expect(h).not.toContain('data-testid="mail-contacts-error"');
    expect(h).not.toContain('data-testid="mail-contact-row"');
  });

  it("底下那句「只标不拦」的说明在（登记不改收信 / 叫醒 / 出站）", () => {
    expect(html()).toContain(t().settings.mailContactsNote);
  });
});

describe("授信名单节 —— 源码针（SSR 触发不了的东西）", () => {
  const src = stripComments(
    readFileSync(
      fileURLToPath(new URL("./ContactsSection.svelte", import.meta.url)),
      "utf8",
    ),
  );

  it("三条 IPC 命令名都在（少一条界面就断了一条腿）", () => {
    for (const cmd of ["listMailContacts", "setMailContactLabel", "deleteMailContact"]) {
      expect(src, `没调 ${cmd}`).toContain(`"${cmd}"`);
    }
  });

  it("⭐ 读不到 ⇒ 进错误态（不是空列表）—— refresh 里有 catch 把 loadState 置 error", () => {
    expect(fnBody(src, "refresh")).toMatch(
      /catch\s*\([^)]*\)[\s\S]{0,200}?loadState\s*=\s*"error"/,
    );
    expect(src).toContain('data-testid="mail-contacts-error"');
    expect(src).toContain('data-testid="mail-contacts-retry"');
  });

  it("⭐ 保存 / 删除被拒时把原因说出来（catch 不许被删）", () => {
    expect(fnBody(src, "save")).toMatch(/catch\s*\([^)]*\)[\s\S]{0,200}?saveErr\s*=/);
    expect(fnBody(src, "remove")).toMatch(/catch\s*\([^)]*\)[\s\S]{0,200}?saveErr\s*=/);
    expect(src).toContain('data-testid="mail-contact-err"');
  });

  it("⭐ 错误行按行键控（任一行失败只有那一行挂红字，不是每行一份）", () => {
    // 李维斯 26001 ③：saveErr 原先画在 `{#each}` 的每个 `<li>` 里 ⇒ `mail-contact-err` 重复 N 份。
    expect(src).toMatch(/\{#if\s+saveErr\s*&&\s*saveErr\.addr\s*===\s*row\.addr\}/);
    expect(src).toContain("mailContactsSaveFailed(saveErr.msg)");
  });

  it("⭐ 列表行 / 空态 / 输入框的 testid 都在（SSR 只跑到 loading 态，只能拿源码钉）", () => {
    // 判据 11 的「row / empty testid」—— 改名或整块删空态分支，原本照样全绿（李维斯 26001 实测）。
    for (const id of [
      "mail-contacts-loading",
      "mail-contacts-error",
      "mail-contacts-retry",
      "mail-contacts-empty",
      "mail-contact-row",
      "mail-contact-input",
      "mail-contact-save",
      "mail-contact-delete",
      "mail-contact-err",
    ]) {
      expect(src, `少了 data-testid="${id}"`).toContain(`data-testid="${id}"`);
    }
  });

  it("⭐ 写完要重新拉列表（不刷新 ⇒ 界面还停在旧名字）", () => {
    expect(fnBody(src, "save")).toMatch(/await\s+refresh\s*\(/);
    expect(fnBody(src, "remove")).toMatch(/await\s+refresh\s*\(/);
  });

  it("⭐ fnBody 的右边界切在 onMount 前（onMount 里的 catch 不能顶替 refresh 的）", () => {
    // 李维斯 26007 nit：refresh 后面紧跟的是 onMount(...)，不是 function 声明。
    // 边界只认 function 的话，将来 onMount 里加个 try/catch 就能把 refresh 的 catch 顶掉。
    expect(fnBody(src, "refresh")).not.toContain("onMount");
  });
});
