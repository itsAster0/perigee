//! An existing Rust application's own exports. Knows nothing about Perigee.
boltffi::scaffolding!();
use boltffi::*;
use std::sync::atomic::{AtomicU32, Ordering};

#[data]
#[derive(Clone, Debug)]
pub struct AccountConfig {
    pub name: String,
}

#[error]
#[derive(Clone, Debug)]
pub enum AccountError {
    Empty,
}

#[export]
pub struct Account {
    name: String,
    syncs: AtomicU32,
}

#[export]
impl Account {
    pub fn new(config: AccountConfig) -> Result<Account, AccountError> {
        if config.name.is_empty() {
            return Err(AccountError::Empty);
        }
        Ok(Account { name: config.name, syncs: AtomicU32::new(0) })
    }
    pub fn sync(&self) -> String {
        format!("{}:{}", self.name, self.syncs.fetch_add(1, Ordering::Relaxed) + 1)
    }
}

#[export]
pub fn app_version() -> String {
    "app-1".into()
}
