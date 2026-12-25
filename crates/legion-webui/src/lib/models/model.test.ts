/**
 * `lib/models/model.ts` 的单测 —— **issue #619 那四条陷阱各有一条对应断言**。
 *
 * ⚠️ 这个文件存在的判据：组件里的 `{#if}` 人肉点不到
 * （比如「`vision: null` 混成 `false`」要有对照才能看出差别），
 * 而纯函数可以**成对**地断言。
 */

import { describe, expect, it } from "vitest";
import {
  buildModelList,
  catalogState,
  contextLabel,
  currentPick,
  effortFromProfile,
  isPlatformDefault,
  matchesModel,
  modelLabel,
  defaultPickKey,
  groupByProvider,
  parsePickKey,
  pickKey,
  prefsOf,
  visionBlocked,
  withEffort,
  withModel,
  type CurrentPick,
} from "./model";
import type { ModelChoices, ModelOption } from "$lib/ipc/contract";

describe("matchesModel", () => {
  const m = opt({ display: "星河 Pro", model: "abc-123", provider: "CloudY" });
  it.each(["星河", " PRO ", "ABC-1", "cloudy", "  "])("matches %s", (q) => {
    expect(matchesModel(m, q)).toBe(true);
  });
  it("distinguishes providers and handles absent metadata", () => {
    expect(matchesModel({ ...m, provider: "other" }, "cloudy")).toBe(false);
    expect(matchesModel({ model: "abc", provider: null }, "xyz")).toBe(false);
  });
});

function opt(over: Partial<ModelOption> = {}): ModelOption {
  return {
    model: "deepseek-flash",
    display: "DeepSeek V4.1 Flash",
    context: 1048576,
    vision: true,
    isDefault: false,
    // ⭐ #625 P1：每条模型必须知道自己属于哪个 provider
    provider: "dgc",
    ...over,
  };
}

function choices(over: Partial<ModelChoices> = {}): ModelChoices {
  return {
    models: [opt()],
    defaultModel: "deepseek-flash",
    empty: false,
    unavailableReason: null,
    cachedAt: null,
    stale: false,
    ...over,
  };
}

describe("visionBlocked —— null（不知道）≠ false（不能）", () => {
  it("true ⇒ 不拦", () => {
    expect(visionBlocked(true)).toBe(false);
  });

  it("false ⇒ 拦（唯一敢拦的情况）", () => {
    expect(visionBlocked(false)).toBe(true);
  });

  it("⭐ null ⇒ **不拦**（不知道就不置灰）", () => {
    // 把 null 当 false 的后果：能看图的模型被置灰，用户根本选不了（#612 实测）
    expect(visionBlocked(null)).toBe(false);
  });
});

describe("catalogState —— empty（没配货）≠ unavailable（我们坏了）", () => {
  it("没拉过（null）算 unavailable，但调用方不该编原因", () => {
    expect(catalogState(null)).toBe("unavailable");
  });

  it("有原因 ⇒ unavailable", () => {
    expect(catalogState(choices({ models: [], unavailableReason: "没登录" }))).toBe(
      "unavailable",
    );
  });

  it("⭐ empty: true 且没原因 ⇒ empty（**不是** unavailable）", () => {
    expect(
      catalogState(choices({ models: [], defaultModel: null, empty: true })),
    ).toBe("empty");
  });

  it("⭐ 两个都真 ⇒ 用户先要知道**为什么拉不到**（unavailable 优先）", () => {
    expect(
      catalogState(choices({ models: [], empty: true, unavailableReason: "网络不通" })),
    ).toBe("unavailable");
  });

  it("empty 是 false 但列表空 ⇒ 也只能当 empty（别显示成故障）", () => {
    expect(catalogState(choices({ models: [], empty: false }))).toBe("empty");
  });

  it("正常 ⇒ ready", () => {
    expect(catalogState(choices())).toBe("ready");
  });
});

describe("currentPick —— 别拿 models[0] 兜底", () => {
  it("⭐ defaultModel 是 null 且有模型时，display 仍然是 null", () => {
    // 拿第一个顶上 = 「我们替它选」，而用户以为自己选的就是那个
    const c = choices({ defaultModel: null, models: [opt(), opt({ model: "x" })] });
    const p = currentPick(undefined, c);
    expect(p.kind).toBe("default");
    expect((p as Extract<CurrentPick, { kind: "default" }>).display).toBeNull();
  });

  it("defaultModel 有值 ⇒ 默认态显示**展示名**（不是裸 id）", () => {
    // 清单里查得到 ⇒ 显示 `DeepSeek V4.1 Flash`，跟用户在清单里看到的一致
    const p = currentPick(null, choices());
    expect(p).toEqual({
      kind: "default",
      display: "DeepSeek V4.1 Flash",
      key: "dgc:deepseek-flash",
    });
  });

  it("默认模型不在清单里 ⇒ 显示 id 本身（那也是事实，不编展示名）", () => {
    const p = currentPick(null, choices({ defaultModel: "some-other-model" }));
    // ⚠️ **display 照旧显示**（服务端给的事实），只是**没法打勾**（不知道在哪个 provider）
    expect(p).toEqual({
      kind: "default",
      display: "some-other-model",
      key: null,
    });
  });

  it("还没拉清单 ⇒ 默认态显示 id（至少不说「默认」然后什么都不给）", () => {
    const p = currentPick(null, null);
    expect(p).toEqual({ kind: "default", display: null, key: null });
  });

  it("agent 自己配了、且在清单里 ⇒ 显式态 + 用 display 名", () => {
    const p = currentPick("deepseek-flash", choices());
    expect(p).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: "dgc",
      display: "DeepSeek V4.1 Flash",
      key: "dgc:deepseek-flash",
      offCatalog: false,
    });
  });

  it("⭐ 配了但不在清单里（自定义 provider）⇒ 不纠正，就显示 id", () => {
    const p = currentPick("opencode-go/qwen3.8-flash", choices());
    expect(p).toEqual({
      kind: "explicit",
      model: "opencode-go/qwen3.8-flash",
      provider: null,
      display: "opencode-go/qwen3.8-flash",
      key: null,
      offCatalog: true,
    });
  });

  it("⭐ 写了 provider、清单里只有**别的 provider** 的同名模型 ⇒ 不许拿来当己用", () => {
    // 2026-12-25 真机（#1772）：profile 存 `deepseek:deepseek-flash`（BYOK provider 迁移
    // 没带过来），清单里只剩 `dgc:deepseek-flash`。以前 loose 只按 model 找 ⇒ key 拼成
    // `dgc:deepseek-flash` ⇒ 界面在 dgc 那条打勾 ⇒ 点它值不变 ⇒ 不触发 onValueChange
    // ⇒ 不写盘 ⇒ 永远切不过来。
    const p = currentPick("deepseek-flash", choices(), "deepseek");
    expect(p).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: "deepseek",
      display: "deepseek-flash",
      key: "deepseek:deepseek-flash",
      offCatalog: true,
    });
  });

  it("同名两条（dgc + magpie）⇒ 打勾打到**存的那个 provider** 上，不是排在前面的那条", () => {
    const c = choices({
      models: [opt({ provider: "magpie" }), opt({ provider: "dgc" })],
    });
    expect(currentPick("deepseek-flash", c, "dgc").key).toBe("dgc:deepseek-flash");
    expect(currentPick("deepseek-flash", c, "magpie").key).toBe("magpie:deepseek-flash");
    // 存的是谁都没有的 provider ⇒ 清单外，**不许**借前两条任何一个的 key
    expect(currentPick("deepseek-flash", c, "deepseek")).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: "deepseek",
      display: "deepseek-flash",
      key: "deepseek:deepseek-flash",
      offCatalog: true,
    });
  });

  it("provider 对得上 ⇒ 照旧命中清单里那条（不当成清单外）", () => {
    const p = currentPick("deepseek-flash", choices(), "dgc");
    expect(p).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: "dgc",
      display: "DeepSeek V4.1 Flash",
      key: "dgc:deepseek-flash",
      offCatalog: false,
    });
  });

  it("空串等同「没配」—— 不把它当成一个叫 \"\" 的模型", () => {
    expect(currentPick("   ", choices())).toEqual({
      kind: "default",
      display: "DeepSeek V4.1 Flash",
      key: "dgc:deepseek-flash",
    });
  });

  it("还没拉清单时，配了的模型照样显示（offCatalog 但**不猜**）", () => {
    const p = currentPick("deepseek-flash", null);
    expect(p).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: null,
      display: "deepseek-flash",
      key: null,
      offCatalog: true,
    });
  });
});

describe("contextLabel —— 0 是未知，不是零上下文", () => {
  it("0 ⇒ null（别显示「0 tokens」）", () => {
    expect(contextLabel(0)).toBeNull();
  });

  it("负数 / NaN 也当未知（不崩、不编）", () => {
    expect(contextLabel(-1)).toBeNull();
    expect(contextLabel(Number.NaN)).toBeNull();
  });

  it("常见量级", () => {
    expect(contextLabel(8000)).toBe("8K");
    expect(contextLabel(128000)).toBe("128K");
    expect(contextLabel(1048576)).toBe("1M");
    expect(contextLabel(1_500_000)).toBe("1.5M");
    expect(contextLabel(512)).toBe("512");
  });
});

describe("modelLabel —— 空 display 兜底成 id（不编名字）", () => {
  it("display 为空串 ⇒ 用 model", () => {
    expect(modelLabel(opt({ display: "  ", model: "m1" }))).toBe("m1");
  });

  it("display 正常 ⇒ 用 display", () => {
    expect(modelLabel(opt())).toBe("DeepSeek V4.1 Flash");
  });
});

describe("isPlatformDefault —— 认 defaultModel，不认 isDefault", () => {
  it("⭐ isDefault 为 true 但 defaultModel 指别人 ⇒ 不算默认", () => {
    const m = opt({ model: "a", isDefault: true });
    const c = choices({ defaultModel: "b" });
    expect(isPlatformDefault(m, c)).toBe(false);
  });

  it("defaultModel 指它 ⇒ 算（哪怕 isDefault 是 false）", () => {
    const m = opt({ model: "a", isDefault: false });
    expect(isPlatformDefault(m, choices({ defaultModel: "a" }))).toBe(true);
  });

  it("defaultModel 是 null ⇒ 谁都不是默认（不猜）", () => {
    expect(isPlatformDefault(opt(), choices({ defaultModel: null }))).toBe(false);
  });
});

describe("effortFromProfile —— 不认识就回 null，不编档位", () => {
  it("undefined / null ⇒ null（用平台默认）", () => {
    expect(effortFromProfile(undefined)).toBeNull();
    expect(effortFromProfile(null)).toBeNull();
  });

  it("五档都认", () => {
    for (const e of ["minimal", "low", "medium", "high", "xhigh"] as const) {
      expect(effortFromProfile(e)).toBe(e);
    }
  });

  it("不认识的词 ⇒ null（不是「随便挑一个」）", () => {
    expect(effortFromProfile("highest" as never)).toBeNull();
  });
});

describe("buildModelList —— 顺序是商品排序，不许重排", () => {
  it("原样保留服务端顺序", () => {
    const models = [opt({ model: "z" }), opt({ model: "a" }), opt({ model: "m" })];
    expect(buildModelList(choices({ models })).map((m) => m.model)).toEqual([
      "z",
      "a",
      "m",
    ]);
  });

  it("没拉过 ⇒ 空数组", () => {
    expect(buildModelList(null)).toEqual([]);
  });
});

describe("withModel / withEffort —— 别把没变的那几个抹掉", () => {
  const cur = { model: "deepseek-flash", provider: "dgc", effort: "high" as const };

  it("⭐ 换模型**不该**动 effort（只传 model 会把思考强度抹回默认）", () => {
    expect(withModel(cur, "qwen3.8-flash", "magpie").effort).toBe("high");
  });

  it("⭐⭐ 换模型要把 **provider 一起写**（唯一标识是 (provider, model)）", () => {
    // 只传 model ⇒ 落到平台默认 provider 的同名模型 ⇒ 花错账户、能力可能不同
    expect(withModel(cur, "deepseek-flash", "magpie")).toEqual({
      model: "deepseek-flash",
      provider: "magpie",
      effort: "high",
    });
  });

  it("⭐ 换强度**不该**动 model / provider（只传 effort 会把模型清回默认）", () => {
    expect(withEffort(cur, "low")).toEqual({
      model: "deepseek-flash",
      provider: "dgc",
      effort: "low",
    });
  });

  it("回平台默认（model: null）也保留强度", () => {
    expect(withModel(cur, null, null)).toEqual({
      model: null,
      provider: null,
      effort: "high",
    });
  });

  it("prefsOf：profile 里没配 ⇒ 全 null（不编默认值）", () => {
    expect(prefsOf({})).toEqual({ model: null, provider: null, effort: null });
    expect(prefsOf(null)).toEqual({ model: null, provider: null, effort: null });
  });

  it("prefsOf：profile 有的字段原样拿过来", () => {
    expect(prefsOf({ model: "m", provider: "p", effort: "xhigh" })).toEqual({
      model: "m",
      provider: "p",
      effort: "xhigh",
    });
  });
});

describe("groupByProvider —— 按 provider 分组（官方示例那个形状）", () => {
  it("provider 是空串 ⇒ 一个无名组（不编一个「其他」出来）", () => {
    // ⚠️ `provider` 是必填字段，但理论上可能是空串（后端没给）
    //    —— 那时**不编名字**，画一条不带标题的列表
    const g = groupByProvider([
      opt({ model: "a", provider: "" }),
      opt({ model: "b", provider: "" }),
    ]);
    expect(g).toHaveLength(1);
    expect(g[0].title).toBeNull();
    expect(g[0].models.map((m) => m.model)).toEqual(["a", "b"]);
  });

  it("同一 provider 的归一组（默认按 `m.provider`，不用传第二个参数）", () => {
    const g = groupByProvider([opt({ model: "a" }), opt({ model: "b" })]);
    expect(g).toHaveLength(1);
    expect(g[0].title).toBe("dgc");
    expect(g[0].models.map((m) => m.model)).toEqual(["a", "b"]);
  });

  it("有 provider ⇒ 按首次出现顺序分组，**组内顺序不动**", () => {
    const models = [
      opt({ model: "d1" }),
      opt({ model: "m1" }),
      opt({ model: "d2" }),
      opt({ model: "m2" }),
    ];
    const providerOf = (m: ModelOption) =>
      m.model.startsWith("d") ? "dgc" : "magpie";

    const g = groupByProvider(models, providerOf);
    expect(g.map((x) => x.title)).toEqual(["dgc", "magpie"]);
    // ⚠️ 组内顺序 = 服务端顺序（不是按名字排序）
    expect(g[0].models.map((m) => m.model)).toEqual(["d1", "d2"]);
    expect(g[1].models.map((m) => m.model)).toEqual(["m1", "m2"]);
  });

  it("空清单 ⇒ 空数组（不是一个空组）", () => {
    expect(groupByProvider([])).toEqual([]);
  });
});

// ══════════════════════════════════════════════════════════════
// #625 P1：`(provider, model)` 才是唯一标识
// ══════════════════════════════════════════════════════════════

describe("pickKey / parsePickKey —— 组合 key（同名模型靠它区分）", () => {
  it("往返一致", () => {
    const k = pickKey("magpie", "opencode-go/qwen3.8-flash");
    expect(k).toBe("magpie:opencode-go/qwen3.8-flash");
    expect(parsePickKey(k)).toEqual({
      provider: "magpie",
      model: "opencode-go/qwen3.8-flash",
    });
  });

  it("⭐ model 名里可以有 `:` —— 按**第一个** `:` 分割就还是对的", () => {
    // provider id 的字符集被 providers::validate 限制在 字母/数字/-/_（不含 `:`）
    // ⇒ 第一个 `:` 一定是分隔符。这是**结构保证**，不是「大概不会」。
    expect(parsePickKey("dgc:model:v2:free")).toEqual({
      provider: "dgc",
      model: "model:v2:free",
    });
  });

  it("没有 `:` ⇒ 整段当 model（脏值不崩）", () => {
    expect(parsePickKey("garbage")).toEqual({ provider: "", model: "garbage" });
    expect(parsePickKey("")).toEqual({ provider: "", model: "" });
  });
});

describe("defaultPickKey —— 默认态该打勾在哪一条", () => {
  it("⭐ 同名两条时，用 isDefault 消歧（BYOK 那条不标默认）", () => {
    const c = choices({
      defaultModel: "deepseek-flash",
      models: [
        opt({ model: "deepseek-flash", provider: "magpie", isDefault: false }),
        opt({ model: "deepseek-flash", provider: "dgc", isDefault: true }),
      ],
    });
    expect(defaultPickKey(c)).toBe("dgc:deepseek-flash");
  });

  it("只有 defaultModel、没有 isDefault 标记 ⇒ 退化成按 model 找", () => {
    const c = choices({
      defaultModel: "deepseek-flash",
      models: [opt({ model: "deepseek-flash", provider: "dgc", isDefault: false })],
    });
    expect(defaultPickKey(c)).toBe("dgc:deepseek-flash");
  });

  it("defaultModel 是 null ⇒ null（不猜、不拿 models[0] 兜底）", () => {
    expect(defaultPickKey(choices({ defaultModel: null }))).toBeNull();
  });

  it("清单里没这条 ⇒ null（不知道在哪个 provider，不编）", () => {
    expect(
      defaultPickKey(choices({ defaultModel: "gone", models: [opt({ model: "x" })] })),
    ).toBeNull();
  });

  it("还没拉清单 ⇒ null", () => {
    expect(defaultPickKey(null)).toBeNull();
  });
});

describe("currentPick —— 带上 provider 之后", () => {
  const c = choices({
    defaultModel: "deepseek-flash",
    models: [
      opt({ model: "deepseek-flash", provider: "dgc", isDefault: true }),
      opt({ model: "deepseek-flash", provider: "magpie", isDefault: false }),
    ],
  });

  it("⭐ 默认态：key 指向 dgc 那条（不是 magpie 的同名模型）", () => {
    const p = currentPick(null, c);
    expect(p.kind).toBe("default");
    expect((p as Extract<CurrentPick, { kind: "default" }>).key).toBe(
      "dgc:deepseek-flash",
    );
  });

  it("⭐ 配了 magpie 的同名模型 ⇒ 选中 magpie 那条（provider 精确匹配）", () => {
    const p = currentPick("deepseek-flash", c, "magpie");
    expect(p).toEqual({
      kind: "explicit",
      model: "deepseek-flash",
      provider: "magpie",
      display: "DeepSeek V4.1 Flash",
      key: "magpie:deepseek-flash",
      offCatalog: false,
    });
  });

  it("老 profile 没写 provider ⇒ 退化成按 model 找（那时它确实走平台默认 provider）", () => {
    const p = currentPick("deepseek-flash", c, null);
    expect(p.kind).toBe("explicit");
    expect((p as Extract<CurrentPick, { kind: "explicit" }>).key).toBe(
      "dgc:deepseek-flash",
    );
  });

  it("清单里没有它 ⇒ offCatalog 且 key 为 null（不假装能匹配）", () => {
    const p = currentPick("byok/mine", c, null);
    expect(p).toMatchObject({ kind: "explicit", offCatalog: true, key: null });
  });
});
