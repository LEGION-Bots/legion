//! 设置 → 开源许可 的数据源（#1587）：读随包分发的 `THIRD-PARTY-NOTICES.md`。
//!
//! ## 这文件在哪
//!
//! | 场景 | 路径 | 谁负责把它放进去 |
//! |---|---|---|
//! | 打包后 | `<resource_dir>/licenses/THIRD-PARTY-NOTICES.md` | `tauri.conf.json` 的 `bundle.resources` 映射 |
//! | dev（`cargo tauri dev`） | 仓内 `docs/licenses/THIRD-PARTY-NOTICES.md` | 没有 —— dev 不拷 resource，只能退到源码树 |
//!
//! ⚠️ dev 兜底是**编译期路径**（`CARGO_MANIFEST_DIR` 往上三层）—— 只在
//!    `debug_assertions` 里拼。release 包里那条路径指向**构建机**，在构建机上
//!    万一真的还在，就会「包坏了却读到仓库那份」把缺失盖住。
//!
//! `resource_dir()` 只有壳能算（tauri 的概念）⇒ 候选路径在 `run()` 里算一次、
//! 塞进 `PlatformState`（跟 `skill_shelf` 的内置根**共用同一个** `resource_dir`）。
//!
//! ## 读不到要说出来
//!
//! 这页是合规相关的 —— 读不到时必须报错（带上去过哪儿），不能静默空串。
//! 找文件 / 失败文案拆成纯函数，单测不依赖真文件在不在。

use std::path::{Path, PathBuf};

/// `bundle.resources` 把清单映射到的相对路径（相对 `resource_dir`）。
///
/// ⚠️ 必须跟 `tauri.conf.json` 里 `bundle.resources` 的**目标值**一致 ——
/// 下面 `tests` 里有对账（一个值两处写 = 迟早漂）。
pub const PACKAGED_REL: &str = "licenses/THIRD-PARTY-NOTICES.md";

/// 真相源在仓库里的位置（相对仓库根）。
pub const REPO_REL: &str = "docs/licenses/THIRD-PARTY-NOTICES.md";

/// 打包后（`bundle.resources`）那份在哪。
pub fn packaged_path(resource_dir: &Path) -> PathBuf {
    resource_dir.join(PACKAGED_REL)
}

/// dev 兜底：仓内那份。
///
/// `CARGO_MANIFEST_DIR` = `crates/legion-webui/src-tauri`；往上三层是仓根
/// （用 `ancestors()` 而不是 `join("..")` —— 错误文案里的路径不带一堆 `..`）。
pub fn repo_path() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.ancestors().nth(3).unwrap_or(manifest);
    root.join(REPO_REL)
}

/// 候选路径 —— **顺序即优先级**：先随包那份（用户装到哪儿，它就在哪儿），
/// 后仓内那份（只对 dev 有意义，release 不拼）。
pub fn candidates(resource_dir: Option<&Path>) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(dir) = resource_dir {
        out.push(packaged_path(dir));
    }
    if cfg!(debug_assertions) {
        out.push(repo_path());
    }
    out
}

/// 第一个真实存在的候选（`is_file`，不是 `exists` —— 目录不算）。
pub fn pick(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

/// 找不到时的说明 —— **列出去过哪儿**，不要只说「读不到」。
pub fn missing_message(candidates: &[PathBuf]) -> String {
    let tried = candidates
        .iter()
        .map(|p| p.display().to_string())
        .collect::<Vec<_>>()
        .join("；");
    format!(
        "找不到第三方开源许可清单（{REPO_REL}）。找过：{tried}。\
         安装包可能不完整 —— 重装一次试试。"
    )
}

/// 「开源许可」清单：前端要的两样东西。
///
/// · `text` —— 整份 md 原文（1 MB）。前端只渲染**截取**的前一段（`$lib/licenses/excerpt`），
///   剩下的交给「查看更多」。
/// · `path` —— 真正读到的那份文件的**绝对路径**。前端拿它调 `openWithDefault`
///   （系统默认程序打开整份文件）。
///
/// ⚠️ 路径不靠前端拼：dev 那份在仓库里、打包那份在 resource_dir 里，只有 Rust 知道读到了哪份。
#[derive(serde::Serialize)]
pub struct NoticesDoc {
    pub path: String,
    pub text: String,
}

/// 读「开源许可」清单（1 MB 的 md 原文 + 它的路径）。
///
/// ⚠️ 找不到 / 读不开都返回 `Err(String)`（前端要显式报错，不能静默空白）。
#[tauri::command]
pub fn read_third_party_notices(
    state: tauri::State<'_, crate::PlatformState>,
) -> Result<NoticesDoc, String> {
    let path = pick(&state.license_candidates)
        .ok_or_else(|| missing_message(&state.license_candidates))?;
    let text =
        std::fs::read_to_string(&path).map_err(|e| format!("读不开 {}：{e}", path.display()))?;
    Ok(NoticesDoc {
        path: path.display().to_string(),
        text,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一次性临时目录（不引 tempfile —— 这里只要一个能建/能删的空目录）。
    fn temp_dir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("legion-license-cmd-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn packaged_path_is_resource_dir_plus_licenses_rel() {
        let p = packaged_path(Path::new("/res"));
        assert_eq!(
            p,
            Path::new("/res")
                .join("licenses")
                .join("THIRD-PARTY-NOTICES.md")
        );
    }

    #[test]
    fn repo_path_points_at_docs_licenses_from_repo_root() {
        let p = repo_path();
        assert!(p.ends_with(
            Path::new("docs")
                .join("licenses")
                .join("THIRD-PARTY-NOTICES.md")
        ));
        // ⚠️ 路径里不许带 `..`（`ancestors()` 取出来的才是干净的仓根）
        assert!(
            !p.to_string_lossy().contains(".."),
            "路径里还剩 `..`：{}",
            p.display()
        );
    }

    #[test]
    fn candidates_put_packaged_first_then_repo_fallback() {
        let res = Path::new("/res");
        let c = candidates(Some(res));
        assert_eq!(c[0], packaged_path(res));
        if cfg!(debug_assertions) {
            assert_eq!(c[1], repo_path());
            assert_eq!(c.len(), 2);
        } else {
            assert_eq!(c.len(), 1);
        }
    }

    #[test]
    fn candidates_without_resource_dir_still_has_dev_fallback() {
        let c = candidates(None);
        if cfg!(debug_assertions) {
            assert_eq!(c, vec![repo_path()]);
        } else {
            assert!(c.is_empty());
        }
    }

    #[test]
    fn pick_takes_the_first_existing_file() {
        let dir = temp_dir("pick");
        let first = dir.join("a.md");
        let second = dir.join("b.md");
        std::fs::write(&first, "A").unwrap();
        std::fs::write(&second, "B").unwrap();
        let got = pick(&[first.clone(), second.clone()]);
        assert_eq!(got, Some(first));
        // 第一个不存在 ⇒ 落到第二个
        let got = pick(&[dir.join("nope.md"), second.clone()]);
        assert_eq!(got, Some(second));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pick_ignores_directories() {
        let dir = temp_dir("pickdir");
        // 一个叫 THIRD-PARTY-NOTICES.md 的**目录**不算找到了
        let as_dir = dir.join("THIRD-PARTY-NOTICES.md");
        std::fs::create_dir_all(&as_dir).unwrap();
        assert_eq!(pick(&[as_dir]), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn pick_returns_none_and_message_lists_every_candidate() {
        let c = vec![
            PathBuf::from("/nowhere/a.md"),
            PathBuf::from("/elsewhere/b.md"),
        ];
        assert_eq!(pick(&c), None);
        let msg = missing_message(&c);
        assert!(msg.contains("/nowhere/a.md"), "文案里没列出第一条：{msg}");
        assert!(msg.contains("/elsewhere/b.md"), "文案里没列出第二条：{msg}");
        assert!(
            msg.contains("THIRD-PARTY-NOTICES.md"),
            "文案里没点名文件：{msg}"
        );
    }

    /// ⭐ 跨文件对账：`tauri.conf.json` 的 `bundle.resources` 映射必须把
    /// 真相源放到 `packaged_path()` 认的那个位置（`<resource_dir>/licenses/…`）。
    ///
    /// 不对账的话：映射写歪了 ⇒ 打包不报错、`packaged_path()` 也「没错」，
    /// 只是真机上永远找不到文件（dev 有兜底，问题要到安装包里才现形）。
    #[test]
    fn tauri_conf_maps_notices_to_packaged_path() {
        let conf: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json"))
            .expect("tauri.conf.json 不是合法 JSON");
        let resources = conf["bundle"]["resources"]
            .as_object()
            .expect("tauri.conf.json 缺 bundle.resources");
        let mut found = false;
        for (src, dest) in resources {
            if dest.as_str() == Some(PACKAGED_REL) {
                found = true;
                // 源路径相对 tauri.conf.json 所在目录（src-tauri/）解析 → 必须等于仓内真相源
                let abs = Path::new(env!("CARGO_MANIFEST_DIR")).join(src);
                assert!(
                    abs.ends_with(
                        Path::new("docs")
                            .join("licenses")
                            .join("THIRD-PARTY-NOTICES.md")
                    ),
                    "bundle.resources 里 `{src}` 指的不是 docs/licenses/THIRD-PARTY-NOTICES.md：{}",
                    abs.display()
                );
            }
        }
        assert!(
            found,
            "bundle.resources 里没有映射到 `{PACKAGED_REL}` 的条目"
        );
    }
}
