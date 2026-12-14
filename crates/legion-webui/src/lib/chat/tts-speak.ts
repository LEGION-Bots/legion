/**
 * 朗读的**执行层**（#1509）—— 判据在 `tts-plan.ts`，这里只管做：
 * 调壳侧 `speakText` → 拿落盘路径 → 用 `assetUrl()` 塞进 `Audio` 播放。
 *
 * ## 三条纪律
 *
 * 1. **同时只放一段**：新的一次会 `pause()` 掉上一段（`stopSpeech()`）——
 *    不然连续两条消息都 done 时会叠着念。
 * 2. **错误只给人话**（煊 2026-12-14 定）：toast 只写「朗读失败」，
 *    原始错误串走 `console.error`（`installLogger` 会落盘，查得到）。
 * 3. **超长弹 toast 不念**：`too-long` 是唯一一种「不念但要提示」的 skip；
 *    `empty` / `no-highlight` 静音 —— 没有可念的东西不是错误。
 */

import { toast } from "svelte-sonner";
import { t } from "$lib/i18n/index.svelte";
import { assetUrl, ipc } from "$lib/ipc";
import type { SpeakPlan } from "./tts-plan";

/** 正在放的那一段（没有 = null） */
let current: HTMLAudioElement | null = null;

/** 第几次朗读 —— 迟到的 IPC 结果不许把新的盖掉（见 `speakNow`） */
let speakSeq = 0;

/** 停掉当前朗读（切会话 / 新的一条开念时调） */
export function stopSpeech(): void {
  if (!current) return;
  try {
    current.pause();
  } catch {
    /* 停不下来不算错 */
  }
  current = null;
}

/**
 * 按判据执行一次朗读。
 *
 * @param plan   `planSpeak()` 的结果
 * @param agentId 当前会话的 agent id（壳侧按它读 profile 的 `voice` 选音色；
 *                空串 / undefined ⇒ 壳侧回落女声 stella）
 */
export async function speakNow(plan: SpeakPlan, agentId?: string): Promise<void> {
  if (plan.kind !== "speak") {
    // 只有「超长」要告诉用户（煊 2026-12-14：toast 提醒一下就行，不必念了）
    if (plan.reason === "too-long") toast.error(t().chat.ttsTooLong);
    return;
  }

  const seq = ++speakSeq;
  stopSpeech();

  try {
    const r = await ipc.call("speakText", {
      text: plan.text,
      agentId: agentId || undefined,
    });

    // ⚠️ await 期间又开了一次朗读 ⇒ 这一份已过期，不再播放（否则两段抢着响）
    if (seq !== speakSeq) return;

    const audio = new Audio(assetUrl(r.path));
    current = audio;
    audio.addEventListener("ended", () => {
      if (current === audio) current = null;
    });
    await audio.play();
  } catch (e) {
    // 原始串只进日志 —— 给用户看的是那句人话
    console.error("[tts] 朗读失败：", e);
    toast.error(t().chat.ttsFailed);
  }
}
