//! crypto family: hash (op-fanout), hmac_sign, ed25519_keygen/sign/verify,
//! password_strength.

use super::arg_str;
use crate::exec::ExecError;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use hmac::{Hmac, Mac};
use md5::Md5;
use serde_json::{json, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha512};

fn encode_digest(bytes: &[u8], output: &str) -> Result<String, ExecError> {
    match output {
        "hex" => Ok(hex::encode(bytes)),
        "base64" => Ok(B64.encode(bytes)),
        other => Err(ExecError::execution(format!(
            "output must be 'hex' or 'base64', got '{}'",
            other
        ))),
    }
}

pub fn hash(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let input = arg_str(args, "input")?;
    let output = args
        .get("output")
        .and_then(|v| v.as_str())
        .unwrap_or("hex");
    let algo = config.get("algo").and_then(|v| v.as_str()).unwrap_or("");
    let digest_bytes: Vec<u8> = match algo {
        "sha256" => Sha256::digest(input.as_bytes()).to_vec(),
        "sha512" => Sha512::digest(input.as_bytes()).to_vec(),
        "sha1" => Sha1::digest(input.as_bytes()).to_vec(),
        "md5" => Md5::digest(input.as_bytes()).to_vec(),
        "crc32" => crc32fast::hash(input.as_bytes()).to_be_bytes().to_vec(),
        other => {
            return Err(ExecError::execution(format!(
                "unknown hash algo '{}'",
                other
            )))
        }
    };
    Ok(json!({ "digest": encode_digest(&digest_bytes, output)?, "algo": algo }))
}

pub fn hmac_sign(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let message = arg_str(args, "message")?;
    let key = arg_str(args, "key")?;
    let output = args
        .get("output")
        .and_then(|v| v.as_str())
        .unwrap_or("hex");
    let algo = config.get("algo").and_then(|v| v.as_str()).unwrap_or("");
    let sig: Vec<u8> = match algo {
        "sha256" => {
            let mut mac = Hmac::<Sha256>::new_from_slice(key.as_bytes())
                .map_err(|_| ExecError::execution("invalid HMAC key"))?;
            mac.update(message.as_bytes());
            mac.finalize().into_bytes().to_vec()
        }
        "sha512" => {
            let mut mac = Hmac::<Sha512>::new_from_slice(key.as_bytes())
                .map_err(|_| ExecError::execution("invalid HMAC key"))?;
            mac.update(message.as_bytes());
            mac.finalize().into_bytes().to_vec()
        }
        other => {
            return Err(ExecError::execution(format!(
                "unknown hmac algo '{}'",
                other
            )))
        }
    };
    Ok(json!({ "signature": encode_digest(&sig, output)?, "algo": algo }))
}

pub fn ed25519_keygen(_args: &Value) -> Result<Value, ExecError> {
    let signing = SigningKey::generate(&mut rand::rngs::OsRng);
    let verifying = signing.verifying_key();
    // 64-byte keypair (secret seed || public key), Solana keypair convention.
    let mut keypair = Vec::with_capacity(64);
    keypair.extend_from_slice(&signing.to_bytes());
    keypair.extend_from_slice(&verifying.to_bytes());
    Ok(json!({
        "public_key_base58": bs58::encode(verifying.to_bytes()).into_string(),
        "secret_key_base58": bs58::encode(keypair).into_string(),
        "warning": "This keypair was generated server-side and returned over the wire. Do not hold real funds with it; generate high-value keys locally.",
    }))
}

fn signing_key_from_b58(s: &str) -> Result<SigningKey, ExecError> {
    let bytes = bs58::decode(s.trim())
        .into_vec()
        .map_err(|e| ExecError::execution(format!("secret_key_base58 is not valid base58: {}", e)))?;
    let seed: [u8; 32] = match bytes.len() {
        32 => bytes.as_slice().try_into().map_err(|_| ExecError::execution("bad key length"))?,
        64 => bytes[..32]
            .try_into()
            .map_err(|_| ExecError::execution("bad key length"))?,
        n => {
            return Err(ExecError::execution(format!(
                "secret key must be 32 bytes (seed) or 64 bytes (keypair), got {}",
                n
            )))
        }
    };
    Ok(SigningKey::from_bytes(&seed))
}

pub fn ed25519_sign(args: &Value) -> Result<Value, ExecError> {
    let message = arg_str(args, "message")?;
    let signing = signing_key_from_b58(arg_str(args, "secret_key_base58")?)?;
    let sig = signing.sign(message.as_bytes());
    Ok(json!({ "signature_base58": bs58::encode(sig.to_bytes()).into_string() }))
}

pub fn ed25519_verify(args: &Value) -> Result<Value, ExecError> {
    let message = arg_str(args, "message")?;
    let sig_bytes = bs58::decode(arg_str(args, "signature_base58")?.trim())
        .into_vec()
        .map_err(|e| ExecError::execution(format!("signature_base58 is not valid base58: {}", e)))?;
    let pk_bytes = bs58::decode(arg_str(args, "public_key_base58")?.trim())
        .into_vec()
        .map_err(|e| ExecError::execution(format!("public_key_base58 is not valid base58: {}", e)))?;
    let sig_arr: [u8; 64] = sig_bytes
        .as_slice()
        .try_into()
        .map_err(|_| ExecError::execution("signature must be 64 bytes"))?;
    let pk_arr: [u8; 32] = pk_bytes
        .as_slice()
        .try_into()
        .map_err(|_| ExecError::execution("public key must be 32 bytes"))?;
    let valid = match VerifyingKey::from_bytes(&pk_arr) {
        Ok(vk) => vk.verify(message.as_bytes(), &Signature::from_bytes(&sig_arr)).is_ok(),
        Err(_) => false,
    };
    Ok(json!({ "valid": valid }))
}

/// Entropy-based estimate. Args are never written to the audit log (only sizes).
pub fn password_strength(args: &Value) -> Result<Value, ExecError> {
    let password = arg_str(args, "password")?;
    let len = password.chars().count();
    let has_lower = password.chars().any(|c| c.is_ascii_lowercase());
    let has_upper = password.chars().any(|c| c.is_ascii_uppercase());
    let has_digit = password.chars().any(|c| c.is_ascii_digit());
    let has_symbol = password.chars().any(|c| !c.is_ascii_alphanumeric());
    let mut pool = 0.0f64;
    if has_lower {
        pool += 26.0;
    }
    if has_upper {
        pool += 26.0;
    }
    if has_digit {
        pool += 10.0;
    }
    if has_symbol {
        pool += 33.0;
    }
    if pool == 0.0 {
        pool = 1.0;
    }
    let entropy_bits = (len as f64 * pool.log2() * 10.0).round() / 10.0;
    let score = match entropy_bits {
        e if e < 28.0 => 0,
        e if e < 36.0 => 1,
        e if e < 60.0 => 2,
        e if e < 128.0 => 3,
        _ => 4,
    };
    // 1e10 guesses/second, average case (half the space).
    let seconds = (2f64.powf(entropy_bits) / 2.0) / 1e10;
    let crack_time_desc = humanize_seconds(seconds);
    let mut suggestions: Vec<String> = Vec::new();
    if len < 12 {
        suggestions.push("use at least 12 characters".into());
    }
    if !has_lower {
        suggestions.push("add lowercase letters".into());
    }
    if !has_upper {
        suggestions.push("add uppercase letters".into());
    }
    if !has_digit {
        suggestions.push("add digits".into());
    }
    if !has_symbol {
        suggestions.push("add symbols".into());
    }
    Ok(json!({
        "entropy_bits": entropy_bits,
        "score_0_4": score,
        "crack_time_desc": crack_time_desc,
        "suggestions": suggestions,
    }))
}

fn humanize_seconds(s: f64) -> String {
    if s < 1.0 {
        "instant".into()
    } else if s < 60.0 {
        format!("{:.0} seconds", s)
    } else if s < 3600.0 {
        format!("{:.0} minutes", s / 60.0)
    } else if s < 86400.0 {
        format!("{:.0} hours", s / 3600.0)
    } else if s < 31_557_600.0 {
        format!("{:.0} days", s / 86400.0)
    } else if s < 3_155_760_000.0 {
        format!("{:.0} years", s / 31_557_600.0)
    } else {
        "centuries".into()
    }
}
