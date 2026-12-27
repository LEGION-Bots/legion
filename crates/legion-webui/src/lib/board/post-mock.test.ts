/**
 * 部门白板 mock —— **贴吧化之后**的帖子形状（2026-12-27，F6）。
 *
 * 锁两件事：
 * - 帖只要 title + body —— 老 propose 字段（wish / why / evidence / scope / ask / cost /
 *   refs / urgent）不在 `BoardPost` 上了（真后端 `legion-core::domain::board::BoardPost` 已经删了）
 * - 公告改版不再有 `urgent`（叫醒改正文 `@`）；删公告连回复一起删（跟 core 一致）
 */

import { beforeEach, describe, expect, it } from "vitest";
import { boardMockHandlers, resetBoardMock } from "./mock";

beforeEach(() => resetBoardMock());

describe("部门白板 mock —— 帖吧化之后的帖子形状", () => {
  it("发一条普通帖只要 title + body；老 propose 字段不在帖子上", async () => {
    const p = await boardMockHandlers.boardCreatePost({
      input: { sectionId: "sec_rd", kind: "propose", title: "标题", body: "正文 @cet" },
    });
    expect(p.kind).toBe("propose");
    expect(p.title).toBe("标题");
    expect(p.body).toBe("正文 @cet");
    for (const gone of ["wish", "why", "evidence", "scope", "ask", "cost", "refs", "urgent"]) {
      expect(Object.keys(p), `老字段 ${gone} 还在 BoardPost 上`).not.toContain(gone);
    }
  });

  it("发一条公告：title + body + 可选 validUntil", async () => {
    const p = await boardMockHandlers.boardCreatePost({
      input: {
        sectionId: "sec_rd",
        kind: "notice",
        title: "公告标题",
        body: "正文 @all",
        validUntil: "2026-12-31",
      },
    });
    expect(p.kind).toBe("notice");
    expect(p.validUntil).toBe("2026-12-31");
    expect(p.title).toBe("公告标题");
  });

  it("改公告：不需要 urgent（入参里根本没这个字段）；版本 +1", async () => {
    const before = (await boardMockHandlers.boardGetBoard({ sectionId: "sec_rd" })).notices[0]!;
    const prevVersion = before.version; // ⚠️ mock 原地改这个对象 —— 先存下来再调
    const p = await boardMockHandlers.boardEditNotice({
      sectionId: "sec_rd",
      postId: before.id,
      input: { title: "新标题", body: "新正文 @user" },
    });
    expect(p.title).toBe("新标题");
    expect(p.version).toBe(prevVersion + 1);
  });

  it("删公告：连它下面的回复一起删（跟 core 的 delete_notice_in 一致）", async () => {
    const n = (await boardMockHandlers.boardGetBoard({ sectionId: "sec_rd" })).notices[0]!;
    const r = await boardMockHandlers.boardReply({
      sectionId: "sec_rd",
      postId: n.id,
      body: "公告也能回了",
    });
    expect(await boardMockHandlers.boardDeleteNotice({ sectionId: "sec_rd", postId: n.id })).toBe(
      true,
    );
    const th = await boardMockHandlers.boardReadPost({ sectionId: "sec_rd", postId: r.id });
    expect(th, "回复跟着公告一起删了").toBeNull();
  });
});
