//! Validação de OGG/Opus (formato dos áudios do WhatsApp) sem recodificar.
//! A duração é somada pacote a pacote, sem confiar em metadados declarados.

fn crc(page: &[u8]) -> u32 {
    let mut c = 0u32;
    for (i, b) in page.iter().enumerate() {
        // O campo de CRC (bytes 22..26) entra zerado no cálculo.
        let b = if (22..26).contains(&i) { 0 } else { *b };
        c ^= u32::from(b) << 24;
        for _ in 0..8 {
            c = if c & 0x8000_0000 != 0 {
                (c << 1) ^ 0x04C1_1DB7
            } else {
                c << 1
            };
        }
    }
    c
}

/// Amostras (a 48 kHz) de um pacote Opus, pela tabela TOC da RFC 6716.
fn samples(packet: &[u8]) -> Option<u64> {
    let toc = *packet.first()?;
    let config = toc >> 3;
    let frame: u64 = match config {
        0..=11 => [480, 960, 1920, 2880][usize::from(config % 4)],
        12..=15 => [480, 960][usize::from(config % 2)],
        _ => [120, 240, 480, 960][usize::from(config % 4)],
    };
    let frames: u64 = match toc & 3 {
        0 => 1,
        1 | 2 => 2,
        _ => u64::from(*packet.get(1)? & 0x3F),
    };
    let total = frame * frames;
    (frames > 0 && total <= 5760).then_some(total)
}

/// Duração em milissegundos se o arquivo for um único fluxo OGG/Opus íntegro; caso contrário `None`.
pub fn opus_millis(data: &[u8]) -> Option<u64> {
    let (mut pos, mut serial, mut packets, mut total) = (0usize, None, 0u64, 0u64);
    let mut packet = Vec::new();
    while pos < data.len() {
        let header = data.get(pos..pos + 27)?;
        if &header[..4] != b"OggS" || header[4] != 0 {
            return None;
        }
        let table = data.get(pos + 27..pos + 27 + usize::from(header[26]))?;
        let body: usize = table.iter().map(|&l| usize::from(l)).sum();
        let start = pos + 27 + table.len();
        let page = data.get(pos..start + body)?;
        if crc(page) != u32::from_le_bytes(header[22..26].try_into().ok()?) {
            return None;
        }
        let this: [u8; 4] = header[14..18].try_into().ok()?;
        if *serial.get_or_insert(this) != this {
            return None;
        }
        let mut at = start;
        for &len in table {
            packet.extend_from_slice(data.get(at..at + usize::from(len))?);
            at += usize::from(len);
            if len < 255 {
                match packets {
                    0 if !packet.starts_with(b"OpusHead") => return None,
                    1 if !packet.starts_with(b"OpusTags") => return None,
                    0 | 1 => {}
                    _ => total += samples(&packet)?,
                }
                packets += 1;
                packet.clear();
            }
        }
        pos = start + body;
    }
    (packets > 2 && packet.is_empty()).then_some(total / 48)
}

#[cfg(test)]
mod tests {
    use super::*;
    const SAMPLE: &[u8] = include_bytes!("../../../tests/fixtures/gasto_ptbr.ogg");

    #[test]
    fn measures_valid_opus_and_rejects_damaged_files() {
        let ms = opus_millis(SAMPLE).expect("amostra válida");
        assert!((3700..4000).contains(&ms), "{ms}");
        assert_eq!(opus_millis(&SAMPLE[..SAMPLE.len() - 10]), None);
        let mut damaged = SAMPLE.to_vec();
        *damaged.last_mut().unwrap() ^= 0xFF;
        assert_eq!(opus_millis(&damaged), None);
        assert_eq!(opus_millis(b"OggS-corrompido-corrompido-corrompido"), None);
        assert_eq!(opus_millis(&[SAMPLE, b"lixo"].concat()), None);
    }
}
