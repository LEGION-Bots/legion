import { describe, expect, it, vi } from "vitest";
import { zh } from "../i18n/messages/zh";
import { en } from "../i18n/messages/en";
import {
  addPresetToList,
  createWorkSignatureStore,
  CUSTOM_SIGNATURE_EMOJI,
  DEFAULT_SIGNATURE_PRESETS,
  defaultPresetTexts,
  emojiForSignature,
  MAX_SIGNATURE_PRESETS,
} from "./work-signature.svelte";

/**
 * 工作签名（2026-12-26）前端薄层的测试。
 *
 * ⚠️ 真正的判据（归一 / 截断 / 去重）在 Rust —— 这里只钉两件前端自己的事：
 *  1. 内置六条默认 + emoji 配上
 *  2. store 调的是哪两条 IPC、传的参数名对不对、**以返回值为准**
 */

const h = vi.hoisted(() => ({
  calls: [] as { cmd: string; args: unknown }[],
  prefs: null as Record<string, unknown> | null,
  /** `setWorkSignature` 返回什么（`null` = 清掉） */
  sigReturn: null as string | null,
  /** `setWorkSignaturePresets` 返回什么（归一后的） */
  presetsReturn: [] as string[],
  throwing: new Set<string>(),
}));

vi.mock("$lib/ipc", () => ({
  ipc: {
    call: async (cmd: string, args?: unknown) => {
      h.calls.push({ cmd, args });
      if (h.throwing.has(cmd)) throw new Error(`${cmd} 炸了`);
      switch (cmd) {
        case "readPreferences":
          return h.prefs;
        case "setWorkSignature":
          return h.sigReturn;
        case "setWorkSignaturePresets":
          return h.presetsReturn;
        default:
          throw new Error(`没预料的命令：${cmd}`);
      }
    },
  },
}));

describe("内置默认备选", () => {
  it("六条，跟企微那套对得上", () => {
    expect(DEFAULT_SIGNATURE_PRESETS.map((p) => p.text)).toEqual([
      "疯狂打码中",
      "会议轰炸中",
      "掉入PPT中",
      "生病难受中",
      "休假充电中",
      "出差奔波中",
    ]);
    expect(defaultPresetTexts()).toEqual(DEFAULT_SIGNATURE_PRESETS.map((p) => p.text));
  });

  it("emoji：内置的按表配，自定义的用 ✍️", () => {
    expect(emojiForSignature("生病难受中")).toBe("💊");
    expect(emojiForSignature("我去吃饭了")).toBe(CUSTOM_SIGNATURE_EMOJI);
  });
});

describe("addPresetToList", () => {
  it("去首尾空白 + 连续空白压成一个空格", () => {
    expect(addPresetToList([], "  我去吃饭了   有事微信call我  ")).toEqual([
      "我去吃饭了 有事微信call我",
    ]);
  });

  it("空 / 重复 ⇒ 原样返回（连数组引用都不换）", () => {
    const list = ["在忙"];
    expect(addPresetToList(list, "   ")).toBe(list);
    expect(addPresetToList(list, " 在忙 ")).toBe(list);
  });

  it("满了（16 条）就不再收", () => {
    const full = Array.from({ length: MAX_SIGNATURE_PRESETS }, (_, i) => `备选${i}`);
    expect(addPresetToList(full, "再来一条")).toBe(full);
  });
});

describe("store", () => {
  it("load：没设过 ⇒ 空签名 + 内置六条；有设过 ⇒ 用设过的", async () => {
    h.prefs = null;
    const a = createWorkSignatureStore();
    await a.load();
    expect(a.value).toBe("");
    expect(a.presets).toEqual(defaultPresetTexts());

    h.prefs = { workSignature: "生病难受中", workSignaturePresets: ["在忙"] };
    const b = createWorkSignatureStore();
    await b.load();
    expect(b.value).toBe("生病难受中");
    expect(b.presets).toEqual(["在忙"]);
  });

  it("load：空数组 ≠ 缺键 —— 用户删光的列表要能读回来（不回退到内置默认）", async () => {
    h.prefs = { workSignaturePresets: [] };
    const s = createWorkSignatureStore();
    await s.load();
    expect(s.presets).toEqual([]);
  });

  it("setSignature：传 { signature }，返回值说 null 就归空串", async () => {
    const s = createWorkSignatureStore();
    h.calls.length = 0;
    h.sigReturn = "生病难受中";
    await s.setSignature("  生病难受中 ");
    expect(h.calls).toEqual([{ cmd: "setWorkSignature", args: { signature: "  生病难受中 " } }]);
    expect(s.value).toBe("生病难受中");

    h.sigReturn = null;
    await s.setSignature("");
    expect(s.value).toBe("");
  });

  it("setPresets：传 { presets }，以返回值为准", async () => {
    const s = createWorkSignatureStore();
    h.calls.length = 0;
    h.presetsReturn = ["在忙", "出差中"];
    await s.setPresets([" 在忙 ", "出差中", "在忙"]);
    expect(h.calls).toEqual([
      { cmd: "setWorkSignaturePresets", args: { presets: [" 在忙 ", "出差中", "在忙"] } },
    ]);
    expect(s.presets).toEqual(["在忙", "出差中"]);
  });

  it("写失败会 throw（弹窗要拿它显示错误、别关）", async () => {
    const s = createWorkSignatureStore();
    h.throwing.add("setWorkSignature");
    await expect(s.setSignature("在忙")).rejects.toThrow();
    h.throwing.clear();
  });
});

/**
 * 界面文案不透内部术语（2026-12-27，煊：工作签名不要在界面里透露太多内部术语）。
 *
 * 截图里圈的是那句副标题里的「（感知里一行 user_signature）」——
 * 用户看到的应该是人话，不是感知键名。
 */
describe("文案去术语化", () => {
  it("工作签名弹窗的说明不说 user_signature / 感知", () => {
    for (const hint of [zh.settings.signatureDialogHint, en.settings.signatureDialogHint]) {
      expect(hint).not.toMatch(/user_signature|user_presence|perception|感知/i);
    }
  });

  it("「空签名」两语言都有非空文案（默认项）", () => {
    expect(zh.settings.signatureOptionNone.trim()).not.toBe("");
    expect(en.settings.signatureOptionNone.trim()).not.toBe("");
  });
});
