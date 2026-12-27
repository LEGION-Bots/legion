import { describe, expect, it } from "vitest";
import {
  canSaveCharter,
  CHARTER_FORM_MARKER,
  charterToMarkdown,
  DEFAULT_CHARTER_TITLE,
  emptyCharterForm,
  parseCharter,
  parseDuty,
  proposeTone,
  resolveDuties,
  stripCharterMarker,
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
