/**
 * `/` 面板的候选清单 —— **什么时候拉、拉回来怎么处理**。
 *
 * ## 为什么单独一个文件（2026-11-23，煊报的 bug）
 *
 * 之前的写法是组件里一个 `skillsLoaded` 布尔：
 *
 * ```ts
 * if (skillsLoaded || skillsLoading) return;   // 整个进程只拉一次
 * ```
 *
 * 后果：**往 `~/.legion/skills` 里放一本新 skill，必须重启应用才看得见。**
 *
 * 而 Rust 侧的 `FsSkillSource` 注释里早就写着「不缓存 —— 缓存会让『新装的
 * skill』静默不出现」。前端这一层等于把它挖回来了，而**没有任何一处报错**。
 *
 * 那个 bug 的形状是最坏的一种：agent 那边**下一轮就看见了**（感知块每轮现扫），
 * 用户在面板里搜不到 —— 他只会以为「我没装」。
 *
 * ## 抽出来的判据
 *
 * 这段逻辑（代次作废 / 失败保留旧值 / 空数组是真相）写在 1900 行的
 * `MarkdownInput.svelte` 里就是**测不到**的（那组件没有 DOM 测试，
 * 同 `AttachmentCard` 那次：抽成纯函数才有东西守）。
 */

import type { SkillCatalog } from "$lib/ipc/contract.js";
import type { SkillEntry } from "./types.js";
import { toPaletteEntries } from "./source.js";

export type SkillLoader = {
  /** 当前清单（**只读语义**：外面别改它）。 */
  readonly entries: SkillEntry[];
  /**
   * 重拉。并发调用时**只有最后一次的结果算数**。
   *
   * 返回 `true` = 这一次的结果**被采纳了**（调用方据此同步自己的响应式副本）；
   * `false` = 被作废或失败，`entries` 没变。
   */
  reload(): Promise<boolean>;
  /** 已经成功过几次（测试用，不参与渲染）。 */
  readonly okCount: number;
};

/**
 * 造一个清单加载器。
 *
 * @param fetch 真的去拿数据 —— 传 `() => ipc.call("listSkills", {})`。
 *              注入是为了能单测：直接测组件要起一个 Milkdown 编辑器。
 */
export function createSkillLoader(fetch: () => Promise<SkillCatalog>): SkillLoader {
  let entries: SkillEntry[] = [];
  let seq = 0;
  let ok = 0;

  return {
    get entries() {
      return entries;
    },
    get okCount() {
      return ok;
    },

    async reload(): Promise<boolean> {
      const my = ++seq;
      try {
        const catalog = await fetch();
        /*
         * ⚠️ **代次作废**：期间又被 reload 过一次 ⇒ 这份已经过期。
         *
         * 真实的触发场景是「关掉面板又马上打开」（`/` → Esc → `/`）。
         * 不挡的话，先发的那次后到，把新的盖成旧的 —— 表现是
         * 「我明明放了新 skill，第二次开还是没有」。
         */
        if (my !== seq) return false;
        /*
         * ⚠️ **空数组是真相，要照写。**
         *
         * 它意味着「真的一个都没有」（新机器 / 用户清空了目录），
         * 面板该显示兜底的「帮我找」两条 —— 那是正确行为。
         * 别在这里好心保留旧值：那会让「删光了」变成「还看得见」。
         */
        entries = toPaletteEntries(catalog);
        ok++;
        return true;
      } catch (e) {
        if (my !== seq) return false;
        /*
         * ⚠️ **失败不清空**。
         *
         * 上一次那份可能只比真的少几本，而清空是「IPC 抖一下，
         * 面板就一本都没有」—— 那比过期严重（用户会以为全丢了）。
         * 也不种任何「已加载」标记：下次打开会再试一次。
         */
        console.error("[palette] listSkills 失败", e);
        return false;
      }
    },
  };
}
