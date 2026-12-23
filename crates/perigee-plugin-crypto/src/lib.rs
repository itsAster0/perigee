//! Signing keys for packs (`@perigee/crypto`). A key is made here, stays in the host's
//! [`SecretStore`] and never reaches a script.

#![forbid(unsafe_code)]

#[rustfmt::skip]
#[path = "../generated/rust/modules.rs"]
pub mod modules;

mod base64;

use std::fs::File;
use std::io::Read;
use std::sync::Arc;

use ed25519_dalek::{Signer, SigningKey};
use perigee_sdk::{
    Call, ContextScope, Module, ModuleFactory, Plugin, PluginError, Registrar, SDK_VERSION,
    SecretError, SecretStore,
};
use perigee_types::{ModuleFault, ModuleSpec, VersionRange};

use crate::modules::crypto::{
    CreateKeyArgs, CreateKeyResult, DeleteKeyArgs, PublicKeyArgs, SCRIPT, SignArgs, spec,
};
use crate::modules::{CryptoAdapter, CryptoModule, ModuleValue, Pending};

/// Registers `@perigee/crypto`. Packs need the grant `crypto.sign`.
#[derive(Clone)]
pub struct CryptoPlugin(Arc<dyn SecretStore>);

impl CryptoPlugin {
    /// Keeps the keys in `secrets`. Every pack with the grant shares them.
    pub fn new(secrets: Arc<dyn SecretStore>) -> Self {
        Self(secrets)
    }
}

impl Plugin for CryptoPlugin {
    fn id(&self) -> &'static str {
        "@perigee/crypto"
    }

    fn api(&self) -> VersionRange {
        VersionRange::compatible(SDK_VERSION)
    }

    fn register(&self, registrar: &mut Registrar) -> Result<(), PluginError> {
        registrar.module(Arc::new(Factory(spec(), self.0.clone())));
        registrar.script(SCRIPT);
        Ok(())
    }
}

struct Factory(ModuleSpec, Arc<dyn SecretStore>);

impl ModuleFactory for Factory {
    fn spec(&self) -> &ModuleSpec {
        &self.0
    }

    fn open(&self, _scope: ContextScope) -> Result<Box<dyn Module>, ModuleFault> {
        Ok(Box::new(CryptoAdapter(Keys(self.1.clone()))))
    }
}

/// The first byte of a stored key says what follows.
const ED25519: u8 = 1;

fn fault(error: SecretError) -> ModuleFault {
    match error {
        SecretError::Full => ModuleFault::limit("too many keys"),
        SecretError::Unavailable => ModuleFault::unavailable("secure storage is unavailable"),
    }
}

/// A new key is only as good as this, so there is no other source to fall back to.
fn new_seed() -> Result<[u8; 32], ModuleFault> {
    let mut seed = [0; 32];
    File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut seed))
        .map_err(|_| ModuleFault::unavailable("no random numbers"))?;
    Ok(seed)
}

fn load(secrets: &dyn SecretStore, name: &str) -> Result<Option<SigningKey>, ModuleFault> {
    let Some(stored) = secrets.load(name).map_err(fault)? else {
        return Ok(None);
    };
    let seed = match stored.split_first() {
        Some((&ED25519, seed)) => seed.try_into().ok(),
        _ => None,
    };
    // Perhaps a later version of the app made it.
    let seed: &[u8; 32] = seed.ok_or(ModuleFault::unavailable("unknown kind of key"))?;
    Ok(Some(SigningKey::from_bytes(seed)))
}

fn public(key: &SigningKey) -> String {
    base64::encode(key.verifying_key().as_bytes())
}

fn create(secrets: &dyn SecretStore, name: &str) -> Result<CreateKeyResult, ModuleFault> {
    let mut created = false;
    if load(secrets, name)?.is_none() {
        let mut stored = vec![ED25519];
        stored.extend_from_slice(&new_seed()?);
        // Someone else may have been faster. Theirs is then the key.
        created = secrets.add(name, &stored).map_err(fault)?;
    }
    // What was really stored counts.
    let key = load(secrets, name)?.ok_or(ModuleFault::unavailable("the key is gone again"))?;
    Ok(CreateKeyResult {
        public_key: public(&key),
        created,
    })
}

struct Keys(Arc<dyn SecretStore>);

impl Keys {
    /// Disks and signatures take their time, so everything runs on a worker.
    fn with<T: ModuleValue + 'static>(
        &self,
        name: String,
        run: impl FnOnce(&dyn SecretStore, &str) -> Result<T, ModuleFault> + Send + 'static,
    ) -> Result<Pending<T>, ModuleFault> {
        let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._-".contains(&byte);
        if !(1..=64).contains(&name.len()) || !name.bytes().all(plain) {
            return Err(ModuleFault::invalid_argument("invalid key name"));
        }
        let secrets = self.0.clone();
        Ok(Pending::worker(move |cancel| {
            if cancel.is_cancelled() {
                return Err(ModuleFault::cancelled("key call cancelled"));
            }
            run(&*secrets, &name)
        }))
    }
}

impl CryptoModule for Keys {
    fn create_key(
        &mut self,
        _: &mut Call<'_>,
        args: CreateKeyArgs,
    ) -> Result<Pending<CreateKeyResult>, ModuleFault> {
        self.with(args.name, create)
    }

    fn public_key(
        &mut self,
        _: &mut Call<'_>,
        args: PublicKeyArgs,
    ) -> Result<Pending<Option<String>>, ModuleFault> {
        self.with(args.name, |secrets, name| {
            Ok(load(secrets, name)?.as_ref().map(public))
        })
    }

    fn sign(&mut self, _: &mut Call<'_>, args: SignArgs) -> Result<Pending<String>, ModuleFault> {
        let message = match (args.text, args.base64) {
            (Some(text), None) => text.into_bytes(),
            (None, Some(text)) => {
                base64::decode(&text).ok_or(ModuleFault::invalid_argument("invalid base64"))?
            }
            _ => {
                let message = "sign either `text` or `base64`";
                return Err(ModuleFault::invalid_argument(message));
            }
        };
        self.with(args.name, move |secrets, name| {
            let missing = ModuleFault::invalid_argument("no key with this name");
            let key = load(secrets, name)?.ok_or(missing)?;
            Ok(base64::encode(&key.sign(&message).to_bytes()))
        })
    }

    fn delete_key(
        &mut self,
        _: &mut Call<'_>,
        args: DeleteKeyArgs,
    ) -> Result<Pending<bool>, ModuleFault> {
        self.with(args.name, |secrets, name| {
            secrets.delete(name).map_err(fault)
        })
    }
}
