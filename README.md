# pgterm

面向 macOS 和 Linux 的交互式 PostgreSQL 客户端。支持 SQL 高亮、实时补全、查询历史、执行计划、批处理和多种结果格式。命令名为 `pgterm`，可以与原版 `pgcli` 并存。构建和运行均无需 Python、psql 或 libpq。

## 快速运行

在项目根目录运行以下命令。第一次执行会编译发布版。查看帮助无需连接数据库。

```sh
cargo run --release --locked -- --help
```

编译后可以直接运行 `./target/release/pgterm`。如果 PostgreSQL 在本机 5432 端口，使用下面的示例登录。把用户名和最后的数据库名换成自己的值，`-W` 会提示输入密码。进入后输入 `SELECT 1;` 验证连接，输入 `\q` 退出。

```sh
./target/release/pgterm -h 127.0.0.1 -p 5432 -U postgres -W postgres
```

若已配置 `PGHOST`、`PGPORT`、`PGDATABASE`、`PGUSER` 和 `.pgpass`，可以直接进入交互模式或执行单条查询。

```sh
./target/release/pgterm
./target/release/pgterm -t -c 'SELECT 21 * 2'
./target/release/pgterm -c '\T csv' -c 'SELECT 1 AS id'
```

## 构建和安装

准备 Rust 1.97 或更新版本、Cargo 和平台 C 工具链。Kerberos 认证使用系统 GSSAPI。macOS 需要 Xcode 命令行工具，Debian 和 Ubuntu 需要安装 `libclang-dev`、`libkrb5-dev` 和 `pkg-config`。

```sh
cargo build --release --locked
./target/release/pgterm --version
```

如需在任意目录直接用 `pgterm`，可以在项目根目录执行下列命令。确保 Cargo 的可执行文件目录（通常为 `~/.cargo/bin`）在 `PATH` 中。

```sh
cargo install --path . --locked
pgterm --help
```

## 与原版 pgcli 的性能对比

在 Apple M5 Pro 上，两个客户端连接同一个本地 PostgreSQL 16.14。每项交替运行各 10 次，取中位数。耗时从启动进程算到退出，包含建连、查询和格式化。下列查询的完整输出逐字节一致。

| 场景 | Python pgcli 4.7.1 | Rust pgterm 0.1.0 | 耗时比（pgcli ÷ pgterm） | 峰值内存（pgcli → pgterm） |
| --- | ---: | ---: | ---: | ---: |
| 新连接执行 `SELECT 1` | 323.50 ms | 11.63 ms | 27.80× | 78.79 → 9.41 MiB |
| 同一连接连续执行 100 条查询 | 463.30 ms | 39.45 ms | 11.74× | 79.14 → 9.60 MiB |
| 5 万行 × 5 列，psql 表格 | 844.80 ms | 36.87 ms | 22.91× | 138.77 → 32.78 MiB |
| 5 万行 × 5 列，CSV | 446.53 ms | 37.29 ms | 11.98× | 121.73 → 28.12 MiB |
| 5 万行 × 5 列，JSONL | 478.56 ms | 34.62 ms | 13.82× | 128.09 → 27.63 MiB |
| 20 万行 × 2 列，完整表格 | 1,293.53 ms | 93.42 ms | 13.85× | 256.76 → 76.52 MiB |

这些结果适用于命令行批处理。长连接可以摊薄启动开销，远程数据库的网络延迟和慢查询也会影响耗时比。更多场景、复测命令和测试条件见[性能记录](docs/performance.md)，可下载[原始样本](docs/pgcli-vs-pgterm.csv)复算。

## 交互操作

| 按键或命令 | 用途 |
| --- | --- |
| Tab | 打开补全菜单或移动到下一个候选 |
| F2 | 切换智能补全与前缀补全 |
| F3 | 切换多行输入 |
| F4 | 切换 Emacs 与 Vi 模式 |
| F5 | 切换执行计划。开启后使用 `EXPLAIN ANALYZE`，会实际执行 SQL |
| Ctrl-C | 清除当前输入或取消正在运行的查询 |
| Ctrl-R | 忽略大小写搜索历史。回车将选中内容放回输入区，再按回车执行 |
| `\e`、`\ef`、`\ev` | 用外部编辑器编辑 SQL、函数或视图。保存后回到输入区，确认才执行 |
| `\refresh` | 重新加载大小写文件并刷新补全目录 |
| `\do`、`\doS`、`\do+` | 列出运算符、包含系统运算符，或显示实现函数。可用 `\do pg_catalog.+` 查询加法 |
| `\dx+ plpg*` | 依名称筛选扩展并查看扩展对象 |
| `\c 数据库名` | 复用当前连接参数切库，保留 TLS 和 SSH 隧道 |
| `\?`、`\h`、`\q` | 查看命令、查看 SQL 帮助、退出 |

默认配置来自 [assets/pgclirc](assets/pgclirc)。新安装使用 `~/.config/pgterm/config`。如果尚未创建 `pgterm` 配置目录且已有 `~/.config/pgcli/`，则沿用旧目录中的配置、历史和大小写文件。设置 `XDG_CONFIG_HOME` 可以更换配置根目录。显式配置文件的优先级依次为 `--pgclirc`、`PGTERMRC`、`PGCLIRC`。

Bash 可在仓库根目录运行 `source ./pgterm-completion.bash` 加载[补全脚本](pgterm-completion.bash)。安装命令后也可以用 `eval "$(pgterm --completions bash)"`。选项、服务名和别名在本地补全。用户名和库名可通过 PostgreSQL 获取。终端 IPython 的 `%pgterm` 由[可选 Rust 扩展](extensions/ipython/README.md)提供。

## 执行和连接

- 默认 `row_limit = 1000`。交互、标准输入、`-c` 和 `-f` 对不含显式 `LIMIT` 的普通 `SELECT` 限制显示行数。`--row-limit 0` 关闭限制。客户端仍读取完整协议响应，保留错误和事务状态。要减少服务端工作量和传输量，请在 SQL 中指定 `LIMIT`。
- `on_error = STOP` 在 SQL 失败或取消后停止批次。`RESUME` 忽略大小写。事务中途断线时会终止剩余批次，避免在新连接上意外提交。开启 `auto_retry_closed_connection` 时，连接在提交请求前已关闭、或语句符合简单查询重试条件时最多自动重试一次。结果未知的写操作需要交互确认。
- 配置中的 `log_file` 和 `log_level` 控制诊断日志。`--log-file` 和 `\o` 记录查询及其结果。`hide_named_query_text = True` 隐藏展开后的命名查询，出错时只报告 SQLSTATE。返回的数据仍会写入结果文件。
- TLS 支持 `sslcrl`、`sslcrldir` 和默认的 `~/.postgresql/root.crl`。加密的 PKCS#8 客户端私钥可使用 `sslpassword` 或终端口令提示。SSH 可以通过 [known_hosts](https://man.openbsd.org/sshd.8#SSH_KNOWN_HOSTS_FILE_FORMAT) 中匹配的 `@cert-authority` 验证主机证书。证书须明确列出目标主机名。
- GSSAPI 登录使用现有 Kerberos 票据，服务名由 `krbsrvname` 设置。传输加密使用 TLS。`gssencmode=require` 会返回错误。认证方式可以用 `require_auth` 限制。
- OAuth 连接要求显式 `sslmode=verify-full`。可提供 `oauth_token` 或环境变量 `PGOAUTH_TOKEN`，也可配置 `oauth_issuer`、`oauth_client_id` 以及可选的 `oauth_client_secret` 和 `oauth_scope` 启动[设备授权](https://www.rfc-editor.org/rfc/rfc8628.html)。签发方元数据使用 HTTPS。参见 [PostgreSQL 连接参数](https://www.postgresql.org/docs/18/libpq-connect.html)和[驱动说明](vendor/tokio-postgres/PGCLI.md)。
- 建议使用受权限保护的服务配置、`.pgpass` 或交互输入密码。Unix 版本会在启动时从进程参数中替换识别出的密码和令牌。直接输入敏感参数仍可能留在 shell 历史中，也可能在进程刚启动时短暂可见。

## 开发

根目录的 [Cargo.toml](Cargo.toml) 管理 CLI、六个库和独立的 IPython 扩展，共用 `Cargo.lock`。在根目录运行下列检查。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo test --locked -p tokio-postgres --lib
cargo bench --locked --bench hot_paths
```

数据库测试使用仅监听本机回环地址的一次性 PostgreSQL 16 容器。先运行普通测试以缓存依赖，再准备 Docker、OpenSSL、OpenSSH 和 Bash。

```sh
./scripts/check-postgres.sh
./crates/connection/check-postgres.sh
```

真实 Kerberos 测试需要 MIT Kerberos 的客户端与 KDC 工具。管理库测试需要本机 PgBouncer，可通过 `PGBOUNCER` 指定可执行文件。两个测试都使用临时配置。连接脚本中的 OAuth 测试使用本地 TLS 协议服务和 HTTPS 签发方模拟器。

```sh
./vendor/tokio-postgres/check-gss.sh
cargo test --locked --test pgbouncer -- --ignored
```

命令行回放比对标准输出、标准错误和退出码，包含 84 条离线样例与 88 条数据库样例。补全回放包含 2,577 次输入，SQL 分析回放包含 1,372 条样例。性能测量方法及结果见[性能记录](docs/performance.md)。

| 目录 | 职责 |
| --- | --- |
| [src](src) | 命令行参数、配置、查询执行和执行计划 |
| [src/session](src/session) | 批处理、交互会话、取消、分页和文件输出 |
| [src/output](src/output) | 结果格式化、表格布局、CSV、JSONL 和 SQL 导出 |
| [crates/connection](crates/connection) | 连接参数、认证、TLS、SSH 和钥匙串 |
| [crates/completion](crates/completion) | 目录快照、候选检索和历史排序 |
| [crates/sql-analysis](crates/sql-analysis) | 分词、CTE、表引用和危险语句检查 |
| [crates/sql-literals](crates/sql-literals) | 内嵌 PostgreSQL 词库 |
| [crates/terminal](crates/terminal) | 终端编辑、高亮、补全菜单和底栏 |
| [crates/special](crates/special) | 元命令、COPY、命名查询和 SQL 帮助 |

修复清单和测试范围见[兼容性记录](docs/compatibility.md)。切库、重连、输入编辑、日志和格式化的回归测试见 [CLI 用例](tests/cli)。不限行的查询仍在内存中保留显示行和输出文本，导出大表时请留意可用内存。

## 来源与许可

本项目沿用 [pgcli](https://github.com/dbcli/pgcli) 的命令习惯、默认配置、词库和兼容性样例，保留[原作者名单](AUTHORS)和 [BSD 许可](LICENSE.txt)。其他数据随模块保留其许可，包括 [pgspecial](crates/special/License-pgspecial.txt)、[sqlparse](crates/sql-analysis/data/LICENSE-sqlparse) 和 [Pygments](crates/terminal/data/LICENSE-pygments)。本地依赖的修改说明见 [Reedline](vendor/reedline/PGCLI.md) 和 [tokio-postgres](vendor/tokio-postgres/PGCLI.md)。
