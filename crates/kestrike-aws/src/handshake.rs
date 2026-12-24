//! `Handshake` classifies TLS handshake failures.

use rustls::{AlertDescription, CertificateError, Error};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Certificate {
    Expired,
    NotValidYet,
    UnknownIssuer,
    NotValidForName,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Handshake {
    /// The underlying transport failed during the handshake.
    Io,
    Certificate(Certificate),
    /// The peer's fatal `handshake_failure` alert.
    HandshakeFailure,
    /// The code of any other fatal alert from the peer.
    Alert(u8),
    Other,
}

pub(crate) fn of(error: &Error) -> Handshake {
    match error {
        Error::InvalidCertificate(fault) => Handshake::Certificate(certificate(fault)),
        Error::AlertReceived(AlertDescription::HandshakeFailure) => Handshake::HandshakeFailure,
        Error::AlertReceived(alert) => Handshake::Alert(u8::from(*alert)),
        _ => Handshake::Other,
    }
}

fn certificate(fault: &CertificateError) -> Certificate {
    match fault {
        CertificateError::Expired | CertificateError::ExpiredContext { .. } => Certificate::Expired,
        CertificateError::NotValidYet | CertificateError::NotValidYetContext { .. } => {
            Certificate::NotValidYet
        }
        CertificateError::UnknownIssuer => Certificate::UnknownIssuer,
        CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. } => {
            Certificate::NotValidForName
        }
        _ => Certificate::Other,
    }
}

#[cfg(test)]
mod tests {
    use rustls::pki_types::ServerName;
    use rustls::{AlertDescription, CertificateError, Error};

    use super::{Certificate, Handshake, of};

    #[test]
    fn each_rustls_error_maps_to_its_cause() {
        let certificate = |fault| Error::InvalidCertificate(fault);
        let cases = [
            (
                certificate(CertificateError::Expired),
                Handshake::Certificate(Certificate::Expired),
            ),
            (
                certificate(CertificateError::NotValidYet),
                Handshake::Certificate(Certificate::NotValidYet),
            ),
            (
                certificate(CertificateError::UnknownIssuer),
                Handshake::Certificate(Certificate::UnknownIssuer),
            ),
            (
                certificate(CertificateError::NotValidForName),
                Handshake::Certificate(Certificate::NotValidForName),
            ),
            (
                certificate(CertificateError::NotValidForNameContext {
                    expected: ServerName::try_from("store.invalid").unwrap(),
                    presented: Vec::new(),
                }),
                Handshake::Certificate(Certificate::NotValidForName),
            ),
            (
                certificate(CertificateError::BadSignature),
                Handshake::Certificate(Certificate::Other),
            ),
            (
                Error::AlertReceived(AlertDescription::HandshakeFailure),
                Handshake::HandshakeFailure,
            ),
            (
                Error::AlertReceived(AlertDescription::UnknownCA),
                Handshake::Alert(48),
            ),
            (Error::NoCertificatesPresented, Handshake::Other),
        ];
        for (error, cause) in cases {
            assert_eq!(of(&error), cause, "{error}");
        }
    }
}
