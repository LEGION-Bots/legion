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

  /** 拉全部未归档部门。失败也置 `sectionsLoaded`（区分「没拉完」和「真没有」）。 */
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

  async decide(
    sectionId: string,
    postId: string,
    state: "accepted" | "rejected" | "withdrawn",
    extra: { outcome?: string; reason?: string } = {},
  ): Promise<BoardPost> {
    const post = await ipc.call("boardDecide", {
      sectionId,
      postId,
      state,
      outcome: extra.outcome,
      reason: extra.reason,
    });
    await this.loadBoard(sectionId);
    return post;
  },

  /** 改一条公告（就地改；服务端不重发叫醒）。 */
  async editNotice(sectionId: string, postId: string, input: NoticeEditInput): Promise<BoardPost> {
    const post = await ipc.call("boardEditNotice", { sectionId, postId, input });
    await this.loadBoard(sectionId);
    return post;
  },

  /** 软删一条公告（`deleted_at`，板上不再出现）。 */
  async deleteNotice(sectionId: string, postId: string): Promise<boolean> {
    const ok = await ipc.call("boardDeleteNotice", { sectionId, postId });
    if (ok) await this.loadBoard(sectionId);
    return ok;
  },

  /** 读一条帖 + 回复（详情 dialog 用）。`null` = 不在这个部门里。 */
  async readPost(sectionId: string, postId: string): Promise<Thread | null> {
    return await ipc.call("boardReadPost", { sectionId, postId });
  },
};
