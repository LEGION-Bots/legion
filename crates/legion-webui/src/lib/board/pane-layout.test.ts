/**
 * 部门白板右栏布局判据（P9）—— 纯函数单测。
 *
 * 钉住的是三件容易写反的事：
 * 1. 判据的输入是**白板容器宽**，不是窗口宽 ⇒ 门槛就是 `STAGE_THRESHOLD`（760）
 * 2. 默认宽 640（煊：原 320 加宽一倍），垃圾值也回 640（不是聊天右栏的 620）
 * 3. 宽度夹限 / 落盘全走 `columns.ts` 那一份（不另立一套）
 */
import { describe, expect, it } from "vitest";
import { STAGE_THRESHOLD } from "$lib/layout/columns";
import {
  BOARD_PANE_WIDTH_KEY,
  DEFAULT_BOARD_PANE_WIDTH,
  boardPaneDrawerWidth,
  boardPaneMode,
  boardPaneWidth,
  parseBoardPaneWidth,
  persistBoardPaneWidth,
} from "./pane-layout";

describe("默认宽与存储键", () => {
  it("默认宽 640（P7 的 320 加宽一倍）", () => {
    expect(DEFAULT_BOARD_PANE_WIDTH).toBe(640);
  });

  it("存储键跟聊天右栏的 legion.rightWidth 分开", () => {
    expect(BOARD_PANE_WIDTH_KEY).toBe("legion.board.todoPaneWidth");
    expect(BOARD_PANE_WIDTH_KEY).not.toBe("legion.rightWidth");
  });
});

describe("boardPaneMode —— 按白板容器宽判画法", () => {
  it("门槛 = STAGE_THRESHOLD（760）：刚好够 → 内联一栏", () => {
    expect(STAGE_THRESHOLD).toBe(760);
    expect(boardPaneMode(STAGE_THRESHOLD)).toBe("column");
  });

  it("差 1px 就掉进浮层", () => {
    expect(boardPaneMode(STAGE_THRESHOLD - 1)).toBe("drawer");
  });

  it("1290 窗口下白板 1033（扣掉左栏 256）：内联 —— 这正是旧版拿窗口判会错的那一档", () => {
    // 旧实现：window 1290 ≥ 1008 → large。新实现：看的是 1033 这个容器宽。
    expect(boardPaneMode(1033)).toBe("column");
  });

  it("还没量到（0 / 负数）→ 按内联画（同 dockWidth 的兜底，别闪一下浮层）", () => {
    expect(boardPaneMode(0)).toBe("column");
    expect(boardPaneMode(-5)).toBe("column");
  });
});

describe("boardPaneDrawerWidth —— 浮层宽（容器百分比）", () => {
  it("中档（放得下 375 的聊天区）→ 90%，留条缝看得见板面", () => {
    expect(boardPaneDrawerWidth(700)).toBe("90%");
    expect(boardPaneDrawerWidth(500)).toBe("90%");
  });

  it("小档（容器 ≤ 385，聊天区彻底放不下）→ 100%", () => {
    expect(boardPaneDrawerWidth(385)).toBe("100%");
    expect(boardPaneDrawerWidth(320)).toBe("100%");
  });
});

describe("parseBoardPaneWidth —— 垃圾值归默认 640", () => {
  it("缺省 / 空串 / 非数 / 非正 → 640", () => {
    for (const raw of [null, undefined, "", "abc", "NaN", "0", "-100", "Infinity"]) {
      expect(parseBoardPaneWidth(raw as string | null | undefined)).toBe(640);
    }
  });

  it("正常数字照读", () => {
    expect(parseBoardPaneWidth("500")).toBe(500);
    expect(parseBoardPaneWidth("640")).toBe(640);
  });
});

describe("boardPaneWidth —— 复用 columns.dockWidth 的动态夹限", () => {
  it("没量到容器宽 → 原样返回 desired", () => {
    expect(boardPaneWidth(0, 640)).toBe(640);
  });

  it("容器 1033：上限 = 1033-375-10 = 648 ⇒ 640 原样放行", () => {
    expect(boardPaneWidth(1033, 640)).toBe(640);
  });

  it("容器 900：上限 = 515 ⇒ 640 被夹到 515", () => {
    expect(boardPaneWidth(900, 640)).toBe(515);
  });

  it("容器 760（刚好内联）：下限 375、上限 375 ⇒ 375", () => {
    expect(boardPaneWidth(760, 640)).toBe(375);
  });
});

describe("persistBoardPaneWidth —— 松手写什么", () => {
  it("正常情况写夹完的整数", () => {
    expect(persistBoardPaneWidth(1033, 640)).toBe("640");
    expect(persistBoardPaneWidth(900, 640)).toBe("515");
  });

  it("放不下（容器 385 以下）→ null = 别写，保住上次的意图", () => {
    expect(persistBoardPaneWidth(385, 640)).toBeNull();
  });
});
