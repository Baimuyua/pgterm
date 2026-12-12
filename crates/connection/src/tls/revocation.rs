//! Load libpq's CRL file and/or hashed CRL directory without invoking OpenSSL.
use crate::params::{Params, home_file};
use rustls::pki_types::{CertificateRevocationListDer, pem::PemObject};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

type Crl = CertificateRevocationListDer<'static>;

#[derive(Default)]
pub(super) struct Sources {
    file: Option<PathBuf>,
    dir: Option<PathBuf>,
}

impl Sources {
    pub fn resolve(params: &Params) -> Result<Self, String> {
        let path = |k| params.get(k).filter(|s| !s.is_empty()).map(PathBuf::from);
        let mut sources = Self {
            file: path("sslcrl"),
            dir: path("sslcrldir"),
        };
        if !sources.configured()
            && let Some(file) = home_file(".postgresql/root.crl")
            && file
                .try_exists()
                .map_err(|e| format!("{}: {e}", file.display()))?
        {
            sources.file = Some(file);
        }
        Ok(sources)
    }

    pub fn configured(&self) -> bool {
        self.file.is_some() || self.dir.is_some()
    }

    pub fn load(&self) -> Result<Vec<Crl>, String> {
        let mut lists = HashSet::new();
        if let Some(path) = &self.file {
            lists.extend(read_file(path)?);
        }
        if let Some(dir) = &self.dir {
            let error = |e: std::io::Error| format!("sslcrldir {}: {e}", dir.display());
            let mut found = false;
            for entry in fs::read_dir(dir).map_err(error)? {
                let path = entry.map_err(error)?.path();
                // OpenSSL rehash links use <issuer hash>.r0, .r1, ... .
                // The directory can also contain certificates or other files.
                let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
                    continue;
                };
                if !(ext.eq_ignore_ascii_case("crl")
                    || ext
                        .strip_prefix('r')
                        .is_some_and(|s| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())))
                {
                    continue;
                }
                found = true;
                lists.extend(read_file(&path)?);
            }
            if !found {
                return Err(format!("no CRLs in sslcrldir {}", dir.display()));
            }
        }
        // webpki checks the first authoritative CRL. An older list must not
        // mask a conflicting one from the same issuer. Rehash links pointing
        // at identical data were deduplicated above.
        let mut issuers = HashSet::new();
        for der in &lists {
            let crl = webpki::BorrowedCertRevocationList::from_der(der)
                .map(webpki::CertRevocationList::from)
                .map_err(|e| format!("invalid certificate revocation list: {e}"))?;
            if !issuers.insert(crl.issuer().to_vec()) {
                return Err("conflicting CRLs for the same issuer".into());
            }
        }
        Ok(lists.into_iter().collect())
    }
}

fn read_file(path: &Path) -> Result<Vec<Crl>, String> {
    let data = fs::read(path).map_err(|e| format!("CRL {}: {e}", path.display()))?;
    if data.first() == Some(&0x30) {
        return Ok(vec![Crl::from(data)]);
    }
    let lists = Crl::pem_slice_iter(&data)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("CRL {}: {e}", path.display()))?;
    if lists.is_empty() {
        return Err(format!("no CRLs in {}", path.display()));
    }
    Ok(lists)
}
