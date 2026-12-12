# 性能测量

## 与原版 Python pgcli 的对比

2026-12-13 在同一台机器上测试迁移前的 pgcli 和 pgterm。输出 5 万行 psql 表格时，耗时中位数从 **844.80 ms 降到 36.87 ms**，客户端峰值内存从 **138.77 MiB 降到 32.78 MiB**。这是一次命令从启动到退出的总耗时，包含 Python 解释器启动和模块加载。已打开的交互会话不会在每条 SQL 前重复启动客户端。

| 场景 | pgcli (ms) | pgterm (ms) | 耗时比 | pgcli 峰值 (MiB) | pgterm 峰值 (MiB) | 峰值降幅 |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 启动并显示 `--version`，不连接数据库 | 308.89 | 7.08 | 43.65× | 75.84 | 7.05 | 90.7% |
| 新连接执行 `SELECT 1` | 323.50 | 11.63 | 27.80× | 78.79 | 9.41 | 88.1% |
| 同一连接连续执行 100 条查询 | 463.30 | 39.45 | 11.74× | 79.14 | 9.60 | 87.9% |
| 5 万行 × 5 列，psql 表格 | 844.80 | 36.87 | 22.91× | 138.77 | 32.78 | 76.4% |
| 5 万行 × 5 列，CSV | 446.53 | 37.29 | 11.98× | 121.73 | 28.12 | 76.9% |
| 5 万行 × 5 列，JSONL | 478.56 | 34.62 | 13.82× | 128.09 | 27.63 | 78.4% |
| 20 万行 × 2 列，完整表格 | 1,293.53 | 93.42 | 13.85× | 256.76 | 76.52 | 70.2% |
| 20 万行 × 2 列，仅显示前 1,000 行 | 280.95 | 47.87 | 5.87× | 101.35 | 9.80 | 90.3% |

表中每个数值取自[原始样本](pgcli-vs-pgterm.csv)的 10 轮配对测量。耗时比为 pgcli 耗时中位数除以 pgterm 耗时中位数，峰值降幅为 1 减去 pgterm 与 pgcli 的峰值内存中位数之比。先用未舍入值计算，再四舍五入。单次测量有波动，例如 5 万行表格的 pgterm 耗时范围为 31.17–43.67 ms。

### 环境和方法

- 主机为 Apple M5 Pro、64 GiB 内存、macOS 27.2.1 arm64。两个客户端都在主机运行，经 `127.0.0.1` 连接同一个临时 PostgreSQL 16.14 容器（`postgres:16-alpine`，arm64，数据目录使用 tmpfs）。测试连接关闭 TLS。
- Python 基线取自迁移前的 [dbcli/pgcli 源码 8b3b281f](https://github.com/dbcli/pgcli/tree/8b3b281fc692f5732a262b3aa95d57add8fea438)，版本标为 4.7.1。使用 CPython 3.14.7、psycopg 3.3.10 的 binary 实现、cli-helpers 2.15.7、tabulate 0.10.0、sqlparse 0.6.1。Rust 使用 [pgterm 0.1.0 的客户端代码 3acc5e5](https://github.com/Baimuyua/pgterm/tree/3acc5e540f5e21c12de9d34e40db7b275c76a1ad) 和 Rust 1.100.1，按 Cargo 的 bench 配置优化编译。
- 双方使用同一份临时配置，关闭钥匙串、时区调整、计时显示、分页和应用日志。每项各预热一次。7 组 SQL 均检查返回状态、语句数、行数标记和完整标准输出，输出逐字节相同才开始计时。`--version` 单独记录版本号。
- 每轮各启动一个新客户端进程，奇数轮 pgcli 先跑，偶数轮 pgterm 先跑。用 Rust `Instant` 计时，标准输出写入 `/dev/null`，包含建连、服务端执行、传输、客户端格式化和写出。每个样本使用独立父进程，通过 `getrusage(RUSAGE_CHILDREN)` 读取客户端峰值 RSS。编译、容器启动、父进程启动、结果校验和终端绘制均在计时范围外。
- 批处理用一个 `-c` 顺序执行 `SELECT 1;` 至 `SELECT 100;`。5 万行查询包含整数、中文、带逗号和引号的文本、NULL、布尔值和以分为单位的整数金额。20 万行查询每行包含一个整数和 64 字节文本。仅最后一项启用客户端行数限制，两端仍接收全部 20 万行。其他查询显式设置 `--row-limit 0`。

预跑时发现，`1234.56::float8` 在这套 pgcli 环境的 JSONL 中输出为字符串 `"1234.56"`，pgterm 输出为数字 `1234.56`。这组不等价的输出未纳入比较。表中三种 5 万行格式统一使用 `123456 AS cents`。下文 Rust 版本之间的历史测试使用浮点列，数据集与这里有区别。

### 复测

准备项目构建环境、Docker、OpenSSL、Bash 和原版 Python pgcli。在仓库根目录执行以下命令，默认使用 `PATH` 里的 `pgcli`。如需指定版本，将 `PGCLI_BIN` 设为原版可执行文件的绝对路径。精确复测应使用上面的源码提交，同版本号的发行包可能有代码差异。

```sh
./scripts/check-postgres.sh --compare-pgcli > pgcli-vs-pgterm.csv
```

[脚本](../scripts/check-postgres.sh)创建只监听本机回环地址的临时数据库，退出时停止并移除容器。[查询与统计代码](../benches/compare_pgcli/main.rs)向标准错误输出版本、校验结果和中位数，向标准输出写入 80 行配对样本及表头。[计时与内存采样](../benches/compare_pgcli/measure.rs)只在基准中使用。正常构建和运行 pgterm 无需安装 Python 或 pgcli。

还用 Homebrew 安装的 pgcli 4.7.1 跑了上述默认命令。该环境使用 CPython 3.15.2、psycopg 3.3.6 的 Python 实现和 cli-helpers 2.15.1。7 组 SQL 的完整输出同样通过校验。由于源码和依赖有差异，这批[独立复测样本](pgcli-homebrew-vs-pgterm.csv)单独保留，未混入上表。

## pgterm 自身优化前后

在 macOS ARM64、Rust 1.100.1 下对比同一份 Rust 实现优化前后的发布构建。基线已经使用新的工作区和同一组运行依赖。时间单位以表头为准，数值越小越好。

### 本地 PostgreSQL 查询

一次执行一个客户端进程，通过回环地址连接临时 PostgreSQL 16。每种格式先各跑一次并比对完整标准输出的 SHA-256，再交替执行两个版本，各测 9 次取中位数。计时包含启动、连接、查询、取数、格式化和将结果写入 `/dev/null` 的时间。峰值常驻内存来自 macOS 的 `/usr/bin/time -l`。三种格式的输出分别与各自基线一致。

| 5 万行 × 5 列 | 原耗时 (ms) | 优化后 (ms) | 原峰值 (MiB) | 优化后 (MiB) |
| --- | ---: | ---: | ---: | ---: |
| psql 表格 | 62.84 | 42.80 | 57.45 | 45.98 |
| CSV | 58.57 | 37.05 | 56.34 | 38.28 |
| JSONL | 67.23 | 38.75 | 61.41 | 38.39 |

测试配置关闭了钥匙串、本地时区调整、计时显示和应用日志。复测时先将 PostgreSQL 连接环境变量指向自己的测试实例。下列命令用于单次采样。

```sh
cargo build --release --locked
query=$(cat <<'SQL'
SELECT n AS id, '上海' AS city,
       CASE WHEN n % 5 <> 0 THEN 'item, "' || n || '"' END AS note,
       TRUE AS active, 1234.56::float8 AS total
FROM generate_series(1, 50000) AS n
SQL
)
for format in psql csv jsonl; do
    /usr/bin/time -l ./target/release/pgterm --row-limit 0 -c "\\T $format" -c "$query" >/dev/null
done
```

### 进程内基准

运行 `cargo bench --locked --bench hot_paths`。基准代码见 [hot_paths.rs](../benches/hot_paths.rs)。每项先预热，自动选择使单批耗时至少达到 15 毫秒的迭代次数，再取 9 批平均单次耗时的中位数。数据构造和数据库 I/O 在计时范围之外。

| 操作 | 原耗时 (µs) | 优化后 (µs) |
| --- | ---: | ---: |
| 1 万行 psql 表格 | 4,839.43 | 1,356.93 |
| 1 万行 CSV | 4,008.78 | 434.04 |
| 1 万行 JSONL | 5,409.24 | 544.02 |
| 1 万行纵向显示 | 5,422.96 | 595.63 |
| 1 万张表，智能补全 | 1,487.18 | 255.39 |
| 1 万张表，前缀补全 | 276.84 | 1.62 |
| 加载 100 条历史记录 | 404.73 | 53.80 |
| 扫描 1,000 条 SQL | 276.23 | 233.00 |

补全使用 `orders_00000` 至 `orders_09999` 和输入 `SELECT * FROM orders_098`。测试测量索引建好后的重复查询。首次补全、目录刷新后重建索引、短前缀返回大量候选时的耗时会有差异。网络延迟、服务端负载和客户端终端重绘也会影响用户实际等待的时间。

### 实现和取舍

- [格式化](../src/output.rs) 用 `Cow<str>` 借用未变更的字段。CSV、JSONL 和纵向输出直接向结果缓冲区写入，JSON 键只编码一次。对齐表格仍需先测列宽，整个结果集及最终输出仍需放入内存。
- [补全索引](../crates/completion/src/index.rs) 用 `OnceLock` 按需保存大小写归一后的名称和首字母，目录替换时一并丢弃。前缀查询通过有序切片的 `partition_point` 查找起点。索引会占用额外内存。
- [历史排序](../crates/completion/src/history.rs) 按首字符查找潜在关键词，保留多词关键词和重叠匹配。[共享词库](../crates/sql-literals/src/lib.rs) 由高亮和补全共用。
- [SQL 分词](../crates/sql-analysis/src/lexer.rs) 通过迭代器返回借用原文的词元，复用大小写转换缓冲区。需要随机访问的解析器仍可收集成向量。[危险语句策略](../crates/sql-analysis/src/warnings.rs) 在创建会话时解析一次。

### 兼容性修复后的复测

2026-12-13 在 macOS arm64、Rust 1.100.1 和本机临时 PostgreSQL 16 上，对比本项目初始提交 `27f2655` 的发布构建与本轮修改。与上面的五列查询分开测量。查询包含一个整数和 64 字节的文本。关闭日志、计时、钥匙串和本地时区设置，使用默认 psql 表格。各版本先运行一次检查结果，再交替运行 9 次，表中为中位数。耗时包含客户端启动、连接、查询、读写及 `/usr/bin/time -l` 包装开销。

| 返回行数 | 客户端上限 | 初始耗时 (ms) | 本轮耗时 (ms) | 初始峰值 (MiB) | 本轮峰值 (MiB) |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 20,000 | 无 | 18.5 | 18.5 | 19.39 | 17.84 |
| 200,000 | 无 | 100.9 | 86.2 | 109.67 | 76.66 |
| 200,000 | 1,000 | 97.8 | 39.8 | 109.69 | 10.03 |

两组不限行测试的标准输出 SHA-256 分别与初始版本一致。20 万行不限行时，耗时降低约 14.6%，峰值内存降低约 30.1%。最后一行包含行为修复的收益，初始版本错误地打印了 20 万行，本轮打印前 1,000 行并给出限制提示。两个版本都接收服务器发送的全部行。该行不能用于比较等量数据的格式化速度。

```sh
for rows in 20000 200000; do
    sql="SELECT v, repeat('x',64) AS text FROM generate_series(1,$rows) v"
    /usr/bin/time -l ./target/release/pgterm --row-limit 0 -c "$sql" >/dev/null
done
/usr/bin/time -l ./target/release/pgterm --row-limit 1000 -c "$sql" >/dev/null
```

[协议读取](../vendor/tokio-postgres/src/row_limit.rs)随到随解码，按结果集转移行缓冲区所有权。超过上限后跳过数据行的分配，继续处理错误、命令标签和事务状态。[对齐输出](../src/output.rs)把借用的字段放在连续缓冲区中，减少每行的小块分配。[JSONL](../src/output/json.rs)按列缓存转义后的键、分隔符和类型。补全的[后台刷新](../src/session/refresh.rs)最多运行一个读取任务，只保留最新的待执行请求。

同一组进程内基准中，1 万行 psql 表格耗时从 1,386.40 降至 1,266.76 µs，CSV 从 467.56 降至 447.27 µs，JSONL 从 585.49 降至 500.60 µs，纵向输出从 624.70 降至 601.61 µs。数值会随机器负载变化。
