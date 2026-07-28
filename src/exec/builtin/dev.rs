//! dev family: color_convert, semver_compare/satisfies, luhn_check,
//! iban_validate, qr_generate, markdown_to_html, markdown_strip.

use super::{arg_i64_opt, arg_str};
use crate::exec::ExecError;
use pulldown_cmark::{Event, Options, Parser};
use serde_json::{json, Value};
use std::sync::LazyLock;

// ---- color_convert ---------------------------------------------------------

static RGB_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"^rgb\(\s*(\d{1,3})\s*,\s*(\d{1,3})\s*,\s*(\d{1,3})\s*\)$")
        .expect("static regex")
});
static HSL_RE: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(
        r"^hsl\(\s*(-?[\d.]+)\s*,\s*([\d.]+)%\s*,\s*([\d.]+)%\s*\)$",
    )
    .expect("static regex")
});

fn parse_color(input: &str) -> Result<(u8, u8, u8), ExecError> {
    let s = input.trim().to_lowercase();
    if let Some(hexpart) = s.strip_prefix('#') {
        let expanded = match hexpart.len() {
            3 => hexpart
                .chars()
                .flat_map(|c| [c, c])
                .collect::<String>(),
            6 => hexpart.to_string(),
            _ => return Err(ExecError::execution("hex color must be #rgb or #rrggbb")),
        };
        let bytes = hex::decode(&expanded)
            .map_err(|_| ExecError::execution("invalid hex color"))?;
        return Ok((bytes[0], bytes[1], bytes[2]));
    }
    if let Some(caps) = RGB_RE.captures(&s) {
        let parse = |i: usize| -> Result<u8, ExecError> {
            caps[i]
                .parse::<u16>()
                .ok()
                .filter(|v| *v <= 255)
                .map(|v| v as u8)
                .ok_or_else(|| ExecError::execution("rgb components must be 0..=255"))
        };
        return Ok((parse(1)?, parse(2)?, parse(3)?));
    }
    if let Some(caps) = HSL_RE.captures(&s) {
        let h: f64 = caps[1].parse().unwrap_or(0.0);
        let sat: f64 = caps[2].parse::<f64>().unwrap_or(0.0) / 100.0;
        let l: f64 = caps[3].parse::<f64>().unwrap_or(0.0) / 100.0;
        if !(0.0..=1.0).contains(&sat) || !(0.0..=1.0).contains(&l) {
            return Err(ExecError::execution("hsl s/l must be 0%..=100%"));
        }
        return Ok(hsl_to_rgb(h.rem_euclid(360.0), sat, l));
    }
    Err(ExecError::execution(
        "color must be '#rrggbb', 'rgb(r,g,b)' or 'hsl(h,s%,l%)'",
    ))
}

fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (u8, u8, u8) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    (
        ((r1 + m) * 255.0).round() as u8,
        ((g1 + m) * 255.0).round() as u8,
        ((b1 + m) * 255.0).round() as u8,
    )
}

fn rgb_to_hsl(r: u8, g: u8, b: u8) -> (f64, f64, f64) {
    let (rf, gf, bf) = (r as f64 / 255.0, g as f64 / 255.0, b as f64 / 255.0);
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let l = (max + min) / 2.0;
    if (max - min).abs() < f64::EPSILON {
        return (0.0, 0.0, l);
    }
    let d = max - min;
    let s = if l > 0.5 { d / (2.0 - max - min) } else { d / (max + min) };
    let h = if max == rf {
        ((gf - bf) / d).rem_euclid(6.0)
    } else if max == gf {
        (bf - rf) / d + 2.0
    } else {
        (rf - gf) / d + 4.0
    } * 60.0;
    (h, s, l)
}

pub fn color_convert(args: &Value) -> Result<Value, ExecError> {
    let (r, g, b) = parse_color(arg_str(args, "color")?)?;
    let (h, s, l) = rgb_to_hsl(r, g, b);
    // WCAG relative luminance.
    let lin = |c: u8| -> f64 {
        let cs = c as f64 / 255.0;
        if cs <= 0.03928 {
            cs / 12.92
        } else {
            ((cs + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
    // Perceived brightness (YIQ) for the dark/light call.
    let yiq = (299.0 * r as f64 + 587.0 * g as f64 + 114.0 * b as f64) / 1000.0;
    Ok(json!({
        "hex": format!("#{:02x}{:02x}{:02x}", r, g, b),
        "rgb": { "r": r, "g": g, "b": b },
        "hsl": {
            "h": (h * 10.0).round() / 10.0,
            "s": (s * 1000.0).round() / 10.0,
            "l": (l * 1000.0).round() / 10.0,
        },
        "luminance": (luminance * 10000.0).round() / 10000.0,
        "is_dark": yiq < 128.0,
    }))
}

// ---- semver ------------------------------------------------------------------

pub fn semver_compare(args: &Value) -> Result<Value, ExecError> {
    let a = semver::Version::parse(arg_str(args, "a")?.trim());
    let b = semver::Version::parse(arg_str(args, "b")?.trim());
    let ordering = match (&a, &b) {
        (Ok(av), Ok(bv)) => json!(match av.cmp(bv) {
            std::cmp::Ordering::Less => "lt",
            std::cmp::Ordering::Equal => "eq",
            std::cmp::Ordering::Greater => "gt",
        }),
        _ => Value::Null,
    };
    Ok(json!({
        "ordering": ordering,
        "a_valid": a.is_ok(),
        "b_valid": b.is_ok(),
    }))
}

pub fn semver_satisfies(args: &Value) -> Result<Value, ExecError> {
    let version = semver::Version::parse(arg_str(args, "version")?.trim())
        .map_err(|e| ExecError::execution(format!("invalid version: {}", e)))?;
    let req = semver::VersionReq::parse(arg_str(args, "requirement")?.trim())
        .map_err(|e| ExecError::execution(format!("invalid requirement: {}", e)))?;
    Ok(json!({ "satisfies": req.matches(&version) }))
}

// ---- luhn_check -----------------------------------------------------------------

pub fn luhn_check(args: &Value) -> Result<Value, ExecError> {
    let raw = arg_str(args, "number")?;
    let digits: Vec<u32> = raw
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .map(|c| c.to_digit(10))
        .collect::<Option<Vec<u32>>>()
        .ok_or_else(|| ExecError::execution("number must contain only digits, spaces or dashes"))?;
    if digits.len() < 2 {
        return Ok(json!({ "valid": false, "type_hint": Value::Null }));
    }
    let mut sum = 0u32;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut v = *d;
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    let valid = sum % 10 == 0;
    let s: String = digits.iter().map(|d| char::from_digit(*d, 10).unwrap_or('0')).collect();
    let first2: u32 = s.get(..2).and_then(|p| p.parse().ok()).unwrap_or(0);
    let first4: u32 = s.get(..4).and_then(|p| p.parse().ok()).unwrap_or(0);
    let type_hint = if s.starts_with('4') {
        json!("visa")
    } else if (51..=55).contains(&first2) || (2221..=2720).contains(&first4) {
        json!("mastercard")
    } else if first2 == 34 || first2 == 37 {
        json!("amex")
    } else {
        Value::Null
    };
    Ok(json!({ "valid": valid, "type_hint": type_hint }))
}

// ---- iban_validate ---------------------------------------------------------------

pub fn iban_validate(args: &Value) -> Result<Value, ExecError> {
    let raw = arg_str(args, "iban")?;
    let iban: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let shape_ok = iban.len() >= 15
        && iban.len() <= 34
        && iban.chars().take(2).all(|c| c.is_ascii_alphabetic())
        && iban.chars().skip(2).take(2).all(|c| c.is_ascii_digit())
        && iban.chars().all(|c| c.is_ascii_alphanumeric());
    let valid = shape_ok && {
        // Move first 4 chars to the end, map letters to numbers, mod 97 == 1.
        let rearranged: String = iban[4..].chars().chain(iban[..4].chars()).collect();
        let mut rem: u32 = 0;
        for c in rearranged.chars() {
            let v = if c.is_ascii_digit() {
                c as u32 - '0' as u32
            } else {
                c as u32 - 'A' as u32 + 10
            };
            rem = if v >= 10 {
                (rem * 100 + v) % 97
            } else {
                (rem * 10 + v) % 97
            };
        }
        rem == 1
    };
    let country = if iban.len() >= 2 { &iban[..2] } else { "" };
    let formatted = iban
        .as_bytes()
        .chunks(4)
        .map(|c| String::from_utf8_lossy(c).to_string())
        .collect::<Vec<_>>()
        .join(" ");
    Ok(json!({
        "valid": valid,
        "country": country,
        "formatted": formatted,
    }))
}

// ---- qr_generate -----------------------------------------------------------------

pub fn qr_generate(args: &Value) -> Result<Value, ExecError> {
    let data = arg_str(args, "data")?;
    if data.is_empty() || data.chars().count() > 1024 {
        return Err(ExecError::execution("data must be 1..=1024 characters"));
    }
    let size = arg_i64_opt(args, "size").unwrap_or(256);
    if !(128..=512).contains(&size) {
        return Err(ExecError::execution("size must be in 128..=512"));
    }
    let code = qrcode::QrCode::new(data.as_bytes())
        .map_err(|e| ExecError::execution(format!("cannot encode QR: {}", e)))?;
    let svg = code
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(size as u32, size as u32)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build();
    Ok(json!({ "svg": svg, "data": data }))
}

// ---- markdown ---------------------------------------------------------------------

const MD_CAP: usize = 64 * 1024;

fn md_options() -> Options {
    Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
}

pub fn markdown_to_html(args: &Value) -> Result<Value, ExecError> {
    let markdown = arg_str(args, "markdown")?;
    if markdown.len() > MD_CAP {
        return Err(ExecError::execution("markdown must be <= 64 KiB"));
    }
    // Raw HTML in the input is escaped, not passed through.
    let parser = Parser::new_ext(markdown, md_options()).map(|ev| match ev {
        Event::Html(h) => Event::Text(h),
        Event::InlineHtml(h) => Event::Text(h),
        other => other,
    });
    let mut html = String::with_capacity(markdown.len() * 2);
    pulldown_cmark::html::push_html(&mut html, parser);
    Ok(json!({ "html": html }))
}

pub fn markdown_strip(args: &Value) -> Result<Value, ExecError> {
    let markdown = arg_str(args, "markdown")?;
    if markdown.len() > MD_CAP {
        return Err(ExecError::execution("markdown must be <= 64 KiB"));
    }
    let parser = Parser::new_ext(markdown, md_options());
    let mut out = String::with_capacity(markdown.len());
    for ev in parser {
        match ev {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::End(pulldown_cmark::TagEnd::Paragraph)
            | Event::End(pulldown_cmark::TagEnd::Heading(_))
            | Event::End(pulldown_cmark::TagEnd::Item)
            | Event::End(pulldown_cmark::TagEnd::CodeBlock) => out.push('\n'),
            _ => {}
        }
    }
    Ok(json!({ "text": out.trim().to_string() }))
}
