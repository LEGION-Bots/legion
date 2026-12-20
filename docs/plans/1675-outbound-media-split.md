# #1675 出站附件：text item 与 media item 不能同封 — plan

基准：`f5b2f67a`（main，阶段 F 合并提交）。分支 `fix/1336-outbound-media-split`，worktree `legion-wt-fix-1336-outbound-media-split`。子单 #1675。

## 事实（2026-12-20 真机 + 探针，直连 iLink 不走 adapter）

`sendmessage` 的 `item_list` 里**同时**有 text item（type 1）和 media item（type 2/…）⇒
`{"ret":-2,"errmsg":"invalid arguments"}`（SDK 把 `-2` 当 rate limit，文案是「被 iLink 限流」，**不是限流**）。

对照（`tmp/f-probe-diag.py`，同一张 5865 B jpg，`context_token = ""`）：

| payload | 结果 |
|---|---|
| 纯文本 | ✅ |
| 单 `image_item`（mid_size=密文长 / 明文长） | ✅ ✅ |
| `text_item` + `image_item` 同封（msg_id 相同 / 不同） | ❌ ❌ |

⇒ 混类型是唯一变量；跟 msg_id 撞车、`context_token` 空、`mid_size` 口径都无关。

## 修法（`crates/legion-mail-weixin/src/lib.rs` 的 `send`）

```
无附件 ⇒ 原路径不变：一条 text message，client_id = message_id
有附件 ⇒ 分段发（跟 SDK caption 单独一条同形）：
  ① 先把每条附件读字节 → 上限 → upload_media → build_media_message（item_list 只含它一个）
     任何一条读不到 / 超限 / 上传失败 ⇒ 在发任何消息之前报错
  ② plan = [正文 text message（text.trim() 非空才有一段）, 附件 media message × n]
     每段 client_id：`{message_id}-text` / `{message_id}-att{i}`
  ③ AdapterState.sent_parts: message_id → (已发段数, 最后一段 message_id)
     逐段 send_one_message()，每成功一段就记一笔 —— 重投从断点续（不重发已发段）
  ④ 全部发完 ⇒ 写 sent（external_id = 最后一段的 message_id）+ 清 sent_parts
```

`send_one_message(msg)`：抽出来的「发一条 → 拿 message_id」，`classify` 与「无 message_id ⇒ Fatal」照旧。

## 判据 / 用例（weixin_conformance）

| # | 判据 | 用例 |
|---|---|---|
| 1 | 正文一条 + 附件一条，各只有一个 item；**任何 payload 都不许混类型** | `send_with_attachment_splits_caption_and_media_into_two_messages` |
| 2 | 正文空 ⇒ 只发 1 条 media message | `attachment_with_empty_text_sends_only_one_media_message` |
| 3 | 2 个附件 ⇒ 3 条（1 text + 2 media，各 1 item） | `two_attachments_go_as_two_media_messages` |
| 4 | 第 2 段失败 → 重投只补第 2 段，不重发第 1 段；external_id = 最后一段 | `partial_send_failure_resumes_without_resending_sent_parts` |
| 5 | 上传失败 ⇒ sent_count 0（原用例不动） | `upload_failure_is_error_not_silent_text_fallback` |
| 6 | 幂等：同 message_id 重投不重发（sent_count 2 不变、upload 1 次） | `media_send_is_idempotent_on_message_id` |
| 7 | 断点续不重传已发出去的附件（#1676 复核 ①） | `resume_does_not_reupload_already_sent_attachment` |
| 8 | 2 附件第 2 个 upload 挂 ⇒ 一条消息都不发（#1676 复核 ③） | `second_upload_failure_sends_nothing` |

FakeTransport 加 `send_scripts`（可编排某一段 send 失败）+ `send_calls`（含失败尝试的计数）。

## 变异（`tmp/mut_1676.py`，6/6 红在断言，还原复绿）

| 变异 | 红在 |
|---|---|
| MUT-A 把 text_item 塞回 media 消息（重现 #1675） | 「media 段只有它一个 item」 |
| MUT-B 去掉断点续（每次从第 0 段重来） | 「第二次只发了一段」 |
| MUT-C 正文空也发 text 段 | 「没正文就不发 text 段」 |
| MUT-D 只上传/发第一条附件（后面的丢掉） | 「每条附件各上传一次」 |
| MUT-E 重投时重新上传已发出去的附件（复核 ①） | `resume_does_not_reupload_already_sent_attachment` |
| MUT-F 正文段抢先发（上传之前就发） | `second_upload_failure_sends_nothing` →「一条消息都不发」 |

## 留白

- 多附件**同封**能不能过（image+image / image+file 混发）没测 —— 本 PR 一律每条附件一封（已知可行的形状）。
- 真机复验要等打完含本修的包：`send_msg` 带附件 → 手机收到图。
- **stage E/F 的真机路径此前从未走通**（E 合并后没真机复验）—— 本修是它第一次真走。
- 段间无间隔（#1676 复核 ②，没改）：3 次背靠背 sendmessage 可能是真限流的触发点；真机复验时看 `last_error` 有没有 `-2`（真限流会退避重试自愈），撞上再加间隔。
