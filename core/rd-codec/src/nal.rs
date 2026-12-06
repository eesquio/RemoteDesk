//! Utilitários para fluxos H.264 Annex B.

pub const NAL_IDR: u8 = 5;
pub const NAL_SPS: u8 = 7;
pub const NAL_PPS: u8 = 8;

/// Percorre as unidades NAL (sem o código de início).
pub fn nal_units(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut end = if k + 1 < starts.len() { starts[k + 1] - 3 } else { data.len() };
        // Remove o zero extra de um código de início de 4 bytes seguinte.
        while end > s && data[end - 1] == 0 && k + 1 < starts.len() {
            end -= 1;
        }
        if end > s {
            out.push(&data[s..end]);
        }
    }
    out
}

pub fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map(|b| b & 0x1f).unwrap_or(0)
}

/// Verdadeiro se o acesso contém um quadro IDR (ponto de entrada).
pub fn contains_idr(data: &[u8]) -> bool {
    nal_units(data).iter().any(|n| nal_type(n) == NAL_IDR)
}

/// Verdadeiro se contém SPS e PPS (necessários para iniciar a decodificação).
pub fn contains_parameter_sets(data: &[u8]) -> bool {
    let units = nal_units(data);
    units.iter().any(|n| nal_type(n) == NAL_SPS) && units.iter().any(|n| nal_type(n) == NAL_PPS)
}

/// Converte um cabeçalho de sequência (SPS/PPS) em Annex B, aceitando tanto
/// Annex B quanto o formato com prefixo de 2 bytes usado em alguns blobs.
pub fn to_annexb_parameter_sets(blob: &[u8]) -> Vec<u8> {
    if !nal_units(blob).is_empty() {
        return blob.to_vec();
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i + 2 <= blob.len() {
        let len = u16::from_be_bytes([blob[i], blob[i + 1]]) as usize;
        i += 2;
        if i + len > blob.len() {
            break;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&blob[i..i + len]);
        i += len;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_three_and_four_byte_start_codes() {
        let data = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9];
        let units = nal_units(&data);
        assert_eq!(units.len(), 3);
        assert_eq!(nal_type(units[0]), NAL_SPS);
        assert_eq!(units[0], &[0x67, 1, 2]);
        assert_eq!(nal_type(units[1]), NAL_PPS);
        assert_eq!(nal_type(units[2]), NAL_IDR);
        assert!(contains_idr(&data));
        assert!(contains_parameter_sets(&data));
    }

    #[test]
    fn p_frame_is_not_idr() {
        let data = [0, 0, 0, 1, 0x41, 1, 2, 3];
        assert!(!contains_idr(&data));
        assert!(!contains_parameter_sets(&data));
    }

    #[test]
    fn length_prefixed_blob_is_converted() {
        let blob = [0, 2, 0x67, 1, 0, 2, 0x68, 2];
        let out = to_annexb_parameter_sets(&blob);
        assert!(contains_parameter_sets(&out));
    }
}
