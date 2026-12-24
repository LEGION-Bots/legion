/**
 * ⭐ 部门白板（section board）的前端类型 + 纯函数 —— P3（#1749）。
 *
 * 形状的**权威定义在 Rust**（`crates/legion-core/src/domain/board.rs`，
 * 全部 `#[serde(rename_all = "camelCase")]`）。这边是同形状的 TS 镜像，
 * 两边必须同时改 —— 一边加字段另一边不知道就是静默丢数据。
 *
 * ## 章程的 markdown 往返（煊 2026-12-24 定）
 *
 * 章程是一篇 `charter` 帖；表单只是它的**一张脸**：
 *
 *   - 保存：表单 → {@link charterToMarkdown} → 存成帖子的 `body`
 *   - 编辑：读取帖子的 `body` → {@link parseCharter} → 填回表单
 *
 * 三个固定 `##` 小标题做锚点：`项目纪律` / `项目目录` / `分工`；空块整段不写。
 * **认不得的段落原样进 `others`，保存时原样带回去**（agent / 手写 charter 不能被编辑一次就吃掉）。
 */

// ───────────────────────── 契约类型（镜像 Rust）─────────────────────────

export type PostKind = "charter" | "notice" | "propose" | "reply";
export type Evidence = "verified" | "inferred" | "unverified";
export type PostState = "open" | "accepted" | "rejected" | "withdrawn";
export type AuthorKind = "user" | "agent";

export type Section = {
  id: string;
  name: string;
  sortOrder: number;
  leadId: string | null;
  createdAt: string;
  /** 关联的 todo 列表（P1.1；`null` = P1.1 之前建的板） */
  todoListId: string | null;
};

export type SectionView = Section & { members: string[] };

/**
 * 成员选择器 / 成员头像条用的名册项（App.svelte 装配）：名字 + 头像。
 *
 * ⚠️ `label` 走 `labelOf(id)`（`昵称(id)`）；`avatar` 是首字母 fallback；
 *    `avatarSpec` 是有没有设过头像（`undefined` ⇒ 退回首字母）。
 */
export type RosterEntry = {
  id: string;
  label: string;
  avatar?: string;
  avatarSpec?: import("$lib/ipc/contract").AvatarSpec | null;
};

export type BoardPost = {
  id: string;
  sectionId: string;
  kind: PostKind;
  replyTo: string | null;
  seq: number;
  authorKind: AuthorKind;
  authorId: string;
  title: string;
  body: string;
  wish: string | null;
  why: string | null;
  evidence: Evidence | null;
  scope: string | null;
  ask: string | null;
  cost: string | null;
  refs: string[];
  state: PostState;
  decidedBy: string | null;
  decidedAt: string | null;
  /** ⚠️ P5 起不再写（旧数据还在）：理由现在落成一条回复（`[驳回]理由`） */
  decisionReason: string | null;
  /** ⚠️ P5 起不再写（旧数据还在）：产出说明现在落成一条回复（`[采纳]说明`） */
  outcome: string | null;
  version: number;
  supersedes: string | null;
  validUntil: string | null;
  reviewBy: string | null;
  urgent: boolean;
  createdAt: string;
  updatedAt: string;
};

/** 一块板：`charters` / `notices` 是**当前版**；`proposes` 降序（最新在上）。 */
export type BoardView = {
  section: SectionView;
  charters: BoardPost[];
  notices: BoardPost[];
  proposes: BoardPost[];
};

export type Thread = { post: BoardPost; replies: BoardPost[] };

/** `board_create_post` 的入参（Rust `BoardPostInput`）。作者不在这里 —— 壳写死 user。 */
export type BoardPostInput = {
  sectionId: string;
  kind: PostKind;
  title?: string;
  body?: string;
  wish?: string;
  why?: string;
  evidence?: Evidence;
  scope?: string;
  ask?: string;
  cost?: string;
  refs?: string[];
  urgent?: boolean;
  validUntil?: string;
  reviewBy?: string;
  /** charter / notice 改版：指向上一版 */
  supersedes?: string;
  /** kind=reply 必填 */
  replyTo?: string;
};

/** `board_edit_notice` 的入参（Rust `NoticeEditInput`）。 */
export type NoticeEditInput = {
  title: string;
  body: string;
  urgent: boolean;
  validUntil?: string;
  reviewBy?: string;
};

// ───────────────────────── 章程 markdown 往返 ─────────────────────────

/** 表单里的一条分工：`- 阿沉(zg)：后端`。 */
export type Duty = {
  /**
   * 选中的 agent id（括号里那个，稳定）；`null` = 认不出 / 手写的自由文本行。
   * 显示名（label）随昵称变，所以**认 id 不认名字**。
   */
  agentId: string | null;
  /** 显示名（`labelOf(id)` 或自由文本） */
  label: string;
  /** 分工描述（冒号后那一段） */
  note: string;
};

/** 章程表单的形状（= 三段 + 标题 + 认不出的原文）。 */
export type CharterForm = {
  title: string;
  /** 1. 项目纪律（多行纯文本） */
  discipline: string;
  /** 2. 项目目录（一个路径文本，不验存在） */
  projectPath: string;
  /** 3. 分工 */
  duties: Duty[];
  /** 认不出的段落（原样保留，保存时原样带回去） */
  others: string;
};

/** 新章程的默认标题（煊 2026-12-24 定：表单顶部有标题输入框，默认这一句）。 */
// i18n-exempt: 章程 markdown 的默认标题（数据格式，写进帖子正文；不随 UI 语言变）
export const DEFAULT_CHARTER_TITLE = "部门章程";

/** 三个锚点的中文小标题（写进 markdown 的 `## ` 行；解析按它们认）。 */
// i18n-exempt: 三个 ## 锚点标题（markdown 数据格式的契约，agent 感知也按它读；不是 UI 文案）
export const CHARTER_HEADINGS = {
  discipline: "项目纪律",
  projectPath: "项目目录", // i18n-exempt: markdown 锚点（同上）
  duties: "分工", // i18n-exempt: markdown 锚点（同上）
} as const;

/** 空表单（写新章程时用）。 */
export function emptyCharterForm(): CharterForm {
  return {
    title: DEFAULT_CHARTER_TITLE,
    discipline: "",
    projectPath: "",
    duties: [],
    others: "",
  };
}

/** 路径在 markdown 里的写法：包成行内代码（里面本来就有反引号就用双反引号）。 */
function codeSpan(path: string): string {
  if (path.includes("`")) return "`` " + path + " ``";
  return "`" + path + "`";
}

/** 从一行里剥掉行内代码的包壳（`path` / `` path ``）。 */
function stripCodeSpan(line: string): string {
  const s = line.trim();
  if (s.startsWith("``") && s.endsWith("``") && s.length >= 4) return s.slice(2, -2).trim();
  if (s.startsWith("`") && s.endsWith("`") && s.length >= 2) return s.slice(1, -1).trim();
  return s;
}

/** 表单 → markdown（存成 `board_post.body`）。空块整段不写。
 *
 * ⚠️ `others`（认不得的段）摆在**最前**：它可能含“第一个标题之前的散字”——
 * 放到后面会被归到上一个 `##` 块里（实测：前言会被吞进 `项目纪律`）。
 */
export function charterToMarkdown(form: CharterForm): string {
  const blocks: string[] = [];
  const others = form.others.trim();
  if (others) blocks.push(others);
  const discipline = form.discipline.trim();
  if (discipline) blocks.push(`## ${CHARTER_HEADINGS.discipline}\n\n${discipline}`);

  const path = form.projectPath.trim();
  if (path) blocks.push(`## ${CHARTER_HEADINGS.projectPath}\n\n${codeSpan(path)}`);

  const duties = form.duties
    .map((d) => ({ ...d, label: d.label.trim(), note: d.note.trim() }))
    .filter((d) => d.label !== "" && d.note !== "");
  if (duties.length > 0) {
    const lines = duties.map((d) => `- ${d.label}：${d.note}`);
    blocks.push(`## ${CHARTER_HEADINGS.duties}\n\n${lines.join("\n")}`);
  }

  return blocks.join("\n\n");
}

/** 把分工那一行的正文（`- ` 之后）解析成一条 Duty。
 *
 * `label` 是**冒号前的整串**（`阿沉(zg)` / `adai`）—— 跟写回 markdown 时一致，
 * 往返不丢；`agentId` 从括号里拜出来（没有括号 = `null`）。
 */
export function parseDuty(rest: string): Duty {
  const s = rest.trim();
  const cut = s.search(/[:：]/);
  if (cut < 0) return { agentId: null, label: s, note: "" };
  const label = s.slice(0, cut).trim();
  const note = s.slice(cut + 1).trim();
  // `阿沉(zg)` / `阿沉（zg）`：结尾括号里的 id
  const m = /^(.*?)\s*[（(]([A-Za-z0-9_.-]+)[）)]\s*$/.exec(label);
  return {
    agentId: m ? m[2]! : null,
    label,
    note,
  };
}

/**
 * markdown → 表单（解析回显）。**认不得的东西进 `others`**（原样保留）。
 *
 * 规则：按 `^## (.+)$` 切段；认得的三个小标题分别填三段；其余段（含第一个
 * 标题之前的散字）逐字原样收进 `others`（按原顺序拼回去）。
 */
export function parseCharter(body: string): CharterForm {
  const form = emptyCharterForm();
  const lines = body.replace(/\r\n/g, "\n").split("\n");

  const unknown: string[] = [];
  let current: "discipline" | "projectPath" | "duties" | "unknown" = "unknown";
  let buf: string[] = [];

  const flush = () => {
    const text = buf.join("\n").trim();
    buf = [];
    if (current === "unknown") {
      if (text) unknown.push(text);
      return;
    }
    if (!text) return;
    if (current === "discipline") form.discipline = text;
    else if (current === "projectPath") form.projectPath = stripCodeSpan(text.split("\n")[0]!);
    else {
      for (const raw of text.split("\n")) {
        const line = raw.trimEnd();
        if (!line.trim()) continue;
        if (/^[-*]\s+/.test(line)) {
          form.duties.push(parseDuty(line.replace(/^[-*]\s+/, "")));
        } else if (form.duties.length > 0) {
          // 分工块里不符合 `- ` 的行：挂到上一条的描述后面（不丢字）
          const last = form.duties[form.duties.length - 1]!;
          last.note = last.note ? `${last.note}\n${line.trim()}` : line.trim();
        } else {
          unknown.push(line.trim());
        }
      }
    }
  };

  for (const line of lines) {
    const h = /^##\s+(.+?)\s*$/.exec(line);
    if (h) {
      flush();
      const name = h[1]!.trim();
      if (name === CHARTER_HEADINGS.discipline) current = "discipline";
      else if (name === CHARTER_HEADINGS.projectPath) current = "projectPath";
      else if (name === CHARTER_HEADINGS.duties) current = "duties";
      else {
        current = "unknown";
        buf.push(line);
      }
      continue;
    }
    buf.push(line);
  }
  flush();

  form.others = unknown.join("\n\n");
  return form;
}

/**
 * 按 roster 把分工里的 `agentId === null` 的行认回 agent（显示名精确匹配）。
 *
 * 纯函数：roster 传 `{ id, label }[]`（label 就是 `labelOf(id)` 那一串）。
 * 匹配不上的保留 `agentId: null`（自由文本），不硬猜。
 */
export function resolveDuties(
  duties: Duty[],
  roster: { id: string; label: string }[],
): Duty[] {
  return duties.map((d) => {
    if (d.agentId !== null) return d;
    const hit = roster.find((r) => r.label === d.label) ?? roster.find((r) => r.id === d.label);
    return hit ? { ...d, agentId: hit.id } : d;
  });
}

/** 表单里有没有可保存的东西（标题 + 至少一块内容）。 */
export function canSaveCharter(form: CharterForm): boolean {
  const hasDuty = form.duties.some((d) => d.label.trim() !== "" && d.note.trim() !== "");
  return (
    form.title.trim() !== "" &&
    (form.discipline.trim() !== "" ||
      form.projectPath.trim() !== "" ||
      hasDuty ||
      form.others.trim() !== "")
  );
}

/** 帖子的版本标签：`v{n}`。 */
export function versionLabel(of: BoardPost): string {
  return `v${of.version}`;
}

/**
 * propose 状态 → 列表行的视觉档（煊 2026-12-24：照待办抽屉的做法）。
 *
 * | tone | 状态 | 文字 | Badge |
 * |---|---|---|---|
 * | `open` | open 待拍板 | 默认 | 不戴 |
 * | `accepted` | accepted 已采纳 | 淡 `--text-4` + 划线 | 「已采纳」ok 绿 |
 * | `closed` | rejected / withdrawn | 更淡 `--text-5` + 划线 | 不戴 |
 */
export type ProposeTone = "open" | "accepted" | "closed";
export function proposeTone(state: PostState): ProposeTone {
  if (state === "open") return "open";
  return state === "accepted" ? "accepted" : "closed";
}

/** 时间显示：RFC3339 → 本地 MM-DD HH:mm（坏串原样，不编）。 */
export function fmtShortTime(raw: string): string {
  const d = new Date(raw);
  if (Number.isNaN(d.getTime())) return raw;
  return d.toLocaleString(undefined, {
    month: "2-digit",
    day: "2-digit",
    hour: "2-digit",
    minute: "2-digit",
    hour12: false,
  });
}
