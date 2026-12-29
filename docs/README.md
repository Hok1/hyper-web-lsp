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

依赖方向固定为 Desktop → 语言库与 Core，语言库 → Core。公共核心可单独编译和测试。禁止反向引用 Desktop、语言仓互相依赖、复制公共类型长期分叉或跨仓共享可写 node_modules、target 和数据库。

## 4. 并行顺序与交接

1. **今天即可并行。** Core 实现下页接口；Desktop 读 fixtures.json 模拟结果；各语言独立做解析器和本语言夹具，先返回本地数据。接口尚未冻结期间将适配集中在一个文件，不发布临时协议。
2. **G0 接口冻结。** Core 提交精确 SHA、crate 版本、H1 样例、最小调用程序和测试命令。其余四方在各自 CI 编译同一提交并报告结果。可并行开发的工作不等待 G0，正式集成等待 G0。
3. **G1 纵向联调。** 验证真实工程的输入、搜索、跳转返回、跨会话隔离和整机内存。
4. **G2 第二语言与跨语言。** Java、Web 各自导出样例，Desktop 按工作区合并匹配。对相同 URL 的不同方法、不同根、动态路径做负例。Rust 接入同一套资源调度。
5. **G3 发布候选。** 宿主锁定所有提交，复跑真实原生压力、安装包、离线与 UI 门禁。未达标的能力不宣称就绪。先发 Core，再各语言，最后 AAW 锁定通过验证的版本。

**冲突处理。** 公共接口变更先向 Core 提出，附最小失败样例、影响仓、兼容策略及迁移顺序。Core 先增加兼容读取和测试，消费者迁移后再移除旧接口。新字段默认可选；未知能力按不支持处理。首个稳定版前的破坏性变化也必须升级不兼容版本并明确迁移。未经共同确认不放宽内存、精度或范围限制。

## 5. 每位 Agent 的交付回执

每次交接复制下面的模板。Desktop 维护本次联调实际版本矩阵，不能只写“最新版本”。

~~~text
仓库 / branch / commit SHA / crate 版本 / H1 版本
依赖 Core SHA / Cargo.lock 状态 / 已启用 features
已支持能力、已知缺口、降级行为
单测、SDK 契约、离线测试命令与结果
测试工程 SHA / 平台 / 冷热索引耗时 / P95 / 峰值 MB / 产物字节
供其他 Agent 复用的夹具路径、请求与期望输出
依赖或阻塞项 / 需要谁做什么 / 变更是否兼容
~~~

本次划分沿用已确认的产品范围。H1 字段、实现顺序与夹具是建议的首版协作约定，由 Core 在 G0 完成编译验证。

## Web G0 交付回执 · 2026-12-24

**本轮代码基线**为 Hok1/hyper-web-lsp main `697eb3be725f121a35153d58f9e6ca8a61e16690`，crate 0.1.0。Core 0.1.0 精确锁定 `c3364269ae39f4f2d31e91491e23af947de7364d`，default-features=false。Cargo.lock SHA256 为 `67329EF016BA0B8C939D8018D3F16110C3B74BFAF36D4886A6790D6B63591893`。本仓 contract.md、fixtures.json 与所锁 Core 的文件哈希相同，H1 仍为草案。只在本仓本地提交。

### 接入与复现

- [Provider](../src/provider.rs) 通过 Core LanguageProvider、HostServices、Delivery 和租约执行六种导航操作。[Core 集成测试](../tests/g0.rs) 验证 Vue、React、共享 HTTP 夹具、未保存文本隔离、旧版本、按需声明和租约释放。运行中取消在宿主第二次读取时触发，断言停止后续读取、只结束一次且无 items。未验证单个大文件解析途中抢占 或并发调度压力。
- Windows 11 10.0.26300 x64，i5-12500H，rustc 与 cargo 1.97.1，Clippy 0.1.97，rustfmt 1.9.0。以下命令均已执行成功，默认 29 个、persistent 30 个集成测试，未另设单元或文档测试。Linux、macOS、远程 CI 未运行。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo clippy --workspace --all-targets --locked --offline --features persistent -- -D warnings
cargo test --workspace --offline --locked
cargo test --workspace --offline --locked --features persistent
cargo build --lib --release --offline --locked --no-default-features
cargo build --release --offline --locked --example core_save
cargo build --release --offline --locked --features persistent
```

[Core 保存示例](../examples/core_save.rs) 构建后运行三次。每轮使用 10,000 个已在内存中的 TS 文件，初次定义 372.55–471.88 ms，再执行 30 次 Change::Saved 并验证新名称，三轮保存到定义 P95 为 35.51、23.37、44.31 ms。[原始数据](reports/core-save.jsonl) 不含磁盘读写。嵌入端复用一个会话，仍须列举宿主快照并核对内容，未实现常数时间更新。

## Web G0 / G2 导航与 HTTP 交接

[Web G2 回执](g2/README.md)覆盖 Project、Core Provider 和共享 Runtime 的同一组 23 个导航位置、两个缺依赖负例及 HTTP 双向匹配样例。
