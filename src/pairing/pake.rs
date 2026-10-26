//! OPAQUE registration is local-only; the network can submit one login attempt.
use super::*;
use hkdf::Hkdf;
use opaque_ke::{
    CipherSuite, ClientLogin, ClientLoginFinishParameters, ClientRegistration,
    ClientRegistrationFinishParameters, CredentialRequest, CredentialResponse, Identifiers,
    ServerLogin, ServerLoginParameters, ServerLoginStartResult, ServerRegistration, ServerSetup,
};
use rand::{RngCore, rngs::OsRng};
use sha2::{Sha256, Sha512};
use std::time::{Duration, Instant};

pub(super) const LIFETIME: Duration = Duration::from_secs(120);
const CLIENT_ID: &[u8] = b"sloppymouse/pairing/v1/joiner";
pub(super) struct Suite;
impl CipherSuite for Suite {
    type OprfCs = opaque_ke::Ristretto255;
    type KeyExchange = opaque_ke::TripleDh<opaque_ke::Ristretto255, Sha512>;
    type Ksf = argon2::Argon2<'static>;
}

pub(super) struct Offer {
    setup: ServerSetup<Suite>,
    registration: Option<ServerRegistration<Suite>>,
    session: String,
    server_id: Vec<u8>,
    pub(super) deadline: Instant,
}
impl Offer {
    pub(super) fn new(session: &str, host: &str, code: &str) -> Result<Self> {
        ensure!(
            hex_id(session) && agent_config::identifier(host) && valid_code(code),
            "invalid offer"
        );
        let mut rng = OsRng;
        let server_id = server_identifier(session, host);
        let setup = ServerSetup::<Suite>::new(&mut rng);
        let registration = ClientRegistration::<Suite>::start(&mut rng, code.as_bytes())?;
        let response =
            ServerRegistration::<Suite>::start(&setup, registration.message, session.as_bytes())?;
        let upload = registration.state.finish(
            &mut rng,
            code.as_bytes(),
            response.message,
            ClientRegistrationFinishParameters::new(identifiers(&server_id), None),
        )?;
        let registration = ServerRegistration::finish(upload.message);
        Ok(Self {
            setup,
            registration: Some(registration),
            session: session.to_owned(),
            server_id,
            deadline: Instant::now() + LIFETIME,
        })
    }
    pub(super) fn consume(
        &mut self,
        request: &[u8],
        context: &[u8],
    ) -> Result<ServerLoginStartResult<Suite>> {
        // Consume before parsing: malformed input gets no second password guess.
        let registration = self.registration.take().context("offer already consumed")?;
        ensure!(Instant::now() < self.deadline, "offer expired");
        let request = CredentialRequest::deserialize(request)?;
        Ok(ServerLogin::<Suite>::start(
            &mut OsRng,
            &self.setup,
            Some(registration),
            request,
            self.session.as_bytes(),
            parameters(context, &self.server_id),
        )?)
    }
    pub(super) fn server_id(&self) -> &[u8] {
        &self.server_id
    }
}

pub(super) fn code() -> String {
    // Rejection sampling avoids modulo bias across all 100 million possible codes.
    let bound = 100_000_000u32;
    let ceiling = u32::MAX - (u32::MAX % bound);
    loop {
        let value = OsRng.next_u32();
        if value < ceiling {
            return format!("{:08}", value % bound);
        }
    }
}
pub(super) fn server_identifier(session: &str, host: &str) -> Vec<u8> {
    format!("sloppymouse/pairing/v1/offer/{session}/{host}").into_bytes()
}
fn identifiers(server: &[u8]) -> Identifiers<'_> {
    Identifiers {
        client: Some(CLIENT_ID),
        server: Some(server),
    }
}
pub(super) fn parameters<'a>(context: &'a [u8], server: &'a [u8]) -> ServerLoginParameters<'a, 'a> {
    ServerLoginParameters {
        context: Some(context),
        identifiers: identifiers(server),
    }
}
pub(super) fn client_start(code: &str) -> Result<opaque_ke::ClientLoginStartResult<Suite>> {
    ensure!(valid_code(code), "invalid pairing code");
    Ok(ClientLogin::<Suite>::start(&mut OsRng, code.as_bytes())?)
}
pub(super) fn client_finish(
    state: ClientLogin<Suite>,
    code: &str,
    response: &[u8],
    context: &[u8],
    server: &[u8],
) -> Result<opaque_ke::ClientLoginFinishResult<Suite>> {
    Ok(state.finish(
        &mut OsRng,
        code.as_bytes(),
        CredentialResponse::deserialize(response)?,
        ClientLoginFinishParameters::new(Some(context), identifiers(server), None),
    )?)
}
pub(super) fn noise_key(session_key: &[u8], context: &[u8]) -> Result<[u8; 32]> {
    let mut key = [0; 32];
    Hkdf::<Sha256>::new(Some(context), session_key)
        .expand(b"sloppymouse/pairing/v1/noise-psk", &mut key)
        .map_err(|_| anyhow::anyhow!("pairing key derivation failed"))?;
    Ok(key)
}
pub(super) fn context(session: &str, offer_host: &str, join_host: &str) -> Result<Vec<u8>> {
    ensure!(
        hex_id(session)
            && agent_config::identifier(offer_host)
            && agent_config::identifier(join_host)
            && offer_host != join_host,
        "invalid pairing transcript"
    );
    let mut bytes =
        b"sloppymouse/pairing/v1/OPAQUE-ristretto255-SHA512-Argon2id/offer-join".to_vec();
    for value in [session, offer_host, join_host] {
        bytes.extend_from_slice(&(value.len() as u16).to_be_bytes());
        bytes.extend_from_slice(value.as_bytes());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SESSION: &str = "0123456789abcdef0123456789abcdef";
    #[test]
    fn matching_code_authenticates_and_derives_domain_separated_key() {
        let context = context(SESSION, "first", "second").unwrap();
        let mut offer = Offer::new(SESSION, "first", "12345678").unwrap();
        let client = client_start("12345678").unwrap();
        let server = offer
            .consume(&client.message.serialize(), &context)
            .unwrap();
        let client = client_finish(
            client.state,
            "12345678",
            &server.message.serialize(),
            &context,
            offer.server_id(),
        )
        .unwrap();
        let server = server
            .state
            .finish(client.message, parameters(&context, offer.server_id()))
            .unwrap();
        let key = noise_key(&client.session_key, &context).unwrap();
        assert_eq!(key, noise_key(&server.session_key, &context).unwrap());
        assert_ne!(
            key,
            noise_key(&server.session_key, b"other protocol").unwrap()
        );
        assert!(offer.consume(&[], &context).is_err());
    }
    #[test]
    fn wrong_code_consumes_offer_and_never_authenticates() {
        let context = context(SESSION, "first", "second").unwrap();
        let mut offer = Offer::new(SESSION, "first", "12345678").unwrap();
        let client = client_start("87654321").unwrap();
        let server = offer
            .consume(&client.message.serialize(), &context)
            .unwrap();
        assert!(
            client_finish(
                client.state,
                "87654321",
                &server.message.serialize(),
                &context,
                offer.server_id()
            )
            .is_err()
        );
        assert!(offer.consume(&[], &context).is_err());
    }
    #[test]
    fn expired_and_malformed_attempts_are_consumed() {
        let context = context(SESSION, "first", "second").unwrap();
        let mut offer = Offer::new(SESSION, "first", "12345678").unwrap();
        offer.deadline = Instant::now();
        assert!(offer.consume(&[], &context).is_err());
        assert!(offer.registration.is_none());
        let mut offer = Offer::new(SESSION, "first", "12345678").unwrap();
        assert!(offer.consume(&[1, 2, 3], &context).is_err());
        assert!(offer.registration.is_none());
    }
    #[test]
    fn transcript_host_and_session_mismatch_rejects_authentication() {
        let server_context = context(SESSION, "first", "second").unwrap();
        let mut offer = Offer::new(SESSION, "first", "12345678").unwrap();
        let client = client_start("12345678").unwrap();
        let server = offer
            .consume(&client.message.serialize(), &server_context)
            .unwrap();
        let wrong_context = context(SESSION, "first", "third").unwrap();
        assert!(
            client_finish(
                client.state,
                "12345678",
                &server.message.serialize(),
                &wrong_context,
                offer.server_id()
            )
            .is_err()
        );
    }
}
