//! Adapt a completed result to ipython-sql without submitting its SQL twice.
use pgterm::output::Table;
use pyo3::{
    prelude::*,
    types::{PyList, PyTuple},
};

#[pyclass(frozen)]
struct Rows {
    headers: Vec<String>,
    rows: Py<PyList>,
}

#[pymethods]
impl Rows {
    #[getter]
    fn returns_rows(&self) -> bool {
        true
    }

    fn keys(&self) -> &[String] {
        &self.headers
    }

    fn fetchall<'py>(&self, py: Python<'py>) -> Bound<'py, PyList> {
        self.rows.bind(py).clone()
    }

    fn fetchmany<'py>(&self, py: Python<'py>, size: usize) -> Bound<'py, PyList> {
        self.rows.bind(py).get_slice(0, size)
    }
}

fn cell(
    py: Python<'_>,
    cast: Option<&Bound<'_, PyAny>>,
    oid: u32,
    value: Option<String>,
) -> PyResult<Py<PyAny>> {
    let Some(value) = value else {
        return Ok(py.None());
    };
    // PostgreSQL text booleans are already normalized for terminal display.
    if oid == 16 {
        return Ok((value == "True")
            .into_pyobject(py)?
            .to_owned()
            .into_any()
            .unbind());
    }
    if let Some(cast) = cast {
        return Ok(cast.call1((oid, value))?.unbind());
    }
    match oid {
        20 | 21 | 23 | 26 => Ok(py
            .import("builtins")?
            .call_method1("int", (value,))?
            .unbind()),
        700 | 701 => Ok(py
            .import("builtins")?
            .call_method1("float", (value,))?
            .unbind()),
        1700 => Ok(py
            .import("decimal")?
            .call_method1("Decimal", (value,))?
            .unbind()),
        _ => Ok(value.into_pyobject(py)?.into_any().unbind()),
    }
}

pub(super) fn convert(
    py: Python<'_>,
    conn: &Bound<'_, PyAny>,
    table: Table,
) -> PyResult<Py<PyAny>> {
    let shell = py.import("IPython")?.call_method0("get_ipython")?;
    let config = shell
        .call_method1("find_line_magic", ("sql",))?
        .getattr("__self__")?;
    let autolimit = config.getattr("autolimit")?.extract::<usize>()?;
    let limit = if autolimit == 0 {
        table.rows.len()
    } else {
        autolimit
    };
    let rows = PyList::empty(py);
    // Reuse the host driver's type adapters for dates, arrays and user types.
    let cursor = conn
        .getattr("internal_connection")?
        .getattr("connection")?
        .call_method0("cursor")?;
    let cast = cursor.getattr("cast").ok();
    for row in table.rows.into_iter().take(limit) {
        let cells = row
            .into_iter()
            .zip(&table.types)
            .map(|(s, &oid)| cell(py, cast.as_ref(), oid, s))
            .collect::<PyResult<Vec<_>>>()?;
        rows.append(PyTuple::new(py, cells)?)?;
    }
    cursor.call_method0("close")?;
    let proxy = Rows {
        headers: table.headers,
        rows: rows.unbind(),
    };
    let result = py
        .import("sql.run")?
        .call_method1("ResultSet", (proxy, &config))?;
    if config.getattr("autopandas")?.is_truthy()? {
        return Ok(result.call_method0("DataFrame")?.unbind());
    }
    Ok(result.unbind())
}
