import { describe, expect, it } from "vitest";
import { buildHostStyles } from "./host-styles";

/** 假一个「读变量」：给定表就返回，缺的返回空串（模拟浏览器读不到） */
const fakeRead =
  (vars: Record<string, string>) =>
  (name: string): string =>
    vars[name] ?? "";

describe("host-styles（内部色板 → 标准变量）", () => {
  it("有值的 token 被翻成标准名", () => {
    const s = buildHostStyles(
      fakeRead({ "--app-bg": "#0f0f13", "--text-1": "#e6e6ec" }),
    );
    expect(s["--color-background-primary"]).toBe("#0f0f13");
    expect(s["--color-text-primary"]).toBe("#e6e6ec");
  });

  it("⭐ 值是原样透传的 —— light-dark() 形式不被拆解", () => {
    // 这是 C 阶段浅色主题「零改动」的前提：app.css 改成 light-dark(浅,深) 后，
    // 本模块不做任何解析，原字符串带过去，View 侧改 color-scheme 就变。
    const lt = "light-dark(#fafafa, #08080a)";
    const s = buildHostStyles(fakeRead({ "--app-bg": lt }));
    expect(s["--color-background-primary"]).toBe(lt);
  });

  it("读不到就不放这个 key（缺格靠 View fallback，不塞空串）", () => {
    const s = buildHostStyles(fakeRead({}));
    // ⚠️ 必须是 undefined（不是 ""）—— 空串会把 View 自己的默认值清掉
    expect(s["--color-background-primary"]).toBeUndefined();
    expect(s["--color-text-primary"]).toBeUndefined();
    expect("--color-background-primary" in s).toBe(false);
  });

  it("字面量（语义恒定那几个）不依赖 DOM 也有值", () => {
    const s = buildHostStyles(fakeRead({}));
    expect(s["--color-background-ghost"]).toBe("transparent");
    expect(s["--border-radius-full"]).toBe("9999px");
  });

  it("font-sans 传了才有", () => {
    expect(
      buildHostStyles(fakeRead({}), '"PingFang SC", sans-serif')["--font-sans"],
    ).toBe('"PingFang SC", sans-serif');
    expect(buildHostStyles(fakeRead({}))["--font-sans"]).toBeUndefined();
  });

  it("圆角按尺寸递进对上", () => {
    const s = buildHostStyles(
      fakeRead({
        "--r-sm": "8px",
        "--r-item": "10px",
        "--r-pane": "12px",
        "--r-win": "14px",
      }),
    );
    expect(s["--border-radius-sm"]).toBe("8px");
    expect(s["--border-radius-md"]).toBe("10px");
    expect(s["--border-radius-lg"]).toBe("12px");
    expect(s["--border-radius-xl"]).toBe("14px");
  });

  it("不给的格子显式缺席（不是漏，是判据）", () => {
    const s = buildHostStyles(
      fakeRead({ "--accent": "#f5a524", "--bg": "#08080a" }),
    );
    // 我们没有 info 语义色 —— 绝不拿 accent 去冒充（宁可缺不要错）
    expect(s["--color-text-info"]).toBeUndefined();
    expect(s["--color-background-info"]).toBeUndefined();
    // ring 整类不给
    expect(s["--color-ring-primary"]).toBeUndefined();
    // 字号/字重/阴影整类不给
    expect(s["--font-text-md-size"]).toBeUndefined();
    expect(s["--shadow-md"]).toBeUndefined();
  });
});
