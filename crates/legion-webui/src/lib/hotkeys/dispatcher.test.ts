/**
 * ⭐ **事件级门禁**（issue #739）
 *
 * 这一条守的是「按住 `Ctrl+.` 一秒 = 自己把中断确认掉」那个坑。
 *
 * ## 为什么单独一个文件、只测这么一个小函数
 *
 * 判据本身只有两行，但**只有键盘路径会踩到它**：
 *
 * ```
 * 按住 Ctrl+. 不放
 *   keydown(repeat=false) → arm
 *   keydown(repeat=true)  ×~30/秒
 *       ↑ 不挡的话，第 24 次落在 1s 窗口里 → fire
 * ```
 *
 * 鼠标点两下不会「重复派发」，所以**只测按钮那两个入口的话这里全绿，
 * 而键盘上的闸根本是坏的** —— 这正是 #739 里点名要防的那类假绿。
 *
 * ⚠️ 负向验证：把 `dispatcher.ts::shouldDispatchKey` 里的 `if (e.repeat)` 删掉，
 * 本文件第一条必须变红。
 */

import { describe, it, expect } from "vitest";
import { shouldDispatchKey, isGloballyDispatchable } from "./dispatcher";

describe("shouldDispatchKey（keydown 该不该进派发）", () => {
  it("★ 按住不放（repeat=true）⇒ 不派发", () => {
    // 没有这一条，中断闸在键盘上等于不存在
    expect(shouldDispatchKey({ repeat: true }, false)).toBe(false);
  });

  it("正常一次按下（repeat=false）⇒ 派发", () => {
    expect(shouldDispatchKey({ repeat: false }, false)).toBe(true);
  });

  it("录制键位期间 ⇒ 不派发（否则录 Mod+K 会立刻触发它）", () => {
    expect(shouldDispatchKey({ repeat: false }, true)).toBe(false);
  });

  it("录制期间按住 ⇒ 也不派发（两道都不过）", () => {
    expect(shouldDispatchKey({ repeat: true }, true)).toBe(false);
  });

  it("★ 连按两下（两个独立的非 repeat 事件）⇒ 两次都派发", () => {
    /*
     * 闸需要的正是这个：两次**独立**的 keydown 才能走 arm → fire。
     * 如果这里把连按也挡了，用户按两下就没反应了。
     */
    expect(shouldDispatchKey({ repeat: false }, false)).toBe(true);
    expect(shouldDispatchKey({ repeat: false }, false)).toBe(true);
  });
});

describe("isGloballyDispatchable（命令级门禁，issue #1490 语音输入）", () => {
  it("★ hold 命令 ⇒ 全局派发器跳过（否则裸键 Space 会被吞、长按被当一次 keydown）", () => {
    expect(isGloballyDispatchable({ hold: true })).toBe(false);
  });

  it("普通命令 ⇒ 照常派发（旧行为不受影响）", () => {
    expect(isGloballyDispatchable({})).toBe(true);
    expect(isGloballyDispatchable({ hold: false })).toBe(true);
  });
});
