/**
 * 智能粘贴的**判据**（纯函数）—— 这里只测「什么算一条路径」。
 *
 * ⚠️ 不测 `makeSmartPaste` 本身：它要 ProseMirror 的 `EditorState` + 真 `DataTransfer`，
 * 那是**快通道**（CDP）的活。这里守的是最容易坏的一层：
 * **`asFilePath` 是唯一决定「粘这段文本要不要变卡片」的地方**，
 * 它放宽一点就会把普通文本吞成卡片（用户写不出字），收紧一点就吞掉真路径。
 */

import { describe, expect, it } from "vitest";
import { asFilePath, isVscodeCodeClipboard } from "./plugins";

describe("asFilePath —— 裸路径", () => {
  it.each([
    ["/Users/x/a.png"],
    ["~/Desktop/a.png"],
    ["C:\\Users\\x\\a.png"],
    ["C:/Users/x/a.png"],
  ])("认绝对路径 %s", (input) => {
    expect(asFilePath(input)).toBe(input);
  });

  it("前后空白先 trim 掉", () => {
    expect(asFilePath("  /Users/x/a.png \n")).toBe("/Users/x/a.png");
  });

  it("file:// 前缀剥成裸路径", () => {
    expect(asFilePath("file:///Users/x/a.png")).toBe("/Users/x/a.png");
  });
});

/**
 * ⭐ 单引号/双引号包裹 —— **这是本轮修的 bug**（#375）。
 *
 * 剥引号之前：首字符是 `'` ⇒ `startsWith("/")` 判负 ⇒ 用户明明粘的是路径却得到一段纯文本。
 * 来源很杂：shell 输出、各种对话框、脚本日志都会这么打。
 */
describe("asFilePath —— 带引号的路径（#375）", () => {
  it.each([
    ["'/Users/x/a.png'", "/Users/x/a.png"],
    ['"/Users/x/a.png"', "/Users/x/a.png"],
    ["`/Users/x/a.png`", "/Users/x/a.png"],
    ["'~/Desktop/a.png'", "~/Desktop/a.png"],
    ["'C:\\Users\\x\\a.png'", "C:\\Users\\x\\a.png"],
    // shell 里路径带空格时**一定**会被引号包起来，这是最常见的来源
    ["'/Users/x/My Photo.png'", "/Users/x/My Photo.png"],
    ['"/Users/x/My Photo.png"', "/Users/x/My Photo.png"],
  ])("剥掉配对引号：%s", (input, expected) => {
    expect(asFilePath(input)).toBe(expected);
  });

  it("剥完再 trim 一次（引号里侧带空格）", () => {
    expect(asFilePath("' /Users/x/a.png '")).toBe("/Users/x/a.png");
  });

  it("file:// 被引号包着也能剥", () => {
    expect(asFilePath("'file:///Users/x/a.png'")).toBe("/Users/x/a.png");
  });

  /**
   * ⚠️ 负向：**只有左引号不够格**。
   *
   * `'/Users/x/a.png` 首字符是 `'` ⇒ 不会被剥、也不会被认成路径。
   * 这是对的：那通常意味着用户复制时**截断了一半**，把它变成卡片
   * 反而是在帮忙掩盖问题（卡片会指向一个不存在的文件名）。
   */
  it("只有左引号 ⇒ 不认", () => {
    expect(asFilePath("'/Users/x/a.png")).toBeNull();
  });

  /**
   * ⚠️ **既有行为，不是本轮的 bug** —— 如实记录，免得后来人以为漏了。
   *
   * `/Users/x/a.png'`（只有**右**引号）以 `/` 开头 ⇒ 从有 `asFilePath` 那天起就会被认。
   * 剥引号的本轮没改变它。后果可控：卡片会带一个尾引号 → 图片加载失败
   * → 由 `createAttachmentCard` 的 `img.onerror` **退化成文字角标**（不崩、不留破图）。
   * 要清干净就得给路径加「引号必须配对或一个都没有」的判据 —— 那是另一件事。
   */
  it("只有右引号 ⇒ 仍然被当成路径（既有行为，靠渲染侧兜底）", () => {
    expect(asFilePath("/Users/x/a.png'")).toBe("/Users/x/a.png'");
  });

  it("空引号对 ⇒ 不认（剥完是空串）", () => {
    expect(asFilePath("''")).toBeNull();
    expect(asFilePath('""')).toBeNull();
  });

  it("引号包着相对路径 ⇒ 仍不认（相对路径本来就不收）", () => {
    expect(asFilePath("'path/to/pic'")).toBeNull();
  });
});

/**
 * ⚠️ 这些**必须判负** —— 放宽了就会把用户的正常输入吞成卡片。
 * 每一条都对应一个真实会出现的粘贴场景。
 */
describe("asFilePath —— 不该吞的（负向）", () => {
  it.each([
    ["普通中文"], // 直接打字
    ["这是/一个/普通/文本"], // 含斜杠但不是路径 —— 注释里明确点过
    ["path/to/pic"], // 相对路径：解析不到，收了只会更莫名
    ["hello world"],
    ["  "],
    ["''"],
  ])("不认 %j", (input) => {
    expect(asFilePath(input)).toBeNull();
  });

  /**
   * ⚠️ **既有行为**：单独一个 `/` 会被当成路径（`startsWith("/")` 从第一天就如此）。
   * 本轮不改 —— 修它要动判据，属于另一件事，已记在 PR 的「遗留」里。
   */
  it("单独的 / 会被当成路径（既有行为）", () => {
    expect(asFilePath("/")).toBe("/");
  });

  it("多行文本不认（哪怕每行都是路径）", () => {
    expect(asFilePath("/Users/x/a.png\n/Users/x/b.png")).toBeNull();
  });

  it("超过 1024 字符不认", () => {
    expect(asFilePath("/" + "a".repeat(1024))).toBeNull();
  });

  it("空串 / null 安全", () => {
    expect(asFilePath("")).toBeNull();
    expect(asFilePath(null as unknown as string)).toBeNull();
    expect(asFilePath(undefined as unknown as string)).toBeNull();
  });
});

/**
 * VS Code 复制的代码（#1598）。
 *
 * Milkdown 的 clipboard 插件看到 `vscode-editor-data` 就去 schema 里找 `code_block`，
 * 而 `cardOnlySchema` 里没有它 ⇒ 抛 `MilkdownError`。
 * 所以 `makeSmartPaste` 必须先认出这份剪贴板、按字面量接管（而不是放行）。
 */
describe("isVscodeCodeClipboard —— VS Code 剪贴板（#1598）", () => {
  const dt = (data: Record<string, string>) => ({
    getData: (type: string) => data[type] ?? "",
  });

  it("带 vscode-editor-data ⇒ 认", () => {
    expect(
      isVscodeCodeClipboard(dt({ "vscode-editor-data": '{"version":1,"mode":"rust"}' }))
    ).toBe(true);
  });

  it("载荷是坏 JSON 也认（不 JSON.parse —— 解析本身也可能炸）", () => {
    expect(isVscodeCodeClipboard(dt({ "vscode-editor-data": "{oops" }))).toBe(true);
  });

  it("普通文本剪贴板 ⇒ 不认", () => {
    expect(isVscodeCodeClipboard(dt({ "text/plain": "hello" }))).toBe(false);
  });

  it("vscode-editor-data 是空串 ⇒ 不认", () => {
    expect(isVscodeCodeClipboard(dt({ "vscode-editor-data": "" }))).toBe(false);
  });
});
