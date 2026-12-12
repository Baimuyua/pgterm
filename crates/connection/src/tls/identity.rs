//! Local client private keys. The TLS passphrase is separate from database credentials.
use pkcs8::{EncryptedPrivateKeyInfoRef, SecretDocument, der::zeroize::Zeroizing};
use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer, pem::PemObject};
use std::{
    fs::File,
    io::{self, IsTerminal, Read},
    path::Path,
};

pub(super) fn private_key(
    path: &Path,
    password: Option<&str>,
    prompt: bool,
) -> Result<PrivateKeyDer<'static>, String> {
    let file_error = |e: io::Error| format!("{}: {e}", path.display());
    let mut file = File::open(path).map_err(file_error)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Check the descriptor we read, including when the path is a symlink.
        let f = file.metadata().map_err(file_error)?;
        if !f.is_file() || f.mode() & (if f.uid() == 0 { 0o037 } else { 0o077 }) != 0 {
            return Err("client private key file has group or world access".into());
        }
    }
    let mut contents = Zeroizing::new(Vec::new());
    file.read_to_end(&mut contents).map_err(file_error)?;
    decode(&contents, password, || {
        if !prompt || !io::stdin().is_terminal() {
            return Err("encrypted client private key requires sslpassword".to_owned());
        }
        rpassword::prompt_password("Enter PEM pass phrase: ")
            .map(Zeroizing::new)
            .map_err(|e| format!("unable to read TLS passphrase: {e}"))
    })
}

fn decode(
    bytes: &[u8],
    password: Option<&str>,
    prompt: impl FnOnce() -> Result<Zeroizing<String>, String>,
) -> Result<PrivateKeyDer<'static>, String> {
    const INVALID: &str = "invalid or unsupported client private key";
    let pem;
    let der = if bytes.first() == Some(&0x30) {
        if let Ok(key) = PrivateKeyDer::try_from(bytes) {
            return Ok(key.clone_key());
        }
        bytes
    } else {
        let text = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        let Some(start) = text.find("-----BEGIN ENCRYPTED PRIVATE KEY-----") else {
            return PrivateKeyDer::from_pem_slice(bytes).map_err(|_| INVALID.to_owned());
        };
        pem = SecretDocument::from_pem(&text[start..])
            .map_err(|_| INVALID)?
            .1;
        pem.as_bytes()
    };
    let encrypted = EncryptedPrivateKeyInfoRef::try_from(der).map_err(|_| INVALID)?;
    let prompted;
    let password = match password.filter(|s| !s.is_empty()) {
        Some(password) => password,
        None => {
            prompted = prompt()?;
            &prompted
        }
    };
    let key = encrypted
        .decrypt(password)
        .map_err(|_| "unable to decrypt client private key (check sslpassword)")?;
    Ok(PrivatePkcs8KeyDer::from(key.as_bytes().to_vec()).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_pem_ignores_tls_password_and_never_prompts() {
        let pem = b"-----BEGIN PRIVATE KEY-----\nAQID\n-----END PRIVATE KEY-----\n";
        for password in [None, Some("unused")] {
            let key = decode(pem, password, || panic!("unexpected prompt")).unwrap();
            assert_eq!(key.secret_der(), &[1, 2, 3]);
        }
    }

    #[test]
    fn malformed_keys_do_not_prompt_or_disclose_contents() {
        let pem = b"-----BEGIN ENCRYPTED PRIVATE KEY-----\nnot-secret-test-data\n";
        let err = decode(pem, None, || panic!("unexpected prompt")).unwrap_err();
        assert!(!err.contains("not-secret-test-data"));
    }
}
