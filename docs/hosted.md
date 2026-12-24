# Q68–70 Web 接入回执

从 Web 467fe4200d95bee053cd510186f08a3cfa5cf317 升级。Core 精确 Git rev `ac5c76afda7f66d0abe32e25f8e9d35a874f4aac`，default-features=false。Web 默认 features 即可，Cargo.lock 已更新。仅增加嵌入式扩展，原 LanguageProvider、HTTP routes_page、H1 和 CLI 保持原接口。

通过 [WebProvider](../src/provider/hosted.rs) 实现 Core hosted::HostedProvider。Desktop 使用以下调用方式，示例中的 provider 和 handle 已完成 attach。

```rust
let view = hyper_lsp_core::hosted::Hosted::new(&handle, session, &generation, Some(&provider));
let q = view.query("structure-1", document.clone(), visible, 50);
let page = view.structure(&q, &cancel);
let links = view.relations(&view.query("links-1", document, visible, 50), &cancel);
```

保留同一 view，按 page.next_query(新请求 ID) 续页，提交前在宿主串行步骤调用 view.is_current。宿主须在编辑、关闭、换根、权限变化时推进 generation。Core 检查绑定、范围、代次及版本，Web 还核对授权 host、根、租约、取消、释放代次与内容游标。不要直接绕过 Hosted 调用 trait 方法。

- structure 解析当前 TS、JS、TSX、JSX 或 Vue 内联脚本，声明按原文顺序返回。range 含声明主体，selection 仅名称，坐标为原文件零基 UTF-16 左闭右开。可见区按声明范围相交。ID 使用工作区、模块 URI、父级路径、种类、名称、源码签名与同键序号。插入空行不改变 ID，修改签名或同键次序可能改变。未知类型用 None，已知零参数为 Some([])。支持常用具名声明，复杂解构、匿名声明、宏和完整 Vue 语法未覆盖。
- relations 在授权窗口内批量建立唯一顶层绑定，按源 selection 相交过滤。返回显式 implements 接口及其反向边，直接 extends 加 override 且唯一基类方法与显式类型签名文本相同的正反向边。静态、私有、歧义、隐式和复杂泛型不推断。边带双端版本、选区和 ID。覆盖范围有限，始终带原因返回 Partial，不能据空页断言没有项目级关系。
- 结构页只解析单文档。关系页使用下述有界模块窗口。复用已有租约时会丢弃旧导航缓存。深度 80、声明或继承记录 2000、标识键 4096 字节为局部保护阈值，触限降级。未测大文档性能或 Desktop UI。

[局部用例](../tests/hosted.rs)覆盖重载、跨页父属、Vue CRLF 与非 BMP、JS 未知类型、可见范围、稳定 ID、过期续页、取消、正反关系、命名空间、静态方法、重复接口、Vue 标签及租约复用。Windows 离线使用本地 Core 对象，按单任务运行。hosted 7、routes_page 3、g0 5、query_coverage 3、g2 1 均通过，含 251 个 HTTP 调用与有效 Partial 事实。未做全量构建或压力测试。

```sh
cargo fmt --all -- --check
cargo clippy -j1 --offline --locked --lib --test hosted -- -D warnings
cargo test -j1 --offline --locked --test hosted --test routes_page
cargo test -j1 --offline --locked --test g0 --test query_coverage --test g2
```

## 跨文件增量交接

基线 537c934df8dc41314040f4ffdca48c9312475921。Core ac5c76afda7f66d0abe32e25f8e9d35a874f4aac、Cargo.lock、H1、默认 features 及上述 Hosted 调用方式不变。Desktop 保留 Partial 页上的 Exact 边，继续通过 next_query 翻页。

[跨文件测试](../tests/hosted_imports.rs)覆盖显式接口实现、直接基类显式 override 和反向关系。端点取自同一结构解析，携带原文档、宿主版本、名称选区及 symbol_id。visible 过滤源名称选区。支持相对路径、根 tsconfig 的 baseUrl 与简单 paths、具名及改名导入、具名默认类、具名重导出、先导入后导出和单条星号链。类型专用导入可用于 implements，不能证明运行时基类。跨文件 override 要求两侧方法各自唯一、签名原文相同、参数和返回值均为显式基础类型。参数改名、不同格式或自定义类型可能漏查。

每次关系页列举宿主授权文件名，优先读取根配置及当前文档的导入和重导出链，剩余额度按路径顺序用于反向发现。最多尝试 128 个其他文件，受租约约束，导出追踪最多 32 步。交付前复读已使用的目标及中间模块，版本或内容变化返回 Stale。游标绑定宿主代次、授权文件名及读取快照。宿主仍需维护 generation 和 UI 提交前检查。未挂载、越界、冲突、循环、多星号、重载、不确定动态绑定不产生跨文件精确边。无全局反向索引，不保证窗口外召回率。未实现完整 TypeScript 语义。

### TDD 与局部验证

- explicit_import、path_alias、renamed_barrel、override_in_barrel 起初无跨文件边，逐项修复后验证真实模块和反向端点。
- conflicting_bindings 发现重复导入覆盖，no_unsafe_override 发现类型专用导出误连，local_import_collision 发现本地同名误连，修复后均拒绝。
- window_cannot_hide_competing_alias 最初超预算，prefer_import_chain 最初漏掉排在 130 个无关文件后的目标。改为保留授权名称并优先沿导入链读取，两者均通过。
- paging_guards 和 root_and_visible_guard 验证翻页、取消、目标覆盖升版、会话隔离、异宿主、越界与可见范围。

Windows 离线串行小目标共 50/50 通过，其中跨文件 13、原 hosted 7、HTTP 分页 3（含 251 条及 Partial）、G0 5、查询完整性 3、Web 导航 18、G2 1。未运行全量构建、性能压力或 Desktop UI。

```sh
cargo fmt --all -- --check
cargo clippy -j1 --offline --locked --lib --test hosted_imports -- -D warnings
cargo test -j1 --offline --locked --test hosted_imports --test hosted --test routes_page --test g0 --test query_coverage --test web --test g2
```
