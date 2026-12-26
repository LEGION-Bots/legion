/**
 * 部门白板的**快通道 mock 处理器**（只给 `mock-adapter.ts` 用）。
 *
 * ⚠️ 这是假数据，不是第二份实现：真实现只有 `legion-core::board` 一份（有单测）。
 * 这里只保证「界面接得上、形状对、变更有反馈」—— 校验（如「一份章程」不变量、
 * V9 一 agent 一部门）不在这里重复实现，错了就让真后端拒。
 */

import type { BoardPost, BoardView, SectionView, Thread } from "./model";
import { todoMockHandlers } from "$lib/todo/mock";

const now = (): string => new Date().toISOString();

function basePost(over: Partial<BoardPost> & Pick<BoardPost, "id" | "kind">): BoardPost {
  return {
    sectionId: "sec_rd",
    replyTo: null,
    seq: 1,
    authorKind: "user",
    authorId: "user",
    title: "",
    body: "",
    wish: null,
    why: null,
    evidence: null,
    scope: null,
    ask: null,
    cost: null,
    refs: [],
    state: "open",
    decidedBy: null,
    decidedAt: null,
    decisionReason: null,
    outcome: null,
    version: 1,
    supersedes: null,
    validUntil: null,
    reviewBy: null,
    urgent: false,
    createdAt: now(),
    updatedAt: now(),
    ...over,
  };
}

const CHARTER_BODY = `## 项目纪律

- 先读设计稿再动手
- 改 core 要跑 board 测试

<! 表单生成>

## 项目目录

- \`C:/Users/kalul/Documents/GitHub/legion\`
- \`C:/Users/kalul/Documents/legion_home\`

## 分工

- 阿沉(zg)：后端 / 工具链
- 小月(xiaoyue)：mail 域 QA`;

/** 初始假数据（一个部门、一份章程、一条公告、两条 propose + 回复）。 */
function seed() {
  const section: SectionView = {
    id: "sec_rd",
    name: "研发部",
    sortOrder: 1,
    leadId: "er",
    createdAt: now(),
    todoListId: "list_rd",
    // ⚠️ 跟 mock roster 对齐（`list_agents` 只回 adai / er）—— 成员勾选框要能看到人
    members: ["er", "adai"],
  };

  const charter = basePost({
    id: "post_charter_2",
    kind: "charter",
    title: "部门章程",
    body: CHARTER_BODY,
    version: 2,
    supersedes: "post_charter_1",
    seq: 1,
  });
  const notice = basePost({
    id: "post_notice_1",
    kind: "notice",
    title: "本周目标",
    body: "把 P3 前端做完。",
    seq: 2,
  });
  const p1 = basePost({
    id: "post_propose_1",
    kind: "propose",
    seq: 3,
    authorKind: "agent",
    authorId: "er",
    title: "把 board 的测试挪到单独的 crate",
    body: "core 的 board 测试越来越长。",
    wish: "拆出 legion-board 测试模块",
    why: "测试文件 2000 行，读起来慢",
    evidence: "inferred",
    ask: "cet",
    refs: ["#1749"],
  });
  const p2 = basePost({
    id: "post_propose_2",
    kind: "propose",
    seq: 4,
    authorKind: "agent",
    authorId: "adai",
    title: "侧栏组可折叠",
    body: "……",
    wish: "部门多的时候折叠",
    why: "侧栏会变长",
    evidence: "verified",
    ask: "user",
  });
  const r1 = basePost({
    id: "post_reply_1",
    kind: "reply",
    seq: 5,
    replyTo: "post_propose_1",
    authorKind: "agent",
    authorId: "adai",
    body: "我看看。",
  });
  const r2 = basePost({
    id: "post_reply_2",
    kind: "reply",
    seq: 6,
    replyTo: "post_propose_2",
    authorKind: "agent",
    authorId: "xiaoyue",
    body: "同意，@cet 你来改？",
  });

  return { sections: [section] as SectionView[], posts: [charter, notice, p1, p2, r1, r2] };
}

let db = seed();
let seq = 100;
const nextId = (): string => `post_mock_${++seq}`;

/** 测试里重置（`__MOCK_BOARD__.reset()`）。 */
export function resetBoardMock(): void {
  db = seed();
  seq = 100;
}

function view(sectionId: string): BoardView {
  const section = db.sections.find((s) => s.id === sectionId);
  if (!section) throw new Error(`部门不存在：${sectionId}`);
  const inSection = db.posts.filter((p) => p.sectionId === sectionId);
  const isCharter = (p: BoardPost) => p.kind === "charter";
  const superseded = (p: BoardPost) => inSection.some((n) => n.supersedes === p.id);
  return {
    section,
    charters: inSection.filter((p) => isCharter(p) && !superseded(p)),
    notices: inSection
      .filter((p) => p.kind === "notice" && !superseded(p))
      .sort((a, b) => b.seq - a.seq),
    proposes: inSection.filter((p) => p.kind === "propose").sort((a, b) => b.seq - a.seq),
  };
}

export const boardMockHandlers = {
  boardListSections: async (_args: Record<string, never>): Promise<SectionView[]> =>
    db.sections.map((s) => ({ ...s, members: [...s.members] })),

  boardCreateSection: async (args: {
    name: string;
    members: string[];
    leadId?: string;
  }): Promise<SectionView> => {
    // ⚠️ 跟 core 的 `create_section` 一致（P1.1）：建部门**同事务建一张同名 todo 列表**，
    //    挂到 `todo_list_id` —— 不然快通道里新建的部门右栏永远「还没关联待办列表」。
    const list = await todoMockHandlers.createTodoList({ name: args.name });
    const s: SectionView = {
      id: `sec_mock_${db.sections.length + 1}`,
      name: args.name,
      sortOrder: db.sections.length + 1,
      leadId: args.leadId ?? null,
      createdAt: now(),
      todoListId: list.id,
      members: [...args.members],
    };
    db.sections.push(s);
    return s;
  },

  boardRenameSection: async (args: { id: string; name: string }): Promise<boolean> => {
    const s = db.sections.find((x) => x.id === args.id);
    if (!s || !args.name.trim()) return false;
    s.name = args.name.trim();
    return true;
  },

  /** 解散部门 —— 硬删（连帖子/成员一起；todo 列表不动）。 */
  boardDeleteSection: async (args: { id: string }): Promise<boolean> => {
    const i = db.sections.findIndex((x) => x.id === args.id);
    if (i < 0) return false;
    db.sections.splice(i, 1);
    db.posts = db.posts.filter((p) => p.sectionId !== args.id);
    return true;
  },

  /** 改部门：名称 + 成员 + 领队（一个事务）。 */
  boardUpdateSection: async (args: {
    id: string;
    name: string;
    members: string[];
    leadId: string | null;
  }): Promise<SectionView> => {
    const s = db.sections.find((x) => x.id === args.id);
    if (!s) throw new Error(`部门不存在：${args.id}`);
    if (!args.name.trim()) throw new Error("部门名不能为空");
    if (args.leadId && !args.members.includes(args.leadId)) {
      throw new Error(`领队「${args.leadId}」不在这个部门的成员里`);
    }
    s.name = args.name.trim();
    s.members = [...args.members];
    s.leadId = args.leadId;
    return { ...s, members: [...s.members] };
  },

  boardAddMember: async (args: { sectionId: string; agentId: string }): Promise<SectionView> => {
    const s = db.sections.find((x) => x.id === args.sectionId);
    if (!s) throw new Error(`部门不存在：${args.sectionId}`);
    if (!s.members.includes(args.agentId)) s.members.push(args.agentId);
    return { ...s, members: [...s.members] };
  },

  boardRemoveMember: async (args: { sectionId: string; agentId: string }): Promise<boolean> => {
    const s = db.sections.find((x) => x.id === args.sectionId);
    if (!s || !s.members.includes(args.agentId)) return false;
    s.members = s.members.filter((m) => m !== args.agentId);
    if (s.leadId === args.agentId) s.leadId = null;
    return true;
  },

  boardSetLead: async (args: {
    sectionId: string;
    leadId: string | null;
  }): Promise<SectionView> => {
    const s = db.sections.find((x) => x.id === args.sectionId);
    if (!s) throw new Error(`部门不存在：${args.sectionId}`);
    s.leadId = args.leadId;
    return { ...s, members: [...s.members] };
  },

  boardGetBoard: async (args: { sectionId: string }): Promise<BoardView> => view(args.sectionId),

  boardReadPost: async (args: { sectionId: string; postId: string }): Promise<Thread | null> => {
    const post = db.posts.find((p) => p.id === args.postId && p.sectionId === args.sectionId);
    if (!post) return null;
    const replies = db.posts
      .filter((p) => p.kind === "reply" && p.replyTo === post.id)
      .sort((a, b) => a.seq - b.seq);
    return { post, replies };
  },

  boardCreatePost: async (args: {
    input: import("./model").BoardPostInput;
  }): Promise<BoardPost> => {
    const { input } = args;
    const list = db.posts.filter((p) => p.sectionId === input.sectionId);
    const maxSeq = list.reduce((m, p) => Math.max(m, p.seq), 0);
    const prev = input.supersedes
      ? db.posts.find((p) => p.id === input.supersedes)
      : input.kind === "charter"
        ? list.find((p) => p.kind === "charter" && !list.some((n) => n.supersedes === p.id))
        : undefined;
    const post = basePost({
      id: nextId(),
      kind: input.kind,
      sectionId: input.sectionId,
      seq: maxSeq + 1,
      title: input.title ?? "",
      body: input.body ?? "",
      wish: input.wish ?? null,
      why: input.why ?? null,
      evidence: input.evidence ?? null,
      scope: input.scope ?? null,
      ask: input.ask ?? null,
      cost: input.cost ?? null,
      refs: input.refs ?? [],
      urgent: input.urgent ?? false,
      validUntil: input.validUntil ?? null,
      reviewBy: input.reviewBy ?? null,
      supersedes: prev ? prev.id : null,
      version: input.kind === "charter" || input.kind === "notice" ? (prev ? prev.version + 1 : 1) : 1,
      replyTo: input.replyTo ?? null,
    });
    db.posts.push(post);
    return post;
  },

  boardReply: async (args: {
    sectionId: string;
    postId: string;
    body: string;
  }): Promise<BoardPost> => {
    const list = db.posts.filter((p) => p.sectionId === args.sectionId);
    const maxSeq = list.reduce((m, p) => Math.max(m, p.seq), 0);
    const r = basePost({
      id: nextId(),
      kind: "reply",
      sectionId: args.sectionId,
      replyTo: args.postId,
      seq: maxSeq + 1,
      body: args.body,
    });
    db.posts.push(r);
    return r;
  },

  boardDecide: async (args: {
    sectionId: string;
    postId: string;
    state: "open" | "accepted" | "rejected" | "withdrawn";
    outcome?: string;
    reason?: string;
    /** 拍板回复的标签（界面传 i18n 的 采纳 / 驳回 / 撤回） */
    label: string;
  }): Promise<BoardPost> => {
    const p = db.posts.find((x) => x.id === args.postId && x.sectionId === args.sectionId);
    if (!p) throw new Error(`帖子不存在：${args.postId}`);
    if (p.kind !== "propose") throw new Error("只有 propose 能拍板");
    if (p.state !== "open") throw new Error("这条 propose 已经拍过板了 —— 不再改判");
    p.state = args.state;
    p.decidedBy = "user";
    p.decidedAt = now();
    p.updatedAt = now();
    // 拍板落成一条回复：`[label]` + 文本（空 ⇒ `[label]`），作者 = 拍板人
    const text =
      args.state === "accepted"
        ? (args.outcome ?? "").trim()
        : (args.reason ?? "").trim();
    const list = db.posts.filter((x) => x.sectionId === args.sectionId);
    const maxSeq = list.reduce((m, x) => Math.max(m, x.seq), 0);
    db.posts.push(
      basePost({
        id: nextId(),
        kind: "reply",
        sectionId: args.sectionId,
        replyTo: args.postId,
        seq: maxSeq + 1,
        body: `[${args.label.trim()}]${text}`,
      }),
    );
    return p;
  },

  boardDeletePropose: async (args: { sectionId: string; postId: string }): Promise<boolean> => {
    const i = db.posts.findIndex(
      (x) => x.id === args.postId && x.sectionId === args.sectionId && x.kind === "propose",
    );
    if (i < 0) return false;
    db.posts = db.posts.filter(
      (x) => !(x.sectionId === args.sectionId && x.replyTo === args.postId),
    );
    const j = db.posts.findIndex((x) => x.id === args.postId);
    db.posts.splice(j, 1);
    return true;
  },

  boardEditNotice: async (args: {
    sectionId: string;
    postId: string;
    input: import("./model").NoticeEditInput;
  }): Promise<BoardPost> => {
    const p = db.posts.find(
      (x) => x.id === args.postId && x.sectionId === args.sectionId && x.kind === "notice",
    );
    if (!p) throw new Error(`公告不存在：${args.postId}`);
    p.title = args.input.title.trim();
    p.body = args.input.body.trim();
    p.urgent = args.input.urgent;
    p.validUntil = args.input.validUntil?.trim() || null;
    p.reviewBy = args.input.reviewBy?.trim() || null;
    p.version += 1;
    p.updatedAt = now();
    return p;
  },

  boardDeleteNotice: async (args: { sectionId: string; postId: string }): Promise<boolean> => {
    const i = db.posts.findIndex(
      (x) => x.id === args.postId && x.sectionId === args.sectionId && x.kind === "notice",
    );
    if (i < 0) return false;
    db.posts.splice(i, 1);
    return true;
  },
};
