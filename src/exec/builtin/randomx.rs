//! random family.

use super::{arg_bool_opt, arg_i64, arg_i64_opt, arg_str, arg_str_opt};
use crate::exec::ExecError;
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use rand::seq::SliceRandom;
use rand::Rng;
use serde_json::{json, Value};

pub fn number(args: &Value) -> Result<Value, ExecError> {
    let min = arg_i64(args, "min")?;
    let max = arg_i64(args, "max")?;
    if min > max {
        return Err(ExecError::execution("min must be <= max"));
    }
    let count = arg_i64_opt(args, "count").unwrap_or(1);
    if !(1..=100).contains(&count) {
        return Err(ExecError::execution("count must be in 1..=100"));
    }
    let mut rng = rand::thread_rng();
    let values: Vec<i64> = (0..count).map(|_| rng.gen_range(min..=max)).collect();
    Ok(json!({ "values": values }))
}

pub fn string(args: &Value) -> Result<Value, ExecError> {
    let length = arg_i64(args, "length")?;
    if !(1..=256).contains(&length) {
        return Err(ExecError::execution("length must be in 1..=256"));
    }
    let charset = arg_str_opt(args, "charset").unwrap_or("alnum");
    let chars: Vec<char> = match charset {
        "alnum" => ('a'..='z')
            .chain('A'..='Z')
            .chain('0'..='9')
            .collect(),
        "alpha" => ('a'..='z').chain('A'..='Z').collect(),
        "numeric" => ('0'..='9').collect(),
        "hex" => "0123456789abcdef".chars().collect(),
        "custom" => {
            let custom = arg_str(args, "custom_chars")?;
            let cs: Vec<char> = custom.chars().collect();
            if cs.is_empty() {
                return Err(ExecError::execution("custom_chars must not be empty"));
            }
            cs
        }
        other => {
            return Err(ExecError::execution(format!(
                "charset must be alnum|alpha|numeric|hex|custom, got '{}'",
                other
            )))
        }
    };
    let mut rng = rand::thread_rng();
    let value: String = (0..length)
        .map(|_| chars[rng.gen_range(0..chars.len())])
        .collect();
    Ok(json!({ "value": value }))
}

pub fn password(args: &Value) -> Result<Value, ExecError> {
    let length = arg_i64_opt(args, "length").unwrap_or(20);
    if !(8..=128).contains(&length) {
        return Err(ExecError::execution("length must be in 8..=128"));
    }
    let symbols = arg_bool_opt(args, "symbols").unwrap_or(true);
    let digits = arg_bool_opt(args, "digits").unwrap_or(true);
    let uppercase = arg_bool_opt(args, "uppercase").unwrap_or(true);
    let mut classes: Vec<Vec<char>> = vec![('a'..='z').collect()];
    if uppercase {
        classes.push(('A'..='Z').collect());
    }
    if digits {
        classes.push(('0'..='9').collect());
    }
    if symbols {
        classes.push("!@#$%^&*()-_=+[]{};:,.<>?/~".chars().collect());
    }
    let pool: Vec<char> = classes.iter().flatten().copied().collect();
    let mut rng = rand::thread_rng();
    // One char from each enabled class, rest from the pool, then shuffle.
    let mut chars: Vec<char> = classes
        .iter()
        .map(|c| c[rng.gen_range(0..c.len())])
        .collect();
    while chars.len() < length as usize {
        chars.push(pool[rng.gen_range(0..pool.len())]);
    }
    chars.truncate(length as usize);
    chars.shuffle(&mut rng);
    let entropy_bits =
        ((length as f64) * (pool.len() as f64).log2() * 10.0).round() / 10.0;
    Ok(json!({
        "password": chars.into_iter().collect::<String>(),
        "entropy_bits": entropy_bits,
    }))
}

pub fn choice(args: &Value) -> Result<Value, ExecError> {
    let options = super::arg_array(args, "options")?;
    if options.is_empty() || options.len() > 1000 {
        return Err(ExecError::execution("options must contain 1..=1000 entries"));
    }
    let count = arg_i64_opt(args, "count").unwrap_or(1);
    if count < 1 {
        return Err(ExecError::execution("count must be >= 1"));
    }
    let unique = arg_bool_opt(args, "unique").unwrap_or(false);
    let mut rng = rand::thread_rng();
    let choices: Vec<Value> = if unique {
        if count as usize > options.len() {
            return Err(ExecError::execution(
                "count exceeds the number of options for unique selection",
            ));
        }
        let mut idx: Vec<usize> = (0..options.len()).collect();
        idx.shuffle(&mut rng);
        idx.truncate(count as usize);
        idx.into_iter().map(|i| options[i].clone()).collect()
    } else {
        if count > 1000 {
            return Err(ExecError::execution("count must be <= 1000"));
        }
        (0..count)
            .map(|_| options[rng.gen_range(0..options.len())].clone())
            .collect()
    };
    Ok(json!({ "choices": choices }))
}

pub fn bytes(args: &Value) -> Result<Value, ExecError> {
    let length = arg_i64(args, "length")?;
    if !(1..=1024).contains(&length) {
        return Err(ExecError::execution("length must be in 1..=1024"));
    }
    let encoding = arg_str_opt(args, "encoding").unwrap_or("hex");
    let mut buf = vec![0u8; length as usize];
    rand::thread_rng().fill(buf.as_mut_slice());
    let value = match encoding {
        "hex" => hex::encode(&buf),
        "base64" => B64.encode(&buf),
        other => {
            return Err(ExecError::execution(format!(
                "encoding must be 'hex' or 'base64', got '{}'",
                other
            )))
        }
    };
    Ok(json!({ "value": value }))
}

pub fn dice_roll(args: &Value) -> Result<Value, ExecError> {
    let notation = arg_str(args, "notation")?.trim().to_lowercase();
    let re = regex::Regex::new(r"^(\d{1,3})d(\d{1,4})([+-]\d{1,9})?$")
        .map_err(|e| ExecError::Internal(e.to_string()))?;
    let caps = re.captures(&notation).ok_or_else(|| {
        ExecError::execution("notation must look like 'XdY' or 'XdY+Z', e.g. 2d6+1")
    })?;
    let x: i64 = caps[1].parse().unwrap_or(0);
    let y: i64 = caps[2].parse().unwrap_or(0);
    let modifier: i64 = caps
        .get(3)
        .map(|m| m.as_str().parse().unwrap_or(0))
        .unwrap_or(0);
    if !(1..=100).contains(&x) || !(1..=1000).contains(&y) {
        return Err(ExecError::execution("X must be 1..=100 and Y must be 1..=1000"));
    }
    let mut rng = rand::thread_rng();
    let rolls: Vec<i64> = (0..x).map(|_| rng.gen_range(1..=y)).collect();
    let total: i64 = rolls.iter().sum::<i64>() + modifier;
    Ok(json!({
        "rolls": rolls,
        "modifier": modifier,
        "total": total,
        "notation": notation,
    }))
}

pub fn shuffle(args: &Value) -> Result<Value, ExecError> {
    let items = super::arg_array(args, "items")?;
    if items.len() > 1000 {
        return Err(ExecError::execution("items must contain <= 1000 entries"));
    }
    let mut out = items.clone();
    out.shuffle(&mut rand::thread_rng());
    Ok(json!({ "items": out }))
}
