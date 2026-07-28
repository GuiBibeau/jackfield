//! math + units families: math_eval (safe Pratt evaluator), math_stats,
//! base_convert, number_format, percentage, unit_convert.

use super::{arg_f64, arg_i64, arg_str};
use crate::exec::ExecError;
use serde_json::{json, Value};
use std::collections::HashMap;

const EXPR_CAP: usize = 500;

// ---- expression evaluator ------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Caret,
    LParen,
    RParen,
    Comma,
}

fn lex(expr: &str) -> Result<Vec<Tok>, String> {
    let mut toks = Vec::new();
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            ' ' | '\t' | '\n' | '\r' => i += 1,
            '+' => {
                toks.push(Tok::Plus);
                i += 1;
            }
            '-' => {
                toks.push(Tok::Minus);
                i += 1;
            }
            '*' => {
                toks.push(Tok::Star);
                i += 1;
            }
            '/' => {
                toks.push(Tok::Slash);
                i += 1;
            }
            '%' => {
                toks.push(Tok::Percent);
                i += 1;
            }
            '^' => {
                toks.push(Tok::Caret);
                i += 1;
            }
            '(' => {
                toks.push(Tok::LParen);
                i += 1;
            }
            ')' => {
                toks.push(Tok::RParen);
                i += 1;
            }
            ',' => {
                toks.push(Tok::Comma);
                i += 1;
            }
            '0'..='9' | '.' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    i += 1;
                }
                // optional exponent: e/E [+-] digits
                if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                    let mut j = i + 1;
                    if j < chars.len() && (chars[j] == '+' || chars[j] == '-') {
                        j += 1;
                    }
                    if j < chars.len() && chars[j].is_ascii_digit() {
                        i = j;
                        while i < chars.len() && chars[i].is_ascii_digit() {
                            i += 1;
                        }
                    }
                }
                let s: String = chars[start..i].iter().collect();
                let n = s.parse::<f64>().map_err(|_| format!("invalid number '{}'", s))?;
                toks.push(Tok::Num(n));
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                toks.push(Tok::Ident(chars[start..i].iter().collect()));
            }
            other => return Err(format!("unexpected character '{}'", other)),
        }
    }
    Ok(toks)
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
    vars: &'a HashMap<String, f64>,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn expect(&mut self, t: Tok) -> Result<(), String> {
        match self.next() {
            Some(got) if got == t => Ok(()),
            Some(got) => Err(format!("expected {:?}, got {:?}", t, got)),
            None => Err(format!("expected {:?}, got end of expression", t)),
        }
    }

    /// Pratt parser. Binding powers: +,- = 1; *,/,% = 2; ^ = 3 (right-assoc);
    /// unary minus binds between * and ^ so that -2^2 == -(2^2).
    fn expr(&mut self, min_bp: f64) -> Result<f64, String> {
        let mut lhs = match self.next() {
            Some(Tok::Num(n)) => n,
            Some(Tok::Minus) => -self.expr(2.6)?,
            Some(Tok::Plus) => self.expr(2.6)?,
            Some(Tok::LParen) => {
                let v = self.expr(0.0)?;
                self.expect(Tok::RParen)?;
                v
            }
            Some(Tok::Ident(name)) => {
                if self.peek() == Some(&Tok::LParen) {
                    self.next();
                    let mut args = vec![self.expr(0.0)?];
                    while self.peek() == Some(&Tok::Comma) {
                        self.next();
                        args.push(self.expr(0.0)?);
                    }
                    self.expect(Tok::RParen)?;
                    call(&name, &args)?
                } else if let Some(v) = self.vars.get(&name) {
                    *v
                } else {
                    match name.as_str() {
                        "pi" => std::f64::consts::PI,
                        "e" => std::f64::consts::E,
                        _ => return Err(format!("unknown variable or constant '{}'", name)),
                    }
                }
            }
            Some(t) => return Err(format!("unexpected token {:?}", t)),
            None => return Err("unexpected end of expression".into()),
        };
        loop {
            let (lbp, rbp, op) = match self.peek() {
                Some(Tok::Plus) => (1.0, 1.1, '+'),
                Some(Tok::Minus) => (1.0, 1.1, '-'),
                Some(Tok::Star) => (2.0, 2.1, '*'),
                Some(Tok::Slash) => (2.0, 2.1, '/'),
                Some(Tok::Percent) => (2.0, 2.1, '%'),
                Some(Tok::Caret) => (3.1, 3.0, '^'),
                _ => break,
            };
            if lbp < min_bp {
                break;
            }
            self.next();
            let rhs = self.expr(rbp)?;
            lhs = match op {
                '+' => lhs + rhs,
                '-' => lhs - rhs,
                '*' => lhs * rhs,
                '/' => lhs / rhs,
                '%' => lhs % rhs,
                '^' => lhs.powf(rhs),
                _ => unreachable!(),
            };
        }
        Ok(lhs)
    }
}

fn call(name: &str, args: &[f64]) -> Result<f64, String> {
    let one = |f: fn(f64) -> f64| -> Result<f64, String> {
        if args.len() != 1 {
            Err(format!("{}() takes exactly 1 argument", name))
        } else {
            Ok(f(args[0]))
        }
    };
    let two = |f: fn(f64, f64) -> f64| -> Result<f64, String> {
        if args.len() != 2 {
            Err(format!("{}(a, b) takes exactly 2 arguments", name))
        } else {
            Ok(f(args[0], args[1]))
        }
    };
    match name {
        "sin" => one(f64::sin),
        "cos" => one(f64::cos),
        "tan" => one(f64::tan),
        "asin" => one(f64::asin),
        "acos" => one(f64::acos),
        "atan" => one(f64::atan),
        "sqrt" => one(f64::sqrt),
        "cbrt" => one(f64::cbrt),
        "ln" => one(f64::ln),
        "log2" => one(f64::log2),
        "log10" => one(f64::log10),
        "abs" => one(f64::abs),
        "floor" => one(f64::floor),
        "ceil" => one(f64::ceil),
        "round" => one(f64::round),
        "exp" => one(f64::exp),
        "min" => two(f64::min),
        "max" => two(f64::max),
        "pow" => two(f64::powf),
        _ => Err(format!("unknown function '{}'", name)),
    }
}

/// Public entry so tests can exercise the evaluator directly.
pub fn eval_expression(expr: &str, vars: &HashMap<String, f64>) -> Result<f64, String> {
    if expr.chars().count() > EXPR_CAP {
        return Err(format!("expression exceeds {} characters", EXPR_CAP));
    }
    let toks = lex(expr)?;
    if toks.is_empty() {
        return Err("empty expression".into());
    }
    let mut p = Parser {
        toks: &toks,
        pos: 0,
        vars,
    };
    let v = p.expr(0.0)?;
    if p.pos != toks.len() {
        return Err(format!("unexpected trailing token {:?}", toks[p.pos]));
    }
    Ok(v)
}

pub fn eval(args: &Value) -> Result<Value, ExecError> {
    let expr = arg_str(args, "expression")?;
    let mut vars: HashMap<String, f64> = HashMap::new();
    if let Some(obj) = args.get("variables").and_then(|v| v.as_object()) {
        for (k, v) in obj {
            let n = v.as_f64().ok_or_else(|| {
                ExecError::execution(format!("variable '{}' is not a number", k))
            })?;
            vars.insert(k.clone(), n);
        }
    }
    let result = eval_expression(expr, &vars).map_err(ExecError::execution)?;
    if result.is_finite() {
        Ok(json!({ "result": result, "expression": expr }))
    } else {
        // JSON has no inf/NaN; report explicitly.
        Ok(json!({
            "result": Value::Null,
            "expression": expr,
            "note": if result.is_nan() { "result is NaN" } else { "result is infinite (per IEEE 754)" },
        }))
    }
}

// ---- math_stats -----------------------------------------------------------

pub fn stats(args: &Value) -> Result<Value, ExecError> {
    let arr = super::arg_array(args, "numbers")?;
    if arr.is_empty() || arr.len() > 10_000 {
        return Err(ExecError::execution("numbers must contain 1..=10000 values"));
    }
    let mut nums: Vec<f64> = Vec::with_capacity(arr.len());
    for v in arr {
        nums.push(
            v.as_f64()
                .ok_or_else(|| ExecError::execution("numbers must all be numeric"))?,
        );
    }
    let mut sorted = nums.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = sorted.len();
    let sum: f64 = sorted.iter().sum();
    let mean = sum / n as f64;
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) / 2.0
    };
    // mode: most frequent value; null when every value is unique or tied.
    let mut best: Option<(f64, usize)> = None;
    let mut tied = false;
    let mut i = 0;
    while i < n {
        let mut j = i;
        while j < n && sorted[j] == sorted[i] {
            j += 1;
        }
        let count = j - i;
        match best {
            Some((_, c)) if count > c => {
                best = Some((sorted[i], count));
                tied = false;
            }
            Some((_, c)) if count == c => tied = true,
            None => best = Some((sorted[i], count)),
            _ => {}
        }
        i = j;
    }
    let mode = match best {
        Some((v, c)) if c > 1 && !tied => Some(v),
        _ => None,
    };
    let variance = sorted.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / n as f64;
    let std_dev = variance.sqrt();
    let pct = |q: f64| -> f64 {
        let rank = ((q / 100.0) * n as f64).ceil() as usize;
        sorted[rank.clamp(1, n) - 1]
    };
    Ok(json!({
        "count": n,
        "sum": sum,
        "mean": mean,
        "median": median,
        "mode": mode,
        "min": sorted[0],
        "max": sorted[n - 1],
        "std_dev": std_dev,
        "p50": pct(50.0),
        "p90": pct(90.0),
        "p99": pct(99.0),
    }))
}

// ---- base_convert ----------------------------------------------------------

pub fn base_convert(args: &Value) -> Result<Value, ExecError> {
    let value = arg_str(args, "value")?.trim();
    let from_base = arg_i64(args, "from_base")?;
    let to_base = arg_i64(args, "to_base")?;
    if !(2..=36).contains(&from_base) || !(2..=36).contains(&to_base) {
        return Err(ExecError::execution("from_base and to_base must be in 2..=36"));
    }
    let (neg, digits) = match value.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, value),
    };
    if digits.is_empty() {
        return Err(ExecError::execution("value is empty"));
    }
    let n = i128::from_str_radix(digits, from_base as u32).map_err(|e| {
        ExecError::execution(format!("'{}' is not a base-{} number: {}", value, from_base, e))
    })?;
    let mut out = to_radix(n.unsigned_abs(), to_base as u128);
    if neg {
        out.insert(0, '-');
    }
    Ok(json!({ "result": out }))
}

fn to_radix(mut n: u128, base: u128) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if n == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while n > 0 {
        out.push(DIGITS[(n % base) as usize]);
        n /= base;
    }
    out.reverse();
    String::from_utf8(out).expect("radix digits are ASCII")
}

// ---- number_format ----------------------------------------------------------

pub fn number_format(args: &Value) -> Result<Value, ExecError> {
    let value = arg_f64(args, "value")?;
    let decimals = super::arg_i64_opt(args, "decimals").unwrap_or(2);
    if !(0..=12).contains(&decimals) {
        return Err(ExecError::execution("decimals must be in 0..=12"));
    }
    let sep = super::arg_str_opt(args, "thousands_sep").unwrap_or(",");
    let formatted = format!("{:.*}", decimals as usize, value.abs());
    let (int_part, frac_part) = match formatted.split_once('.') {
        Some((i, f)) => (i.to_string(), Some(f.to_string())),
        None => (formatted, None),
    };
    let mut grouped = String::new();
    let chars: Vec<char> = int_part.chars().collect();
    for (i, c) in chars.iter().enumerate() {
        if i > 0 && (chars.len() - i) % 3 == 0 {
            grouped.push_str(sep);
        }
        grouped.push(*c);
    }
    let mut out = String::new();
    if value < 0.0 {
        out.push('-');
    }
    out.push_str(&grouped);
    if let Some(f) = frac_part {
        out.push('.');
        out.push_str(&f);
    }
    Ok(json!({ "formatted": out }))
}

// ---- percentage --------------------------------------------------------------

pub fn percentage(args: &Value) -> Result<Value, ExecError> {
    let mode = arg_str(args, "mode")?;
    let a = arg_f64(args, "a")?;
    let b = arg_f64(args, "b")?;
    let (result, explanation) = match mode {
        "of" => (a / 100.0 * b, format!("{}% of {} = {}", a, b, a / 100.0 * b)),
        "change" => {
            if a == 0.0 {
                return Err(ExecError::execution("cannot compute percent change from 0"));
            }
            let r = (b - a) / a * 100.0;
            (r, format!("change from {} to {} = {:.4}%", a, b, r))
        }
        "what_percent" => {
            if b == 0.0 {
                return Err(ExecError::execution("cannot compute percent of 0"));
            }
            let r = a / b * 100.0;
            (r, format!("{} is {:.4}% of {}", a, r, b))
        }
        other => {
            return Err(ExecError::execution(format!(
                "mode must be 'of', 'change' or 'what_percent', got '{}'",
                other
            )))
        }
    };
    Ok(json!({ "result": result, "explanation": explanation }))
}

// ---- unit_convert --------------------------------------------------------------

fn factor(category: &str, unit: &str) -> Option<f64> {
    let table: &[(&str, f64)] = match category {
        "length" => &[
            ("m", 1.0),
            ("km", 1000.0),
            ("cm", 0.01),
            ("mm", 0.001),
            ("mi", 1609.344),
            ("yd", 0.9144),
            ("ft", 0.3048),
            ("in", 0.0254),
            ("nmi", 1852.0),
        ],
        "mass" => &[
            ("kg", 1.0),
            ("g", 0.001),
            ("mg", 1e-6),
            ("t", 1000.0),
            ("lb", 0.45359237),
            ("oz", 0.028349523125),
        ],
        "data" => &[
            ("b", 1.0),
            ("kb", 1e3),
            ("mb", 1e6),
            ("gb", 1e9),
            ("tb", 1e12),
            ("kib", 1024.0),
            ("mib", 1048576.0),
            ("gib", 1073741824.0),
            ("tib", 1099511627776.0),
            ("bit", 0.125),
        ],
        "duration" => &[
            ("ms", 0.001),
            ("s", 1.0),
            ("min", 60.0),
            ("h", 3600.0),
            ("day", 86400.0),
            ("week", 604800.0),
        ],
        "speed" => &[
            ("mps", 1.0),
            ("kmh", 1.0 / 3.6),
            ("mph", 0.44704),
            ("knot", 1852.0 / 3600.0),
        ],
        "area" => &[
            ("m2", 1.0),
            ("km2", 1e6),
            ("ft2", 0.09290304),
            ("acre", 4046.8564224),
            ("hectare", 1e4),
        ],
        "volume" => &[
            ("l", 1.0),
            ("ml", 0.001),
            ("m3", 1000.0),
            ("gal", 3.785411784),
            ("floz", 0.0295735295625),
            ("cup", 0.2365882365),
        ],
        _ => return None,
    };
    table.iter().find(|(u, _)| *u == unit).map(|(_, f)| *f)
}

fn convert_temperature(value: f64, from: &str, to: &str) -> Option<f64> {
    let celsius = match from {
        "c" => value,
        "f" => (value - 32.0) * 5.0 / 9.0,
        "k" => value - 273.15,
        _ => return None,
    };
    Some(match to {
        "c" => celsius,
        "f" => celsius * 9.0 / 5.0 + 32.0,
        "k" => celsius + 273.15,
        _ => return None,
    })
}

pub fn unit_convert(config: &Value, args: &Value) -> Result<Value, ExecError> {
    let category = config
        .get("category")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let value = arg_f64(args, "value")?;
    let from = arg_str(args, "from")?;
    let to = arg_str(args, "to")?;
    let result = if category == "temperature" {
        convert_temperature(value, from, to).ok_or_else(|| {
            ExecError::execution(format!(
                "temperature units are c|f|k, got '{}' -> '{}'",
                from, to
            ))
        })?
    } else {
        let ff = factor(category, from).ok_or_else(|| {
            ExecError::execution(format!("unknown {} unit '{}'", category, from))
        })?;
        let tf = factor(category, to).ok_or_else(|| {
            ExecError::execution(format!("unknown {} unit '{}'", category, to))
        })?;
        value * ff / tf
    };
    Ok(json!({ "result": result, "from": from, "to": to }))
}
