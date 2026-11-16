//! **真实的 digitego-cloud 联调探针**（issue #472）。
//!
//! 不是单测 —— 它**打真服务**，所以不能进 CI，只能手动跑。
//! 单测在 `src/dgc_account.rs` 里（用假 transport，不碰网络）。
//!
//! # 用法
//!
//! ```bash
//! # 1) 先发验证码（服务端会把它写进日志 / 或你从 DB 里拿）
//! DGC_BASE_URL=http://127.0.0.1:8100 \
//!   cargo run -p legion-ides --example dgc_probe -- send me@example.com
//!
//! # 2) 拿码登录 + 取 LLM 凭据
//! DGC_BASE_URL=http://127.0.0.1:8100 \
//!   cargo run -p legion-ides --example dgc_probe -- login me@example.com 123456
//!
//! # 3) 看当前登录态
//! cargo run -p legion-ides --example dgc_probe -- whoami
//!
//! # 4) 登出
//! cargo run -p legion-ides --example dgc_probe -- logout
//! ```
//!
//! ⚠️ 它会写真实 `~/.legion/session.toml`。想隔离就设 `LEGION_HOME`：
//!
//! ```bash
//! LEGION_HOME=/tmp/legion-dgc-probe cargo run ...
//! ```

use legion_core::credentials::CredentialSource;
use legion_ides::dgc_account::DgcAccount;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(String::as_str).unwrap_or("whoami");

    let Ok(acc) = DgcAccount::from_env() else {
        eprintln!(
            "❌ 没配 DGC_BASE_URL —— 这是**账户服务**地址，不是 IDES_BASE_URL（那是 LLM 网关）。"
        );
        std::process::exit(2);
    };

    // ⚠️ 统一成 `Result<String, String>` —— 两个错误类型（`DgcError` / `CredentialError`）
    //    在探针里没有区分价值，都是「打出来给人看」。
    let result: Result<String, String> = match cmd {
        "send" => {
            let Some(id) = args.get(1) else {
                eprintln!("用法: send <identifier>");
                std::process::exit(2);
            };
            // 探针默认走邮箱；要试短信加第三个参数 `sms`
            let channel = match args.get(2).map(String::as_str) {
                None | Some("email") => legion_ides::dgc_account::AuthChannel::Email,
                Some("sms") => legion_ides::dgc_account::AuthChannel::Sms,
                Some(other) => {
                    eprintln!("用法: send <identifier> [email|sms]（收到 {other}）");
                    std::process::exit(2);
                }
            };
            acc.request_code(id, channel)
                .map(|()| format!("✅ 验证码已通过 {} 发到 {id}", channel.as_str()))
                .map_err(|e| e.to_string())
        }
        "login" => {
            let (Some(id), Some(code)) = (args.get(1), args.get(2)) else {
                eprintln!("用法: login <identifier> <code>");
                std::process::exit(2);
            };
            acc.login(id, code)
                .map(|()| {
                    format!(
                        "✅ 登录成功：{}\n   session 落在：{}",
                        acc.signed_in_as().unwrap_or_default(),
                        acc.session_path().display()
                    )
                })
                .map_err(|e| e.to_string())
        }
        "whoami" => Ok(format!(
            "登录态：{}",
            acc.signed_in_as().unwrap_or_else(|| "（未登录）".into())
        )),
        "token" => acc
            .access_token()
            .map(|t| {
                // ⚠️ 只露头尾 —— 探针的输出会被贴进 issue。
                format!(
                    "✅ access_token: {}…{}",
                    &t[..12.min(t.len())],
                    &t[t.len().saturating_sub(6)..]
                )
            })
            .map_err(|e| e.to_string()),
        "llm" => acc
            .llm_credentials()
            .map(|c| {
                format!(
                    "✅ LLM 凭据\n   base_url: {}\n   api_key:  {:?}",
                    c.base_url,
                    // LlmCredentials 的 Debug 自带遮罩（legion-core 测过）
                    c
                )
            })
            .map_err(|e| e.to_string()),
        "logout" => acc
            .logout()
            .map(|()| "✅ 已登出".to_string())
            .map_err(|e| e.to_string()),
        "diag" => {
            // ⚠️ 前置：先申请过令牌，否则 /v1/llm/status 会回「尚未申请」
            let _ = acc.llm_credentials();
            let issue = acc.diagnose_llm_auth_401();
            Ok(format!("诊断结论：{issue:?}\n用户提示：{issue}"))
        }
        other => {
            eprintln!("未知子命令：{other}（send / login / whoami / token / llm / diag / logout）");
            std::process::exit(2);
        }
    };

    match result {
        Ok(msg) => println!("{msg}"),
        Err(e) => {
            eprintln!("❌ {e}");
            std::process::exit(1);
        }
    }
}
