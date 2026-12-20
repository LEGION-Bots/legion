//! 出站附件的路径安全边界（#1336 §六⑨）。
//!
//! ## 这道门凭什么存在
//!
//! `fs_tools.rs` 的 `FsScope` 注释自己写着「不是沙箱：绝对路径仍然能出去（刻意的）」。
//! 那是**本地动作** —— 字节进 agent 上下文、留在本机。**出站附件是另一类动作**：
//! 把字节交给外部人，数据离开这台机器。判据不能跟 read 共用一条。
//!
//! ## 顺序是结构性的，不是实现细节
//!
//! ```text
//! 1. canonicalize → 拿真实路径（软链接在这里被拆穿）
//! 2. 判「是否在免检根下」——用 canonicalize 之后的真实路径
//! 3. 都不中 → 走 R1..R6
//! ```
//!
//! 免检根判在黑名单之前，因为 `~/.legion/attachments/` 本身就在 `.legion`（点目录）下，
//! 不先短路就会被 R1 拒掉 —— 那正好是这个功能的唯一合法来源。
//!
//! 免检短路的是 **R1–R4（位置类规则）**，**不短路 R5 目录 / R6 大小**：
//! 免检只解决「这是我们的合法落盘位置」，不是「任意大小、任意类型都放行」。
//!
//! ⚠️ 免检与黑名单必须用**同一把尺**：都建在 canonicalize 之后。
//! 字面在免检根、真实指向 `.ssh` 的软链接，必须拒。

use std::path::{Component, Path, PathBuf};

/// 两条免检根（#1336 §六⑨）：我们自己的附件落盘根 + agent 自己的家。
///
/// 这两条**故意不能配**：配置错误会让「免检」变成万能放行。它们由装配层
/// 从 `Roots::detect()` 现算，调用方传进来。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboundRoots {
    pub attachments: PathBuf,
    pub agent_home: PathBuf,
}

/// 路径判定结果 —— 三种**下一步动作不同**的情形，不能合并成一个 `bool`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathVerdict {
    /// 可以发。带 canonicalize 后的真实路径（调用方读这个，不读字面）。
    Allowed { canonical: PathBuf },
    /// 命中黑名单。`rule` 是规则号（R1..R6），`hint` 说清怎么办。
    Rejected { rule: &'static str, hint: String },
    /// 路径根本不存在 / 读不出真实路径。**不是**安全拒绝 —— 下一步是「检查路径」，
    /// 不是「申请授权」。合并成一个会误导调用方（error-semantics：错误要指向该谁动手）。
    Missing { hint: String },
}

/// 我方出站大小上限：**25 MiB**。写死字面量，别写 `25_000_000`（那是 25 MB）。
/// 对**原始字节**量，不对 base64 / CDN 加密后的体积。
pub const MAX_OUTBOUND_BYTES: u64 = 25 * 1024 * 1024; // 26214400

/// `path` 是否落在 `root` 下。**两者都必须已经 canonicalize**（同一把尺）。
///
/// 关键点：Windows 的 `canonicalize` 会给路径加 `\\?\` 前缀。我们不手搓去前缀
/// （那会引入「同一个文件两个字符串」的错，#912 那次 `FsScope::resolve` 分叉就是这么来的），
/// 而是把**免检根也 canonicalize** —— 两边都带前缀，`starts_with` 自然匹配。
///
/// 用 `Path::starts_with`（按 Component 比，不是字符串包含），避免
/// `C:\home2` 被 `C:\home` 误命中。
fn is_under(path: &Path, root: &Path) -> bool {
    path.starts_with(root)
}

/// 把装配层传来的根也 canonicalize，跟待测路径用同一把尺。
/// 根不存在（装配异常）时退回原样 —— 那样最多是免检失效（更保守），不 fail-open。
fn canonical_root(root: &Path) -> PathBuf {
    std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf())
}

/// 查一个路径分量是否命中点目录（R1）：以 `.` 开头，且不是 `.` / `..`。
///
/// `.` / `..` 在 canonicalize 之后不会出现，但保险起见不当成点目录。
fn is_dot_component(c: &Component<'_>) -> bool {
    match c {
        Component::Normal(s) => {
            let t = s.to_string_lossy();
            t.starts_with('.') && t != "." && t != ".."
        }
        _ => false,
    }
}

fn component_eq_ignore_ascii(c: &Component<'_>, names: &[&str]) -> bool {
    match c {
        Component::Normal(s) => {
            let t = s.to_string_lossy();
            names.iter().any(|n| t.eq_ignore_ascii_case(n))
        }
        _ => false,
    }
}

/// 出站附件路径守卫。
///
/// `path` 是调用方（邮局层）从库里 blob_path 拼出的绝对路径；`size` 是**原始字节数**。
/// 返回 [`PathVerdict`]：Allowed 带真实路径，Rejected 带规则号，Missing 带路径问题。
pub fn guard_outbound_path(path: &Path, roots: &OutboundRoots, size: u64) -> PathVerdict {
    // ① canonicalize —— 软链接在这里被拆穿。失败当 Missing（不是安全拒绝）。
    let canonical = match std::fs::canonicalize(path) {
        Ok(p) => p,
        Err(e) => {
            return PathVerdict::Missing {
                hint: format!("路径不存在或读不出真实路径（{}）：{}", path.display(), e),
            }
        }
    };

    // ② 免检根，判在黑名单之前（否则 attachments 根因 .legion 被 R1 拒）。
    //    根也 canonicalize —— 跟待测路径同一把尺（都带 \\?\ 前缀或都不带）。
    //    只短路位置类 R1–R4；R5（目录）/ R6（大小）下面照判。
    let att_root = canonical_root(&roots.attachments);
    let home_root = canonical_root(&roots.agent_home);
    let exempt = is_under(&canonical, &att_root) || is_under(&canonical, &home_root);

    if !exempt {
        // ③ 黑名单 —— 按 canonical 之后的分量判，不是字符串包含。
        //    Windows 的 \\?\ 前缀是 Prefix 分量，不影响后面的 Normal 分量判定。
        let comps: Vec<Component<'_>> = canonical.components().collect();

        // R4 盘符根 / 家目录根本身。
        // Windows canonicalize 出 `\\?\C:\` ⇒ [Prefix(C:), RootDir]（2 个）；
        // Unix `/` ⇒ [RootDir]（1 个）。两种都算「根」。
        let is_fs_root = comps.len() == 1
            || (comps.len() == 2
                && matches!(comps.first(), Some(Component::Prefix(_)))
                && matches!(comps.get(1), Some(Component::RootDir)));
        if is_fs_root {
            return PathVerdict::Rejected {
                rule: "R4",
                hint: "这是一个根目录，不是文件；要发目录得先打包（本功能不做隐式打包）".into(),
            };
        }
        if canonical == home_root {
            return PathVerdict::Rejected {
                rule: "R4",
                hint: "家目录根本身不发；请指定具体文件".into(),
            };
        }

        // R1 点目录（那 114 个凭据目录一条规则全覆盖）
        if comps.iter().any(is_dot_component) {
            return PathVerdict::Rejected {
                rule: "R1",
                hint: "路径里有以 . 开头的目录（可能是凭据目录）—— 发它需要用户显式授权".into(),
            };
        }
        // R2 AppData（它不是点目录，按名字列最容易漏）
        if comps
            .iter()
            .any(|c| component_eq_ignore_ascii(c, &["AppData", "Application Data"]))
        {
            return PathVerdict::Rejected {
                rule: "R2",
                hint: "AppData 下全是 token / 配置 —— 发它需要用户显式授权".into(),
            };
        }
        // R3 系统目录
        if comps.iter().any(|c| {
            component_eq_ignore_ascii(
                c,
                &[
                    "Windows",
                    "Program Files",
                    "Program Files (x86)",
                    "ProgramData",
                ],
            )
        }) {
            return PathVerdict::Rejected {
                rule: "R3",
                hint: "系统目录里没有正当的可发文件 —— 发它需要用户显式授权".into(),
            };
        }
    }

    // R5 目录（canonicalize 成功但目标是目录）—— 免检也不豁免
    if canonical.is_dir() {
        return PathVerdict::Rejected {
            rule: "R5",
            hint: "这是一个目录；要发得先打包（本功能不做隐式打包）".into(),
        };
    }

    // R6 大小（原始字节）—— 免检也不豁免
    if size > MAX_OUTBOUND_BYTES {
        return PathVerdict::Rejected {
            rule: "R6",
            hint: format!(
                "文件 {size} 字节，超过出站上限 {MAX_OUTBOUND_BYTES} 字节（25 MiB）—— 换个更小的文件"
            ),
        };
    }

    PathVerdict::Allowed { canonical }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    static SEQ: AtomicU64 = AtomicU64::new(0);

    fn tmp_root(tag: &str) -> PathBuf {
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("lg-out-guard-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&p);
        fs::create_dir_all(&p).unwrap();
        p
    }

    fn roots(att: &Path, home: &Path) -> OutboundRoots {
        OutboundRoots {
            attachments: att.to_path_buf(),
            agent_home: home.to_path_buf(),
        }
    }

    #[test]
    fn attachment_under_exempt_root_is_allowed_even_with_dot_component() {
        let base = tmp_root("att");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let f = att.join("legion-mail-x.jpg");
        fs::write(&f, b"jpeg").unwrap();
        let r = roots(&att, &base.join("workspace"));
        assert_eq!(
            guard_outbound_path(&f, &r, 4),
            PathVerdict::Allowed {
                canonical: fs::canonicalize(&f).unwrap()
            }
        );
    }

    #[test]
    fn agent_home_file_without_dot_component_is_allowed() {
        let base = tmp_root("home");
        let home = base.join("workspace").join("xiaoyue");
        fs::create_dir_all(&home).unwrap();
        let f = home.join("report.txt");
        fs::write(&f, b"hello").unwrap();
        let r = roots(&base.join(".legion").join("attachments"), &home);
        assert!(matches!(
            guard_outbound_path(&f, &r, 5),
            PathVerdict::Allowed { .. }
        ));
    }

    #[cfg(unix)]
    #[test]
    fn dot_directory_component_is_rejected_r1() {
        let base = tmp_root("dot");
        let home = base.join("workspace").join("xiaoyue");
        // .ssh 在**用户根**、不在免检根 workspace/<id> 下（真实布局就是这样）。
        let ssh = base.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        let f = ssh.join("id_rsa");
        fs::write(&f, b"secret").unwrap();
        let r = roots(&base.join("attachments"), &home);
        assert_eq!(guard_outbound_path(&f, &r, 6).rule_label(), Some("R1"));
    }

    #[cfg(windows)]
    #[test]
    fn appdata_is_rejected_r2_even_though_not_a_dot_dir() {
        let base = tmp_root("appdata");
        let home = base.join("workspace").join("xiaoyue");
        // AppData 在**用户根**、不在免检根下（真实布局）。
        let appdata = base.join("AppData").join("Roaming");
        fs::create_dir_all(&appdata).unwrap();
        let f = appdata.join("token.json");
        fs::write(&f, b"tok").unwrap();
        let r = roots(&base.join("attachments"), &home);
        assert_eq!(guard_outbound_path(&f, &r, 3).rule_label(), Some("R2"));
    }

    #[cfg(windows)]
    #[test]
    fn symlink_that_looks_exempt_but_points_to_dot_dir_is_rejected_r1() {
        // 字面在 attachments 根下，真实指向 .ssh —— canonicalize 之后判，必须拒。
        let base = tmp_root("link");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let home = base.join("workspace").join("xiaoyue");
        // 真实目标在用户根的 .ssh（免检根之外）—— 软链接字面躺在免检根里，
        // canonicalize 必须把它拆穿，否则就是「字面在免检、真实在凭据目录」的洞。
        let ssh = base.join(".ssh");
        fs::create_dir_all(&ssh).unwrap();
        let secret = ssh.join("id_rsa");
        fs::write(&secret, b"secret").unwrap();
        let link = att.join("innocent.jpg");
        std::os::windows::fs::symlink_file(&secret, &link).unwrap();
        let r = roots(&att, &home);
        assert_eq!(guard_outbound_path(&link, &r, 6).rule_label(), Some("R1"));
    }

    #[test]
    fn directory_is_rejected_r5_even_under_exempt_root() {
        let base = tmp_root("dir");
        let att = base.join(".legion").join("attachments");
        let d = att.join("subdir");
        fs::create_dir_all(&d).unwrap();
        let r = roots(&att, &base.join("workspace"));
        assert_eq!(guard_outbound_path(&d, &r, 0).rule_label(), Some("R5"));
    }

    #[test]
    fn over_25_mib_is_rejected_r6_even_under_exempt_root() {
        let base = tmp_root("big");
        let att = base.join(".legion").join("attachments");
        fs::create_dir_all(&att).unwrap();
        let f = att.join("big.bin");
        fs::write(&f, b"x").unwrap();
        let r = roots(&att, &base.join("workspace"));
        // ⚠️ 用**字面量** 26214400，不引用 MAX_OUTBOUND_BYTES ——
        //    否则把常量改大时用例的 size 跟着涨，永远相等 ⇒ 变异打不红（同源假绿）。
        assert_eq!(
            guard_outbound_path(&f, &r, 26_214_401).rule_label(), // 25 MiB + 1
            Some("R6")
        );
        // 边界内允许（恰好 25 MiB 整）
        assert!(matches!(
            guard_outbound_path(&f, &r, 26_214_400),
            PathVerdict::Allowed { .. }
        ));
    }

    #[test]
    fn missing_path_is_missing_not_rejected() {
        let base = tmp_root("miss");
        let r = roots(&base.join("attachments"), &base.join("home"));
        let v = guard_outbound_path(&base.join("does-not-exist.bin"), &r, 0);
        assert!(matches!(v, PathVerdict::Missing { .. }), "实际：{v:?}");
    }

    impl PathVerdict {
        fn rule_label(&self) -> Option<&'static str> {
            match self {
                PathVerdict::Rejected { rule, .. } => Some(rule),
                _ => None,
            }
        }
    }
}
