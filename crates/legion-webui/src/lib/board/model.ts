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
 *
 * ⭐ 2026-12-25（煊）：**「原样保留（others）」取消** —— 认不得的段落直接算项目纪律原文
 * （旧版把它们塞进只读的 others，结果一份手写章程打开后纪律只剩第一行）。
 * 表单生成的块（项目目录 / 分工）用一行 `<! 表单生成>` 分割标记隔开：
 * 标记之前整块原文 = 项目纪律。
 */

// ───────────────────────── 契约类型（镜像 Rust）─────────────────────────

export type PostKind = "charter" | "notice" | "propose" | "reply";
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
  /** 生命周期（只有 propose 用；其它 kind 恒 open）—— 贴吧化之后它只是**纯标记** */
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

/** `board_create_post` 的入参（Rust `BoardPostInput`）。作者不在这里 —— 壳写死 user。
 *
 * ⭐ 2026-12-27 贴吧化：**帖只要 title + body**（propose 的 wish / why / evidence / scope /
 * ask / cost / refs 没了，`urgent` 也没了 —— 叫醒人改在正文里写 `@<id>` / `@all`）。
 */
export type BoardPostInput = {
  sectionId: string;
  kind: PostKind;
  title?: string;
  body?: string;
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

/** 章程表单的形状（= 标题 + 三段）。 */
export type CharterForm = {
  title: string;
  /** 1. 项目纪律（多行原文，可自带任意 markdown 小标题） */
  discipline: string;
  /** 2. 项目目录（多个路径，一行一条；不验存在） */
  projectPaths: string[];
  /** 3. 分工 */
  duties: Duty[];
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

/**
 * 表单生成部分的**分割标记**（煊 2026-12-25 定）。
 *
 * 独立一行；标记**之前**整块原文 = 项目纪律（可自带 `##` 小标题，不再被切开），
 * 标记**之后** = 表单生成的 `## 项目目录` / `## 分工`。
 * 写法用煊原话的 `<! 表单生成>`。
 *
 * ⚠️ 它是**存储格式**的契约，不是给人看的：**阅读态**渲染前要走 `stripCharterMarker()`
 *   把它从正文里剔掉（#1789；之前会原样露在板上 —— 因为 markdown 渲染把 HTML 转义成纯文本，
 *   写成 `<!-- -->` 反而会变成 `&lt;!-- --&gt;` 那种丑样子）。编辑表单仍靠它做分段：
 *   `parseCharter()` 读的是**原文**（不经 strip）。
 */
// i18n-exempt: 章程 markdown 的数据格式契约（同上，不是 UI 文案）
export const CHARTER_FORM_MARKER = "<! 表单生成>";

/**
 * 阅读态用：把分割标记那一行从章程正文里剔掉（#1789）。
 *
 * 只剔**整行就是标记**的那些行（前后空白不管），并把前后多出来的空行收成一行；
 * 没有标记 ⇒ 原样返回（纯纪律的旧版章程不走这条路也一样）。
 * ⚠️ 只是「怎么显示」，**不动存储**：编辑表单填的仍是带标记的原文。
 * ⚠️ strip 后的 `.trim()` + 连续空行收成 `\n\n` 是**有意的归一化**（#1803 复核 nit）：
 *    代码块里的连续空行也会被动到 —— 显示层的一步，不是保真搬字。
 */
export function stripCharterMarker(body: string): string {
  const lines = body.replace(/\r\n/g, "\n").split("\n");
  const out: string[] = [];
  let stripped = false;
  for (const line of lines) {
    if (line.trim() === CHARTER_FORM_MARKER) {
      stripped = true;
      continue;
    }
    out.push(line);
  }
  if (!stripped) return body;
  return out
    .join("\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
}

/** 空表单（写新章程时用）。 */
export function emptyCharterForm(): CharterForm {
  return {
    title: DEFAULT_CHARTER_TITLE,
    discipline: "",
    projectPaths: [],
    duties: [],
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
 * 新格式：`## 项目纪律` + 纪律原文（可带自己的 `##` 小标题） → 分割标记
 * `<! 表单生成>` → 表单生成的 `## 项目目录` / `## 分工`。
 * 没有表单生成的块（项目目录 / 分工 都空）⇒ 不写标记（纯纪律，解析回去就是纪律原文）。
 */
export function charterToMarkdown(form: CharterForm): string {
  const blocks: string[] = [];
  const discipline = form.discipline.trim();
  if (discipline) blocks.push(`## ${CHARTER_HEADINGS.discipline}\n\n${discipline}`);

  const generated: string[] = [];
  const paths = form.projectPaths.map((p) => p.trim()).filter((p) => p !== "");
  if (paths.length > 0) {
    // 多个目录写成无序列表（单个也写 `- `）：markdown 渲染才不会把两行并成一段
    const lines = paths.map((p) => `- ${codeSpan(p)}`);
    generated.push(`## ${CHARTER_HEADINGS.projectPath}\n\n${lines.join("\n")}`);
  }

  const duties = form.duties
    .map((d) => ({ ...d, label: d.label.trim(), note: d.note.trim() }))
    .filter((d) => d.label !== "" && d.note !== "");
  if (duties.length > 0) {
    const lines = duties.map((d) => `- ${d.label}：${d.note}`);
    generated.push(`## ${CHARTER_HEADINGS.duties}\n\n${lines.join("\n")}`);
  }

  if (generated.length > 0) {
    // 纪律块存在时上一行分割标记：标记之前整块 = 项目纪律，之后 = 表单生成
    if (blocks.length > 0) blocks.push(CHARTER_FORM_MARKER);
    blocks.push(...generated);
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
 * 两种正文都认：
 *
 * - **新格式**（带 `<! 表单生成>` 分割标记）：标记之前整块原文 = `discipline`
 *   （只剥掉 `## 项目纪律` 那一行锚点；里面的 `## 责任链原则` 这类小标题原样保留）；
 *   标记之后按 `## 项目目录` / `## 分工` 两个锚点解析。
 * - **旧格式**（还没带标记的章程，如 v1）：拿 `## 项目目录` / `## 分工` 两个锚点切；
 *   其余全部（前言、`## 目标` 这类自己写的 `##` 小标题）**归进 `discipline`** 原文。
 *   两个锚点都没有 ⇒ 全文即纪律。
 *
 * 锚点外认不得的字不再丢进 `others`（已取消）—— 全部原样归纪律，保存时带回去。
 */
export function parseCharter(body: string): CharterForm {
  const form = emptyCharterForm();
  const lines = body.replace(/\r\n/g, "\n").split("\n");
  const markerAt = lines.findIndex((l) => l.trim() === CHARTER_FORM_MARKER);

  // 标记之前 = 项目纪律原文（新格式）；旧格式（没标记）整篇按锚点切
  const headRaw = markerAt >= 0 ? lines.slice(0, markerAt).join("\n") : "";
  const restLines = markerAt >= 0 ? lines.slice(markerAt + 1) : lines;

  const stray: string[] = [];
  let current: "stray" | "projectPath" | "duties" = "stray";
  let buf: string[] = [];

  const flush = () => {
    const text = buf.join("\n").trim();
    buf = [];
    if (!text) return;
    if (current === "stray") {
      stray.push(text);
      return;
    }
    if (current === "projectPath") {
      // 一行一个路径：新格式是 `- ` 列表，旧数据（单个路径裸代码跨度 / 纯文本）也认
      for (const raw of text.split("\n")) {
        const item = stripCodeSpan(raw.trim().replace(/^[-*]\s+/, ""));
        if (item) form.projectPaths.push(item);
      }
      return;
    }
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
        stray.push(line.trim());
      }
    }
  };

  for (const line of restLines) {
    const h = /^##\s+(.+?)\s*$/.exec(line);
    if (h) {
      flush();
      const name = h[1]!.trim();
      if (name === CHARTER_HEADINGS.projectPath) {
        current = "projectPath";
        continue;
      }
      if (name === CHARTER_HEADINGS.duties) {
        current = "duties";
        continue;
      }
      // 认不得的标题：不是锚点，留在纪律原文里（旧格式的 `## 目标` 等）
      current = "stray";
      buf.push(line);
      continue;
    }
    buf.push(line);
  }
  flush();

  const pieces: string[] = [];
  const head = headRaw.trim();
  if (head) pieces.push(head);
  for (const s of stray) pieces.push(s);
  form.discipline = stripDisciplineAnchor(pieces.join("\n\n"));
  return form;
}

/** 把纪律原文里第一行 `## 项目纪律` 锚点剥掉（写回去时 `charterToMarkdown` 会重加）。 */
function stripDisciplineAnchor(raw: string): string {
  const anchor = new RegExp(`^##\\s+${CHARTER_HEADINGS.discipline}\\s*$`);
  const out: string[] = [];
  let dropped = false;
  for (const line of raw.split("\n")) {
    if (!dropped && anchor.test(line.trim())) {
      dropped = true;
      continue;
    }
    out.push(line);
  }
  return out.join("\n").trim();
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
      form.projectPaths.some((p) => p.trim() !== "") ||
      hasDuty)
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
 * | `accepted` | accepted 已采纳 | `--text-3` + 划线 | 「已采纳」ok 绿 |
 * | `closed` | rejected / withdrawn | `--text-3` + 划线 | 「已驳回」/「已撤回」中性 outline（按 `state` 分） |
 *
 * ⚠️ #1793（a11y）：已结案文字从 `--text-4` / `--text-5`（3.25 / 2.24:1）抬到 `--text-3`
 *    （5.01 / 5.73）；不靠「变淡」表达已结案，靠划线 + 文字 Badge。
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

/**
 * 公告 `validUntil` 的过期态（#1784；按**本地日历日**比，不按小时算 —— 两处各算一遍就会对不上）。
 *
 * | 区间 | kind |
 * |---|---|
 * | 早于今天 | `expired`（带 MM-DD）|
 * | 等于今天 | `today` |
 * | 晚于今天 | `left`（带 N）|
 * | 认不出来（空 / 坏串）| `none` |
 *
 * ⚠️ 上面的正则**只管形状**（`YYYY-MM-DD`）：`2026-13-45` 这类会被 `new Date` 归一成
 *    合法日（2027-02-14）算出个态来，不是 `none`。合法性归后端校验，这里不重做。
 */
export type ValidUntilState =
  | { kind: "none" }
  | { kind: "expired"; mmdd: string }
  | { kind: "today" }
  | { kind: "left"; days: number };

export function validUntilState(raw: string, nowMs: number): ValidUntilState {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(raw.trim());
  if (!m) return { kind: "none" };
  const y = Number(m[1]);
  const mo = Number(m[2]);
  const d = Number(m[3]);
  const now = new Date(nowMs);
  const today = new Date(now.getFullYear(), now.getMonth(), now.getDate()).getTime();
  const due = new Date(y, mo - 1, d).getTime();
  // ⚠️ round 不是 floor：夏令时那天差 23/25 小时，floor 会把「明天」算成「今天」
  const diff = Math.round((due - today) / 86_400_000);
  if (diff < 0) {
    return { kind: "expired", mmdd: `${String(mo).padStart(2, "0")}-${String(d).padStart(2, "0")}` };
  }
  if (diff === 0) return { kind: "today" };
  return { kind: "left", days: diff };
}

/**
 * 「这个伙伴已经在**别的**部门」→ `{ agentId: 部门名 }`（#1785 —— 一个伙伴只能在一个部门）。
 *
 * 纯函数（从 MemberPicker 抽出来，好单测）：`selfId` 是正在编辑的那个部门（新建部门传 `null`）。
 */
export function elsewhereMap(
  sections: { id: string; name: string; members: string[] }[],
  selfId: string | null,
): Record<string, string> {
  const map: Record<string, string> = {};
  for (const s of sections) {
    if (s.id === selfId) continue;
    for (const m of s.members) map[m] = s.name;
  }
  return map;
}

/**
 * 详情头部该不该露「采纳 / 驳回 / 撤回」（#1783）：**只有待拍板的普通帖**。
 *
 * ⚠️ 必须管 `kind`：公告 / 章程的 `state` 恒为 `open`（它们没有拍板这回事）—— 只看 state
 *    的话公告也会露出拍板按钮，点了被后端 `decide_in` 的 kind 守卫拒。
 */
export function canDecide(post: { kind: PostKind; state: PostState }): boolean {
  return post.kind === "propose" && post.state === "open";
}

/**
 * 成员头像条（煊 2026-12-28）：**按实测宽度折**，不再按固定人数（#1784 的「前 8 个」）。
 *
 * 给每个格子的实测宽度、这条可用的总宽、格间距，回「能完整放下的个数」（0..widths.length）。
 * 纯函数 —— 量宽度在组件里（灌进 `widths` / `total`），判法在这里，单测钉住。
 */
export function fitMemberCount(widths: number[], available: number, gap: number): number {
  let used = 0;
  let k = 0;
  for (const w of widths) {
    const next = k === 0 ? w : used + gap + w;
    if (next > available) break;
    used = next;
    k++;
  }
  return k;
}

/**
 * 成员条切分（按实测宽度）：放得下就全露、不出现 `+N`；放不下时**先从总宽里给
 * `+N` 圆片留出 `moreW` + 一个 `gap`** 再数能露几个 —— 折出 `+N` 不许把最后一个头像挤掉。
 *
 * `trailing` = 末尾「＋」按钮的宽 + 它与 track 之间的 gap（这两样不随露几个而变）。
 * `widths` 还没量到（长度对不上 members）⇒ 先全露，等量完再折。
 */
export function splitMembersByWidth(
  members: string[],
  widths: number[],
  opts: { total: number; gap: number; trailing: number; moreW: number },
): { shown: string[]; hidden: string[] } {
  if (members.length === 0) return { shown: [], hidden: [] };
  if (widths.length !== members.length) return { shown: [...members], hidden: [] };
  const { total, gap, trailing, moreW } = opts;
  if (fitMemberCount(widths, total - trailing, gap) >= members.length) {
    return { shown: [...members], hidden: [] };
  }
  const k = fitMemberCount(widths, total - trailing - moreW - gap, gap);
  return { shown: members.slice(0, k), hidden: members.slice(k) };
}

/**
 * 名字列表的分隔符（按当前语言）：中文顿号、英文逗号 + 空格。
 * 写死 `"、"` 的话 en 界面会出现 `5 more: A、B`。
 */
export function nameListSeparator(locale: string): string {
  return locale.toLowerCase().startsWith("zh") ? "、" : ", ";
}
