/**
 * **复制到剪贴板** —— 三层兜底，不是「调个 API」那么干净。
 *
 * ## 三个坑（2026-11-10 CDP 实测出来的，不是设计洁癖）
 *
 * ### 坑 1：首次复制会弹系统权限对话框
 *
 * 实测（Edge / CDP）：点了之后**整个页面 target 变成**
 * `edge://permission-request-dialog/`，原页面的 CDP 会话当场失联。
 *
 * ⇒ **不能假设 `writeText` 一定成功**。用户可能拒绝。
 *
 * ### 坑 2：被拒时「假装成功」比不做更糟
 *
 * 第一版不管成功与否都给「已复制」提示 ⇒
 * **按钮说复制好了，剪贴板里什么都没有**。用户会把空内容粘出去，
 * 然后在别处发现是空的 —— 比没这个功能更伤。
 *
 * ⇒ **成功才给成功反馈，失败必须明说。**
 *
 * ### 坑 3：`writeText` 可能永久 pending
 *
 * 它既不 resolve 也不 reject（权限对话框没关时就是这样）⇒
 * 只 `await` 的话**按钮永远不给反馈**，用户以为点坏了。
 *
 * ⇒ 加超时；超时也走兜底。
 *
 * ## 顺序
 *
 * `clipboard.writeText`（带超时） → `execCommand('copy')` 兜底 → 明确报失败
 *
 * i18n-exempt: 本文件里的中文全是 `CopyResult.via` 的**排障诊断串** ——
 * 只出现在 `console` / 日志里，**从不渲染给用户**（用户看到的是
 * `<MessageActions>` 里 `t().chat.copied` / `copyFailed` 那套文案）。
 * 给诊断串做翻译反而会让排障时对不上日志。
 */

/** 等 `writeText` 的上限。超过就当它挂了（坑 3）。 */
export const COPY_TIMEOUT_MS = 1200;

/**
 * 复制结果。
 *
 * `via` 是**机器可读的技术标识**（`clipboard` / `execCommand:*` / `failed:*`），
 * 不是给人看的文案 —— 判据：
 * - 它进日志 ⇒ 要能 `grep execCommand` 一键筛出「走了兜底的那些次」
 * - 它不该被翻译 ⇒ 中文诊断串在跨语言排障时反而对不上日志
 *
 * ⭐ 用户能看到的那句「复制失败」走 `t().chat.copyFailed`（在组件里），
 *    跟这个 `via` 是两个受众的两个东西。
 */
export type CopyResult =
  | { ok: true; via: string }
  | { ok: false; via: string };

/**
 * 老的兜底通道：造一个隐藏 textarea + `execCommand('copy')`。
 *
 * ⚠️ `execCommand` 已废弃，但**这是被拒绝后唯一还能用的路** ——
 *    它走的是「用户主动选中文本再复制」那条老权限，不受 clipboard API
 *    的权限对话框约束。
 *
 * ⚠️ textarea 必须**真的在文档流里且可选中**，否则 `select()` 无效：
 *    用 `position:fixed + opacity:0`，不要 `display:none` / `visibility:hidden`。
 */
export function legacyCopy(text: string): boolean {
  if (typeof document === "undefined") return false;

  const ta = document.createElement("textarea");
  ta.value = text;
  ta.setAttribute("readonly", "");
  ta.style.cssText = "position:fixed;left:-9999px;top:0;opacity:0";
  document.body.appendChild(ta);

  let ok = false;
  try {
    ta.select();
    ok = document.execCommand("copy");
  } catch {
    ok = false;
  } finally {
    ta.remove();
  }
  return ok;
}

/**
 * 复制文本，三层兜底。
 *
 * @param text 要复制的文本
 * @param timeoutMs 等 `writeText` 的上限（测试里可以调小）
 */
export async function copyText(
  text: string,
  timeoutMs = COPY_TIMEOUT_MS,
): Promise<CopyResult> {
  if (typeof navigator === "undefined" || !navigator.clipboard?.writeText) {
    const ok = legacyCopy(text);
    return ok
      ? { ok: true, via: "execCommand:no-api" }
      : { ok: false, via: "failed:no-channel" };
  }

  // ⚠️ 用**对象字段**而不是 `let` —— TS 的控制流分析不认闭包里的赋值，
  //    写 `let settled` 会被窄化成字面量 `"pending"`，
  //    后面每个 `=== "ok"` 都报「no overlap」（实测踩过）。
  // `value` 记真实结果；`pending` 表示超时前没有结论（坑 3）
  const state: { value: "ok" | "fail" | "pending"; reason: string } = {
    value: "pending",
    reason: "",
  };

  const attempt = navigator.clipboard
    .writeText(text)
    .then(() => {
      state.value = "ok";
    })
    .catch((e: unknown) => {
      state.value = "fail";
      state.reason = String((e as { name?: string })?.name ?? e).slice(0, 40);
    });

  await Promise.race([
    attempt,
    new Promise<void>((resolve) => setTimeout(resolve, timeoutMs)),
  ]);

  if (state.value === "ok") return { ok: true, via: "clipboard" };

  // 明确失败（含用户拒绝权限）或超时未决 ⇒ 都走兜底
  const fallbackOk = legacyCopy(text);
  if (fallbackOk) {
    return {
      ok: true,
      via:
        state.value === "fail"
          ? "execCommand:rejected-fallback"
          : "execCommand:timeout-fallback",
    };
  }

  return {
    ok: false,
    via:
      state.value === "fail"
        ? `failed:${state.reason}`
        : "failed:timeout-no-fallback",
  };
}

/**
 * `saveTextAs` 的结局 —— **三态，不是布尔**（issue #334）。
 *
 * ⚠️ 「取消」和「失败」必须分开：
 * - 揉成「成功」⇒ 用户取消后界面说「已保存」，**说谎**
 * - 揉成「失败」⇒ 用户正常取消被弹错，**惊吠**
 */
export type SaveOutcome = {
  outcome: "saved" | "cancelled" | "failed";
  /** 只给 `failed` 用：Rust 侧的原话（`写入失败（<路径>）：<原因>`） */
  reason?: string;
};

/**
 * 把一段文本存成文件 —— 弹系统「另存为」对话框，用户选路径。
 *
 * ## 为什么**不**判 `isTauri`（这是踩了一下才定下来的）
 *
 * 第一版写的是「非 Tauri ⇒ 退回 `Blob + <a download>`」，看着很安全，实际上：
 *
 * 1. 快通道（mock）里 `isTauri` 永远是 `false` ⇒ 永远走 Blob ⇒
 *    **mock 里的三种结局一次也演不到**，那三个开关成了假旋钮。
 * 2. 跟同构的 `pickFiles` 不一致 —— 那个也是直接 `ipc.call`，
 *    快通道里靠 mock 返回假路径（`MarkdownInput.svelte`）。
 *
 * ⇒ 判据：**能不能拿到 Tauri 能力，是适配器的事，不是调用方的事。**
 * 调用方只管发命令，`ipc` 自己知道自己在哪（tauri / mock / http）。
 *
 * ## 三种结局从哪来
 *
 * - Tauri：真对话框。取消 ⇒ `null`，写失败 ⇒ reject（见 `contract.saveTextFile`）
 * - mock：`mockConfig.saveText` 三档模拟（快通道可验 UI 三分）
 * - http（外部 viewer）：reject「不支持」⇒ failed。viewer 里没有下载按钮，走不到
 *
 * ## ⚠️ `import("$lib/ipc")` 必须是动态的
 *
 * `$lib/ipc` 会拉进 `tauri-adapter`，而它顶层 import `@tauri-apps/api`
 * —— 在 vitest / node 里跑不起来（同 `telemetry/env.ts` 那条注释）。
 * 动态导入把「只有真有 Tauri 时才加载 Tauri 代码」变成结构保证，
 * 而不是「记得别在单测里调它」。
 */
export async function saveTextAs(text: string, fileName: string): Promise<SaveOutcome> {
  const { ipc } = await import("$lib/ipc");

  try {
    const path = await ipc.call("saveTextFile", {
      content: text,
      suggestedName: fileName,
      // ⚠️ 只在保存对话框里显示 markdown —— 用户改扩展名也随他（那是他的文件）
      filters: [{ name: "Markdown", extensions: ["md"] }],
    });
    // `null` = 用户点了取消 —— 正常操作，不是错误
    return path ? { outcome: "saved" } : { outcome: "cancelled" };
  } catch (e) {
    return { outcome: "failed", reason: e instanceof Error ? e.message : String(e) };
  }
}

/**
 * 三态 → 界面该闪什么。`null` = **什么都不闪**。
 *
 * ## 为什么要单独抽成函数
 *
 * 「取消」那一条是整个功能里最容易写错的地方，而它的错法**很安静**：
 *
 * ```ts
 * if (outcome !== "saved") flash("downloadFailed");  // ← 按一下 Esc 就报错
 * ```
 *
 * 为了让它能被一条单测抓住（而不是靠人读代码），决策从组件里搬到这里。
 * 组件只做 `const fb = downloadFeedbackFor(r.outcome); if (fb) flash(fb);`
 * —— 判据住在这儿，组件不再有机会自己发挥。
 */
export function downloadFeedbackFor(
  outcome: SaveOutcome["outcome"],
): "downloaded" | "downloadFailed" | null {
  if (outcome === "saved") return "downloaded";
  if (outcome === "failed") return "downloadFailed";
  return null; // 取消：界面不动（不是失败，不给反馈）
}
