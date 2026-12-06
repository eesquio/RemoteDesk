//! Pareamento seguro entre dois dispositivos.
//!
//! 1. O Host exibe um código temporário de 8 dígitos ([`PairingWindow`]).
//! 2. O cliente digita (ou lê por QR) o código.
//! 3. Ambos executam SPAKE2 (PAKE padronizado, RFC 9382) usando o código
//!    como senha e as impressões digitais TLS dos dois lados como
//!    identidades. Um intermediário (MITM) apresentaria certificados
//!    diferentes a cada lado, resultando em chaves diferentes.
//! 4. Cada lado prova que derivou a mesma chave com um HMAC-SHA256
//!    (confirmação de chave). Só então o dispositivo é salvo como confiável.
//!
//! O código nunca trafega pela rede, e cada tentativa permite testar apenas
//! um palpite (ataque de dicionário offline não é possível com SPAKE2).

use hmac::{Hmac, Mac};
use rand::Rng;
use rd_identity::Fingerprint;
use sha2::Sha256;
use spake2::{Ed25519Group, Identity, Password, Spake2};
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

type HmacSha256 = Hmac<Sha256>;

/// Tentativas permitidas por código antes de ele ser invalidado.
pub const MAX_ATTEMPTS_PER_CODE: u32 = 5;
/// Validade padrão de um código.
pub const DEFAULT_CODE_TTL: Duration = Duration::from_secs(5 * 60);

const LABEL_CLIENT: &[u8] = b"remotedesk-pair-confirm-client-v1";
const LABEL_HOST: &[u8] = b"remotedesk-pair-confirm-host-v1";

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum PairingError {
    #[error("mensagem de pareamento inválida")]
    BadMessage,
    #[error("confirmação de pareamento não confere (código incorreto ou interceptação)")]
    ConfirmationMismatch,
}

/// Código numérico de 8 dígitos (≈ 26,6 bits), exibido como `1234-5678`.
#[derive(Clone, PartialEq, Eq)]
pub struct PairingCode(Zeroizing<String>);

impl PairingCode {
    pub fn generate() -> Self {
        let n: u32 = rand::rngs::OsRng.gen_range(0..100_000_000);
        PairingCode(Zeroizing::new(format!("{n:08}")))
    }

    /// Aceita entrada do usuário com hífens ou espaços. Exige 8 dígitos.
    pub fn parse(input: &str) -> Option<Self> {
        let digits: String = input.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        if digits.len() == 8 && digits.chars().all(|c| c.is_ascii_digit()) {
            Some(PairingCode(Zeroizing::new(digits)))
        } else {
            None
        }
    }

    pub fn display(&self) -> String {
        format!("{}-{}", &self.0[..4], &self.0[4..])
    }

    fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }
}

impl std::fmt::Debug for PairingCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PairingCode(****)")
    }
}

/// Janela de pareamento aberta no Host: código, validade e tentativas.
#[derive(Debug)]
pub struct PairingWindow {
    code: PairingCode,
    expires_at: Instant,
    attempts_left: u32,
}

impl PairingWindow {
    pub fn open(ttl: Duration) -> Self {
        Self::with_code(PairingCode::generate(), ttl)
    }

    pub fn with_code(code: PairingCode, ttl: Duration) -> Self {
        Self {
            code,
            expires_at: Instant::now() + ttl,
            attempts_left: MAX_ATTEMPTS_PER_CODE,
        }
    }

    pub fn code(&self) -> &PairingCode {
        &self.code
    }

    pub fn expires_in(&self) -> Duration {
        self.expires_at.saturating_duration_since(Instant::now())
    }

    pub fn is_usable(&self) -> bool {
        self.attempts_left > 0 && Instant::now() < self.expires_at
    }

    /// Reserva uma tentativa. Cada início de pareamento consome uma, mesmo
    /// que a conexão seja abandonada, impedindo tentativas paralelas além do
    /// limite. Retorna o código para a troca SPAKE2.
    pub fn take_attempt(&mut self) -> Option<PairingCode> {
        if !self.is_usable() {
            return None;
        }
        self.attempts_left -= 1;
        Some(self.code.clone())
    }

    pub fn attempts_left(&self) -> u32 {
        self.attempts_left
    }
}

/// Papel na troca SPAKE2: cliente = lado A, Host = lado B.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Client,
    Host,
}

/// Uma troca SPAKE2 em andamento.
pub struct PairingExchange {
    role: Role,
    state: Spake2<Ed25519Group>,
    transcript: Vec<u8>,
}

/// Resultado de uma troca concluída: chave compartilhada.
pub struct PairingKeys {
    role: Role,
    key: Zeroizing<Vec<u8>>,
    transcript: Vec<u8>,
}

impl PairingExchange {
    /// Inicia a troca. `client_fp` e `host_fp` são as impressões digitais
    /// vistas NESTA conexão TLS.
    pub fn start(
        role: Role,
        code: &PairingCode,
        client_fp: &Fingerprint,
        host_fp: &Fingerprint,
    ) -> (Self, Vec<u8>) {
        let password = Password::new(code.as_bytes());
        let id_a = Identity::new(client_fp.as_bytes());
        let id_b = Identity::new(host_fp.as_bytes());
        let (state, msg) = match role {
            Role::Client => Spake2::<Ed25519Group>::start_a(&password, &id_a, &id_b),
            Role::Host => Spake2::<Ed25519Group>::start_b(&password, &id_a, &id_b),
        };
        let mut transcript = Vec::with_capacity(64);
        transcript.extend_from_slice(client_fp.as_bytes());
        transcript.extend_from_slice(host_fp.as_bytes());
        (
            Self {
                role,
                state,
                transcript,
            },
            msg,
        )
    }

    pub fn finish(self, peer_msg: &[u8]) -> Result<PairingKeys, PairingError> {
        let key = self
            .state
            .finish(peer_msg)
            .map_err(|_| PairingError::BadMessage)?;
        Ok(PairingKeys {
            role: self.role,
            key: Zeroizing::new(key),
            transcript: self.transcript,
        })
    }
}

impl PairingKeys {
    fn mac(&self, label: &[u8]) -> Vec<u8> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC aceita qualquer tamanho");
        mac.update(label);
        mac.update(&self.transcript);
        mac.finalize().into_bytes().to_vec()
    }

    fn verify(&self, label: &[u8], tag: &[u8]) -> Result<(), PairingError> {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(&self.key).expect("HMAC aceita qualquer tamanho");
        mac.update(label);
        mac.update(&self.transcript);
        // Comparação em tempo constante.
        mac.verify_slice(tag).map_err(|_| PairingError::ConfirmationMismatch)
    }

    /// Confirmação que ESTE lado envia.
    pub fn my_confirmation(&self) -> Vec<u8> {
        match self.role {
            Role::Client => self.mac(LABEL_CLIENT),
            Role::Host => self.mac(LABEL_HOST),
        }
    }

    /// Verifica a confirmação recebida do outro lado.
    pub fn verify_peer(&self, tag: &[u8]) -> Result<(), PairingError> {
        match self.role {
            Role::Client => self.verify(LABEL_HOST, tag),
            Role::Host => self.verify(LABEL_CLIENT, tag),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(b: u8) -> Fingerprint {
        Fingerprint([b; 32])
    }

    fn run(
        client_code: &str,
        host_code: &str,
        client_view: (Fingerprint, Fingerprint),
        host_view: (Fingerprint, Fingerprint),
    ) -> (Result<(), PairingError>, Result<(), PairingError>) {
        let cc = PairingCode::parse(client_code).unwrap();
        let hc = PairingCode::parse(host_code).unwrap();
        let (c, c_msg) = PairingExchange::start(Role::Client, &cc, &client_view.0, &client_view.1);
        let (h, h_msg) = PairingExchange::start(Role::Host, &hc, &host_view.0, &host_view.1);
        let ck = c.finish(&h_msg).unwrap();
        let hk = h.finish(&c_msg).unwrap();
        let host_check = hk.verify_peer(&ck.my_confirmation());
        let client_check = ck.verify_peer(&hk.my_confirmation());
        (client_check, host_check)
    }

    #[test]
    fn same_code_and_identities_succeed() {
        let (c, h) = run("1234-5678", "12345678", (fp(1), fp(2)), (fp(1), fp(2)));
        assert_eq!(c, Ok(()));
        assert_eq!(h, Ok(()));
    }

    #[test]
    fn wrong_code_fails() {
        let (c, h) = run("1234-5678", "1234-5679", (fp(1), fp(2)), (fp(1), fp(2)));
        assert_eq!(c, Err(PairingError::ConfirmationMismatch));
        assert_eq!(h, Err(PairingError::ConfirmationMismatch));
    }

    #[test]
    fn man_in_the_middle_fails_even_with_right_code() {
        // O cliente vê o certificado do atacante (fp 9) em vez do Host (fp 2).
        let (c, h) = run("1234-5678", "1234-5678", (fp(1), fp(9)), (fp(1), fp(2)));
        assert!(c.is_err());
        assert!(h.is_err());
    }

    #[test]
    fn code_parsing() {
        assert!(PairingCode::parse("1234 5678").is_some());
        assert!(PairingCode::parse("1234-567").is_none());
        assert!(PairingCode::parse("abcd-efgh").is_none());
        let c = PairingCode::generate();
        assert_eq!(c.display().len(), 9);
        assert!(PairingCode::parse(&c.display()).is_some());
        assert_eq!(format!("{c:?}"), "PairingCode(****)");
    }

    #[test]
    fn window_limits_attempts() {
        let mut w = PairingWindow::open(DEFAULT_CODE_TTL);
        for _ in 0..MAX_ATTEMPTS_PER_CODE {
            assert!(w.take_attempt().is_some());
        }
        assert!(w.take_attempt().is_none());
        assert!(!w.is_usable());
    }

    #[test]
    fn window_expires() {
        let mut w = PairingWindow::open(Duration::from_millis(0));
        std::thread::sleep(Duration::from_millis(5));
        assert!(w.take_attempt().is_none());
    }

    #[test]
    fn garbage_spake_message_is_rejected() {
        let code = PairingCode::generate();
        let (c, _) = PairingExchange::start(Role::Client, &code, &fp(1), &fp(2));
        assert!(matches!(c.finish(b"lixo"), Err(PairingError::BadMessage)));
    }
}
