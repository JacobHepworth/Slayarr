//! Reads one file out of a zip archive.
use super::*;
/// Larger than any database a home library has.
const MOST: usize = 1 << 30;

fn number(b: &[u8], at: usize, bytes: usize) -> Result<usize> {
    let part = b.get(at..at + bytes).context("Damaged backup")?;
    Ok(part.iter().rev().fold(0, |n, b| n << 8 | *b as usize))
}
/// The first file with one of these names, in any folder and any case.
pub fn find(b: &[u8], names: &[&str]) -> Result<Option<(String, Vec<u8>)>> {
    let last = b.len().saturating_sub(22);
    let end = (b.len().saturating_sub(22 + 65535)..=last)
        .rev()
        .find(|at| b[*at..].starts_with(b"PK\x05\x06"))
        .context("Damaged backup")?;
    let mut at = number(b, end + 16, 4)?;
    for _ in 0..number(b, end + 10, 2)? {
        ensure!(number(b, at, 4)? == 0x02014b50, "Damaged backup");
        let (method, sum, packed, size) = (number(b, at + 10, 2)?, number(b, at + 16, 4)?, number(b, at + 20, 4)?, number(b, at + 24, 4)?);
        let (name, extra, note, local) = (number(b, at + 28, 2)?, number(b, at + 30, 2)?, number(b, at + 32, 2)?, number(b, at + 42, 4)?);
        let path = String::from_utf8_lossy(b.get(at + 46..at + 46 + name).context("Damaged backup")?).to_lowercase();
        let file = path.rsplit(['/', '\\']).next().unwrap_or_default();
        if names.contains(&file) {
            ensure!(size <= MOST, "The database in this backup is too large");
            let start = local + 30 + number(b, local + 26, 2)? + number(b, local + 28, 2)?;
            let data = b.get(start..start + packed).context("Damaged backup")?;
            let out = match method {
                0 => data.to_vec(),
                8 => inflate(data, size)?,
                _ => bail!("This backup is packed in an unknown way"),
            };
            ensure!(out.len() == size && checksum(&out) as usize == sum, "Damaged backup");
            return Ok(Some((file.to_owned(), out)));
        }
        at += 46 + name + extra + note;
    }
    Ok(None)
}
fn checksum(data: &[u8]) -> u32 {
    let table: Vec<u32> = (0..256u32)
        .map(|n| (0..8).fold(n, |c, _| if c & 1 == 1 { c >> 1 ^ 0xEDB8_8320 } else { c >> 1 }))
        .collect();
    !data.iter().fold(!0, |c, b| table[((c ^ *b as u32) & 255) as usize] ^ c >> 8)
}
struct Bits<'a> {
    data: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}
impl Bits<'_> {
    fn fill(&mut self) {
        while self.count <= 48 {
            // Past the end come zeros. The length and checksum reveal it.
            self.held |= (self.data.get(self.at).copied().unwrap_or(0) as u64) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }
    fn take(&mut self, n: u32) -> usize {
        self.fill();
        let out = self.held & ((1 << n) - 1);
        self.held >>= n;
        self.count -= n;
        out as usize
    }
}
/// A Huffman code: how many symbols have each length, and the symbols in order.
struct Code {
    counts: [u16; 16],
    symbols: Vec<u16>,
}
impl Code {
    fn new(lengths: &[u8]) -> Self {
        let mut counts = [0; 16];
        for n in lengths {
            counts[*n as usize] += 1;
        }
        counts[0] = 0;
        let mut symbols: Vec<u16> = (0..lengths.len() as u16).filter(|s| lengths[*s as usize] > 0).collect();
        symbols.sort_by_key(|s| lengths[*s as usize]);
        Self { counts, symbols }
    }
    fn read(&self, bits: &mut Bits) -> Result<usize> {
        bits.fill();
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= (bits.held >> (length - 1) & 1) as i32;
            let count = self.counts[length] as i32;
            if code - first < count {
                bits.held >>= length;
                bits.count -= length as u32;
                return Ok(self.symbols[(index + code - first) as usize] as usize);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        bail!("Damaged backup")
    }
}
/// RFC 1951.
fn inflate(data: &[u8], size: usize) -> Result<Vec<u8>> {
    const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
    let mut out: Vec<u8> = Vec::with_capacity(size);
    let mut bits = Bits { data, at: 0, held: 0, count: 0 };
    loop {
        let last = bits.take(1) == 1;
        let kind = bits.take(2);
        if kind == 0 {
            let spare = bits.count % 8;
            bits.take(spare);
            let (length, check) = (bits.take(16), bits.take(16));
            ensure!(length ^ check == 0xFFFF, "Damaged backup");
            let start = bits.at - (bits.count / 8) as usize;
            out.extend(data.get(start..start + length).context("Damaged backup")?);
            bits = Bits { data, at: start + length, held: 0, count: 0 };
        } else {
            let mut lengths = vec![];
            let split = if kind == 1 {
                lengths.extend((0..288).map(|n| match n {
                    0..=143 => 8,
                    144..=255 => 9,
                    256..=279 => 7,
                    _ => 8,
                }));
                lengths.extend([5; 30]);
                288
            } else {
                ensure!(kind == 2, "Damaged backup");
                let (letters, distances, count) = (bits.take(5) + 257, bits.take(5) + 1, bits.take(4) + 4);
                let mut own = [0; 19];
                for place in &ORDER[..count] {
                    own[*place] = bits.take(3) as u8;
                }
                let code = Code::new(&own);
                while lengths.len() < letters + distances {
                    let symbol = code.read(&mut bits)?;
                    let (value, times) = match symbol {
                        16 => (*lengths.last().context("Damaged backup")?, 3 + bits.take(2)),
                        17 => (0, 3 + bits.take(3)),
                        18 => (0, 11 + bits.take(7)),
                        _ => (symbol as u8, 1),
                    };
                    lengths.extend(std::iter::repeat_n(value, times));
                }
                ensure!(lengths.len() == letters + distances, "Damaged backup");
                letters
            };
            let (letters, distances) = (Code::new(&lengths[..split]), Code::new(&lengths[split..]));
            loop {
                let symbol = letters.read(&mut bits)?;
                if symbol < 256 {
                    out.push(symbol as u8);
                } else if symbol == 256 {
                    break;
                } else {
                    let length = match symbol - 257 {
                        n @ 0..=7 => n + 3,
                        28 => 258,
                        n @ 8..=27 => {
                            let more = n as u32 / 4 - 1;
                            ((4 + n % 4) << more) + 3 + bits.take(more)
                        }
                        _ => bail!("Damaged backup"),
                    };
                    let back = match distances.read(&mut bits)? {
                        n @ 0..=3 => n + 1,
                        n @ 4..=29 => {
                            let more = n as u32 / 2 - 1;
                            ((2 + n % 2) << more) + 1 + bits.take(more)
                        }
                        _ => bail!("Damaged backup"),
                    };
                    ensure!(back <= out.len(), "Damaged backup");
                    for _ in 0..length {
                        out.push(out[out.len() - back]);
                    }
                }
                ensure!(out.len() <= size && bits.at <= data.len() + 8, "Damaged backup");
            }
        }
        ensure!(out.len() <= size && bits.at <= data.len() + 8, "Damaged backup");
        if last {
            return Ok(out);
        }
    }
}
