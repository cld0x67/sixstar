//! Signs lists and makes keys the way the tests' real `minisign` does, for a machine without it.
//!
//! The tests run the real `minisign` 2.0.1 where it is installed, as on the Linux runner. Where it
//! is not, as on the Windows and macOS runners, this makes the same Ed25519 keys and signatures,
//! pre-hashed and legacy, so the signature checks still run.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

use aws_lc_rs::signature::KeyPair as _;

const SLH_SIGNATURE_BYTES: usize = 7856;

/// Runs `minisign` with its working folder at `folder`, as the tests' helpers do.
pub(super) fn minisign(folder: &Path, arguments: &[&str]) {
    if real_available() {
        let output = Command::new("minisign")
            .args(arguments)
            .current_dir(folder)
            .env("HOME", folder)
            .stdin(Stdio::null())
            .output()
            .expect("these tests need the program minisign");
        assert!(
            output.status.success(),
            "minisign {arguments:?}: {output:?}"
        );
        return;
    }
    if let Err(why) = emulated(folder, arguments) {
        panic!("minisign {arguments:?}: {why}");
    }
}

/// Whether the installed `minisign` knows the Ed25519 keys and pre-hashed signatures of 2.0.1.
pub(super) fn real_available() -> bool {
    static REAL: OnceLock<bool> = OnceLock::new();
    *REAL.get_or_init(|| {
        if std::env::var_os("SIXSTAR_TEST_MINISIGN_EMULATOR").is_some() {
            return false;
        }
        let Ok(output) = Command::new("minisign").arg("-v").output() else {
            return false;
        };
        let text = String::from_utf8_lossy(&output.stdout);
        let Some(rest) = text.trim().strip_prefix("minisign ") else {
            return false;
        };
        version_at_least(rest.trim(), (2, 0, 1))
    })
}

fn version_at_least(version: &str, wanted: (u64, u64, u64)) -> bool {
    let mut numbers = version
        .split(|letter: char| !letter.is_ascii_digit())
        .filter(|part| !part.is_empty())
        .map(|part| part.parse::<u64>().unwrap_or(0));
    let found = (
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
        numbers.next().unwrap_or(0),
    );
    found >= wanted
}

struct Key {
    kind: u8,
    key_id: [u8; 8],
    pkcs8: Vec<u8>,
}

fn emulated(folder: &Path, arguments: &[&str]) -> Result<(), String> {
    let generate = arguments.contains(&"-G");
    let sign = arguments.contains(&"-S");
    if generate {
        generate_key(folder, arguments)
    } else if sign {
        sign_file(folder, arguments)
    } else {
        Err("only -G and -S are emulated".to_owned())
    }
}

fn option<'a>(arguments: &[&'a str], flag: &str) -> Option<&'a str> {
    let at = arguments.iter().position(|argument| *argument == flag)?;
    arguments.get(at + 1).copied()
}

fn in_folder(folder: &Path, name: &str) -> PathBuf {
    let path = Path::new(name);
    if path.is_absolute() {
        path.to_owned()
    } else {
        folder.join(path)
    }
}

fn generate_key(folder: &Path, arguments: &[&str]) -> Result<(), String> {
    let ed25519 = arguments.contains(&"-E");
    let public_path = in_folder(folder, option(arguments, "-p").unwrap_or("minisign.pub"));
    let secret_path = in_folder(folder, option(arguments, "-s").unwrap_or("minisign.key"));
    let mut key_id = [0_u8; 8];
    aws_lc_rs::rand::fill(&mut key_id).map_err(|_| "no random bytes".to_owned())?;
    let (kind, public) = if ed25519 {
        let pair = aws_lc_rs::signature::Ed25519KeyPair::generate()
            .map_err(|_| "key generation failed".to_owned())?;
        let pkcs8 = pair
            .to_pkcs8()
            .map_err(|_| "cannot export the key".to_owned())?
            .as_ref()
            .to_vec();
        let public = pair.public_key().as_ref().to_vec();
        let secret = Key {
            kind: 0,
            key_id,
            pkcs8,
        };
        fs::write(&secret_path, secret_text(&secret)).map_err(|error| error.to_string())?;
        (0_u8, public)
    } else {
        let mut public = vec![0_u8; 32];
        aws_lc_rs::rand::fill(&mut public).map_err(|_| "no random bytes".to_owned())?;
        let secret = Key {
            kind: 1,
            key_id,
            pkcs8: Vec::new(),
        };
        fs::write(&secret_path, secret_text(&secret)).map_err(|error| error.to_string())?;
        (1_u8, public)
    };
    let algorithm: &[u8; 2] = if kind == 0 { b"Ed" } else { b"SL" };
    let number = u64::from_le_bytes(key_id);
    let mut public_bytes = Vec::with_capacity(42);
    public_bytes.extend_from_slice(algorithm);
    public_bytes.extend_from_slice(&key_id);
    public_bytes.extend_from_slice(&public);
    let tool = if kind == 0 { "minisign" } else { "minisign2" };
    let text = format!(
        "untrusted comment: {tool} public key {number:016X}\n{}\n",
        base64(&public_bytes)
    );
    fs::write(&public_path, text).map_err(|error| error.to_string())
}

fn secret_text(key: &Key) -> String {
    let mut bytes = Vec::new();
    bytes.push(key.kind);
    bytes.extend_from_slice(&key.key_id);
    bytes.extend_from_slice(&(key.pkcs8.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&key.pkcs8);
    format!("sixstar test key\n{}\n", hex(&bytes))
}

fn read_secret(path: &Path) -> Result<Key, String> {
    let text = fs::read_to_string(path).map_err(|error| error.to_string())?;
    let line = text.lines().nth(1).ok_or("the key file is empty")?;
    let bytes = unhex(line).ok_or("the key file is damaged")?;
    if bytes.len() < 13 {
        return Err("the key file is short".to_owned());
    }
    let kind = bytes[0];
    let key_id = <[u8; 8]>::try_from(&bytes[1..9]).map_err(|_| "the key id is short".to_owned())?;
    let length = u32::from_le_bytes([bytes[9], bytes[10], bytes[11], bytes[12]]) as usize;
    let start: usize = 13;
    let end = start
        .checked_add(length)
        .ok_or("the key length is too big")?;
    let pkcs8 = bytes
        .get(start..end)
        .ok_or("the key file is short")?
        .to_vec();
    Ok(Key {
        kind,
        key_id,
        pkcs8,
    })
}

fn sign_file(folder: &Path, arguments: &[&str]) -> Result<(), String> {
    let secret_path = in_folder(
        folder,
        option(arguments, "-s").ok_or("a signing needs a secret key")?,
    );
    let key = read_secret(&secret_path)?;
    let message_path = in_folder(
        folder,
        option(arguments, "-m").ok_or("a signing needs a file")?,
    );
    let signature_path = match option(arguments, "-x") {
        Some(name) => in_folder(folder, name),
        None => {
            let mut name = message_path.as_os_str().to_owned();
            name.push(".minisig");
            PathBuf::from(name)
        }
    };
    let message = fs::read(&message_path).map_err(|error| error.to_string())?;
    let file_name = message_path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let legacy = arguments.contains(&"-l");
    let body = if legacy {
        format!("timestamp:{seconds}\tfile:{file_name}")
    } else {
        format!("timestamp:{seconds}\tfile:{file_name}\thashed")
    };
    let text = if key.kind == 1 {
        let mut signed = Vec::with_capacity(10 + SLH_SIGNATURE_BYTES);
        signed.extend_from_slice(b"SL");
        signed.extend_from_slice(&key.key_id);
        signed.resize(10 + SLH_SIGNATURE_BYTES, 0);
        format!(
            "untrusted comment: signature from minisign secret key\n{}\ntrusted comment: {body}\n",
            base64(&signed)
        )
    } else {
        let pair = aws_lc_rs::signature::Ed25519KeyPair::from_pkcs8(&key.pkcs8)
            .map_err(|_| "the secret key is damaged".to_owned())?;
        let (algorithm, data) = if legacy {
            (&b"Ed"[..], message)
        } else {
            (&b"ED"[..], blake2b_512(&message).to_vec())
        };
        let signature = pair.sign(&data);
        let signature = signature.as_ref();
        let mut signed = Vec::with_capacity(10 + signature.len());
        signed.extend_from_slice(algorithm);
        signed.extend_from_slice(&key.key_id);
        signed.extend_from_slice(signature);
        let mut global = Vec::with_capacity(signature.len() + body.len());
        global.extend_from_slice(signature);
        global.extend_from_slice(body.as_bytes());
        let global = pair.sign(&global);
        format!(
            "untrusted comment: signature from minisign secret key\n{}\ntrusted comment: {body}\n{}\n",
            base64(&signed),
            base64(global.as_ref())
        )
    };
    fs::write(&signature_path, text).map_err(|error| error.to_string())
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let one = u32::from(chunk[0]);
        let two = u32::from(*chunk.get(1).unwrap_or(&0));
        let three = u32::from(*chunk.get(2).unwrap_or(&0));
        let number = (one << 16) | (two << 8) | three;
        out.push(char::from(ALPHABET[((number >> 18) & 63) as usize]));
        out.push(char::from(ALPHABET[((number >> 12) & 63) as usize]));
        out.push(if chunk.len() > 1 {
            char::from(ALPHABET[((number >> 6) & 63) as usize])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(ALPHABET[(number & 63) as usize])
        } else {
            '='
        });
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    let digit = |byte: u8| match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    };
    pairs
        .iter()
        .map(|pair| Some((digit(pair[0])? << 4) | digit(pair[1])?))
        .collect()
}

/// BLAKE2b-512, as Minisign hashes a file before signing it.
fn blake2b_512(input: &[u8]) -> [u8; 64] {
    const IV: [u64; 8] = [
        0x6a09_e667_f3bc_c908,
        0xbb67_ae85_84ca_a73b,
        0x3c6e_f372_fe94_f82b,
        0xa54f_f53a_5f1d_36f1,
        0x510e_527f_ade6_82d1,
        0x9b05_688c_2b3e_6c1f,
        0x1f83_d9ab_fb41_bd6b,
        0x5be0_cd19_137e_2179,
    ];
    const SIGMA: [[usize; 16]; 12] = [
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
        [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
        [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
        [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
        [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
        [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
        [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
        [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
        [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
        [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
        [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    ];
    fn mix(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }
    let compress = |h: &mut [u64; 8], block: &[u8; 128], count: u128, last: bool| {
        let mut m = [0_u64; 16];
        for (index, word) in m.iter_mut().enumerate() {
            let at = index * 8;
            *word = u64::from_le_bytes(<[u8; 8]>::try_from(&block[at..at + 8]).expect("8 bytes"));
        }
        let mut v = [0_u64; 16];
        v[..8].copy_from_slice(h);
        v[8..].copy_from_slice(&IV);
        v[12] ^= count as u64;
        v[13] ^= (count >> 64) as u64;
        if last {
            v[14] = !v[14];
        }
        for sigma in &SIGMA {
            mix(&mut v, 0, 4, 8, 12, m[sigma[0]], m[sigma[1]]);
            mix(&mut v, 1, 5, 9, 13, m[sigma[2]], m[sigma[3]]);
            mix(&mut v, 2, 6, 10, 14, m[sigma[4]], m[sigma[5]]);
            mix(&mut v, 3, 7, 11, 15, m[sigma[6]], m[sigma[7]]);
            mix(&mut v, 0, 5, 10, 15, m[sigma[8]], m[sigma[9]]);
            mix(&mut v, 1, 6, 11, 12, m[sigma[10]], m[sigma[11]]);
            mix(&mut v, 2, 7, 8, 13, m[sigma[12]], m[sigma[13]]);
            mix(&mut v, 3, 4, 9, 14, m[sigma[14]], m[sigma[15]]);
        }
        for index in 0..8 {
            h[index] ^= v[index] ^ v[index + 8];
        }
    };
    let mut h = IV;
    h[0] ^= 0x0101_0040;
    let mut count = 0_u128;
    let mut chunks = input.chunks(128).peekable();
    let mut had_any = false;
    while let Some(chunk) = chunks.next() {
        had_any = true;
        count += chunk.len() as u128;
        let mut block = [0_u8; 128];
        block[..chunk.len()].copy_from_slice(chunk);
        compress(&mut h, &block, count, chunks.peek().is_none());
    }
    if !had_any {
        compress(&mut h, &[0_u8; 128], 0, true);
    }
    let mut out = [0_u8; 64];
    for (index, word) in h.iter().enumerate() {
        out[index * 8..index * 8 + 8].copy_from_slice(&word.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blake2b_512_hashes_the_published_vectors() {
        let empty = blake2b_512(b"");
        assert_eq!(
            hex(&empty),
            "786a02f742015903c6c6fd852552d272912f4740e15847618a86e217f71f5419d25e1031afee585313896444934eb04b903a685b1448b755d56f701afe9be2ce"
        );
        let abc = blake2b_512(b"abc");
        assert_eq!(
            hex(&abc),
            "ba80a53f981c4d0d6a2797b69f12f6e94c212f14685ac4b74b12bb6fdbffa2d17d87c5392aab792dc252d5de4533cc9518d38aa8dbf1925ab92386edd4009923"
        );
    }

    #[test]
    fn base64_encodes_with_padding() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }
}
