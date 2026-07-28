//! identifiers family: uuid_generate, nanoid_generate, slug_id.

use super::arg_i64_opt;
use crate::exec::ExecError;
use rand::Rng;
use serde_json::{json, Value};

pub fn uuid_generate(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let count = arg_i64_opt(args, "count").unwrap_or(1);
    if !(1..=100).contains(&count) {
        return Err(ExecError::execution("count must be in 1..=100"));
    }
    let version = config
        .get("version")
        .and_then(|v| v.as_str())
        .unwrap_or("v4");
    let uuids: Vec<String> = (0..count)
        .map(|_| match version {
            "v7" => uuid::Uuid::now_v7().to_string(),
            _ => uuid::Uuid::new_v4().to_string(),
        })
        .collect();
    Ok(json!({ "uuids": uuids }))
}

const NANO_ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";

pub fn nanoid_generate(args: &Value) -> Result<Value, ExecError> {
    let length = arg_i64_opt(args, "length").unwrap_or(21);
    if !(1..=128).contains(&length) {
        return Err(ExecError::execution("length must be in 1..=128"));
    }
    let count = arg_i64_opt(args, "count").unwrap_or(1);
    if !(1..=100).contains(&count) {
        return Err(ExecError::execution("count must be in 1..=100"));
    }
    let mut rng = rand::thread_rng();
    let ids: Vec<String> = (0..count)
        .map(|_| {
            (0..length)
                .map(|_| NANO_ALPHABET[rng.gen_range(0..NANO_ALPHABET.len())] as char)
                .collect()
        })
        .collect();
    Ok(json!({ "ids": ids }))
}

const ADJECTIVES: &[&str] = &[
    "brave", "calm", "clever", "crisp", "daring", "eager", "fleet", "gentle", "keen", "lively",
    "lucid", "merry", "nimble", "polar", "proud", "quiet", "rapid", "sharp", "solid", "steady",
    "swift", "tidy", "vivid", "warm", "wise", "bold", "bright", "deft", "fair", "grand",
];

const MATERIALS: &[&str] = &[
    "copper", "iron", "silver", "golden", "cobalt", "amber", "onyx", "jade", "coral", "quartz",
    "steel", "bronze", "ivory", "slate", "pearl", "granite", "cedar", "maple", "flint", "basalt",
];

const NOUNS: &[&str] = &[
    "falcon", "otter", "lynx", "heron", "badger", "condor", "dolphin", "gecko", "ibis", "jackal",
    "kestrel", "lemur", "marmot", "narwhal", "ocelot", "puffin", "quail", "raven", "stoat",
    "tapir", "urchin", "viper", "walrus", "wren", "yak", "zebra", "bison", "crane", "dingo",
    "egret",
];

pub fn slug_id(args: &Value) -> Result<Value, ExecError> {
    let words = arg_i64_opt(args, "words").unwrap_or(3);
    if !(2..=5).contains(&words) {
        return Err(ExecError::execution("words must be in 2..=5"));
    }
    let mut rng = rand::thread_rng();
    let mut parts: Vec<&str> = Vec::new();
    // (n-2) extra adjectives + adjective + material + noun, trimmed to n words.
    for _ in 0..(words - 2).max(0) {
        parts.push(ADJECTIVES[rng.gen_range(0..ADJECTIVES.len())]);
    }
    if words >= 3 {
        parts.push(MATERIALS[rng.gen_range(0..MATERIALS.len())]);
    } else {
        parts.insert(0, ADJECTIVES[rng.gen_range(0..ADJECTIVES.len())]);
    }
    parts.push(NOUNS[rng.gen_range(0..NOUNS.len())]);
    Ok(json!({ "slug": parts.join("-") }))
}
