/**
 * `createSkillLoader` —— 「面板每次打开重拉」这条判据的家。
 *
 * ## 守的是什么
 *
 * 2026-11-23 煊报的 bug：往 `~/.legion/skills` 里放一本新 skill，**必须重启应用**
 * 才看得见。根因是组件里一个 `skillsLoaded` 布尔把 `listSkills` 缓存了整个 session。
 *
 * ⚠️ **这里测不出「组件有没有调它」** —— 那只能真机验（`MarkdownInput.svelte`
 * 没有 DOM 测试）。这里守的是另一半：**调了之后结果对不对**。
 * 两半都缺一不可：只测这一半的话，把组件里的调用删掉照样全绿。
 */

import { describe, expect, it } from "vitest";
import { createSkillLoader } from "./loader";
import type { SkillCatalog } from "$lib/ipc/contract.js";

const catalog = (names: string[]): SkillCatalog => ({
  skills: names.map((name) => ({
    name,
    summary: `${name} 的说明`,
    path: `C:\\skills\\${name}\\SKILL.md`,
  })),
  roots: [{ label: "", path: "C:\\skills" }],
});

/** 手动控制 resolve 时机的假 fetch —— 用来造「响应乱序」。 */
function deferred() {
  let resolve!: (c: SkillCatalog) => void;
  let reject!: (e: unknown) => void;
  const promise = new Promise<SkillCatalog>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

const namesOf = (loader: ReturnType<typeof createSkillLoader>) =>
  loader.entries.map((e) => (e.kind === "skill" ? e.name : "?"));

describe("createSkillLoader", () => {
  /**
   * ⭐⭐ **主验收**：第二次 reload 拿到的是第二次的数据。
   *
   * 这条是那个 bug 的直接反面 —— 旧实现第二次根本不发请求。
   */
  it("每次都重新拿数据（新放的 skill 第二次就看得见）", async () => {
    let rows = ["aaa"];
    const loader = createSkillLoader(async () => catalog(rows));

    await loader.reload();
    expect(namesOf(loader)).toEqual(["aaa"]);

    // 用户往目录里放了一本
    rows = ["aaa", "bbb"];
    await loader.reload();

    expect(namesOf(loader)).toEqual(["aaa", "bbb"]);
    expect(loader.okCount).toBe(2);
  });

  /**
   * ⚠️ **空数组是真相**，要照写 —— 「删光了」不该显示成「还看得见」。
   *
   * 面板看到空清单会去渲染兜底的「帮我找 / 帮我建」两条，那是正确行为。
   */
  it("清单变空 ⇒ 真的清空（不是保留旧值）", async () => {
    let rows = ["aaa", "bbb"];
    const loader = createSkillLoader(async () => catalog(rows));

    await loader.reload();
    expect(namesOf(loader)).toHaveLength(2);

    rows = [];
    const applied = await loader.reload();

    expect(applied).toBe(true);
    expect(loader.entries).toEqual([]);
  });

  /**
   * ⚠️ **失败不清空**：上次那份可能只少几本，清空等于「IPC 抖一下面板全空」。
   */
  it("拉取失败 ⇒ 保留上一份，且不报告被采纳", async () => {
    let fail = false;
    const loader = createSkillLoader(async () => {
      if (fail) throw new Error("IPC 挂了");
      return catalog(["aaa"]);
    });

    await loader.reload();
    fail = true;
    const applied = await loader.reload();

    expect(applied).toBe(false);
    expect(namesOf(loader)).toEqual(["aaa"]);
  });

  /**
   * ⭐ **乱序作废**：先发的后到，不能把新的盖成旧的。
   *
   * 真实场景是 `/` → Esc → `/`（两次 reload 挨得很近）。
   * 不做的话表现是「我明明放了新 skill，第二次开还是没有」—— 跟原 bug 一样的症状。
   */
  it("先发后到的那次被作废（不会盖掉新的）", async () => {
    const first = deferred();
    const second = deferred();
    const queue = [first.promise, second.promise];
    const loader = createSkillLoader(() => queue.shift()!);

    const p1 = loader.reload();
    const p2 = loader.reload();

    // 第二次先回
    second.resolve(catalog(["新数据"]));
    expect(await p2).toBe(true);

    // 第一次后回 —— 必须被丢掉
    first.resolve(catalog(["旧数据"]));
    expect(await p1).toBe(false);

    expect(namesOf(loader)).toEqual(["新数据"]);
    expect(loader.okCount).toBe(1);
  });

  /** 失败的那次也要作废：别让一个迟到的错误覆盖已经成功的新数据。 */
  it("作废的那次即使失败也不清空", async () => {
    const first = deferred();
    const second = deferred();
    const queue = [first.promise, second.promise];
    const loader = createSkillLoader(() => queue.shift()!);

    const p1 = loader.reload();
    const p2 = loader.reload();

    second.resolve(catalog(["好的"]));
    await p2;

    first.reject(new Error("迟到的失败"));
    expect(await p1).toBe(false);

    expect(namesOf(loader)).toEqual(["好的"]);
  });

  /**
   * ⚠️ 顺序：**loader 不重排**。
   *
   * 排序判据在 Rust（`sort_skills`）。前端再排一次 = 同一件事两处维护，
   * 而且面板顺序会跟感知块不一致。
   */
  it("保持 IPC 给的顺序（不在前端重排）", async () => {
    const loader = createSkillLoader(async () => catalog(["zzz", "aaa", "mmm"]));
    await loader.reload();
    expect(namesOf(loader)).toEqual(["zzz", "aaa", "mmm"]);
  });
});
