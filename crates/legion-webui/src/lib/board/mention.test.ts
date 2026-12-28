import { describe, expect, it } from "vitest";
import {
  applyMention,
  mentionCandidates,
  mentionSpanAt,
  sectionMentionRoster,
  type MentionSpan,
} from "./mention";
import type { RosterEntry } from "./model";

const roster: RosterEntry[] = [
  { id: "leevirs", label: "李维斯(leevirs)" },
  { id: "er", label: "ER·迹(er)" },
  { id: "cet", label: "CET(cet)" },
];

describe("mentionSpanAt —— 光标准不准在 @ 触发里", () => {
  const at = (text: string, caret = text.length) => mentionSpanAt(text, caret);

  it("刚打一个 @ / 接着打 id / 打昵称，都算触发", () => {
    expect(at("@")).toEqual({ start: 0, end: 1, query: "" });
    expect(at("看看 @er")).toEqual({ start: 3, end: 6, query: "er" });
    expect(at("看看 @李维")).toEqual({ start: 3, end: 6, query: "李维" });
  });

  it("光标在中间时只看光标前面那一段", () => {
    expect(at("@er 你看下", 3)).toEqual({ start: 0, end: 3, query: "er" });
    expect(at("@er 你看下", 0)).toBeNull();
  });

  it("@ 与光标之间有空白 ⇒ 不算（这个词已经打完了）", () => {
    expect(at("@er 你看下")).toBeNull();
    expect(at("@\nnext")).toBeNull();
  });

  it("邮箱样（@ 前面是 id 字符）和 @@ 都不触发", () => {
    expect(at("a@er")).toBeNull();
    expect(at("mail a@cet.com")).toBeNull();
    expect(at("@@")).toBeNull();
    expect(at("x@er", 2)).toBeNull();
  });

  it("光标在 id 字符之间/之前不算（前面没有 @）", () => {
    expect(at("hello", 2)).toBeNull();
    expect(at("", 0)).toBeNull();
  });
});

describe("mentionCandidates —— 只列本部门成员 + all", () => {
  const ids = (q: string) => mentionCandidates(roster, q, "全员").map((c) => c.id);

  it("空 query ⇒ 全部成员 + 末尾一个 all", () => {
    expect(ids("")).toEqual(["leevirs", "er", "cet", "all"]);
  });

  it("按 id / 昵称过滤（大小写不敏感）", () => {
    expect(ids("lee")).toEqual(["leevirs"]);
    expect(ids("ER")).toEqual(["er"]);
    expect(ids("迹")).toEqual(["er"]);
    expect(ids("李维")).toEqual(["leevirs"]);
    expect(ids("全员")).toEqual(["all"]);
    expect(ids("al")).toEqual(["all"]);
  });

  it("匹配不上 ⇒ 空（宿主据此把列表收起）", () => {
    expect(ids("zzz")).toEqual([]);
  });

  it("真有成员叫 all 也不列他 —— 后端 @all 走的是全员", () => {
    const weird: RosterEntry[] = [{ id: "all", label: "all" }];
    expect(mentionCandidates(weird, "", "全员").map((c) => c.kind)).toEqual(["all"]);
  });
});

describe("applyMention —— 把 @query 换成人选", () => {
  const span = (start: number, end: number, query: string): MentionSpan => ({ start, end, query });

  it("句尾选人：补一个空格，光标落在空格后", () => {
    const out = applyMention("@lee", span(0, 4, "lee"), "leevirs");
    expect(out.text).toBe("@leevirs ");
    expect(out.caret).toBe(9);
  });

  it("后面已经跟着空白 / 标点就不重复加空格", () => {
    expect(applyMention("@er 看下", span(0, 3, "er"), "er")).toEqual({
      text: "@er 看下",
      caret: 3,
    });
    expect(applyMention("@er，看下", span(0, 3, "er"), "er")).toEqual({
      text: "@er，看下",
      caret: 3,
    });
  });

  it("后面紧跟 id 字符 ⇒ 必须补空格（否则 @er2 不命中 er）", () => {
    const out = applyMention("@c2看下", span(0, 2, "c"), "cet");
    expect(out.text).toBe("@cet 2看下");
    expect(out.caret).toBe(5);
  });

  it("只替换 @ 那一段，前后文原样保留", () => {
    const out = applyMention("请 @李维 看一下", span(2, 5, "李维"), "leevirs");
    expect(out.text).toBe("请 @leevirs 看一下");
    expect(out.caret).toBe("请 @leevirs".length);
  });
});

describe("sectionMentionRoster —— 按 members 顺序取人", () => {
  it("顺序跟 section.members 一致；缺 profile 的退化成裸 id", () => {
    const list = sectionMentionRoster(["er", "ghost", "cet"], roster);
    expect(list.map((r) => r.label)).toEqual(["ER·迹(er)", "ghost", "CET(cet)"]);
  });
});
