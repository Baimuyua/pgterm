use super::Output;
use crate::catalog::db_error;
use pgterm_sql_analysis::lexer::{Kind, tokenize};
use postgres::Client;
use std::{
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

#[derive(Debug)]
struct CopyPlan {
    sql: String,
    path: Option<PathBuf>,
    input: bool,
}

fn plan(pattern: &str) -> Result<CopyPlan, String> {
    let tokens = tokenize(pattern);
    let mut depth = 0usize;
    let mut direction = None;
    for (i, token) in tokens.iter().enumerate() {
        match token.text {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            ";" if depth == 0 => return Err("Expected one COPY statement.".into()),
            _ if depth == 0 && (token.is("TO") || token.is("FROM")) => {
                direction = Some(i);
                break;
            }
            _ => (),
        }
    }
    let i = direction.ok_or(r"Missing keyword in \copy command. Either TO or FROM is required.")?;
    let input = tokens[i].is("FROM");
    let stream = if input { "STDIN" } else { "STDOUT" };
    let filename = tokens[i + 1..]
        .iter()
        .find(|t| !matches!(t.kind, Kind::Whitespace | Kind::Comment))
        .ok_or(r"Missing keyword in \copy command. Either TO or FROM is required.")?;
    let path = if let Some(name) = filename
        .text
        .strip_prefix('\'')
        .and_then(|s| s.strip_suffix('\''))
    {
        let name = name.replace("''", "'");
        Some(if let Some(rest) = name.strip_prefix("~/") {
            PathBuf::from(std::env::var_os("HOME").ok_or("HOME is not set")?).join(rest)
        } else {
            PathBuf::from(name)
        })
    } else if filename.is(stream) {
        None
    } else {
        return Err("Enclose filename in single quotes".into());
    };
    let tail = &pattern[filename.end..];
    Ok(CopyPlan {
        sql: format!("COPY {}{stream}{tail}", &pattern[..filename.start]),
        path,
        input,
    })
}

fn file_error(path: &Path, error: io::Error) -> String {
    let Some(code) = error.raw_os_error() else {
        return format!("{}: {error}", path.display());
    };
    let message = error.to_string();
    let reason = message.split(" (os error ").next().unwrap_or(&message);
    format!("[Errno {code}] {reason}: '{}'", path.display())
}

// pgspecial opens local input in text mode (UTF-8, universal newlines).
// Carry incomplete code points and CRLF across reads without loading the file.
fn copy_text(mut source: impl Read, mut sink: impl Write) -> Result<(), String> {
    let mut bytes = [0u8; 8192];
    let mut buffered = 0;
    let mut previous_cr = false;
    loop {
        let n = source
            .read(&mut bytes[buffered..])
            .map_err(|e| e.to_string())?;
        buffered += n;
        let valid = match std::str::from_utf8(&bytes[..buffered]) {
            Ok(_) => buffered,
            Err(error) if error.error_len().is_none() && n != 0 => error.valid_up_to(),
            Err(error) => {
                let i = error.valid_up_to();
                let reason = if error.error_len().is_none() {
                    "unexpected end of data"
                } else if (0xc2..=0xf4).contains(&bytes[i]) {
                    "invalid continuation byte"
                } else {
                    "invalid start byte"
                };
                let end = i + error.error_len().unwrap_or(buffered - i);
                let span = if end == i + 1 {
                    format!("byte 0x{:02x} in position {i}", bytes[i])
                } else {
                    format!("bytes in position {i}-{}", end - 1)
                };
                return Err(format!("'utf-8' codec can't decode {span}: {reason}"));
            }
        };
        if n == 0 {
            return Ok(());
        }
        let mut written = 0;
        for index in 0..valid {
            let byte = bytes[index];
            if !(previous_cr && byte == b'\n') {
                bytes[written] = if byte == b'\r' { b'\n' } else { byte };
                written += 1;
            }
            previous_cr = byte == b'\r';
        }
        sink.write_all(&bytes[..written])
            .map_err(|e| e.to_string())?;
        bytes.copy_within(valid..buffered, 0);
        buffered -= valid;
    }
}

pub(crate) fn run(client: &mut Client, pattern: &str) -> Result<Output, String> {
    let request = plan(pattern)?;
    if request.input {
        let file = request
            .path
            .as_deref()
            .map(|p| File::open(p).map_err(|e| file_error(p, e)))
            .transpose()?;
        let mut writer = client.copy_in(&request.sql).map_err(db_error)?;
        let transfer = if let Some(file) = file {
            copy_text(file, &mut writer)
        } else {
            io::copy(&mut io::stdin().lock(), &mut writer)
                .map(|_| ())
                .map_err(|e| e.to_string())
        };
        if let Err(error) = transfer {
            // Dropping queues CopyFail. The synchronous client only drives
            // the connection while a request is active, so flush it before
            // returning to the prompt or the server keeps the table locked.
            drop(writer);
            let _ = client.check_connection();
            return Err(error);
        }
        let count = writer.finish().map_err(db_error)?;
        Ok(Output::message(format!("COPY {count}")))
    } else {
        let mut sink: Box<dyn Write> = match &request.path {
            Some(p) => Box::new(File::create(p).map_err(|e| file_error(p, e))?),
            None => Box::new(io::stdout().lock()),
        };
        let mut reader = client.copy_out(&request.sql).map_err(db_error)?;
        if let Err(error) = io::copy(&mut reader, &mut sink) {
            drop(reader);
            let _ = client.check_connection();
            return Err(error.to_string());
        }
        sink.flush().map_err(|e| e.to_string())?;
        // The reference COPY OUT cursor has no status and pgcli displays
        // nothing after the data, which matters when stdout is the target.
        Ok(Output::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_does_not_confuse_query_and_local_path() {
        let item = plan("(SELECT 'to' FROM t) TO 'a file.csv' WITH (FORMAT csv, HEADER)").unwrap();
        assert_eq!(item.path, Some("a file.csv".into()));
        assert_eq!(
            item.sql,
            "COPY (SELECT 'to' FROM t) TO STDOUT WITH (FORMAT csv, HEADER)"
        );
        assert!(plan("t FROM stdin").unwrap().input);
        assert!(plan("t TO invalid").is_err());
        assert!(plan("t TO PROGRAM 'false'").is_err());
    }

    #[test]
    fn text_files_preserve_unicode_across_buffer_boundaries() {
        let text = format!("{}北京\r\nnext\rthird\n", "x".repeat(8191));
        let mut output = Vec::new();
        copy_text(text.as_bytes(), &mut output).unwrap();
        assert_eq!(
            output,
            format!("{}北京\nnext\nthird\n", "x".repeat(8191)).as_bytes()
        );
        let invalid = copy_text(&b"PGCOPY\n\xff"[..], Vec::new()).unwrap_err();
        assert_eq!(
            invalid,
            "'utf-8' codec can't decode byte 0xff in position 7: invalid start byte"
        );
    }
}
