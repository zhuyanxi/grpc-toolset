//! 载荷文本 → 字节的解码。支持 hex（含 `\x0a`、`0a:05` 等常见书写形式）与 base64。

use base64::Engine as _;

use crate::i18n::Language;

/// 用户选择的输入编码方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Encoding {
    #[default]
    Auto,
    Hex,
    Base64,
}

impl Encoding {
    pub fn parse(value: &str) -> Self {
        match value {
            "hex" => Self::Hex,
            "base64" => Self::Base64,
            _ => Self::Auto,
        }
    }
}

/// 把输入的文本载荷解码为字节。
///
/// # Errors
/// 输入为空、编码不匹配或长度非法时返回人可读的错误说明。
pub fn decode(input: &str, encoding: Encoding, language: Language) -> Result<Vec<u8>, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(language
            .text(
                "输入为空，请粘贴 hex 或 base64 载荷",
                "Input is empty; paste a hex or base64 payload",
            )
            .to_owned());
    }

    match encoding {
        Encoding::Hex => decode_hex(trimmed, language),
        Encoding::Base64 => decode_base64(trimmed),
        Encoding::Auto => decode_auto(trimmed, language),
    }
}

fn decode_auto(input: &str, language: Language) -> Result<Vec<u8>, String> {
    let cleaned = clean_hex(input);
    let hex_ok = is_hex(&cleaned);

    if hex_ok {
        match decode_hex(input, language) {
            Ok(bytes) => return Ok(bytes),
            Err(hex_err) => {
                // 形似 hex 却解码失败时，fallback 到 base64 更友好。
                return decode_base64(input).map_err(|b64_err| {
                    format!(
                        "{}: {hex_err}; {}: {b64_err}",
                        language.text("hex 解码失败", "Hex decoding failed"),
                        language.text("base64 解码失败", "Base64 decoding failed")
                    )
                });
            }
        }
    }

    match decode_base64(input) {
        Ok(bytes) => Ok(bytes),
        Err(b64_err) => decode_hex(input, language).map_err(|hex_err| {
            format!(
                "{}: {b64_err}; {}: {hex_err}",
                language.text("base64 解码失败", "Base64 decoding failed"),
                language.text("hex 解码失败", "Hex decoding failed")
            )
        }),
    }
}

/// 去掉 hex 书写中的分隔符与前缀，只保留十六进制字符。
fn clean_hex(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            '\\' => {
                // `\x0a` 形式：跳过 `\x`
                if chars.peek() == Some(&'x') || chars.peek() == Some(&'X') {
                    chars.next();
                }
            }
            '0' if matches!(chars.peek(), Some(&'x') | Some(&'X')) => {
                chars.next();
            }
            c if c.is_ascii_hexdigit() => out.push(c),
            _ => {}
        }
    }

    out
}

fn is_hex(cleaned: &str) -> bool {
    !cleaned.is_empty() && cleaned.len() % 2 == 0
}

fn decode_hex(input: &str, language: Language) -> Result<Vec<u8>, String> {
    let cleaned = clean_hex(input);
    if cleaned.is_empty() {
        return Err(language
            .text(
                "没有可解析的十六进制字符",
                "No hexadecimal characters to decode",
            )
            .to_owned());
    }
    if cleaned.len() % 2 != 0 {
        return Err(format!(
            "{} ({}){}",
            language.text(
                "十六进制字符数为奇数",
                "The hexadecimal character count is odd"
            ),
            cleaned.len(),
            language.text(
                "，请检查是否漏写一个字符",
                "; check for a missing character"
            )
        ));
    }

    hex::decode(&cleaned).map_err(|err| format!("{err}"))
}

fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: String = input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '\n' && *c != '\r')
        .collect();

    use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};

    let mut last_err = String::new();
    for engine in [STANDARD, URL_SAFE, STANDARD_NO_PAD, URL_SAFE_NO_PAD] {
        match engine.decode(&cleaned) {
            Ok(bytes) => return Ok(bytes),
            Err(err) => last_err = err.to_string(),
        }
    }

    Err(last_err)
}

/// 字节 → base64（标准字母表，带 padding）。
pub fn to_base64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// 经典 hexdump：偏移 + 十六进制 + ASCII 预览。
pub fn hexdump(bytes: &[u8], language: Language) -> String {
    const WIDTH: usize = 16;

    let mut out = String::new();
    if bytes.is_empty() {
        return language.text("<空>", "<empty>").to_owned();
    }

    for (index, chunk) in bytes.chunks(WIDTH).enumerate() {
        let offset = index * WIDTH;

        let hex_part: Vec<String> = chunk
            .chunks(8)
            .map(|half| {
                half.iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        let hex_part = format!("{:<47}", hex_part.join("  "));

        let ascii: String = chunk
            .iter()
            .map(|b| {
                if b.is_ascii_graphic() {
                    *b as char
                } else {
                    '.'
                }
            })
            .collect();

        out.push_str(&format!("{offset:08x}  {hex_part}  |{ascii}|\n"));
    }

    out
}
