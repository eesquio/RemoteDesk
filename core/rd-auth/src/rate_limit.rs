//! Limitação de tentativas inválidas por endereço IP.

use std::collections::HashMap;
use std::net::IpAddr;
use std::time::{Duration, Instant};

const MAX_TRACKED: usize = 4096;

#[derive(Debug, Clone, Copy)]
struct Entry {
    failures: u32,
    window_start: Instant,
    blocked_until: Option<Instant>,
}

/// Após `max_failures` falhas dentro de `window`, o IP fica bloqueado por
/// `block_for`. Um sucesso zera o contador.
#[derive(Debug)]
pub struct RateLimiter {
    max_failures: u32,
    window: Duration,
    block_for: Duration,
    entries: HashMap<IpAddr, Entry>,
}

impl Default for RateLimiter {
    fn default() -> Self {
        Self::new(5, Duration::from_secs(10 * 60), Duration::from_secs(5 * 60))
    }
}

impl RateLimiter {
    pub fn new(max_failures: u32, window: Duration, block_for: Duration) -> Self {
        Self {
            max_failures,
            window,
            block_for,
            entries: HashMap::new(),
        }
    }

    pub fn is_blocked(&mut self, ip: IpAddr) -> bool {
        let now = Instant::now();
        match self.entries.get(&ip) {
            Some(Entry {
                blocked_until: Some(until),
                ..
            }) if now < *until => true,
            Some(Entry {
                blocked_until: Some(_),
                ..
            }) => {
                self.entries.remove(&ip);
                false
            }
            _ => false,
        }
    }

    /// Registra uma falha. Retorna `true` se o IP passou a ficar bloqueado.
    pub fn record_failure(&mut self, ip: IpAddr) -> bool {
        let now = Instant::now();
        self.prune(now);
        let e = self.entries.entry(ip).or_insert(Entry {
            failures: 0,
            window_start: now,
            blocked_until: None,
        });
        if now.duration_since(e.window_start) > self.window {
            e.failures = 0;
            e.window_start = now;
        }
        e.failures += 1;
        if e.failures >= self.max_failures {
            e.blocked_until = Some(now + self.block_for);
            true
        } else {
            false
        }
    }

    pub fn record_success(&mut self, ip: IpAddr) {
        self.entries.remove(&ip);
    }

    fn prune(&mut self, now: Instant) {
        if self.entries.len() < MAX_TRACKED {
            return;
        }
        let window = self.window;
        self.entries.retain(|_, e| match e.blocked_until {
            Some(until) => now < until,
            None => now.duration_since(e.window_start) <= window,
        });
        // Se ainda estiver cheio (ataque distribuído), descarta entradas não
        // bloqueadas para limitar memória; IPs bloqueados são preservados.
        if self.entries.len() >= MAX_TRACKED {
            self.entries.retain(|_, e| e.blocked_until.is_some());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 168, 0, n])
    }

    #[test]
    fn blocks_after_max_failures() {
        let mut rl = RateLimiter::new(3, Duration::from_secs(60), Duration::from_secs(60));
        assert!(!rl.record_failure(ip(1)));
        assert!(!rl.record_failure(ip(1)));
        assert!(!rl.is_blocked(ip(1)));
        assert!(rl.record_failure(ip(1)));
        assert!(rl.is_blocked(ip(1)));
        assert!(!rl.is_blocked(ip(2)));
    }

    #[test]
    fn success_resets() {
        let mut rl = RateLimiter::new(2, Duration::from_secs(60), Duration::from_secs(60));
        rl.record_failure(ip(1));
        rl.record_success(ip(1));
        assert!(!rl.record_failure(ip(1)));
    }

    #[test]
    fn block_expires() {
        let mut rl = RateLimiter::new(1, Duration::from_secs(60), Duration::from_millis(1));
        rl.record_failure(ip(1));
        std::thread::sleep(Duration::from_millis(5));
        assert!(!rl.is_blocked(ip(1)));
    }
}
