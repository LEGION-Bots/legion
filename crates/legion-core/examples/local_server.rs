//! 本地 HTTP server 的**真实验证**（本机跑）。
//!
//! ```bash
//! cargo run -q -p legion-core --example local_server -- /tmp/a.pdf
//! ```
//!
//! 它会：起 server → 打印带 token 的 URL → 用 **curl 打一遍每个端点** →
//! 顺带验证 token / Host 两道闸真的在挡。

use legion_core::local_server::{AssetSource, Server, ServerOptions};

fn main() {
    let target = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "/tmp/docviewer-test.pdf".to_string());

    // `--vite`：页面交给 vite（1420）供 —— 只有这种模式能验**真 viewer**。
    let use_vite = std::env::args().any(|a| a == "--vite");

    println!("=== 1. 起 server ===");
    let srv = match Server::start(ServerOptions {
        assets: if use_vite {
            AssetSource::Vite {
                origin: "http://localhost:1420".to_string(),
            }
        } else {
            // 内嵌模式但给一个假 resolver —— 只验证路由，不验证 tauri。
            AssetSource::Embedded(std::sync::Arc::new(|path: &str| {
                if path == "/index.html" {
                    Some((
                        b"<!doctype html><title>legion</title><h1>fake index</h1>".to_vec(),
                        "text/html; charset=utf-8".to_string(),
                    ))
                } else {
                    None
                }
            }))
        },
        // 探针不起真 LLM 上游 ⇒ `/v1/*` 会 503（这是预期）
        llm: None,
    }) {
        Ok(s) => s,
        Err(e) => {
            println!("❌ 起不来：{e}");
            std::process::exit(1);
        }
    };
    println!("  ✅ 端口 {}", srv.port);
    println!("  token = {}", srv.token);
    println!("  URL   = {}", srv.url_for(&target));

    let base = srv.base_url();
    let tok = &srv.token;

    println!("\n=== 2. 各端点 ===");
    for (label, path) in [
        (
            "viewer 页面",
            format!("/doc?file={}&token={}", enc(&target), tok),
        ),
        (
            "docMeta",
            format!("/api/docMeta?file={}&token={}", enc(&target), tok),
        ),
        (
            "docBytes",
            format!("/api/docBytes?file={}&token={}", enc(&target), tok),
        ),
    ] {
        let (code, len, ctype) = curl(&format!("{base}{path}"));
        println!("  {label:12} → {code}  {len} bytes  {ctype}");
    }

    println!("\n=== 3. 安全闸（这些**必须**被挡）===");
    let cases = [
        (
            "无 token",
            format!("{base}/api/docMeta?file={}", enc(&target)),
        ),
        (
            "错 token",
            format!("{base}/api/docMeta?file={}&token=wrong", enc(&target)),
        ),
        (
            "错 Host（DNS rebinding）",
            format!("{base}/api/docMeta?file={}&token={}", enc(&target), tok),
        ),
    ];
    for (i, (label, url)) in cases.iter().enumerate() {
        let extra = if i == 2 {
            vec!["-H", "Host: evil.example.com"]
        } else {
            vec![]
        };
        let (code, _, _) = curl_with(url, &extra);
        let expect = if i == 2 { "400" } else { "401" };
        let mark = if code == expect { "✅" } else { "❌" };
        println!("  {mark} {label:26} → {code}（期望 {expect}）");
    }

    println!("\n=== 4. Referrer-Policy（防 token 经 Referer 漏出去）===");
    let hdrs = curl_headers(&format!(
        "{base}/api/docMeta?file={}&token={}",
        enc(&target),
        tok
    ));
    for want in [
        "Referrer-Policy: no-referrer",
        "X-Frame-Options: DENY",
        "Cache-Control: no-store",
    ] {
        let ok = hdrs.to_lowercase().contains(&want.to_lowercase());
        println!("  {} {want}", if ok { "✅" } else { "❌" });
    }

    // `--hold`：不退出，让人/浏览器去连（手验 viewer 用）
    if std::env::args().any(|a| a == "--hold") {
        println!("\n=== 6. 保持运行（Ctrl-C 结束）===");
        println!("  在浏览器打开：{}", srv.url_for(&target));
        loop {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }

    println!("\n=== 5. 停掉 ===");
    srv.stop();
    println!("  ✅ stopped");
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn curl(url: &str) -> (String, usize, String) {
    let out = std::process::Command::new("curl")
        .args([
            "-s",
            "-o",
            "/tmp/ls-body",
            "-w",
            "%{http_code}|%{size_download}|%{content_type}",
            url,
        ])
        .output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            let mut parts = s.split('|');
            (
                parts.next().unwrap_or("?").to_string(),
                parts.next().unwrap_or("0").parse().unwrap_or(0),
                parts.next().unwrap_or("?").to_string(),
            )
        }
        Err(_) => ("err".into(), 0, "?".into()),
    }
}

fn curl_with(url: &str, extra: &[&str]) -> (String, usize, String) {
    let mut args = vec![
        "-s",
        "-o",
        "/tmp/ls-body2",
        "-w",
        "%{http_code}|%{size_download}|%{content_type}",
    ];
    args.extend_from_slice(extra);
    args.push(url);
    let out = std::process::Command::new("curl").args(&args).output();
    match out {
        Ok(o) => {
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            let mut parts = s.split('|');
            (
                parts.next().unwrap_or("?").to_string(),
                parts.next().unwrap_or("0").parse().unwrap_or(0),
                parts.next().unwrap_or("?").to_string(),
            )
        }
        Err(_) => ("err".into(), 0, "?".into()),
    }
}

fn curl_headers(url: &str) -> String {
    let out = std::process::Command::new("curl")
        .args(["-s", "-D", "-", "-o", "/dev/null", url])
        .output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).to_string())
        .unwrap_or_default()
}
