//! The `X25519MLKEM768` hybrid key exchange for TLS 1.3 and QUIC
//! (`draft-ietf-tls-ecdhe-mlkem`, IANA group `0x11EC`), over rustls's
//! ring provider.
//!
//! The client's share is an ML-KEM-768 encapsulation key followed by an
//! X25519 public key; the server answers with the ML-KEM ciphertext followed
//! by its X25519 public key, and both sides take the ML-KEM shared secret
//! followed by the X25519 one. A recorded handshake stays closed unless both
//! are broken. The client offers the plain X25519 share beside it, so a
//! server without ML-KEM still completes the handshake classically.

use std::sync::Arc;

use ml_kem::array::Array;
use ml_kem::{Decapsulate as _, KeyExport as _};
use rustls::crypto::{
    ActiveKeyExchange, CompletedKeyExchange, CryptoProvider, SharedSecret, SupportedKxGroup,
};
use rustls::{Error, NamedGroup, PeerMisbehaved, ProtocolVersion};
use zeroize::Zeroizing;

const X25519_LEN: usize = 32;
const MLKEM768_ENCAPSULATION_KEY_LEN: usize = 1184;
const MLKEM768_CIPHERTEXT_LEN: usize = 1088;

const INVALID_KEY_SHARE: Error = Error::PeerMisbehaved(PeerMisbehaved::InvalidKeyShare);

/// The `X25519MLKEM768` group.
pub static X25519MLKEM768: &dyn SupportedKxGroup = &X25519MlKem768;

/// rustls's ring provider, with `X25519MLKEM768` as its first and preferred
/// key exchange; the classical groups stay behind it for peers that offer
/// nothing else.
#[must_use]
pub fn provider() -> CryptoProvider {
    let mut provider = rustls::crypto::ring::default_provider();
    provider.kx_groups.insert(0, X25519MLKEM768);
    provider
}

/// [`provider`], shared.
#[must_use]
pub fn shared_provider() -> Arc<CryptoProvider> {
    Arc::new(provider())
}

#[derive(Debug)]
struct X25519MlKem768;

fn classical() -> &'static dyn SupportedKxGroup {
    rustls::crypto::ring::kx_group::X25519
}

fn random<const N: usize>() -> Result<Zeroizing<[u8; N]>, Error> {
    let mut out = Zeroizing::new([0_u8; N]);
    crate::fill_random(out.as_mut()).map_err(|_| Error::FailedToGetRandomBytes)?;
    Ok(out)
}

impl SupportedKxGroup for X25519MlKem768 {
    fn start(&self) -> Result<Box<dyn ActiveKeyExchange>, Error> {
        let seed = random::<64>()?;
        let decapsulation = ml_kem::DecapsulationKey768::from_seed(Array::from(*seed));
        let classical = classical().start()?;
        let mut share = Vec::with_capacity(MLKEM768_ENCAPSULATION_KEY_LEN + X25519_LEN);
        share.extend_from_slice(decapsulation.encapsulation_key().to_bytes().as_slice());
        share.extend_from_slice(classical.pub_key());
        Ok(Box::new(Active {
            decapsulation: Box::new(decapsulation),
            classical,
            share,
        }))
    }

    fn start_and_complete(&self, client_share: &[u8]) -> Result<CompletedKeyExchange, Error> {
        if client_share.len() != MLKEM768_ENCAPSULATION_KEY_LEN + X25519_LEN {
            return Err(INVALID_KEY_SHARE);
        }
        let (post_quantum, classical_share) = client_share.split_at(MLKEM768_ENCAPSULATION_KEY_LEN);
        let key = Array::try_from(post_quantum).map_err(|_| INVALID_KEY_SHARE)?;
        let encapsulation =
            ml_kem::EncapsulationKey768::new(&key).map_err(|_| INVALID_KEY_SHARE)?;
        let message = random::<32>()?;
        let (ciphertext, post_quantum_secret) =
            encapsulation.encapsulate_deterministic(&Array::from(*message));
        let completed = classical().start_and_complete(classical_share)?;

        let mut share = Vec::with_capacity(MLKEM768_CIPHERTEXT_LEN + X25519_LEN);
        share.extend_from_slice(ciphertext.as_slice());
        share.extend_from_slice(&completed.pub_key);
        Ok(CompletedKeyExchange {
            group: NamedGroup::X25519MLKEM768,
            pub_key: share,
            secret: combined(
                post_quantum_secret.as_slice(),
                completed.secret.secret_bytes(),
            ),
        })
    }

    fn name(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }

    fn usable_for_version(&self, version: ProtocolVersion) -> bool {
        version == ProtocolVersion::TLSv1_3
    }
}

fn combined(post_quantum: &[u8], classical: &[u8]) -> SharedSecret {
    let mut secret = Vec::with_capacity(post_quantum.len().saturating_add(classical.len()));
    secret.extend_from_slice(post_quantum);
    secret.extend_from_slice(classical);
    SharedSecret::from(secret)
}

struct Active {
    decapsulation: Box<ml_kem::DecapsulationKey768>,
    classical: Box<dyn ActiveKeyExchange>,
    share: Vec<u8>,
}

impl ActiveKeyExchange for Active {
    fn complete(self: Box<Self>, server_share: &[u8]) -> Result<SharedSecret, Error> {
        if server_share.len() != MLKEM768_CIPHERTEXT_LEN + X25519_LEN {
            return Err(INVALID_KEY_SHARE);
        }
        let (post_quantum, classical_share) = server_share.split_at(MLKEM768_CIPHERTEXT_LEN);
        let ciphertext = Array::try_from(post_quantum).map_err(|_| INVALID_KEY_SHARE)?;
        let post_quantum_secret = self.decapsulation.decapsulate(&ciphertext);
        let classical_secret = self.classical.complete(classical_share)?;
        Ok(combined(
            post_quantum_secret.as_slice(),
            classical_secret.secret_bytes(),
        ))
    }

    fn hybrid_component(&self) -> Option<(NamedGroup, &[u8])> {
        Some((self.classical.group(), self.classical.pub_key()))
    }

    fn complete_hybrid_component(
        self: Box<Self>,
        peer_pub_key: &[u8],
    ) -> Result<SharedSecret, Error> {
        self.classical.complete(peer_pub_key)
    }

    fn pub_key(&self) -> &[u8] {
        &self.share
    }

    fn group(&self) -> NamedGroup {
        NamedGroup::X25519MLKEM768
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_sides_agree_and_a_bad_share_is_refused() {
        // Phase `client_and_server_derive_one_hybrid_secret`.
        {
            let client = X25519MLKEM768.start().unwrap();
            assert_eq!(
                client.pub_key().len(),
                MLKEM768_ENCAPSULATION_KEY_LEN + X25519_LEN
            );
            let server = X25519MLKEM768.start_and_complete(client.pub_key()).unwrap();
            assert_eq!(server.pub_key.len(), MLKEM768_CIPHERTEXT_LEN + X25519_LEN);
            let client_secret = client.complete(&server.pub_key).unwrap();
            assert_eq!(client_secret.secret_bytes(), server.secret.secret_bytes());
            assert_eq!(client_secret.secret_bytes().len(), 64);
        }
        // Phase `a_truncated_or_tampered_share_never_agrees`.
        {
            let client = X25519MLKEM768.start().unwrap();
            assert!(
                X25519MLKEM768
                    .start_and_complete(&client.pub_key()[1..])
                    .is_err()
            );
            let server = X25519MLKEM768.start_and_complete(client.pub_key()).unwrap();
            let mut tampered = server.pub_key.clone();
            tampered[10] ^= 1;
            let secret = client.complete(&tampered).unwrap();
            assert_ne!(
                secret.secret_bytes(),
                server.secret.secret_bytes(),
                "ML-KEM's implicit rejection yields an unrelated secret"
            );
        }
        // Phase `the_provider_prefers_the_hybrid_group`.
        {
            let provider = provider();
            assert_eq!(
                provider.kx_groups.first().map(|group| group.name()),
                Some(NamedGroup::X25519MLKEM768)
            );
        }
    }

    #[test]
    fn a_tls_handshake_negotiates_the_hybrid_group() {
        use std::io::{Read as _, Write as _};

        let key = rcgen::generate_simple_self_signed(vec!["tilo.test".into()]).unwrap();
        let cert = key.cert.der().clone();
        let private =
            rustls::pki_types::PrivateKeyDer::try_from(key.signing_key.serialize_der()).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(cert.clone()).unwrap();

        let server_config = rustls::ServerConfig::builder_with_provider(shared_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], private)
            .unwrap();
        let client_config = rustls::ClientConfig::builder_with_provider(shared_provider())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();

        let mut client =
            rustls::ClientConnection::new(Arc::new(client_config), "tilo.test".try_into().unwrap())
                .unwrap();
        let mut server = rustls::ServerConnection::new(Arc::new(server_config)).unwrap();
        while client.is_handshaking() || server.is_handshaking() {
            let mut wire = Vec::new();
            client.write_tls(&mut wire).unwrap();
            server.read_tls(&mut wire.as_slice()).unwrap();
            server.process_new_packets().unwrap();
            let mut wire = Vec::new();
            server.write_tls(&mut wire).unwrap();
            client.read_tls(&mut wire.as_slice()).unwrap();
            client.process_new_packets().unwrap();
        }
        assert_eq!(
            client
                .negotiated_key_exchange_group()
                .map(SupportedKxGroup::name),
            Some(NamedGroup::X25519MLKEM768)
        );
        client.writer().write_all(b"hello").unwrap();
        let mut wire = Vec::new();
        client.write_tls(&mut wire).unwrap();
        server.read_tls(&mut wire.as_slice()).unwrap();
        server.process_new_packets().unwrap();
        let mut got = [0_u8; 5];
        server.reader().read_exact(&mut got).unwrap();
        assert_eq!(&got, b"hello");
    }
}
