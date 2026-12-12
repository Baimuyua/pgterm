# pgcli (Rust)

面向 macOS 和 Linux 的交互式 PostgreSQL 客户端。支持 SQL 高亮、实时补全、查询历史、执行计划、批处理和多种结果格式。可执行文件名为 `pgcli`，采用独立版本号。构建和运行均无需 Python、psql 或 libpq。

## 构建和运行

准备 Rust 1.97 或更新版本、Cargo 和平台 C 工具链。在项目根目录执行以下命令。

```sh
cargo build --release --locked
./target/release/pgcli --version
./target/release/pgcli --help
```

连接本机 PostgreSQL 时，把示例中的数据库名和用户换成自己的值。连接也可以使用 `PGHOST`、`PGPORT`、`PGDATABASE`、`PGUSER` 和 `.pgpass`。

```sh
./target/release/pgcli -h 127.0.0.1 -p 5432 -U postgres postgres
./target/release/pgcli -t -c 'SELECT 21 * 2'
./target/release/pgcli -c '\T csv' -c 'SELECT 1 AS id'
```

运行 `cargo install --path . --locked` 可将该二进制安装到 Cargo 的可执行文件目录。若已有同名命令，可直接使用上面的构建路径。

## 交互操作

| 按键或命令 | 用途 |
| --- | --- |
| Tab | 打开补全菜单或移动到下一个候选 |
| F2 | 切换智能补全与前缀补全 |
| F3 | 切换多行输入 |
| F4 | 切换 Emacs 与 Vi 模式 |
| F5 | 切换执行计划。开启后使用 `EXPLAIN ANALYZE`，会实际执行 SQL |
| Ctrl-C | 清除当前输入或取消正在运行的查询 |
| `\?`、`\h`、`\q` | 查看命令、查看 SQL 帮助、退出 |

默认配置来自 [assets/pgclirc](assets/pgclirc)。程序沿用 pgcli 的用户配置和历史目录，默认配置路径为 `~/.config/pgcli/config`。可用 `--pgclirc` 或 `PGCLIRC` 指定配置文件，用 `XDG_CONFIG_HOME` 隔离配置和历史。

## 开发

根目录的 [Cargo.toml](Cargo.toml) 管理 CLI 和六个库，共用 `Cargo.lock`。在根目录运行下列检查。

```sh
cargo fmt --all -- --check
cargo clippy --workspace --locked --all-targets -- -D warnings
cargo test --workspace --locked
cargo bench --locked --bench hot_paths
```

数据库测试使用仅监听本机回环地址的一次性 PostgreSQL 16 容器。先运行普通测试以缓存依赖，再准备 Docker、OpenSSL、OpenSSH 和 Bash。

```sh
./scripts/check-postgres.sh
./crates/connection/check-postgres.sh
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

当前未实现 GSSAPI、OAuth、TLS 证书撤销列表和加密 TLS 客户端私钥。大型查询仍会在内存中保留结果集，导出时请留意可用内存。

## 来源与许可

本项目沿用 [pgcli](https://github.com/dbcli/pgcli) 的命令习惯、默认配置、词库和兼容性样例，保留[原作者名单](AUTHORS)和 [BSD 许可](LICENSE.txt)。其他数据随模块保留其许可，包括 [pgspecial](crates/special/License-pgspecial.txt)、[sqlparse](crates/sql-analysis/data/LICENSE-sqlparse) 和 [Pygments](crates/terminal/data/LICENSE-pygments)。本地依赖的修改说明见 [Reedline](vendor/reedline/PGCLI.md) 和 [tokio-postgres](vendor/tokio-postgres/PGCLI.md)。
