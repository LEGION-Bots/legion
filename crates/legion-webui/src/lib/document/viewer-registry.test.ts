/**
 * ⭐ **`VIEWERS` 表的两条闸门**（#918 第 2 步）。
 *
 * ## 这个文件回答两个问题
 *
 * 1. **前端的 id 字面量跟 Rust 的 `as_str()` 是不是还一致？**
 *    两边各写一份字符串，必然有一天漂 —— 而漂了之后的表现是
 *    `VIEWERS[kind]` 拿到 `undefined` ⇒ 默默走兜底，**不报错、不崩**。
 * 2. **每加一个 id，是不是有人明确决定过它怎么办？**
 *    「接了」（进 `VIEWERS`）或者「这轮不接」（进 `PENDING_VIEWERS`），
 *    不许两边都没有。
 *
 * ## ⚠️ 判据是文本级的，粒度刻意最小
 *
 * 它不断言行号、不断言格式 —— 改格式不会误红，**删掉一项一定红**。
 * 真正的渲染对不对，不归这里管（那是 Svelte 组件自己的测试和真机）。
 *
 * ## ⚠️ 必须 `stripComments`
 *
 * 这个仓的注释很厚，`viewers.rs` 的模块注释里就写着 `"sandboxedHtml"` 这类字样
 * （举例子）。不剔注释，从注释里抽出来的「id」会把真实结果淹掉。
 */
import { describe, expect, it } from "vitest";
// @ts-expect-error —— TS2307：找不到模块 "node:fs"（运行时存在；同 `bubble-css.test.ts`）
import { readFileSync } from "node:fs";
import { VIEWER_IDS } from "$lib/ipc/contract";
import { PENDING_VIEWERS, VIEWERS, viewerFor } from "./viewer-registry";

/** ⚠️ 用 `import.meta.url` 相对定位，不用 `process.cwd()`（CI 里踩过） */
const read = (rel: string) => readFileSync(new URL(rel, import.meta.url), "utf8");

/** 剔注释（块 + 行）—— 见文件头「为什么必须剔」 */
const stripComments = (src: string) =>
  src
    .replace(/\/\*[\s\S]*?\*\//g, "")
    .split("\n")
    .map((l) => l.replace(/\/\/.*$/, ""))
    .join("\n");

const rustSrc = stripComments(read("../../../../legion-core/src/document/viewers.rs"));

/**
 * 从 Rust 的 `ViewerId::as_str` 里抽出所有 id 字面量。
 *
 * 形状是 `Self::SandboxedHtml => "sandboxedHtml",` —— 整个文件里
 * **只有 `as_str` 一处**是「`Self::X => "字符串"`」这种形态
 * （其余 match 都返回结构体字段或数字）。
 */
function rustViewerIds(): string[] {
  return [...rustSrc.matchAll(/Self::\w+\s*=>\s*"([A-Za-z]+)"/g)].map((m) => m[1]);
}

describe("viewer 注册表：前后端 id 对账（#918 第 2 步）", () => {
  it("前提：Rust 源真的读到了（否则下面全是假绿）", () => {
    expect(rustSrc.length).toBeGreaterThan(5_000);
    expect(rustSrc).toContain("pub const fn as_str");
  });

  it("前提：真从 Rust 里抽出了 id（不是空数组对空数组）", () => {
    const ids = rustViewerIds();
    expect(ids.length).toBe(6);
    expect(ids).toContain("sandboxedHtml");
  });

  it("⭐ 前端的 `VIEWER_IDS` 跟 Rust `as_str()` **一个不多一个不少**", () => {
    expect([...VIEWER_IDS].sort()).toEqual(rustViewerIds().sort());
  });

  it("⭐ 每个 id 要么接了、要么明确「这轮不接」—— 不许两边都没有", () => {
    const wired = Object.keys(VIEWERS);
    const pending = [...PENDING_VIEWERS];
    const covered = [...wired, ...pending].sort();
    expect(covered).toEqual([...VIEWER_IDS].sort());
  });

  it("同一个 id 不许既接了又标成 pending（矛盾的两份事实）", () => {
    const wired = new Set(Object.keys(VIEWERS));
    for (const id of PENDING_VIEWERS) {
      expect(wired.has(id), `${id} 两边都有`).toBe(false);
    }
  });

  it("`viewerFor` 对没接的档返回 null（**不是**「这份文件看不了」）", () => {
    for (const id of PENDING_VIEWERS) {
      expect(viewerFor(id), `${id} 还没接，不该返回组件`).toBeNull();
    }
  });

  it("`viewerFor` 对已接的档返回组件 + 取数函数 + ready", () => {
    for (const id of Object.keys(VIEWERS) as (keyof typeof VIEWERS)[]) {
      const entry = viewerFor(id);
      expect(entry, `${id} 接了却查不到`).not.toBeNull();
      expect(typeof entry!.component).toBe("function");
      expect(typeof entry!.props).toBe("function");
      expect(typeof entry!.ready).toBe("function");
    }
  });
});

/**
 * ⭐ **接线断言**：`ViewerApp` 真的走注册表了。
 *
 * ## 为什么要单独钉
 *
 * 上面那些测试证明「表是对的」，**证明不了「有人在用这张表」**。
 * 这个仓踩过两次（`#730` 删掉 `log_to_file` 七条测试全绿；
 * `652c649` 退回纯文本没有任何东西变红）：函数在、测试绿、没人调。
 *
 * 判据是文本级的，粒度刻意最小：不断言行号、不断言格式。
 */
const viewerAppSrc = stripComments(
  read("../../ViewerApp.svelte"),
);

describe("ViewerApp 的接线（#918 第 2 步）", () => {
  it("前提：源码真的读到了（否则下面全是假绿）", () => {
    expect(viewerAppSrc.length).toBeGreaterThan(500);
    expect(viewerAppSrc).toContain("viewer-root");
  });

  it("⭐ 真的查了注册表 —— `viewerFor(` 一删就红", () => {
    expect(viewerAppSrc).toContain("viewerFor(");
  });

  it("⭐ 不再自己判 kind 字符串（硬编码分支不许回来）", () => {
    /**
     * 原来这里是 `{:else if documentStore.info?.kind === "md"}`。
     * 它回来就意味着「同一件事的第二份判据」回来了 —— 而且它**不会报错**，
     * Rust 那边改个值它就静默错配（这正是本 PR 要治的病）。
     */
    expect(viewerAppSrc).not.toContain('[?].kind === "md"');
    expect(viewerAppSrc).not.toContain("kind === \"md\"");
  });

  it("⭐ 渲染的是查出来的组件，不是写死的某个组件", () => {
    expect(viewerAppSrc).toContain("<ViewerComp");
  });
});
