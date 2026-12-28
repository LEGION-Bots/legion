import { describe, expect, it } from "vitest";
import {
  canDecide,
  canSaveCharter,
  CHARTER_FORM_MARKER,
  charterToMarkdown,
  DEFAULT_CHARTER_TITLE,
  elsewhereMap,
  emptyCharterForm,
  fitMemberCount,
  nameListSeparator,
  parseCharter,
  parseDuty,
  proposeTone,
  resolveDuties,
  splitMembersByWidth,
  stripCharterMarker,
  validUntilState,
} from "./model";

describe("章程 markdown 往返", () => {

  it("表单 → markdown → 表单：三段都完整回来（带分割标记）", () => {
    const form = {
      ...emptyCharterForm(),
      title: "部门章程",
      discipline: "- 先读设计稿再动手\n- 改 core 要跑 board 测试",
      projectPaths: ["C:/Users/kalul/Documents/GitHub/legion", "C:/Users/kalul/Documents/other"],
      duties: [
        { agentId: "zg", label: "阿沉(zg)", note: "后端 / 工具链" },
        { agentId: "xiaoyue", label: "小月(xiaoyue)", note: "mail 域 QA" },
      ],
    };
    const md = charterToMarkdown(form);
    expect(md).toContain("## 项目纪律");
    expect(md).toContain(CHARTER_FORM_MARKER);
    expect(md).toContain("## 项目目录");
    expect(md).toContain("## 分工");
    // 分割标记在纪律之后、表单生成块之前
    expect(md.indexOf("## 项目纪律")).toBeLessThan(md.indexOf(CHARTER_FORM_MARKER));
    expect(md.indexOf(CHARTER_FORM_MARKER)).toBeLessThan(md.indexOf("## 项目目录"));
    const back = parseCharter(md);
    expect(back.title).toBe(DEFAULT_CHARTER_TITLE);
    expect(back.discipline).toBe(form.discipline);
    expect(back.projectPaths).toEqual(form.projectPaths);
    expect(back.duties).toEqual(form.duties);
  });

  it("空块整段不写；三段全空 ⇒ 空串；没有表单生成的块就不写分割标记", () => {
    const form = { ...emptyCharterForm(), discipline: "  " };
    expect(charterToMarkdown(form)).toBe("");
    const onlyPath = charterToMarkdown({ ...emptyCharterForm(), projectPaths: ["/p"] });
    expect(onlyPath).toBe("## 项目目录\n\n- `/p`");
    expect(onlyPath).not.toContain("项目纪律");
    expect(onlyPath).not.toContain("分工");
    expect(onlyPath).not.toContain(CHARTER_FORM_MARKER);

    const onlyDiscipline = charterToMarkdown({ ...emptyCharterForm(), discipline: "只写纪律" });
    expect(onlyDiscipline).toBe("## 项目纪律\n\n只写纪律");
    expect(onlyDiscipline).not.toContain(CHARTER_FORM_MARKER);
    expect(parseCharter(onlyDiscipline).discipline).toBe("只写纪律");
  });

  it("项目纪律里自带 ## 小标题：原样进纪律，不再被切进「原样保留」", () => {
    const form = {
      ...emptyCharterForm(),
      discipline: "第一段。\n\n## 责任链原则\n\n- 谁分派谁监督\n\n## 协作\n\n- 先对齐",
      projectPaths: ["/p"],
    };
    const md = charterToMarkdown(form);
    const back = parseCharter(md);
    expect(back.discipline).toBe(form.discipline);
    expect(back.projectPaths).toEqual(["/p"]);
    // 再存一次不漂
    expect(charterToMarkdown(back)).toBe(md);
  });

  it("旧格式（还没带分割标记的章程，如现行 v1）：子标题全归纪律，只认 项目目录 / 分工 两个锚点", () => {
    const body = [
      "## 项目纪律",
      "",
      "LEGION现在正式进入维护期，往后我们只修修补补，都是小活。",
      "",
      "## 责任链原则",
      "- 谁分派谁监督",
      "",
      "## 发版",
      "1. 由煊发起",
      "",
      "## 项目目录",
      "",
      "`/legion`",
      "",
      "## 分工",
      "",
      "- 阿沉(zg)：后端 / 工具链",
      "- 小月(xiaoyue)：mail 域 QA",
    ].join("\n");
    const form = parseCharter(body);
    expect(form.discipline).toContain("LEGION现在正式进入维护期");
    expect(form.discipline).toContain("## 责任链原则");
    expect(form.discipline).toContain("- 谁分派谁监督");
    expect(form.discipline).toContain("## 发版");
    expect(form.discipline).toContain("1. 由煊发起");
    expect(form.discipline).not.toContain("## 项目纪律");
    expect(form.projectPaths).toEqual(["/legion"]);
    expect(form.duties).toEqual([
      { agentId: "zg", label: "阿沉(zg)", note: "后端 / 工具链" },
      { agentId: "xiaoyue", label: "小月(xiaoyue)", note: "mail 域 QA" },
    ]);
    // 保存成新格式，解析回来不丢字
    const out = charterToMarkdown(form);
    expect(out).toContain(CHARTER_FORM_MARKER);
    expect(parseCharter(out)).toEqual(form);
  });

  it("旧格式散字（前言 / 认不得的标题）全部归纪律，不丢字", () => {
    const body = [
      "前言一句话。",
      "",
      "## 目标",
      "",
      "把板做出来",
      "",
      "## 项目纪律",
      "",
      "不许在周五发版",
      "",
      "## 杂项",
      "",
      "- 一条列表",
    ].join("\n");
    const form = parseCharter(body);
    expect(form.discipline).toContain("前言一句话。");
    expect(form.discipline).toContain("## 目标");
    expect(form.discipline).toContain("把板做出来");
    expect(form.discipline).toContain("不许在周五发版");
    expect(form.discipline).toContain("## 杂项");
    expect(form.discipline).toContain("- 一条列表");
    expect(form.discipline).not.toContain("## 项目纪律");
    expect(form.projectPaths).toEqual([]);
    expect(form.duties).toEqual([]);
    // 改一刀再存：散字都还在（进纪律原文）
    const out = charterToMarkdown({ ...form, discipline: "新版纪律\n\n" + form.discipline });
    expect(parseCharter(out).discipline).toContain("前言一句话。");
    expect(parseCharter(out).discipline).toContain("- 一条列表");
  });

  it("多个项目目录：列表往返；旧格式（单个裸代码跨度）也能读成一条", () => {
    const ps = ["/a", "/b/c"];
    const md = charterToMarkdown({ ...emptyCharterForm(), projectPaths: ps });
    expect(md).toBe("## 项目目录\n\n- `/a`\n- `/b/c`");
    expect(parseCharter(md).projectPaths).toEqual(ps);
    // 旧数据（v1/v2 章程里就是一个裸代码跨度）：读成单条，再存就是新格式
    const legacy = "## 项目目录\n\n`/legion`";
    expect(parseCharter(legacy).projectPaths).toEqual(["/legion"]);
  });

  it("路径带反引号也能解析回来", () => {
    const p = "/odd/pa`th/x";
    const md = charterToMarkdown({ ...emptyCharterForm(), projectPaths: [p] });
    expect(parseCharter(md).projectPaths).toEqual([p]);
  });


  it("分工行：带 id 括号 / 不带括号 / 描述里有冒号", () => {
    expect(parseDuty("阿沉(zg)：后端 / 工具链")).toEqual({
      agentId: "zg",
      label: "阿沉(zg)",
      note: "后端 / 工具链",
    });
    expect(parseDuty("阿沉（zg）: 后端")).toEqual({
      agentId: "zg",
      label: "阿沉（zg）",
      note: "后端",
    });
    expect(parseDuty("adai：QA: 回归")).toEqual({
      agentId: null,
      label: "adai",
      note: "QA: 回归",
    });
    expect(parseDuty("完全自由的一行")).toEqual({
      agentId: null,
      label: "完全自由的一行",
      note: "",
    });
  });

  it("班子没写 id 时按 display 名字认回 roster", () => {
    const roster = [
      { id: "zg", label: "阿沉(zg)" },
      { id: "cet", label: "CET(cet)" },
    ];
    const out = resolveDuties(
      [
        { agentId: null, label: "阿沉(zg)", note: "x" },
        { agentId: null, label: "路人", note: "y" },
        { agentId: "cet", label: "CET(cet)", note: "z" },
      ],
      roster,
    );
    expect(out[0]!.agentId).toBe("zg");
    expect(out[1]!.agentId).toBeNull();
    expect(out[2]!.agentId).toBe("cet");
  });

  it("canSaveCharter：标题 + 至少一块内容，空表单不行", () => {
    expect(canSaveCharter(emptyCharterForm())).toBe(false);
    expect(canSaveCharter({ ...emptyCharterForm(), discipline: "x" })).toBe(true);
    expect(canSaveCharter({ ...emptyCharterForm(), projectPaths: ["/x"] })).toBe(true);
    expect(canSaveCharter({ ...emptyCharterForm(), projectPaths: ["  "] })).toBe(false);
    expect(
      canSaveCharter({
        ...emptyCharterForm(),
        duties: [{ agentId: "zg", label: "阿沉(zg)", note: "后端" }],
      }),
    ).toBe(true);
    // 标题空也不行
    expect(canSaveCharter({ ...emptyCharterForm(), title: " ", discipline: "x" })).toBe(false);
  });
});

describe("proposeTone —— 列表行的视觉档（照待办抽屉）", () => {
  it("open 默认；accepted / rejected / withdrawn 的档位（已结案都是 closed）", () => {
    expect(proposeTone("open")).toBe("open");
    expect(proposeTone("accepted")).toBe("accepted");
    expect(proposeTone("rejected")).toBe("closed");
    expect(proposeTone("withdrawn")).toBe("closed");
  });
});

describe("stripCharterMarker —— 阅读态抹掉 `<! 表单生成>`（#1789）", () => {
  it("带标记的章程：标记那一行消失，前后空行收成一行，其余内容一字不改", () => {
    const body = [
      `## 项目纪律`,
      "",
      "先读设计稿再动手",
      "",
      CHARTER_FORM_MARKER,
      "",
      `## 项目目录`,
      "",
      "- `C:/repo`",
    ].join("\n");
    const out = stripCharterMarker(body);
    expect(out).not.toContain(CHARTER_FORM_MARKER);
    expect(out).toBe(["## 项目纪律", "", "先读设计稿再动手", "", "## 项目目录", "", "- `C:/repo`"].join("\n"));
  });

  it("没有标记（纯纪律的旧版）⇒ 原样返回（不动一个字符）", () => {
    const body = "## 项目纪律\n\n只有纪律\n";
    expect(stripCharterMarker(body)).toBe(body);
  });

  it("表单拼出来的 markdown：阅读态看不到标记，但 parseCharter 读原文仍在（往返不变）", () => {
    const form = {
      ...emptyCharterForm(),
      discipline: "- 先读设计稿再动手",
      projectPaths: ["C:/repo"],
    };
    const md = charterToMarkdown(form);
    expect(md).toContain(CHARTER_FORM_MARKER);
    expect(stripCharterMarker(md)).not.toContain(CHARTER_FORM_MARKER);
    // 原文往返不受 strip 影响
    expect(parseCharter(md).projectPaths).toEqual(["C:/repo"]);
  });
});

describe("validUntilState —— 公告有效期三态（#1784；按本地日历日比）", () => {
  // 2026-12-27 15:30 本地时间
  const NOW = new Date(2026, 11, 27, 15, 30).getTime();

  it("早于今天 → expired + MM-DD；等于今天 → today；晚于今天 → left + N", () => {
    expect(validUntilState("2026-12-26", NOW)).toEqual({ kind: "expired", mmdd: "12-26" });
    expect(validUntilState("2026-12-27", NOW)).toEqual({ kind: "today" });
    expect(validUntilState("2026-12-28", NOW)).toEqual({ kind: "left", days: 1 });
    expect(validUntilState("2027-01-09", NOW)).toEqual({ kind: "left", days: 13 });
  });

  it("带时间后缀（RFC3339）也按日期那段算；认不出来的 ⇒ none", () => {
    expect(validUntilState("2026-12-27T23:59:59+08:00", NOW)).toEqual({ kind: "today" });
    expect(validUntilState("", NOW)).toEqual({ kind: "none" });
    expect(validUntilState("下周五", NOW)).toEqual({ kind: "none" });
  });

  it("同一天不同时刻算结果一致（不是按小时差）", () => {
    const early = new Date(2026, 11, 27, 0, 1).getTime();
    const late = new Date(2026, 11, 27, 23, 59).getTime();
    expect(validUntilState("2026-12-28", early)).toEqual({ kind: "left", days: 1 });
    expect(validUntilState("2026-12-28", late)).toEqual({ kind: "left", days: 1 });
    expect(validUntilState("2026-12-27", late)).toEqual({ kind: "today" });
  });
});

describe("elsewhereMap —— 已在别的部门（#1785）", () => {
  const sections = [
    { id: "a", name: "研发部", members: ["er", "adai"] },
    { id: "b", name: "自媒体", members: ["bonnie"] },
  ];

  it("自己部门的不算「已在别处」；别的部门的人 → 部门名", () => {
    expect(elsewhereMap(sections, "a")).toEqual({ bonnie: "自媒体" });
    expect(elsewhereMap(sections, "b")).toEqual({ er: "研发部", adai: "研发部" });
  });

  it("新建部门（selfId = null）⇒ 所有人都在别处；空列表 ⇒ 空 map", () => {
    expect(elsewhereMap(sections, null)).toEqual({ er: "研发部", adai: "研发部", bonnie: "自媒体" });
    expect(elsewhereMap([], null)).toEqual({});
  });
});

describe("canDecide —— 只有待拍板的普通帖能拍（#1783）", () => {
  it("propose + open ⇒ true；其它 kind 全 false（公告 / 章程 state 恒 open 但不可拍）", () => {
    expect(canDecide({ kind: "propose", state: "open" })).toBe(true);
    expect(canDecide({ kind: "propose", state: "accepted" })).toBe(false);
    expect(canDecide({ kind: "propose", state: "rejected" })).toBe(false);
    expect(canDecide({ kind: "propose", state: "withdrawn" })).toBe(false);
    expect(canDecide({ kind: "notice", state: "open" })).toBe(false);
    expect(canDecide({ kind: "charter", state: "open" })).toBe(false);
    expect(canDecide({ kind: "reply", state: "open" })).toBe(false);
  });
});

describe("fitMemberCount —— 按实测宽度数能放几个（煊 2026-12-28）", () => {
  it("等宽格：个数 × 宽 + 间距 ≤ 可用宽", () => {
    const w = Array(10).fill(64);
    expect(fitMemberCount(w, 0, 12)).toBe(0);
    expect(fitMemberCount(w, 64, 12)).toBe(1);
    expect(fitMemberCount(w, 64 + 12 + 64, 12)).toBe(2);
    expect(fitMemberCount(w, 64 + 12 + 64 + 11, 12)).toBe(2);
  });

  it("不等宽格：按各自的实测宽度累加，放不下下一个就停", () => {
    expect(fitMemberCount([50, 80, 50], 150, 10)).toBe(2); // 50 + 10 + 80 = 140；再 +10+50=200 超
    expect(fitMemberCount([50, 80, 50], 199, 10)).toBe(2);
    expect(fitMemberCount([50, 80, 50], 200, 10)).toBe(3);
  });

  it("空格 / 空名单 ⇒ 0", () => {
    expect(fitMemberCount([], 500, 12)).toBe(0);
    expect(fitMemberCount([64], -10, 12)).toBe(0);
  });
});

describe("splitMembersByWidth —— 成员条按宽折（煊 2026-12-28，替掉「固定露 8 个」）", () => {
  const ids = (n: number) => Array.from({ length: n }, (_, i) => `a${i + 1}`);
  // 格宽 64 / 格间距 12 / 末尾 ＋ 占 trailing 32（gap 8 + 按钮 24）/ +N 圆片 32（同真组件的量法）
  const opts = (total: number) => ({ total, gap: 12, trailing: 32, moreW: 32 });

  it("放得下就全露、不出现 +N（13 个需要 976，总宽 1008 ⇒ 全露）", () => {
    const m = ids(13);
    expect(splitMembersByWidth(m, Array(13).fill(64), opts(1008))).toEqual({ shown: m, hidden: [] });
  });

  it("不按固定 8 个折：800px 能露 9 个，剩下 4 个进 +N", () => {
    const m = ids(13);
    const r = splitMembersByWidth(m, Array(13).fill(64), opts(800));
    // 9 个：9×64 + 8×12 = 672；+ 12(gap) + 32(+N) + 32(trailing) = 748 ≤ 800 ✓
    // 10 个：10×64 + 9×12 = 748；+ 12 + 32 + 32 = 824 > 800 ✗
    expect(r.shown).toEqual(ids(9));
    expect(r.hidden).toEqual(["a10", "a11", "a12", "a13"]);
    expect(r.hidden.length).toBe(4);
  });

  it("折出 +N 时先给它留位置：不加圆片本来能放 10 个，加就得退到 9 个", () => {
    const m = ids(13);
    const w = Array(13).fill(64);
    // 不放 +N：10×64 + 9×12 = 748 ≤ 800-32=768 ⇒ 能放 10 个
    expect(fitMemberCount(w, 800 - 32, 12)).toBe(10);
    const r = splitMembersByWidth(m, w, opts(800));
    const used = r.shown.length * 64 + (r.shown.length - 1) * 12;
    expect(used + 12 + 32 + 32).toBeLessThanOrEqual(800); // 露的 + gap + +N + 末尾 ≤ 总宽
    expect(r.shown.length).toBe(9);
  });

  it("窄到连一个都放不下 ⇒ shown 空、全进 hidden（+N 仍在）", () => {
    const m = ids(3);
    expect(splitMembersByWidth(m, Array(3).fill(64), opts(40))).toEqual({
      shown: [],
      hidden: m,
    });
  });

  it("刚好卡边界：可用宽正好等于 2 个格 + 1 个间距 ⇒ 露 2 个", () => {
    const m = ids(4);
    const exact = 64 + 12 + 64; // 140
    // 全露判据用 total - trailing ⇒ total = 140 + 32；4 个放不下 → 折，+N 再占 32+12
    const r = splitMembersByWidth(m, Array(4).fill(64), opts(exact + 32 + 32 + 12));
    expect(r.shown).toEqual(["a1", "a2"]);
    expect(r.hidden).toEqual(["a3", "a4"]);
  });

  it("空名单 ⇒ 两边都空", () => {
    expect(splitMembersByWidth([], [], opts(500))).toEqual({ shown: [], hidden: [] });
  });

  it("还没量到宽度（widths 长度对不上 members）⇒ 先全露，不误折", () => {
    const m = ids(5);
    expect(splitMembersByWidth(m, [], opts(100))).toEqual({ shown: m, hidden: [] });
  });
});

describe("nameListSeparator —— +N 圆片列名字的分隔符按语言走（#1784）", () => {
  it("zh ⇒ 顿号；en ⇒ 逗号 + 空格（en 界面不能出现「、」）", () => {
    expect(nameListSeparator("zh")).toBe("、");
    expect(nameListSeparator("en")).toBe(", ");
    expect(nameListSeparator("ZH-cn")).toBe("、");
    expect(["a", "b"].join(nameListSeparator("en"))).toBe("a, b");
  });
});
