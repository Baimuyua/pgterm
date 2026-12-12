//! Remove connection credentials from the live process title. Re-exec only
//! when necessary. The original arguments cross exec through an anonymous
//! pipe, never a temporary file, child environment variable or shell command.
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read, Write},
    os::unix::{
        ffi::{OsStrExt, OsStringExt},
        fs::FileTypeExt,
        io::AsRawFd,
        process::CommandExt,
    },
    process::Command,
};

const PREFIX: &str = "--pgterm-private-fd=";
fn sensitive(arg: &OsStr) -> bool {
    let Some(arg) = arg.to_str() else {
        return false;
    };
    if arg.contains("://")
        && arg.split_once("://").is_some_and(|(_, v)| {
            v.split(['/', '?']).next().is_some_and(|a| {
                a.rsplit_once('@')
                    .is_some_and(|(login, _)| login.contains(':'))
            })
        })
    {
        return true;
    }
    if !arg.contains('=') {
        return false;
    }
    arg.split('=').any(|s| {
        let key = s
            .trim_end()
            .rsplit([' ', '\t', '\n', '?', '&'])
            .next()
            .unwrap_or_default();
        [
            "password",
            "sslpassword",
            "oauth_token",
            "oauth_client_secret",
        ]
        .iter()
        .any(|k| key.eq_ignore_ascii_case(k))
    })
}

pub fn read() -> io::Result<Vec<OsString>> {
    let mut args: Vec<_> = env::args_os().collect();
    if let Some(fd) = args
        .get(1)
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix(PREFIX))
    {
        let fd = fd.parse::<i32>().map_err(io::Error::other)?;
        if fd < 3 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let mut file = File::open(format!("/dev/fd/{fd}"))?;
        if !file.metadata()?.file_type().is_fifo() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        args.remove(1);
        for arg in args.iter_mut().skip(1) {
            if arg == "[private]" {
                let mut len = [0u8; 4];
                file.read_exact(&mut len)?;
                let n = u32::from_be_bytes(len) as usize;
                if n > 1 << 20 {
                    return Err(io::ErrorKind::InvalidData.into());
                }
                let mut bytes = vec![0; n];
                file.read_exact(&mut bytes)?;
                *arg = OsString::from_vec(bytes);
            }
        }
        return Ok(args);
    }
    if !args.iter().skip(1).any(|arg| sensitive(arg)) {
        return Ok(args);
    }
    let (reader, writer) = rustix::pipe::pipe()?;
    rustix::fs::fcntl_setfl(&writer, rustix::fs::OFlags::NONBLOCK)?;
    let mut pipe = File::from(writer);
    for arg in args.iter_mut().skip(1) {
        if sensitive(arg) || arg == "[private]" {
            let data = arg.as_bytes();
            pipe.write_all(&(data.len() as u32).to_be_bytes())?;
            pipe.write_all(data)?;
            *arg = "[private]".into();
        }
    }
    drop(pipe);
    Err(Command::new(env::current_exe()?)
        .arg(format!("{PREFIX}{}", reader.as_raw_fd()))
        .args(&args[1..])
        .exec())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_credentials_require_a_second_exec() {
        for arg in [
            "host=db password='two words'",
            "postgres://user:pass@host/db",
            "--dbname=postgresql://db/db?sslpassword=key",
            "oauth_token=key",
            "ssh://me:token@gateway",
        ] {
            assert!(sensitive(OsStr::new(arg)));
        }
        for arg in [
            "--password",
            "postgres://name@host:5432/db",
            "SELECT 2 = 2",
            "host=example dbname=postgres",
        ] {
            assert!(!sensitive(OsStr::new(arg)));
        }
    }
}
