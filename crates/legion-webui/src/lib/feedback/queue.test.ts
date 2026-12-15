import { describe, expect, it } from "vitest";
import {
  createFeedbackQueue,
  FEEDBACK_QUEUE_KEY,
  MAX_QUEUED,
  type QueuedFeedback,
} from "./queue";
import type { FeedbackPayload } from "./payload";
import type { IdStorage } from "$lib/telemetry/install-id";

function memoryKv(): IdStorage {
  const map = new Map<string, string>();
  return {
    get: (k) => map.get(k) ?? null,
    set: (k, v) => void map.set(k, v),
  };
}

function item(clientId: string): QueuedFeedback {
  const payload = {
    clientId,
    timestamp: "2026-12-15T01:00:00.000Z",
    sessionId: "s",
    message: "hi",
    installId: "inst",
    systemProps: { osName: "windows", appVersion: "0.8.15", locale: "zh-CN" },
    props: { where: "settings" },
  } as FeedbackPayload;
  return { clientId, payload };
}

describe("createFeedbackQueue", () => {
  it("进队 / 出队 / 深度", () => {
    const q = createFeedbackQueue(memoryKv());
    q.add(item("a"));
    q.add(item("b"));
    expect(q.depth()).toBe(2);
    expect(q.all().map((i) => i.clientId)).toEqual(["a", "b"]);

    q.remove("a");
    expect(q.all().map((i) => i.clientId)).toEqual(["b"]);
  });

  it("同一个 clientId 重复入队 ⇒ 幂等（不出现两条）", () => {
    const q = createFeedbackQueue(memoryKv());
    q.add(item("a"));
    q.add(item("a"));
    expect(q.depth()).toBe(1);
  });

  it("落盘在 localStorage 的那个键下（重启后还在）", () => {
    const kv = memoryKv();
    createFeedbackQueue(kv).add(item("a"));
    expect(kv.get(FEEDBACK_QUEUE_KEY)).toContain('"clientId":"a"');
    // 换一个实例读同一份存储 ⇒ 还在（重试全靠这个）
    expect(createFeedbackQueue(kv).depth()).toBe(1);
  });

  it("超上限 ⇒ 丢最老的、留最新的", () => {
    const q = createFeedbackQueue(memoryKv());
    for (let i = 0; i < MAX_QUEUED + 2; i++) q.add(item(`c${i}`));
    const ids = q.all().map((i) => i.clientId);
    expect(ids).toHaveLength(MAX_QUEUED);
    expect(ids[0]).toBe("c2");
    expect(ids[ids.length - 1]).toBe(`c${MAX_QUEUED + 1}`);
  });

  it("存储里是坏 JSON ⇒ 当空，不炸", () => {
    const kv = memoryKv();
    kv.set(FEEDBACK_QUEUE_KEY, "{not json");
    expect(createFeedbackQueue(kv).depth()).toBe(0);
  });
});
