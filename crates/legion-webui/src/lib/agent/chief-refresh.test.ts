/**
 * ⭐ #1605 —— 「伙伴名单重读」⇒「总管快照也重读」
 *
 * # 现场
 *
 * 全新安装（`profiles/` 空、没有 `org.toml`）→ 建第一个 agent：
 * 后端 `ensure_chief_after_create` 把 `chief_of_staff` 写对了，
 * 但前端 `chief` store 的快照**只在启动时读过一次**（`App.svelte` onMount）
 * ⇒ `chief.id` 一直是 `null` ⇒ `chiefAgent` 为 null ⇒ 「总协调」组整块不渲染、
 * 皇冠不亮、人留在「伙伴」组里。重启才恢复。
 *
 * # 这里钉住的判据
 *
 * `wb.loadAgents()` 之后，`chief.id` 跟上磁盘（用 mock adapter 演后端）：
 * - 建第一个 agent（vacant → chief）⇒ 立刻能看到
 * - 已有总管 ⇒ 建人**不抢**总管位
 * - 删掉的就是总管 ⇒ 快速照跟上清空（不是还挂着死 id）
 *
 * ⚠️ 只测到「store 的值对不对」。界面上那颗皇冠画没画出来是另一层证据，
 *    只能靠真壳 / 快通道截图 —— 单测里画出来的 DOM 不代表 Tauri webview。
 *
 * ⚠️ `getChiefStore()` 是模块级单例，同文件里跨 test 共享：每条 test 开头都
 *    先把 `mockConfig.chief` 摆好再 `await chief.load()`，别依赖上一条的残余。
 * ⚠️ 用一次性的 id（带 `-1605`）—— mock 的 `mockDiscovered` 是模块级的，
 *    建出来的人不会自己消失。
 */

import { afterEach, describe, expect, it } from "vitest";
import { getChiefStore } from "$lib/agent/chief.svelte";
import { ipc } from "$lib/ipc";
import { mockConfig } from "$lib/ipc/mock-adapter";
import { createWorkbenchStore } from "$lib/workbench/store.svelte";

afterEach(() => {
  // mock 的默认总管（见 mock-adapter.ts 的 mockConfig）—— 别把改动带给下一条 test
  mockConfig.chief = "er";
});

describe("#1605 名单重读 ⇒ 总管快照重读", () => {
  it("全新安装（vacant）→ 建第一个 agent → loadAgents() 之后 chief.id 就是他", async () => {
    const chief = getChiefStore();
    mockConfig.chief = null; // 全新安装：org.toml 里还没有 chief_of_staff
    await chief.load();
    expect(chief.id).toBeNull(); // 启动时读到的就是 vacant

    const wb = createWorkbenchStore();
    await wb.loadAgents();
    expect(chief.id).toBeNull(); // 还没建人

    await ipc.call("createAgent", { id: "newcomer-1605", nickname: "新人" });
    await wb.loadAgents();

    // 修之前：chief.id 恒为 null（那个「总协调」组整块不渲染）
    expect(chief.id).toBe("newcomer-1605");
  });

  it("已有总管 ⇒ 建第二个 agent 不抢总管位", async () => {
    const chief = getChiefStore();
    mockConfig.chief = "er";
    await chief.load();
    expect(chief.id).toBe("er");

    const wb = createWorkbenchStore();
    await ipc.call("createAgent", { id: "second-1605", nickname: "老二" });
    await wb.loadAgents();

    expect(chief.id).toBe("er");
  });

  it("删掉的就是总管 ⇒ 名单重读后 chief.id 回到 null（不是还挂着死 id）", async () => {
    const chief = getChiefStore();
    const id = "temp-chief-1605";
    await ipc.call("createAgent", { id, nickname: "临时总管" });
    await ipc.call("orgSetChief", { agentId: id });
    await chief.load();
    expect(chief.id).toBe(id);

    const wb = createWorkbenchStore();
    await ipc.call("deleteAgent", { id });
    await wb.loadAgents();

    expect(chief.id).toBeNull();
  });
});
