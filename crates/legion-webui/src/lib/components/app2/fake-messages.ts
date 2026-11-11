/**
 * App2 骨架的**假消息** —— 只用来给 `ChatPane2` 喂数据看形状。
 *
 * ## 为什么要有这个文件
 *
 * 煊定的路线：先做零业务的骨架，看形状对不对，再一栏一栏填真的。
 * 现在 App2 **一个 store 都不 import**，`ChatPane2` 靠 props 拿消息
 * ⇒ 需要一个假数据源，否则只能看空态。
 *
 * ## 覆盖了哪些形状
 *
 * 这几条不是随便编的，是**按渲染分支挑的**（少一条就有一个分支看不到）：
 *
 * | # | kind | 覆盖的分支 |
 * |---|---|---|
 * | 1 | user | 用户气泡（右侧 + 品牌底色） |
 * | 2 | assistant + 有迭代 | 轨迹折叠块（工具调用）+ 正文 |
 * | 3 | user | 第二条用户消息（看连续消息的间距） |
 * | 4 | assistant streaming | 流式态（停止按钮 / 打字机） |
 *
 * ⚠️ **转正时这个文件删掉** —— 真消息从 `createChatStore()` 来。
 */

import type { ChatMessage } from "$lib/chat/reducer";

/**
 * ⚠️ 类型是 `ChatMessage` —— 跟真消息**同一个类型**。
 *
 * 这是有意的：假数据的形状必须跟真的完全一致，否则「视觉 OK 了」
 * 到了接真数据才发现某个字段对不上，返工。
 */
export const FAKE_MESSAGES: ChatMessage[] = [
  {
    kind: "user",
    id: "fake-u1",
    text: "帮我看下 `App.svelte` 有多少行，顺便说下最大的文件是哪个。",
  },
  {
    kind: "assistant",
    id: "fake-a1",
    status: "done",
    elapsedMs: 8420,
    iters: [
      {
        index: 0,
        parts: [
          {
            kind: "thinking",
            text: "先量总行数，再按文件大小排序找重点。",
            status: "done",
          },
          {
            kind: "tool",
            callId: "call-1",
            name: "bash",
            args: '{"command":"wc -l src/App.svelte"}',
            result: "1162 src/App.svelte",
            status: "done",
            elapsedMs: 42,
          },
          {
            kind: "tool",
            callId: "call-2",
            name: "bash",
            args: '{"command":"find . -name *.svelte | xargs wc -l | sort -n"}',
            result: "…",
            status: "done",
            elapsedMs: 118,
          },
        ],
      },
      {
        index: 1,
        parts: [
          {
            kind: "text",
            status: "done",
            text: `看完了。\`App.svelte\` 现在 **1162 行**，其中 script 873 行（注释 474 行）。

最大的几个文件：

| 文件 | 行数 |
|---|---|
| \`PartnersSection.svelte\` | 2192 |
| \`MarkdownInput.svelte\` | 1656 |
| \`App.svelte\` | 1162 |
| \`ChatMessage.svelte\` | 1046 |

\`PartnersSection\` 最大，scoped CSS 占了大头。`,
          },
        ],
      },
    ],
  },
  {
    kind: "user",
    id: "fake-u2",
    text: "那 PartnersSection 要不要也重写？",
  },
  {
    kind: "assistant",
    id: "fake-a2",
    status: "streaming",
    iters: [
      {
        index: 0,
        parts: [
          {
            kind: "text",
            status: "streaming",
            text: "要，但**不是现在**。它跟设置面板的关系比聊天区弱得多——先把每天都要看的聊天区搞定。",
          },
        ],
      },
    ],
  },
];
