# Windows x64 Web 0.1.1 共享持久化回执

锁定 Core [c858cb3d92c7a27d12889955dde39d75f1a446bd](https://github.com/Hok1/hyper-lsp-core/tree/c858cb3d92c7a27d12889955dde39d75f1a446bd)。上一阶段的内存基线见 [文件事实](shared-web.md) 和 [路由测量](routes-windows.md)。

## 接入

嵌入场景由宿主为每个授权域创建一个 Runtime。用同一实例安装语言分析，向每个会话交付相应的 WebProvider。使用规范根 URI 和绑定工作区、Worktree 及授权代次的稳定 scope。切换授权时须更换 scope 和私有目录。停止派发后撤权调用 try_revoke 并检查结果。普通退出释放所有句柄、会话和运行时。详见 [Core 存储语义](https://github.com/Hok1/hyper-lsp-core/blob/c858cb3d92c7a27d12889955dde39d75f1a446bd/docs/persisted-facts.md)。

```rust
use hyper_lsp_core::{Budget, Change, LanguageProvider, shared::Runtime};
use hyper_web_lsp::WebAnalysis;
use std::{path::Path, sync::Arc};

fn example(cache: &Path) -> hyper_lsp_core::Result<()> {
    let root = "file:///sample/";
    let budget = Arc::new(Budget::new(8_000_000));
    let rt = Runtime::open_cached("sample/tree/grant", root, budget, cache, 4_000_000)?;
    let web = WebAnalysis::install(&rt, root, 2_000_000)?;
    rt.apply(&[Change::Saved {
        uri: "file:///sample/a.ts".into(),
        text: "export class Base {}".into(),
    }])?;
    let p = web.provider(rt.session("editor")?)?;
    let h = p.attach(rt.scope(), serde_json::json!({}), 1_000_000)?;
    // Use collect, Hosted or routes_page with the current h.revision().
    p.release(&h, None, "close");
    Ok(())
}
```

启用 persistent 可用上述持久化入口。默认内存模式改用 Runtime::new(scope, root, budget)。两种方式均需重新提供当前已保存输入。编辑用 Edit，关闭草稿用 Close。单文件事实只持有声明、导入等语义信息，绑定和查询结果在当前授权快照求解。语言配置影响提取时须更新 Analysis 的版本或配置标识。已知消费者失效由宿主调用 rt.invalidate(web.spec(), &[uri])。宿主不得把草稿作为 Saved 传入。事实可能包含标识符、签名、表达式与 URL 等敏感片段，缓存不提供加密，应放在工程外受控的私有目录，敏感工作区可选纯内存。

CLI 的 storage::reconcile 在每次加载期间复用同一 Core 机制。配置和按需加载的声明文件走原有直接读取路径。独立 CLI 没有跨进程事件源，未列出的文件不会被返回，旧磁盘行可能保留至失效或清理。没有第二份持久清单。不可用、冲突、目录不安全或上次未正常关闭时回退到当前源文件。若需恢复，请选择新的空私有缓存目录。parseUs 是触发解析的调用耗时，可能包含编码、同步写入和配置加载。parserCalls 只统计共享提取器实际调用，降级时为 null。peakLeaseBytes 为显式预留，包含 24 MB 提取上限。

## Windows 本地验证

Rust 1.97.1，默认 66/66，persistent 69/69。沿用阶段二临时聚合的单测试目标，持久化版增加 tests/persistent.rs。按锁定提交只读快照临时替换本地依赖，cargo tree 确认唯一 Core 0.1.1，恢复 Git 锁后由 CI 验证远端来源。cargo fmt --all -- --check 和两种配置 cargo clippy --offline -j1 --all-targets -- -D warnings 通过。未在本地全量构建 Release。

- CLI 三次独立进程读取两份 TS。冷启、正常退出重启、改一文件依次为 24.122、10.614、13.074 ms。解析 2、0、1 次，命中 0、2、1 次，写入 2、0、1 次。删除不返回旧结果，异常关闭标记触发内存回退。
- 真实 Provider 两个会话在 H1 与 Hosted 共享一次 TS 提取。重开同一目录命中 1 次且零解析，真实修改后只提取 1 次。配置改指、缺失、定向失效、取消、草稿不落盘、其他域拒绝、撤权和租约归零均覆盖。若依 23 个准确直达和两个缺依赖 Partial，251 条分页、动态方法和歧义回归通过。
- 若依 166 文件 Debug 持久化进程，第一轮打开 21.361 ms、查询 261.016 ms、热查 19.579 ms，写入 27 份，112 次脚本和模板片段解析。第二进程重新提供全部输入，打开 13.840 ms、首查 30.537 ms、热查 22.665 ms，命中 27 份且零解析。内存中模拟已保存修改，39.422 ms，新增一次解析和一次写入。两进程峰值工作集 15,728,640 和 12,095,488 字节，显式租约峰值 24,708,400 字节，关闭后归零，主库 290,816 字节。121 条路由与基线逐项一致，忽略各自已经核验的 revision。81 exact、40 inferred，保留 Partial。该次 Debug 同步冷写超过 100 ms，暖进程重复查询超过 20 ms，未测 Desktop 端到端速度。上一阶段的 Release 数据使用纯内存。
- 复跑时将 WEB_PROBE_CACHE 设为新的工程外私有绝对目录，先建立目录。用 cargo build --locked --offline -j1 --features persistent --example routes_probe 构建，再以 PowerShell 7 运行 scripts/routes-probe.ps1 -Root $fixture -Executable target/debug/examples/routes_probe.exe -Groups full -Modes cached,cached-edit -Rounds 1。该样本由宿主授权提供，仓库不分发完整工程。
