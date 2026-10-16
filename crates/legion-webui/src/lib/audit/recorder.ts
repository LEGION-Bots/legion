/**
 * `account.log` 的**出口** —— 组装落盘 + 上报，对外只暴露两件事。
 *
 * ## 用法（调用点）
 *
 * ```ts
 * audit.record({ action: "auth_granted", target: "tool:web_search", result: "ok" });
 * ```
 *
 * ⚠️ **它只落盘，不发网络** —— 上报在 `flush()`。
 * 这样"落盘成功"就是产出的成功标准（§6.1），网络慢/断不挡业务。
 */

import { getInstallId, type IdStorage } from "$lib/telemetry/install-id";
import { createAuditStore, type AuditStore, type KvStore } from "./store";
import { AUDIT_SCHEMA_VERSION, type AuditEvent, type AuditInput, type AuditMeta } from "./types";
import { BATCH_SIZE, type AuditUploader } from "./upload";

export type AuditDeps = {
  /** 落盘（真环境 localStorage，测试内存） */
  kv: KvStore;
  /** 上报器（测试注入假的，真环境 HTTP） */
  uploader?: AuditUploader;
  /** install_id 的来源存储（跟埋点共用同一个 —— 都是"本机"的标识） */
  idStorage: IdStorage;
  /** 时间 / id 来源（注入 ⇒ 测试确定性） */
  now?: () => Date;
  newId?: () => string;
};

export type AuditRecorder = {
  /** ⭐ 记一条（**只落盘**）—— 落盘失败会抛（那是真问题，不该静默） */
  record(input: AuditInput): AuditEvent;
  /** 把队列里没同步的发出去（成功则标记；失败静默留着） */
  flush(): Promise<void>;
  /** 待同步条数（调试 / 界面用） */
  pendingCount(): number;
  /** ⚠️ 永久失败条数（4xx）—— 该有人看一眼（是我们代码的错） */
  deadCount(): number;
  /** 全部（**用户可看的那份**） */
  all(): AuditEvent[];
  /** 底层 store（调试面用） */
  store: AuditStore;
};

export function createAuditRecorder(deps: AuditDeps): AuditRecorder {
  const store = createAuditStore(deps.kv);
  const now = deps.now ?? (() => new Date());
  const newId =
    deps.newId ??
    (() =>
      globalThis.crypto?.randomUUID
        ? globalThis.crypto.randomUUID()
        : `evt-${Date.now()}-${Math.floor(Math.random() * 1e9)}`);
  const installId = getInstallId(deps.idStorage);

  /** 防重入：一次只跑一个 flush */
  let flushing = false;

  return {
    record(input: AuditInput): AuditEvent {
      const event: AuditEvent = {
        event_id: newId(),
        v: AUDIT_SCHEMA_VERSION,
        ts: now().toISOString(), // RFC3339（UTC，Z 结尾）
        action: input.action,
        target: input.target,
        result: input.result,
        install_id: installId,
        // ⚠️ 可选字段：**不传就不带**（别塞空串 —— 那会污染语义）
        ...(input.actor ? { actor: input.actor } : {}),
        ...(input.agent ? { agent: input.agent } : {}),
        ...(input.workbench ? { workbench: input.workbench } : {}),
        ...(input.meta ? { meta: input.meta as AuditMeta } : {}),
      };
      store.append(event); // ⭐ 先落盘（§6.1）
      return event;
    },

    async flush(): Promise<void> {
      if (flushing || !deps.uploader) return;
      const pending = store.pending();
      if (pending.length === 0) return;

      flushing = true;
      try {
        // ⚠️ 先切批再上报 —— 保证 `ids` 跟**实际发出去的那批**一一对应。
        // （服务端 400 里的 `index` 是**批内**下标 ⇒ 切批必须在这里，
        //   否则 pending 超过一批时 index → event_id 会错位、误标。）
        const batch = pending.slice(0, BATCH_SIZE);
        const ids = batch.map((e) => e.event_id);
        const outcome = await deps.uploader(batch);
        switch (outcome.kind) {
          case "ok":
            store.markUploaded(ids);
            break;
          case "retry":
            // 环境问题 —— 什么都不做，留在 pending 下次再试（数据不丢）
            break;
          case "dead": {
            // ⭐ 服务端告诉我们**哪几条**坏 ⇒ **只标那几条** dead。
            // ⚠️ 整批全标 dead 是错的（好的会被坏的一起拖死、永远发不出去）。
            const bad = outcome.badIndexes
              .map((i) => ids[i]) // index → 这批里的 event_id
              .filter((id): id is string => typeof id === "string");
            if (bad.length > 0) store.markDead(bad);
            break;
          }
        }
      } finally {
        flushing = false;
      }
    },

    pendingCount: () => store.pending().length,
    deadCount: () => store.deadOnes().length,
    all: () => store.all(),
    store,
  };
}
