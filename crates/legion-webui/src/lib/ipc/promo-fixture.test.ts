/**
 * 宣传片演示夹具（`?promo=1`）自己的判据。
 *
 * 为什么夹具也要测（同 `schedule/mock.test.ts` 的理由）：夹具写错了**不会有任何红**
 * —— 快通道里第一眼看到的就是错的东西，而 demo 截完图发出去就收不回来了。
 *
 * 这里钉的是「改了数据别把结构改散」：
 * - 左栏那句 murmur == 该 agent 最新一轮的最后一段（`conclusionOf` 的规则）
 * - id 都对得上（待办 assignee / 闹钟泳道 / 消息 from 必须能在演员表里找到）
 * - 主镜头那几样还在（mermaid / 可点选项 / 图片 / 公式）—— 删了等于宣传片少一镜
 */

import { describe, expect, it } from "vitest";

import { AVATAR_PRESETS } from "$lib/appearance/avatar-presets";

import type { StoredTurn } from "./contract";
// 读图片文件走 `?raw`，不是 `node:fs` —— 本仓库没装 `@types/node`，
// `import "node:fs"` 直接 TS2307（先例：`mermaid-repair-wiring.test.ts` / `icons.test.ts`）。
import coverPng from "../../../public/promo/cover-v4.png?raw";
import {
  PROMO_ACCOUNT,
  PROMO_CAST,
  PROMO_CHIEF_ID,
  PROMO_GROWTH,
  promoActive,
  promoAgents,
  promoAlarms,
  promoDiscovered,
  promoInbox,
  promoInboxBodies,
  promoTodo,
  promoTurns,
} from "./promo-fixture";

const castIds = new Set(PROMO_CAST.map((m) => m.id));
const castById = new Map(PROMO_CAST.map((m) => [m.id, m]));

/**
 * `toBrief` 里的 `conclusionOf` **同一份规则**（按空行切段、从后往前找第一个
 * ≥20 码点的段落）。这里抄一遍是有意的：那个函数没导出，而这条规则要是变了，
 * 左栏那句就会跟对话对不上 —— 这条测试宁可因此红。
 */
function lastReplyOf(turn: StoredTurn): string | undefined {
  const assistant = turn.messages.filter((m) => m.role === "assistant");
  const last = assistant[assistant.length - 1];
  if (!last) return undefined;
  const parts = last.content
    .split("\n\n")
    .map((s) => s.trim())
    .filter((s) => s.length > 0);
  if (parts.length === 0) return undefined;
  for (let i = parts.length - 1; i >= 0; i--) {
    if ([...parts[i]].length >= 20) return parts[i];
  }
  return parts[parts.length - 1];
}

describe("promo fixture · 开关", () => {
  it("node 里没有 location ⇒ promoActive() 是 false（原夹具一个字节不受影响）", () => {
    expect(promoActive()).toBe(false);
  });
});

describe("promo fixture · 演员表", () => {
  it("id 唯一、都有名字 / 岗位 / 备注；总协调在名单里", () => {
    expect(castIds.size).toBe(PROMO_CAST.length);
    expect(castIds.has(PROMO_CHIEF_ID)).toBe(true);
    for (const m of PROMO_CAST) {
      expect(m.name.length, m.id).toBeGreaterThan(0);
      expect(m.note.length, m.id).toBeGreaterThan(0);
      expect(m.murmur.length, m.id).toBeGreaterThan(0);
    }
  });

  it("头像预设 id 真在 AVATAR_PRESETS 里（写错就是 25 个里找不到的那个）", () => {
    for (const m of PROMO_CAST) {
      expect(
        AVATAR_PRESETS.some((p) => p.id === m.avatarPreset),
        `${m.id} 的头像预设 "${m.avatarPreset}" 不存在`,
      ).toBe(true);
    }
  });

  it("等级 / 进度自洽：count 落在 [currentFloor, nextFloor) 里，level 对得上地板", () => {
    for (const m of PROMO_CAST) {
      const g = PROMO_GROWTH[m.id];
      expect(g, m.id).toBeDefined();
      expect(g.count).toBe(m.count);
      expect(g.count).toBeGreaterThanOrEqual(g.currentFloor);
      expect(g.count).toBeLessThan(g.nextFloor);
      expect(g.nextFloor - g.currentFloor).toBeGreaterThan(0);
      expect(g.remaining).toBe(g.nextFloor - g.count);
      expect(g.progress).toBeGreaterThanOrEqual(0);
      expect(g.progress).toBeLessThan(1);
      // 地板 = 10n²（跟 mock 里那三条 canned 的形状一致：90/160、40/90、0/10）
      expect(g.currentFloor).toBe(10 * g.level * g.level);
      expect(g.nextFloor).toBe(10 * (g.level + 1) * (g.level + 1));
    }
  });

  it("promoAgents / promoDiscovered 跟演员表对齐（昵称、备注、头像 spec）", () => {
    const agents = promoAgents();
    const discovered = promoDiscovered();
    expect(agents.map((a) => a.id)).toEqual(PROMO_CAST.map((m) => m.id));
    expect(discovered.map((a) => a.id)).toEqual(PROMO_CAST.map((m) => m.id));
    for (const m of PROMO_CAST) {
      const a = agents.find((x) => x.id === m.id)!;
      const d = discovered.find((x) => x.id === m.id)!;
      expect(a.name).toBe(m.name);
      expect(a.note).toBe(m.note);
      expect(a.avatarSpec?.id).toBe(m.avatarPreset);
      expect(a.avatarSpec?.color).toBe(m.color);
      expect(d.nickname).toBe(m.name); // 设置 → 伙伴显示的是 nickname || id
      expect(d.note).toBe(m.note);
      expect(d.voice).toBe(m.voice);
    }
  });
});

describe("promo fixture · 对话", () => {
  const turns = promoTurns();

  it("每位演员都有对话；turn id 以 `${agentId}#` 开头（agentGetTurn 的前缀校验）", () => {
    for (const m of PROMO_CAST) {
      const list = turns[m.id];
      expect(list, `${m.id} 没有对话`).toBeDefined();
      expect(list.length).toBeGreaterThan(0);
      for (const t of list) {
        expect(t.id.startsWith(`${m.id}#`), t.id).toBe(true);
        expect(t.agentId).toBe(m.id);
      }
    }
    // 没有演员表之外的多余 id（不然「对着空气说话」）
    for (const id of Object.keys(turns)) expect(castIds.has(id), id).toBe(true);
  });

  it("cursor 递增、不重复（agentGetMessages 按它倒序）", () => {
    for (const [id, list] of Object.entries(turns)) {
      const cursors = list.map((t) => t.cursor);
      expect(new Set(cursors).size, id).toBe(cursors.length);
      expect(cursors).toEqual([...cursors].sort((a, b) => a - b));
    }
  });

  it("⭐ 最新一轮的最后一段 == 左栏那句 murmur（`conclusionOf` 的同一份规则）", () => {
    for (const m of PROMO_CAST) {
      const latest = [...turns[m.id]].sort((a, b) => b.cursor - a.cursor)[0];
      expect(lastReplyOf(latest), `${m.id} 的最后一轮`).toBe(m.murmur);
    }
  });

  it("宣传片主镜头那几样还在：mermaid / 可点选项 / 图片 / $$ 公式", () => {
    const all = JSON.stringify(turns);
    expect(all).toContain("```mermaid");
    expect(all).toContain("](legion://ask)");
    expect(all).toContain("![封面 · 第 4 版](promo/cover-v4.png)");
    expect(all).toContain("$$");
  });

  it("对话里引用的图片在 `public/` 下真的存在（vite dev 才服得出来）", () => {
    // ⚠️ `?raw` 配错时会安静地返回空串 —— 所以先验「真读到了」
    expect(coverPng.length).toBeGreaterThan(1000);
  });
});

describe("promo fixture · 待办", () => {
  const { groups, lists, items } = promoTodo();
  const groupIds = new Set(groups.map((g) => g.id));
  const listIds = new Set(lists.map((l) => l.id));

  it("分组 / 列表 / 条目 id 各自唯一", () => {
    expect(new Set(groups.map((g) => g.id)).size).toBe(groups.length);
    expect(listIds.size).toBe(lists.length);
    expect(new Set(items.map((i) => i.id)).size).toBe(items.length);
  });

  it("列表的 groupId 找得到；条目的 listId 找得到（null 除外）", () => {
    for (const l of lists) {
      if (l.groupId !== null) expect(groupIds.has(l.groupId), l.id).toBe(true);
    }
    for (const i of items) {
      if (i.listId !== null) expect(listIds.has(i.listId), i.id).toBe(true);
    }
  });

  it("assignee / createdBy / 备注 author 里的 agent 都在演员表里", () => {
    const assertOwner = (who: string, where: string) => {
      if (who === "user") return;
      expect(who.startsWith("agent:"), `${where}: ${who}`).toBe(true);
      expect(castIds.has(who.slice("agent:".length)), `${where}: ${who}`).toBe(true);
    };
    for (const i of items) {
      if (i.assignee) assertOwner(i.assignee, `${i.id}.assignee`);
      assertOwner(i.createdBy, `${i.id}.createdBy`);
      for (const n of i.notes) assertOwner(n.author, `${i.id}.notes.${n.id}`);
    }
  });

  it("状态四种都有（doing / pending / done / cancelled）、星标 / 截止 / 标签 / 备注也都有", () => {
    expect(new Set(items.map((i) => i.status))).toEqual(
      new Set(["pending", "doing", "done", "cancelled"]),
    );
    expect(items.some((i) => i.starred)).toBe(true);
    expect(items.some((i) => i.dueAt !== null)).toBe(true);
    expect(items.some((i) => i.tags.length > 0)).toBe(true);
    expect(items.some((i) => i.notes.length > 0)).toBe(true);
    expect(items.some((i) => i.notes.some((n) => n.author === "user"))).toBe(true);
    expect(items.some((i) => i.notes.some((n) => n.author.startsWith("agent:")))).toBe(true);
  });
});

describe("promo fixture · 闹钟", () => {
  const today = 1_800_000_000; // 随便一天：这里只看结构
  const alarms = promoAlarms(today);

  it("泳道都在演员表里；四种 trigger 都有", () => {
    for (const a of alarms) expect(castIds.has(a.agentId), a.agentId).toBe(true);
    expect(new Set(alarms.map((a) => a.trigger.kind))).toEqual(
      new Set(["once", "daily", "weekly", "every"]),
    );
  });

  it("每条都有名字和 prompt（界面上就是这两行）", () => {
    for (const a of alarms) {
      expect(a.name.length).toBeGreaterThan(0);
      expect(a.prompt.length).toBeGreaterThan(0);
    }
  });
});

describe("promo fixture · 你的消息", () => {
  const inbox = promoInbox();
  const bodies = promoInboxBodies();

  it("id 唯一；from 的本地部分在演员表里；fromName 跟演员表的名字一致", () => {
    expect(new Set(inbox.map((m) => m.id)).size).toBe(inbox.length);
    for (const m of inbox) {
      const local = m.from.split("@")[0];
      expect(castIds.has(local), m.from).toBe(true);
      expect(m.fromName).toBe(castById.get(local)!.name);
    }
  });

  it("「等你回应」和「知会」两态都有；每封都有全文", () => {
    expect(inbox.some((m) => m.expectsReply)).toBe(true);
    expect(inbox.some((m) => !m.expectsReply)).toBe(true);
    for (const m of inbox) {
      expect(m.snippet.length, m.id).toBeGreaterThan(0);
      expect(bodies[m.id], `${m.id} 没有全文`).toBeDefined();
    }
  });
});

describe("promo fixture · 账户", () => {
  it("已登录、名字 / 邮箱 / 额度都有（对外画面里不能还写着「未登录」）", () => {
    expect(PROMO_ACCOUNT.signedIn).toBe(true);
    expect(PROMO_ACCOUNT.name).toBeTruthy();
    expect(PROMO_ACCOUNT.email).toBeTruthy();
    expect(PROMO_ACCOUNT.balance).toBeGreaterThan(0);
  });
});
