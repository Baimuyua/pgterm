//! An opt-in IPython entry point backed by the same Rust session as pgterm.
#![cfg(feature = "extension-module")]

mod result;
use pgterm::Interactive;
use pyo3::{
    exceptions::{PyRuntimeError, PyTypeError},
    prelude::*,
    types::PyDict,
};
use std::sync::Mutex;

#[pyclass(frozen)]
struct CachedSession(Mutex<Interactive>);

#[pyfunction]
fn load_ipython_extension(shell: &Bound<'_, PyAny>) -> PyResult<()> {
    if shell.call_method1("find_line_magic", ("sql",))?.is_none() {
        shell.call_method1("run_line_magic", ("load_ext", "sql"))?;
    }
    let function = wrap_pyfunction!(pgterm_line_magic, shell.py())?;
    shell.call_method1("register_magic_function", (&function, "line", "pgterm"))?;
    if shell.call_method1("find_line_magic", ("pgcli",))?.is_none() {
        shell.call_method1("register_magic_function", (function, "line", "pgcli"))?;
    }
    Ok(())
}

fn connection<'py>(py: Python<'py>, line: &str) -> PyResult<Bound<'py, PyAny>> {
    let descriptor = py
        .import("sql.parse")?
        .call_method1("parse", (line, PyDict::new(py)))?
        .get_item("connection")?;
    let class = py.import("sql.connection")?.getattr("Connection")?;
    if class.hasattr("get")? {
        return class.call_method1("get", (descriptor,));
    }
    match class.call_method1("set", (&descriptor, false)) {
        Err(e) if e.is_instance_of::<PyTypeError>(py) => class.call_method1("set", (descriptor,)),
        other => other,
    }
}

fn url(conn: &Bound<'_, PyAny>) -> PyResult<String> {
    let url = conn.getattr("url")?;
    let kwargs = PyDict::new(conn.py());
    kwargs.set_item("drivername", "postgresql")?;
    let update = if url.hasattr("set")? {
        "set"
    } else {
        "_replace"
    };
    let url = url.call_method(update, (), Some(&kwargs))?;
    if url.hasattr("render_as_string")? {
        url.call_method1("render_as_string", (false,))?.extract()
    } else {
        url.str()?.extract()
    }
}

#[pyfunction]
fn pgterm_line_magic(py: Python<'_>, line: &str) -> PyResult<Option<Py<PyAny>>> {
    let conn = connection(py, line)?;
    let cached = if conn.hasattr("_pgterm")? {
        conn.getattr("_pgterm")?.cast_into::<CachedSession>()?
    } else {
        let uri = url(&conn)?;
        let session = py
            .detach(move || Interactive::connect(uri))
            .map_err(PyRuntimeError::new_err)?;
        let cache = Bound::new(py, CachedSession(Mutex::new(session)))?;
        conn.setattr("_pgterm", &cache)?;
        cache
    };
    println!("Connected: {}", conn.getattr("name")?.str()?);
    let session = &cached.get().0;
    let table = py
        .detach(|| {
            session
                .try_lock()
                .map_err(|_| "pgterm is already running".to_owned())?
                .run()
        })
        .map_err(PyRuntimeError::new_err)?;
    table
        .map(|table| result::convert(py, &conn, table))
        .transpose()
}

#[pymodule]
fn magic(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(load_ipython_extension, module)?)?;
    module.add_function(wrap_pyfunction!(pgterm_line_magic, module)?)?;
    Ok(())
}
