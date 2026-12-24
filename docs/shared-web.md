# Web 共享文件事实阶段二回执

Windows x64 本地候选，基于 Web 19b2e58。唯一 Core SDK 为 64d3ee84c6891f454077a622d8148971106ce01d，关闭默认特性。SDK 尚未推送。历史审查见 [基线与阶段划分](web-index-audit.md)。

## 真实入口

宿主按授权域和 Worktree 创建一个 Runtime，共用显式 Budget。每个运行时安装 Web 一次，root 必须与宿主创建时的规范 URI 一致。样例容量只用于小夹具。完整调用见 [共享入口测试](../tests/shared_web.rs)。

```rust
use hyper_lsp_core::{Budget, LanguageProvider, shared::Runtime};
use hyper_web_lsp::WebAnalysis;
use std::sync::Arc;

fn example() -> hyper_lsp_core::Result<()> {
    let root = "file:///fixture/";
    let rt = Runtime::new("W", root, Arc::new(Budget::new(8_000_000)))?;
    let web = WebAnalysis::install(&rt, root, 2_000_000)?;
    let provider = web.provider(rt.session("A")?)?;
    let handle = provider.attach("W", serde_json::json!({}), 1_000_000)?;
    // The trusted owner supplies changes via rt.apply. Query at handle.revision().
    provider.release(&handle, None, "done");
    Ok(())
}
```

- 每个会话保留一个绑定的 WebProvider，使用该 Session 的工作区和 handle。由授权方调用 Runtime.apply。H1 使用 collect，Hosted 代次取 handle.revision()。原 create_provider 兼容普通 HostServices。共享路径不再跨查询保存旧 Project 快照。普通路径原有单槽缓存仍供旧宿主使用。
- src/provider/shared_web.rs 注册 web 版本 1。配置含工作区、规范根和解析模式。src/provider/hosted.rs 的 parser 一次生成脚本语法树，File 与声明访问器共享该树。Vue 模板表达式逐个另行解析。parses() 统计调用次数，不能等同文件数。序列化私有派生数据时跳过原文、临时计数、取消令牌和语法树。H1 和路由读取 File，Hosted 读取声明与绑定线索。配置、路径别名、重导出、跨文件关系和反向查询仍由 Web 在当前授权视图求解，不在缓存中保存最终跳转。
- 保留 default=[]，serde 用于共享编码，persistent 单独启用 Core sqlite。CLI 的 storage.rs 和磁盘路径未改。新 Runtime 只在进程内共享。未新增持久化，未修改 H1、Desktop 或旧发布。
- 预算先扣文本长度 ×16 + 4096 的临时量估值，再限制编码缓冲区。解析器内部和分配器的真实开销未计量。仍需为查询租约、提取和已缓存事实留余量。普通查询仍枚举、读取和按需解码，关系仍受原有 128 次其他文件读取尝试限制。下一阶段可核实解码成本、可见范围与依赖失效，再讨论持久化分区。

## 验证方法

Rust 与 Cargo 1.97.1。仅离线单任务小目标。对未推送 SDK 从本地 Core 仓用 git archive 读取精确提交的 src、Cargo.toml、docs/fixtures.json 到 Web 的 target/core-加完整提交号目录。仅在验证命令内临时将 Cargo.toml 的 Core git 和 rev 改为该相对 path，finally 恢复原 manifest 与 lock。cargo tree --offline -i hyper-lsp-core 仅一个实例。没有提交本机路径或全局配置，未验证远端拉取。路径验证期间 Cargo 重新生成临时锁，因此未加 --locked。远端可用后应再执行锁定验证。

- cargo fmt --all -- --check 通过。cargo clippy --offline -j1 --lib --test shared_web --test ruoyi -- -D warnings 通过。
- cargo test --offline -j1 --test shared_web -- --nocapture --test-threads=1 通过 6/6。旧 SDK 7507a5b 对仅有草稿的新文件返回空列表。仅切换 SDK 后 A 可见、B/C 不可见。B 同 URI 同版本独立草稿、保存、关闭和越权均验证。未加 Web 自维护清单。
- 为减少链接，临时在 tests/local_stage2_smoke.rs 用 path 模块聚合 g0、g2、hosted、hosted_imports、routes_page、web、query_coverage、process、ruoyi、shared_web。cargo test --offline -j1 --test local_stage2_smoke -- --nocapture --test-threads=1 通过 63/63，已含上述 6 项。临时入口已移除。可逐个用 --test 选择原目标复跑。MSVC 链接器输出创建导入库提示。上一个 SDK 7507a5b 的旧磁盘回归 cargo test --offline -j1 --features persistent --test persistent 通过 1/1。最终 SDK 未重复该特性构建。
- TDD 先确认缺失 WebAnalysis 入口，预算 8192 字节反例曾返回 Ok，修复后返回 BudgetExceeded 且后续小文件可恢复。旧查询在 Close 或定向 invalidate 后被拒绝。另一个提供者的同 URI 事实保持同一 Arc。未单独强制调度解析中途并发失效竞态。

## 实测

- 已保存 TS 文件经 A 符号、B 结构、A 符号合计一次解析。两份不同草稿与干净基线共三次，关闭覆盖和同内容保存保持三次，实际基线变化后四次。最后释放显式租约归零。
- 四个 TS 文件及配置经路径别名、命名重导出准确关联 override 到 base.ts 第 20 列。初始四次，定向失效后五次，重载竞争后六次且无误连，改指后七次。改名、删除后旧边消失。动态 HTTP 保留 Partial。静态 251 条分页验证第 201 与 251 条及旧版本和取消。
- [若依样本](../tests/ruoyi.rs) 共享与原入口结果逐项相同。23 次正确直达，候选、错跳、漏查各零。两次缺依赖均 Partial 且无目标。首次 238 次解析含模板表达式，后 24 次请求无新增解析。显式租约峰值 4,065,308 字节，查询后保留 97,027，释放后归零。
- 最终聚合测试的 TS、JS、Vue 及 251 调用小夹具中，四次解析，首次定义查询 16.3544 ms，20 次暖查询 P95 1.2645 ms。显式峰值 3,012,403 字节，保留 13,328，释放归零。单独运行该测试目标时分别为 34.3046 ms 和 1.4028 ms。调试构建、进程内小样本，未测进程峰值、桌面增量、重启共享或大型工程，不能据此断言整体加速。
