/**
 * 「你的消息」面板的回归守卫（源码文本断言）。
 *
 * ⚠️ 边界：这是**回归守卫**，不是「交互已验证」。真交互在快通道真鼠标点过
 * （见本次交付记录）；这里只钉住那些「改回旧样就看不见」的形状。
 */
// @ts-expect-error —— TS2307：仓库没装 @types/node，运行时存在
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const panel = () => readFileSync(new URL("./MessagesPanel.svelte", import.meta.url), "utf8");

/** 去注释，免得注释里提到某个词/类名就把判据骗过去（本仓真发生过）。 */
function stripComments(src: string): string {
  return src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/(^|[^:])\/\/.*$/gm, "$1");
}

describe("「你的消息」面板回归守卫", () => {
  it("⭐「等你回应」徽标不用近白的 --accent（本主题里配浅底会成白底白字）", () => {
    const p = stripComments(panel());
    // .tag.wait 里不得出现 color: var(--accent)
    expect(p).not.toMatch(/\.tag\.wait\s*\{[^}]*color:\s*var\(--accent\)/);
    // 必须用有深度的 attention 色（在浅灰底上肉眼可辨）
    expect(p).toMatch(/\.tag\.wait\s*\{[^}]*color:\s*var\(--attention\)/);
  });

  it("全进：expectsReply 两种都渲染徽标（不是只留等我回的）", () => {
    const p = stripComments(panel());
    // 三元同时渲染 needsReply / fyi 两个 i18n key
    expect(p).toContain("t().messages.needsReply");
    expect(p).toContain("t().messages.fyi");
  });

  it("平台模块三件套：卡片列表 + 手动刷新按钮（自动推送无常驻通道时的兜底）", () => {
    const p = stripComments(panel());
    expect(p).toContain("class=\"card\"");
    expect(p).toContain("class=\"refresh\"");
    expect(p).toContain("messagesStore.refresh()");
  });
});
