# 终端 IPython 的 %pgterm

这是一个用 Rust 和 PyO3 编写的可选扩展。它在当前终端启动与独立 CLI 相同的编辑器和查询会话。独立 CLI 的构建与运行不需要安装本扩展或 Python。

在项目根目录构建。示例将 IPython 和 ipython-sql 安装到隔离的虚拟环境。

```sh
python3 -m venv target/ipython-env
target/ipython-env/bin/pip install -r extensions/ipython/requirements-test.txt
./extensions/ipython/build.sh --release
PYTHONPATH="$PWD/target/ipython" target/ipython-env/bin/ipython
```

在终端 IPython 中运行以下两行。也可以直接运行 `%pgterm` 使用当前 ipython-sql 连接。示例假定已通过 `.pgpass` 等方式提供连接凭据。

```ipython
%load_ext pgterm.magic
%pgterm postgresql+psycopg2://postgres@127.0.0.1/postgres
```

原有的 `%load_ext pgcli.magic` 入口仍然可用。如果没有同名命令，扩展还会注册 `%pgcli` 作为别名。

进入后输入 SQL，用 `\q` 或 Ctrl-D 返回 IPython。同一个 ipython-sql 连接会复用一个独立的 Rust 数据库会话。两者各有自己的事务。退出时交回最后一个成功的可见查询结果，保留 pgterm 行数限制和 ipython-sql 的 `autolimit`。扩展直接传递已取得的行，不会为了获取结果再次执行 SQL。写入、失败、隐藏查询和执行计划不返回数据。需要真实终端，暂不支持浏览器中的 Notebook。

用独立 PostgreSQL 容器运行[终端集成测试](../../tests/ipython.rs)。测试通过会话私有序列检查连接复用、重复执行和失败后返回旧数据的情况。

```sh
PGCLI_TEST_IPYTHON="$PWD/target/ipython-env/bin/ipython" ./scripts/check-postgres.sh
```
