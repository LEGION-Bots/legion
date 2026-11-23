//! **本地 dgc 联调探针**（#867）—— 用**真的** `LegionDataproTool` 打本地 dgc。
//!
//! 跟 `verify-dgc.sh`（curl 打 dgc）的分工：
//!
//! | 验什么 | 谁验 |
//! |---|---|
//! | **dgc 侧的契约**（状态码 / 字段名 / 限流） | `verify-dgc.sh`（curl，不经过我的代码） |
//! | **我这侧的解析 + 落盘 + 索引** | 本探针（真 `Tool::call`） |
//!
//! ⚠️ 两个都要，别只做后者 —— 只用本探针时，dgc 的错会被我的 `explain()`
//! 翻成「人话」，从而掩盖「其实是契约对不上」。反过来只用 curl 则验不到我的代码。
//!
//! # 用法
//!
//! ```bash
//! # 先起本地 dgc（见 run-dgc.sh / run-dgc.ps1），再：
//! export LEGION_DATAPRO_SESSION=/path/to/session.toml     # refresh_token + identifier
//! export LEGION_DATAPRO_DATA_ROOT=/path/to/data          # 落盘根（会建 datapro/ 子目录）
//! export LEGION_DATAPRO_BASE_URL=http://127.0.0.1:8094   # 默认这个
//! cargo run -p legion-ides --example datapro_probe -- '{"query":"贵州茅台 注册资本"}'
//! ```
//!
//! ⚠️ **它会真打一次上游**（如果 dgc 配了 key）—— 一次 0.024 元 / 1 积分。
//! 跑之前想清楚你要验什么。
//!
//! ⚠️ 不进 CI：examples 虽然会被编译，但**没人跑它**（没有 `#[test]`）。
//! 它存在的理由是「下次还要联调时，步骤不用重写」。
use std::sync::Arc;

use ides_core::tool::Tool;

use legion_ides::datapro_tool::{DataproRuntime, LegionDataproTool};
use legion_ides::dgc_account::{DgcAccount, DgcTransport, UreqTransport};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = std::env::args()
        .nth(1)
        .unwrap_or_else(|| r#"{"query":"贵州茅台 注册资本"}"#.to_string());

    let session = std::env::var("LEGION_DATAPRO_SESSION")
        .expect("要 LEGION_DATAPRO_SESSION（session.toml 路径，含 refresh_token + identifier）");
    let data_root =
        std::env::var("LEGION_DATAPRO_DATA_ROOT").expect("要 LEGION_DATAPRO_DATA_ROOT（落盘根）");
    let base_url = std::env::var("LEGION_DATAPRO_BASE_URL")
        .unwrap_or_else(|_| "http://127.0.0.1:8094".to_string());

    // ⚠️ 用 `with_transport` 而不是 `from_env`：后者的 session 路径来自
    //    `Roots::detect()`（真实 `~/.legion`）—— 探针绝不能碰那个。
    let transport: Arc<dyn DgcTransport> = Arc::new(UreqTransport);
    let account = Arc::new(DgcAccount::with_transport(
        base_url.clone(),
        transport,
        &session,
    ));

    let rt = Arc::new(DataproRuntime::new(&data_root, Some("cet867".into())));
    let tool = LegionDataproTool::with_account(rt, account);

    eprintln!("[probe] base_url={base_url}");
    eprintln!("[probe] data_root={data_root}");
    eprintln!("[probe] args={args}");

    let out = tool.call(&args).await?;

    // 原样打印 —— 别在这里「美化」，联调要看到 agent 真正会拿到什么
    println!("{out}");
    Ok(())
}
