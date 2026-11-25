<#
.SYNOPSIS
    检查 `cargo test` 的日志：有没有 test binary「开了没结」。

.DESCRIPTION
    治 #788：CI 上偶发「进程跑到一半被外部杀掉」——
    打了 `running N tests`，但永远走不到 `test result:`。
    那种红看起来跟「代码坏了」一模一样，谁撞上都得先翻自己的 diff。

    这个脚本把「静默消失」变成**能指认**的红：缺了几个、缺的是哪个 target。

.PARAMETER LogPath
    cargo test 的完整输出（stdout+stderr）落成的文件。

.EXAMPLE
    # 真实用法见 .gitea/workflows/windows.yaml 的「cargo test」步骤。
    # 三个 shell 层的坑都在那里写了原因，这里只重复要点：
    #   1) 落盘用 cmd 的 `>`（PowerShell 的 `*>` 会把 stderr 包成 ErrorRecord，还变 UTF-16）
    #   2) [Console]::SetOut 到 UTF-8（PS 5.1 默认 gb2312 出站，act 按 UTF-8 解日志 ⇒ 中文全乱）
    #   3) 回放用 Get-Content -Encoding UTF8（落盘是 UTF-8 无 BOM）
    $__enc = New-Object System.Text.UTF8Encoding($false)
    $__out = New-Object System.IO.StreamWriter([Console]::OpenStandardOutput(), $__enc)
    $__out.AutoFlush = $true
    [Console]::SetOut($__out)

    $logPath = 'cargo-test.log'
    cmd /c "cargo test --workspace > `"$logPath`" 2>&1"
    $cargoExit = $LASTEXITCODE

    Get-Content -LiteralPath $logPath -Encoding UTF8
    & scripts/check-cargo-test-log.ps1 -LogPath $logPath
    $gateExit = $LASTEXITCODE

    if ($gateExit -ne 0) { exit $gateExit }
    if ($cargoExit -ne 0) { exit $cargoExit }

.NOTES
    判据是「配对」，不是「数够多少个」——
    后者要钉一个会随仓库长大的数字（见 #971：`files >= 30` 那种阈值漏扫一整个 crate 都不红）。

    真机验证（2026-11-25，**在真的 PowerShell 5.1 上跑**，不是 pwsh 7 ——
    两边行为不同，5.1 默认 Console.OutputEncoding 是 gb2312）：

      | #  | 日志                      | 来源            | 开跑 | result | 期望 | 实测 |
      |----|---------------------------|-----------------|------|--------|------|------|
      | 1  | job 14305                 | 真·main success | 62   | 62     | 绿   | 绿   |
      | 2  | job 12806                 | 真·#788 样本 A  | 33   | 32     | 红   | 红   |
      | 3  | job 12808                 | 真·#788 样本 B  | 1    | 0      | 红   | 红   |
      | 4  | probe 正常                | 构造            | 3    | 3      | 绿   | 绿   |
      | 5  | probe 进程 abort          | 构造            | 3    | 2      | 红   | 红   |
      | 6  | job 14305 删 1 条 result  | 变异            | 62   | 61     | 红   | 红   |
      | 7  | job 12806 补 1 条 result  | 变异            | 33   | 33     | 绿   | 绿   |
      | 8  | 只有编译错误              | 构造            | 0    | 0      | 绿   | 绿   |
      | 9  | 测试打印假框架行          | 构造            | 3    | 3      | 绿   | 绿   |
      | 10 | --nocapture 污染          | 构造            | 1    | 1      | 绿   | 绿   |
      | 11 | PS 5.1 用 *> 落盘的日志   | 构造            | 2    | 2      | 绿   | 绿   |

    ⚠️ 第 6 例暴露了一个边界：「缺的是哪个 target」是**推**的，前提是失败发生在
    尾部（CI 用 fail-fast）。删中间那条 result 时，数量判定对（红）但指认会
    指向最后一个。加 `--no-fail-fast` 或 cargo 改成并行后这层会失准，
    **但数量判定仍然硬，不会假绿**。

    两个信号源都是**框架自己**打的，测试代码打不出来：
      · `     Running <target> (<path>)`  ← cargo 打的，在测试进程启动**之前**
      · `   Doc-tests <name>`             ← cargo 打的，doc-test 块的开头
      · `test result: <status>. N passed; ...` ← libtest 打的，完整格式
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$LogPath
)

if (-not (Test-Path -LiteralPath $LogPath)) {
    Write-Output "::error::找不到 cargo test 日志：$LogPath —— 判据没东西可看，这本身就是问题。"
    exit 2
}

# act 的 job log 每行都带 ISO 时间戳前缀；本地直跑则没有。两种都要能吃。
$lines = Get-Content -LiteralPath $LogPath |
    ForEach-Object { $_ -replace '^\d{4}-\d{2}-\d{2}T[\d:.]+Z ?', '' }

# ── 「开跑」信号：cargo 打的两种块头 ─────────────────────────────────
# ⚠️ 捕获整段 target 描述（到 ` (` 为止）—— `Running unittests src\lib.rs (...)` 截短了
#    只剩 `unittests`，报错时就指不到是哪个。
# ⚠️ `Doc-tests` 一定要算 —— 它只有 result 没有 `Running` 行，
#    漏了它会让每一个跑过 doc-test 的 job 都假红（实测 job 14305：60 + 2 = 62）。
$runRe = '^\s+Running (?<t>.+?) \(|\s+Doc-tests (?<t>.+?)\s*$'

# ── 「收尾」信号：libtest 的完整格式 ─────────────────────────────────
# 用完整格式而不是 `^test result: ` —— 后者会被测试自己 print 的文字冒充。
# 实测：本仓三份真日志里两者数字一致（差 0），但完整格式对未来更稳。
$resRe = '^test result: (ok|FAILED)\. \d+ passed; \d+ failed; \d+ ignored; \d+ measured; \d+ filtered out; finished in '

$started = [System.Collections.Generic.List[string]]::new()
foreach ($l in $lines) {
    $m = [regex]::Match($l, $runRe)
    if ($m.Success) { $started.Add($m.Groups['t'].Value) }
}

$resultCount = @($lines | Where-Object { $_ -match $resRe }).Count
$startedCount = $started.Count

Write-Output "cargo test 日志判据（#788）"
Write-Output "  日志            : $LogPath"
Write-Output "  开跑的目标      : $startedCount"
Write-Output "  有 test result  : $resultCount"

# ── 边界：一个都没开跑 ⇒ 这条判据管不着 ──────────────────────────────
# 编译失败 / 路径错 / workspace 空的，cargo 会有别的信号（exit code、error:）指着，
# 那时这里报「配对不上」只会制造噪声。**只在真有块开跑时才要求收尾。**
if ($startedCount -eq 0) {
    Write-Output '  ⇒ 没有任何 test target 开跑过；配对判据不适用（交给 cargo 的 exit code）。'
    exit 0
}

if ($startedCount -eq $resultCount) {
    Write-Output "  ⇒ 配对一致（$startedCount / $resultCount）。"
    exit 0
}

# ── 配对不上：指认到底缺谁 ──────────────────────────────────────────
#
# 分两层，强弱不同：
#
#   ① **数量判定是硬的** —— 开跑数 != result 数，就一定有一个 binary 没走完。
#      这一层不依赖任何顺序假设。
#
#   ② **「缺的是哪个」是推的，依赖一个前提：失败发生在尾部**。
#      理由：CI 用的是 `cargo test --workspace`（**fail-fast**，第一个失败的 target 就停），
#      所以后面的 target 根本不会开跑 ⇒ 开跑序列的末尾就是断点。
#      实测 job 12806：33 个开跑、32 个 result，第 33 个正是 `tests\fs_tools.rs`，
#      与 issue 里记的死掉的那个 binary 对得上。
#
#      ⚠️ 两个前提下 ② 会失准（但 ① 仍然成立，不会假绿）：
#        · 将来有人加 `--no-fail-fast`（中间死了还继续跑后面的）
#        · cargo 改成并行跑多个 binary（顺序不再是「一个一个来」）
#      那种情况下这几行会变成「候选名单」而不是「就是它」，请以 ① 的结论为准。
#
#   自测：把一份绿日志的第 1 条 result 删掉 ⇒ ① 报红（对），② 会指向最后一个（错），
#         因为那是「中间断」而不是「尾部断」—— 正是上面说的失准场景。
$unfinished = @($started[$resultCount..($startedCount - 1)])

Write-Output ""
Write-Output "::error::有 $($startedCount - $resultCount) 个 test binary 开了没结 —— 大概率是进程被外部杀掉，不是你的代码坏了。"
Write-Output ""
Write-Output '为什么这算失败而不是「测试偶发」：'
Write-Output '  一条 100% 正确的代码被说成坏的，下一个撞上的人会去做错误的归因。'
# ⚠️ 这句必须用单引号：反引号在 PowerShell 双引号串里是转义符，会把 `failures:` 吃成 f…failures:。
Write-Output '  这跟断言失败**不是一回事**：断言失败会打印失败名和 `failures:` 段，这个没有。'
Write-Output ""
Write-Output "开跑过 $startedCount 个 target，只收到 $resultCount 个 test result。"
Write-Output "按执行顺序，从第 $($resultCount + 1) 个开始没走完的就是："
$unfinished | ForEach-Object { Write-Output "  · $_" }
Write-Output ""
Write-Output '排查方向（#788 已排掉的一批，别再翻）：'
Write-Output '  · 不是断言失败（没有 failures: 段）'
Write-Output '  · 不是磁盘满（报的是 exit code，不是 os error 112）'
Write-Output '  · 不是这次 diff（失败那两次里，新加的测试自己都打印了 ok）'
Write-Output '  · 已知嫌疑：Windows Job Object 互踩 / act_runner 杀进程树'
exit 1
