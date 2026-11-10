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
 * 触发一次浏览器下载（`Blob + <a download>`）。
 *
 * ## 为什么不用 Tauri 的文件对话框
 *
 * 前端**没有写文件能力**（`contract.ts` 里 0 条 save / dialog 命令），
 * 走对话框要新 IPC + 慢通道人肉验。
 *
 * 而 `Blob + <a download>` 是**纯前端、零 IPC、快通道可验**的。
 * 代价：没有「另存为」，固定下到系统下载目录 —— 那条尾巴单独开了
 * issue（#334），不阻塞这里。
 */
export function downloadText(
  text: string,
  fileName: string,
  mime = "text/markdown;charset=utf-8",
): void {
  if (typeof document === "undefined") return;

  const blob = new Blob([text], { type: mime });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = fileName;
  document.body.appendChild(a);
  a.click();
  a.remove();
  // ⚠️ 立刻 revoke 会让部分浏览器下载失败 —— 延后一点
  setTimeout(() => URL.revokeObjectURL(url), 1500);
}
