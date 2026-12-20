# 阶段 E 出站发附件 — plan

基准：`fda146c0`（main，#1661 合后）。分支 `feat/1336-e-outbound-attachments`，worktree `legion-wt-feat-1336-e-outbound`。子单 #1663。

## 数据流（先画清楚，别手搓）

```
mail_outbound::send_one
  read_message → msg.attachments: Vec<VisibleAttachment>
    storage=blob, blob_path=<相对 attachments 根>
    storage=unavailable ⇒ 这条本来就没有字节，跳过（不入 OutboundAttachment）
  ├ guard_outbound_path(abs, roots)   ← §六⑨：canonicalize → 免检根(先) → R1..R6
  └ OutboundItem.attachments = [{ path: abs, filename, mime }]
        ↓ adapter.send()
weixin::send
  for each OutboundAttachment:
    std::fs::read(path)              ← 再守一次（adapter 是「读文件那一侧」， defense in depth）
    ≤26214400 原始字节
    aes_key = rand 16B
    get_upload_url(filekey, media_type, rawsize, rawfilemd5(md5 hex), filesize(encrypted_size), aeskey(hex), no_need_thumb)
    ciphertext = encrypt_aes_ecb(bytes, &aes_key)
    encrypted_query_param = upload_to_cdn(upload_full_url, &ciphertext)
    media = CDNMedia{ url:"", aes_key: encode_aes_key_base64(&key), encrypt_query_param: Some(param) }
    item_list item = { type, <kind>_item: { ...media fields... } }
  build_media_message_with_client_id(to, context, item_list, message_id)
  transport.send_message(...)
```

Body 从 `item.text` 原样带（media message 仍带一个 text_item 在前面，跟 A 实测的 payload 形状一致？—— A 的实测是纯图片 payload，需要确认 media message 里要不要 text_item。若不确定，先只发 media item，text 作为 filename 无关的独立 text_item 加在前面；不编内容）。

## §六⑨ 落点

`crates/legion-mail/src/outbound_attachments.rs`（新模块，`pub mod` 进 lib.rs）：

- `pub struct OutboundRoots { attachments: PathBuf, agent_home: PathBuf }` — 两条免检根
- `pub enum PathVerdict { Allowed { canonical: PathBuf }, Rejected { rule: &'static str, hint: String }, Missing { hint: String } }`
- `pub fn guard_outbound_path(path: &Path, roots: &OutboundRoots, size: u64) -> PathVerdict`
  - ① `canonicalize()`；Err ⇒ Missing（**不是** Rejected——「不存在」和「被策略拒」是两种下一步）
  - ② 去 `\\?\` 前缀（Windows），两条免检根各自去前缀后 `starts_with`（同一把尺）
  - ③ 黑名单（canonical 之后、按**分量**判，不是字符串包含）：
    - R1 任一分量 `starts_with('.')`
    - R2 分量等于 `AppData` / `Application Data`（大小写不敏感）
    - R3 分量等于 `Windows` / `Program Files` / `Program Files (x86)` / `ProgramData`
    - R4 是盘符根（`parent()==self`）或家目录根
    - R5 `is_dir()`
    - R6 `size > 26214400`（字面量）
  - 免检只在 blacklist **之前**短路；一旦免检命中，跳过 R1–R4（否则 `~/.legion/attachments` 永远因 `.legion` 被拒），但 R5/R6 仍要判

⚠️ 关键判据：免检短路的是 R1–R4（路径位置类规则），**不短路 R5 目录 / R6 大小**（免检只解决「这是我们的合法落盘位置」，不是「任意大小任意类型都放行」）。这个区分是本阶段的判据核心。

## 测试 / 变异

`outbound_attachments.rs` 内 `#[cfg(test)]`：
- 正常附件根下的文件 ⇒ Allowed
- 家目录下的普通文件 ⇒ Allowed（R1 不撞）
- `.ssh/id_rsa` ⇒ Rejected R1
- 软链接：字面在 attachments 根、真实指向 `.ssh` ⇒ Rejected R1（canonicalize 后判）
- 目录 ⇒ Rejected R5
- >26214400 ⇒ Rejected R6
- 不存在 ⇒ Missing（不是 Rejected）
- Windows `\\?\` 前缀的 attachments 路径 ⇒ Allowed（去前缀）

weixin 侧：
- conformance：`send` 带附件 ⇒ 假 Transport 收到 media payload（不是纯文本），断言 item_list 里有 image_item、client_id==message_id
- 幂等：同一 message_id 重投 ⇒ `send_message` 调用计数不涨
- CDN 失败 ⇒ `Fatal`/`Retryable`，不返回 Ok（不许静默当文本）
- 变异：media 分支换回文本 / 幂等 check 删 / CDN 失败吞掉 ⇒ 各自红在断言

## 闸门

fmt → clippy（mail/mail-weixin/ides/core, -D warnings, all-targets all-features）→ test 四 crate → 双向变异 → 提交 → 推 → PR Refs #1336 → CI watch。

## 留白（不声称）

- 真机（含 E 的包重打后 agent 发图给微信）留给用户
- §七.3 上游大小上限、§七.6 hd_size>0 未知
- 总单 F / blob 清理 / 转发=引用未做
