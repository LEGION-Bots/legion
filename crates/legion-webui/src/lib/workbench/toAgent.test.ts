/**
 * **真实 profile → 界面 Agent** 的单测。
 *
 * # 这组测试守的不是"功能能跑"，而是一条**诚实纪律**
 *
 * 从前伙伴列表来自写死的夹具（3 个假 agent，其中「小月」磁盘上根本不存在）。
 * 现在改成真扫 `~/.legion/profiles/`。⇒ 界面上每一项都必须能指回一个真实目录。
 *
 * ⚠️ 而"诚实"这件事**很容易在后续改动里被悄悄破坏**：
 * 有人为了让界面好看，往 `toAgent` 里加一句 `preview: "（示例）"`、
 * 或者 `online: true` —— 编译通过、测试全绿、界面更好看，
 * 但那就是**又开始编了**。
 *
 * ⇒ 下面几条测试就拿"缺数据源时必须留空"钉住它。
 */

import { describe, expect, it } from "vitest";
import { avatarOf, deriveView, toAgent, type Agent, type UiState } from "./model";
import type { DiscoveredAgent } from "$lib/ipc/contract";

const profile = (over: Partial<DiscoveredAgent> = {}): DiscoveredAgent => ({
  id: "adai",
  name: "阿呆",
  home: "/Users/x/.legion/profiles/adai",
  ...over,
});

describe("toAgent —— 真实 profile 转界面对象", () => {
  it("id / name 原样带过来（不做任何改写）", () => {
    const a = toAgent(profile({ id: "er", name: "er" }));
    expect(a.id).toBe("er");
    expect(a.name).toBe("er");
  });

  it("⚠️ preview 必须空 —— 聊天记录存储还没做（#29），没有数据源", () => {
    const a = toAgent(profile({ id: "er", name: "er" }));
    expect(a.preview).toBe("");
  });

  it("⚠️ online 必须是 undefined（不知道），不能编成 true 或 false", () => {
    // 这是本文件最重要的一条：
    // 编 `true` 会让界面显示「在线」；编 `false` 会显示「离线」。
    // **两个都是假的**，而后者更危险 —— 用户会去排查一个不存在的问题。
    const a = toAgent(profile());
    expect(a.online).toBeUndefined();
  });

  it("openTabs 是空的（真的还没开任何工作台）", () => {
    const a = toAgent(profile());
    expect(a.openTabs).toEqual([]);
  });

  it("⚠️ 不认识的字段就是没有 —— 不许从 home 之类的地方猜", () => {
    const a = toAgent(profile({ home: "/a/b/c/an-agent" }));
    // 只给三个字段，就别指望变出别的
    //
    // ⚠️ `avatarSpec` 在列表里**是因为它是 `Agent` 上的一个真实字段**
    //    （2026-11-12 加的 bot 头像），不是因为「随便多给一个」。
    //    但它必须是 `undefined` —— 见下一条。
    //
    // ⚠️ `model` / `provider` / `effort` 同理（#619）：Rust 的 `AgentProfile`
    //    本来就有这三个键，只是以前这个类型没声明。它们的值必须是 `undefined`
    //    （见下面那条断言）—— **不能给一个默认模型名**。
    expect(Object.keys(a).sort()).toEqual(
      [
        "avatar",
        "avatarSpec",
        "effort",
        "id",
        "model",
        "name",
        "note",
        "online",
        "openTabs",
        "preview",
        "provider",
      ].sort(),
    );
  });

  it("⚠️ 没配模型的 agent ⇒ model/provider/effort 都是 undefined（不编默认）", () => {
    // 编一个默认模型名 = 把「没单独配」写成「配了个什么」。
    // 跟 `online` / `avatarSpec` 同一条纪律：**没数据源就不显示**。
    const a = toAgent(profile());
    expect(a.model).toBeUndefined();
    expect(a.provider).toBeUndefined();
    expect(a.effort).toBeUndefined();
  });

  it("配了模型 ⇒ 三个字段原样带出来（不归一化、不映射名字）", () => {
    const a = toAgent(
      profile({ model: "deepseek-flash", provider: "dgc", effort: "high" }),
    );
    expect(a.model).toBe("deepseek-flash");
    expect(a.provider).toBe("dgc");
    expect(a.effort).toBe("high");
  });

  it("备注（note）原样透传 —— 纯展示、不加工", () => {
    const a = toAgent(profile({ note: "负责支付与退款" }));
    expect(a.note).toBe("负责支付与退款");
  });

  it("⚠️ 没备注 ⇒ note 是 undefined（不编空串 —— 没填就不显示）", () => {
    const a = toAgent(profile());
    expect(a.note).toBeUndefined();
  });

  it("⚠️ 没有头像 ⇒ avatarSpec 是 undefined，不许编一个默认的形状", () => {
    // 老 profile 全都没有 avatar 字段。平台**不能替它决定「你长什么样」** ——
    // 编一个默认头像跟编一个假昵称是同一种错。
    const a = toAgent(profile());
    expect(a.avatarSpec).toBeUndefined();
    // 但首字母兜底**一定在**（那是「还没定」的诚实表达）
    expect(a.avatar).toBeTruthy();
  });

  it("有头像 ⇒ 原样带出来（不加工、不裁剪）", () => {
    const spec = {
      id: "mug",
      path: "M20 20 H80 V80 H20 Z",
      eyes: { x: 50, y: 46, spacing: 15, scale: 1 },
      color: "#ff6a1a",
    };
    const a = toAgent(profile({ avatar: spec }));
    expect(a.avatarSpec).toEqual(spec);
  });
});

describe("avatarOf —— 头像文字是从 name 派生的（不是存的）", () => {
  it("中文取第一个字", () => {
    expect(avatarOf("阿呆")).toBe("阿");
    expect(avatarOf("小月")).toBe("小");
  });

  it("拉丁字母取前两个字符", () => {
    expect(avatarOf("er")).toBe("er");
    expect(avatarOf("tckm.dai")).toBe("tc");
  });

  it("空名字给个兜底（不会渲染成空白）", () => {
    expect(avatarOf("")).toBe("?");
  });

  it("单字名字就是它自己", () => {
    expect(avatarOf("煊")).toBe("煊");
  });
});

describe("⚠️ 没有 agent 时 deriveView 不许崩", () => {
  const ui = (p: Partial<UiState> = {}): UiState => ({
    activeAgentId: "",
    wbOpen: true,
    tabs: {},
    activeTabByAgent: {},
    ...p,
  });

  it("agent 列表为空 ⇒ 返回 agent: null（而不是 undefined 崩掉）", () => {
    // 真实场景：新装的机器，`~/.legion/profiles/` 还没建
    const v = deriveView(ui(), [], []);
    expect(v.agent).toBeNull();
    expect(v.tabs).toEqual([]);
    expect(v.active).toBeNull();
  });

  it("activeAgentId 指向一个不存在的 agent ⇒ 回落到第一个", () => {
    const agents: Agent[] = [
      { id: "adai", name: "阿呆", avatar: "阿", preview: "", openTabs: [] },
    ];
    const v = deriveView(ui({ activeAgentId: "已经删掉的" }), agents, []);
    expect(v.agent?.id).toBe("adai");
  });

  it("有 agent 但没开工作台 ⇒ 空栏（tabs 空、不是 null）", () => {
    const agents: Agent[] = [
      { id: "adai", name: "阿呆", avatar: "阿", preview: "", openTabs: [] },
    ];
    const v = deriveView(ui({ activeAgentId: "adai" }), agents, []);
    expect(v.agent?.id).toBe("adai");
    expect(v.tabs).toEqual([]);
  });
});
