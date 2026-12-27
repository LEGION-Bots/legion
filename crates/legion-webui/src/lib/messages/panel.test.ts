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

  it("宽度跟聊天一致并居中：.col 用 --content-w fallback + margin-inline:auto", () => {
    const p = stripComments(panel());
    expect(p).toMatch(/\.col\s*\{[^}]*width:\s*var\(--content-w,\s*min\(92%,\s*860px\)\)/);
    expect(p).toMatch(/\.col\s*\{[^}]*margin-inline:\s*auto/);
  });

  it("卡片 new 徽标 + 前往按钮：两者都按 isNew / canGoto 条件渲染", () => {
    const p = stripComments(panel());
    expect(p).toContain("{#if m.isNew}");
    expect(p).toContain("t().messages.newBadge");
    expect(p).toContain("{#if canGoto(m)}");
    expect(p).toContain("messages/goto-agent");
  });

  it("⭐ 打开先 refresh 再 markRead，顺序不能反（煊：不做同步刷新是功能）", () => {
    const p = stripComments(panel());
    const refreshAt = p.indexOf("messagesStore.refresh()");
    const markAt = p.indexOf("messagesStore.markRead()");
    expect(refreshAt).toBeGreaterThanOrEqual(0);
    expect(markAt).toBeGreaterThan(refreshAt); // refresh 在前、markRead 在后
  });
});

/** store 源码守卫：markRead 绝不触发 refresh（那是「同步刷新」会被好心改坏的地方）。 */
describe("「你的消息」store —— 不做同步刷新的纪律", () => {
  const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

  it("⭐ markRead 只推水位 + 清 unreadCount；函数体内不许调 refresh / 改 items", () => {
    const s = stripComments(store());
    const body = s.match(/function markRead\(\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? "";
    expect(body).toContain("writeWatermark(Date.now())");
    expect(body).toContain("unreadCount = 0");
    expect(body).not.toMatch(/\brefresh\s*\(/);
    expect(body).not.toMatch(/\bitems\s*=/);
  });

  it("isNew 走 markFresh 纯函数（不散在 store 里）", () => {
    const s = stripComments(store());
    expect(s).toContain("markFresh(next, watermark)");
  });

  it("⭐ refresh 与 pollUnread 取数上限 200（裸调用只给 20 条，旧消息看不到）", () => {
    // 断言 stripComments 后的源码，注释里的字面量骗不过这条
    const s = stripComments(store());
    // 单一事实源：常量对齐后端 MAX_INBOX_LIMIT=200
    expect(s).toMatch(/const USER_MESSAGES_LIMIT\s*=\s*200\b/);
    // 两处取数都带 limit（refresh + pollUnread 各一次），不许退回裸调用
    const withLimit = s.match(/ipc\.call\(\s*"userMessages"\s*,\s*\{\s*limit:\s*USER_MESSAGES_LIMIT\s*\}\s*\)/g) ?? [];
    expect(withLimit.length).toBe(2);
    expect(s).not.toMatch(/ipc\.call\(\s*"userMessages"\s*,\s*\{\s*\}/);
  });
});

describe("「你的消息」后台红点轮询 —— 只刷 unreadCount，不碰 items 快照", () => {
  const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

  it("⭐ pollUnread 不写水位 / 不碰 items / 不设 state（那些会冲掉 new 快照或改语义）", () => {
    const s = stripComments(store());
    const body = s.match(/async function pollUnread\(\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? "";
    expect(body).toContain("isNewAt(");
    expect(body).not.toMatch(/\bwriteWatermark\s*\(/);
    expect(body).not.toMatch(/\bitems\s*=/);
    expect(body).not.toMatch(/\bstate\s*=(?![=])/); // 排除 state === 比较，只认赋值
  });

  it("startUnreadWatcher 绑 visibilitychange + focus + setInterval，且返回 cleanup", () => {
    const s = stripComments(store());
    const body = s.match(/function startUnreadWatcher\(\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? "";
    expect(body).toContain('addEventListener("visibilitychange"');
    expect(body).toContain('addEventListener("focus"');
    expect(body).toContain("setInterval");
    expect(body).toMatch(/removeEventListener\("visibilitychange"/);
    expect(body).toMatch(/removeEventListener\("focus"/);
    expect(body).toContain("clearInterval");
  });

  it("⭐ watcher 触发只走 pollUnread，不走 refresh（走 refresh 会提前清卡片 new 徽标）", () => {
    const s = stripComments(store());
    const body = s.match(/function startUnreadWatcher\(\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? "";
    expect(body).toContain("void pollUnread()");
    expect(body).not.toMatch(/\brefresh\s*\(/);
  });

  it("App 启动时 ensureLoaded 与 startUnreadWatcher 同处注册", () => {
    const app = stripComments(readFileSync(new URL("../../App.svelte", import.meta.url), "utf8"));
    expect(app).toContain("messagesStore.startUnreadWatcher()");
  });
});

describe("「你的消息」全文弹窗 —— 点卡片按 id 取全文（#1467 后续）", () => {
  it("⭐ 点卡走 openDetail → messagesStore.loadDetail(m.id)，不是把 body 塞进列表", () => {
    const p = stripComments(panel());
    expect(p).toContain("messagesStore.loadDetail(m.id)");
    expect(p).toMatch(/onclick=\{\(e\) => \{[\s\S]*?openDetail\(m\)/);
  });

  it("⭐ 里层「前往」按钮 stopPropagation —— 点它不能顺带把全文弹窗打开", () => {
    const p = stripComments(panel());
    expect(p).toMatch(/stopPropagation\(\);[\s\S]{0,40}gotoChat\(m\)/);
  });

  it("全文 dialog：正文走 MarkdownBody（全仓唯一 md 出口），不直接塞纯文本", () => {
    const p = stripComments(panel());
    expect(p).toContain("<MarkdownBody source={detail.bodyText} />");
    expect(p).toContain('data-testid="message-detail-dialog"');
  });

  it("missing 与 error 分开说（后端 null ≠ 调用失败）", () => {
    const p = stripComments(panel());
    expect(p).toContain('detailPhase === "missing"');
    expect(p).toContain('detailPhase === "error"');
    expect(p).toContain("t().messages.detailMissing");
    expect(p).toContain("t().messages.detailError(detailError)");
  });

  it("#1793 nested-interactive：卡不再 role=button / tabindex（改盖满卡的 ghost Button；「前往」是兄弟不是子孙）", () => {
    const p = stripComments(panel());
    expect(p, "卡里还套着「前往」Button —— 外层再挂 role=button 就是 nested-interactive").not.toContain(
      'role="button"',
    );
    expect(p).not.toContain("tabindex={0}");
    expect(p, "role=button 的键盘补丁 cardKeydown 应该跟着删掉").not.toContain("cardKeydown");
    // 整卡可点 = 一颗盖满卡的 Button（Enter/Space 是 <button> 原生行为）
    expect(p).toContain('data-testid="message-card-open"');
    expect(p, "overlay Button 要自己 pointer-events:auto（.card 是 none，pointer-events 是继承属性）").toMatch(
      /class="pointer-events-auto absolute inset-0 h-auto w-auto/,
    );
    // 「前往」按钮要自己收回指针事件 + 压在上面（.card 是 pointer-events:none）
    expect(p).toMatch(/class="pointer-events-auto relative"/);
    expect(p).toMatch(/\.card \{[\s\S]*?pointer-events:\s*none/);
  });
});

describe("「你的消息」store.loadDetail —— 按 id 取全文，不碰列表状态", () => {
  const store = () => readFileSync(new URL("./store.svelte.ts", import.meta.url), "utf8");

  it("⭐ 调 userMessageDetail + messageId；不碰 items / unreadCount / state", () => {
    const s = stripComments(store());
    const body = s.match(/async function loadDetail\([^)]*\)[^{]*\{[\s\S]*?\n\}/)?.[0] ?? "";
    expect(body).toContain('ipc.call("userMessageDetail"');
    expect(body).toContain("messageId: id");
    expect(body).not.toMatch(/\bitems\s*=/);
    expect(body).not.toMatch(/\bunreadCount\s*=/);
    expect(body).not.toMatch(/\bstate\s*=(?![=])/);
  });
});
