# 性能测量

在 macOS ARM64、Rust 1.100.1 下对比同一份 Rust 实现优化前后的发布构建。基线已经使用新的工作区和同一组运行依赖。时间单位以表头为准，数值越小越好。

## 本地 PostgreSQL 查询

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
    /usr/bin/time -l ./target/release/pgterm -c "\\T $format" -c "$query" >/dev/null
done
```

## 进程内基准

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

## 实现和取舍

- [格式化](../src/output.rs) 用 `Cow<str>` 借用未变更的字段。CSV、JSONL 和纵向输出直接向结果缓冲区写入，JSON 键只编码一次。对齐表格仍需先测列宽，整个结果集及最终输出仍需放入内存。
- [补全索引](../crates/completion/src/index.rs) 用 `OnceLock` 按需保存大小写归一后的名称和首字母，目录替换时一并丢弃。前缀查询通过有序切片的 `partition_point` 查找起点。索引会占用额外内存。
- [历史排序](../crates/completion/src/history.rs) 按首字符查找潜在关键词，保留多词关键词和重叠匹配。[共享词库](../crates/sql-literals/src/lib.rs) 由高亮和补全共用。
- [SQL 分词](../crates/sql-analysis/src/lexer.rs) 通过迭代器返回借用原文的词元，复用大小写转换缓冲区。需要随机访问的解析器仍可收集成向量。[危险语句策略](../crates/sql-analysis/src/warnings.rs) 在创建会话时解析一次。

## 兼容性修复后的复测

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
