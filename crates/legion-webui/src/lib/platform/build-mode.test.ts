import { beforeEach, describe, expect, it } from "vitest";

import {
  getBuildMode,
  isDevBuild,
  resetBuildModeForTest,
  setBuildMode,
} from "./build-mode";

beforeEach(() => {
  resetBuildModeForTest();
});

describe("build-mode", () => {
  it("启动前是 unknown ⇒ isDevBuild() 返回 null（不是 false）", () => {
    expect(getBuildMode()).toBe("unknown");
    // ⚠️ 这里必须是 null 而不是 false —— 调用方要能分清
    //    「确认是 release」和「不知道」，两者处置不同（见下一组）
    expect(isDevBuild()).toBeNull();
  });

  it("dev / release 各自对得上", () => {
    setBuildMode(true);
    expect(getBuildMode()).toBe("dev");
    expect(isDevBuild()).toBe(true);

    setBuildMode(false);
    expect(getBuildMode()).toBe("release");
    expect(isDevBuild()).toBe(false);
  });

  it("⚠️ buildInfo 读失败（null）⇒ unknown，调用方按 release 处理", () => {
    setBuildMode(null);
    expect(getBuildMode()).toBe("unknown");
    expect(isDevBuild()).toBeNull();
  });

  it("重复 set 以最后一次为准（启动只调一次，但别假设）", () => {
    setBuildMode(true);
    setBuildMode(false);
    expect(isDevBuild()).toBe(false);
  });
});
