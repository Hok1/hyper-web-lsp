# 若依用户列表的跨入口验收

[原始样本与上游版本](README.md)沿用仓库已收录的用户页与 API 模块。[测试](../../tests/shared_web.rs)只加载这两个文件和静态 tsconfig 路径映射，不执行工程脚本。使用共享内存 Runtime 和两个独立会话。Core 版本以 [CORE_REVISION](../CORE_REVISION) 和 Cargo.lock 为准。

## Windows 复跑

在已有依赖缓存的 Web 仓根目录执行。第二条命令使用带持久化能力的二进制，测试本身仍使用内存 Runtime。

~~~powershell
cargo test --locked --offline -j1 --test shared_web ruoyi_user_flow_across_shared_provider_surfaces -- --exact --nocapture
cargo test --locked --offline -j1 --features persistent --test shared_web ruoyi_user_flow_across_shared_provider_surfaces -- --exact --nocapture
~~~

## 验收顺序

每轮依次查询 H1 定义、Editor 悬停、参数提示和 Web 路由。位置为零基 UTF-16，区间右端不含。固定用户页第 247 行第 4 列的 listUser 调用，在同一行第 11 列检查第一个参数。路由通过 API 文件和方法路径核对，未推断 Java 对端。

|步骤|用户 API 定义行及区间|签名|GET 路径|新增解析|
|---|---|---|---|---|
|A 首查|4 [16,24)|listUser(query)|/system/user/list|记录实际值|
|B 同一保存版本|4 [16,24)|listUser(query)|/system/user/list|0|
|A 对 API 模块提交内存草稿|5 [16,24)|listUser(filters)|/system/user/edited|1|
|B 再查|4 [16,24)|listUser(query)|/system/user/list|0|
|A 关闭草稿|4 [16,24)|listUser(query)|/system/user/list|0|

A 的草稿在源码开头加入带 emoji 的注释并更新参数名和路径。变更前创建的悬停请求必须返回 Stale。每轮悬停声明位置必须等于唯一直达目标，参数提示必须与悬停签名一致。动态路由存在时保留 Partial，不能同时返回旧、新两个列表地址。

## 资源口径

Windows CI 的 Record RuoYi 步骤输出 ruoyi-flow。elapsed_us 为该轮四次调用及断言的 Debug 合计，不含 Runtime 创建及变更输入。parses 为实际解析器调用增量，Vue 模板表达式可能各自解析。lease_peak_bytes 为本次 Runtime 的累计显式租约峰值，lease_live_bytes 是该轮结束时的占用。两个 Provider 释放后必须归零。此数据不能证明完整若依工程、冷进程持久化重开或 Desktop 进程树达到资源目标。
