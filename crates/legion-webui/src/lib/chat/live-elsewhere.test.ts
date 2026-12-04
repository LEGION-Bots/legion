import { describe, expect, it } from "vitest";

import { showsLiveElsewhere } from "./live-elsewhere";

/**
 * 这条判据只有一格要**显示**，其余三格都不能显示。
 *
 * ⚠️ 四格真值表穷举，不是「测一个 true 一个 false 就算完」：
 * 判据写歪成 `liveBusy` 时，`true + hasLiveStream` 那一格会**假显示** ——
 * 而那正是用户自己发消息时每一轮都会走到的路径（胶囊跟正在生成的气泡重复）。
 * 只测 `true+false` 和 `false+false` 的话，那个歪法照样全绿。
 */
describe("showsLiveElsewhere（#唤醒的会话看不到消息）", () => {
  it("别的会话在跑、但这轮正文不在我手上 ⇒ 显示", () => {
    expect(showsLiveElsewhere({ liveBusy: true, hasLiveStream: false })).toBe(true);
  });

  it("⚠️ 在跑且内存里有那一轮（用户自己发的消息）⇒ 不显示", () => {
    expect(showsLiveElsewhere({ liveBusy: true, hasLiveStream: true })).toBe(false);
  });

  it("没在跑 ⇒ 不显示（两个来源都不忙）", () => {
    expect(showsLiveElsewhere({ liveBusy: false, hasLiveStream: false })).toBe(false);
  });

  it("没在跑但内存里留着半截（刚结束、还被逮着）⇒ 不显示", () => {
    expect(showsLiveElsewhere({ liveBusy: false, hasLiveStream: true })).toBe(false);
  });
});
