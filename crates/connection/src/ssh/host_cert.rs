//! Host certificates are negotiated only for destinations with an explicit
//! trust anchor. Known-host patterns select an endpoint, whereas a certificate
//! principal names the actual host (without a port).
use regex::RegexBuilder;
use russh::keys::{
    self,
    ssh_key::{Certificate, Fingerprint, HashAlg, certificate::CertType},
};

#[derive(Default)]
pub(super) struct Trust {
    authorities: Vec<Fingerprint>,
    revoked: Vec<Fingerprint>,
}

impl Trust {
    pub(super) fn parse(entries: &str, host: &str, port: u16) -> Option<Self> {
        let endpoint = if port == 22 {
            host.to_owned()
        } else {
            format!("[{host}]:{port}")
        };
        let mut trust = Self::default();
        for line in entries
            .lines()
            .map(str::trim_start)
            .filter(|s| s.starts_with('@'))
        {
            let mut fields = line.split_whitespace();
            let list = match fields.next()? {
                "@revoked" => &mut trust.revoked,
                "@cert-authority" if matches_host(fields.clone().next()?, &endpoint) => {
                    &mut trust.authorities
                }
                _ => continue,
            };
            let key = keys::parse_public_key_base64(fields.nth(2)?).ok()?;
            list.push(key.fingerprint(HashAlg::Sha256));
        }
        Some(trust)
    }

    pub(super) fn accepts_certificates(&self) -> bool {
        !self.authorities.is_empty()
    }

    pub(super) fn revoked(&self, key: &keys::PublicKey) -> bool {
        self.revoked.contains(&key.fingerprint(HashAlg::Sha256))
    }

    pub(super) fn verify(&self, cert: &Certificate, host: &str) -> bool {
        cert.cert_type() == CertType::Host
            && cert.critical_options().is_empty()
            && cert
                .valid_principals()
                .iter()
                .any(|p| p.eq_ignore_ascii_case(host))
            && !self
                .revoked
                .contains(&cert.public_key().fingerprint(HashAlg::Sha256))
            && !self
                .revoked
                .contains(&cert.signature_key().fingerprint(HashAlg::Sha256))
            && cert.validate(&self.authorities).is_ok()
    }
}

fn matches_host(patterns: &str, host: &str) -> bool {
    let mut positive = false;
    for item in patterns.split(',') {
        let pattern = item.strip_prefix('!').unwrap_or(item);
        let matches = if pattern.contains(['*', '?']) {
            let escaped = regex::escape(pattern)
                .replace(r"\*", ".*")
                .replace(r"\?", ".");
            let Ok(glob) = RegexBuilder::new(&format!(r"\A{escaped}\z"))
                .case_insensitive(true)
                .build()
            else {
                return false;
            };
            glob.is_match(host)
        } else {
            pattern.eq_ignore_ascii_case(host)
        };
        if matches {
            if item.starts_with('!') {
                return false;
            }
            positive = true;
        }
    }
    positive
}

#[cfg(test)]
mod tests {
    use super::*;
    use keys::{Algorithm, PrivateKey, ssh_key::certificate::Builder};

    #[test]
    fn hosts_include_port_exclusions_and_literal_dots() {
        assert!(matches_host(
            "elsewhere,[*.db.test]:2222",
            "[box.db.test]:2222"
        ));
        assert!(!matches_host("*.test,!dev?.test", "dev1.test"));
        assert!(!matches_host("*.test", "db-test"));
        assert!(!matches_host("[db.test]:2222", "db.test"));
    }

    #[test]
    fn certificate_must_be_current_and_for_the_correct_host() {
        let ca = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).unwrap();
        let trust = Trust::parse(
            &format!(
                "@cert-authority *.test {}",
                ca.public_key().to_openssh().unwrap()
            ),
            "db.test",
            22,
        )
        .unwrap();
        let make = |kind, expiry, critical| {
            let mut cert =
                Builder::new_with_random_nonce(&mut rand::rng(), key.public_key(), 0, expiry)
                    .unwrap();
            cert.cert_type(kind)
                .unwrap()
                .valid_principal("db.test")
                .unwrap();
            if critical {
                cert.critical_option("unsupported", "deny").unwrap();
            }
            cert.sign(&ca).unwrap()
        };
        let future = 4_102_444_800;
        let cert = make(CertType::Host, future, false);
        assert!(trust.verify(&cert, "DB.test"));
        assert!(!trust.verify(&cert, "other.test"));
        assert!(!trust.verify(&make(CertType::User, future, false), "db.test"));
        assert!(!trust.verify(&make(CertType::Host, 100, false), "db.test"));
        assert!(!trust.verify(&make(CertType::Host, future, true), "db.test"));
    }
}
