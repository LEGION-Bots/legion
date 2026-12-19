/**
 * 宣传片演示夹具（promo fixture）—— 开关只有一个：URL 上的 `?promo=1`。
 *
 * ## 为什么有它
 *
 * 对外宣传片 / 对外截图要用 legion 的界面，但**真机截图里全是真名、真对话、
 * 真积分**（`legion-media/legion功能清点` 的「发布前须核」第一条就是这件事）。
 * 快通道（mock）本来就是「同一份 Svelte 界面 + 假数据」——把假数据换成一套
 * **专门为演示写的人设**，就得到一个「长得像生产、又不带任何真实信息」的界面。
 *
 * 对比另一条路（HTML 自己重画一个 legion 界面）：那是**表演**，改一次版就废
 * 一批。这份夹具走的还是真 UI —— `?promo=1` 之后你看到的每一个像素都来自
 * `src/` 里和线上同一份的组件。
 *
 * ## 怎么用
 *
 * ```bash
 * cd crates/legion-webui && npm run dev
 * # 然后开：
 * http://127.0.0.1:1420/?skip-login=1&promo=1
 * ```
 *
 * | 参数 | 作用 |
 * |---|---|
 * | `?promo=1` | 整套人设：伙伴 / 对话 / 待办 / 闹钟 / 消息 / 账户 |
 * | `?todo=empty` `?todo=error` | 照旧能切（待办那侧的场景开关没被吃掉） |
 * | `?account=out` | 照旧能演未登录（账户三态没被吃掉） |
 *
 * 想录 1440×783 的静帧（跟 `legion功能清点/assets/screens/` 同尺寸）：
 *
 * ```bash
 * chrome --headless=new --window-size=1440,783 \
 *   --virtual-time-budget=8000 --screenshot=out.png \
 *   "http://127.0.0.1:1420/?skip-login=1&promo=1"
 * ```
 *
 * ## 这里有哪些数据（要增删改，改这几段就行）
 *
 * 1. `PROMO_CAST` —— 演员表：7 位伙伴（1 总协调 + 6 位；名字 / 岗位 / 头像 / 等级 / 左栏那句话）
 * 2. `promoTurns()` —— 对话：总协调 3 轮（mermaid / 表格 / 工具调用 / 可点选项），
 *    每位伙伴各 1 轮；**最后一段**就是左栏那句 murmur
 * 3. `promoTodo()` —— 待办：2 组 6 列表 15 条（doing / done / 星标 / 备注）
 * 4. `promoAlarms()` —— 闹钟：六条泳道，daily / weekly / once / every 都有
 * 5. `promoInbox()` —— 「你的消息」：5 封，2 封 `expectsReply`
 * 6. `PROMO_ACCOUNT` —— 账户：已登录、额度充足
 *
 * ## 三条纪律（改的时候别破）
 *
 * 1. **左栏那句「它在嘟囔啥」= 该 agent 最新一轮的最后一段**（`conclusionOf` 的
 *    规则：按空行切段、从后往前找第一个 ≥20 字的）。改了对话就把 `murmur`
 *    同步过去 —— `promo-fixture.test.ts` 会逐字比。
 * 2. **id 必须能在 `PROMO_CAST` 里找到** —— 待办 assignee、闹钟泳道、消息 from
 *    都是 `agent:<id>` / `<id>@legion.local`。找不到就是「对着空气演」。
 * 3. **图片写相对路径**（`promo/cover-v4.png` 落在 `public/promo/`，vite dev
 *    自己会服）。别写 http 外链 —— 录屏不一定要有外网。
 *
 * ## ⚠️ 它只活在快通道里
 *
 * `promoActive()` 查的是 `location.search`：Tauri 壳 / 生产构建 / vitest（node）
 * 都读不到 `location` ⇒ 一律走原夹具，一个字节都不受影响。
 */

import type { AccountInfo } from "../account/model";
import { AVATAR_PRESETS } from "../appearance/avatar-presets";
import type { UserInboxMessage } from "../messages/model";
import type { Trigger } from "../schedule/model";
import type { TodoGroup, TodoItem, TodoList, TodoNote } from "../todo/model";
import type {
  Agent,
  AvatarSpec,
  DiscoveredAgent,
  GrowthInfo,
  Personality,
  StoredMessage,
  StoredToolCall,
  StoredTurn,
  VoiceValue,
} from "./contract";

/** URL 上的开关名：`?promo=1`。 */
export const PROMO_QUERY_KEY = "promo";

/** 现在是不是「宣传片夹具」模式。非浏览器环境（node / Tauri 没有 location 这回事）一律 false。 */
export function promoActive(): boolean {
  if (typeof location === "undefined") return false;
  return new URLSearchParams(location.search).get(PROMO_QUERY_KEY) === "1";
}

// ─────────────────────── 时间小工具 ───────────────────────

/**
 * 相对「现在」的本地时间 → RFC3339（UTC）。
 *
 * `dayOffset`：0 = 今天，-1 = 昨天，1 = 明天。`hour` / `minute` 是**本地**钟点
 * —— 跟用户看到的「09:40」对得上。
 *
 * ⚠️ 今天 09:40 这种时刻，如果恰好在凌晨 0-9 点打开，它会「来自未来」。
 *    对一个**演示夹具**来说这个偏差无所谓（它只是显示用），别为它加一套钟。
 */
function isoAt(dayOffset: number, hour: number, minute = 0): string {
  const d = new Date();
  d.setHours(hour, minute, 0, 0);
  d.setDate(d.getDate() + dayOffset);
  return d.toISOString().replace(/\.\d{3}Z$/, "Z");
}

// ─────────────────────── 演员表 ───────────────────────

type CastMember = {
  id: string;
  name: string;
  /** 左栏名字右边的那句岗位备注（`note`） */
  note: string;
  /** 头像预设 id（`appearance/avatar-presets.ts` 里的 25 个之一） */
  avatarPreset: string;
  /** 头像颜色（`AVATAR_COLORS` 里的 6 个之一） */
  color: string;
  /** 入职日期（工牌上那一行）—— `YYYY-MM-DD` */
  joined: string;
  voice: VoiceValue;
  personality: Personality;
  /** 攒了多少条记忆 → 等级 / 进度由 `growthOf` 按 10n² 的曲线算出来 */
  count: number;
  /** 左栏第二行那句话 —— **必须等于该 agent 最新一轮的最后一段**（见文件头纪律 1） */
  murmur: string;
};

/**
 * 等级 / 进度 —— 按 `10n²` 的曲线从「记忆条数」反推（地板 0 / 10 / 40 / 90 / 160 / 250 …）。
 *
 * ⚠️ 真实曲线住在 Rust（`legion_core::domain::level`），这里只是**顺着它的形状**
 *    造几条**看起来自洽**的假数据（别让 Lv.5 那条写着「还差 3 条」）。
 *    这不是第二份实现 —— 它不算任何真人的等级。
 */
function growthOf(count: number): GrowthInfo {
  const level = Math.floor(Math.sqrt(count / 10));
  const currentFloor = 10 * level * level;
  const nextFloor = 10 * (level + 1) * (level + 1);
  return {
    count,
    level,
    currentFloor,
    nextFloor,
    progress: (count - currentFloor) / (nextFloor - currentFloor),
    remaining: nextFloor - count,
  };
}

/**
 * 演员表 —— 一个正在做「发布片」的小工作室：一位总协调 + 七位伙伴。
 *
 * ⚠️ 名字全部是**编的**（不是 legion 里任何一位真 agent）—— 对外素材要的
 *    就是「看得出是团队、但一个真名都没有」。
 */
export const PROMO_CAST: readonly CastMember[] = [
  {
    id: "aheng",
    name: "阿衡",
    note: "总协调",
    avatarPreset: "star",
    color: "#ff6a1a",
    joined: "2026-09-01",
    voice: "female",
    personality: {
      expressiveness: "verbose",
      thinking: "rigorous",
      posture: "proactive",
      temperament: "calm",
      tags: ["稳", "抓重点"],
    },
    count: 318,
    murmur: "三版开场都收齐了，就等你挑一版，我这边直接往分镜里推。",
  },
  {
    id: "xiaoman",
    name: "小满",
    note: "脚本 · 选题",
    avatarPreset: "chat",
    color: "#4b8bff",
    joined: "2026-09-12",
    voice: "female",
    personality: {
      expressiveness: "verbose",
      thinking: "divergent",
      posture: "proactive",
      temperament: "warm",
      tags: ["说人话", "点子多"],
    },
    count: 141,
    murmur: "开场那句我写了三个版本，第二版最像人话，你挑。",
  },
  {
    id: "changgeng",
    name: "长庚",
    note: "分镜 · 镜头",
    avatarPreset: "camera",
    color: "#a855f7",
    joined: "2026-10-03",
    voice: "male",
    personality: {
      expressiveness: "terse",
      thinking: "rigorous",
      posture: "easygoing",
      temperament: "calm",
      tags: ["画面感"],
    },
    count: 62,
    murmur: "第 7 镜的推轨我改成了横移，你看一眼就定。",
  },
  {
    id: "ajian",
    name: "阿剪",
    note: "剪辑 · 节奏",
    avatarPreset: "rocket",
    color: "#0ea5e9",
    joined: "2026-10-08",
    voice: "male",
    personality: {
      expressiveness: "terse",
      thinking: "divergent",
      posture: "proactive",
      temperament: "warm",
      tags: ["手快", "有节奏"],
    },
    count: 118,
    murmur: "粗剪 2 分 14 秒，比上一版紧了一口气。",
  },
  {
    id: "qinghe",
    name: "青禾",
    note: "美术 · 封面",
    avatarPreset: "palette",
    color: "#e11d48",
    joined: "2026-10-15",
    voice: "female",
    personality: {
      expressiveness: "terse",
      thinking: "divergent",
      posture: "easygoing",
      temperament: "warm",
      tags: ["配色敏感"],
    },
    count: 55,
    murmur: "封面第四版把标题往上提了 24 像素，现在压得住画面。",
  },
  {
    id: "xiaoque",
    name: "小阙",
    note: "前端 · 演示",
    avatarPreset: "sprout",
    color: "#1fbf68",
    joined: "2026-10-20",
    voice: "male",
    personality: {
      expressiveness: "verbose",
      thinking: "rigorous",
      posture: "proactive",
      temperament: "calm",
      tags: ["钻细节"],
    },
    count: 126,
    murmur: "网页演示那一镜的时间轴跑通了，1 倍速正好 18 秒。",
  },
  {
    id: "laowen",
    name: "老温",
    note: "数据 · 资料",
    avatarPreset: "magnifier",
    color: "#4b8bff",
    joined: "2026-11-02",
    voice: "male",
    personality: {
      expressiveness: "terse",
      thinking: "rigorous",
      posture: "easygoing",
      temperament: "calm",
      tags: ["数据说话"],
    },
    count: 207,
    murmur: "评论区三千条跑完了，被问最多的三个问题已经排好。",
  },
];

/** 总协调（`mockConfig.chief` 在 promo 模式下用它）。 */
export const PROMO_CHIEF_ID = "aheng";

/** `id → GrowthInfo`。没有的 id 就是 `null`（不编等级）。 */
export const PROMO_GROWTH: Record<string, GrowthInfo> = Object.fromEntries(
  PROMO_CAST.map((m) => [m.id, growthOf(m.count)]),
);

/** 把演员表的头像预设 id 展开成 `AvatarSpec`（形状来自 `avatar-presets`，颜色是演员表里的那个）。 */
function avatarSpecOf(m: CastMember): AvatarSpec {
  const p = AVATAR_PRESETS.find((x) => x.id === m.avatarPreset);
  if (!p) throw new Error(`promo fixture: 头像预设 "${m.avatarPreset}" 不存在`);
  return { id: p.id, path: p.path, eyes: { ...p.eyes }, color: m.color };
}

/** 左栏用的 `Agent[]`（`mockAgents` 在 promo 模式下用它）。`preview` 给 murmur 的原文。 */
export function promoAgents(): Agent[] {
  return PROMO_CAST.map((m) => ({
    id: m.id,
    name: m.name,
    avatar: [...m.name][0],
    avatarSpec: avatarSpecOf(m),
    preview: m.murmur,
    openTabs: [],
    note: m.note,
  }));
}

/**
 * `listAgents` 用的 `DiscoveredAgent[]`（「磁盘」上的那一份）。
 *
 * ⚠️ `nickname` 一定要给：设置 → 伙伴里显示的是 `nickname || id`
 *    （不给的话那边会显示一堆拼音 id，而左栏显示的是中文名 —— 两边两张脸）。
 */
export function promoDiscovered(): DiscoveredAgent[] {
  return PROMO_CAST.map((m) => ({
    id: m.id,
    name: m.name,
    nickname: m.name,
    home: `~/.legion/profiles/${m.id}`,
    personality: m.personality,
    joined: m.joined,
    avatar: avatarSpecOf(m),
    voice: m.voice,
    note: m.note,
  }));
}

// ─────────────────────── 对话（`mockTurns` 的 promo 版） ───────────────────────

const userMsg = (content: string): StoredMessage => ({
  role: "user",
  content,
  parts: [],
  toolCalls: [],
});

const say = (
  content: string,
  extra: { reasoning?: string; toolCalls?: StoredToolCall[] } = {},
): StoredMessage => ({
  role: "assistant",
  content,
  parts: [],
  ...(extra.reasoning !== undefined ? { reasoning: extra.reasoning } : {}),
  toolCalls: extra.toolCalls ?? [],
});

const toolResult = (toolCallId: string, content: string): StoredMessage => ({
  role: "tool",
  content,
  parts: [],
  toolCalls: [],
  toolCallId,
});

const call = (id: string, name: string, args: unknown): StoredToolCall => ({
  id,
  name,
  arguments: JSON.stringify(args),
});

/** 总协调·第 1 轮：把活拆开（mermaid 流程图 + 表格 + callout + 任务列表）。 */
const AHENG_PLAN = [
  "我拆成五段，每段都有一个人接：",
  "",
  "```mermaid",
  "flowchart LR",
  "  选题 --> 脚本 --> 分镜 --> 剪辑 --> 验收",
  "```",
  "",
  "| 阶段 | 谁来做 | 交付 | 截止 |",
  "|---|---|---|---|",
  "| 脚本 | 小满 | 三版开场 | 周二 |",
  "| 分镜 | 长庚 | 镜头表 | 周三 |",
  "| 剪辑 | 阿剪 | 粗剪 | 周四 |",
  "| 美术 | 青禾 | 封面 | 周四 |",
  "| 验收 | 阿衡 | 验收单 | 周五 |",
  "",
  "> [!IMPORTANT]",
  "> 周四 18:00 是粗剪的硬线 —— 晚一天，调色那一晚就没了。",
  "",
  "- [x] 五段任务都已经记进待办",
  "- [ ] 每人认领自己那一列",
  "- [ ] 周四 18:00 粗剪",
].join("\n");

/** 总协调·第 2 轮：中间那套「工具调用 → 工具结果 → 结论」。 */
const AHENG_TURN2_ANSWER = [
  "分镜跟得上：32 镜里 28 镜已经画完，差的 4 镜里 3 镜在收尾。",
  "",
  "我刚给长庚发了封信，催第 7 镜；他回了就转到你这边。",
].join("\n");

/** 总协调·第 3 轮（最新）：三版开场 + 可点选项。最后一段 = 左栏那句 murmur。 */
const AHENG_THREE_OPENERS = [
  "三版都在这儿了，差别就在第一句话：",
  "",
  "**A｜问题先走**",
  "> 你有多久，没让一个想法真的落地？",
  "",
  "**B｜场景先走**",
  "> 凌晨两点，桌面上还摊着三份没剪完的稿子。",
  "",
  "**C｜数字先走**",
  "> 一个团队，一年做成 1,600 件事 —— 没有一件是加班堆出来的。",
  "",
  "[✅ 就选 B](legion://ask)　[把 A 再写短一点](legion://ask)　[三版并排，我对比着看](legion://ask)",
  "",
  "三版开场都收齐了，就等你挑一版，我这边直接往分镜里推。",
].join("\n");

/** 青禾·第 1 轮：带一张图（`public/promo/cover-v4.png`，vite dev 直接服）。 */
const QINGHE_COVER = [
  "标题往上提了 24 像素，下面给画面留了口气。第四版在这儿：",
  "",
  "![封面 · 第 4 版](promo/cover-v4.png)",
  "",
  "封面第四版把标题往上提了 24 像素，现在压得住画面。",
].join("\n");

/** 老温·第 1 轮：一块 `$$` 公式。 */
const LAOWEN_MATH = [
  "三千条评论跑完了。被问得最多的是三个：怎么用、贵不贵、能不能离线。",
  "",
  "顺手把完播率也算了：",
  "",
  "$$",
  "\\text{完播率} = \\frac{\\text{看到 60 秒的人}}{\\text{播放总量}} = 42.1\\%",
  "$$",
  "",
  "评论区三千条跑完了，被问最多的三个问题已经排好。",
].join("\n");

/**
 * promo 模式的对话（`mockTurns` 在 promo 模式下整张换成它）。
 *
 * ⚠️ `cursor` 越大越新（`agentGetMessages` 按它倒序）。
 * ⚠️ 每个 agent 的**最新一轮**最后一段 = `PROMO_CAST[].murmur` —— 左栏那句
 *    「它在嘟囔啥」就是从这里来的（`App.svelte` 的 `hydrateMurmur`）。
 */
export function promoTurns(): Record<string, StoredTurn[]> {
  return {
    aheng: [
      {
        id: "aheng#1",
        agentId: "aheng",
        startedAt: isoAt(-3, 9, 20),
        elapsedMs: 46_000,
        cursor: 1,
        messages: [
          userMsg("这次发布片的活儿怎么拆？你拿个主意。"),
          say(AHENG_PLAN, { reasoning: "先拆成五段，再对一下谁手上空着。别把活压给同一个人。" }),
        ],
      },
      {
        id: "aheng#2",
        agentId: "aheng",
        startedAt: isoAt(-1, 14, 10),
        elapsedMs: 21_400,
        cursor: 2,
        messages: [
          userMsg("分镜那边跟得上吗？周四要粗剪。"),
          say("我查一下分镜的进度，顺手催一下长庚。", {
            reasoning: "先看分镜的进度，再问一句长庚。",
            toolCalls: [
              call("call_promo_01", "legion_todo_list", { q: "分镜" }),
              call("call_promo_02", "send_msg", {
                to: ["changgeng@legion.local"],
                subject: "分镜到哪了？周四 18:00 粗剪",
                expects_reply: true,
              }),
            ],
          }),
          toolResult(
            "call_promo_01",
            "分镜 · 长庚\n- 第 7 镜：推轨改横移（doing）\n- 镜头表 32 镜（pending）\n\n已画完 28 / 32 镜",
          ),
          toolResult("call_promo_02", "已投递邮局：changgeng@legion.local"),
          say(AHENG_TURN2_ANSWER),
        ],
      },
      {
        id: "aheng#3",
        agentId: "aheng",
        startedAt: isoAt(0, 9, 40),
        elapsedMs: 12_800,
        cursor: 3,
        messages: [
          userMsg("三版开场都发我看看，我看哪个顺。"),
          say("三版都是小满写的，我把它们从待办里捞出来。", {
            reasoning: "先把三版凑齐，再按第一句话分了类。",
            toolCalls: [call("call_promo_03", "legion_todo_list", { q: "开场" })],
          }),
          toolResult(
            "call_promo_03",
            "开场三版：问题先走 / 场景先走 / 数字先走（doing · 小满）\n第 2 版结尾收一句短的（pending · 小满）",
          ),
          say(AHENG_THREE_OPENERS),
        ],
      },
    ],
    xiaoman: [
      {
        id: "xiaoman#1",
        agentId: "xiaoman",
        startedAt: isoAt(-1, 16, 40),
        elapsedMs: 9_600,
        cursor: 1,
        messages: [
          userMsg("开场那句再磨磨，别像广告。"),
          say("磨了三版，都交到阿衡那边了。\n\n开场那句我写了三个版本，第二版最像人话，你挑。"),
        ],
      },
    ],
    changgeng: [
      {
        id: "changgeng#1",
        agentId: "changgeng",
        startedAt: isoAt(-1, 18, 20),
        elapsedMs: 7_300,
        cursor: 1,
        messages: [
          userMsg("第 7 镜那个推轨能不能别晃？"),
          say("能。推轨换成了横移，主体一直贴在中线偏左。\n\n第 7 镜的推轨我改成了横移，你看一眼就定。"),
        ],
      },
    ],
    ajian: [
      {
        id: "ajian#1",
        agentId: "ajian",
        startedAt: isoAt(-1, 16, 5),
        elapsedMs: 38_200,
        cursor: 1,
        messages: [
          userMsg("粗剪出来了吗？"),
          say("导出来了，2 分 14 秒，比上一版短 9 秒。\n\n粗剪 2 分 14 秒，比上一版紧了一口气。"),
        ],
      },
    ],
    qinghe: [
      {
        id: "qinghe#1",
        agentId: "qinghe",
        startedAt: isoAt(0, 9, 15),
        elapsedMs: 15_900,
        cursor: 1,
        messages: [userMsg("封面再压一版吧，标题现在有点飘。"), say(QINGHE_COVER)],
      },
    ],
    xiaoque: [
      {
        id: "xiaoque#1",
        agentId: "xiaoque",
        startedAt: isoAt(-1, 10, 10),
        elapsedMs: 31_500,
        cursor: 1,
        messages: [
          userMsg("网页演示那一镜，时间轴能跑吗？"),
          say(
            "跑通了。光标、打字、卡片滑入都在同一条时间轴上，而且 `?t=秒` 能定格到任意一帧。\n\n网页演示那一镜的时间轴跑通了，1 倍速正好 18 秒。",
          ),
        ],
      },
    ],
    laowen: [
      {
        id: "laowen#1",
        agentId: "laowen",
        startedAt: isoAt(-1, 11, 30),
        elapsedMs: 52_000,
        cursor: 1,
        messages: [userMsg("评论区那批数据，大多数人到底在问什么？"), say(LAOWEN_MATH)],
      },
    ],
  };
}

// ─────────────────────── 待办（`todo/mock.ts` 的 promo 种子） ───────────────────────

export type PromoTodoSeed = { groups: TodoGroup[]; lists: TodoList[]; items: TodoItem[] };

/**
 * 待办种子 —— 一个「发布片 + 演示页」的双组看板。
 *
 * 覆盖的形态：doing / pending / done（已审批）/ cancelled、星标、截止日期、
 * 标签、多条备注（user 写的 / agent 写的）、「发布前须核」那种要盯的条目。
 * ⚠️ 列表的 `openCount` 一律写 0 —— `todo/mock.ts` 的 `recomputeCounts` 会重算。
 */
export function promoTodo(): PromoTodoSeed {
  const t = isoAt;
  const groups: TodoGroup[] = [
    { id: "p-g-film", name: "发布片", sortOrder: 0, createdAt: t(-6, 10) },
    { id: "p-g-web", name: "演示页", sortOrder: 1, createdAt: t(-6, 10) },
  ];

  const list = (id: string, name: string, groupId: string | null, sortOrder: number): TodoList => ({
    id,
    name,
    groupId,
    sortOrder,
    createdAt: t(-6, 10),
    openCount: 0,
  });

  const lists: TodoList[] = [
    list("p-l-script", "脚本", "p-g-film", 0),
    list("p-l-shot", "分镜", "p-g-film", 1),
    list("p-l-cut", "剪辑", "p-g-film", 2),
    list("p-l-art", "美术", "p-g-film", 3),
    list("p-l-web", "演示页", "p-g-web", 0),
    list("p-l-qa", "验收", "p-g-web", 1),
  ];

  const note = (
    id: string,
    itemId: string,
    author: string,
    body: string,
    dayOffset: number,
    sortOrder: number,
  ): TodoNote => ({ id, itemId, body, author, createdAt: t(dayOffset, 14, 30), sortOrder });

  const item = (
    id: string,
    listId: string,
    content: string,
    extra: Partial<TodoItem> = {},
  ): TodoItem => ({
    id,
    listId,
    content,
    notes: [],
    tags: [],
    status: "pending",
    starred: false,
    assignee: null,
    dueAt: null,
    myDayAt: null,
    completedAt: null,
    approvedAt: null,
    createdBy: "user",
    createdAt: t(-3, 9, 0),
    updatedAt: t(-3, 9, 0),
    sortOrder: 0,
    ...extra,
  });

  const items: TodoItem[] = [
    // —— 脚本 ——
    item("p-i-01", "p-l-script", "开场三版：问题先走 / 场景先走 / 数字先走", {
      status: "doing",
      assignee: "agent:xiaoman",
      starred: true,
      dueAt: t(1, 10),
      tags: ["脚本", "开场"],
      notes: [
        note("p-n-01a", "p-i-01", "agent:xiaoman", "三版都写在「发布片 / 脚本」里了，第二版我自己最满意。", -1, 0),
        note("p-n-01b", "p-i-01", "user", "先别定，等我看完三版再说。", -1, 1),
      ],
    }),
    item("p-i-02", "p-l-script", "第 2 版结尾收一句短的", {
      assignee: "agent:xiaoman",
      dueAt: t(2, 10),
      tags: ["脚本"],
    }),
    // —— 分镜 ——
    item("p-i-03", "p-l-shot", "第 7 镜：推轨改横移", {
      status: "doing",
      assignee: "agent:changgeng",
      dueAt: t(1, 10),
      tags: ["分镜"],
    }),
    item("p-i-04", "p-l-shot", "镜头表 32 镜全部画完", {
      assignee: "agent:changgeng",
      dueAt: t(1, 12),
      tags: ["分镜"],
    }),
    // —— 剪辑 ——
    item("p-i-05", "p-l-cut", "粗剪 v2 导出 2:14", {
      status: "doing",
      assignee: "agent:ajian",
      starred: true,
      dueAt: t(1, 18),
      tags: ["剪辑", "硬线"],
    }),
    item("p-i-06", "p-l-cut", "BGM 换回第一版", {
      status: "done",
      completedAt: t(-1, 16, 0),
      approvedAt: t(-1, 16, 30),
    }),
    item("p-i-07", "p-l-cut", "字幕逐句卡点", {
      assignee: "agent:ajian",
      dueAt: t(2, 10),
      tags: ["剪辑"],
    }),
    item("p-i-08", "p-l-cut", "初版配音（不用了）", { status: "cancelled" }),
    // —— 美术 ——
    item("p-i-08b", "p-l-art", "封面第 4 版：标题上移 24px", {
      status: "doing",
      assignee: "agent:qinghe",
      starred: true,
      dueAt: t(0, 18),
      tags: ["封面"],
      notes: [
        note("p-n-08a", "p-i-08b", "agent:qinghe", "标题往上提了 24 像素，底下给画面留了口气。", 0, 0),
      ],
    }),
    item("p-i-09", "p-l-art", "片尾 logo 定格 3 秒", { dueAt: t(2, 10), tags: ["封面"] }),
    // —— 演示页 ——
    item("p-i-10", "p-l-web", "18 秒演示：光标 / 打字 / 卡片滑入", {
      status: "doing",
      assignee: "agent:xiaoque",
      starred: true,
      dueAt: t(1, 10),
      tags: ["演示", "时间轴"],
      notes: [
        note("p-n-10a", "p-i-10", "agent:xiaoque", "时间轴跑通了，`?t=秒` 能定格任意一帧。", -1, 0),
        note("p-n-10b", "p-i-10", "user", "拖文件变卡片那一下再慢 0.2 秒。", -1, 1),
      ],
    }),
    item("p-i-11", "p-l-web", "演示页深色配色对齐主界面", {
      assignee: "agent:xiaoque",
      dueAt: t(2, 10),
      tags: ["演示"],
    }),
    item("p-i-12", "p-l-web", "拖文件 → 附件卡片 那一镜", {
      assignee: "agent:xiaoque",
      dueAt: t(2, 12),
      tags: ["演示"],
    }),
    // —— 验收 ——
    item("p-i-13", "p-l-qa", "四道闸门：typecheck / 测试 / token / i18n", {
      status: "done",
      completedAt: t(-1, 15, 0),
      approvedAt: t(-1, 15, 10),
    }),
    item("p-i-14", "p-l-qa", "对外发布前：脱敏清单逐条过一遍", {
      starred: true,
      dueAt: t(3, 10),
      tags: ["发布前须核"],
    }),
  ];

  return { groups, lists, items };
}

// ─────────────────────── 闹钟（`schedule/mock.ts` 的 promo 种子） ───────────────────────

export type PromoAlarmSpec = {
  agentId: string;
  name: string;
  prompt: string;
  trigger: Trigger;
  enabled?: boolean;
};

/**
 * 闹钟种子 —— 六条泳道（阿衡 / 小满 / 长庚们各占一条），四种 trigger 都有。
 *
 * `today` = 今天本地 00:00 的 epoch 秒（`schedule/mock.ts` 的 `localMidnight`）。
 * 窗口起点由调用方统一设成 `today`（跟默认夹具同一条理由：从 now 起会看见半天空网格）。
 */
export function promoAlarms(today: number): PromoAlarmSpec[] {
  const day = 86_400;
  return [
    {
      agentId: "aheng",
      name: "站会",
      prompt: "把昨天各人的进展收成三行，写进「你的消息」。",
      trigger: { kind: "daily", at: { hour: 9, minute: 30 } },
    },
    {
      agentId: "xiaoman",
      name: "选题雷达",
      prompt: "翻一遍热榜，挑三个今天能写的选题出来。",
      trigger: { kind: "daily", at: { hour: 10, minute: 0 } },
    },
    {
      agentId: "ajian",
      name: "粗剪倒计时",
      prompt: "周四 18:00 硬线：导出粗剪，发验收。",
      trigger: { kind: "once", at: today + 2 * day + 18 * 3600 },
    },
    {
      agentId: "qinghe",
      name: "封面定稿",
      prompt: "把封面第 4 版发出去，等回复。",
      trigger: { kind: "once", at: today + day + 12 * 3600 },
    },
    {
      agentId: "laowen",
      name: "评论周报",
      prompt: "汇总这周的评论关键词，发一份周报。",
      trigger: { kind: "weekly", days: ["fri"], at: { hour: 17, minute: 0 } },
    },
    {
      agentId: "xiaoque",
      name: "演示录屏",
      prompt: "每隔三天录一遍 18 秒的演示页，看时间轴有没有抖。",
      trigger: { kind: "every", everySecs: 3 * 86400, anchor: today + 10 * 3600 },
    },
  ];
}

// ─────────────────────── 「你的消息」（`messages/model.ts` 的 promo 种子） ───────────────────────

/** 「你的消息」的 promo 种子 —— 5 封，2 封 `expectsReply`（「等你回应」那两态都要有）。 */
export function promoInbox(): UserInboxMessage[] {
  return [
    {
      id: "p-msg-01",
      channel: "legion",
      from: "aheng@legion.local",
      fromName: "阿衡",
      subject: "三版开场都齐了，等你挑一版",
      createdAt: isoAt(0, 9, 40),
      expectsReply: true,
      snippet: "A 问题先走 / B 场景先走 / C 数字先走 —— 点开看全文。",
    },
    {
      id: "p-msg-02",
      channel: "legion",
      from: "qinghe@legion.local",
      fromName: "青禾",
      subject: "封面第 4 版：标题上移 24 像素",
      createdAt: isoAt(0, 9, 15),
      expectsReply: true,
      snippet: "标题往上提了 24 像素，底下给画面留了口气。你点个头我就交出去。",
    },
    {
      id: "p-msg-03",
      channel: "legion",
      from: "changgeng@legion.local",
      fromName: "长庚",
      subject: "第 7 镜改成横移了，你看一眼",
      createdAt: isoAt(-1, 18, 20),
      expectsReply: false,
      snippet: "推轨换成横移，主体一直贴在中线偏左。",
    },
    {
      id: "p-msg-04",
      channel: "legion",
      from: "ajian@legion.local",
      fromName: "阿剪",
      subject: "粗剪 v2 导出 2:14，比上一版短 9 秒",
      createdAt: isoAt(-1, 16, 5),
      expectsReply: false,
      snippet: "导出来了，2 分 14 秒。链接在「发布片」的待办里。",
    },
    {
      id: "p-msg-06",
      channel: "legion",
      from: "xiaoque@legion.local",
      fromName: "小阙",
      subject: "[变更] 演示页时间轴跑通：18 秒",
      createdAt: isoAt(-1, 10, 10),
      expectsReply: false,
      snippet: "光标、打字、卡片滑入都在同一条时间轴上。",
    },
  ];
}

/** 点开卡片时的**全文**（跟 `messages/model.ts` 的 `MOCK_BODIES` 同一个形状）。 */
export function promoInboxBodies(): Record<string, string> {
  return {
    "p-msg-01": [
      "三版开场都齐了，都在「发布片 / 脚本」的待办里。",
      "",
      "**A｜问题先走**：你有多久，没让一个想法真的落地？",
      "**B｜场景先走**：凌晨两点，桌面上还摊着三份没剪完的稿子。",
      "**C｜数字先走**：一个团队，一年做成 1,600 件事 —— 没有一件是加班堆出来的。",
      "",
      "你挑一版，我直接往分镜里推。",
    ].join("\n"),
    "p-msg-02": [
      "标题往上提了 24 像素，底下给画面留了一口气。第四版在「发布片 / 美术」的待办里。",
      "",
      "你点个头，我就交出去。",
    ].join("\n"),
    "p-msg-03": [
      "推轨换成了横移，主体一直贴在中线偏左。",
      "",
      "第 7 镜现在不晃了，你看一眼就定。",
    ].join("\n"),
    "p-msg-04": [
      "导出来了，2 分 14 秒，比上一版短 9 秒。",
      "",
      "链接在「发布片 / 剪辑」那条待办里。",
    ].join("\n"),
    "p-msg-06": [
      "演示页那一镜的时间轴跑通了：光标、打字、卡片滑入都在同一条时间轴上。",
      "",
      "1 倍速正好 18 秒，`?t=秒` 能定格到任意一帧。",
    ].join("\n"),
  };
}

// ─────────────────────── 账户 ───────────────────────

/** promo 模式的账户：已登录、额度充足（`?account=out` 仍然能演未登录）。 */
export const PROMO_ACCOUNT: AccountInfo = {
  signedIn: true,
  name: "林照",
  email: "linzhao@example.com",
  provider: "GitHub",
  balance: 2480,
  usedToday: 86,
  usedThisMonth: 1240,
  monthlyQuota: 5000,
  deviceCount: 2,
};
