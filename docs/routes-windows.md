# Windows x64 Web 路由首查回执

基线为 Web 3e9a6411744e0933b240f31fb9d2af4bd2627608。前后均使用唯一 Core 64d3ee84c6891f454077a622d8148971106ce01d 的本地只读快照，验证方法见 [阶段二](shared-web.md)。默认特性，Rust 1.97.1。legacy 使用 create_provider 和 MemoryHost，shared 使用 WebAnalysis 和 Runtime。基线测量先于运行时代码修改。早期 Desktop 所用 537c934 与 ac5c76a 没有重建。未运行 Desktop、Java、UI 或发布流程。

## 结果

每格为三次独立进程中位数，时间为毫秒。详见 [120 条原始记录](routes-windows.csv)，时间使用微秒，内存使用字节。全量数据为同一授权样本中的 166 个文件，JS 69、TS 1、Vue 96。单文件为 RuoYi-Vue3/src/api/system/user.js，14 个结果。

|构建及入口|全库首次 优化前 → 后|热查询 前 → 后|修改至查询 前 → 后|单文件首次 后|读盘 后|挂接 后|
|---|---:|---:|---:|---:|---:|---:|
|Debug legacy|807.390 → 110.977|13.508 → 18.050|19.986 → 18.048|5.688|79.208|0.141|
|Debug shared|1052.685 → 156.335|45.397 → 15.929|45.285 → 20.987|8.796|76.503|2.124|
|Release legacy|201.921 → 26.858|2.009 → 2.938|2.519 → 3.910|1.826|66.543|0.035|
|Release shared|267.958 → 35.474|6.990 → 3.298|8.090 → 4.905|2.490|64.496|0.329|

全库首查 Release 满足 100 ms 建议值，Debug 两入口未达标。Debug shared 热查询有一轮 23.269 ms 超过 20 ms。legacy 重复筛选使热查询和 Release 修改延迟增加。读盘含目录、重解析点和规范路径检查，前后波动大，单列且未计入首查。数据不能外推桌面端图标可见时间。没有启动预热，也没有清操作系统文件缓存。

Release shared 全库峰值工作集中位数从 15,462,400 降至 10,747,904。legacy 从 13,418,496 降至 10,452,992。共享显式租约峰值 25,915,737 → 24,184,112，查询及修改后保留 1,916,888 → 185,263，释放后为零。legacy 固定向 MemoryHost 申请 20,000,000 字节租约，内部预算计数不可见。进程峰值含输入、宿主与验证开销。显式租约受预留上限影响，不代表物理内存。

## 调用路径和准确性

- 只读核对宿主 Workspace::route_facts 到 WebProvider::routes_page、analyze、Project::query_checked。原先每次首次接触文件都建立普通语义事实，shared 同时提取 Hosted 声明。Vue 模板表达式分别进入解析器。独立分组下 Release shared 的 JS 首查 76.336 → 24.773，TS 0.507 → 0.671，Vue 171.638 → 23.048。独立子集完整性和排序不同，耗时不能相加。全库实际解析调用 3150 → 112，热查询新增零，单个 JS 保存新增一次。该计数含模板片段，不能当文件数。
- 仅路由请求按 http::call 支持的精确调用名保守筛选。保留每个文档的授权读取、版本和内容校验。先解析潜在调用文件；动态命中或语法缺口足以确定 Partial 时才略过剩余无调用文件的语法检查。其余查询继续检查至发现缺口或全部完成。动态原因优先。遇到 .d.ts 保留原依赖分析。shared 仅解码同一事实中的 calls 和 incomplete 投影，不缓存不完整 File。正常导航仍解码完整 File。未建第二套索引。
- 真实 121 条按顺序逐项比较。每种入口前后各两种构建共八份完整输出，去除各宿主独立分配且请求内已校验的 revision，其他字段全部一致。81 exact，40 inferred，均返回动态调用导致的 Partial。真实 listUser 的 GET 和精确路径已核验。另测 ANY、同路径多调用、动态结果不命中过滤条件时仍保留语法错误、Vue 表达式、声明文件依赖、改动和取消。251 条用独立夹具验证 200+51、201/251、旧游标及翻页不重解析。真实样本 121 条只有一页。
- 现有 routes_page 明确拒绝带 document 的请求。file 分组在单文件授权宿主执行同一 H1 工作区请求，用于估计首屏成本，不能代表当前多文件会话已有单文件能力。未扩大 H1。若需在同一会话优先显示当前文档，可另行确认 Web 本地限定 URI 和文档版本的入口，必须在现有授权会话内验证快照、取消与代次，并将文档范围结果同全库完整性分开。未实现或启用这一接口。

## 复测

[测量程序](../examples/routes_probe.rs) 以 H1 Routes、query "/"、每页 200 查询（历史探针曾对 601 条设置断言，当前跟随游标至末页），逐条核对身份并按会话回读。用内存 Saved 更改 listUser 路径，未写入样本。没有 Desktop 路径映射复核、跨语言匹配、前端调度或渲染。--rows 用于本机逐项比较，含本机 URI，请勿外发。峰值由 PowerShell 7 读取 PeakWorkingSet64。SDK 可拉取后可使用下面的锁定方式。此次使用本地快照的离线命令省略 --locked。

```powershell
cargo build --offline --locked -j1 --example routes_probe
./scripts/routes-probe.ps1 -Root $fixture -Executable target/debug/examples/routes_probe.exe
cargo build --release --offline --locked -j1 --example routes_probe
./scripts/routes-probe.ps1 -Root $fixture -Executable target/release/examples/routes_probe.exe
```

先用 tests/shared_web.rs 复现 4 次解析而预期 2 次，修改后通过。按阶段二的临时单目标方式串行复核默认配置 66/66，含若依 23 个准确直达和两个无目标 Partial。cargo fmt --all -- --check 与 cargo clippy --offline -j1 --lib --test shared_web --example routes_probe -- -D warnings 通过。未重跑可选 SQLite 及全量压力测试。

[当前 Windows G2 全量验收清单](g2/full-routes.md)区分混合快照、前端目录和公开样本。
