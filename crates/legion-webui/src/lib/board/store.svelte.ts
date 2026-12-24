/**
 * 部门白板的模块级 store（#1749）。
 *
 * 为什么不塞进 workbench store：部门列表 / 当前板是**平台模块级别**的数据
 * （跟 todo / schedule 一样），换会话不该重拉；而「当前选的是哪个部门」
 * 这一条留在 App.svelte 的本地状态里（跟 `view.agent` 并排的「当前对象」）。
 *
 * ⚠️ 不实时推送（v1）：`onMount` 刷一次 + 用户操作后自己刷新（同 messages）。
 */
import { ipc } from "$lib/ipc";
import type {
  BoardPost,
  BoardPostInput,
  BoardView,
  NoticeEditInput,
  SectionView,
  Thread,
} from "./model";

function errText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

// ───── 部门列表（侧栏组）─────

let sections = $state<SectionView[]>([]);
let sectionsLoaded = $state(false);
let sectionsError = $state("");

// ───── 当前板 ─────

let board = $state<BoardView | null>(null);
let boardLoading = $state(false);
let boardError = $state("");

/** 把改完的 SectionView 贴回 sections 和当前 board.section（避免多拉一次）。 */
function patchSection(updated: SectionView): void {
  sections = sections.map((s) => (s.id === updated.id ? updated : s));
  if (board && board.section.id === updated.id) {
    board = { ...board, section: updated };
  }
}

export const boardStore = {
  get sections(): SectionView[] {
    return sections;
  },
  get sectionsLoaded(): boolean {
    return sectionsLoaded;
  },
  get sectionsError(): string {
    return sectionsError;
  },
  get board(): BoardView | null {
    return board;
  },
  get boardLoading(): boolean {
    return boardLoading;
  },
  get boardError(): string {
    return boardError;
  },

  /** 拉全部部门。失败也置 `sectionsLoaded`（区分「没拉完」和「真没有」）。 */
  async loadSections(): Promise<void> {
    try {
      sections = await ipc.call("boardListSections", {});
      sectionsError = "";
    } catch (e) {
      sectionsError = errText(e);
    } finally {
      sectionsLoaded = true;
    }
  },

  /** 拉一块板（`sectionId` 换掉旧的；失败保留旧的 boardError 让人看见）。 */
  async loadBoard(sectionId: string): Promise<void> {
    boardLoading = true;
    try {
      board = await ipc.call("boardGetBoard", { sectionId });
      boardError = "";
    } catch (e) {
      boardError = errText(e);
    } finally {
      boardLoading = false;
    }
  },

  async createSection(name: string, members: string[], leadId?: string): Promise<SectionView> {
    const s = await ipc.call("boardCreateSection", { name, members, leadId });
    await this.loadSections();
    return s;
  },

  async renameSection(id: string, name: string): Promise<boolean> {
    const ok = await ipc.call("boardRenameSection", { id, name });
    if (ok) await this.loadSections();
    return ok;
  },

  /** 改部门：名称 + 成员 + 领队（一个事务）。 */
  async updateSection(
    id: string,
    name: string,
    members: string[],
    leadId: string | null,
  ): Promise<SectionView> {
    const updated = await ipc.call("boardUpdateSection", { id, name, members, leadId });
    await this.loadSections();
    if (board?.section.id === id) await this.loadBoard(id);
    return updated;
  },

  /** 解散部门 —— 硬删（帖子/成员/水位一起没；todo 列表不动）。 */
  async deleteSection(id: string): Promise<boolean> {
    const ok = await ipc.call("boardDeleteSection", { id });
    if (ok) {
      sections = sections.filter((s) => s.id !== id);
      if (board?.section.id === id) board = null;
    }
    return ok;
  },

  async addMember(sectionId: string, agentId: string): Promise<void> {
    const updated = await ipc.call("boardAddMember", { sectionId, agentId });
    patchSection(updated);
  },

  async removeMember(sectionId: string, agentId: string): Promise<void> {
    const ok = await ipc.call("boardRemoveMember", { sectionId, agentId });
    if (ok) {
      await this.loadSections();
      if (board?.section.id === sectionId) await this.loadBoard(sectionId);
    }
  },

  async setLead(sectionId: string, leadId: string | null): Promise<void> {
    const updated = await ipc.call("boardSetLead", { sectionId, leadId });
    patchSection(updated);
  },

  async createPost(input: BoardPostInput): Promise<BoardPost> {
    const post = await ipc.call("boardCreatePost", { input });
    await this.loadBoard(input.sectionId);
    return post;
  },

  async reply(sectionId: string, postId: string, body: string): Promise<BoardPost> {
    const post = await ipc.call("boardReply", { sectionId, postId, body });
    await this.loadBoard(sectionId);
    return post;
  },

  /**
   * 拍板。`label` = 回复前缀标签（i18n：采纳 / 驳回 / 撤回）——
   * 服务端把拍板落成一条回复：`[label]` + outcome/reason。
   */
  async decide(
    sectionId: string,
    postId: string,
    state: "accepted" | "rejected" | "withdrawn",
    label: string,
    extra: { outcome?: string; reason?: string } = {},
  ): Promise<BoardPost> {
    const post = await ipc.call("boardDecide", {
      sectionId,
      postId,
      state,
      outcome: extra.outcome,
      reason: extra.reason,
      label,
    });
    await this.loadBoard(sectionId);
    return post;
  },

  /** 改一条公告 —— 版本 +1；urgent 勾了就叫醒全员（除作者），没勾不发。 */
  async editNotice(sectionId: string, postId: string, input: NoticeEditInput): Promise<BoardPost> {
    const post = await ipc.call("boardEditNotice", { sectionId, postId, input });
    await this.loadBoard(sectionId);
    return post;
  },

  /** 硬删一条公告（没有废纸篓）。 */
  async deleteNotice(sectionId: string, postId: string): Promise<boolean> {
    const ok = await ipc.call("boardDeleteNotice", { sectionId, postId });
    if (ok) await this.loadBoard(sectionId);
    return ok;
  },

  /** 硬删一条 propose（连同回复；自动建的待办不动）。 */
  async deletePropose(sectionId: string, postId: string): Promise<boolean> {
    const ok = await ipc.call("boardDeletePropose", { sectionId, postId });
    if (ok) await this.loadBoard(sectionId);
    return ok;
  },

  /** 读一条帖 + 回复（详情 dialog 用）。`null` = 不在这个部门里。 */
  async readPost(sectionId: string, postId: string): Promise<Thread | null> {
    return await ipc.call("boardReadPost", { sectionId, postId });
  },
};
