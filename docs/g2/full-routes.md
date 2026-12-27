# Windows G2 全量快照验收

使用 PowerShell 7.3 及以上和已获授权的离线快照。这个流程核对 Web Provider 的跨入口路由，不执行被分析项目代码，不启动 Java 或 Desktop。无完整快照时只跑 sample 并标明全量未测。

## 固定输入

- sample 使用 tests/fixtures/ruoyi 中的四个 JS/Vue 文件，预期 27 条调用。另见[双会话导航验收](ruoyi-provider-flow.md)。
- full 是历史混合验收根，包括 RuoYi-Vue3 子目录下的 69 个 JS、96 个 Vue 文件及根目录的一个 TS 对照文件。166 个文件、121 条调用（81 exact、40 inferred）属于这一固定快照。单独打开 RuoYi-Vue3 只有 165 个 Web 文件，不能套用混合快照结果。
- 确认根下所有匹配扩展名的文件都在授权范围内。探针递归读取普通 js、jsx、ts、tsx、vue 文件，跳过重解析点。使用只读、静止、无安装产物的原始签收副本。不要为凑数量添加文件、移除业务目录或把其他项目放入同一根。
- 准备已存在的私有缓存父目录，位于快照和仓库之外。每轮新建一个随机子目录。脚本不复用已有用户缓存，也不执行清理。完整输出只在本机留档，不上传缓存、URI 或原始路由。

## 可复跑步骤

在 Web 仓根目录运行。只有获得本机构建许可时才运行构建命令。已有同一提交的可信探针时可直接设置可执行文件路径。使用 PowerShell 进程环境变量 WEB_G2_ROOT 和 WEB_G2_CACHE_PARENT 指定已授权目录。

~~~powershell
git rev-parse HEAD
Get-Content docs/CORE_REVISION
cargo build --locked --offline -j1 --features persistent --example routes_probe
if ($LASTEXITCODE) { throw 'probe build failed' }
$probe = 'target/debug/examples/routes_probe.exe'
$cache = $env:WEB_G2_CACHE_PARENT
./scripts/verify-ruoyi.ps1 -Root tests/fixtures/ruoyi -Executable $probe -CacheParent $cache -Group sample
$records = @(./scripts/verify-ruoyi.ps1 -Root $env:WEB_G2_ROOT -Executable $probe -CacheParent $cache -Group full -Rounds 3)
if ($records.Count -ne 18) { throw 'incomplete run' }
$records
~~~

Release 需要同一提交、相同特性，构建加 --release，并使用 target/release/examples/routes_probe.exe。独立记录构建配置和每轮原始结果。CI 仅跑 sample 和独立生成的 602 调用分页反例。

## 判定和交接

1. 每轮串行启动六个独立探针进程。legacy、shared、manifest 分别覆盖旧宿主、共享保存文本和授权清单。cached 首次使用空目录写入，manifest-cached 在新进程按授权清单读取，cached-edit 再重开并在内存中更改一个 API 文件。每轮最后一次才允许更改持久化输入。
2. H1 每页 200 条，跟随游标直至结束。逐条检查身份并回读授权源。只排除已验证的请求 revision，逐项比较顺序、方法、路径、URI、方向、置信度、区间及其余字段。动态调用须有非空 Partial 原因。同一物理位置仅做基线一致性比较，仍需人工复查准确率。不要仅按摘要或总数判断。
3. 热查询不得增加解析。持久重开须有真实命中且零解析，单文件编辑只新增一次。任一条件失败即停止，记录失败的模式和轮次，不用暖结果替代冷值。
4. read_us、attach_us、cold_us、hot_us、update_us 分开记录。cold_us 是该进程第一次查询，只有空目录 cached 才是首次持久化。peak_working_set 是单探针进程峰值字节，含保存源和验收数据序列化。shared_peak_lease 是 Core 显式预算峰值。两者均不能代替 Desktop 进程树的增量测量。超出目标须报告实值，禁止删减输入或截断结果。
5. 另测真实 Desktop 时，核对相同授权范围下的首次图标、热查询、保存、撤权、导航目标和 Java 双向结果。记录 Desktop SHA、Core SHA、Web SHA、平台、资源和未验证项目。CLI、H1、stdio 的 23 正例和 2 负例由 tests/ruoyi.rs 的独立样本验证，不代表全量项目的人工正确率。
