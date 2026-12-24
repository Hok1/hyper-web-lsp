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
- relations 在当前文档批量建立唯一顶层绑定，按源 selection 相交过滤。返回显式 implements 接口及其反向边，直接 extends 加 override 且唯一基类方法与显式类型签名文本相同的正反向边。静态、私有、歧义、隐式、跨文件和复杂泛型不推断。边带双端版本、选区和 ID。覆盖范围有限，始终带原因返回 Partial，不能据空页断言没有项目级关系。
- 每页重新解析单文档，不扫描工程。复用已有租约时会丢弃旧导航缓存。深度 80、声明或继承记录 2000、标识键 4096 字节为局部保护阈值，触限降级。未测大文档性能或 Desktop UI。

[局部用例](../tests/hosted.rs)覆盖重载、跨页父属、Vue CRLF 与非 BMP、JS 未知类型、可见范围、稳定 ID、过期续页、取消、正反关系、命名空间、静态方法、重复接口、Vue 标签及租约复用。Windows 离线使用本地 Core 对象，按单任务运行。hosted 7、routes_page 3、g0 5、query_coverage 3、g2 1 均通过，含 251 个 HTTP 调用与有效 Partial 事实。未做全量构建或压力测试。

```sh
cargo fmt --all -- --check
cargo clippy -j1 --offline --locked --lib --test hosted -- -D warnings
cargo test -j1 --offline --locked --test hosted --test routes_page
cargo test -j1 --offline --locked --test g0 --test query_coverage --test g2
```
