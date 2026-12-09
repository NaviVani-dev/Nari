use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    pub scheme: [u8; 4],
    pub key_id: Vec<u8>,
    pub iv_size: usize,
    pub constant_iv: Vec<u8>,
    pub crypt: u32,
    pub skip: u32,
}

#[derive(Debug, PartialEq)]
pub struct Job {
    pub range: Range<usize>,
    pub iv: Vec<u8>,
    pub subsamples: Vec<(u32, u32)>,
}

fn be(data: &[u8], at: usize, count: usize) -> Result<u64, String> {
    let bytes = data.get(at..at + count).ok_or("the mp4 ends too early")?;
    Ok(bytes.iter().fold(0u64, |value, byte| value << 8 | *byte as u64))
}

struct Child {
    kind: [u8; 4],
    start: usize,
    body: usize,
    end: usize,
}

fn children(data: &[u8], range: Range<usize>) -> Result<Vec<Child>, String> {
    let mut found = Vec::new();
    let mut at = range.start;
    while at + 8 <= range.end {
        let mut size = be(data, at, 4)? as usize;
        let kind: [u8; 4] = data[at + 4..at + 8].try_into().unwrap();
        let mut body = at + 8;
        if size == 1 {
            size = be(data, at + 8, 8)? as usize;
            body += 8;
        } else if size == 0 {
            size = range.end - at;
        }
        if size < body - at {
            return Err(format!("the mp4 box '{}' has a broken size", String::from_utf8_lossy(&kind)));
        }
        found.push(Child { kind, start: at, body, end: at + size });
        at += size;
    }
    Ok(found)
}

fn find(data: &[u8], range: Range<usize>, kind: &[u8; 4]) -> Result<Option<Child>, String> {
    Ok(children(data, range)?.into_iter().find(|child| &child.kind == kind))
}

fn rename(data: &mut [u8], child: &Child, kind: &[u8; 4]) {
    data[child.start + 4..child.start + 8].copy_from_slice(kind);
}

fn entry_children(data: &[u8], entry: &Child) -> Result<usize, String> {
    match &entry.kind {
        b"encv" => Ok(entry.body + 78),
        _ => {
            let version = be(data, entry.body + 8, 2)?;
            Ok(entry.body + 28 + match version {
                1 => 16,
                2 => 36,
                _ => 0,
            })
        }
    }
}

fn read_sinf(data: &[u8], sinf: &Child) -> Result<([u8; 4], Track), String> {
    let frma = find(data, sinf.body..sinf.end, b"frma")?.ok_or("the encrypted track names no original format")?;
    let original: [u8; 4] = data.get(frma.body..frma.body + 4).ok_or("the mp4 ends too early")?.try_into().unwrap();
    let schm = find(data, sinf.body..sinf.end, b"schm")?.ok_or("the encrypted track names no scheme")?;
    let scheme: [u8; 4] = data.get(schm.body + 4..schm.body + 8).ok_or("the mp4 ends too early")?.try_into().unwrap();
    let schi = find(data, sinf.body..sinf.end, b"schi")?.ok_or("the encrypted track has no scheme info")?;
    let tenc = find(data, schi.body..schi.end, b"tenc")?.ok_or("the encrypted track has no default key")?;
    let at = tenc.body;
    let version = be(data, at, 1)?;
    let pattern = be(data, at + 5, 1)? as u32;
    let iv_size = be(data, at + 7, 1)? as usize;
    let key_id = data.get(at + 8..at + 24).ok_or("the mp4 ends too early")?.to_vec();
    let mut constant_iv = Vec::new();
    if iv_size == 0 {
        let size = be(data, at + 24, 1)? as usize;
        constant_iv = data.get(at + 25..at + 25 + size).ok_or("the mp4 ends too early")?.to_vec();
    }
    let (crypt, skip) = if version > 0 { (pattern >> 4, pattern & 15) } else { (0, 0) };
    Ok((original, Track { scheme, key_id, iv_size, constant_iv, crypt, skip }))
}

fn patch_moov(data: &mut [u8], moov: &Child) -> Result<Option<Track>, String> {
    let mut track = None;
    for child in children(data, moov.body..moov.end)? {
        if &child.kind == b"pssh" {
            rename(data, &child, b"free");
        }
        if &child.kind != b"trak" {
            continue;
        }
        let mut range = child.body..child.end;
        for kind in [b"mdia", b"minf", b"stbl", b"stsd"] {
            match find(data, range.clone(), kind)? {
                Some(found) => range = found.body..found.end,
                None => {
                    range = 0..0;
                    break;
                }
            }
        }
        if range.is_empty() {
            continue;
        }
        let entries = children(data, range.start + 8..range.end)?;
        for entry in &entries {
            if &entry.kind != b"enca" && &entry.kind != b"encv" {
                continue;
            }
            let start = entry_children(data, entry)?;
            let Some(sinf) = find(data, start..entry.end, b"sinf")? else { continue };
            let (original, found) = read_sinf(data, &sinf)?;
            rename(data, entry, &original);
            rename(data, &sinf, b"free");
            track.get_or_insert(found);
        }
        let first = entries.first().map(|entry| data[entry.start + 4..entry.start + 8].to_vec());
        if entries.len() > 1 && entries.iter().all(|entry| Some(data[entry.start + 4..entry.start + 8].to_vec()) == first) {
            data[range.start + 4..range.start + 8].copy_from_slice(&1u32.to_be_bytes());
        }
    }
    Ok(track)
}

struct Fragment {
    samples: Vec<Range<usize>>,
    ivs: Vec<(Vec<u8>, Vec<(u32, u32)>)>,
}

fn read_traf(data: &mut [u8], moof: &Child, traf: &Child, track: &Track) -> Result<Fragment, String> {
    let mut base = moof.start;
    let mut default_size = 0usize;
    let mut samples = Vec::new();
    let mut ivs = Vec::new();
    let boxes = children(data, traf.body..traf.end)?;
    if let Some(tfhd) = boxes.iter().find(|child| &child.kind == b"tfhd") {
        let flags = be(data, tfhd.body, 4)? & 0xffffff;
        let mut at = tfhd.body + 8;
        if flags & 0x01 != 0 {
            base = be(data, at, 8)? as usize;
            at += 8;
        }
        for (flag, size) in [(0x02, 4), (0x08, 4)] {
            if flags & flag != 0 {
                at += size;
            }
        }
        if flags & 0x10 != 0 {
            default_size = be(data, at, 4)? as usize;
        }
    }
    let mut cursor = base;
    for trun in boxes.iter().filter(|child| &child.kind == b"trun") {
        let flags = be(data, trun.body, 4)? & 0xffffff;
        let count = be(data, trun.body + 4, 4)? as usize;
        let mut at = trun.body + 8;
        if flags & 0x01 != 0 {
            cursor = (base as i64 + be(data, at, 4)? as u32 as i32 as i64) as usize;
            at += 4;
        }
        if flags & 0x04 != 0 {
            at += 4;
        }
        for _ in 0..count {
            let mut size = default_size;
            for (flag, field) in [(0x100, false), (0x200, true), (0x400, false), (0x800, false)] {
                if flags & flag != 0 {
                    if field {
                        size = be(data, at, 4)? as usize;
                    }
                    at += 4;
                }
            }
            samples.push(cursor..cursor + size);
            cursor += size;
        }
    }
    const PIFF: [u8; 16] = [0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c, 0x64, 0x8d, 0xf4];
    for child in &boxes {
        let piff = &child.kind == b"uuid" && data.get(child.body..child.body + 16) == Some(&PIFF[..]);
        if &child.kind != b"senc" && !piff {
            if &child.kind == b"saiz" || &child.kind == b"saio" || &child.kind == b"sbgp" || &child.kind == b"sgpd" {
                rename(data, child, b"free");
            }
            continue;
        }
        let mut at = child.body + if piff { 16 } else { 0 };
        let flags = be(data, at, 4)? & 0xffffff;
        at += if flags & 0x01 != 0 { 24 } else { 4 };
        let count = be(data, at, 4)? as usize;
        at += 4;
        for _ in 0..count {
            let iv = data.get(at..at + track.iv_size).ok_or("the mp4 ends too early")?.to_vec();
            at += track.iv_size;
            let mut subsamples = Vec::new();
            if flags & 0x02 != 0 {
                let parts = be(data, at, 2)?;
                at += 2;
                for _ in 0..parts {
                    subsamples.push((be(data, at, 2)? as u32, be(data, at + 2, 4)? as u32));
                    at += 6;
                }
            }
            ivs.push((iv, subsamples));
        }
        rename(data, child, b"free");
    }
    Ok(Fragment { samples, ivs })
}

pub fn patch(data: &mut [u8], track: &mut Option<Track>) -> Result<Vec<Job>, String> {
    let mut jobs = Vec::new();
    for child in children(data, 0..data.len())? {
        match &child.kind {
            b"moov" => {
                if let Some(found) = patch_moov(data, &child)? {
                    *track = Some(found);
                }
            }
            b"moof" => {
                let Some(track) = track.as_ref() else {
                    return Err("decrypt the init segment (moov) before its fragments".into());
                };
                for traf in children(data, child.body..child.end)?.into_iter().filter(|traf| &traf.kind == b"traf") {
                    let fragment = read_traf(data, &child, &traf, track)?;
                    for (position, range) in fragment.samples.into_iter().enumerate() {
                        if range.end > data.len() {
                            return Err("the fragment's samples go past the end of the data".into());
                        }
                        let (iv, subsamples) = match fragment.ivs.get(position) {
                            Some((iv, subsamples)) => (if iv.is_empty() { track.constant_iv.clone() } else { iv.clone() }, subsamples.clone()),
                            None if !track.constant_iv.is_empty() => (track.constant_iv.clone(), Vec::new()),
                            None => continue,
                        };
                        if range.is_empty() {
                            continue;
                        }
                        let mut iv = iv;
                        iv.resize(16, 0);
                        jobs.push(Job { range, iv, subsamples });
                    }
                }
            }
            _ => {}
        }
    }
    Ok(jobs)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        [((body.len() + 8) as u32).to_be_bytes().to_vec(), kind.to_vec(), body.to_vec()].concat()
    }

    fn init() -> Vec<u8> {
        let tenc = bx(b"tenc", &[[0u8, 0, 0, 0, 0, 0, 1, 8].to_vec(), vec![7; 16]].concat());
        let sinf = bx(b"sinf", &[bx(b"frma", b"mp4a"), bx(b"schm", &[0, 0, 0, 0, b'c', b'e', b'n', b'c', 0, 1, 0, 0]), bx(b"schi", &tenc)].concat());
        let enca = bx(b"enca", &[vec![0; 28], bx(b"esds", &[0; 4]), sinf].concat());
        let stsd = bx(b"stsd", &[vec![0, 0, 0, 0, 0, 0, 0, 1], enca].concat());
        let stbl = bx(b"stbl", &stsd);
        let trak = bx(b"trak", &bx(b"mdia", &bx(b"minf", &stbl)));
        [bx(b"ftyp", b"iso6"), bx(b"moov", &[bx(b"pssh", &[0; 8]), trak].concat())].concat()
    }

    fn fragment() -> Vec<u8> {
        let tfhd = bx(b"tfhd", &[0, 0x02, 0, 0, 0, 0, 0, 1]);
        let mut trun_body = vec![0, 0, 0x02, 0x01, 0, 0, 0, 2, 0, 0, 0, 0];
        trun_body.extend(5u32.to_be_bytes());
        trun_body.extend(3u32.to_be_bytes());
        let senc_body = [vec![0, 0, 0, 2, 0, 0, 0, 2], vec![1; 8], vec![0, 1, 0, 1, 0, 0, 0, 4], vec![2; 8], vec![0, 1, 0, 0, 0, 0, 0, 3]].concat();
        let traf = bx(b"traf", &[tfhd, bx(b"trun", &trun_body), bx(b"senc", &senc_body)].concat());
        let moof_len = 8 + traf.len();
        let offset = (moof_len + 8) as u32;
        let mut moof = bx(b"moof", &traf);
        let at = moof.windows(4).position(|window| window == b"trun").unwrap() + 12;
        moof[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        [moof, bx(b"mdat", &[9, 9, 9, 9, 9, 8, 8, 8])].concat()
    }

    #[test]
    fn init_segments_lose_their_protection_boxes() {
        let mut data = init();
        let before = data.len();
        let mut track = None;
        assert!(patch(&mut data, &mut track).unwrap().is_empty());
        assert_eq!(data.len(), before);
        let track = track.unwrap();
        assert_eq!((&track.scheme, track.key_id.as_slice(), track.iv_size), (b"cenc", &[7u8; 16][..], 8));
        let text = String::from_utf8_lossy(&data);
        assert!(text.contains("mp4a") && !text.contains("enca") && !text.contains("sinf") && !text.contains("pssh"));
    }

    #[test]
    fn fragments_list_every_sample_with_its_iv() {
        let mut track = None;
        patch(&mut init(), &mut track).unwrap();
        let mut data = fragment();
        let jobs = patch(&mut data, &mut track).unwrap();
        let mdat = data.len() - 8;
        assert_eq!(jobs.len(), 2);
        assert_eq!(jobs[0].range, mdat..mdat + 5);
        assert_eq!(jobs[0].iv, [vec![1; 8], vec![0; 8]].concat());
        assert_eq!(jobs[0].subsamples, vec![(1, 4)]);
        assert_eq!(jobs[1].range, mdat + 5..mdat + 8);
        assert_eq!(jobs[1].subsamples, vec![(0, 3)]);
        assert!(!String::from_utf8_lossy(&data).contains("senc"));
        assert!(patch(&mut fragment(), &mut None).is_err());
    }
}
