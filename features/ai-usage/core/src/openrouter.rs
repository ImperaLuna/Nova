use super::endpoint::{self, Problem};
use nova_ai_usage_api::Credit;
use serde::Deserialize;
use std::path::{Path, PathBuf};

pub const API_URL: &str = "https://openrouter.ai/api/v1";
pub const KEY_FILE: &str = "openrouter-key";
const KEYS_PER_PAGE: usize = 100;
const MAX_KEY_PAGES: usize = 20;
const COMPANY: &str = "OpenRouter";

pub fn default_key_file() -> PathBuf {
    nova_paths::config_dir().join(KEY_FILE)
}

pub struct Key(String);

pub fn read_key(path: &Path) -> Result<Key, Problem> {
    let text = endpoint::read_private(path)?;
    let key = text.trim();
    if key.is_empty() {
        return Err(Problem::SignedOut);
    }
    if !key.chars().all(|letter| letter.is_ascii_graphic()) {
        return Err(Problem::Failed(format!("{} has to hold the key and nothing else", path.display())));
    }
    Ok(Key(key.to_owned()))
}

#[derive(Deserialize)]
struct Answer<T> {
    data: T,
}

#[derive(Deserialize)]
struct Account {
    total_credits: f64,
    total_usage: f64,
}

#[derive(Default, Deserialize)]
struct Spent {
    usage_daily: f64,
    usage_weekly: f64,
    usage_monthly: f64,
}

pub fn fetch(url: &str, key: &Key, stopped: &dyn Fn() -> bool) -> Result<Credit, Problem> {
    let account: Account = get(&format!("{url}/credits"), key)?;
    let mut spent = Spent::default();
    for page in 0..MAX_KEY_PAGES {
        if stopped() {
            return Err(Problem::Stopped);
        }
        let offset = page * KEYS_PER_PAGE;
        let keys: Vec<Spent> =
            get(&format!("{url}/keys?include_disabled=true&include_expired=true&offset={offset}"), key)?;
        for key in &keys {
            spent.usage_daily += key.usage_daily;
            spent.usage_weekly += key.usage_weekly;
            spent.usage_monthly += key.usage_monthly;
        }
        if keys.len() < KEYS_PER_PAGE {
            return Ok(credit(&account, &spent));
        }
    }
    Err(Problem::Failed(format!("the account has more than {} keys", MAX_KEY_PAGES * KEYS_PER_PAGE)))
}

fn get<T: serde::de::DeserializeOwned>(url: &str, key: &Key) -> Result<T, Problem> {
    let authorization = format!("Bearer {}", key.0);
    let json = endpoint::get_json(url, &[("Authorization", &authorization)], COMPANY)?;
    let answer: Answer<T> =
        serde_json::from_value(json).map_err(|e| Problem::Failed(format!("unexpected answer: {e}")))?;
    Ok(answer.data)
}

fn credit(account: &Account, spent: &Spent) -> Credit {
    Credit {
        left_cents: cents(account.total_credits - account.total_usage),
        today_cents: cents(spent.usage_daily),
        week_cents: cents(spent.usage_weekly),
        month_cents: cents(spent.usage_monthly),
    }
}

fn cents(dollars: f64) -> i64 {
    (dollars * 100.0).round() as i64
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn key_file(name: &str, text: &str, mode: u32) -> (nova_test_support::TempDir, PathBuf) {
        let dir = nova_test_support::TempDir::new(&format!("openrouter-{name}"));
        let path = dir.join(KEY_FILE);
        std::fs::write(&path, text).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        (dir, path)
    }

    fn problem(path: &Path) -> Option<Problem> {
        read_key(path).err()
    }

    #[test]
    fn the_key_is_the_files_only_line() {
        let (_dir, path) = key_file("ok", "sk-or-v1-abc\n", 0o600);
        assert_eq!(read_key(&path).map(|key| key.0).ok().as_deref(), Some("sk-or-v1-abc"));
    }

    #[test]
    fn no_file_and_an_empty_one_mean_there_is_no_key() {
        let (dir, path) = key_file("empty", "\n", 0o600);
        assert_eq!(problem(&path), Some(Problem::SignedOut));
        assert_eq!(problem(&dir.join("missing")), Some(Problem::SignedOut));
    }

    #[test]
    fn a_key_others_can_read_is_not_used() {
        let (_dir, path) = key_file("open", "sk-or-v1-abc", 0o644);
        assert_eq!(problem(&path), Some(Problem::Unsafe(path.clone())));
    }

    #[test]
    fn a_file_with_more_than_a_key_never_shows_its_contents() {
        let (_dir, path) = key_file("two", "sk-or-v1-abc\nsk-or-v1-def", 0o600);
        let Some(Problem::Failed(e)) = problem(&path) else { panic!() };
        assert!(!e.contains("sk-or"), "{e}");
    }

    #[test]
    fn money_is_rounded_to_cents_and_can_be_owed() {
        let account = Account { total_credits: 100.5, total_usage: 25.754 };
        let spent = Spent { usage_daily: 0.004, usage_weekly: 3.176, usage_monthly: 7.6 };
        assert_eq!(
            credit(&account, &spent),
            Credit { left_cents: 7475, today_cents: 0, week_cents: 318, month_cents: 760 }
        );
        assert_eq!(credit(&Account { total_credits: 5.0, total_usage: 5.25 }, &spent).left_cents, -25);
    }
}
