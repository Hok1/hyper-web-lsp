# Windows x64 跨文件关系候选回执

基于 Web 8ee487057896a0fb0702c1b4e69b988655238937，Core c858cb3d92c7a27d12889955dde39d75f1a446bd。H1、Hosted 入口和默认 feature 不变。Web 文件事实版本升至 3，升级后首次重新提取，继续使用同一 Core Runtime。候选分支未发布。

## 可证明的边

- 支持静态单层命名空间、路径别名和命名重导出。多个星号分支须收敛到同一文档和声明。每个查找最多访问 64 个分支，深度限制 32。缺失、循环、越界、命名空间重导出和冲突保守放弃。保留 Partial 和原因。
- 显式 override 的唯一基础类型签名允许普通必填形参改名。仅放宽标识符名称和排版。可选、剩余、默认值、未知类型和重载不适用此规则。原始签名和 symbol_id 保留。
- Windows 失败记录见[命名空间](https://github.com/Hok1/hyper-web-lsp/actions/runs/51603154653)、[多分支](https://github.com/Hok1/hyper-web-lsp/actions/runs/51603915065)、[形参改名](https://github.com/Hok1/hyper-web-lsp/actions/runs/51604764058)。本机额外复现 namespace_export 同名误连 1 条，修复后 0 条。
- 本机按固定 Core 源码快照临时替换依赖，测试后还原清单和锁。cargo test --offline -j1 --features persistent --test hosted_imports --test routes_page --test ruoyi --test shared_web 共 33 项通过。251 条分页含 201 和 251。公开 RuoYi Vue/JS 样本四入口各 23 直达，2 缺依赖无误跳。另用合成 TS 消费者经重导出定位真实 listUser，零基 4 行 16..24，替换为缺失依赖后无边，仅新增一次解析。

## 授权样本实测

沿用 [路由测量](routes-windows.md) 的 routes_probe 和 [持久化复测](persisted-web.md)。166 文件，121 条逐项与原始基线一致，忽略已单独核验的 revision。81 exact，40 inferred，动态方法或路径仍为 Partial。以下为毫秒，首查不含源码读取和 attach。

| 模式 | 读取 | attach | 首查 | 热查 | 编辑 | 峰值工作集 B |
|---|---:|---:|---:|---:|---:|---:|
| Release 内存 1 |75.201|0.587|34.135|2.633|3.920|10711040|
| Release 内存 2 |37.339|0.238|36.613|3.263|5.368|10719232|
| Release 内存 3 |46.679|0.282|31.733|2.790|4.175|10731520|
| Debug 持久空库 |40.438|16.707|199.239|13.679|未编辑|15851520|
| Debug 跨进程重开 |34.423|9.563|15.290|12.617|23.545|11993088|

内存模式解析累计 112/112/113，显式租约峰值 24185032 B。持久化首次写入 27 份，解析 112 次，重开命中 27 份，解析 0/0/1，显式租约峰值 24709320 B，退出归零。Debug 空库首查超过 100 ms。未测 Release 持久化及 Desktop 端到端。分段解码实验未证实收益，已撤回。CI sample 只使用仓内四份源码验证跨进程一致性，完整授权工程不上传。
