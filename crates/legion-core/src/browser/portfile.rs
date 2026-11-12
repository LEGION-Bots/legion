//! **CDP 端口的落盘与校验**（issue #420）。
//!
//! ## 为什么需要这个文件
//!
//! `legion_browser` 启动后，端口的全项目唯一出口是 `open` 的返回值 ——
//! 之后**没有任何查询入口**。于是想写脚本驱动自己浏览器的 agent 只能**猜**。
//!
//! ### 2026-11-12 的真实事故（t3 报的）
//!
//! ```text
//! ① t3 的截图脚本硬编码了 9334
//! ② t3 关掉自己的浏览器，端口空出来
//! ③ t2 起浏览器，find_free_port() 从 9333 往上扫，拿到了 9334
//! ④ t3 的脚本往 9334 发指令 ⇒ 连到了 **t2 的**浏览器，把它导航走了
//! ⑤ t3 再 open，为腾端口又把 t2 的浏览器顶掉一次
//! ```
//!
//! ⇒ **根本原因不是「硬编码」，是在一个「拿不到」的能力面前用了「猜」。**
//!
//! ## 所以这里做两件事
//!
//! | 件事 | 面向谁 |
//! |---|---|
//! | [`write_port_file`] / [`remove_port_file`] | **脚本**（shell / python，不想为拿一个数跑一趟 LLM） |
//! | [`verify`] | **脚本**（连之前先验，见下） |
//!
//! ## ⚠️⚠️ 光写端口号是不够的 —— 必须带指纹
//!
//! 端口会被**复用**。这就有个非常坏的形态：
//!
//! ```text
//! 文件说 9334 → 自己的浏览器死了 → 别人拿到 9334 → 脚本连上去是**通的**
//! ```
//!
//! 通，但对面不是自己的浏览器 ⇒ **比连不上更糟**（连不上会报错，连错了会安静地
//! 操作别人的窗口 —— 正是上面那起事故）。
//!
//! ⇒ 落盘的是 `端口 + 实例指纹`。指纹取 CDP `/json/version` 里的
//! `webSocketDebuggerUrl` 尾段 —— 那是个**每个浏览器实例唯一的 UUID**（实测）：
//!
//! ```text
//! ws://127.0.0.1:9337/devtools/browser/059e97c2-ae88-4a7b-ba45-05439a3c35c9
//!                                     └────────── 指纹 ──────────┘
//! ```
//!
//! ## ⚠️ 为什么一个全局的 `profile → port` 缓存**不做**
//!
//! 提过这个建议，否决了。三条理由（都在 #420 的评论里）：
//!
//! 1. **它的失效形态就是事故本身** —— 缓存说 t2→9334，t2 关了、t3 拿到 9334，
//!    缓存就**主动变错**，而且错得很危险（连得上，对面是别人）。
//! 2. **要自己一套清理** —— 进程会 `kill -9` / 崩 / 断电（这正是今天上午
//!    `browser::reclaim` 存在的理由），缓存文件继承同一个问题。
//! 3. **它唯一能开的能力就是干扰别人的浏览器** —— 没一件正当的事。
//!
//! ⇒ 端口文件**只写自己 profile 目录下**，天然隔离，不提供「找别人的」能力。

use std::path::Path;

/// 端口文件名（放在 profile 目录里）。
///
/// ⚠️ 以 `.` 开头？**不**。Chromium 会把 profile 目录当成它自己的地盘，
/// 但我们不往它管理的子目录里写；根下放一个普通文件是安全的
/// （实测：Chromium 不清理 root 下不认识的普通文件）。
const PORT_FILE: &str = "cdp-port";

/// 从 CDP 的 `webSocketDebuggerUrl` 里取出实例指纹。
///
/// ```text
/// ws://127.0.0.1:9337/devtools/browser/059e97c2-ae88-4a7b-ba45-05439a3c35c9
///                                       └── 返回这一段 ──┘
/// ```
///
/// 取不到（形状变了 / 空串）⇒ `None`（**不编一个**）。
pub fn browser_id_from_version_json(version_json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(version_json).ok()?;
    let url = v.get("webSocketDebuggerUrl")?.as_str()?;
    // 只取**最后一段**（`/json/version` 之外没有任何地方保证前面几段的样子）
    let id = url.rsplit('/').next()?.trim();
    // 一个空串不是指纹；太短的东西也不像 UUID（防「解析出一个垃圾但不报错」）
    (id.len() >= 8).then(|| id.to_string())
}

/// 读端口文件 → `(port, browser_id)`。
///
/// 文件不存在 / 读不动 / 格式不对 ⇒ `None`。
pub fn read_port_file(profile: &Path) -> Option<(u16, String)> {
    let text = std::fs::read_to_string(profile.join(PORT_FILE)).ok()?;
    let mut lines = text.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let id = lines.next()?.trim();
    (!id.is_empty()).then(|| (port, id.to_string()))
}

/// 写端口文件（`open` 成功后调）。
///
/// ## 为什么失败**不报错**，只打日志
///
/// 这个文件是给**脚本**的便利，不是浏览器能起来的前提。
/// 为了「写不了文件」把一次成功的 `open` 变成失败，是本末倒置。
/// （比如 profile 目录权限异常时写不进去 —— 浏览器照样在用。）
pub fn write_port_file(profile: &Path, port: u16, browser_id: &str, temp_profile: bool) {
    // ⚠️ **临时 profile 不写**：
    //    ① 那个目录用完就删（`temp_profile` ⇒ `close` 时 remove_dir_all）
    //    ② 它没有「我这台机器上的那个固定 profile」这层身份，
    //       脚本也无从知道该去哪个随机目录读 —— 写了也没人用得上。
    if temp_profile {
        return;
    }
    let path = profile.join(PORT_FILE);
    if let Err(e) = std::fs::write(&path, format!("{port}\n{browser_id}\n")) {
        eprintln!(
            "[browser] ⚠️ 写不了端口文件 {}（{e}）—— 不影响浏览器使用，但脚本拿不到端口",
            path.display()
        );
    }
}

/// 删端口文件（`close` 时调）。
///
/// ⚠️ **不存在的文件不算错** —— `close` 是幂等的，这条路会被走多次。
pub fn remove_port_file(profile: &Path, temp_profile: bool) {
    if temp_profile {
        return;
    }
    let path = profile.join(PORT_FILE);
    match std::fs::remove_file(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => eprintln!("[browser] ⚠️ 删不掉端口文件 {}（{e}）", path.display()),
    }
}

/// 注入环境变量名 —— `open` 成功后会把端口放进这个变量。
pub const ENV_CDP_PORT: &str = "LEGION_BROWSER_CDP_PORT";

#[cfg(test)]
mod tests {
    use super::*;

    fn tmpdir(tag: &str) -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("legion-portfile-{}-{tag}", std::process::id(),));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).expect("建临时目录");
        p
    }

    /// ⭐ 真数据：这是 2026-11-12 从本机真 Edge 上抓的（不是编的）。
    #[test]
    fn 从真_json_version_里取得出指纹() {
        let real = r#"{"Browser":"Edg/157.0.4341.46","Protocol-Version":"1.3",
            "webSocketDebuggerUrl":"ws://127.0.0.1:9337/devtools/browser/059e97c2-ae88-4a7b-ba45-05439a3c35c9"}"#;
        assert_eq!(
            browser_id_from_version_json(real).as_deref(),
            Some("059e97c2-ae88-4a7b-ba45-05439a3c35c9")
        );
    }

    /// ⭐ **不许编**：拿不到就 `None`，不能返回一个假的指纹。
    #[test]
    fn 形状不对时返回_none_而不是编一个() {
        // 没有 webSocketDebuggerUrl
        assert_eq!(browser_id_from_version_json(r#"{"Browser":"x"}"#), None);
        // 不是 JSON
        assert_eq!(browser_id_from_version_json("not json"), None);
        // 空串 / 太短（防「解析出垃圾但不报错」）
        assert_eq!(
            browser_id_from_version_json(r#"{"webSocketDebuggerUrl":"ws://h/d/abc"}"#),
            None
        );
        assert_eq!(
            browser_id_from_version_json(r#"{"webSocketDebuggerUrl":""}"#),
            None
        );
    }

    #[test]
    fn 写进去读得回来() {
        let d = tmpdir("rw");
        write_port_file(&d, 9337, "abc-123-def", false);
        assert_eq!(read_port_file(&d), Some((9337, "abc-123-def".to_string())));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// ⚠️ 临时 profile **不写** —— 那个目录用完就删，写了也没人读得到。
    #[test]
    fn 临时_profile_不写文件() {
        let d = tmpdir("temp");
        write_port_file(&d, 9337, "abc-123-def", true);
        assert_eq!(read_port_file(&d), None, "临时 profile 不该落文件");
        assert!(!d.join(PORT_FILE).exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 删两次不算错（`close` 是幂等的，这条路会走多次）。
    #[test]
    fn 删不存在的文件不报错也不崩() {
        let d = tmpdir("rm-twice");
        remove_port_file(&d, false);
        write_port_file(&d, 9337, "abc-123-def", false);
        remove_port_file(&d, false);
        assert_eq!(read_port_file(&d), None, "删过之后就读不到了");
        remove_port_file(&d, false); // 第二次
        let _ = std::fs::remove_dir_all(&d);
    }

    /// 文件内容被搞坏 ⇒ `None`，不 panic。
    #[test]
    fn 文件内容坏了返回_none() {
        let d = tmpdir("garbage");
        std::fs::write(d.join(PORT_FILE), "这不是端口\n也没有指纹\n").unwrap();
        assert_eq!(read_port_file(&d), None);
        std::fs::write(d.join(PORT_FILE), "9337\n").unwrap(); // 只有端口没指纹
        assert_eq!(read_port_file(&d), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
