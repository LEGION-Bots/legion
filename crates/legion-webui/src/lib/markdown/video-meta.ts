/**
 * 视频卡片的**元信息取用**（#719 第二刀）—— 带上「一个会话只抓一次」。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 缓存为什么是**进程级单例**，而不是每个 `attachVideoEmbeds` 一份
 * ══════════════════════════════════════════════════════════════
 * 第一版跟着 handle 走（每个 `attachVideoEmbeds()` 创建一个 Map）。
 * 真机一测就露了：一条聊天里同一个视频出现两次，`__calls` 里就出现两次。
 * 因为**两条消息是两个 `MarkdownBody` 实例**，各有一份 Map。
 *
 * ⇒ 判据：这条缓存的语义是「**这个 webview 里**同一条视频只抓一次」，
 *    那就必须是 webview 范围的一份。
 *
 * ⚠️ 跟 AGENTS.md 「不给**库**加进程级全局可变状态」不矛盾：
 *    那条针对的是 `legion-core`（去重缓存会让「修好又坏回去」不再报）。
 *    这里是前端的一个展示缓存，不参与任何诊断判断。
 *
 * ⚠️ 所以给上限：一个跑了很久的 webview 里看过的视频数是无界的。
 *    [`MAX_ENTRIES`] 超了按**插入顺序**淘汰最早的那条（`Map` 保证顺序）。
 *    判据：缓存宁可少命中一次（多打一个轻量请求），不能无限涨。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 失败也缓存（负缓存）—— 这是有意的
 * ══════════════════════════════════════════════════════════════
 * 「查不到 / 网络不通」也会占住这个 key。理由：
 *
 * · 一个没有封面的视频，用户每次滚过去都重试一次 ⇒ 一屏可能打十几发；
 * · `Net` 失败**可能是临时**的（这点没错），但它下次成立的时候是**下次
 *   打开 webview** —— 那时 Map 已经重建了。会话内重试没有收益。
 *
 * ══════════════════════════════════════════════════════════════
 * ⚠️ 缓存的是 Promise，不是结果
 * ══════════════════════════════════════════════════════════════
 * 同一帧里两张卡片指向同一个视频（很常见：一个人发了、另一个人引用），
 * 存 Promise 才能让这两次**共用同一个请求**。存结果的话第二次已经在
 * `await` 之后了，第一发还在路上，会打两次。
 */

import { ipc, type VideoMeta } from "$lib/ipc";
import type { VideoRef } from "$lib/markdown/video-embed";

/** 缓存条数上限 —— 见文件头「为什么要给上限」。 */
export const MAX_ENTRIES = 500;

/**
 * 模块级单例 —— 一个 webview 进程一份。
 *
 * ⚠️ 导出来是为了**测试/调试能看见它**（不是给别人往里塞东西）。
 * 真要看现场：CDP 里 `__VIDEO_META_CACHE__.size`。
 */
export const videoMetaCache = new Map<string, Promise<VideoMeta | null>>();

/**
 * 按 `VideoRef` 取元信息。**永不 reject** —— 拿不到就是 `null`。
 *
 * ⚠️ 不要让它 reject：调用方（`attachVideoEmbeds` 的观察器回调）是
 *    fire-and-forget 的，一个未处理的 rejection 会在控制台炸一串红字，
 *    而事实上「没封面」根本不是异常。
 */
export type VideoMetaGetter = (ref: VideoRef) => Promise<VideoMeta | null>;

/** 造一个取用函数。所有调用共享同一份 [`videoMetaCache`]。 */
export function createVideoMetaCache(): VideoMetaGetter {
  return (ref) => {
    const key = `${ref.provider}:${ref.id}`;
    const hit = videoMetaCache.get(key);
    if (hit) return hit;

    const p = ipc
      .call("videoMeta", { provider: ref.provider, id: ref.id })
      .then((m) => {
        /**
         * ⚠️ **全空 = 没有**（返回 `null` 而不是一个空对象）。
         *
         * 判据：调用方只该判一件事 ——「有没有东西可显示」。让它去判
         * `title === "" && coverUrl === ""` 是把同一个判断写两遍。
         *
         * 另一种情形也要归到这里：Rust 侧可能**部分**拿到（有标题没封面），
         * 那是有用的东西，**不能**因为封面空就当没有。
         */
        return m.title || m.author || m.coverUrl ? m : null;
      })
      .catch(() => null);

    // 先淘汰再写入 —— 超限时永远先丢最早的
    if (videoMetaCache.size >= MAX_ENTRIES) {
      const oldest = videoMetaCache.keys().next();
      if (!oldest.done) videoMetaCache.delete(oldest.value);
    }
    videoMetaCache.set(key, p);
    return p;
  };
}
