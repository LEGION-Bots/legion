/**
 * 设置 · 授信名单 —— SSR 初态断言 + 源码针（#1283）。
 *
 * ## 这里测得到的
 *
 * - **初态**：挂载前是「正在读取」，**不假装空列表**（三态里的第 1 态）。
 * - **源码针**：保存 / 删除的 `catch`、错误行、错误态、三条 IPC 命令名都在 ——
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
    expect(src).toMatch(
      /async function refresh[\s\S]{0,600}?catch\s*\([^)]*\)[\s\S]{0,200}?loadState\s*=\s*"error"/,
    );
    expect(src).toContain('data-testid="mail-contacts-error"');
    expect(src).toContain('data-testid="mail-contacts-retry"');
  });

  it("⭐ 保存 / 删除被拒时把原因说出来（catch 不许被删）", () => {
    expect(src).toMatch(
      /async function save[\s\S]{0,1400}?catch\s*\([^)]*\)[\s\S]{0,200}?saveErr\s*=/,
    );
    expect(src).toMatch(
      /async function remove[\s\S]{0,600}?catch\s*\([^)]*\)[\s\S]{0,200}?saveErr\s*=/,
    );
    expect(src).toContain('data-testid="mail-contact-err"');
  });
});
