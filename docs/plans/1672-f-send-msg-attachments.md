# 阶段 F：`send_msg` 带附件 — plan

基准：`767a5559`（main）。分支 `feat/1336-f-sendmsg-attachments`，worktree `legion-wt-feat-1336-f-sendmsg-attachments`。子单 #1672。

## 数据流

```
send_msg(attachments: ["<path>" | {path, filename?, mime?}])
  ├ attachment_args()          JSON 形状 → Vec<AttachmentArg>（空串报错，不当「没附件」）
  └ 每条：
       FsScope::resolve(path)             相对路径按 agent 家；绝对原样（跟 read 同一个 resolve）
       prepare_outbound_attachment(p, OutboundRoots { attachments: Roots::attachments(), agent_home: scope.workspace() })
         ├ guard_outbound_path(...)        §六⑨，跟出站循环同一份
         └ 已在附件根下 ⇒ 引用（created_new_file = false，§六⑪）
           否则         ⇒ save_mail_blob 拷进附件根（legion-mail-*，true）
  → NewMessage.attachments = [NewAttachment { filename, mime, AttachStorage::Blob { path, size } }]
  → post()
  ⚠️ 中途失败 / post 失败 ⇒ 删掉本次新建的文件（created_new_file == true 的那些）
```

## 判据（子单 #1672）

| # | 判据 | 用例 |
|---|---|---|
| 1 | blob 行 + 盘上真字节 | `send_msg_with_attachment_lands_blob_row_and_real_bytes` |
| 2/3 | 附件根下 ⇒ 引用不拷贝 | `send_msg_attachment_under_attachments_root_is_referenced_not_copied` |
| 4 | 点目录 ⇒ R1、整封不发 | `send_msg_rejects_dot_dir_attachment_and_sends_nothing` |
| 5 | 目录 R5 / 超 25 MiB R6 / 不存在 Missing | `send_msg_rejects_directory_oversize_and_missing_attachments` |
| 6 | 不给 attachments ⇒ 0 行 | `send_msg_without_attachments_lands_zero_attachment_rows` |
| 7 | 空串 path ⇒ 报错 | `send_msg_empty_attachment_path_is_an_error_not_an_absent_attachment` |
| 8 | mime 不给 = None、filename 用源文件名 | 1 里断言 |
| 9 | post 失败 ⇒ 不留孤儿 | `send_msg_removes_copied_blob_when_post_fails` |
| — | schema 暴露且**不在 required** | `send_msg_schema_exposes_optional_attachments` |

## 双向变异

- 去掉 guard ⇒ R1 用例红
- 引用分支改成一率拷贝 ⇒ 引用用例红
- 拷贝分支改成不拷 ⇒ 落行用例红
- R6 上限改大 ⇒ 超限用例红
- post 失败不删新文件 ⇒ 孤儿用例红

## 留白（不声称）

- webui 的「人写一封信选文件」界面 —— 今天的形态里 `send_msg` 是 agent 的工具，没有这个入口
- blob 到期清理（§六⑧ D-a）、「转发一封信」这个动作本身（只做了「引用已有 blob 不拷贝」）
- 真机留给用户：重打包 → agent 发一张附件图给微信 → 手机收到
