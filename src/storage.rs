
use crate::{util, Credential, CredentialRequest};
use std::{error::Error};
use keyring::Entry;

fn fetch_keychain_credential(request: &CredentialRequest) -> Option<Credential> {
    let client_id = request.client_id();
    let data = Entry::new(&request.host, &client_id).and_then(|entry| entry.get_password());

    match data {
        Ok(d) => {
            match serde_json::from_str(d.as_str()) {
                Ok(stored) => Some(stored),
                _ => None
            }
        },
        _ => None
    }
}

/// The credential stored in the OS keychain for `host` and `client_id`, if any.
/// Unlike credential lookups during `get`, keychain errors are returned instead of ignored.
pub fn keychain_credential(host: &str, client_id: &str) -> Result<Option<Credential>, Box<dyn Error>> {
    match Entry::new(host, client_id)?.get_password() {
        Ok(data) => Ok(Some(serde_json::from_str(&data)?)),
        Err(keyring::Error::NoEntry) => Ok(None),
        Err(e) => Err(Box::new(e)),
    }
}

fn fetch_file_credential(request: &CredentialRequest) -> Option<Credential> {
    let client_id = request.client_id();

    request.config.credential_for(client_id)
}

/// The stored credential for `request`, from the keychain or the config file.
///
/// When both hold one, the one that expires later wins: if a keychain write failed,
/// `store_credential` fell back to the config file, so the keychain copy is stale and its
/// refresh token has already been used.
pub fn fetch_credential(request: &CredentialRequest) -> Option<Credential> {
    newest(fetch_keychain_credential(request), fetch_file_credential(request))
}

fn newest(keychain: Option<Credential>, file: Option<Credential>) -> Option<Credential> {
    match (keychain, file) {
        (Some(k), Some(f)) => {
            if f.expires_after(&k) {
                util::trace("store", "config file credential is newer than the keychain's, using it", Some("store"));
                Some(f)
            } else {
                Some(k)
            }
        },
        (k, f) => k.or(f),
    }
}

fn store_keychain_credential(credential: &mut Credential, request: &CredentialRequest) -> Result<(), Box<dyn Error>> {
    let client_id = request.client_id();
    credential.client_id = client_id.clone();

    let credentials_json = serde_json::to_string(&credential)?;

    let entry = Entry::new(&request.host, &client_id)?;

    match entry.set_password(&credentials_json) {
        Ok(_) => Ok(()),
        Err(e) => Err(Box::new(e)),
    }
}

fn store_file_credential(credential: &mut Credential, request: &mut CredentialRequest) -> Result<(), Box<dyn Error>> {
    let client_id = request.client_id();
    credential.client_id = client_id;
    match request.config.store_credential(credential) {
        Ok(_) => Ok(()),
        Err(e) => Err(Box::new(e))
    }
}

pub fn store_credential(credential: &mut Credential, request: &mut CredentialRequest) -> Result<(), Box<dyn Error>> {
    match store_keychain_credential(credential, request) {
        Ok(_) => Ok(()),
        Err(e) => {
            eprintln!("github-keychain: could not save to the keychain ({}), saving to the config file instead", e);
            store_file_credential(credential, request)
        }
    }
}

fn delete_keychain_credential(request: &CredentialRequest) -> Result<(), Box<dyn Error>> {
    let client_id = request.client_id();
    let host = request.host.clone();
    let entry = Entry::new(&host, &client_id)?;

    match entry.delete_credential() {
        Ok(_) => Ok(()),
        Err(e) => Err(Box::new(e)),
    }
}

fn delete_file_credential(request: &mut CredentialRequest) -> Result<(), Box<dyn Error>> {
    match request.delete_credential() {
        Ok(_) => Ok(()),
        Err(e) => Err(Box::new(e))
    }
}

pub fn delete_credential(request: &mut CredentialRequest) -> Result<(), Box<dyn Error>> {
    let keychain_result = delete_keychain_credential(request);

    if keychain_result.is_ok() {
        return keychain_result
    }

    delete_file_credential(request)
}

#[cfg(test)]
mod tests {
    use super::newest;
    use crate::Credential;

    fn cred(token: &str, expiry: &str) -> Credential {
        Credential { client_id: "id".into(), token: token.into(), expiry: expiry.into(), refresh_token: String::new() }
    }

    #[test]
    fn newest_prefers_the_later_expiry() {
        let stale = cred("stale", "2026-09-26T23:08:01+00:00");
        let fresh = cred("fresh", "2026-11-19T00:37:26+00:00");
        // keychain is the first argument, the config file the second
        assert_eq!(newest(Some(stale.clone()), Some(fresh.clone())).unwrap().token, "fresh");
        assert_eq!(newest(Some(fresh), Some(stale)).unwrap().token, "fresh");
    }

    #[test]
    fn newest_prefers_the_keychain_on_a_tie_or_without_expiries() {
        let t = "2026-11-19T00:37:26+00:00";
        assert_eq!(newest(Some(cred("keychain", t)), Some(cred("file", t))).unwrap().token, "keychain");
        assert_eq!(newest(Some(cred("keychain", "")), Some(cred("file", ""))).unwrap().token, "keychain");
        assert_eq!(newest(Some(cred("keychain", t)), Some(cred("file", ""))).unwrap().token, "keychain");
    }

    #[test]
    fn newest_uses_whichever_exists() {
        assert_eq!(newest(None, Some(cred("file", ""))).unwrap().token, "file");
        assert_eq!(newest(Some(cred("keychain", "")), None).unwrap().token, "keychain");
        assert!(newest(None, None).is_none());
    }
}
