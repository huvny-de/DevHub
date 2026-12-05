//! Master-password strength policy.
//!
//! The sync file can be copied by anyone who gets into the Google account (or the
//! synced folder) and attacked offline without rate limits, so the only real
//! defence is a password that is expensive to guess even with Argon2id in front.
//! Strength is estimated with zxcvbn (dictionaries, keyboard patterns, dates,
//! leetspeak…), not by counting character classes.

use serde::Serialize;

pub const MIN_LEN: usize = 12;
/// zxcvbn score 3 = needs more than ~10^8 guesses.
pub const MIN_SCORE: u8 = 3;
/// Deliberately pessimistic offline rate against Argon2id (64 MiB, t=3) on a
/// dedicated multi-GPU rig. Used only for the human-readable estimate.
const ATTACK_GUESSES_PER_SEC: f64 = 10_000.0;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordCheck {
    /// 0–4 (zxcvbn).
    pub score: u8,
    /// Meets the policy required for a new master password.
    pub ok: bool,
    /// Rough average time to guess it offline, in Vietnamese.
    pub crack_time: String,
    /// Why it is rejected (empty when `ok`).
    pub problems: Vec<String>,
}

pub fn check(password: &str) -> PasswordCheck {
    let len = password.chars().count();
    if len == 0 {
        return PasswordCheck {
            score: 0,
            ok: false,
            crack_time: String::new(),
            problems: vec![format!("Cần ít nhất {MIN_LEN} ký tự")],
        };
    }
    let entropy = zxcvbn::zxcvbn(password, &["devhub", "dev hub", "master", "password", "vault"]);
    let score: u8 = entropy.score().into();
    let mut problems = Vec::new();
    if len < MIN_LEN {
        problems.push(format!("Cần ít nhất {MIN_LEN} ký tự (hiện có {len})"));
    }
    if score < MIN_SCORE {
        problems.push(
            "Quá dễ đoán — dùng passphrase 4–5 từ ngẫu nhiên, tránh tên, ngày sinh, từ quen thuộc hay mẫu bàn phím"
                .into(),
        );
    }
    // On average an attacker finds it halfway through the search space.
    let seconds = 10f64.powf(entropy.guesses_log10()) / 2.0 / ATTACK_GUESSES_PER_SEC;
    PasswordCheck {
        score,
        ok: problems.is_empty(),
        crack_time: human_duration(seconds),
        problems,
    }
}

/// Rejects a password that does not meet the policy for a new master password.
pub fn require_strong(password: &str) -> crate::error::AppResult<()> {
    let c = check(password);
    if c.ok {
        Ok(())
    } else {
        Err(crate::error::AppError::Invalid(format!(
            "master password chưa đủ mạnh: {}",
            c.problems.join("; ")
        )))
    }
}

fn human_duration(seconds: f64) -> String {
    const MIN: f64 = 60.0;
    const HOUR: f64 = 3600.0;
    const DAY: f64 = 86_400.0;
    const YEAR: f64 = 365.25 * DAY;
    if !seconds.is_finite() || seconds >= 1e6 * YEAR {
        "hơn 1 triệu năm".into()
    } else if seconds < MIN {
        "vài giây".into()
    } else if seconds < HOUR {
        format!("~{} phút", (seconds / MIN).round())
    } else if seconds < DAY {
        format!("~{} giờ", (seconds / HOUR).round())
    } else if seconds < YEAR {
        format!("~{} ngày", (seconds / DAY).round())
    } else if seconds < 1000.0 * YEAR {
        format!("~{} năm", (seconds / YEAR).round())
    } else {
        format!("~{} nghìn năm", (seconds / YEAR / 1000.0).round())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_short_and_common() {
        assert!(!check("").ok);
        assert!(!check("Password123!").ok);
        assert!(!check("qwertyuiop12").ok);
        assert!(!check("abc").ok);
    }

    #[test]
    fn accepts_passphrase() {
        let c = check("ngựa vằn ăn phở lúc nửa đêm");
        assert!(c.ok, "{c:?}");
        assert!(check("violet-tractor-moss-ledger-87").ok);
    }

    #[test]
    fn durations() {
        assert_eq!(human_duration(5.0), "vài giây");
        assert_eq!(human_duration(7200.0), "~2 giờ");
        assert_eq!(human_duration(1e30), "hơn 1 triệu năm");
    }
}
