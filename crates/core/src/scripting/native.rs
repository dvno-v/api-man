//! The few functions the prelude cannot write in JavaScript.
//!
//! Bytes cross the boundary as lowercase hex strings: trivially produced on
//! both sides and impossible to mangle through UTF-16.

use std::cell::RefCell;
use std::rc::Rc;

use hmac::{Hmac, KeyInit, Mac};
use rquickjs::{Ctx, Function};
use sha2::Digest;

pub(super) fn install(ctx: &Ctx<'_>, queue: Rc<RefCell<Vec<(u32, String)>>>) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    globals.set(
        "__am_send_queue",
        Function::new(ctx.clone(), move |id: u32, spec: String| {
            queue.borrow_mut().push((id, spec));
        })?,
    )?;

    globals.set(
        "__am_digest",
        Function::new(ctx.clone(), |alg: String, data: String| to_hex(&digest(&alg, &from_hex(&data))))?,
    )?;

    globals.set(
        "__am_hmac",
        Function::new(ctx.clone(), |alg: String, key: String, data: String| {
            to_hex(&hmac(&alg, &from_hex(&key), &from_hex(&data)))
        })?,
    )?;

    globals.set("__am_uuid", Function::new(ctx.clone(), || uuid::Uuid::new_v4().to_string())?)?;

    // Secure random bytes as hex, for keys and nonces (CryptoJS's
    // WordArray.random). Capped: this allocation is outside the JS heap limit.
    globals.set(
        "__am_random_hex",
        Function::new(ctx.clone(), |n: f64| -> rquickjs::Result<String> {
            let n = if n.is_finite() && n > 0.0 { n.ceil() as usize } else { 0 };
            if n > 1 << 20 {
                return Err(rquickjs::Error::new_from_js_message("number", "bytes", "WordArray.random makes at most 1 MiB"));
            }
            let mut bytes = vec![0u8; n];
            getrandom::fill(&mut bytes).map_err(|e| rquickjs::Error::new_from_js_message("os", "random bytes", e.to_string()))?;
            Ok(to_hex(&bytes))
        })?,
    )?;

    Ok(())
}

pub(super) fn digest(alg: &str, data: &[u8]) -> Vec<u8> {
    match alg {
        "md5" => md5::Md5::digest(data).to_vec(),
        "sha1" => sha1::Sha1::digest(data).to_vec(),
        "sha224" => sha2::Sha224::digest(data).to_vec(),
        "sha256" => sha2::Sha256::digest(data).to_vec(),
        "sha384" => sha2::Sha384::digest(data).to_vec(),
        "sha512" => sha2::Sha512::digest(data).to_vec(),
        _ => Vec::new(),
    }
}

pub(super) fn hmac(alg: &str, key: &[u8], data: &[u8]) -> Vec<u8> {
    macro_rules! mac {
        ($hash:ty) => {{
            let mut mac = <Hmac<$hash> as KeyInit>::new_from_slice(key).expect("HMAC accepts keys of any length");
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }};
    }
    match alg {
        "md5" => mac!(md5::Md5),
        "sha1" => mac!(sha1::Sha1),
        "sha224" => mac!(sha2::Sha224),
        "sha256" => mac!(sha2::Sha256),
        "sha384" => mac!(sha2::Sha384),
        "sha512" => mac!(sha2::Sha512),
        _ => Vec::new(),
    }
}

pub(super) fn to_hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(DIGITS[(b >> 4) as usize] as char);
        out.push(DIGITS[(b & 15) as usize] as char);
    }
    out
}

pub(super) fn from_hex(text: &str) -> Vec<u8> {
    let nibble = |c: u8| match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => 0,
    };
    text.as_bytes().as_chunks::<2>().0.iter().map(|[hi, lo]| (nibble(*hi) << 4) | nibble(*lo)).collect()
}
