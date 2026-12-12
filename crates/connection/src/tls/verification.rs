//! PostgreSQL's modes below verify-full do not check the requested hostname.
//! TLS handshakes still have to prove possession of the certificate's private
//! key. Do not replace the signature verifiers with unconditional assertions.
use rustls::{
    CertificateError, DigitallySignedStruct, Error, OtherError, RootCertStore, SignatureScheme,
    client::{
        danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
        verify_server_cert_signed_by_trust_anchor,
    },
    crypto::{WebPkiSupportedAlgorithms, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime},
    server::ParsedCertificate,
};
use std::sync::Arc;
use webpki::{
    CertRevocationList, EndEntityCert, ExpirationPolicy, KeyUsage, RevocationOptionsBuilder,
};

#[derive(Debug)]
pub(super) struct WithoutHostname {
    /// Always Some for verify-ca. In require, prefer and allow a missing root
    /// file means that the peer's identity is not authenticated.
    pub roots: Option<RootCertStore>,
    pub algorithms: WebPkiSupportedAlgorithms,
    pub crls: Vec<CertRevocationList<'static>>,
}

fn certificate_error(error: webpki::Error) -> Error {
    match error {
        webpki::Error::CertRevoked => CertificateError::Revoked,
        webpki::Error::CrlExpired { time, next_update } => {
            CertificateError::ExpiredRevocationListContext { time, next_update }
        }
        webpki::Error::UnknownRevocationStatus => CertificateError::UnknownRevocationStatus,
        other => CertificateError::Other(OtherError(Arc::new(other))),
    }
    .into()
}

impl ServerCertVerifier for WithoutHostname {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        intermediates: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        if !self.crls.is_empty() {
            // rustls's chain-only helper has no CRL argument. Use the same
            // webpki chain verifier with serverAuth, strict status and expiry.
            let roots = self.roots.as_ref().ok_or(CertificateError::UnknownIssuer)?;
            let crls: Vec<_> = self.crls.iter().collect();
            let revocation = RevocationOptionsBuilder::new(&crls)
                .map_err(|_| CertificateError::UnknownRevocationStatus)?
                .with_expiration_policy(ExpirationPolicy::Enforce)
                .build();
            EndEntityCert::try_from(end_entity)
                .map_err(certificate_error)?
                .verify_for_usage(
                    self.algorithms.all,
                    &roots.roots,
                    intermediates,
                    now,
                    KeyUsage::server_auth(),
                    Some(revocation),
                    None,
                )
                .map_err(certificate_error)?;
        } else if let Some(roots) = &self.roots {
            let cert = ParsedCertificate::try_from(end_entity)?;
            verify_server_cert_signed_by_trust_anchor(
                &cert,
                roots,
                intermediates,
                now,
                self.algorithms.all,
            )?;
        } else {
            ParsedCertificate::try_from(end_entity)?;
        }
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls12_signature(message, cert, signature, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        verify_tls13_signature(message, cert, signature, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}
