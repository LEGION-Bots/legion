# #1678 blob 附件到期清理 — plan

基准：`71bcbadd`（main，#1676 之后）。分支 `feat/1678-blob-attach-sweep`，worktree `legion-wt-feat-1678-blob-sweep`。
子单 #1678，总单 #1336 §六⑧ D-a。

本 PR 做的是 **A + B + C1**；**C2（设置项 + IPC + UI + i18n）不在本 PR**（单子里写的就是拆开）。

## 落点

| 段 | 改哪 | 做了什么 |
|---|---|---|
| **A** | `crates/legion-mail/src/retention.rs` | blob（`storage='blob'`）**文件层**到期：按 `blob_path` 分组 `MAX(created_at) < cutoff` 且组内无 `queued` ⇒ 所有指向它的行 `storage='gone'` + `blob_path=NULL` + `gone_at=now` → **出事务才删文件**；另加孤儿回收（早于 cutoff 日、没人引用的 `legion-mail-*`） |
| **A** | `crates/legion-mail/src/schema.rs` | **v13**：`ALTER TABLE mail_attachment ADD COLUMN gone_at TEXT`（`SCHEMA_VERSION` 12 → 13） |
| **B** | `crates/legion-core/src/attachment_store.rs` | `prune_attachments` 从 `remove_dir_all` 改成**逐文件删、跳过 `legion-mail-*`**，删完空目录才收；新字段 `mail_blobs_skipped`；新增 `day_name_of(secs)`（给孤儿回收算 cutoff 日的本地日期名） |
| **C1** | `crates/legion-ides/src/mail_pump.rs` | `MAIL_ATTACH_KEEP_DAYS = 30`（编译期常量，**不读 env**）+ `production_pump_config()`：`attach_ttl_secs = Some(30*86400)`、`body_ttl_secs = None`、`blob_root = Roots::try_detect().attachments()`；`start_mail_pump()` 改成**一行委派** |
| **A / 读侧** | `crates/legion-ides/src/mail_tool.rs` | `render_attachment`：`gone` 一律**不吐 `blob_path`** + 给一句 `note`（「曾经有过，不是本来就没有」） |
| 文档 | `crates/legion-mail/src/retention.rs` 模块文档 | 五种行表里 blob 那行改写 + 新增「blob 附件：到期的是文件，不是信」一节 |

`RetentionConfig` 新字段 `blob_root: Option<PathBuf>`（**注入**，不在 sweeper 里 `Roots::try_detect()`）。
`Sweeper::set_attach_ttl_secs(&mut self, Option<i64>)`（给 C2 的「现读偏好」用；**只改 cfg，不动 `last_sweep_at`**）。

## 判据 → 用例

| # | 判据 | 用例 |
|---|---|---|
| 1 | 文件层、取最晚（共享 blob_path：老 `in` + 新 `out`） | `blob_到期按最晚那封信算_老信到期不删文件`（`crates/legion-mail/tests/retention.rs`） |
| 1 | 出站行也算活引用（方向不筛） | `blob_出站行也算活引用_方向不筛` |
| 2 | 到期：文件没了 + 所有行 `gone` / `blob_path IS NULL` / `gone_at` | `blob_到期_文件没了_所有指向它的行_gone_且清掉_blob_path` |
| 3 | 还有 `queued` ⇒ 整组不删 | `blob_还有_queued_的信就整组不删` |
| 4 | 根不存在 / 拿不到 ⇒ 跳过，一行不改（`blob_skipped_no_root`） | `根不存在或拿不到_这一轮跳过_blob_清扫_一行都不改` |
| 5 | `blob_path` 为 NULL 的脏数据不 panic、不误删 | `blob_行缺_blob_path_不_panic_也不误删` |
| 6 | prune 不许删 `legion-mail-*`（整目录删也红） | `prune_skips_mail_blobs_and_keeps_the_dir`（`legion-core` lib） |
| 7 | 删文件失败 ⇒ 行已 gone、无悬空路径；下轮孤儿回收收走 | `删文件失败_行已经_gone_不留悬空路径_下一轮孤儿回收收走` |
| 8 | `blob_path` 越界（`..`）⇒ 不删 + 报出来（`blob_paths_rejected`）；**行原样不动**（`storage` 仍 `blob` / `blob_path` 不清 / 不写 `gone_at`），下一轮还挑得到、还会报（李维斯 25852） | `blob_path_越界_不删_也不碰根外的文件` |
| 10 | 幂等 | `blob_扫两遍跟扫一遍一样` |
| 11 | 生产真的开着：`attach_ttl_secs == Some(30*86400)`、`body_ttl_secs == None`，且 `start_mail_pump` 一行委派 | `production_pump_config_opens_attach_ttl_only` + `start_mail_pump_delegates_to_the_production_config`（`mail_pump.rs`） |
| 12 | 读侧 `gone` 附件：**一律不吐 `blob_path`**（库里还留着也不吐）+ 一句 `note` | `inbox_renders_gone_attachment_without_blob_path_and_with_note`（`crates/legion-ides/tests/mail_tool.rs`） |
| — | `is_noop` 把「碰了一鼻子灰」也算进去（`files_failed` / `blob_paths_rejected` / `blob_skipped_no_root`）—— 不数它，泵里 `!is_noop()` 那条日志就不打印 = 每小时静默跳过 | `根不存在或拿不到_...`、`blob_path_越界_...` 里的 `!is_noop()` 断言 |
| — | 改 cfg 不动节流钟（= 别用重建 Sweeper 来现读） | `set_attach_ttl_secs_keeps_the_throttle_clock`（`retention.rs` lib） |

判据 **9（设置项：缺键 / `0` / 坏 JSON / 溢出钳位）不在本 PR** —— 它是 C2 的活。

## 变异（`tmp/mut_1678.py`，10/10 红在断言上，还原后复绿）

| 变异 | 打哪条 |
|---|---|
| `MAX(created_at)` → `MIN` | 判据 1（最晚那封信） |
| 去掉 `blob_path = NULL` | 判据 2 |
| 去掉 prune 的 `MAIL_BLOB_PREFIX` 跳过 | 判据 6 |
| 根不存在也当空根照样改行 | 判据 4 |
| `start_mail_pump` 换回 `PumpConfig::default()` | 判据 11（源码针，**针是拼出来的** —— `include_str!` 会连测试源码一起读） |
| `set_attach_ttl_secs` 里把 `last_sweep_at` 抹了 | 节流钟 |
| `queued` 保护去掉 | 判据 3 |
| 根拿不到时静默（不置 `blob_skipped_no_root`） | 判据 4 |
| 越界的 path 也进事务标 `gone`（李维斯 25852） | 判据 8（`blobs_gone` / 行状态 / `!is_noop` 三条同时红） |
| `is_noop` 只数「动到了几行」 | 判据 4 / 8 里的 `!is_noop()` |

另一条手验（不在脚本里）：把 `render_attachment` 的 `if at.storage == "gone"` 改成 `if false && …` ⇒ 判据 12 红在 `blob_path` 那条断言（脏数据那格）。

## 已知边界

- 删文件失败时**同轮孤儿回收会再试一次**（两次都计入 `files_failed`）。
- 孤儿回收的 cutoff 日是**本地时区**的 `day_name_of(now - ttl)`，跟 `day_dir_name` 同一个口径（目录名本来就是本地日期）。
- 根是 `blob_root` 注入的：`None` 时 `blob_skipped_no_root = true`（生产上 `Roots::try_detect()` 失败才会是这样）。
- 合入即开，但 `Sweeper` 的 cfg 是 `Pump::new` 时 clone 的 ⇒ **要重打包 + 重启**才真跑。
- **`sweep_blobs` 一轮只跑一批**（`LIMIT batch`，缺省 500 个 `blob_path` / 小时）；`burn()` 那个 `max_batches=20` 的循环 blob 段没跟。积压 > 500 时要多花几个钟头（不丢，下一轮接着烧）。
- **越界（被拒）的 `blob_path` 留在候选里、占名额**（不静默的代价）：每轮重挑、每次 `warn`。若这种脏数据多到填满 `batch`，会把后面的正常候选挤到下一轮；而且 `capped` 能被它们**单独点亮**（各计数全 0）⇒ 泵里那条 `info!` 已改成中性文案（“清扫了一轮，数字见字段”），不再写「烧到了」。
- **`prune_attachments` 碰到日期目录里的子目录**：记进 `failures`、收不掉（以前 `remove_dir_all` 会连带删）—— mail 不会造子目录，所以只在“根下别的东西”时才会遇到。
- `ATTACHMENTS`（inline 那条）现在也写 `gone_at`（`?2`）—— 跟 blob 一致；v13 之前的 gone 行 `gone_at` 为 NULL（历史不可考）。
