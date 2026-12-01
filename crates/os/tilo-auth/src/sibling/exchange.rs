//! The exchange with a sibling over the peer network
//! ([`tilo_unlock_protocol`], ALPN [`UNLOCK_ALPN`]).

use super::material::Attestation;
use super::network;
use super::token::{Sibling, Token};
use crate::boot::sibling::{Refusal, Siblings};
use crate::tpm;
use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use ed25519_dalek::SigningKey;
use iroh::Watcher as _;
use iroh::endpoint::{Connection, Endpoint, RecvStream, SendStream, presets};
use iroh_base::{EndpointAddr, EndpointId};
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::time::Duration;
use tilo_rollback::exec::Real;
use tilo_unlock_protocol::{
    BootId, Challenge, ClientFrame, Half, PROTOCOL_VERSION, SiblingFrame, SlotId, UNLOCK_ALPN,
    UnlockHello, UnlockRequest, attest, decode_frame, encode_frame, frame_len, open_release,
};
use tilo_user_identity::DeviceCert;

pub const TRANSCRIPT: &str = "/run/tilo-sibling-unlock/exchange.json";

const REACH_FOR: Duration = Duration::from_secs(300);
const DIAL_FOR: Duration = Duration::from_secs(20);
const REDIAL_AFTER: Duration = Duration::from_secs(3);
/// How long a boot waits for its endpoint to reach a relay before it dials anyway.
const ONLINE_FOR: Duration = Duration::from_secs(30);
/// How long an exchange may wait for the owner, past the sibling's own
/// approval timeout.
const DECIDE_FOR: Duration =
    Duration::from_secs(tilo_unlock_protocol::APPROVAL_TIMEOUT_NS / 1_000_000_000 + 60);

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Transcript {
    pub sibling: String,
    pub endpoint: String,
    /// What this boot could attest, when it could at all.
    #[serde(default)]
    pub attestation: String,
    pub sent: Vec<String>,
    pub outcome: String,
}

/// The attestation key this machine quotes with, and the runner that
/// reaches the TPM holding it.
#[derive(Clone, Debug)]
pub struct AttestationSource {
    pub tpm: Real,
    pub key: Attestation,
}

/// Reports what the person at the boot screen needs: the code to compare
/// while they are being asked, and the answer once a sibling has one.
pub trait Progress: Sync {
    fn pending(&self, sibling: &Sibling, approval_code: &str);
    /// A sibling answered this boot: `allowed` released the half, otherwise
    /// the owner denied the unlock and nobody is asked for it again.
    fn decided(&self, sibling: &Sibling, allowed: bool);
    /// How reaching the person's devices goes, step by step: what a machine with nobody at its
    /// screen says on its console while it is not asking yet.
    fn note(&self, line: &str);
}

pub struct Peers<'a, P: Progress> {
    pub progress: &'a P,
    pub transcript: Option<&'a Path>,
    /// The TPM quote that can release this boot without the owner's answer,
    /// when the certificate names an attestation key and the TPM loads it.
    pub attestation: Option<&'a AttestationSource>,
}

pub fn address(sibling: &Sibling) -> Result<EndpointAddr> {
    if !sibling.endpoint.trim().is_empty() {
        return serde_json::from_str(&sibling.endpoint)
            .with_context(|| format!("sibling {} has a malformed address", sibling.device));
    }
    let mut key = [0_u8; 32];
    hex::decode_to_slice(&sibling.device, &mut key)
        .with_context(|| format!("sibling key {:?} is not 32 bytes of hex", sibling.device))?;
    let id = EndpointId::from_bytes(&key).map_err(|error| anyhow!("sibling key: {error}"))?;
    Ok(EndpointAddr::from(id))
}

impl<P: Progress> Peers<'_, P> {
    /// What kept the boot from a relay, as far as this machine can tell: its way out, whether it
    /// carries a trust store, and what each relay's connection reported. A machine with nobody at
    /// its screen otherwise says only that nothing answered.
    fn say_why_no_relay(&self, endpoint: &Endpoint) {
        let reach = network::Reach::read(Path::new("/proc/net"), Path::new("/etc/resolv.conf"));
        self.progress
            .note(&format!("this boot has {}", reach.describe()));
        match network::trust_store() {
            Some(bundle) => self
                .progress
                .note(&format!("it trusts the CA bundle at {}", bundle.display())),
            None => self.progress.note(
                "it holds no CA certificate bundle, so a relay or discovery service reached over TLS is refused",
            ),
        }
        let relays = endpoint.home_relay_status().get();
        if relays.is_empty() {
            self.progress
                .note("no relay was chosen: none of the configured relays was reached");
        }
        for relay in relays {
            match relay.last_error() {
                Some(error) => self
                    .progress
                    .note(&format!("relay {}: {error:#}", relay.url())),
                None => self
                    .progress
                    .note(&format!("relay {}: not connected", relay.url())),
            }
        }
    }
}

/// The TPM quote proving this boot's chain for one request, when this
/// machine can make one. Any failure is "no attestation": the request is
/// still sent, and the owner is asked exactly as for a machine without a
/// TPM. Nothing here falls back to cleartext or to a weaker check.
fn attest_for(
    source: Option<&AttestationSource>,
    cert: &DeviceCert,
    challenge: &Challenge,
    boot_id: BootId,
    ephemeral_public: &[u8; 32],
    transcript: &mut Transcript,
) -> Option<attest::Quote> {
    let Some(source) = source else {
        transcript.attestation = "no attestation key".into();
        return None;
    };
    let nonce = match attest::qualifying_data(cert, challenge, &boot_id, ephemeral_public) {
        Ok(nonce) => nonce,
        Err(error) => {
            transcript.attestation = format!("no qualifying data: {error}");
            return None;
        }
    };
    match tpm::quote(&source.tpm, &source.key, &nonce) {
        Ok(quote) => {
            transcript.attestation = "quoted".into();
            Some(quote)
        }
        Err(error) => {
            transcript.attestation = format!("no quote: {error:#}");
            None
        }
    }
}

async fn write_frame(send: &mut SendStream, frame: &ClientFrame) -> Result<Vec<u8>> {
    let bytes = encode_frame(frame).map_err(|error| anyhow!("{error}"))?;
    send.write_all(&bytes)
        .await
        .context("the sibling stopped reading")?;
    Ok(bytes)
}

async fn read_frame(recv: &mut RecvStream) -> Result<SiblingFrame> {
    let mut prefix = [0_u8; 4];
    recv.read_exact(&mut prefix)
        .await
        .context("the sibling closed the stream")?;
    let len = frame_len(prefix).map_err(|error| anyhow!("{error}"))?;
    let mut body = vec![0_u8; len];
    recv.read_exact(&mut body)
        .await
        .context("the sibling closed the stream")?;
    decode_frame(&body).map_err(|error| anyhow!("{error}"))
}

async fn dial(
    endpoint: &Endpoint,
    sibling: &Sibling,
    note: &(dyn Fn(&str) + Sync),
) -> Result<Connection> {
    let addr = address(sibling)?;
    note(&format!(
        "dialling {} ({})",
        addr.id.fmt_short(),
        if sibling.endpoint.trim().is_empty() {
            "found by its key"
        } else {
            "at its recorded address"
        }
    ));
    let started = tokio::time::Instant::now();
    loop {
        match tokio::time::timeout(DIAL_FOR, endpoint.connect(addr.clone(), UNLOCK_ALPN)).await {
            Ok(Ok(connection)) => return Ok(connection),
            Ok(Err(error)) if started.elapsed() >= REACH_FOR => bail!("{error}"),
            Err(_) if started.elapsed() >= REACH_FOR => bail!("no answer"),
            Ok(Err(error)) => note(&format!("not reached yet: {error}")),
            Err(_) => note(&format!("no answer within {}s yet", DIAL_FOR.as_secs())),
        }
        tokio::time::sleep(REDIAL_AFTER).await;
    }
}

/// What one early boot asks of the person's devices: the boot key's
/// certificate, the boot key that signs, this boot and the slot it wants.
struct Ask<'a> {
    cert: &'a DeviceCert,
    key: &'a SigningKey,
    id: BootId,
    slot: SlotId,
}

async fn ask(
    endpoint: &Endpoint,
    sibling: &Sibling,
    early: &Ask<'_>,
    progress: &impl Progress,
    attestation: Option<&AttestationSource>,
    transcript: &mut Transcript,
) -> Result<Result<Half, Refusal>> {
    let connection = dial(endpoint, sibling, &|line| progress.note(line)).await?;
    progress.note("reached; asking");
    let (mut send, mut recv) = connection
        .open_bi()
        .await
        .context("no stream to the sibling")?;
    let hello = ClientFrame::Hello(UnlockHello {
        version: PROTOCOL_VERSION,
        boot_cert: early.cert.clone(),
    });
    let engine = base64::engine::general_purpose::STANDARD;
    transcript
        .sent
        .push(engine.encode(write_frame(&mut send, &hello).await?));
    let challenge = match read_frame(&mut recv).await? {
        SiblingFrame::Challenge(challenge) => challenge,
        SiblingFrame::Refused(reason) => return Ok(Err(Refusal::Refused(reason))),
        SiblingFrame::Denied => return Ok(Err(Refusal::Denied)),
        _ => bail!("the sibling answered out of order"),
    };
    if hex::encode(challenge.sibling_public_key) != sibling.device.to_ascii_lowercase() {
        bail!("another device answered for {}", sibling.device);
    }
    let ephemeral = tilo_seal::SecretKey::generate().map_err(|error| anyhow!("{error}"))?;
    let ephemeral_public = ephemeral.public_key().map_err(|error| anyhow!("{error}"))?;
    let quote = attest_for(
        attestation,
        early.cert,
        &challenge,
        early.id,
        &ephemeral_public.to_bytes(),
        transcript,
    );
    let request = UnlockRequest::sign(
        early.key,
        early.cert,
        early.slot,
        &challenge,
        early.id,
        &ephemeral_public,
        quote,
    )
    .map_err(|error| anyhow!("{error}"))?;
    let digest = request
        .digest(early.cert, &challenge.sibling_public_key)
        .map_err(|error| anyhow!("{error}"))?;
    transcript
        .sent
        .push(engine.encode(write_frame(&mut send, &ClientFrame::Request(request)).await?));
    let answer = tokio::time::timeout(DECIDE_FOR, async {
        loop {
            match read_frame(&mut recv).await? {
                SiblingFrame::Pending { approval_code } => {
                    progress.pending(sibling, &approval_code);
                }
                SiblingFrame::Released(release) => {
                    progress.decided(sibling, true);
                    return open_release(&ephemeral, &digest, &release)
                        .map(Ok)
                        .map_err(|error| anyhow!("the released half does not open: {error}"));
                }
                SiblingFrame::Denied => {
                    progress.decided(sibling, false);
                    return Ok(Err(Refusal::Denied));
                }
                SiblingFrame::Refused(reason) => return Ok(Err(Refusal::Refused(reason))),
                SiblingFrame::Challenge(_) => bail!("the sibling challenged twice"),
            }
        }
    })
    .await
    .map_err(|_| anyhow!("nobody decided in time"))?;
    let _ = send.finish();
    connection.close(0_u32.into(), b"done");
    answer
}

fn keep(path: Option<&Path>, transcripts: &[Transcript]) {
    let Some(path) = path else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(transcripts) {
        let _ = std::fs::write(path, json);
    }
}

impl<P: Progress> Siblings for Peers<'_, P> {
    async fn release(
        &self,
        token: &Token,
        cert: &DeviceCert,
        boot_key: &SigningKey,
        boot_id: BootId,
        slot: SlotId,
    ) -> Result<Half, Refusal> {
        self.progress
            .note("opening this boot's peer-network endpoint");
        // A relay and the discovery service are reached over TLS, verified against the machine's
        // CA bundle. Without one every connection to either is refused, and the boot waits out its
        // relay and then dials an address it never learned; say it here, before either wait.
        if network::trust_store().is_none() {
            self.progress.note(
                "no CA certificate bundle here, so a relay or discovery service reached over TLS is refused",
            );
        }
        let endpoint = Endpoint::bind(presets::N0)
            .await
            .map_err(|error| Refusal::Unreachable(format!("no peer-network endpoint: {error}")))?;
        self.progress.note(&format!(
            "this boot is {} on the peer network",
            endpoint.id().fmt_short()
        ));
        if tokio::time::timeout(ONLINE_FOR, endpoint.online())
            .await
            .is_ok()
        {
            self.progress
                .note(&format!("reachable as {:?}", endpoint.addr()));
        } else {
            self.progress.note(&format!(
                "no relay within {}s; dialling with what it has: {:?}",
                ONLINE_FOR.as_secs(),
                endpoint.addr()
            ));
            self.say_why_no_relay(&endpoint);
        }
        let early = Ask {
            cert,
            key: boot_key,
            id: boot_id,
            slot,
        };
        let mut asking = futures::stream::FuturesUnordered::new();
        for sibling in &token.siblings {
            let endpoint = &endpoint;
            let early = &early;
            asking.push(async move {
                let mut transcript = Transcript {
                    sibling: sibling.device.clone(),
                    endpoint: sibling.endpoint.clone(),
                    ..Transcript::default()
                };
                let answer = ask(
                    endpoint,
                    sibling,
                    early,
                    self.progress,
                    self.attestation,
                    &mut transcript,
                )
                .await;
                transcript.outcome = match &answer {
                    Ok(Ok(_)) => "released".into(),
                    Ok(Err(refusal)) => refusal.to_string(),
                    Err(error) => format!("{error:#}"),
                };
                (transcript, answer)
            });
        }
        let mut transcripts = Vec::new();
        let mut refused = None;
        let mut unreachable = Vec::new();
        let result = loop {
            let Some((transcript, answer)) = futures::StreamExt::next(&mut asking).await else {
                break Err(refused.unwrap_or_else(|| Refusal::Unreachable(unreachable.join("; "))));
            };
            let label = transcript.sibling.clone();
            transcripts.push(transcript);
            match answer {
                Ok(Ok(half)) => break Ok(half),
                Ok(Err(Refusal::Denied)) => break Err(Refusal::Denied),
                Ok(Err(refusal)) => refused = Some(refusal),
                Err(error) => unreachable.push(format!("{label}: {error:#}")),
            }
        };
        drop(asking);
        keep(self.transcript, &transcripts);
        endpoint.close().await;
        result
    }
}

/// Sends the frames of a kept transcript to its sibling again, as an
/// eavesdropper replaying a recorded exchange would, and returns the
/// sibling's answer. Verification only: it proves a sibling refuses a
/// replayed request, which can never open anything.
pub async fn replay(transcript: &Transcript) -> Result<String> {
    let sibling = Sibling {
        device: transcript.sibling.clone(),
        label: String::new(),
        endpoint: transcript.endpoint.clone(),
    };
    let endpoint = Endpoint::bind(presets::N0)
        .await
        .context("no peer-network endpoint")?;
    let connection = dial(&endpoint, &sibling, &|_| {}).await?;
    let (mut send, mut recv) = connection
        .open_bi()
        .await
        .context("no stream to the sibling")?;
    let engine = base64::engine::general_purpose::STANDARD;
    let mut answers = Vec::new();
    for frame in &transcript.sent {
        let bytes = engine.decode(frame).context("a kept frame is not base64")?;
        send.write_all(&bytes)
            .await
            .context("the sibling stopped reading")?;
        let answer =
            match tokio::time::timeout(Duration::from_secs(30), read_frame(&mut recv)).await {
                Ok(Ok(frame)) => frame,
                Ok(Err(error)) => {
                    answers.push(format!("closed: {error:#}"));
                    break;
                }
                Err(_) => {
                    answers.push("no answer".into());
                    break;
                }
            };
        let done = !matches!(
            answer,
            SiblingFrame::Challenge(_) | SiblingFrame::Pending { .. }
        );
        answers.push(match answer {
            SiblingFrame::Challenge(_) => "challenge".into(),
            SiblingFrame::Pending { approval_code } => format!("pending {approval_code}"),
            SiblingFrame::Released(_) => "released".into(),
            SiblingFrame::Denied => "denied".into(),
            SiblingFrame::Refused(reason) => format!("refused: {reason}"),
        });
        if done {
            break;
        }
    }
    connection.close(0_u32.into(), b"done");
    endpoint.close().await;
    Ok(answers.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sibling_is_dialled_at_its_recorded_address_or_by_its_key() {
        let key = SigningKey::from_bytes(&[5; 32]).verifying_key().to_bytes();
        let by_key = Sibling {
            device: hex::encode(key),
            label: String::new(),
            endpoint: String::new(),
        };
        let addr = address(&by_key).unwrap();
        assert_eq!(addr.id.as_bytes(), &key);
        let recorded = Sibling {
            endpoint: serde_json::to_string(&addr).unwrap(),
            device: "00".repeat(32),
            ..by_key
        };
        assert_eq!(address(&recorded).unwrap(), addr);
        let broken = Sibling {
            endpoint: "{".into(),
            ..recorded
        };
        assert!(address(&broken).is_err());
    }
}
