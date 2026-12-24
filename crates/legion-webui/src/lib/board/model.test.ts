import { describe, expect, it } from "vitest";
import {
  canSaveCharter,
  charterToMarkdown,
  DEFAULT_CHARTER_TITLE,
  emptyCharterForm,
  parseCharter,
  parseDuty,
  proposeTone,
  resolveDuties,
} from "./model";

describe("章程 markdown 往返", () => {
  it("表单 → markdown → 表单：三段都完整回来", () => {
    const form = {
      ...emptyCharterForm(),
      title: "部门章程",
      discipline: "- 先读设计稿再动手\n- 改 core 要跑 board 测试",
      projectPath: "C:/Users/kalul/Documents/GitHub/legion",
      duties: [
        { agentId: "zg", label: "阿沉(zg)", note: "后端 / 工具链" },
        { agentId: "xiaoyue", label: "小月(xiaoyue)", note: "mail 域 QA" },
      ],
      others: "",
    };
    const md = charterToMarkdown(form);
    expect(md).toContain("## 项目纪律");
    expect(md).toContain("## 项目目录");
    expect(md).toContain("## 分工");
    const back = parseCharter(md);
    expect(back.title).toBe(DEFAULT_CHARTER_TITLE);
    expect(back.discipline).toBe(form.discipline);
    expect(back.projectPath).toBe(form.projectPath);
    expect(back.duties).toEqual(form.duties);
    expect(back.others).toBe("");
  });

  it("空块整段不写；三段全空 ⇒ 空串", () => {
    const form = { ...emptyCharterForm(), discipline: "  " };
    expect(charterToMarkdown(form)).toBe("");
    const onlyPath = charterToMarkdown({ ...emptyCharterForm(), projectPath: "/p" });
    expect(onlyPath).toBe("## 项目目录\n\n`/p`");
    expect(onlyPath).not.toContain("项目纪律");
    expect(onlyPath).not.toContain("分工");
  });

  it("认不得的段落（agent / 手写 charter）原样进 others、保存时带回去", () => {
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
    expect(form.discipline).toBe("不许在周五发版");
    expect(form.others).toContain("前言一句话。");
    expect(form.others).toContain("## 目标");
    expect(form.others).toContain("- 一条列表");

    // 改一刀纪律再保存：others 原样带回去（不丢）
    const out = charterToMarkdown({ ...form, discipline: "新版纪律" });
    expect(out).toContain("新版纪律");
    expect(out).toContain("## 目标");
    expect(out).toContain("把板做出来");
    expect(out).toContain("前言一句话。");
    // 再解析回来，others 仍认得（幂等）
    expect(parseCharter(out).others).toBe(form.others);
  });

  it("路径带反引号也能解析回来", () => {
    const p = "/odd/pa`th/x";
    const md = charterToMarkdown({ ...emptyCharterForm(), projectPath: p });
    expect(parseCharter(md).projectPath).toBe(p);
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
    expect(canSaveCharter({ ...emptyCharterForm(), projectPath: "/x" })).toBe(true);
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
  it("open 默认；accepted = 淡+划线+绿 Badge；rejected / withdrawn = 更淡+划线、不戴 Badge", () => {
    expect(proposeTone("open")).toBe("open");
    expect(proposeTone("accepted")).toBe("accepted");
    expect(proposeTone("rejected")).toBe("closed");
    expect(proposeTone("withdrawn")).toBe("closed");
  });
});
