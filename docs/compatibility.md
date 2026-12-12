# pgterm 兼容性记录

2026-12-13 对照 pgcli 4.7.1 的用户操作，复查独立 Rust 仓库初始版本 `27f2655` 中发现的差异。原版只用于行为比较。发布程序无需 Python、psql 或 libpq。本记录覆盖已识别的问题和实测样例，不能据此推断所有插件、数据库版本或指令组合均完全一致。

改名后，命令行回放仅适配用法提示与帮助文本中的可执行文件名。保留录制的原版样例和配置格式。

## 迁移阶段验证

| 项目 | 环境和结果 |
| --- | --- |
| 工作区与驱动 | macOS arm64 使用 Rust 1.100.1，Debian Linux arm64 使用 Rust 1.97.1。两个环境各通过工作区 83 项、驱动 17 项，发布构建通过 |
| 隔离集成测试 | 在 macOS 单独执行默认跳过的全部 27 项。CLI 18 项、目录补全 1 项、TLS 握手 3 项、PostgreSQL 连接 2 项、OAuth 1 项、PgBouncer 1 项、IPython 1 项全部通过 |
| Kerberos | 独立脚本通过真实 MIT KDC 和 PostgreSQL 16 的正反向校验，未计入上面的 27 项 |
| 静态检查 | 工作区和本地驱动的格式检查通过。工作区默认特性和全部特性的 Clippy 均通过 |

## 查询和交互

| 场景 | 修改后的行为 | 验证位置 |
| --- | --- | --- |
| 服务名、URI、SSH 和切库 | 只切换库名时保留已解析的 TLS、应用名、账户和隧道。切换失败保留原连接 | [CLI](../tests/cli/compatibility.rs)、[TLS](../crates/connection/tests/postgres.rs)、[SSH](../crates/connection/tests/support/mod.rs) |
| 断线 | 在终端按配置自动重试或询问。结果未知的写语句不自动重放。事务断开后即使设置 RESUME 也停止当前批次 | [重连](../tests/cli/terminal.rs)、[重试条件](../src/execution.rs)、[批次](../tests/cli/compatibility.rs) |
| 外部编辑 | 保存 SQL、函数、普通视图、物化视图后等待确认。支持函数简名和签名。命名查询编辑为空保留原值 | [终端测试](../tests/cli/terminal.rs)、[命名查询](../tests/cli/compatibility.rs) |
| 批处理 | STOP 在受保护语句取消后阻止后续 SQL、命令和文件。RESUME 的大小写不影响解析 | [批处理](../tests/cli/compatibility.rs) |
| 行数上限 | 普通 SELECT 在客户端限行，显式 LIMIT 优先。丢弃超出的行后仍处理错误和事务状态 | [结果读取](../vendor/tokio-postgres/src/row_limit.rs)、[集成测试](../tests/cli/compatibility.rs) |
| 日志和凭据 | 诊断日志与查询记录分开。隐藏命名查询时不会把 SQL 标题、错误位置的原文写进结果文件。兼容旧版省略端口的钥匙串键名 | [日志](../src/session/diagnostics.rs)、[启动参数](../src/protected_args.rs)、[凭据查找](../crates/connection/src/auth.rs) |
| 终端 | Ctrl-R 忽略大小写，回车接受候选。补上空白续行 Tab、配对括号高亮、多列补全和预留行数 | [终端实现](../crates/terminal/src)、[伪终端](../tests/cli/terminal.rs) |
| 目录刷新 | 正在运行的任务可被更新请求取代，切库时丢弃过期结果，显式刷新重新读取大小写文件 | [并发测试](../src/session/refresh.rs)、[大小写测试](../crates/completion/tests/casing_reload.rs) |
| F5 | 补上节点说明、代价和耗时标记、行数估算偏差、过滤行数和输出字段 | [执行计划](../src/explain.rs) |
| 结果格式 | 修正 pipe、github、textile 的布局，处理嵌套数组、数字格式、负字段宽度、NULL 与奇偶行颜色、详细报错字段 | [格式化](../src/output)、[数据库测试](../tests/cli/compatibility.rs) |
| 管理命令 | PgBouncer 虚拟库跳过 PostgreSQL 目录刷新，使用简单查询协议执行管理命令 | [独立管理库](../tests/pgbouncer.rs) |
| 外部入口 | Bash 补全支持选项、服务名、DSN、主机、库名和用户。终端 IPython 可独立加载 Rust 扩展 | [Bash](../pgterm-completion.bash)、[IPython](../extensions/ipython/README.md) |

在同一组包含中文、逗号、布尔值、定点数和 NULL 的两行数据上，37 种格式的标准输出、标准错误和退出码均与原版一致。原版对照样例还包括 84 条离线命令、88 条数据库命令、2,577 次补全输入和 1,372 条 SQL 分析样例。耗时、峰值内存和测试口径见[性能记录](performance.md)。

## 认证和验证边界

- PostgreSQL 16 的隔离实例验证了 SCRAM、TLS、证书撤销、加密 PKCS#8 客户端私钥、SSH 主机证书、代理签名与重连。切库测试特意设置 `PGSSLMODE=disable`，并在连接 URI 中指定 `require` 或 `verify-full`，两个库的 `pg_stat_ssl` 均返回已加密。
- 使用临时 MIT Kerberos 测试域和 PostgreSQL 16 验证 GSSAPI 身份、服务名和认证限制。未使用个人票据或钥匙串。旧版钥匙串键名用替代读取函数验证。GSS 传输加密仍不支持，传输加密可使用 TLS。
- [OAuth 测试](../tests/oauth.rs)使用本地 TLS 数据库协议端点和 HTTPS 签发方，覆盖令牌登录和设备授权。未接入外部身份服务或真实 PostgreSQL 18 OAuth 验证模块。
- PgBouncer 测试使用本机独立的 Unix 套接字。终端 IPython 测试加载真实的 ipython-sql，用临时序列验证复用会话、单次执行和失败时不返回旧结果。

## 有意保留的行为差异

- SQL 导出分别引用 schema 和表名，生成的 INSERT 已在测试库回放。原版会将两者放入同一对双引号。
- `\do` 在原版仅显示占位消息。Rust 版已支持按 schema 和运算符筛选，`\doS` 包含系统运算符，`\do+` 列出实现函数。带模式的 `\dx+` 会筛选扩展并批量读取对象，避免原版的 `'pattern'` 错误。
- IPython 扩展交回实际查询结果。带副作用的 SELECT 不会为了生成 ipython-sql 结果集再执行一遍。
