# Hyper LSP 并行协作手册

## 1. 协作仓库

- [Hok1/hyper-lsp-core](https://github.com/Hok1/hyper-lsp-core) · 共享运行时与协议
- [Hok1/hyper-java-lsp](https://github.com/Hok1/hyper-java-lsp) · Java 代码导航
- [Hok1/hyper-web-lsp](https://github.com/Hok1/hyper-web-lsp) · 前端代码导航
- [Hok1/hyper-rust-lsp](https://github.com/Hok1/hyper-rust-lsp) · Rust 代码导航
- [AAW Desktop](https://github.com/pi-ixel/Awesome-Agent-Workflow/tree/main/desktop) · 客户端集成与全局资源验收

## 2. 版本基线

H1 尚未冻结，开发可先使用 [契约](contract.md) 和 [示例](fixtures.json)。核心与三个语言仓独立版本，统一 MIT。

## 3. 哪些代码放在哪里

|职责|唯一决策者|协作边界|
|---|---|---|
|用户选择的项目、会话、Worktree、SSH、权限与 UI|Desktop|决定可访问范围，传入隔离上下文。外部依赖只允许显式导航读取|
|变更来源|宿主|AAW 复用 Rust 文件监听，独立模式由 Core 适配客户端通知或本地监听。每个根只启用一条磁盘事件流|
|文档版本、覆盖层、调度、缓存、查询取消、SQLite 迁移|Core|语言仓通过接口读写逻辑记录，不能直接写共享数据库。Desktop 不解释语言表|
|文件名、全文、操作、最近历史与混合排序|Desktop|复用现有搜索。Core 只提供符号召回、可复用评分、分页和取消|
|语法树、类型推断、工程和框架语义|对应语言仓|解析器、测试工程随语言仓交付。Core 不出现 Spring、Vue、Cargo 等业务规则|
|HTTP 双向导航|Desktop 汇合，Java/Web 分别生产|Java 输出定义，Web 输出调用。两者通过 H1 交换事实，不跨仓调用|
|资源上限|Desktop 决定全局额度，Core 执行调度|独立运行使用默认限额。多个库不能各自再分配 100 MB|
|标准 LSP、CLI 输出、错误映射|Core 提供适配，语言仓绑定入口|AAW 默认直接引用 Rust 库，外部 LSP 可选且不能绕过预算|

依赖方向固定为 Desktop → 语言库与 Core，语言库 → Core。公共核心可单独编译和测试。禁止反向引用 Desktop、语言仓互相依赖、复制公共类型长期分叉或跨仓共享可写 node_modules、target 和数据库。

## 4. 并行顺序与交接

1. **今天即可并行。** Core 实现下页接口；Desktop 读 fixtures.json 模拟结果；各语言独立做解析器和本语言夹具，先返回本地数据。接口尚未冻结期间将适配集中在一个文件，不发布临时协议。
2. **G0 接口冻结。** Core 提交精确 SHA、crate 版本、H1 样例、最小调用程序和测试命令。其余四方在各自 CI 编译同一提交并报告结果。可并行开发的工作不等待 G0，正式集成等待 G0。
3. **G1 Java 纵向联调。** Core + Java + Desktop 跑通真实项目从输入搜索到跳转返回，再测 100 MB。Web、Rust 并行输出库、stdio 和 CLI 的一致性证据。
4. **G2 第二语言与跨语言。** Java、Web 各自导出样例，Desktop 按工作区合并匹配。对相同 URL 的不同方法、不同根、动态路径做负例。Rust 接入同一套资源调度。
5. **G3 发布候选。** 宿主锁定所有提交，复跑真实原生压力、安装包、离线与 UI 门禁。未达标的能力不宣称就绪。先发 Core，再各语言，最后 AAW 锁定通过验证的版本。

**冲突处理。** 公共接口变更先向 Core 提出，附最小失败样例、影响仓、兼容策略及迁移顺序。Core 先增加兼容读取和测试，消费者迁移后再移除旧接口。新字段默认可选；未知能力按不支持处理。首个稳定版前的破坏性变化也必须升级不兼容版本并明确迁移。未经共同确认不放宽内存、精度或范围限制。

## 5. 每位 Agent 的交付回执

每次交接复制下面的模板。Desktop 维护本次联调实际版本矩阵，不能只写“最新版本”。

~~~text
仓库 / branch / commit SHA / crate 版本 / H1 版本
依赖 Core SHA / Cargo.lock 状态 / 已启用 features
已支持能力、已知缺口、降级行为
单测、契约、CLI、stdio、离线测试命令与结果
测试工程 SHA / 平台 / 冷热索引耗时 / P95 / 峰值 MB / 产物字节
供其他 Agent 复用的夹具路径、请求与期望输出
依赖或阻塞项 / 需要谁做什么 / 变更是否兼容
~~~

本次划分沿用已确认的产品范围。H1 字段、命令拼写、实现顺序与夹具是建议的首版协作约定，由 Core 在 G0 完成编译验证。

## Web 独立开发交付回执 · Windows x64

- 仓库 Hok1/hyper-web-lsp，main，代码与夹具 `fc52a672bb4c1d04c7a38756766671971a4968e5`，首轮基线 `f598426395d6feb2230a9b9135652a665893ca7f`。crate 0.1.0，publish=false，无自定义 features。仅本地提交。
- H1 草案快照 `dd485a0ed70c4c8e945548fe229ffcf9d77cb7b5`，未链接 Core。未改变公共协议、共享数据库或其他仓实现。Cargo.lock 已提交，Windows 本次 SHA256 为 `C1709414ED5A092DC5D90825D127EBCBFAFC19CFD7401A1A231CA6C4D87299A5`。
- 平台为 Windows 11 10.0.26300，i5-12500H，stable-x86_64-pc-windows-msvc。rustc 1.97.1，cargo 1.97.1，Clippy 0.1.97，rustfmt 1.9.0。
- 已运行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked --offline -- -D warnings`、`cargo test --workspace --locked --offline`、`cargo build --release --locked --offline` 和 `cargo build --lib --release --locked --offline`。均成功。首轮 14 个库集成测试和 4 个进程测试，第二轮 18 + 5，单元和文档测试各 0。MSVC 链接器输出创建导入库提示。Linux、macOS、远程 CI 和断网沙箱未验证。
- 回放 [Web 示例](../examples/users) 与 [H1 请求](../examples/request.json) 见 [README](../README.md)。库、CLI、stdio 的单个 Vue 用例均指向 src/api/user.ts 的 list，0 行 [16,20)。HTTP GET /system/user/list 在 1 行 [16,33)。[共享夹具](fixtures.json) 中 user.ts 保留 /users/42?full=true 和 [7,26)，unicode.ts 中 openFile 为 [33,41)。候选与静态缺口见 README。以上用例不能推断整体准确率，未跑独立人工标注集或 IDEA 对照。
- 需 Core 提供 G0 精确依赖及公共测试套件以替换本地适配层。当前只验证同步入口取消、旧版本拒绝和同项目会话隔离。未覆盖执行中取消、变更事务、跨 Worktree 压力、声明淘汰后内存、运行时资源租约、真实项目和 Desktop 组合。尚不满足发布门禁。

### 资源复现

以 release 构建执行 `pwsh -NoProfile -File scripts/measure.ps1`。原始记录为[首轮](reports/f598426.json)与[第二轮](reports/fc52a67.json)。每组生成 1,000 或 10,000 个短 TS 文件，每个含一个函数、一个 fetch 和一次本地调用。首次 CLI 索引紧随文件生成，不清操作系统缓存。随后新起 stdio 进程全量重建，每轮对同一个本地定义做 100 次同步查询。P95 取排序后第 95 项，包含 PowerShell 客户端编解码。复读不代表持久缓存命中或无变化校准。

采样驱动独立于服务，约每 40 ms 通过 QueryWorkingSet 统计非共享驻留页，1 MB = 1,000,000 字节。samples 为 [相对毫秒, 字节]。只采 stdio 单进程，无正式子进程，不含 CLI 首读、驱动或 Desktop。中位数覆盖启动至退出，不能替代常态；进程退出码均检查，无法测到采样间隔内峰值、系统残留或 AAW 基线差值。未测 30 文件切换、批量保存、持续压力及完整安装包增量。

|代码|文件|轮次|CLI 索引 ms|stdio 重启 ms|定义 P95 ms|私有峰值 MB|采样中位 MB|
|---|---:|---:|---:|---:|---:|---:|---:|
|f598426|1000|1|11864.26|110.35|1.35|2.081|2.081|
|f598426|1000|2|81.78|99.19|1.01|2.073|2.073|
|f598426|1000|3|84.90|102.80|0.89|2.109|2.109|
|f598426|10000|1|113287.11|910.27|0.79|15.356|9.409|
|f598426|10000|2|976.35|1016.03|0.52|15.466|8.958|
|f598426|10000|3|895.22|899.11|0.38|15.380|9.118|
|fc52a67|1000|1|9195.78|123.17|1.21|2.154|2.154|
|fc52a67|1000|2|107.56|151.77|1.81|2.077|2.077|
|fc52a67|1000|3|173.69|126.38|1.75|2.159|2.159|
|fc52a67|10000|1|111236.72|1782.35|1.61|15.426|9.142|
|fc52a67|10000|2|1097.74|1378.06|0.71|15.303|9.105|
|fc52a67|10000|3|991.47|903.81|0.64|15.352|9.658|

两版首次索引均超过 3 / 20 秒门禁。第二版首次分别为 9.20 / 111.24 秒，复读明显更快。未分离文件系统、系统安全软件和解析成本，不归因于单一因素。第二版 10,000 文件三轮定义 P95 为 0.64–1.61 ms，最高私有采样值 15.43 MB。仅对该短文件样本有效。

第一版 exe 5,430,272 字节，PowerShell Compress-Archive ZIP 1,329,427 字节。第二版 exe 5,447,168 字节，SHA256 为 `8AF316FA1650FC26425EA9A0C8D0A38118A293C9B18B2C1CE3DA30070241771C`，ZIP 1,337,422 字节。压缩测试只含 exe，未制作发行包。依赖清单见 [THIRD_PARTY](../THIRD_PARTY.md)，发布前仍需审核并附完整许可文本。
