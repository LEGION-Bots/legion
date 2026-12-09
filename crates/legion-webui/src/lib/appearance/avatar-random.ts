/**
 * **新建伙伴时的默认头像 —— 形状、颜色双随机**。
 *
 * ## 为什么单独一个纯函数（AGENTS.md §2.4）
 *
 * 「随机挑一个头像」这件事跟 Svelte、跟 IPC 都无关，是一个能单测的纯逻辑：
 * 给定同一串随机数，产出同一个 spec。⇒ 不该埋在 `PartnersSection` 的 `$state` 初始化里。
 *
 * ## 双随机 = 两次独立抽样
 *
 * 形状从 `AVATAR_PRESETS`（25 个）抽一次，颜色从 `AVATAR_COLORS`（6 个）抽一次。
 * 两次抽样各调一次 `rng`，互不干扰 ⇒ 25 × 6 = 150 种组合都抽得到。
 * ⚠️ 不能只抽一次再拿同一个数当两个索引 —— 那样形状和颜色会锁死成 6 种组合。
 *
 * ## 为什么不直接写死一个默认头像
 *
 * 用户明确要「形象和颜色双随机」（2026-12-09 的 todo）。写死一个 ⇒ 新建的伙伴
 * 全是同一张脸，侧栏撞脸。随机是为了「一眼能认出是这个 agent」。
 *
 * ## ⚠️ 跟契约里「不编默认头像」的区别
 *
 * `contract.ts` 的 `avatar` 注释说「缺省 = 没设过 ⇒ 退回首字母，不编默认头像」——
 * 那条讲的是**读取**老 profile 时不能替它编一个。这里是**创建**时主动挑一个写进去，
 * 是用户要的新行为，两者不冲突：老用户升级上来仍是首字母，新伙伴才有随机头像。
 */
import type { AvatarSpec } from "$lib/ipc/contract";
import { AVATAR_COLORS, AVATAR_PRESETS } from "./avatar-presets";

/**
 * 抽一个头像 spec。
 *
 * @param rng 返回 `[0, 1)` 的随机源，默认 `Math.random`。
 *            单测注入受控序列即可断言「双随机」和边界，不用赌运气。
 */
export function randomAvatarSpec(rng: () => number = Math.random): AvatarSpec {
  // ⚠️ Math.min 夹一道：Math.random 契约本就是 [0,1) 不会越界，但注入的假 rng
  //    可能返回 1（测试边界就故意这么做）。夹住 ⇒ 永远不会返回 undefined 索引。
  const preset = AVATAR_PRESETS[Math.min(AVATAR_PRESETS.length - 1, Math.floor(rng() * AVATAR_PRESETS.length))]!;
  const color = AVATAR_COLORS[Math.min(AVATAR_COLORS.length - 1, Math.floor(rng() * AVATAR_COLORS.length))]!;

  // ⚠️ id / path / eyes 必须来自**同一个** preset —— 别写成一个随机 id 配另一个的 path。
  return { id: preset.id, path: preset.path, eyes: preset.eyes, color };
}
